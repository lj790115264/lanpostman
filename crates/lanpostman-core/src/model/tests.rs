//! 领域模型的 JSON 往返测试（LP1-01 验收标准：序列化再反序列化后相等）。

use super::*;

#[test]
fn default_request_serializes_minimally() {
    let doc = RequestDoc::default();
    let json: serde_json::Value = serde_json::to_value(&doc).unwrap();
    assert_eq!(json["type"], "request");
    assert_eq!(json["version"], 1);
    assert_eq!(json["method"], "GET");
    assert_eq!(json["url"], "");
    // 空集合与默认值不输出（技术文档 5.1）
    assert!(json.get("query").is_none());
    assert!(json.get("headers").is_none());
    assert!(json.get("auth").is_none());
    assert!(json.get("body").is_none());
}

#[test]
fn empty_object_parses_to_defaults() {
    let doc: RequestDoc = serde_json::from_str("{}").unwrap();
    assert_eq!(doc, RequestDoc::default());
    assert_eq!(doc.version, CURRENT_VERSION);
}

#[test]
fn full_request_roundtrip() {
    let doc = RequestDoc {
        method: "POST".into(),
        url: "{{baseUrl}}/users".into(),
        query: vec![
            KeyValueRow {
                key: "expand".into(),
                value: "profile".into(),
                ..Default::default()
            },
            KeyValueRow {
                key: "draft".into(),
                value: "1".into(),
                disabled: true,
                description: Some("测试环境才加".into()),
            },
        ],
        headers: vec![KeyValueRow {
            key: "X-Request-Id".into(),
            value: "{{$randomUUID}}".into(),
            ..Default::default()
        }],
        auth: Some(Auth::bearer("{{token}}")),
        body: Some(Body::raw(RawLanguage::Json, "{\n  \"name\": \"tom\"\n}")),
        pre_request: Some("pm.environment.set(\"sig\", \"x\")".into()),
        tests: Some("pm.test('x', () => {})".into()),
        extract: vec![ExtractRule {
            json_path: "$.id".into(),
            variable: "userId".into(),
            scope: ExtractScope::Environment,
            ..Default::default()
        }],
        assert: vec![
            AssertRule {
                target: AssertTarget::Status,
                op: AssertOp::Eq,
                value: "200".into(),
                ..Default::default()
            },
            AssertRule {
                target: AssertTarget::Body,
                op: AssertOp::Eq,
                value: "tom".into(),
                json_path: Some("$.name".into()),
                ..Default::default()
            },
            AssertRule {
                target: AssertTarget::Time,
                op: AssertOp::Lt,
                value: "500".into(),
                ..Default::default()
            },
        ],
        description: Some("创建一个用户。\n第二行。".into()),
        settings: Some(RequestSettings {
            timeout: Some(5000),
            follow_redirects: Some(false),
            ssl_verify: Some(false),
        }),
        ..Default::default()
    };

    let text = serde_json::to_string(&doc).unwrap();
    let parsed: RequestDoc = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, doc);
}

#[test]
fn auth_variants_roundtrip() {
    let variants = vec![
        Auth::inherit(),
        Auth {
            kind: AuthType::None,
            ..Default::default()
        },
        Auth::basic("tom", "{{pwd}}"),
        Auth::bearer("{{token}}"),
        Auth::apikey("X-Api-Key", "{{apiKey}}", ApiKeyIn::Header),
        Auth::apikey("apiKey", "{{apiKey}}", ApiKeyIn::Query),
    ];
    for auth in variants {
        let text = serde_json::to_string(&auth).unwrap();
        let parsed: Auth = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, auth);
    }

    // 字段名与文档 5.2 一致
    let json = serde_json::to_value(Auth::apikey("k", "v", ApiKeyIn::Query)).unwrap();
    assert_eq!(json["type"], "apikey");
    assert_eq!(json["apikey"]["in"], "query");
}

#[test]
fn body_variants_roundtrip() {
    let variants = vec![
        Body::default(),
        Body::raw(RawLanguage::JavaScript, "console.log(1)"),
        Body {
            mode: BodyMode::Urlencoded,
            urlencoded: Some(vec![KeyValueRow {
                key: "a".into(),
                value: "1".into(),
                ..Default::default()
            }]),
            ..Default::default()
        },
        Body {
            mode: BodyMode::FormData,
            form_data: Some(vec![
                FormDataRow {
                    key: "name".into(),
                    kind: FormDataType::Text,
                    value: Some("tom".into()),
                    ..Default::default()
                },
                FormDataRow {
                    key: "avatar".into(),
                    kind: FormDataType::File,
                    src: Some("../../../assets/a.png".into()),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        },
    ];
    for body in variants {
        let text = serde_json::to_string(&body).unwrap();
        let parsed: Body = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, body);
    }

    // form-data 的键名是 "formData"（技术文档 5.2）
    let json = serde_json::to_value(Body {
        mode: BodyMode::FormData,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(json["mode"], "form-data");
}

#[test]
fn extract_overwrite_defaults_to_true_and_omits_when_true() {
    let rule = ExtractRule::default();
    let json = serde_json::to_value(&rule).unwrap();
    assert_eq!(json["scope"], "environment");
    assert!(json.get("overwrite").is_none(), "overwrite=true 不写出");

    let off = ExtractRule {
        overwrite: false,
        ..Default::default()
    };
    let json = serde_json::to_value(&off).unwrap();
    assert_eq!(json["overwrite"], false);
}

#[test]
fn unknown_fields_are_preserved() {
    let text = r#"{
        "type": "request",
        "version": 1,
        "method": "GET",
        "url": "/x",
        "fromImport": { "unknownKey": [1, 2, 3] }
    }"#;
    let doc: RequestDoc = serde_json::from_str(text).unwrap();
    assert_eq!(
        doc.extra.get("fromImport").unwrap()["unknownKey"],
        serde_json::json!([1, 2, 3])
    );
    let round: RequestDoc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(round, doc);
}

#[test]
fn placeholders_stay_as_plain_strings() {
    let doc: RequestDoc =
        serde_json::from_str(r#"{ "url": "{{baseUrl}}/v2?id={{$randomUUID}}" }"#).unwrap();
    assert_eq!(doc.url, "{{baseUrl}}/v2?id={{$randomUUID}}");
}

#[test]
fn collection_and_folder_docs_roundtrip() {
    let collection = CollectionDoc {
        description: Some("订单服务的接口集合。".into()),
        variables: BTreeMap::from([("baseUrl".to_string(), "https://api.example.com".to_string())]),
        auth: Some(Auth::bearer("{{token}}")),
        headers: vec![KeyValueRow {
            key: "X-Tenant".into(),
            value: "demo".into(),
            ..Default::default()
        }],
        pre_request: Some("console.log('collection level')".into()),
        order: vec!["创建订单.yaml".to_string(), "查询".to_string()],
        postman: Some(PostmanMeta {
            id: "8a4c6f2e".into(),
            schema: "https://schema.getpostman.com/json/collection/v2.1.0/collection.json".into(),
        }),
        ..Default::default()
    };
    let text = serde_json::to_string(&collection).unwrap();
    let parsed: CollectionDoc = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, collection);
    let json: serde_json::Value = serde_json::to_value(&collection).unwrap();
    assert_eq!(json["type"], "collection");
    assert_eq!(json["preRequest"], "console.log('collection level')");

    let folder = FolderDoc {
        description: Some("查询类接口".into()),
        auth: Some(Auth {
            kind: AuthType::None,
            ..Default::default()
        }),
        order: vec!["查询详情.yaml".to_string()],
        ..Default::default()
    };
    let text = serde_json::to_string(&folder).unwrap();
    let parsed: FolderDoc = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, folder);
    let json: serde_json::Value = serde_json::to_value(&folder).unwrap();
    assert_eq!(json["type"], "folder");
}

#[test]
fn environment_and_global_docs_roundtrip() {
    let env = EnvironmentDoc {
        variables: BTreeMap::from([
            (
                "baseUrl".to_string(),
                "https://api.dev.example.com".to_string(),
            ),
            ("token".to_string(), "abc".to_string()),
        ]),
        ..Default::default()
    };
    let text = serde_json::to_string(&env).unwrap();
    let parsed: EnvironmentDoc = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, env);
    assert_eq!(serde_json::to_value(&env).unwrap()["type"], "environment");

    let global = EnvironmentDoc {
        doc_type: VarFileKind::Global,
        ..Default::default()
    };
    assert_eq!(serde_json::to_value(&global).unwrap()["type"], "global");
}

#[test]
fn kebab_case_body_modes() {
    assert_eq!(serde_json::to_value(BodyMode::None).unwrap(), "none");
    assert_eq!(serde_json::to_value(BodyMode::Raw).unwrap(), "raw");
    assert_eq!(
        serde_json::to_value(BodyMode::Urlencoded).unwrap(),
        "urlencoded"
    );
    assert_eq!(
        serde_json::to_value(BodyMode::FormData).unwrap(),
        "form-data"
    );
}

#[test]
fn numeric_looking_values_stay_strings_in_tables() {
    let row: KeyValueRow = serde_json::from_str(r#"{ "key": "page", "value": "1" }"#).unwrap();
    assert_eq!(row.value, "1");
}
