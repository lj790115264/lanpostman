//! 随机模型的往返性质测试（LP1-04，技术文档 5.8）。
//!
//! 随机字符串覆盖容易出问题的形态：首尾空白、冒号加空格、引号、
//! `{{}}`、换行、制表符、回车、emoji、看起来像数字的文本。

use crate::format::{emit, parse};
use crate::model::{Body, KeyValueRow, RawLanguage, RequestDoc};
use proptest::prelude::*;

const TRICKY_CHARS: &[char] = &[
    'a', 'A', 'z', '0', '9', ' ', '\t', '\n', '\r', ':', '#', '-', '\'', '"', '`', '{', '}', '[',
    ']', ',', '*', '&', '!', '|', '>', '%', '@', '~', '.', '=', '+', '$', ';', '/', '\\', '?',
    '中', '文', '😀',
];

fn tricky_char() -> impl Strategy<Value = char> {
    (0u8..TRICKY_CHARS.len() as u8).prop_map(|i| TRICKY_CHARS[i as usize])
}

fn tricky() -> impl Strategy<Value = String> {
    proptest::collection::vec(tricky_char(), 0..24).prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn request_model_roundtrip(
        url in tricky(),
        key in tricky(),
        value in tricky(),
        description in tricky(),
        token in tricky(),
        body_text in tricky(),
    ) {
        let doc = RequestDoc {
            url,
            query: vec![KeyValueRow { key, value, disabled: false, description: None }],
            auth: Some(crate::model::Auth::bearer(token)),
            body: Some(Body::raw(RawLanguage::Text, body_text)),
            description: Some(description),
            ..Default::default()
        };
        let yaml = emit::emit_request(&doc);
        let parsed = parse::parse_request(&yaml, None).expect("自己输出的 YAML 必须能解析");
        prop_assert!(parsed.issues.is_empty(), "自己输出的 YAML 不应产生问题：{:?}", parsed.issues);
        prop_assert_eq!(parsed.doc, doc);
    }

    #[test]
    fn emitted_yaml_never_contains_bare_cr_or_crlf(text in tricky()) {
        let doc = RequestDoc {
            description: Some(text),
            ..Default::default()
        };
        let yaml = emit::emit_request(&doc);
        // 输出不变量（技术文档 5.8）：除双引号转义外不应有裸 CR / CRLF
        prop_assert!(!yaml.contains("\r\n"));
        prop_assert!(!yaml.contains('\r'));
    }
}
