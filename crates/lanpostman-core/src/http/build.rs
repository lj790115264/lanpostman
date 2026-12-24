//! 请求构造（LP2-05，技术文档 6.4）。
//!
//! 输入是变量解析后的请求模板、解析后的有效认证与有效请求头，
//! 输出实际请求：编码后的 URL、请求头（认证注入覆盖同名项）、
//! 自动 Content-Type、三种请求体。文件字段在此读取文件。

use std::path::Path;

use crate::auth::AuthInjection;
use crate::error::CoreError;
use crate::model::{BodyMode, FormDataType, KeyValueRow, RawLanguage, RequestDoc};
use crate::url::encode_url_component;

/// 构造好的请求体。multipart 用 `RequestBuilder::multipart` 发送。
#[derive(Debug)]
pub enum PreparedBody {
    None,
    Bytes(Vec<u8>),
    Multipart(reqwest::multipart::Form),
}

/// 实际请求（技术文档 6.5 的 actualRequest，S5 视图的数据来源）。
#[derive(Debug)]
pub struct BuiltRequest {
    pub method: reqwest::Method,
    pub url: String,
    /// 最终请求头（含认证注入后的结果）。
    pub headers: Vec<(String, String)>,
    pub body: PreparedBody,
    pub body_kind: &'static str,
    /// 请求体摘要（actualRequest 视图展示用，超长截断）。
    pub body_preview: Option<String>,
}

const PREVIEW_MAX_CHARS: usize = 4096;

fn truncate_preview(text: &str) -> String {
    if text.chars().count() > PREVIEW_MAX_CHARS {
        let head: String = text.chars().take(PREVIEW_MAX_CHARS).collect();
        format!("{head}\n…（已截断）")
    } else {
        text.to_string()
    }
}

/// 构造实际请求（技术文档 6.4）。
///
/// `request` 的字段应已完成变量解析；`headers` 是认证/请求头继承合并
/// 后的启用的行；`auth` 是解析后的有效认证；`request_dir` 用于解析
/// form-data 文件字段的相对路径。
pub fn build_request(
    request: &RequestDoc,
    headers: &[KeyValueRow],
    auth_injection: &AuthInjection,
    request_dir: Option<&Path>,
) -> Result<BuiltRequest, CoreError> {
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| CoreError::Validation(format!("非法的 HTTP 方法：{}", request.method)))?;

    // URL：base + 编码后的启用的 query + 认证注入的 query 参数
    let mut params: Vec<(String, String)> = request
        .query
        .iter()
        .filter(|r| !r.disabled)
        .map(|r| (r.key.clone(), r.value.clone()))
        .collect();
    for (k, v) in &auth_injection.query {
        params.push((k.clone(), v.clone()));
    }
    let base = request.url.trim().to_string();
    if base.is_empty() {
        return Err(CoreError::Validation("URL 为空".to_string()));
    }
    let url = if params.is_empty() {
        base.clone()
    } else {
        let qs = params
            .iter()
            .map(|(k, v)| format!("{}={}", encode_url_component(k), encode_url_component(v)))
            .collect::<Vec<_>>()
            .join("&");
        let sep = if base.contains('?') { '&' } else { '?' };
        format!("{base}{sep}{qs}")
    };
    reqwest::Url::parse(&url).map_err(|_| CoreError::Validation(format!("URL 非法：{url}")))?;

    // 请求头：用户行 + 认证注入（同名覆盖，不区分大小写）
    let mut final_headers: Vec<(String, String)> = headers
        .iter()
        .filter(|r| !r.disabled)
        .map(|r| (r.key.clone(), r.value.clone()))
        .collect();
    for (k, v) in &auth_injection.headers {
        match final_headers
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(k))
        {
            Some(slot) => slot.1 = v.clone(),
            None => final_headers.push((k.clone(), v.clone())),
        }
    }

    let has_content_type = final_headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));

    // 请求体
    let head = request.method == "HEAD";
    let (body, body_kind, body_preview) = match &request.body {
        None => (PreparedBody::None, "none", None),
        Some(b) if head || b.mode == BodyMode::None => (PreparedBody::None, "none", None),
        Some(b) => build_body(b, request_dir, has_content_type)?,
    };
    let body_kind_static: &'static str = body_kind;

    // 自动 Content-Type（用户已设置时不覆盖；multipart 由库生成）
    if !has_content_type && matches!(body, PreparedBody::Bytes(_)) {
        let ct = match &request.body {
            Some(b) => match b.mode {
                BodyMode::Raw => match b.raw.as_ref().map(|r| r.language) {
                    Some(RawLanguage::Json) => Some("application/json"),
                    Some(RawLanguage::Xml) => Some("application/xml"),
                    Some(RawLanguage::Html) => Some("text/html"),
                    Some(RawLanguage::JavaScript) => Some("text/javascript"),
                    _ => Some("text/plain"),
                },
                BodyMode::Urlencoded => Some("application/x-www-form-urlencoded"),
                _ => None,
            },
            None => None,
        };
        if let Some(ct) = ct {
            final_headers.push(("Content-Type".to_string(), ct.to_string()));
        }
    }

    Ok(BuiltRequest {
        method,
        url,
        headers: final_headers,
        body,
        body_kind: body_kind_static,
        body_preview,
    })
}

fn build_body(
    body: &crate::model::Body,
    request_dir: Option<&Path>,
    has_content_type: bool,
) -> Result<(PreparedBody, &'static str, Option<String>), CoreError> {
    match body.mode {
        BodyMode::None => Ok((PreparedBody::None, "none", None)),
        BodyMode::Raw => {
            let text = body
                .raw
                .as_ref()
                .map(|r| r.text.clone())
                .unwrap_or_default();
            Ok((
                PreparedBody::Bytes(text.clone().into_bytes()),
                "raw",
                Some(truncate_preview(&text)),
            ))
        }
        BodyMode::Urlencoded => {
            let rows = body.urlencoded.as_deref().unwrap_or(&[]);
            let encoded = rows
                .iter()
                .filter(|r| !r.disabled)
                .map(|r| {
                    format!(
                        "{}={}",
                        encode_url_component(&r.key),
                        encode_url_component(&r.value)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            Ok((
                PreparedBody::Bytes(encoded.clone().into_bytes()),
                "urlencoded",
                Some(truncate_preview(&encoded)),
            ))
        }
        BodyMode::FormData => {
            let rows = body.form_data.as_deref().unwrap_or(&[]);
            let mut form = reqwest::multipart::Form::new();
            let mut preview_lines = Vec::new();
            for row in rows.iter().filter(|r| !r.disabled) {
                match row.kind {
                    FormDataType::Text => {
                        let value = row.value.clone().unwrap_or_default();
                        preview_lines.push(format!("{}: text={}", row.key, value));
                        form = form.part(row.key.clone(), reqwest::multipart::Part::text(value));
                    }
                    FormDataType::File => {
                        let src = row.src.clone().unwrap_or_default();
                        let path = resolve_file_path(request_dir, &src)?;
                        let bytes = std::fs::read(&path).map_err(|e| {
                            CoreError::NotFound(format!(
                                "文件字段 {} 的文件不存在（{}）：{e}",
                                row.key,
                                path.display()
                            ))
                        })?;
                        let file_name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".to_string());
                        let mime = mime_guess::from_path(&path)
                            .first_or_octet_stream()
                            .to_string();
                        preview_lines.push(format!("{}: file={}", row.key, path.display()));
                        form = form.part(
                            row.key.clone(),
                            reqwest::multipart::Part::bytes(bytes)
                                .file_name(file_name)
                                .mime_str(&mime)
                                .map_err(|e| {
                                    CoreError::Validation(format!("文件 MIME 无效：{e}"))
                                })?,
                        );
                    }
                }
            }
            let _ = has_content_type; // multipart 的 Content-Type 由库自动生成
            let preview = if preview_lines.is_empty() {
                None
            } else {
                Some(truncate_preview(&preview_lines.join("\n")))
            };
            Ok((PreparedBody::Multipart(form), "form-data", preview))
        }
    }
}

/// 文件路径：相对路径相对于请求文件所在目录（技术文档 5.2）。
fn resolve_file_path(
    request_dir: Option<&Path>,
    src: &str,
) -> Result<std::path::PathBuf, CoreError> {
    let p = Path::new(src.trim());
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    match request_dir {
        Some(dir) => Ok(dir.join(p)),
        None => Err(CoreError::Validation(format!(
            "文件字段使用相对路径 {src}，但请求尚未保存到文件"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::auth_injection;
    use crate::model::{Auth, Body, KeyValueRow, RawLanguage};
    use std::fs;

    fn rows(pairs: &[(&str, &str)]) -> Vec<KeyValueRow> {
        pairs
            .iter()
            .map(|(k, v)| KeyValueRow {
                key: k.to_string(),
                value: v.to_string(),
                ..Default::default()
            })
            .collect()
    }

    fn build(doc: &RequestDoc, headers: &[KeyValueRow], auth: &Auth) -> BuiltRequest {
        build_request(doc, headers, &auth_injection(auth), None).expect("构造失败")
    }

    #[test]
    fn query_is_percent_encoded_and_appended() {
        let doc = RequestDoc {
            url: "https://x.io/p".into(),
            query: rows(&[("a b", "1 2"), ("中", "%20kept"), ("flag", "")]),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        assert_eq!(
            built.url,
            "https://x.io/p?a%20b=1%202&%E4%B8%AD=%20kept&flag="
        );
    }

    #[test]
    fn apikey_query_param_is_appended_encoded() {
        let doc = RequestDoc {
            url: "https://x.io/p".into(),
            ..Default::default()
        };
        let auth = Auth::apikey("api key", "v alue", crate::model::ApiKeyIn::Query);
        let built = build(&doc, &[], &auth);
        assert_eq!(built.url, "https://x.io/p?api%20key=v%20alue");
    }

    #[test]
    fn url_is_required() {
        let doc = RequestDoc::default();
        let e = build_request(&doc, &[], &AuthInjection::default(), None).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn invalid_url_is_validation_error() {
        let doc = RequestDoc {
            url: "not a url".into(),
            ..Default::default()
        };
        let e = build_request(&doc, &[], &crate::auth::AuthInjection::default(), None).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn auth_header_overrides_user_same_name_case_insensitive() {
        let doc = RequestDoc {
            url: "https://x.io".into(),
            ..Default::default()
        };
        let headers = rows(&[("authorization", "Bearer user-token"), ("X-Other", "1")]);
        let built = build(&doc, &headers, &Auth::bearer("resolved-token"));
        let auth_header = built
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .expect("Authorization");
        assert_eq!(auth_header.1, "Bearer resolved-token");
        assert_eq!(built.headers.len(), 2, "覆盖原位，不新增");
    }

    #[test]
    fn content_type_auto_by_language_and_not_overriding_user() {
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body::raw(RawLanguage::Json, "{}")),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        assert!(built
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "application/json"));

        let doc = RequestDoc {
            url: "https://x.io".into(),
            headers: rows(&[("Content-Type", "application/vnd.api+json")]),
            body: Some(Body::raw(RawLanguage::Json, "{}")),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        assert_eq!(
            built
                .headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .count(),
            1,
            "用户设置的不覆盖也不重复"
        );
    }

    #[test]
    fn urlencoded_body_is_encoded() {
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body {
                mode: BodyMode::Urlencoded,
                urlencoded: Some(rows(&[("a b", "1&2"), ("k", "v")])),
                ..Default::default()
            }),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        match &built.body {
            PreparedBody::Bytes(b) => assert_eq!(b, b"a%20b=1%262&k=v"),
            other => panic!("{other:?}"),
        }
        assert!(built
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type")
                && v == "application/x-www-form-urlencoded"));
    }

    #[test]
    fn head_has_no_body() {
        let doc = RequestDoc {
            method: "HEAD".into(),
            url: "https://x.io".into(),
            body: Some(Body::raw(RawLanguage::Text, "x")),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        assert!(matches!(built.body, PreparedBody::None));
    }

    #[test]
    fn form_data_file_missing_is_not_found_error() {
        let tmp = tempfile::tempdir().unwrap();
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body {
                mode: BodyMode::FormData,
                form_data: Some(vec![crate::model::FormDataRow {
                    key: "avatar".into(),
                    kind: FormDataType::File,
                    src: Some("missing.png".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let e = build_request(&doc, &[], &AuthInjection::default(), Some(tmp.path())).unwrap_err();
        assert!(matches!(e, CoreError::NotFound(_)), "{e:?}");
    }

    #[test]
    fn form_data_file_relative_to_request_dir() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "hello").unwrap();
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body {
                mode: BodyMode::FormData,
                form_data: Some(vec![
                    crate::model::FormDataRow {
                        key: "name".into(),
                        kind: FormDataType::Text,
                        value: Some("tom".into()),
                        ..Default::default()
                    },
                    crate::model::FormDataRow {
                        key: "file".into(),
                        kind: FormDataType::File,
                        src: Some("a.txt".into()),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let built = build_request(&doc, &[], &AuthInjection::default(), Some(tmp.path())).unwrap();
        assert!(matches!(built.body, PreparedBody::Multipart(_)));
        assert!(built
            .body_preview
            .as_deref()
            .unwrap()
            .contains("file: file="));
        assert!(
            built
                .headers
                .iter()
                .all(|(k, _)| !k.eq_ignore_ascii_case("content-type")),
            "multipart 的 Content-Type 由库生成"
        );
    }

    #[test]
    fn body_preview_truncates_long_text() {
        let long = "x".repeat(10000);
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body::raw(RawLanguage::Text, long.clone())),
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        let preview = built.body_preview.unwrap();
        assert!(preview.chars().count() < 4200);
        assert!(preview.contains("已截断"));
        // 原始请求体不被截断
        match &built.body {
            PreparedBody::Bytes(b) => assert_eq!(b.len(), 10000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn disabled_rows_are_skipped() {
        let doc = RequestDoc {
            url: "https://x.io".into(),
            query: vec![KeyValueRow {
                key: "hidden".into(),
                value: "1".into(),
                disabled: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let built = build(&doc, &[], &Auth::default());
        assert_eq!(built.url, "https://x.io");
    }

    #[test]
    fn relative_file_without_saved_request_is_validation_error() {
        let doc = RequestDoc {
            url: "https://x.io".into(),
            body: Some(Body {
                mode: BodyMode::FormData,
                form_data: Some(vec![crate::model::FormDataRow {
                    key: "f".into(),
                    kind: FormDataType::File,
                    src: Some("a.txt".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let e = build_request(&doc, &[], &AuthInjection::default(), None).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }
}
