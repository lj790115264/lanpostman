//! cURL 导出（LP5-07，技术文档 6.10）。
//!
//! 生成的命令在 Git Bash / POSIX shell 里可直接执行：所有值用单引号
//! 包裹，值里的单引号转义为 `'\''`。`{{变量}}` 原样保留。

use crate::model::{AuthType, BodyMode, FormDataType, RequestDoc};

/// 把请求导出成 cURL 命令（多行，行尾续行符 `\`）。
pub fn export_curl(doc: &RequestDoc) -> String {
    let mut parts: Vec<String> = Vec::new();

    // URL
    parts.push(shell_quote(&doc.url));

    // 方法（GET 是 curl 默认，不写 -X）
    if !doc.method.eq_ignore_ascii_case("GET") {
        parts.push(format!("-X {}", doc.method.to_ascii_uppercase()));
    }

    // 请求头
    for h in &doc.headers {
        if h.disabled || h.key.is_empty() {
            continue;
        }
        parts.push(format!(
            "-H {}",
            shell_quote(&format!("{}: {}", h.key, h.value))
        ));
    }

    // 认证（6.9 的 cURL 表：basic → -u；bearer → Authorization 头；
    // apikey → header/query 形式）
    match doc.auth.as_ref().map(|a| a.kind) {
        Some(AuthType::Basic) => {
            if let Some(b) = &doc.auth.as_ref().unwrap().basic {
                parts.push(format!(
                    "--user {}",
                    shell_quote(&format!("{}:{}", b.username, b.password))
                ));
            }
        }
        Some(AuthType::Bearer) => {
            if let Some(b) = &doc.auth.as_ref().unwrap().bearer {
                parts.push(format!(
                    "-H {}",
                    shell_quote(&format!("Authorization: Bearer {}", b.token))
                ));
            }
        }
        Some(AuthType::ApiKey) => {
            if let Some(k) = &doc.auth.as_ref().unwrap().apikey {
                match k.in_ {
                    crate::model::ApiKeyIn::Header => {
                        parts.push(format!(
                            "-H {}",
                            shell_quote(&format!("{}: {}", k.key, k.value))
                        ));
                    }
                    crate::model::ApiKeyIn::Query => {
                        parts.push("-G".to_string());
                        parts.push(format!(
                            "--data-urlencode {}",
                            shell_quote(&format!("{}={}", k.key, k.value))
                        ));
                    }
                }
            }
        }
        _ => {}
    }

    // 请求体
    if let Some(body) = &doc.body {
        match body.mode {
            BodyMode::Raw => {
                if let Some(raw) = &body.raw {
                    if !raw.text.is_empty() {
                        parts.push(format!("--data-raw {}", shell_quote(&raw.text)));
                    }
                }
            }
            BodyMode::Urlencoded => {
                for row in body.urlencoded.iter().flatten() {
                    if row.disabled {
                        continue;
                    }
                    parts.push(format!(
                        "--data-urlencode {}",
                        shell_quote(&format!("{}={}", row.key, row.value))
                    ));
                }
            }
            BodyMode::FormData => {
                for row in body.form_data.iter().flatten() {
                    if row.disabled {
                        continue;
                    }
                    let value = match row.kind {
                        FormDataType::File => {
                            format!("@{}", row.src.as_deref().unwrap_or(""))
                        }
                        FormDataType::Text => row.value.clone().unwrap_or_default(),
                    };
                    parts.push(format!(
                        "-F {}",
                        shell_quote(&format!("{}={}", row.key, value))
                    ));
                }
            }
            BodyMode::None => {}
        }
    }

    // 请求级设置覆盖
    if let Some(settings) = &doc.settings {
        if settings.follow_redirects == Some(true) {
            parts.push("--location".to_string());
        }
        if settings.ssl_verify == Some(false) {
            parts.push("--insecure".to_string());
        }
    }

    // 组装：curl 'url' \\\n  flag ...
    let mut out = String::from("curl");
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            out.push(' ');
            out.push_str(part);
        } else {
            out.push_str(" \\\n  ");
            out.push_str(part);
        }
    }
    out
}

/// POSIX 单引号包裹：值里的 `'` 转义为 `'\''`。
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Auth, BasicAuth, BearerAuth, Body, RawLanguage};

    #[test]
    fn simple_get() {
        let doc = RequestDoc {
            method: "GET".into(),
            url: "https://{{baseUrl}}/users?page=1".into(),
            ..Default::default()
        };
        let out = export_curl(&doc);
        assert!(out.starts_with("curl 'https://{{baseUrl}}/users?page=1'"));
        assert!(!out.contains("-X"), "GET 不写 -X");
    }

    #[test]
    fn post_with_headers_and_raw_body() {
        let doc = RequestDoc {
            method: "POST".into(),
            url: "http://x/api".into(),
            headers: vec![crate::model::KeyValueRow {
                key: "Content-Type".into(),
                value: "application/json".into(),
                ..Default::default()
            }],
            body: Some(Body::raw(RawLanguage::Json, "{\"name\": \"tom\"}")),
            ..Default::default()
        };
        let out = export_curl(&doc);
        assert!(out.contains("-X POST"));
        assert!(out.contains("-H 'Content-Type: application/json'"));
        assert!(out.contains("--data-raw '{\"name\": \"tom\"}'"));
    }

    #[test]
    fn single_quotes_escaped() {
        let doc = RequestDoc {
            method: "POST".into(),
            url: "http://x".into(),
            body: Some(Body::raw(RawLanguage::Text, "it's ok")),
            ..Default::default()
        };
        let out = export_curl(&doc);
        assert!(out.contains(r#"'\''"#), "{out}");
        // 标志与值在同一行（可执行的形态）
        assert!(
            !out.lines().any(|l| l.trim().eq("--data-raw")),
            "标志不能独占一行：{out}"
        );
    }

    #[test]
    fn auth_forms() {
        let basic_doc = RequestDoc {
            url: "http://x".into(),
            auth: Some(Auth {
                kind: AuthType::Basic,
                basic: Some(BasicAuth {
                    username: "u".into(),
                    password: "p'w".into(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = export_curl(&basic_doc);
        assert!(out.contains(r"--user 'u:p'\''w'"), "{out}");

        let bearer_doc = RequestDoc {
            url: "http://x".into(),
            auth: Some(Auth {
                kind: AuthType::Bearer,
                bearer: Some(BearerAuth {
                    token: "tok".into(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = export_curl(&bearer_doc);
        assert!(out.contains("-H 'Authorization: Bearer tok'"));
    }

    #[test]
    fn settings_flags_and_urlencoded_and_formdata() {
        let doc = RequestDoc {
            url: "http://x".into(),
            settings: Some(crate::model::RequestSettings {
                follow_redirects: Some(true),
                ssl_verify: Some(false),
                ..Default::default()
            }),
            body: Some(Body {
                mode: BodyMode::Urlencoded,
                urlencoded: Some(vec![crate::model::KeyValueRow {
                    key: "user".into(),
                    value: "tom".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = export_curl(&doc);
        assert!(out.contains("--location"));
        assert!(out.contains("--insecure"));
        assert!(out.contains("--data-urlencode 'user=tom'"));

        let doc = RequestDoc {
            url: "http://x".into(),
            body: Some(Body {
                mode: BodyMode::FormData,
                form_data: Some(vec![crate::model::FormDataRow {
                    key: "file".into(),
                    kind: FormDataType::File,
                    src: Some("pic.png".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = export_curl(&doc);
        assert!(out.contains("-F 'file=@pic.png'"));
    }
}
