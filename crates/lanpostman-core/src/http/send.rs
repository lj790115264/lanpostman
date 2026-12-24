//! 发送与响应采集（LP2-06，技术文档 6.4）。
//!
//! 流式读取响应体，带上限与进度；取消令牌贯穿发送与读取；
//! 按 Content-Type 的 charset 解码文本，无法解码时标记为二进制。

use std::time::Instant;

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::http::{build::BuiltRequest, client::BuiltClient};

/// 发送结果的三种形态（技术文档 6.5）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum SendKind {
    Ok,
    Cancelled,
    Failed { timed_out: bool, message: String },
}

/// 采集到的响应（含解压后的原始字节；HTTP 层的完整形态）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpResponseData {
    pub status: u16,
    pub reason: String,
    pub http_version: String,
    pub headers: Vec<(String, String)>,
    pub redirect_hops: Vec<crate::http::client::RedirectHop>,
    pub first_byte_ms: u64,
    pub total_ms: u64,
    pub header_bytes: usize,
    pub body_bytes: usize,
    pub body_truncated: bool,
    pub content_type: Option<String>,
    pub is_binary: bool,
    /// 解码后的文本；二进制响应为 `None`。
    pub text: Option<String>,
    /// 解压后的原始字节（截断时只含已读部分）。
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct SendOutcome {
    pub kind: SendKind,
    pub response: Option<HttpResponseData>,
}

impl SendOutcome {
    fn failed(timed_out: bool, message: impl Into<String>) -> Self {
        Self {
            kind: SendKind::Failed {
                timed_out,
                message: message.into(),
            },
            response: None,
        }
    }

    fn cancelled() -> Self {
        Self {
            kind: SendKind::Cancelled,
            response: None,
        }
    }
}

/// 发送请求并采集响应（技术文档 6.4）。
///
/// `max_body_bytes` 是响应体读取上限（超过即截断）；`on_progress`
/// 在每收到一块数据时回调（参数为累计字节数）。
pub async fn send(
    built: BuiltRequest,
    client: BuiltClient,
    max_body_bytes: u64,
    cancel: CancellationToken,
    on_progress: &(dyn Fn(u64) + Send + Sync),
) -> SendOutcome {
    let started = Instant::now();

    let mut rb = client
        .client
        .request(built.method.clone(), built.url.as_str())
        .headers(to_header_map(&built.headers));
    rb = match built.body {
        crate::http::build::PreparedBody::None => rb,
        crate::http::build::PreparedBody::Bytes(b) => rb.body(b),
        crate::http::build::PreparedBody::Multipart(form) => rb.multipart(form),
    };

    let response = tokio::select! {
        r = rb.send() => match r {
            Ok(r) => r,
            Err(e) => return SendOutcome::failed(e.is_timeout(), format!("请求失败：{e}")),
        },
        _ = cancel.cancelled() => return SendOutcome::cancelled(),
    };

    let first_byte_ms = started.elapsed().as_millis() as u64;
    let status = response.status();
    let reason = status.canonical_reason().unwrap_or("").to_string();
    let http_version = format!("{:?}", response.version());
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                String::from_utf8_lossy(v.as_bytes()).to_string(),
            )
        })
        .collect();

    // 响应头字节数（状态行 + 各头行的估算值）
    let mut header_bytes = format!("HTTP/1.1 {status}\r\n").len();
    for (k, v) in &headers {
        header_bytes += k.len() + v.len() + 4;
    }

    let redirect_hops = client
        .redirect_hops
        .lock()
        .map(|mut h| std::mem::take(&mut *h))
        .unwrap_or_default();

    // 流式读取响应体：上限与进度（技术文档 6.4）
    let mut body: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut stream = response.bytes_stream();
    loop {
        let chunk = tokio::select! {
            c = stream.next() => c,
            _ = cancel.cancelled() => return SendOutcome::cancelled(),
        };
        match chunk {
            None => break,
            Some(Ok(bytes)) => {
                let incoming = bytes.as_ref();
                if (body.len() + incoming.len()) as u64 > max_body_bytes {
                    let remaining = max_body_bytes.saturating_sub(body.len() as u64) as usize;
                    body.extend_from_slice(&incoming[..remaining.min(incoming.len())]);
                    truncated = true;
                    break;
                }
                body.extend_from_slice(incoming);
                on_progress(body.len() as u64);
            }
            Some(Err(e)) => {
                return SendOutcome::failed(e.is_timeout(), format!("读取响应失败：{e}"));
            }
        }
    }
    let total_ms = started.elapsed().as_millis() as u64;

    let content_type = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone());
    let (is_binary, text) = decode_body(&body, content_type.as_deref());

    SendOutcome {
        kind: SendKind::Ok,
        response: Some(HttpResponseData {
            status: status.as_u16(),
            reason,
            http_version,
            headers,
            redirect_hops,
            first_byte_ms,
            total_ms,
            header_bytes,
            body_bytes: body.len(),
            body_truncated: truncated,
            content_type,
            is_binary,
            text,
            body,
        }),
    }
}

fn to_header_map(headers: &[(String, String)]) -> reqwest::header::HeaderMap {
    let mut map = reqwest::header::HeaderMap::with_capacity(headers.len());
    for (k, v) in headers {
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_bytes(v.as_bytes()),
        ) {
            map.append(name, value);
        }
    }
    map
}

/// 按 Content-Type 的 charset 解码；没有 charset 时校验 UTF-8；
/// 两者都失败时标记为二进制（技术文档 6.4）。
fn decode_body(body: &[u8], content_type: Option<&str>) -> (bool, Option<String>) {
    let (mime, charset) = match content_type {
        Some(ct) => split_content_type(ct),
        None => (None, None),
    };
    if let Some(mime) = &mime {
        let m = mime.to_ascii_lowercase();
        if m.starts_with("image/")
            || m.starts_with("audio/")
            || m.starts_with("video/")
            || m == "application/octet-stream"
            || m.starts_with("application/pdf")
            || m.starts_with("application/zip")
        {
            return (true, None);
        }
    }
    match charset {
        Some(label) => {
            let encoding =
                encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::UTF_8);
            let (decoded, _, had_errors) = encoding.decode(body);
            if had_errors {
                (true, None)
            } else {
                (false, Some(decoded.into_owned()))
            }
        }
        None => match std::str::from_utf8(body) {
            Ok(text) => (false, Some(text.to_string())),
            Err(_) => (true, None),
        },
    }
}

/// 拆出 MIME 主类型与 charset 参数。
fn split_content_type(ct: &str) -> (Option<String>, Option<String>) {
    let mut parts = ct.split(';');
    let mime = parts
        .next()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    let mut charset = None;
    for param in parts {
        let param = param.trim();
        if let Some(value) = param.strip_prefix("charset=") {
            charset = Some(value.trim_matches('"').to_string());
        }
    }
    (mime, charset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::build::{build_request, PreparedBody};
    use crate::http::client::{build_client, EffectiveNetwork};
    use crate::model::{Auth, RequestDoc};
    use crate::settings::NetworkSettings;
    use std::time::Duration;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn net() -> EffectiveNetwork {
        EffectiveNetwork::from(&NetworkSettings::default(), None)
    }

    fn doc(method: &str, url: String) -> RequestDoc {
        RequestDoc {
            method: method.into(),
            url,
            ..Default::default()
        }
    }

    async fn send_doc(_server: &MockServer, d: &RequestDoc, max: u64) -> SendOutcome {
        let built = build_request(d, &[], &crate::auth::AuthInjection::default(), None).unwrap();
        let client = build_client(&net()).unwrap();
        send(built, client, max, CancellationToken::new(), &|_| {}).await
    }

    #[tokio::test]
    async fn captures_status_headers_and_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/data"))
            .respond_with(
                ResponseTemplate::new(201)
                    .append_header("X-Custom", "abc")
                    .set_body_string("hello"),
            )
            .mount(&server)
            .await;

        let out = send_doc(&server, &doc("GET", format!("{}/data", server.uri())), 1024).await;
        let resp = out.response.expect("有响应");
        assert!(matches!(out.kind, SendKind::Ok));
        assert_eq!(resp.status, 201);
        assert_eq!(resp.reason, "Created");
        assert_eq!(resp.body_bytes, 5);
        assert!(!resp.body_truncated);
        assert_eq!(resp.text.as_deref(), Some("hello"));
        assert!(!resp.is_binary);
        assert!(resp
            .headers
            .iter()
            .any(|(k, v)| k == "x-custom" && v == "abc"));
        assert!(resp.first_byte_ms <= resp.total_ms || resp.total_ms >= resp.first_byte_ms);
    }

    #[tokio::test]
    async fn timeout_is_reported() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("slow")
                    .set_delay(Duration::from_millis(800)),
            )
            .mount(&server)
            .await;

        let mut n = net();
        n.timeout = Some(Duration::from_millis(120));
        let built =
            build_request(&doc("GET", server.uri()), &[], &Default::default(), None).unwrap();
        let client = build_client(&n).unwrap();
        let out = send(built, client, 1024, CancellationToken::new(), &|_| {}).await;
        match out.kind {
            SendKind::Failed { timed_out, .. } => assert!(timed_out, "应报告超时"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn cancel_during_send() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("slow")
                    .set_delay(Duration::from_millis(800)),
            )
            .mount(&server)
            .await;

        let token = CancellationToken::new();
        let t = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            t.cancel();
        });
        let built =
            build_request(&doc("GET", server.uri()), &[], &Default::default(), None).unwrap();
        let client = build_client(&net()).unwrap();
        let out = send(built, client, 1024, token, &|_| {}).await;
        assert!(matches!(out.kind, SendKind::Cancelled));
        assert!(out.response.is_none());
    }

    #[tokio::test]
    async fn body_over_limit_is_truncated() {
        let server = MockServer::start().await;
        let big = "x".repeat(100);
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(big))
            .mount(&server)
            .await;

        let out = send_doc(&server, &doc("GET", server.uri()), 10).await;
        let resp = out.response.expect("有响应");
        assert!(resp.body_truncated);
        assert_eq!(resp.body_bytes, 10);
        assert_eq!(resp.body.len(), 10);
    }

    #[tokio::test]
    async fn progress_events_fire() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("progress-body"))
            .mount(&server)
            .await;

        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let r2 = received.clone();
        let built =
            build_request(&doc("GET", server.uri()), &[], &Default::default(), None).unwrap();
        let client = build_client(&net()).unwrap();
        let out = send(built, client, 1024, CancellationToken::new(), &move |n| {
            r2.lock().unwrap().push(n)
        })
        .await;
        assert!(matches!(out.kind, SendKind::Ok));
        assert!(!received.lock().unwrap().is_empty(), "至少收到一次进度");
    }

    #[tokio::test]
    async fn binary_body_is_detected() {
        let server = MockServer::start().await;
        let png: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xFE];
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .append_header("Content-Type", "application/octet-stream")
                    .set_body_bytes(png.to_vec()),
            )
            .mount(&server)
            .await;

        let out = send_doc(&server, &doc("GET", server.uri()), 1024).await;
        let resp = out.response.expect("有响应");
        assert!(resp.is_binary);
        assert!(resp.text.is_none());
        assert_eq!(resp.body_bytes, png.len());
    }

    #[tokio::test]
    async fn charset_from_content_type_is_used() {
        let server = MockServer::start().await;
        // “中文”的 GBK 编码
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .append_header("Content-Type", "text/plain; charset=gbk")
                    .set_body_bytes(vec![0xD6, 0xD0, 0xCE, 0xC4]),
            )
            .mount(&server)
            .await;

        let out = send_doc(&server, &doc("GET", server.uri()), 1024).await;
        let resp = out.response.expect("有响应");
        assert!(!resp.is_binary);
        assert_eq!(resp.text.as_deref(), Some("中文"));
    }

    #[tokio::test]
    async fn redirect_hops_are_recorded() {
        let target = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("final"))
            .mount(&target)
            .await;

        let source = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(302)
                    .append_header("Location", format!("{}/final", target.uri())),
            )
            .mount(&source)
            .await;

        let out = send_doc(&source, &doc("GET", source.uri()), 1024).await;
        let resp = out.response.expect("有响应");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.redirect_hops.len(), 1);
        assert_eq!(resp.redirect_hops[0].status, 302);
        assert!(resp.redirect_hops[0].location.contains("/final"));
    }

    #[tokio::test]
    async fn post_body_reaches_server() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/echo"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let d = RequestDoc {
            method: "POST".into(),
            url: format!("{}/echo", server.uri()),
            body: Some(crate::model::Body::raw(
                crate::model::RawLanguage::Json,
                "{\"a\":1}",
            )),
            ..Default::default()
        };
        let out = send_doc(&server, &d, 1024).await;
        assert!(matches!(out.kind, SendKind::Ok));
        server.verify().await;
    }

    #[tokio::test]
    async fn invalid_url_is_failed_not_panic() {
        let built = BuiltRequest {
            method: reqwest::Method::GET,
            url: "http://[invalid".into(),
            headers: Vec::new(),
            body: PreparedBody::None,
            body_kind: "none",
            body_preview: None,
        };
        let client = build_client(&net()).unwrap();
        let out = send(built, client, 1024, CancellationToken::new(), &|_| {}).await;
        assert!(matches!(out.kind, SendKind::Failed { .. }));
    }

    #[test]
    fn decode_rules() {
        // UTF-8 校验
        let (binary, text) = decode_body("ok".as_bytes(), None);
        assert!(!binary);
        assert_eq!(text.as_deref(), Some("ok"));
        let (binary, text) = decode_body(&[0xFF, 0xFE, 0x00], None);
        assert!(binary);
        assert!(text.is_none());
        // 二进制 MIME
        let (binary, text) = decode_body(b"whatever", Some("image/png"));
        assert!(binary);
        assert!(text.is_none());
    }

    #[test]
    fn content_type_params() {
        let (mime, charset) = split_content_type("application/json; charset=\"utf-8\"");
        assert_eq!(mime.as_deref(), Some("application/json"));
        assert_eq!(charset.as_deref(), Some("utf-8"));
        let (mime, charset) = split_content_type("text/plain");
        assert_eq!(mime.as_deref(), Some("text/plain"));
        assert!(charset.is_none());
    }

    #[tokio::test]
    async fn auth_is_applied_in_real_request() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let d = RequestDoc {
            method: "GET".into(),
            url: server.uri(),
            ..Default::default()
        };
        let built = build_request(
            &d,
            &[],
            &crate::auth::auth_injection(&Auth::bearer("tok")),
            None,
        )
        .unwrap();
        assert!(built
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer tok"));
        let client = build_client(&net()).unwrap();
        let out = send(built, client, 1024, CancellationToken::new(), &|_| {}).await;
        assert!(matches!(out.kind, SendKind::Ok));
        server.verify().await;
    }
}
