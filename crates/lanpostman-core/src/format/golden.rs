//! 金样本测试（LP1-04，技术文档 5.8）。
//!
//! 对 `tests/fixtures/format/` 下的每个金样本验证：
//! 1. `emit(parse(x)) == x`（字节相等）——"打开不修改直接保存，git diff 为空"的来源；
//! 2. `parse(emit(m)) == m`（输出稳定）；
//! 3. 输出不变量：UTF-8、LF、单个末尾换行。

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/format/",
            $name
        ))
    };
}

fn check_invariants(text: &str) {
    assert!(text.ends_with('\n'), "必须以单个换行结尾");
    assert!(!text.ends_with("\n\n"), "不能有连续末尾换行");
    assert!(!text.contains('\r'), "不能有 CR");
}

#[test]
fn golden_request_full_roundtrip() {
    let text = fixture!("request_full.yaml");
    let parsed = super::parse::parse_request(text, Some("request_full.yaml")).expect("解析失败");
    check_invariants(text);
    assert_eq!(super::emit::emit_request(&parsed.doc), text);
}

#[test]
fn golden_request_minimal_roundtrip() {
    let text = fixture!("request_minimal.yaml");
    let parsed = super::parse::parse_request(text, None).expect("解析失败");
    assert_eq!(super::emit::emit_request(&parsed.doc), text);
    assert_eq!(parsed.doc, crate::model::RequestDoc::default());
}

#[test]
fn golden_collection_roundtrip() {
    let text = fixture!("collection.yaml");
    let parsed = super::parse::parse_collection(text, None).expect("解析失败");
    check_invariants(text);
    assert_eq!(super::emit::emit_collection(&parsed.doc), text);
}

#[test]
fn golden_folder_roundtrip() {
    let text = fixture!("folder.yaml");
    let parsed = super::parse::parse_folder(text, None).expect("解析失败");
    check_invariants(text);
    assert_eq!(super::emit::emit_folder(&parsed.doc), text);
}

#[test]
fn golden_environment_roundtrip() {
    let text = fixture!("environment.yaml");
    let parsed =
        super::parse::parse_environment(text, crate::model::VarFileKind::Environment, None)
            .expect("解析失败");
    check_invariants(text);
    assert_eq!(super::emit::emit_environment(&parsed.doc), text);
}

/// 输出稳定：`emit(m) == emit(parse(emit(m)))`（技术文档 5.8）。
#[test]
fn output_is_stable_after_reparse() {
    let doc = crate::model::RequestDoc {
        method: "POST".into(),
        url: "{{base}}/x".into(),
        query: vec![crate::model::KeyValueRow {
            key: "a".into(),
            value: "multi\nline".into(),
            disabled: true,
            description: Some("desc: with colon".into()),
        }],
        auth: Some(crate::model::Auth::basic("tom", "s'ecret")),
        body: Some(crate::model::Body::raw(
            crate::model::RawLanguage::Json,
            "{\n  \"a\": [1, 2],\n  \"b\": true\n}\n",
        )),
        description: Some("第一段\n\n第三段\n".into()),
        ..Default::default()
    };
    let once = super::emit::emit_request(&doc);
    let reparsed = super::parse::parse_request(&once, None).expect("再解析失败");
    let twice = super::emit::emit_request(&reparsed.doc);
    assert_eq!(once, twice, "输出必须稳定");
    assert_eq!(reparsed.doc, doc, "parse(emit(m)) == m");
}
