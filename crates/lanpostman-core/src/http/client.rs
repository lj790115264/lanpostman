//! HTTP 客户端构建（LP2-04，技术文档 6.4）。
//!
//! 每次发送按有效设置构建客户端：全局设置被请求级 `settings` 覆盖。
//! TLS 用原生信任库（`default-tls`），代理默认跟随系统。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::CoreError;
use crate::model::RequestSettings;
use crate::settings::{NetworkSettings, ProxyMode};

/// 重定向链上的一跳（技术文档 6.4：记录每一跳的状态码和 Location）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedirectHop {
    pub status: u16,
    pub location: String,
}

/// 构建完成的客户端与共享的重定向记录。
#[derive(Debug, Clone)]
pub struct BuiltClient {
    pub client: reqwest::Client,
    /// 发送期间填充；与响应一起返回。
    pub redirect_hops: Arc<Mutex<Vec<RedirectHop>>>,
}

/// 客户端有效设置：全局设置被请求级覆盖后的结果（技术文档 6.4）。
#[derive(Debug, Clone)]
pub struct EffectiveNetwork {
    pub timeout: Option<Duration>,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub ssl_verify: bool,
    pub custom_ca_pems: Vec<String>,
    pub proxy_mode: ProxyMode,
    pub proxy_url: String,
}

impl EffectiveNetwork {
    pub fn from(global: &NetworkSettings, request: Option<&RequestSettings>) -> Self {
        let (follow, ssl_verify, timeout_ms) = match request {
            None => (global.follow_redirects, global.ssl_verify, global.timeout),
            Some(r) => (
                r.follow_redirects.unwrap_or(global.follow_redirects),
                r.ssl_verify.unwrap_or(global.ssl_verify),
                r.timeout.unwrap_or(global.timeout),
            ),
        };
        EffectiveNetwork {
            timeout: if timeout_ms == 0 {
                None
            } else {
                Some(Duration::from_millis(timeout_ms as u64))
            },
            follow_redirects: follow,
            max_redirects: global.max_redirects,
            ssl_verify,
            custom_ca_pems: global.custom_ca_pems.clone(),
            proxy_mode: global.proxy_mode,
            proxy_url: global.proxy_url.clone(),
        }
    }
}

/// 按有效设置构建客户端。
pub fn build_client(net: &EffectiveNetwork) -> Result<BuiltClient, CoreError> {
    let hops: Arc<Mutex<Vec<RedirectHop>>> = Arc::new(Mutex::new(Vec::new()));
    let hops_for_policy = hops.clone();
    let max_redirects = net.max_redirects;

    let redirect_policy = if net.follow_redirects {
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects as usize {
                return attempt.stop();
            }
            // attempt.url() 已经是解析后的重定向目标
            let location = attempt.url().to_string();
            if let Ok(mut record) = hops_for_policy.lock() {
                record.push(RedirectHop {
                    status: attempt.status().as_u16(),
                    location,
                });
            }
            attempt.follow()
        })
    } else {
        reqwest::redirect::Policy::none()
    };

    let mut builder = reqwest::Client::builder()
        .redirect(redirect_policy)
        .user_agent(concat!("lanpostman/", env!("CARGO_PKG_VERSION")));

    // 总超时（含响应体读取）；不设置即不限时（reqwest 默认）
    if let Some(t) = net.timeout {
        builder = builder.timeout(t);
    }

    if !net.ssl_verify {
        builder = builder.danger_accept_invalid_certs(true);
    }
    for pem in &net.custom_ca_pems {
        let cert = reqwest::Certificate::from_pem(pem.as_bytes())
            .map_err(|e| CoreError::Validation(format!("自定义 CA 证书无效：{e}")))?;
        builder = builder.add_root_certificate(cert);
    }

    match net.proxy_mode {
        ProxyMode::System => {}
        ProxyMode::None => builder = builder.no_proxy(),
        ProxyMode::Custom => {
            if net.proxy_url.trim().is_empty() {
                return Err(CoreError::Validation("代理地址为空".to_string()));
            }
            let proxy = reqwest::Proxy::all(net.proxy_url.trim())
                .map_err(|e| CoreError::Validation(format!("代理地址无效：{e}")))?;
            builder = builder.proxy(proxy);
        }
    }

    let client = builder
        .build()
        .map_err(|e| CoreError::Validation(format!("HTTP 客户端构建失败：{e}")))?;
    Ok(BuiltClient {
        client,
        redirect_hops: hops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net() -> EffectiveNetwork {
        EffectiveNetwork::from(&NetworkSettings::default(), None)
    }

    #[test]
    fn builds_with_default_settings() {
        let built = build_client(&net()).expect("构建失败");
        let _ = built.client;
    }

    #[test]
    fn request_level_settings_override_global() {
        let global = NetworkSettings {
            timeout: 30000,
            ..Default::default()
        };
        let request = RequestSettings {
            timeout: Some(5000),
            follow_redirects: Some(false),
            ssl_verify: Some(false),
        };
        let effective = EffectiveNetwork::from(&global, Some(&request));
        assert_eq!(effective.timeout, Some(Duration::from_millis(5000)));
        assert!(!effective.follow_redirects);
        assert!(!effective.ssl_verify);
    }

    #[test]
    fn zero_timeout_means_no_limit() {
        let global = NetworkSettings {
            timeout: 0,
            ..Default::default()
        };
        let effective = EffectiveNetwork::from(&global, None);
        assert!(effective.timeout.is_none());
        assert!(build_client(&effective).is_ok());
    }

    #[test]
    fn builds_with_each_proxy_mode() {
        let mut n = net();
        n.proxy_mode = ProxyMode::None;
        assert!(build_client(&n).is_ok());

        n.proxy_mode = ProxyMode::Custom;
        n.proxy_url = "http://127.0.0.1:1".into();
        assert!(build_client(&n).is_ok());

        n.proxy_url = "not a url".into();
        let e = build_client(&n).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn accepts_invalid_certs_builds_when_disabled() {
        let mut n = net();
        n.ssl_verify = false;
        assert!(build_client(&n).is_ok());
    }
}
