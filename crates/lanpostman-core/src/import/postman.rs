//! Postman Collection v2.0 / v2.1 导入（LP5-01，技术文档 6.9）。
//!
//! 两个版本走同一条解析管线（schema 校验后差异在归一化层消化）。
//! 所有内容按映射表转换，不兼容的部分原文保留并逐项记问题，绝不静默丢弃：
//! - 不支持的认证 → `auth.type` 设为 `none`，原始定义存入文档 `extra`；
//! - 不支持的请求体（file / graphql）→ 按无请求体导入并记警告；
//! - 文件夹变量等映射表之外的字段 → 存入 `extra`；
//! - 顶层未知字段 → 集合文档 `extra`。
//!
//! 解析用 serde_json 的 `Value` 手工导航：Postman 的字段形态很松
//! （`url` 可以是字符串或对象、`description` 可以是字符串或
//! `{content}`、认证参数可以是数组或对象），强类型反序列化反而难兜住。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use crate::error::CoreError;
use crate::format::names::sanitize_name;
use crate::model::{
    ApiKeyAuth, ApiKeyIn, Auth, AuthType, BasicAuth, BearerAuth, Body, BodyMode, CollectionDoc,
    FolderDoc, FormDataRow, FormDataType, KeyValueRow, RawLanguage, RequestDoc, RequestDocType,
    CURRENT_VERSION,
};
use crate::vars::dynamic;

/// 导入问题：比 [`crate::format::parse::ParseIssue`] 多级别字段
/// （技术文档 6.9 区分提示与警告；LP5-05 报告按级别筛选）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportIssue {
    pub code: String,
    pub path: String,
    pub message: String,
    /// `info`（提示）| `warning`（警告）。
    pub level: String,
}

/// 归一化结果（LP5-04 在此之上做导入计划与提交）。
#[derive(Debug, Clone)]
pub struct PostmanImport {
    /// 集合元数据（变量 / 认证 / 脚本 / 顺序）。
    pub collection: CollectionDoc,
    /// 集合名（已清理；提交时作为目标目录名）。
    pub collection_name: String,
    /// 条目树（保持 Postman 的显示顺序；名字已清理，可能重名——
    /// 去重与路径分配由 LP5-04 的预览层做）。
    pub items: Vec<PostmanItem>,
    pub issues: Vec<ImportIssue>,
}

/// 解析树节点：文件夹（含 `_folder.yaml` 元数据）或请求。
#[derive(Debug, Clone)]
pub enum PostmanItem {
    Folder {
        name: String,
        doc: FolderDoc,
        children: Vec<PostmanItem>,
    },
    Request {
        name: String,
        doc: RequestDoc,
    },
}

impl PostmanItem {
    pub fn name(&self) -> &str {
        match self {
            PostmanItem::Folder { name, .. } | PostmanItem::Request { name, .. } => name,
        }
    }
}

/// v1 支持的 HTTP 方法；方法不在此列的条目（如 WebSocket）不导入。
const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// 解析 Postman Collection（技术文档 6.9 映射表）。
pub fn parse_postman_collection(json: &str) -> Result<PostmanImport, CoreError> {
    let root: Value = serde_json::from_str(json).map_err(|e| CoreError::ParseError {
        message: format!("不是合法的 JSON：{e}"),
        path: None,
        line: None,
        column: None,
    })?;

    // schema 校验：v2.0.0 / v2.1.0 走同一管线，其余拒绝
    let schema = root
        .get("info")
        .and_then(|i| i.get("schema"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !schema.contains("/v2.0.0/") && !schema.contains("/v2.1.0/") {
        return Err(CoreError::Validation(format!(
            "不支持的 Postman schema（import.unsupported_schema）：{schema:?}；只支持 Collection v2.0 / v2.1"
        )));
    }

    let mut ctx = Ctx::default();
    let info = root.get("info");

    // 集合名（import.name_changed）
    let raw_name = info
        .and_then(|i| i.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let collection_name = sanitize_name(raw_name);
    if collection_name != raw_name.trim() {
        ctx.push(
            "info.name",
            "import.name_changed",
            "info",
            format!("集合名“{raw_name}”清理为“{collection_name}”"),
        );
    }

    // extra：info 与顶层里的未知字段保留（protocolProfileBehavior 按映射表忽略）
    let mut extra = BTreeMap::new();
    if let Some(Value::Object(map)) = info {
        for (k, v) in map {
            if !matches!(k.as_str(), "name" | "schema" | "description") {
                extra.insert(format!("postman.{k}"), v.clone());
            }
        }
    }
    if let Value::Object(map) = &root {
        for (k, v) in map {
            if !matches!(
                k.as_str(),
                "info" | "item" | "variable" | "auth" | "event" | "protocolProfileBehavior"
            ) {
                extra.insert(format!("postman.{k}"), v.clone());
            }
        }
    }

    // 集合变量：禁用的丢弃（import.variable_disabled）
    let variables = variables_of(root.get("variable"), "", &mut ctx);
    // 集合认证
    let auth = map_auth(root.get("auth"), "collection", &mut ctx, &mut extra);
    // 集合脚本（event[]）
    let (pre, tests) = map_events(root.get("event"), "collection", &mut ctx);

    // item[] 递归成树
    let mut seen_dynamic = BTreeSet::new();
    let children = map_items(root.get("item"), "", &mut ctx, &mut seen_dynamic);

    let collection = CollectionDoc {
        description: description_of(info.and_then(|i| i.get("description"))),
        variables,
        auth,
        pre_request: pre,
        tests,
        order: children.iter().map(|c| c.name().to_string()).collect(),
        extra,
        ..Default::default()
    };

    Ok(PostmanImport {
        collection,
        collection_name,
        items: children,
        issues: ctx.issues,
    })
}

#[derive(Default)]
struct Ctx {
    issues: Vec<ImportIssue>,
}

impl Ctx {
    fn push(&mut self, path: &str, code: &str, level: &str, message: impl Into<String>) {
        self.issues.push(ImportIssue {
            code: code.to_string(),
            path: path.to_string(),
            message: message.into(),
            level: level.to_string(),
        });
    }
}

/// 递归转换 item[]。
fn map_items(
    items: Option<&Value>,
    dir: &str,
    ctx: &mut Ctx,
    seen_dynamic: &mut BTreeSet<String>,
) -> Vec<PostmanItem> {
    let Some(Value::Array(arr)) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        // 名字清理（import.name_changed）
        let raw_name = item.get("name").and_then(Value::as_str).unwrap_or("");
        let name = sanitize_name(raw_name);
        // 问题路径用可读的名称链（与目录链一致）
        let path = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        if name != raw_name.trim() {
            ctx.push(
                &path,
                "import.name_changed",
                "info",
                format!("名称“{raw_name}”清理为“{name}”"),
            );
        }

        if matches!(item.get("request"), Some(v) if !v.is_null()) {
            if let Some(doc) = map_request(item, &name, &path, ctx, seen_dynamic) {
                out.push(PostmanItem::Request { name, doc });
            }
        } else if matches!(item.get("item"), Some(v) if !v.is_null()) {
            // 文件夹：auth / event / variable 保留，未知字段进 extra
            // extra：文件夹变量（不在映射表里，原文保留）与未知字段
            let mut extra = BTreeMap::new();
            if let Some(vars) = item.get("variable") {
                if !vars.is_null() {
                    extra.insert("postman.variables".into(), vars.clone());
                }
            }
            if let Value::Object(map) = item {
                for (k, v) in map {
                    if !matches!(
                        k.as_str(),
                        "name"
                            | "item"
                            | "auth"
                            | "event"
                            | "description"
                            | "variable"
                            | "protocolProfileBehavior"
                    ) {
                        extra.insert(format!("postman.{k}"), v.clone());
                    }
                }
            }
            let auth = map_auth(item.get("auth"), &path, ctx, &mut extra);
            let (pre, tests) = map_events(item.get("event"), &path, ctx);
            let children = map_items(item.get("item"), &path, ctx, seen_dynamic);
            let doc = FolderDoc {
                description: description_of(item.get("description")),
                auth,
                pre_request: pre,
                tests,
                // 直接子项的显示顺序（用清理后的名字）
                order: children
                    .iter()
                    .map(PostmanItem::name)
                    .map(str::to_string)
                    .collect(),
                extra,
                ..Default::default()
            };
            out.push(PostmanItem::Folder {
                name,
                doc,
                children,
            });
        } else {
            // 既没有 request 也没有 item：不支持的条目
            ctx.push(
                &path,
                "import.item_unsupported",
                "warning",
                format!("条目“{name}”既不是请求也不是文件夹，未导入"),
            );
        }
    }
    out
}

/// 把一个 Postman 条目里的 request 转成请求文档。
fn map_request(
    item: &Value,
    name: &str,
    path: &str,
    ctx: &mut Ctx,
    seen_dynamic: &mut BTreeSet<String>,
) -> Option<RequestDoc> {
    let req = item.get("request").expect("调用方已确认 request 存在");

    // method 不在 HTTP 清单里（WebSocket 等）→ 不导入
    let raw_method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let method = raw_method.to_ascii_uppercase();
    if !method.is_empty() && !HTTP_METHODS.contains(&method.as_str()) {
        ctx.push(
            path,
            "import.item_unsupported",
            "warning",
            format!("条目“{name}”的方法 {method} 不受支持，未导入"),
        );
        return None;
    }

    let method = if method.is_empty() {
        "GET".to_string()
    } else {
        method
    };

    // request 可能是字符串（v2.0 的简写：只有 URL）
    if let Some(url_str) = req.as_str() {
        scan_dynamic(url_str, path, ctx, seen_dynamic);
        return Some(RequestDoc {
            doc_type: RequestDocType::Request,
            version: CURRENT_VERSION,
            method,
            url: url_str.to_string(),
            ..Default::default()
        });
    }

    // url：字符串或对象
    let mut url_text = String::new();
    let mut query = Vec::new();
    match req.get("url") {
        Some(Value::String(s)) => {
            url_text = s.clone();
            scan_dynamic(s, path, ctx, seen_dynamic);
        }
        Some(url) => {
            url_text = url
                .get("raw")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            scan_dynamic(&url_text, path, ctx, seen_dynamic);
            // query[]：disabled、description 保留
            if let Some(Value::Array(qs)) = url.get("query") {
                query = qs
                    .iter()
                    .filter_map(|q| {
                        let key = q.get("key").and_then(Value::as_str)?;
                        Some(KeyValueRow {
                            key: key.to_string(),
                            value: scalar_text(q.get("value")),
                            disabled: q.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                            description: description_of(q.get("description")),
                        })
                    })
                    .collect();
                for q in &query {
                    scan_dynamic(&q.value, path, ctx, seen_dynamic);
                }
            }
        }
        None => {}
    }

    // header[]：disabled、description 保留
    let mut headers = Vec::new();
    if let Some(Value::Array(hs)) = req.get("header") {
        headers = hs
            .iter()
            .filter_map(|h| {
                let key = h.get("key").and_then(Value::as_str)?;
                Some(KeyValueRow {
                    key: key.to_string(),
                    value: scalar_text(h.get("value")),
                    disabled: h.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                    description: description_of(h.get("description")),
                })
            })
            .collect();
        for h in &headers {
            scan_dynamic(&h.value, path, ctx, seen_dynamic);
        }
    }

    // 认证：请求上有 auth 用请求的；没有则 inherit（auth 字段留空）
    let mut extra = BTreeMap::new();
    let auth = map_auth(req.get("auth"), path, ctx, &mut extra);

    // 请求体
    let body = req
        .get("body")
        .filter(|b| !b.is_null())
        .and_then(|b| map_body(b, &headers, path, ctx));

    // event[] 挂在条目上（request 的同级）；兼容少数导出把它放在 request 里
    let (pre, tests) = if item.get("event").is_some() {
        map_events(item.get("event"), path, ctx)
    } else {
        map_events(req.get("event"), path, ctx)
    };

    // 示例（Examples）挂在条目上；兼容少数导出把它放在 request 里
    let examples = if item.get("response").is_some() {
        item.get("response")
    } else {
        req.get("response")
    };
    if let Some(Value::Array(rs)) = examples {
        if !rs.is_empty() {
            ctx.push(
                path,
                "import.examples_skipped",
                "info",
                format!("请求“{name}”有 {} 条示例响应，未导入", rs.len()),
            );
        }
    }

    // request 上的未知字段保留
    if let Value::Object(map) = req {
        for (k, v) in map {
            if !matches!(
                k.as_str(),
                "method"
                    | "url"
                    | "header"
                    | "auth"
                    | "body"
                    | "event"
                    | "description"
                    | "response"
            ) {
                extra.insert(format!("postman.{k}"), v.clone());
            }
        }
    }

    Some(RequestDoc {
        doc_type: RequestDocType::Request,
        version: CURRENT_VERSION,
        method,
        url: url_text,
        query,
        headers,
        auth,
        body,
        pre_request: pre,
        tests,
        description: description_of(req.get("description")),
        extra,
        ..Default::default()
    })
}

/// 请求体映射（技术文档 6.9）。
fn map_body(body: &Value, headers: &[KeyValueRow], path: &str, ctx: &mut Ctx) -> Option<Body> {
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("");
    match mode {
        "raw" => {
            let text = body.get("raw").and_then(Value::as_str).unwrap_or("");
            // 语言：options.raw.language 优先，否则看 Content-Type
            let lang_str = body
                .get("options")
                .and_then(|o| o.get("raw"))
                .and_then(|r| r.get("language"))
                .and_then(Value::as_str);
            let language = match lang_str {
                Some("json") => RawLanguage::Json,
                Some("xml") => RawLanguage::Xml,
                Some("html") => RawLanguage::Html,
                Some("javascript") => RawLanguage::JavaScript,
                Some("text") => RawLanguage::Text,
                _ => sniff_language(headers),
            };
            Some(Body::raw(language, text))
        }
        "urlencoded" => {
            let mut rows = Vec::new();
            if let Some(Value::Array(items)) = body.get("urlencoded") {
                for p in items {
                    let Some(key) = p.get("key").and_then(Value::as_str) else {
                        continue;
                    };
                    rows.push(KeyValueRow {
                        key: key.to_string(),
                        value: scalar_text(p.get("value")),
                        disabled: p.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                        description: description_of(p.get("description")),
                    });
                }
            }
            Some(Body {
                mode: BodyMode::Urlencoded,
                urlencoded: Some(rows),
                ..Default::default()
            })
        }
        "formdata" => {
            let mut rows = Vec::new();
            if let Some(Value::Array(items)) = body.get("formdata") {
                for p in items {
                    let Some(key) = p.get("key").and_then(Value::as_str) else {
                        continue;
                    };
                    let is_file = p.get("type").and_then(Value::as_str) == Some("file");
                    let (kind, value, src, local_path) = if is_file {
                        let raw_src = p.get("src").and_then(Value::as_str).unwrap_or("");
                        // 只保留文件名（本地绝对路径在别的机器上没有意义）
                        let filename = raw_src
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or(raw_src)
                            .to_string();
                        let local = raw_src.contains('/') || raw_src.contains('\\');
                        (FormDataType::File, None, Some(filename), local)
                    } else {
                        (
                            FormDataType::Text,
                            Some(scalar_text(p.get("value"))),
                            None,
                            false,
                        )
                    };
                    if local_path {
                        ctx.push(
                            path,
                            "import.file_path_local",
                            "warning",
                            format!(
                                "文件字段“{key}”的本地路径已替换为文件名“{}”",
                                src.as_deref().unwrap_or("")
                            ),
                        );
                    }
                    rows.push(FormDataRow {
                        key: key.to_string(),
                        kind,
                        value,
                        src,
                        disabled: p.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                        description: description_of(p.get("description")),
                    });
                }
            }
            Some(Body {
                mode: BodyMode::FormData,
                form_data: Some(rows),
                ..Default::default()
            })
        }
        "graphql" | "file" => {
            ctx.push(
                path,
                "import.body_unsupported",
                "warning",
                format!("请求体类型 {mode:?} 暂不支持，按无请求体导入"),
            );
            None
        }
        _ => None,
    }
}

/// 没有显式语言时按 Content-Type 推断（技术文档 6.9）。
fn sniff_language(headers: &[KeyValueRow]) -> RawLanguage {
    let ct = headers
        .iter()
        .find(|h| h.key.eq_ignore_ascii_case("Content-Type") && !h.disabled)
        .map(|h| h.value.to_ascii_lowercase())
        .unwrap_or_default();
    if ct.contains("json") {
        RawLanguage::Json
    } else if ct.contains("xml") {
        RawLanguage::Xml
    } else if ct.contains("html") {
        RawLanguage::Html
    } else if ct.contains("javascript") {
        RawLanguage::JavaScript
    } else {
        RawLanguage::Text
    }
}

/// 认证映射（技术文档 6.9）。
///
/// 不支持的类型按 `none` 导入，原始定义写进 `extra["postman.auth"]`
/// （原文保留，不静默丢弃）。
fn map_auth(
    auth: Option<&Value>,
    path: &str,
    ctx: &mut Ctx,
    extra: &mut BTreeMap<String, Value>,
) -> Option<Auth> {
    let auth = auth.filter(|a| !a.is_null())?;
    let kind = auth.get("type").and_then(Value::as_str).unwrap_or("");
    let params = params_map(auth.get(kind));

    match kind {
        "noauth" => Some(Auth {
            kind: AuthType::None,
            ..Default::default()
        }),
        "basic" => Some(Auth {
            kind: AuthType::Basic,
            basic: Some(BasicAuth {
                username: params.get("username").cloned().unwrap_or_default(),
                password: params.get("password").cloned().unwrap_or_default(),
            }),
            ..Default::default()
        }),
        "bearer" => Some(Auth {
            kind: AuthType::Bearer,
            bearer: Some(BearerAuth {
                token: params.get("token").cloned().unwrap_or_default(),
            }),
            ..Default::default()
        }),
        "apikey" => Some(Auth {
            kind: AuthType::ApiKey,
            apikey: Some(ApiKeyAuth {
                key: params.get("key").cloned().unwrap_or_default(),
                value: params.get("value").cloned().unwrap_or_default(),
                in_: match params.get("in").map(String::as_str) {
                    Some("query") => ApiKeyIn::Query,
                    _ => ApiKeyIn::Header,
                },
            }),
            ..Default::default()
        }),
        "oauth2" => {
            // 导出里带 accessToken 时按 Bearer 导入
            let token = params
                .get("accessToken")
                .or_else(|| params.get("access_token"))
                .cloned()
                .unwrap_or_default();
            if token.is_empty() {
                preserve_unsupported_auth(auth, kind, path, ctx, extra);
                Some(Auth {
                    kind: AuthType::None,
                    ..Default::default()
                })
            } else {
                ctx.push(
                    path,
                    "import.oauth2_as_bearer",
                    "info",
                    "oauth2 的 accessToken 已按 Bearer Token 导入",
                );
                Some(Auth {
                    kind: AuthType::Bearer,
                    bearer: Some(BearerAuth { token }),
                    ..Default::default()
                })
            }
        }
        "" => None, // 没写 type 的认证定义视为无效，忽略
        other => {
            preserve_unsupported_auth(auth, other, path, ctx, extra);
            Some(Auth {
                kind: AuthType::None,
                ..Default::default()
            })
        }
    }
}

fn preserve_unsupported_auth(
    auth: &Value,
    kind: &str,
    path: &str,
    ctx: &mut Ctx,
    extra: &mut BTreeMap<String, Value>,
) {
    ctx.push(
        path,
        "import.auth_unsupported",
        "warning",
        format!("认证类型 {kind:?} 暂不支持，按无认证导入；原始定义保留在文档的 postman.auth 字段"),
    );
    extra.insert("postman.auth".to_string(), auth.clone());
}

/// Postman 的参数集合：`[{key, value}]` 数组或对象两种形态都接受。
fn params_map(v: Option<&Value>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    match v {
        Some(Value::Array(items)) => {
            for p in items {
                let Some(key) = p.get("key").and_then(Value::as_str) else {
                    continue;
                };
                out.insert(key.to_string(), scalar_text(p.get("value")));
            }
        }
        Some(Value::Object(map)) => {
            for (k, v) in map {
                out.insert(k.clone(), scalar_text(Some(v)));
            }
        }
        _ => {}
    }
    out
}

/// event[] →（preRequest, tests）。folder / collection / request 通用。
fn map_events(
    events: Option<&Value>,
    path: &str,
    ctx: &mut Ctx,
) -> (Option<String>, Option<String>) {
    let Some(Value::Array(arr)) = events else {
        return (None, None);
    };
    let mut pre = None;
    let mut tests = None;
    for e in arr {
        let listen = e.get("listen").and_then(Value::as_str).unwrap_or("");
        let exec = script_exec(e.get("script"));
        if exec.is_empty() {
            continue;
        }
        match listen {
            "prerequest" => pre = Some(exec),
            "test" => {
                ctx.push(
                    path,
                    "script.tests_not_executed",
                    "warning",
                    "Tests 脚本已原文保留但 v1 不执行（lanpostman 的断言用提取/断言规则）",
                );
                tests = Some(exec);
            }
            _ => {}
        }
    }
    (pre, tests)
}

/// script.exec：行数组或单个字符串，统一为换行连接的文本。
/// 标准形态是 `script: { type, exec: [...] }`，也兼容直接给数组/字符串。
fn script_exec(script: Option<&Value>) -> String {
    let exec = match script {
        Some(s) => s.get("exec").unwrap_or(s),
        None => return String::new(),
    };
    match exec {
        Value::Array(lines) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// 集合的 variable[]：禁用的丢弃并记提示。
fn variables_of(vars: Option<&Value>, path: &str, ctx: &mut Ctx) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(Value::Array(items)) = vars else {
        return out;
    };
    for v in items {
        let Some(key) = v.get("key").and_then(Value::as_str) else {
            continue;
        };
        if v.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
            ctx.push(
                path,
                "import.variable_disabled",
                "info",
                format!("变量“{key}”已禁用，未导入"),
            );
            continue;
        }
        out.insert(key.to_string(), scalar_text(v.get("value")));
    }
    out
}

/// description：字符串或 {content} 两种形态。
fn description_of(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(v @ Value::Object(_)) => {
            let c = v.get("content").and_then(Value::as_str)?;
            if c.is_empty() {
                None
            } else {
                Some(c.to_string())
            }
        }
        _ => None,
    }
}

/// 把 JSON 标量转成文本（null → 空串，数字/布尔 → JSON 文本）。
fn scalar_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// 扫描 `{{$…}}`：支持清单之外的动态变量记警告（原样保留）。
fn scan_dynamic(text: &str, path: &str, ctx: &mut Ctx, seen: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { break };
        let name = after[..end].trim();
        if name.starts_with('$') && !seen.contains(name) && dynamic::generate(name).is_none() {
            seen.insert(name.to_string());
            ctx.push(
                path,
                "import.dynamic_variable_unknown",
                "warning",
                format!("动态变量 {name} 不在支持清单里，原样保留（发送时按未定义变量处理）"),
            );
        }
        rest = &after[end + 2..];
    }
}
