//! 日志脱敏（技术文档 9.3）。
//!
//! `Authorization`、`Proxy-Authorization`、`Cookie`、`Set-Cookie`
//! 的值不写入日志；代理 URL 的密码同理（技术文档 6.12）。

/// 请求头名是否敏感。判断不区分大小写，允许首尾空白。
pub fn is_sensitive_header(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "authorization" | "proxy-authorization" | "cookie" | "set-cookie"
    )
}

/// 按请求头名决定值的记录形式：敏感头返回占位符。
pub fn redact_header(name: &str, value: &str) -> String {
    if is_sensitive_header(name) {
        "[REDACTED]".to_string()
    } else {
        value.to_string()
    }
}

/// 代理 URL 的密码脱敏：`http://user:secret@host` → `http://user:[REDACTED]@host`。
/// 没有 `scheme://` 前缀或不含密码时原样返回。
pub fn redact_proxy_url(url: &str) -> String {
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (s, r),
        None => return url.to_string(),
    };
    let (authority, tail) = match rest.split_once('/') {
        Some((a, t)) => (a, Some(t)),
        None => (rest, None),
    };
    let text = match authority.split_once('@') {
        Some((userinfo, host)) => match userinfo.split_once(':') {
            Some((user, _)) => format!("{scheme}://{user}:[REDACTED]@{host}"),
            None => url.to_string(),
        },
        None => url.to_string(),
    };
    match tail {
        Some(t) => format!("{text}/{t}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_headers_cover_the_documented_set() {
        for name in [
            "Authorization",
            "proxy-authorization",
            "Cookie",
            "SET-COOKIE",
        ] {
            assert!(is_sensitive_header(name), "{name}");
        }
        for name in ["Content-Type", "X-Api-Key", "Accept"] {
            assert!(!is_sensitive_header(name), "{name}");
        }
    }

    #[test]
    fn redact_header_only_masks_sensitive_values() {
        assert_eq!(redact_header("Authorization", "Bearer abc"), "[REDACTED]");
        assert_eq!(
            redact_header("Content-Type", "application/json"),
            "application/json"
        );
    }

    #[test]
    fn redact_proxy_url_masks_password_only() {
        assert_eq!(
            redact_proxy_url("http://tom:secret@proxy.corp:8080"),
            "http://tom:[REDACTED]@proxy.corp:8080"
        );
        assert_eq!(
            redact_proxy_url("http://proxy.corp:8080"),
            "http://proxy.corp:8080"
        );
        assert_eq!(
            redact_proxy_url("socks5://u:p@h/a"),
            "socks5://u:[REDACTED]@h/a"
        );
        assert_eq!(redact_proxy_url("no-scheme"), "no-scheme");
    }
}
