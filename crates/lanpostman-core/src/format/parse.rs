//! YAML 文件读取（技术文档 5.7，LP1-02）。
//!
//! 使用 yaml-rust2 解析（选型变更见技术文档第 3 章），做宽松转换：
//! 字符串字段接受任何标量（取其文本），未知字段原样保留，
//! 未知枚举值保存在 `unknownAuth` / `unknownBody` 并产生问题报告。
//! 语法错误的行号列号来自扫描器；转换错误只带字段路径。

use crate::error::CoreError;
use crate::model::{
    ApiKeyAuth, ApiKeyIn, AssertOp, AssertRule, AssertTarget, Auth, AuthType, Body, BodyMode,
    CollectionDoc, EnvironmentDoc, ExtractRule, ExtractScope, FolderDoc, FormDataRow, FormDataType,
    KeyValueRow, PostmanMeta, RawBody, RawLanguage, RequestDoc, RequestSettings, VarFileKind,
    CURRENT_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use yaml_rust2::yaml::{Hash, Yaml};
use yaml_rust2::{ScanError, YamlLoader};

/// 一次成功解析附带的问题列表（技术文档 5.7：未知枚举值作为问题报告）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseIssue {
    pub code: String,
    pub path: String,
    pub message: String,
}

/// 解析结果：文档模型 + 问题列表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed<T> {
    pub doc: T,
    pub issues: Vec<ParseIssue>,
}

impl<T> Parsed<T> {
    fn new(doc: T, issues: Vec<ParseIssue>) -> Self {
        Self { doc, issues }
    }
}

fn parse_err(message: impl Into<String>, path: Option<&str>) -> CoreError {
    CoreError::ParseError {
        message: message.into(),
        path: path.map(str::to_string),
        line: None,
        column: None,
    }
}

fn scan_err(e: ScanError, path: Option<&str>) -> CoreError {
    CoreError::ParseError {
        message: e.to_string(),
        path: path.map(str::to_string),
        line: Some(e.marker().line() as u32),
        // 标记的列从 0 起，报告时转成 1 起
        column: Some(e.marker().col() as u32 + 1),
    }
}

/// 解析并要求恰好一个文档（技术文档 5.7：多个文档按解析失败处理）。
fn single_root(text: &str, path: Option<&str>) -> Result<Yaml, CoreError> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| scan_err(e, path))?;
    match docs.len() {
        0 => Err(parse_err("文件为空", path)),
        1 => Ok(docs.into_iter().next().expect("长度为 1")),
        _ => Err(parse_err("一个文件只能包含一个 YAML 文档", path)),
    }
}

fn as_mapping<'a>(doc: &'a Yaml, path: Option<&str>) -> Result<&'a Hash, CoreError> {
    doc.as_hash()
        .ok_or_else(|| parse_err("根节点必须是映射", path))
}

/// 标量的文本形式（技术文档 5.7 宽松转换：数字、布尔、空值按文本当字符串）。
fn scalar_text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Real(s) => Some(s.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        Yaml::Null => Some(String::new()),
        // 别名引用由加载器解析；走到这里说明指向了非标量
        Yaml::Alias(_) | Yaml::BadValue => None,
        _ => None,
    }
}

fn loose_string(v: &Yaml, what: &str, path: &str) -> Result<String, CoreError> {
    scalar_text(v).ok_or_else(|| parse_err(format!("{what} 必须是标量"), Some(path)))
}

fn opt_loose_string(v: Option<&Yaml>, what: &str, path: &str) -> Result<Option<String>, CoreError> {
    match v {
        None | Some(Yaml::Null) => Ok(None),
        Some(v) => loose_string(v, what, path).map(Some),
    }
}

/// 布尔字段只接受 true / false（技术文档 5.7）。
fn strict_bool(v: &Yaml, what: &str, path: &str) -> Result<bool, CoreError> {
    match v {
        Yaml::Boolean(b) => Ok(*b),
        _ => Err(parse_err(
            format!("{what} 必须是 true 或 false"),
            Some(path),
        )),
    }
}

fn opt_strict_bool(v: Option<&Yaml>, what: &str, path: &str) -> Result<Option<bool>, CoreError> {
    match v {
        None | Some(Yaml::Null) => Ok(None),
        Some(v) => strict_bool(v, what, path).map(Some),
    }
}

/// 整数字段也接受字符串形式的数字（技术文档 5.7）。
fn loose_u32(v: &Yaml, what: &str, path: &str) -> Result<u32, CoreError> {
    let text = loose_string(v, what, path)?;
    text.parse::<u32>()
        .map_err(|_| parse_err(format!("{what} 必须是整数"), Some(path)))
}

fn get_field<'a>(map: &'a Hash, key: &str) -> Option<&'a Yaml> {
    map.iter()
        .find(|(k, _)| scalar_text(k).as_deref() == Some(key))
        .map(|(_, v)| v)
}

/// 把 YAML 值转成 JSON 值，用于保存未知字段（技术文档 5.1）。
fn yaml_to_json(v: &Yaml) -> Value {
    match v {
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Real(s) => s
            .parse::<f64>()
            .map(Value::from)
            .unwrap_or(Value::String(s.clone())),
        Yaml::Integer(i) => Value::from(*i),
        Yaml::Boolean(b) => Value::from(*b),
        Yaml::Null => Value::Null,
        Yaml::Array(a) => Value::Array(a.iter().map(yaml_to_json).collect()),
        Yaml::Hash(h) => {
            let mut obj = serde_json::Map::new();
            for (k, val) in h {
                let key = scalar_text(k).unwrap_or_else(|| "<非标量键>".to_string());
                obj.insert(key, yaml_to_json(val));
            }
            Value::Object(obj)
        }
        Yaml::BadValue | Yaml::Alias(_) => Value::Null,
    }
}

/// 收集未知字段；非标量键产生问题并跳过（技术文档 5.1：未知字段原样保留）。
fn collect_extra(
    map: &Hash,
    known: &[&str],
    path_prefix: &str,
    issues: &mut Vec<ParseIssue>,
) -> BTreeMap<String, Value> {
    let mut extra = BTreeMap::new();
    for (k, v) in map {
        match scalar_text(k) {
            Some(key) if !known.contains(&key.as_str()) => {
                extra.insert(key, yaml_to_json(v));
            }
            Some(_) => {}
            None => issues.push(ParseIssue {
                code: "non_scalar_key".to_string(),
                path: path_prefix.to_string(),
                message: "映射的键必须是标量，已跳过该项".to_string(),
            }),
        }
    }
    extra
}

// ---------- 表格行 ----------

fn parse_kv_rows(v: &Yaml, what: &str, path: &str) -> Result<Vec<KeyValueRow>, CoreError> {
    let arr = v
        .as_vec()
        .ok_or_else(|| parse_err(format!("{what} 必须是序列"), Some(path)))?;
    let mut rows = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let item_path = format!("{path}[{i}]");
        let h = item
            .as_hash()
            .ok_or_else(|| parse_err(format!("{item_path} 必须是映射"), Some(&item_path)))?;
        rows.push(KeyValueRow {
            key: match get_field(h, "key") {
                Some(v) => loose_string(v, "key", &item_path)?,
                None => String::new(),
            },
            value: match get_field(h, "value") {
                Some(v) => loose_string(v, "value", &item_path)?,
                None => String::new(),
            },
            disabled: match get_field(h, "disabled") {
                Some(v) => strict_bool(v, "disabled", &item_path)?,
                None => false,
            },
            description: opt_loose_string(get_field(h, "description"), "description", &item_path)?,
        });
    }
    Ok(rows)
}

// ---------- 认证 ----------

enum AuthParse {
    Known(Auth),
    Unknown(Value),
}

fn parse_auth(v: &Yaml, path: &str, issues: &mut Vec<ParseIssue>) -> Result<AuthParse, CoreError> {
    let h = v
        .as_hash()
        .ok_or_else(|| parse_err("auth 必须是映射", Some(path)))?;
    let type_path = format!("{path}.type");
    let type_text = match get_field(h, "type") {
        Some(t) => loose_string(t, "auth.type", &type_path)?,
        None => return Err(parse_err("auth 缺少 type 字段", Some(&type_path))),
    };
    let kind = match type_text.as_str() {
        "inherit" => AuthType::Inherit,
        "none" => AuthType::None,
        "basic" => AuthType::Basic,
        "bearer" => AuthType::Bearer,
        "apikey" => AuthType::ApiKey,
        // 技术文档 5.7：未知的枚举值保存原值并报告
        _ => {
            issues.push(ParseIssue {
                code: "auth_type_unknown".to_string(),
                path: type_path.clone(),
                message: format!(
                    "认证类型“{type_text}”不受支持，已按继承处理，原定义保存在 unknownAuth"
                ),
            });
            return Ok(AuthParse::Unknown(yaml_to_json(v)));
        }
    };
    let sub = |field: &str| get_field(h, field);
    // 读取嵌套的凭据子映射（如 `bearer: { token: … }`）里的标量字段
    let nested = |field: &str, key: &str| -> Option<&Yaml> {
        sub(field)
            .and_then(|m| m.as_hash())
            .and_then(|mh| get_field(mh, key))
    };
    let nested_text = |field: &str, key: &str, what: &str| -> Result<String, CoreError> {
        match nested(field, key) {
            Some(v) => loose_string(v, what, &format!("{path}.{field}.{key}")),
            None => Ok(String::new()),
        }
    };
    let auth = match kind {
        AuthType::Basic => Auth {
            kind,
            basic: Some(crate::model::BasicAuth {
                username: nested_text("basic", "username", "basic.username")?,
                password: nested_text("basic", "password", "basic.password")?,
            }),
            bearer: None,
            apikey: None,
        },
        AuthType::Bearer => Auth {
            kind,
            basic: None,
            bearer: Some(crate::model::BearerAuth {
                token: nested_text("bearer", "token", "bearer.token")?,
            }),
            apikey: None,
        },
        AuthType::ApiKey => {
            let in_path = format!("{path}.apikey.in");
            let in_ = match nested("apikey", "in") {
                Some(v) => {
                    let text = loose_string(v, "apikey.in", &in_path)?;
                    match text.as_str() {
                        "header" => ApiKeyIn::Header,
                        "query" => ApiKeyIn::Query,
                        _ => {
                            issues.push(ParseIssue {
                                code: "apikey_in_unknown".to_string(),
                                path: in_path.clone(),
                                message: format!(
                                    "apikey.in 的值“{text}”不受支持，已按 header 处理"
                                ),
                            });
                            ApiKeyIn::Header
                        }
                    }
                }
                None => ApiKeyIn::Header,
            };
            Auth {
                kind,
                basic: None,
                bearer: None,
                apikey: Some(ApiKeyAuth {
                    key: nested_text("apikey", "key", "apikey.key")?,
                    value: nested_text("apikey", "value", "apikey.value")?,
                    in_,
                }),
            }
        }
        AuthType::Inherit | AuthType::None => Auth {
            kind,
            basic: None,
            bearer: None,
            apikey: None,
        },
    };
    Ok(AuthParse::Known(auth))
}

// ---------- 请求体 ----------

enum BodyParse {
    Known(Body),
    Unknown(Value),
}

fn parse_body(v: &Yaml, path: &str, issues: &mut Vec<ParseIssue>) -> Result<BodyParse, CoreError> {
    let h = v
        .as_hash()
        .ok_or_else(|| parse_err("body 必须是映射", Some(path)))?;
    let mode_path = format!("{path}.mode");
    let mode_text = match get_field(h, "mode") {
        Some(m) => loose_string(m, "body.mode", &mode_path)?,
        None => return Ok(BodyParse::Known(Body::default())),
    };
    let mode = match mode_text.as_str() {
        "none" => BodyMode::None,
        "raw" => BodyMode::Raw,
        "urlencoded" => BodyMode::Urlencoded,
        "form-data" => BodyMode::FormData,
        _ => {
            issues.push(ParseIssue {
                code: "body_mode_unknown".to_string(),
                path: mode_path.clone(),
                message: format!(
                    "请求体模式“{mode_text}”不受支持，已按无请求体处理，原定义保存在 unknownBody"
                ),
            });
            return Ok(BodyParse::Unknown(yaml_to_json(v)));
        }
    };
    let body = match mode {
        BodyMode::None => Body::default(),
        BodyMode::Raw => {
            let raw_path = format!("{path}.raw");
            let raw = get_field(h, "raw")
                .and_then(|r| r.as_hash())
                .ok_or_else(|| parse_err("raw 请求体缺少 raw 字段", Some(&raw_path)))?;
            let language = match get_field(raw, "language") {
                Some(l) => {
                    let text = loose_string(l, "raw.language", &format!("{raw_path}.language"))?;
                    match text.as_str() {
                        "json" => RawLanguage::Json,
                        "xml" => RawLanguage::Xml,
                        "text" => RawLanguage::Text,
                        "html" => RawLanguage::Html,
                        "javascript" => RawLanguage::JavaScript,
                        _ => {
                            issues.push(ParseIssue {
                                code: "raw_language_unknown".to_string(),
                                path: format!("{raw_path}.language"),
                                message: format!("raw 语言“{text}”不受支持，已按 text 高亮"),
                            });
                            RawLanguage::Text
                        }
                    }
                }
                None => RawLanguage::Json,
            };
            let text = match get_field(raw, "text") {
                Some(t) => loose_string(t, "raw.text", &format!("{raw_path}.text"))?,
                None => String::new(),
            };
            Body {
                mode,
                raw: Some(RawBody { language, text }),
                urlencoded: None,
                form_data: None,
            }
        }
        BodyMode::Urlencoded => {
            let rows = match get_field(h, "urlencoded") {
                Some(r) => parse_kv_rows(r, "urlencoded", &format!("{path}.urlencoded"))?,
                None => Vec::new(),
            };
            Body {
                mode,
                raw: None,
                urlencoded: Some(rows),
                form_data: None,
            }
        }
        BodyMode::FormData => {
            let list_path = format!("{path}.formData");
            let arr = get_field(h, "formData")
                .and_then(|f| f.as_vec())
                .ok_or_else(|| parse_err("form-data 请求体缺少 formData 字段", Some(&list_path)))?;
            let mut rows = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let item_path = format!("{list_path}[{i}]");
                let ih = item.as_hash().ok_or_else(|| {
                    parse_err(format!("{item_path} 必须是映射"), Some(&item_path))
                })?;
                let kind = match get_field(ih, "type") {
                    Some(t) => {
                        let text = loose_string(t, "type", &item_path)?;
                        match text.as_str() {
                            "text" => FormDataType::Text,
                            "file" => FormDataType::File,
                            _ => {
                                issues.push(ParseIssue {
                                    code: "formdata_type_unknown".to_string(),
                                    path: item_path.clone(),
                                    message: format!(
                                        "form-data 类型“{text}”不受支持，已按 text 处理"
                                    ),
                                });
                                FormDataType::Text
                            }
                        }
                    }
                    None => FormDataType::Text,
                };
                rows.push(FormDataRow {
                    key: match get_field(ih, "key") {
                        Some(v) => loose_string(v, "key", &item_path)?,
                        None => String::new(),
                    },
                    kind,
                    value: opt_loose_string(get_field(ih, "value"), "value", &item_path)?,
                    src: opt_loose_string(get_field(ih, "src"), "src", &item_path)?,
                    disabled: match get_field(ih, "disabled") {
                        Some(v) => strict_bool(v, "disabled", &item_path)?,
                        None => false,
                    },
                    description: opt_loose_string(
                        get_field(ih, "description"),
                        "description",
                        &item_path,
                    )?,
                });
            }
            Body {
                mode,
                raw: None,
                urlencoded: None,
                form_data: Some(rows),
            }
        }
    };
    Ok(BodyParse::Known(body))
}

// ---------- 提取与断言 ----------

fn parse_extract(
    v: &Yaml,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<Vec<ExtractRule>, CoreError> {
    let arr = v
        .as_vec()
        .ok_or_else(|| parse_err("extract 必须是序列", Some(path)))?;
    let mut rules = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let item_path = format!("{path}[{i}]");
        let h = item
            .as_hash()
            .ok_or_else(|| parse_err(format!("{item_path} 必须是映射"), Some(&item_path)))?;
        let scope = match get_field(h, "scope") {
            Some(s) => {
                let text = loose_string(s, "scope", &item_path)?;
                match text.as_str() {
                    "environment" => ExtractScope::Environment,
                    "collection" => ExtractScope::Collection,
                    "global" => ExtractScope::Global,
                    _ => {
                        issues.push(ParseIssue {
                            code: "scope_unknown".to_string(),
                            path: item_path.clone(),
                            message: format!("提取作用域“{text}”不受支持，已按 environment 处理"),
                        });
                        ExtractScope::Environment
                    }
                }
            }
            None => ExtractScope::Environment,
        };
        rules.push(ExtractRule {
            json_path: match get_field(h, "jsonPath") {
                Some(v) => loose_string(v, "jsonPath", &item_path)?,
                None => String::new(),
            },
            variable: match get_field(h, "variable") {
                Some(v) => loose_string(v, "variable", &item_path)?,
                None => String::new(),
            },
            scope,
            overwrite: match get_field(h, "overwrite") {
                Some(v) => strict_bool(v, "overwrite", &item_path)?,
                None => true,
            },
        });
    }
    Ok(rules)
}

fn parse_assert(
    v: &Yaml,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<Vec<AssertRule>, CoreError> {
    let arr = v
        .as_vec()
        .ok_or_else(|| parse_err("assert 必须是序列", Some(path)))?;
    let mut rules = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let item_path = format!("{path}[{i}]");
        let h = item
            .as_hash()
            .ok_or_else(|| parse_err(format!("{item_path} 必须是映射"), Some(&item_path)))?;
        let target = match get_field(h, "target") {
            Some(t) => {
                let text = loose_string(t, "target", &item_path)?;
                match text.as_str() {
                    "status" => AssertTarget::Status,
                    "header" => AssertTarget::Header,
                    "body" => AssertTarget::Body,
                    "time" => AssertTarget::Time,
                    _ => {
                        issues.push(ParseIssue {
                            code: "assert_target_unknown".to_string(),
                            path: item_path.clone(),
                            message: format!("断言目标“{text}”不受支持，已按 status 处理"),
                        });
                        AssertTarget::Status
                    }
                }
            }
            None => AssertTarget::Status,
        };
        let op = match get_field(h, "op") {
            Some(o) => {
                let text = loose_string(o, "op", &item_path)?;
                match text.as_str() {
                    "eq" => AssertOp::Eq,
                    "neq" => AssertOp::Neq,
                    "lt" => AssertOp::Lt,
                    "lte" => AssertOp::Lte,
                    "gt" => AssertOp::Gt,
                    "gte" => AssertOp::Gte,
                    "exists" => AssertOp::Exists,
                    "notExists" => AssertOp::NotExists,
                    "contains" => AssertOp::Contains,
                    "notContains" => AssertOp::NotContains,
                    "matches" => AssertOp::Matches,
                    "type" => AssertOp::Type,
                    _ => {
                        issues.push(ParseIssue {
                            code: "assert_op_unknown".to_string(),
                            path: item_path.clone(),
                            message: format!("断言操作符“{text}”不受支持，已按 eq 处理"),
                        });
                        AssertOp::Eq
                    }
                }
            }
            None => AssertOp::Eq,
        };
        rules.push(AssertRule {
            target,
            op,
            value: match get_field(h, "value") {
                Some(v) => loose_string(v, "value", &item_path)?,
                None => String::new(),
            },
            json_path: opt_loose_string(get_field(h, "jsonPath"), "jsonPath", &item_path)?,
            header: opt_loose_string(get_field(h, "header"), "header", &item_path)?,
            name: opt_loose_string(get_field(h, "name"), "name", &item_path)?,
        });
    }
    Ok(rules)
}

fn parse_request_settings(
    v: &Yaml,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<RequestSettings, CoreError> {
    let h = v
        .as_hash()
        .ok_or_else(|| parse_err("settings 必须是映射", Some(path)))?;
    for (k, _) in h {
        if let Some(key) = scalar_text(k) {
            if !["timeout", "followRedirects", "sslVerify"].contains(&key.as_str()) {
                issues.push(ParseIssue {
                    code: "unknown_setting".to_string(),
                    path: format!("{path}.{key}"),
                    message: format!("请求设置“{key}”不受支持，已忽略"),
                });
            }
        }
    }
    let timeout = match get_field(h, "timeout") {
        Some(v) if !v.is_null() => Some(loose_u32(
            v,
            "settings.timeout",
            &format!("{path}.timeout"),
        )?),
        _ => None,
    };
    let follow_redirects = opt_strict_bool(
        get_field(h, "followRedirects"),
        "followRedirects",
        &format!("{path}.followRedirects"),
    )?;
    let ssl_verify = opt_strict_bool(
        get_field(h, "sslVerify"),
        "sslVerify",
        &format!("{path}.sslVerify"),
    )?;
    Ok(RequestSettings {
        timeout,
        follow_redirects,
        ssl_verify,
    })
}

// ---------- 文档入口 ----------

fn check_type(map: &Hash, expected: &str, path: Option<&str>) -> Result<(), CoreError> {
    match get_field(map, "type") {
        None => Ok(()), // type 缺失按预期类型处理（技术文档 5.7）
        Some(v) => {
            let text = loose_string(v, "type", "type")?;
            if text == expected {
                Ok(())
            } else {
                Err(parse_err(
                    format!("type 为“{text}”，与文件种类（{expected}）不符"),
                    path,
                ))
            }
        }
    }
}

fn parse_version(map: &Hash) -> Result<u32, CoreError> {
    match get_field(map, "version") {
        None | Some(Yaml::Null) => Ok(CURRENT_VERSION),
        Some(v) => loose_u32(v, "version", "version"),
    }
}

fn parse_string_map(
    v: &Yaml,
    what: &str,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<BTreeMap<String, String>, CoreError> {
    let h = v
        .as_hash()
        .ok_or_else(|| parse_err(format!("{what} 必须是映射"), Some(path)))?;
    let mut out = BTreeMap::new();
    for (k, val) in h {
        let key = scalar_text(k)
            .ok_or_else(|| parse_err(format!("{what} 的键必须是标量"), Some(path)))?;
        match scalar_text(val) {
            Some(text) => {
                out.insert(key, text);
            }
            None => issues.push(ParseIssue {
                code: "variable_value_not_scalar".to_string(),
                path: format!("{path}.{key}"),
                message: format!("{what} 的值必须是标量，已跳过“{key}”"),
            }),
        }
    }
    Ok(out)
}

fn parse_order(v: &Yaml, path: &str) -> Result<Vec<String>, CoreError> {
    let arr = v
        .as_vec()
        .ok_or_else(|| parse_err("order 必须是序列", Some(path)))?;
    arr.iter()
        .enumerate()
        .map(|(i, item)| loose_string(item, "order", &format!("{path}[{i}]")))
        .collect()
}

fn parse_auth_field(
    map: &Hash,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<(Option<Auth>, BTreeMap<String, Value>), CoreError> {
    match get_field(map, "auth") {
        None => Ok((None, BTreeMap::new())),
        Some(v) => match parse_auth(v, path, issues)? {
            AuthParse::Known(auth) => Ok((Some(auth), BTreeMap::new())),
            AuthParse::Unknown(raw) => {
                let mut extra = BTreeMap::new();
                extra.insert("unknownAuth".to_string(), raw);
                Ok((None, extra))
            }
        },
    }
}

fn parse_body_field(
    map: &Hash,
    path: &str,
    issues: &mut Vec<ParseIssue>,
) -> Result<(Option<Body>, BTreeMap<String, Value>), CoreError> {
    match get_field(map, "body") {
        None => Ok((None, BTreeMap::new())),
        Some(v) => match parse_body(v, path, issues)? {
            BodyParse::Known(body) => Ok((Some(body), BTreeMap::new())),
            BodyParse::Unknown(raw) => {
                let mut extra = BTreeMap::new();
                extra.insert("unknownBody".to_string(), raw);
                Ok((None, extra))
            }
        },
    }
}

/// 解析请求文件（技术文档 5.2、5.7）。
pub fn parse_request(text: &str, path: Option<&str>) -> Result<Parsed<RequestDoc>, CoreError> {
    let root = single_root(text, path)?;
    let map = as_mapping(&root, path)?;
    check_type(map, "request", path)?;
    let mut issues = Vec::new();
    let version = parse_version(map)?;

    let method = match get_field(map, "method") {
        Some(v) => loose_string(v, "method", "method")?,
        None => "GET".to_string(),
    };
    let url = match get_field(map, "url") {
        Some(v) => loose_string(v, "url", "url")?,
        None => String::new(),
    };
    let query = match get_field(map, "query") {
        Some(v) => parse_kv_rows(v, "query", "query")?,
        None => Vec::new(),
    };
    let headers = match get_field(map, "headers") {
        Some(v) => parse_kv_rows(v, "headers", "headers")?,
        None => Vec::new(),
    };
    let (auth, auth_extra) = parse_auth_field(map, "auth", &mut issues)?;
    let (body, body_extra) = parse_body_field(map, "body", &mut issues)?;
    let pre_request = opt_loose_string(get_field(map, "preRequest"), "preRequest", "preRequest")?;
    let tests = opt_loose_string(get_field(map, "tests"), "tests", "tests")?;
    let extract = match get_field(map, "extract") {
        Some(v) => parse_extract(v, "extract", &mut issues)?,
        None => Vec::new(),
    };
    let assert = match get_field(map, "assert") {
        Some(v) => parse_assert(v, "assert", &mut issues)?,
        None => Vec::new(),
    };
    let description =
        opt_loose_string(get_field(map, "description"), "description", "description")?;
    let settings = match get_field(map, "settings") {
        Some(v) if !v.is_null() => Some(parse_request_settings(v, "settings", &mut issues)?),
        _ => None,
    };
    let mut extra = collect_extra(
        map,
        &[
            "type",
            "version",
            "method",
            "url",
            "query",
            "headers",
            "auth",
            "body",
            "preRequest",
            "tests",
            "extract",
            "assert",
            "description",
            "settings",
        ],
        "",
        &mut issues,
    );
    extra.extend(auth_extra);
    extra.extend(body_extra);

    let doc = RequestDoc {
        version,
        method,
        url,
        query,
        headers,
        auth,
        body,
        pre_request,
        tests,
        extract,
        assert,
        description,
        settings,
        extra,
        ..Default::default()
    };
    Ok(Parsed::new(doc, issues))
}

/// 解析集合元数据（技术文档 5.3）。
pub fn parse_collection(
    text: &str,
    path: Option<&str>,
) -> Result<Parsed<CollectionDoc>, CoreError> {
    let root = single_root(text, path)?;
    let map = as_mapping(&root, path)?;
    check_type(map, "collection", path)?;
    let mut issues = Vec::new();
    let version = parse_version(map)?;
    let description =
        opt_loose_string(get_field(map, "description"), "description", "description")?;
    let variables = match get_field(map, "variables") {
        Some(v) if !v.is_null() => parse_string_map(v, "variables", "variables", &mut issues)?,
        _ => BTreeMap::new(),
    };
    let (auth, auth_extra) = parse_auth_field(map, "auth", &mut issues)?;
    let headers = match get_field(map, "headers") {
        Some(v) => parse_kv_rows(v, "headers", "headers")?,
        None => Vec::new(),
    };
    let pre_request = opt_loose_string(get_field(map, "preRequest"), "preRequest", "preRequest")?;
    let tests = opt_loose_string(get_field(map, "tests"), "tests", "tests")?;
    let order = match get_field(map, "order") {
        Some(v) => parse_order(v, "order")?,
        None => Vec::new(),
    };
    let postman = match get_field(map, "postman") {
        Some(v) if !v.is_null() => {
            let ph = v
                .as_hash()
                .ok_or_else(|| parse_err("postman 必须是映射", Some("postman")))?;
            Some(PostmanMeta {
                id: match get_field(ph, "id") {
                    Some(v) => loose_string(v, "id", "postman.id")?,
                    None => String::new(),
                },
                schema: match get_field(ph, "schema") {
                    Some(v) => loose_string(v, "schema", "postman.schema")?,
                    None => String::new(),
                },
            })
        }
        _ => None,
    };
    let mut extra = collect_extra(
        map,
        &[
            "type",
            "version",
            "description",
            "variables",
            "auth",
            "headers",
            "preRequest",
            "tests",
            "order",
            "postman",
        ],
        "",
        &mut issues,
    );
    extra.extend(auth_extra);

    let doc = CollectionDoc {
        version,
        description,
        variables,
        auth,
        headers,
        pre_request,
        tests,
        order,
        postman,
        extra,
        ..Default::default()
    };
    Ok(Parsed::new(doc, issues))
}

/// 解析文件夹元数据（技术文档 5.4）。
pub fn parse_folder(text: &str, path: Option<&str>) -> Result<Parsed<FolderDoc>, CoreError> {
    let root = single_root(text, path)?;
    let map = as_mapping(&root, path)?;
    check_type(map, "folder", path)?;
    let mut issues = Vec::new();
    let version = parse_version(map)?;
    let description =
        opt_loose_string(get_field(map, "description"), "description", "description")?;
    let (auth, auth_extra) = parse_auth_field(map, "auth", &mut issues)?;
    let headers = match get_field(map, "headers") {
        Some(v) => parse_kv_rows(v, "headers", "headers")?,
        None => Vec::new(),
    };
    let pre_request = opt_loose_string(get_field(map, "preRequest"), "preRequest", "preRequest")?;
    let tests = opt_loose_string(get_field(map, "tests"), "tests", "tests")?;
    let order = match get_field(map, "order") {
        Some(v) => parse_order(v, "order")?,
        None => Vec::new(),
    };
    let mut extra = collect_extra(
        map,
        &[
            "type",
            "version",
            "description",
            "auth",
            "headers",
            "preRequest",
            "tests",
            "order",
        ],
        "",
        &mut issues,
    );
    extra.extend(auth_extra);

    let doc = FolderDoc {
        version,
        description,
        auth,
        headers,
        pre_request,
        tests,
        order,
        extra,
        ..Default::default()
    };
    Ok(Parsed::new(doc, issues))
}

/// 解析环境文件与 globals.yaml（技术文档 5.5）。`kind` 指定期望的 type。
pub fn parse_environment(
    text: &str,
    kind: VarFileKind,
    path: Option<&str>,
) -> Result<Parsed<EnvironmentDoc>, CoreError> {
    let root = single_root(text, path)?;
    let map = as_mapping(&root, path)?;
    check_type(map, kind_serde_name(kind), path)?;
    let mut issues = Vec::new();
    let version = parse_version(map)?;
    let variables = match get_field(map, "variables") {
        Some(v) if !v.is_null() => parse_string_map(v, "variables", "variables", &mut issues)?,
        _ => BTreeMap::new(),
    };
    let extra = collect_extra(map, &["type", "version", "variables"], "", &mut issues);
    let doc = EnvironmentDoc {
        doc_type: kind,
        version,
        variables,
        extra,
    };
    Ok(Parsed::new(doc, issues))
}

fn kind_serde_name(kind: VarFileKind) -> &'static str {
    match kind {
        VarFileKind::Environment => "environment",
        VarFileKind::Global => "global",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_fixture() -> &'static str {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/request_full.yaml"
        ))
    }

    // 技术文档 5.2 的完整示例必须解析成预期模型
    #[test]
    fn parses_full_request_fixture() {
        let parsed = parse_request(full_fixture(), Some("request_full.yaml")).expect("解析失败");
        assert!(parsed.issues.is_empty());
        let d = &parsed.doc;
        assert_eq!(d.method, "POST");
        assert_eq!(d.url, "{{baseUrl}}/users");
        assert_eq!(d.query.len(), 2);
        assert_eq!(d.query[0].key, "expand");
        assert!(d.query[1].disabled);
        assert_eq!(d.query[1].description.as_deref(), Some("测试环境才加"));
        assert_eq!(d.headers.len(), 1);
        assert_eq!(
            d.auth,
            Some(crate::model::Auth::bearer("{{token}}")),
            "bearer 认证"
        );
        let body = d.body.as_ref().expect("body");
        let raw = body.raw.as_ref().expect("raw");
        assert_eq!(raw.language, crate::model::RawLanguage::Json);
        assert_eq!(raw.text, "{\n  \"name\": \"tom\"\n}");
        assert_eq!(
            d.pre_request.as_deref(),
            Some("const CryptoJS = require(\"crypto-js\");\npm.environment.set(\"sig\", \"x\");")
        );
        assert_eq!(d.extract.len(), 1);
        assert_eq!(d.extract[0].scope, crate::model::ExtractScope::Environment);
        assert!(d.extract[0].overwrite);
        assert_eq!(d.assert.len(), 3);
        assert_eq!(
            d.assert[1].json_path.as_deref(),
            Some("$.name"),
            "第二个断言的 jsonPath"
        );
        assert_eq!(d.description.as_deref(), Some("创建一个用户。\n第二行。"));
        let s = d.settings.expect("settings");
        assert_eq!(s.timeout, Some(5000));
        assert_eq!(s.follow_redirects, Some(false));
        assert_eq!(s.ssl_verify, Some(false));
    }

    #[test]
    fn multiple_documents_rejected() {
        let e = parse_request("type: request\n---\ntype: request\n", None).unwrap_err();
        assert!(matches!(e, CoreError::ParseError { .. }));
        assert!(e.to_string().contains("一个文件"));
    }

    #[test]
    fn empty_and_comment_only_files_rejected() {
        for text in ["", "   \n", "# 只有注释\n", "null\n"] {
            assert!(parse_request(text, None).is_err(), "{text:?}");
        }
    }

    #[test]
    fn type_mismatch_rejected() {
        let text = "type: request\nversion: 1\n";
        let e = parse_folder(text, None).unwrap_err();
        assert!(e.to_string().contains("不符"));
    }

    #[test]
    fn syntax_error_carries_line_and_column() {
        let text = "type: request\nversion: [\n";
        let e = parse_request(text, Some("broken.yaml")).unwrap_err();
        match e {
            CoreError::ParseError {
                line, column, path, ..
            } => {
                assert_eq!(path.as_deref(), Some("broken.yaml"));
                assert!(line.is_some(), "扫描错误应有行号");
                assert!(column.is_some(), "扫描错误应有列号");
            }
            other => panic!("应为 ParseError：{other:?}"),
        }
    }

    #[test]
    fn unknown_auth_type_preserved_in_extra() {
        let text =
            "type: request\nversion: 1\nurl: /x\nauth:\n  type: oauth2\n  accessToken: abc\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert!(parsed.doc.auth.is_none(), "未知认证按继承处理");
        let raw = parsed.doc.extra.get("unknownAuth").expect("原值保留");
        assert_eq!(raw["accessToken"], "abc");
        assert_eq!(parsed.issues[0].code, "auth_type_unknown");
    }

    #[test]
    fn unknown_body_mode_preserved_in_extra() {
        let text = "type: request\nversion: 1\nurl: /x\nbody:\n  mode: graphql\n  query: x\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert!(parsed.doc.body.is_none());
        assert!(parsed.doc.extra.contains_key("unknownBody"));
        assert_eq!(parsed.issues[0].code, "body_mode_unknown");
    }

    #[test]
    fn unknown_enum_values_fall_back_with_issue() {
        let text = "type: request\nversion: 1\nurl: /x\nbody:\n  mode: raw\n  raw:\n    language: go\n    text: x\nextract:\n  - jsonPath: $.a\n    variable: a\n    scope: session\nassert:\n  - target: wheels\n    op: eq\n    value: '4'\n";
        let parsed = parse_request(text, None).expect("解析失败");
        let codes: Vec<&str> = parsed.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains(&"raw_language_unknown"));
        assert!(codes.contains(&"scope_unknown"));
        assert!(codes.contains(&"assert_target_unknown"));
        assert_eq!(
            parsed.doc.body.unwrap().raw.unwrap().language,
            crate::model::RawLanguage::Text
        );
        assert_eq!(
            parsed.doc.extract[0].scope,
            crate::model::ExtractScope::Environment
        );
    }

    // 技术文档 5.7：字符串字段遇到数字、布尔按文本当字符串
    #[test]
    fn scalar_fields_accept_numbers_and_booleans() {
        let text = "type: request\nversion: 1\nmethod: GET\nurl: 123\nheaders:\n  - key: X\n    value: 1.5\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(parsed.doc.url, "123");
        assert_eq!(parsed.doc.headers[0].value, "1.5");
    }

    #[test]
    fn string_field_rejects_mapping() {
        let text = "type: request\nversion: 1\nurl:\n  a: 1\n";
        assert!(parse_request(text, None).is_err());
    }

    // 技术文档 5.7：布尔字段只接受 true 和 false
    #[test]
    fn strict_bool_rejects_numbers() {
        let text = "type: request\nversion: 1\nurl: /x\nquery:\n  - key: a\n    value: b\n    disabled: 1\n";
        assert!(parse_request(text, None).is_err());
    }

    #[test]
    fn quoted_yes_is_a_plain_string() {
        let text = "type: request\nversion: 1\nurl: 'yes'\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(parsed.doc.url, "yes");
    }

    #[test]
    fn version_accepts_string_and_future_versions() {
        let text = "type: request\nversion: '1'\nurl: /a\n";
        assert_eq!(parse_request(text, None).unwrap().doc.version, 1);
        let text = "type: request\nversion: 99\nurl: /a\n";
        assert_eq!(parse_request(text, None).unwrap().doc.version, 99);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let text = "type: request\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(parsed.doc.method, "GET");
        assert_eq!(parsed.doc.url, "");
        assert_eq!(parsed.doc.version, crate::model::CURRENT_VERSION);
    }

    #[test]
    fn unknown_fields_are_preserved() {
        let text = "type: request\nversion: 1\nurl: /x\nfromImport:\n  - 1\n  - 2\nflag: true\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(
            parsed.doc.extra.get("fromImport"),
            Some(&serde_json::json!([1, 2]))
        );
        assert_eq!(parsed.doc.extra.get("flag"), Some(&serde_json::json!(true)));
    }

    #[test]
    fn crlf_input_is_accepted() {
        let text = "type: request\r\nversion: 1\r\nmethod: GET\r\nurl: /x\r\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(parsed.doc.url, "/x");
    }

    #[test]
    fn block_scalar_keeps_trailing_newline() {
        let text = "type: request\nversion: 1\nurl: /x\npreRequest: |\n  line1\n  line2\n";
        let parsed = parse_request(text, None).expect("解析失败");
        assert_eq!(parsed.doc.pre_request.as_deref(), Some("line1\nline2\n"));
    }

    #[test]
    fn parses_collection_fixture() {
        let text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/collection.yaml"
        ));
        let parsed = parse_collection(text, None).expect("解析失败");
        let d = &parsed.doc;
        assert_eq!(
            d.variables.get("baseUrl").map(String::as_str),
            Some("https://api.example.com")
        );
        assert_eq!(
            d.order,
            vec!["创建订单.yaml".to_string(), "查询".to_string()]
        );
        let pm = d.postman.as_ref().expect("postman");
        assert!(pm.schema.contains("v2.1.0"));
        assert_eq!(
            d.pre_request.as_deref(),
            Some("console.log('collection level');")
        );
    }

    #[test]
    fn parses_folder_and_environment() {
        let folder = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/folder.yaml"
        ));
        let parsed = parse_folder(folder, None).expect("解析失败");
        assert!(parsed.doc.order.contains(&"查询详情.yaml".to_string()));

        let env = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/environment.yaml"
        ));
        let parsed = parse_environment(env, VarFileKind::Environment, None).expect("解析失败");
        assert_eq!(parsed.doc.variables.len(), 2);
    }

    #[test]
    fn environment_type_mismatch_rejected() {
        let text = "type: environment\nversion: 1\nvariables: {}\n";
        assert!(parse_environment(text, VarFileKind::Global, None).is_err());
    }

    #[test]
    fn globals_file_parses_with_global_kind() {
        let text = "type: global\nversion: 1\nvariables:\n  shared: '1'\n";
        let parsed = parse_environment(text, VarFileKind::Global, None).expect("解析失败");
        assert_eq!(
            parsed.doc.variables.get("shared").map(String::as_str),
            Some("1")
        );
    }
}
