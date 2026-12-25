//! Postman Collection 导入测试（LP5-01，技术文档 6.9 映射表逐行覆盖）。

use lanpostman_core::import::postman::{parse_postman_collection, PostmanImport, PostmanItem};
use lanpostman_core::model::{AuthType, BodyMode, FormDataType, RawLanguage, RequestDoc};

const FULL: &str = include_str!("fixtures/postman/full-collection.json");

fn parse_full() -> PostmanImport {
    parse_postman_collection(FULL).expect("v2.1 集合应解析成功")
}

/// 从树里按名找请求（测试辅助）。
fn find_request<'a>(imp: &'a PostmanImport, name: &str) -> &'a RequestDoc {
    fn walk<'a>(items: &'a [PostmanItem], name: &str) -> Option<&'a RequestDoc> {
        for it in items {
            match it {
                PostmanItem::Request { name: n, doc } if n == name => return Some(doc),
                PostmanItem::Folder { children, .. } => {
                    if let Some(d) = walk(children, name) {
                        return Some(d);
                    }
                }
                _ => {}
            }
        }
        None
    }
    walk(&imp.items, name).unwrap_or_else(|| panic!("找不到请求 {name}"))
}

fn find_folder<'a>(imp: &'a PostmanImport, name: &str) -> &'a lanpostman_core::model::FolderDoc {
    fn walk<'a>(
        items: &'a [PostmanItem],
        name: &str,
    ) -> Option<&'a lanpostman_core::model::FolderDoc> {
        for it in items {
            if let PostmanItem::Folder {
                name: n,
                doc,
                children,
            } = it
            {
                if n == name {
                    return Some(doc);
                }
                if let Some(d) = walk(children, name) {
                    return Some(d);
                }
            }
        }
        None
    }
    walk(&imp.items, name).unwrap_or_else(|| panic!("找不到文件夹 {name}"))
}

fn count_requests(items: &[PostmanItem]) -> usize {
    items
        .iter()
        .map(|it| match it {
            PostmanItem::Request { .. } => 1,
            PostmanItem::Folder { children, .. } => count_requests(children),
        })
        .sum()
}

fn count_folders(items: &[PostmanItem]) -> usize {
    items
        .iter()
        .map(|it| match it {
            PostmanItem::Folder { children, .. } => 1 + count_folders(children),
            _ => 0,
        })
        .sum()
}

// ---------- schema 校验 ----------

#[test]
fn v2_1_schema_accepted() {
    let imp = parse_full();
    assert_eq!(imp.collection_name, "My Collection -demo-");
}

#[test]
fn v2_0_schema_accepted() {
    let json = r#"{
        "info": { "name": "Old", "schema": "https://schema.getpostman.com/json/collection/v2.0.0/collection.json" },
        "item": [ { "name": "Ping", "request": "http://x/ping" } ]
    }"#;
    let imp = parse_postman_collection(json).unwrap();
    // v2.0 的 request 字符串简写：GET + URL 原样
    assert_eq!(imp.items.len(), 1);
    assert_eq!(count_requests(&imp.items), 1);
    let doc = find_request(&imp, "Ping");
    assert_eq!(doc.method, "GET");
    assert_eq!(doc.url, "http://x/ping");
}

#[test]
fn other_schema_rejected() {
    let json = r#"{ "info": { "name": "Old", "schema": "https://schema.getpostman.com/json/collection/v1.0.0/collection.json" } }"#;
    let err = parse_postman_collection(json).unwrap_err();
    assert!(
        err.to_string().contains("import.unsupported_schema"),
        "{err}"
    );
}

// ---------- 名称与结构 ----------

#[test]
fn item_tree_becomes_folders_and_requests() {
    let imp = parse_full();
    // 10 个请求（9 个根级 + 文件夹里 1 个）；WS 条目与未知条目不导入
    assert_eq!(count_requests(&imp.items), 10);
    // 2 个文件夹：订单-管理（根）、子文件夹（订单-管理 下）
    assert_eq!(count_folders(&imp.items), 2);
    // 非法字符被清理并记提示；文件夹的直接子项顺序保持
    let order = find_folder(&imp, "订单-管理").order.clone();
    assert_eq!(order, ["列表", "子文件夹"]);
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.name_changed" && i.message.contains("订单/管理")));
}

#[test]
fn collection_meta_mapped() {
    let imp = parse_full();
    let c = &imp.collection;
    assert_eq!(c.description.as_deref(), Some("集合描述"));
    assert_eq!(
        c.variables.get("baseUrl").map(String::as_str),
        Some("https://api.example.com")
    );
    assert!(matches!(
        c.auth.as_ref().map(|a| a.kind),
        Some(AuthType::Basic)
    ));
    assert_eq!(
        c.pre_request.as_deref(),
        Some("console.log('collection pre');")
    );
    assert!(c.tests.is_some());
    // 直接子项的显示顺序与 Postman 一致
    assert_eq!(c.order.len(), 10);
    assert_eq!(c.order[0], "获取用户");
    assert_eq!(c.order[9], "订单-管理");
    // 未知字段保留（info._postman_id）；protocolProfileBehavior 忽略
    assert!(c.extra.contains_key("postman._postman_id"));
    assert!(!c
        .extra
        .keys()
        .any(|k| k.contains("protocolProfileBehavior")));
}

// ---------- 请求字段映射 ----------

#[test]
fn url_object_query_and_headers_preserve_flags() {
    let imp = parse_full();
    let doc = find_request(&imp, "获取用户");
    assert_eq!(doc.url, "{{baseUrl}}/users?page=1");
    assert_eq!(doc.query.len(), 2);
    assert!(doc.query[1].disabled);
    assert_eq!(doc.query[1].description.as_deref(), Some("每页条数"));
    assert_eq!(doc.headers.len(), 2);
    assert!(doc.headers[1].disabled);
    assert_eq!(doc.headers[1].description.as_deref(), Some("调试头"));
    // 请求上没有 auth → inherit（字段留空）
    assert!(doc.auth.is_none());
    // 示例响应不导入
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.examples_skipped" && i.path.contains("获取用户")));
    // test 事件保留原文并记警告
    assert_eq!(doc.tests.as_deref(), Some("pm.test('200', () => true);"));
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "script.tests_not_executed" && i.path.contains("获取用户")));
}

#[test]
fn raw_body_language_from_options_and_content_type() {
    let imp = parse_full();
    // options.raw.language 优先
    let b = find_request(&imp, "创建用户").body.as_ref().unwrap();
    assert_eq!(b.mode, BodyMode::Raw);
    assert_eq!(b.raw.as_ref().unwrap().language, RawLanguage::Json);
    // 没有 options 时看 Content-Type
    let b = find_request(&imp, "XML 请求").body.as_ref().unwrap();
    assert_eq!(b.raw.as_ref().unwrap().language, RawLanguage::Xml);
    assert_eq!(b.raw.as_ref().unwrap().text, "<a/>");
}

#[test]
fn urlencoded_body() {
    let imp = parse_full();
    let b = find_request(&imp, "登录").body.as_ref().unwrap();
    assert_eq!(b.mode, BodyMode::Urlencoded);
    let rows = b.urlencoded.as_ref().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[1].disabled);
}

#[test]
fn formdata_file_path_replaced_by_filename() {
    let imp = parse_full();
    let b = find_request(&imp, "上传").body.as_ref().unwrap();
    assert_eq!(b.mode, BodyMode::FormData);
    let rows = b.form_data.as_ref().unwrap();
    assert!(matches!(rows[0].kind, FormDataType::File));
    assert_eq!(rows[0].src.as_deref(), Some("pic.png"));
    assert!(matches!(rows[1].kind, FormDataType::Text));
    assert_eq!(rows[1].value.as_deref(), Some("说明"));
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.file_path_local" && i.message.contains("pic.png")));
}

#[test]
fn graphql_body_unsupported() {
    let imp = parse_full();
    assert!(find_request(&imp, "GraphQL").body.is_none());
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.body_unsupported" && i.message.contains("graphql")));
}

// ---------- 认证映射 ----------

#[test]
fn apikey_auth_on_request() {
    let imp = parse_full();
    let doc = find_request(&imp, "管理后台");
    let auth = doc.auth.as_ref().unwrap();
    assert!(matches!(auth.kind, AuthType::ApiKey));
    let key = auth.apikey.as_ref().unwrap();
    assert_eq!(key.key, "X-Key");
    assert_eq!(key.value, "abc");
    assert!(matches!(key.in_, lanpostman_core::model::ApiKeyIn::Header));
    // 请求级 prerequest 事件
    assert_eq!(
        doc.pre_request.as_deref(),
        Some("pm.environment.set('k','v');")
    );
}

#[test]
fn unsupported_auth_preserved_in_extra() {
    let imp = parse_full();
    let doc = find_request(&imp, "Digest 接口");
    assert!(matches!(
        doc.auth.as_ref().map(|a| a.kind),
        Some(AuthType::None)
    ));
    // 原始定义保留
    assert!(doc.extra.contains_key("postman.auth"));
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.auth_unsupported" && i.message.contains("digest")));
}

#[test]
fn oauth2_with_access_token_becomes_bearer() {
    let imp = parse_full();
    let auth = find_request(&imp, "OAuth 接口").auth.as_ref().unwrap();
    assert!(matches!(auth.kind, AuthType::Bearer));
    assert_eq!(auth.bearer.as_ref().unwrap().token, "tok123");
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.oauth2_as_bearer"));
}

#[test]
fn folder_meta_scripts_and_variables() {
    let imp = parse_full();
    let folder = find_folder(&imp, "订单-管理");
    assert!(matches!(
        folder.auth.as_ref().map(|a| a.kind),
        Some(AuthType::Bearer)
    ));
    assert_eq!(
        folder.pre_request.as_deref(),
        Some("console.log('folder');")
    );
    // 文件夹变量原文保留
    assert!(folder.extra.contains_key("postman.variables"));
    // 文件夹里的请求能被找到
    find_request(&imp, "列表");
}

// ---------- 变量与动态变量 ----------

#[test]
fn disabled_variable_dropped_with_issue() {
    let imp = parse_full();
    assert!(!imp.collection.variables.contains_key("disabledVar"));
    assert!(imp
        .issues
        .iter()
        .any(|i| i.code == "import.variable_disabled" && i.message.contains("disabledVar")));
}

#[test]
fn dynamic_variables_known_vs_unknown() {
    let imp = parse_full();
    // 已支持的 $timestamp 不告警；清单之外的 $randomLorem 告警一次
    let warnings: Vec<_> = imp
        .issues
        .iter()
        .filter(|i| i.code == "import.dynamic_variable_unknown")
        .collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("$randomLorem"));
    assert!(warnings[0].level == "warning");
}

#[test]
fn unsupported_item_warned() {
    let imp = parse_full();
    // WS 方法条目 + 既无 request 也无 item 的条目
    let msgs: Vec<_> = imp
        .issues
        .iter()
        .filter(|i| i.code == "import.item_unsupported")
        .map(|i| i.message.clone())
        .collect();
    assert_eq!(msgs.len(), 2, "{msgs:?}");
}

// ---------- 非法 JSON ----------

#[test]
fn broken_json_is_parse_error() {
    let err = parse_postman_collection("{ not json }").unwrap_err();
    assert!(err.to_string().contains("JSON"), "{err}");
}
