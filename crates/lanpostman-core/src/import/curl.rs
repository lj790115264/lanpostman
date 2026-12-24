//! cURL 命令导入（LP2-20，技术文档 6.9）。
//!
//! 先按 shell 规则分词（单双引号、转义、行尾续行），再逐个识别标志；
//! 未识别的标志忽略并记问题，绝不 panic。解析结果是未保存的请求，
//! 由用户决定保存位置。

use crate::error::CoreError;
use crate::format::parse::ParseIssue;
use crate::model::{
    Auth, Body, BodyMode, FormDataRow, FormDataType, KeyValueRow, RawLanguage, RequestDoc,
    RequestSettings,
};

/// 解析结果：请求模型 + 问题列表。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurlImport {
    pub doc: RequestDoc,
    pub issues: Vec<ParseIssue>,
}

fn issue(code: &str, message: impl Into<String>) -> ParseIssue {
    ParseIssue {
        code: code.to_string(),
        path: String::new(),
        message: message.into(),
    }
}

/// shell 分词：单引号（字面）、双引号（含转义）、反斜杠转义、行尾续行。
fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_current = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                // 行尾续行符：吞掉换行；否则转义下一字符
                if chars.peek() == Some(&'\n') {
                    chars.next();
                } else if let Some(&next) = chars.peek() {
                    current.push(next);
                    chars.next();
                    has_current = true;
                }
            }
            '\'' => {
                // 单引号内无转义，直到下一个单引号
                while let Some(&nc) = chars.peek() {
                    chars.next();
                    if nc == '\'' {
                        break;
                    }
                    current.push(nc);
                }
                has_current = true;
            }
            '"' => {
                while let Some(nc) = chars.next() {
                    match nc {
                        '"' => break,
                        '\\' => {
                            if let Some(&e) = chars.peek() {
                                if matches!(e, '"' | '\\' | '$' | '`' | '\n') {
                                    chars.next();
                                    if e != '\n' {
                                        current.push(e);
                                    }
                                } else {
                                    current.push('\\');
                                }
                            }
                        }
                        _ => current.push(nc),
                    }
                }
                has_current = true;
            }
            c if c.is_whitespace() => {
                if has_current {
                    tokens.push(std::mem::take(&mut current));
                    has_current = false;
                }
            }
            c => {
                current.push(c);
                has_current = true;
            }
        }
    }
    if has_current {
        tokens.push(current);
    }
    tokens
}

/// 解析 cURL 命令（技术文档 6.9 的识别表）。
pub fn parse_curl(input: &str) -> Result<CurlImport, CoreError> {
    // 去掉 shell 提示符 `$ `
    let text = input.trim().trim_start_matches("$ ").trim();
    let tokens = tokenize(text);
    let mut iter = tokens.into_iter().peekable();
    match iter.next() {
        Some(first) if first.contains("curl") => {}
        _ => {
            return Err(CoreError::Validation(
                "请粘贴以 curl 开头的完整命令".to_string(),
            ))
        }
    }

    let mut doc = RequestDoc {
        method: "GET".to_string(),
        ..Default::default()
    };
    let mut issues: Vec<ParseIssue> = Vec::new();
    let mut headers: Vec<KeyValueRow> = Vec::new();
    let mut url: Option<String> = None;
    let mut data_parts: Vec<String> = Vec::new();
    let mut urlencoded_rows: Vec<KeyValueRow> = Vec::new();
    let mut form_rows: Vec<FormDataRow> = Vec::new();
    let mut json_flag = false;
    let mut has_data = false;
    let mut method = None;
    let mut head = false;

    while let Some(token) = iter.next() {
        // 长选项 --flag 或 --flag=value
        if let Some(rest) = token.strip_prefix("--") {
            let (flag, inline_value) = match rest.split_once('=') {
                Some((f, v)) => (f, Some(v.to_string())),
                None => (rest, None),
            };
            let take_value =
                |iter: &mut std::iter::Peekable<std::vec::IntoIter<String>>| -> Option<String> {
                    if let Some(v) = &inline_value {
                        return Some(v.clone());
                    }
                    match iter.peek() {
                        Some(v) if !v.starts_with('-') => iter.next(),
                        _ => None,
                    }
                };
            match flag {
                "url" => {
                    if let Some(v) = take_value(&mut iter) {
                        url = Some(v);
                    }
                }
                "request" => {
                    if let Some(v) = take_value(&mut iter) {
                        method = Some(v.to_uppercase());
                    }
                }
                "header" => {
                    if let Some(v) = take_value(&mut iter) {
                        add_header(&mut headers, &v, &mut issues);
                    }
                }
                "data" | "data-raw" | "data-binary" | "upload-file" => {
                    if let Some(v) = take_value(&mut iter) {
                        data_parts.push(v);
                        has_data = true;
                    }
                }
                "json" => {
                    if let Some(v) = take_value(&mut iter) {
                        data_parts.push(v);
                    }
                    json_flag = true;
                    has_data = true;
                }
                "data-urlencode" => {
                    if let Some(v) = take_value(&mut iter) {
                        urlencoded_rows.push(urlencoded_row(&v));
                        has_data = true;
                    }
                }
                "form" => {
                    if let Some(v) = take_value(&mut iter) {
                        if let Some(row) = form_row(&v, &mut issues) {
                            form_rows.push(row);
                        }
                        has_data = true;
                    }
                }
                "user" => {
                    if let Some(v) = take_value(&mut iter) {
                        doc.auth = Some(basic_auth(&v));
                    }
                }
                "cookie" => {
                    if let Some(v) = take_value(&mut iter) {
                        headers.push(KeyValueRow {
                            key: "Cookie".into(),
                            value: v,
                            ..Default::default()
                        });
                    }
                }
                "user-agent" => {
                    if let Some(v) = take_value(&mut iter) {
                        headers.push(KeyValueRow {
                            key: "User-Agent".into(),
                            value: v,
                            ..Default::default()
                        });
                    }
                }
                "referer" => {
                    if let Some(v) = take_value(&mut iter) {
                        headers.push(KeyValueRow {
                            key: "Referer".into(),
                            value: v,
                            ..Default::default()
                        });
                    }
                }
                "location" => {
                    doc.settings = Some(merge_settings(&doc.settings, |s| {
                        s.follow_redirects = Some(true);
                    }));
                }
                "insecure" => {
                    doc.settings = Some(merge_settings(&doc.settings, |s| {
                        s.ssl_verify = Some(false);
                    }));
                }
                "compressed" => {
                    // 压缩由 HTTP 客户端自动处理（技术文档 6.9）
                }
                "head" => head = true,
                other => {
                    // 未识别：跳过它可能的取值，避免误当 URL
                    let _ = take_value(&mut iter);
                    issues.push(issue(
                        "import.curl_flag_ignored",
                        format!("cURL 选项 --{other} 未识别，已忽略"),
                    ));
                }
            }
            continue;
        }
        // 短选项，可能是组合（如 -sS）
        if let Some(rest) = token.strip_prefix('-') {
            if !rest.is_empty() {
                let chars: Vec<char> = rest.chars().collect();
                let mut i = 0;
                while i < chars.len() {
                    let flag = chars[i];
                    i += 1;
                    // 带值的短选项：剩余字符是值，否则取下一个 token
                    let value_flag =
                        matches!(flag, 'X' | 'H' | 'd' | 'F' | 'u' | 'b' | 'A' | 'e' | 'o');
                    let mut taken: Option<String> = None;
                    if value_flag {
                        if i < chars.len() {
                            let v: String = chars[i..].iter().collect();
                            i = chars.len();
                            taken = Some(v);
                        } else {
                            taken = iter.next();
                        }
                    }
                    match flag {
                        'X' => {
                            if let Some(v) = taken {
                                method = Some(v.to_uppercase());
                            }
                        }
                        'H' => {
                            if let Some(v) = taken {
                                add_header(&mut headers, &v, &mut issues);
                            }
                        }
                        'd' => {
                            if let Some(v) = taken {
                                data_parts.push(v);
                                has_data = true;
                            }
                        }
                        'F' => {
                            if let Some(v) = taken {
                                if let Some(row) = form_row(&v, &mut issues) {
                                    form_rows.push(row);
                                }
                                has_data = true;
                            }
                        }
                        'u' => {
                            if let Some(v) = taken {
                                doc.auth = Some(basic_auth(&v));
                            }
                        }
                        'b' => {
                            if let Some(v) = taken {
                                headers.push(KeyValueRow {
                                    key: "Cookie".into(),
                                    value: v,
                                    ..Default::default()
                                });
                            }
                        }
                        'A' => {
                            if let Some(v) = taken {
                                headers.push(KeyValueRow {
                                    key: "User-Agent".into(),
                                    value: v,
                                    ..Default::default()
                                });
                            }
                        }
                        'e' => {
                            if let Some(v) = taken {
                                headers.push(KeyValueRow {
                                    key: "Referer".into(),
                                    value: v,
                                    ..Default::default()
                                });
                            }
                        }
                        'I' => head = true,
                        'L' => {
                            doc.settings = Some(merge_settings(&doc.settings, |s| {
                                s.follow_redirects = Some(true);
                            }));
                        }
                        'k' => {
                            doc.settings = Some(merge_settings(&doc.settings, |s| {
                                s.ssl_verify = Some(false);
                            }));
                        }
                        other => {
                            issues.push(issue(
                                "import.curl_flag_ignored",
                                format!("cURL 选项 -{other} 未识别，已忽略"),
                            ));
                        }
                    }
                }
                continue;
            }
        }
        // 位置参数：URL（取第一个）
        if url.is_none() {
            url = Some(token);
        }
    }

    // URL 与 query 表拆分（技术文档 6.9：url 与 query）
    let raw_url = url.ok_or_else(|| CoreError::Validation("命令里没有 URL".to_string()))?;
    let (base, query) = split_url_into_doc(&raw_url);
    doc.url = base;
    doc.query = query;

    // 方法：-X 优先；-I 其次；有请求体默认 POST（技术文档 6.9）
    doc.method = method
        .or(if head { Some("HEAD".to_string()) } else { None })
        .unwrap_or(if has_data {
            "POST".to_string()
        } else {
            "GET".to_string()
        });

    // 请求体
    if !form_rows.is_empty() {
        doc.body = Some(Body {
            mode: BodyMode::FormData,
            form_data: Some(form_rows),
            ..Default::default()
        });
    } else if !urlencoded_rows.is_empty() {
        doc.body = Some(Body {
            mode: BodyMode::Urlencoded,
            urlencoded: Some(urlencoded_rows),
            ..Default::default()
        });
    } else if has_data || json_flag {
        let text = data_parts.join("&");
        doc.body = Some(Body::raw(
            if json_flag {
                RawLanguage::Json
            } else {
                RawLanguage::Text
            },
            text,
        ));
        // curl -d 的默认 Content-Type
        if !json_flag && !has_header(&headers, "content-type") {
            headers.push(KeyValueRow {
                key: "Content-Type".into(),
                value: "application/x-www-form-urlencoded".into(),
                ..Default::default()
            });
        }
    }
    if json_flag && !has_header(&headers, "content-type") {
        headers.push(KeyValueRow {
            key: "Content-Type".into(),
            value: "application/json".into(),
            ..Default::default()
        });
    }
    doc.headers = headers;

    Ok(CurlImport { doc, issues })
}

fn has_header(headers: &[KeyValueRow], name: &str) -> bool {
    headers.iter().any(|h| h.key.eq_ignore_ascii_case(name))
}

fn add_header(headers: &mut Vec<KeyValueRow>, raw: &str, issues: &mut Vec<ParseIssue>) {
    match raw.split_once(':') {
        Some((k, v)) => headers.push(KeyValueRow {
            key: k.trim().to_string(),
            value: v.trim().to_string(),
            ..Default::default()
        }),
        None => issues.push(issue(
            "import.curl_header_ignored",
            format!("请求头“{raw}”缺少冒号，已忽略"),
        )),
    }
}

fn basic_auth(raw: &str) -> Auth {
    match raw.split_once(':') {
        Some((u, p)) => Auth::basic(u, p),
        None => Auth::basic(raw, ""),
    }
}

fn urlencoded_row(raw: &str) -> KeyValueRow {
    match raw.split_once('=') {
        Some((k, v)) => KeyValueRow {
            key: k.to_string(),
            value: v.to_string(),
            ..Default::default()
        },
        None => KeyValueRow {
            key: raw.to_string(),
            value: String::new(),
            ..Default::default()
        },
    }
}

fn form_row(raw: &str, issues: &mut Vec<ParseIssue>) -> Option<FormDataRow> {
    let (k, v) = raw.split_once('=')?;
    if let Some(file_with_mods) = v.strip_prefix('@') {
        // curl -F 的文件行也带 ;type=... 等修饰
        let file = match file_with_mods.split_once(';') {
            Some((f, modifiers)) => {
                issues.push(issue(
                    "import.curl_form_modifier_ignored",
                    format!("form 字段 {k} 的修饰参数“;{modifiers}”未识别，已忽略"),
                ));
                f
            }
            None => file_with_mods,
        };
        return Some(FormDataRow {
            key: k.to_string(),
            kind: FormDataType::File,
            src: Some(file.to_string()),
            ..Default::default()
        });
    }
    // curl -F 支持 k=text;type=... 等修饰；v1 只取值，修饰记问题
    let value = match v.split_once(';') {
        Some((value, modifiers)) => {
            issues.push(issue(
                "import.curl_form_modifier_ignored",
                format!("form 字段 {k} 的修饰参数“;{modifiers}”未识别，已忽略"),
            ));
            value.to_string()
        }
        None => v.to_string(),
    };
    Some(FormDataRow {
        key: k.to_string(),
        kind: FormDataType::Text,
        value: Some(value),
        ..Default::default()
    })
}

fn merge_settings(
    existing: &Option<RequestSettings>,
    apply: impl FnOnce(&mut RequestSettings),
) -> RequestSettings {
    let mut s = existing.unwrap_or_default();
    apply(&mut s);
    s
}

/// URL 里的 query 部分拆到参数表（第一个 `?` 之后，按 `&` 与第一个 `=`）。
fn split_url_into_doc(raw: &str) -> (String, Vec<KeyValueRow>) {
    match raw.split_once('?') {
        None => (raw.to_string(), Vec::new()),
        Some((base, qs)) => {
            if qs.is_empty() {
                return (raw.to_string(), Vec::new());
            }
            let rows = qs
                .split('&')
                .map(|seg| match seg.split_once('=') {
                    Some((k, v)) => KeyValueRow {
                        key: k.to_string(),
                        value: v.to_string(),
                        ..Default::default()
                    },
                    None => KeyValueRow {
                        key: seg.to_string(),
                        value: String::new(),
                        ..Default::default()
                    },
                })
                .collect();
            (base.to_string(), rows)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> CurlImport {
        parse_curl(input).expect("解析失败")
    }

    #[test]
    fn simple_get() {
        let out = parse("curl https://api.example.com/users");
        assert_eq!(out.doc.method, "GET");
        assert_eq!(out.doc.url, "https://api.example.com/users");
        assert!(out.doc.query.is_empty());
        assert!(out.issues.is_empty());
    }

    #[test]
    fn url_query_goes_to_params() {
        let out = parse("curl 'https://x.io/p?page=2&flag' --url 'https://x.io/p?page=2&flag'");
        assert_eq!(out.doc.url, "https://x.io/p");
        assert_eq!(out.doc.query.len(), 2);
        assert_eq!(out.doc.query[0].key, "page");
        assert_eq!(out.doc.query[0].value, "2");
        assert_eq!(out.doc.query[1].key, "flag");
        assert_eq!(out.doc.query[1].value, "");
    }

    #[test]
    fn quotes_and_continuation_and_escapes() {
        let input = "curl https://x.io \\\n  -H 'X-Token: abc 123' \\\n  -d \"{\\\"a\\\": 1}\"";
        let out = parse(input);
        assert_eq!(out.doc.method, "POST");
        assert_eq!(out.doc.headers[0].key, "X-Token");
        assert_eq!(out.doc.headers[0].value, "abc 123");
        let body = out.doc.body.unwrap().raw.unwrap().text;
        assert_eq!(body, "{\"a\": 1}");
    }

    #[test]
    fn user_flag_makes_basic_auth_not_header() {
        let out = parse("curl -u tom:secret https://x.io");
        assert_eq!(
            out.doc.auth,
            Some(Auth::basic("tom", "secret")),
            "-u 生成 Basic 认证而不是裸请求头（技术文档 6.9）"
        );
        assert!(out
            .doc
            .headers
            .iter()
            .all(|h| !h.key.eq_ignore_ascii_case("authorization")));
    }

    #[test]
    fn form_file_and_text() {
        let out = parse("curl -F name=tom -F 'avatar=@/tmp/a.png' https://x.io/upload");
        let rows = out.doc.body.unwrap().form_data.unwrap();
        assert_eq!(rows[0].key, "name");
        assert_eq!(rows[0].kind, FormDataType::Text);
        assert_eq!(rows[1].kind, FormDataType::File);
        assert_eq!(rows[1].src.as_deref(), Some("/tmp/a.png"));
        assert_eq!(out.doc.method, "POST");
    }

    #[test]
    fn json_flag_sets_method_body_and_content_type() {
        let out = parse("curl --json '{\"a\":1}' https://x.io/api");
        assert_eq!(out.doc.method, "POST");
        let body = out.doc.body.unwrap();
        assert_eq!(body.mode, BodyMode::Raw);
        assert_eq!(body.raw.unwrap().language, RawLanguage::Json);
        assert!(out
            .doc
            .headers
            .iter()
            .any(|h| h.key.eq_ignore_ascii_case("content-type") && h.value == "application/json"));
    }

    #[test]
    fn method_flags_and_body_defaults() {
        let out = parse("curl -X PUT -d 'x=1' https://x.io");
        assert_eq!(out.doc.method, "PUT");
        let out = parse("curl -I https://x.io");
        assert_eq!(out.doc.method, "HEAD");
        assert!(out.doc.body.is_none());
    }

    #[test]
    fn data_urlencode_becomes_urlencoded_body() {
        let out = parse("curl --data-urlencode 'q=白鹭 湖' https://x.io/search");
        let body = out.doc.body.unwrap();
        assert_eq!(body.mode, BodyMode::Urlencoded);
        assert_eq!(body.urlencoded.unwrap()[0].value, "白鹭 湖");
    }

    #[test]
    fn insecure_and_location_go_to_request_settings() {
        let out = parse("curl -k -L https://self-signed.local/x");
        let s = out.doc.settings.expect("settings");
        assert_eq!(s.ssl_verify, Some(false));
        assert_eq!(s.follow_redirects, Some(true));
    }

    #[test]
    fn cookie_and_agent_headers() {
        let out = parse("curl -b 'sid=1' -A 'lanpostman/1' -e https://ref.io https://x.io");
        assert!(out
            .doc
            .headers
            .iter()
            .any(|h| h.key == "Cookie" && h.value == "sid=1"));
        assert!(out
            .doc
            .headers
            .iter()
            .any(|h| h.key == "User-Agent" && h.value == "lanpostman/1"));
        assert!(out
            .doc
            .headers
            .iter()
            .any(|h| h.key == "Referer" && h.value == "https://ref.io"));
    }

    #[test]
    fn unknown_flags_are_ignored_with_issue() {
        let out = parse("curl --weird-flag value https://x.io -sS -o out.bin");
        assert_eq!(out.doc.url, "https://x.io");
        let codes: Vec<&str> = out.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains(&"import.curl_flag_ignored"), "{codes:?}");
    }

    #[test]
    fn shell_prompt_prefix_is_stripped() {
        let out = parse("$ curl https://x.io");
        assert_eq!(out.doc.url, "https://x.io");
    }

    #[test]
    fn header_without_colon_is_reported() {
        let out = parse("curl -H broken-header https://x.io");
        assert_eq!(out.issues[0].code, "import.curl_header_ignored");
    }

    #[test]
    fn non_curl_input_rejected() {
        assert!(parse_curl("GET https://x.io").is_err());
        assert!(parse_curl("").is_err());
    }

    #[test]
    fn combined_short_flags() {
        let out = parse("curl -sSk https://x.io");
        assert_eq!(out.doc.settings.unwrap().ssl_verify, Some(false));
    }

    #[test]
    fn form_modifier_reported() {
        let out = parse("curl -F 'file=@a.png;type=image/png' https://x.io");
        let rows = out.doc.body.unwrap().form_data.unwrap();
        assert_eq!(rows[0].src.as_deref(), Some("a.png"));
        assert!(out
            .issues
            .iter()
            .any(|i| i.code == "import.curl_form_modifier_ignored"));
    }
}
