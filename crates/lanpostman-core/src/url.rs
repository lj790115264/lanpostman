//! URL 与参数表的纯规则（技术文档 8.4、6.4）。
//!
//! 编辑时的拆分合并不做编码（所见即所存）；发送前才用
//! [`encode_url_component`] 编码。

use crate::model::KeyValueRow;

/// `split_url` 的结果。
///
/// `base` 是基础部分（不含 `?` 与参数），`fragment` 是 `#` 起的片段
/// （含 `#`，原样保留）。技术文档 8.4 说"# 之后属于基础部分"——实现上
/// 把片段单独存放以保证 `join_url(split_url(x)) == x`，界面把它显示在
/// 基础部分末尾。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SplitUrl {
    pub base: String,
    pub params: Vec<(String, String)>,
    pub fragment: String,
}

/// 把 URL 文本拆成基础部分与参数表（技术文档 8.4）。
///
/// 以第一个 `?` 为界；参数部分按 `&` 拆分，每段以第一个 `=` 分成键和值，
/// 没有 `=` 的段值视为空。`#` 之后的任何内容都不参与参数解析。
/// 不做百分号解码，所见即所存。
pub fn split_url(text: &str) -> SplitUrl {
    // '#' 在 '?' 之前：整段都是基础部分，不解析参数
    let hash_idx = text.find('#');
    if let Some(h) = hash_idx {
        if let Some(q) = text.find('?') {
            if q < h {
                return SplitUrl {
                    base: text[..q].to_string(),
                    params: parse_params(&text[q + 1..h]),
                    fragment: text[h..].to_string(),
                };
            }
        }
        return SplitUrl {
            base: text[..h].to_string(),
            params: Vec::new(),
            fragment: text[h..].to_string(),
        };
    }

    match text.find('?') {
        None => SplitUrl {
            base: text.to_string(),
            params: Vec::new(),
            fragment: String::new(),
        },
        Some(q) => {
            let region = &text[q + 1..];
            if region.is_empty() {
                // "a?" 的 '?' 没有携带参数，留在基础部分里保证往返
                SplitUrl {
                    base: text.to_string(),
                    params: Vec::new(),
                    fragment: String::new(),
                }
            } else {
                SplitUrl {
                    base: text[..q].to_string(),
                    params: parse_params(region),
                    fragment: String::new(),
                }
            }
        }
    }
}

fn parse_params(region: &str) -> Vec<(String, String)> {
    region
        .split('&')
        .map(|seg| match seg.split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (seg.to_string(), String::new()),
        })
        .collect()
}

/// 把基础部分与参数行拼回 URL 文本（技术文档 8.4）。
///
/// 参数行原样拼接（不编码）；没有任何参数时不产生 `?`。
/// 键值都为空的行拼成空段（`?&a=1` 往返需要）；因此输入里字面的 `=`
/// 段（键值都空）往返后变成空段，属于已知取舍。
pub fn join_url(base: &str, params: &[(String, String)], fragment: &str) -> String {
    let mut out = String::from(base);
    if !params.is_empty() {
        // 值为空的行拼成不带 `=` 的裸键（`?flag`），空键空值拼成空段（`?&a=1`）。
        // 已知取舍：字面的 `flag=` 往返后归一为 `flag`。
        let qs = params
            .iter()
            .map(|(k, v)| {
                if v.is_empty() {
                    k.clone()
                } else {
                    format!("{k}={v}")
                }
            })
            .collect::<Vec<_>>()
            .join("&");
        out.push('?');
        out.push_str(&qs);
    }
    out.push_str(fragment);
    out
}

/// 按技术文档 8.4 的规则，把 URL 输入框解析出的参数合并进现有表格行。
///
/// 1. 键和值都相同的现有行被沿用（保留描述），并设为启用；
/// 2. 其余解析结果新建启用行；
/// 3. 现有启用的行如果不在解析结果里，删除；
/// 4. 现有禁用的行不在解析结果里时保留不动。
///
/// 结果顺序：解析结果在前（沿用的行保留其描述），未匹配的禁用行按原顺序追加。
pub fn merge_url_params(
    existing: Vec<KeyValueRow>,
    incoming: &[(String, String)],
) -> Vec<KeyValueRow> {
    let mut matched: Vec<Option<KeyValueRow>> = existing.into_iter().map(Some).collect();
    let mut result: Vec<KeyValueRow> = Vec::with_capacity(incoming.len());

    for (key, value) in incoming {
        // 找键值都相同的第一个行（不论是否禁用）沿用，并设为启用（技术文档 8.4 规则 1）
        if let Some(slot) = matched
            .iter_mut()
            .find(|row| matches!(row, Some(r) if r.key == *key && r.value == *value))
        {
            let mut row = slot.take().expect("匹配槽位存在");
            row.disabled = false;
            result.push(row);
        } else {
            result.push(KeyValueRow {
                key: key.clone(),
                value: value.clone(),
                disabled: false,
                description: None,
            });
        }
    }

    // 未匹配的禁用行保留；未匹配的启用行删除
    // 未匹配的禁用行保留；未匹配的启用行删除
    result.extend(matched.into_iter().flatten().filter(|row| row.disabled));
    result
}

/// 发送前对参数键或值做百分号编码（技术文档 6.4）。
///
/// 保留 `A-Z a-z 0-9 - _ . ~`；空格编码为 `%20`（不用 `+`）；
/// 已是合法 `%XX` 的序列不重复编码；其余字节按 UTF-8 编码为 `%XX`。
pub fn encode_url_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if is_unreserved(b) {
            out.push(b as char);
            i += 1;
        } else if b == b'%' && i + 2 < bytes.len() + 1 && is_hex_escaped(bytes, i) {
            // 已编码的 %XX 原样保留（连续两个字节即可判断）
            out.push('%');
            out.push(bytes[i + 1] as char);
            out.push(bytes[i + 2] as char);
            i += 3;
        } else {
            // 多字节 UTF-8：按字节逐个编码
            let ch_len = utf8_len(b);
            for byte in &bytes[i..i + ch_len] {
                out.push_str(&format!("%{byte:02X}"));
            }
            i += ch_len;
        }
    }
    out
}

fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
}

fn is_hex_escaped(bytes: &[u8], i: usize) -> bool {
    i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit()
}

fn utf8_len(first_byte: u8) -> usize {
    match first_byte {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        // 无效首字节按 1 处理，避免越界
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_without_query() {
        let s = split_url("https://api.example.com/users");
        assert_eq!(s.base, "https://api.example.com/users");
        assert!(s.params.is_empty());
        assert_eq!(
            join_url(&s.base, &s.params, &s.fragment),
            "https://api.example.com/users"
        );
    }

    #[test]
    fn split_basic_query() {
        let s = split_url("https://x.io/p?a=1&b=2");
        assert_eq!(s.base, "https://x.io/p");
        assert_eq!(
            s.params,
            vec![("a".into(), "1".into()), ("b".into(), "2".into())]
        );
    }

    #[test]
    fn segment_without_equals_gets_empty_value() {
        let s = split_url("/p?flag&b=2");
        assert_eq!(
            s.params,
            vec![("flag".into(), "".into()), ("b".into(), "2".into())]
        );
        // 值里再出现 = 属于值本身（按第一个 = 切）
        let s = split_url("/p?token=abc=def");
        assert_eq!(s.params, vec![("token".into(), "abc=def".into())]);
    }

    #[test]
    fn duplicate_keys_are_kept() {
        let s = split_url("/p?a=1&a=2");
        assert_eq!(
            s.params,
            vec![("a".into(), "1".into()), ("a".into(), "2".into())]
        );
    }

    #[test]
    fn fragment_before_query_is_never_parsed() {
        let s = split_url("/page#sec?weird=1");
        assert_eq!(s.base, "/page");
        assert!(s.params.is_empty());
        assert_eq!(s.fragment, "#sec?weird=1");
        assert_eq!(
            join_url(&s.base, &s.params, &s.fragment),
            "/page#sec?weird=1"
        );
    }

    #[test]
    fn fragment_after_query_is_preserved() {
        let s = split_url("/p?a=1#top");
        assert_eq!(s.base, "/p");
        assert_eq!(s.params, vec![("a".into(), "1".into())]);
        assert_eq!(s.fragment, "#top");
        assert_eq!(join_url(&s.base, &s.params, &s.fragment), "/p?a=1#top");
    }

    #[test]
    fn trailing_question_mark_stays_in_base() {
        let s = split_url("/p?");
        assert_eq!(s.base, "/p?");
        assert!(s.params.is_empty());
        assert_eq!(join_url(&s.base, &s.params, &s.fragment), "/p?");
    }

    #[test]
    fn empty_segments_are_kept_for_roundtrip() {
        let s = split_url("/p?&b=1");
        assert_eq!(
            s.params,
            vec![("".into(), "".into()), ("b".into(), "1".into())]
        );
        assert_eq!(join_url(&s.base, &s.params, &s.fragment), "/p?&b=1");
    }

    #[test]
    fn explicit_empty_value_normalizes_to_bare_key() {
        // join 的已知取舍：字面的 `b=` 往返后归一为 `b`（join_url 文档）
        let s = split_url("https://x.io/p?a=1&b=");
        assert_eq!(
            join_url(&s.base, &s.params, &s.fragment),
            "https://x.io/p?a=1&b"
        );
    }

    #[test]
    fn join_url_without_params_has_no_question_mark() {
        assert_eq!(join_url("/p", &[], ""), "/p");
    }

    #[test]
    fn split_join_roundtrip_on_representative_inputs() {
        // 注意："?b="（显式空值）不在列表里——按 join 的归一化规则它会变成 "?b"
        for text in [
            "https://x.io",
            "https://x.io/p?a=1",
            "https://x.io/p?flag&b=2&a=1",
            "/p?a=1#top",
            "/page#s?x=1",
            "/p?",
            "?a=1",
            "/p?&b=1",
            "https://x.io/p?k=1%20&m=%ZZ",
        ] {
            let s = split_url(text);
            assert_eq!(
                join_url(&s.base, &s.params, &s.fragment),
                text,
                "roundtrip {text}"
            );
        }
    }

    #[test]
    fn merge_reuses_rows_with_same_key_and_value() {
        let existing = vec![KeyValueRow {
            key: "a".into(),
            value: "1".into(),
            disabled: true,
            description: Some("保留描述".into()),
        }];
        let merged = merge_url_params(existing, &[("a".into(), "1".into())]);
        assert_eq!(merged.len(), 1);
        assert!(!merged[0].disabled);
        assert_eq!(merged[0].description.as_deref(), Some("保留描述"));
    }

    #[test]
    fn merge_adds_new_and_removes_unmatched_enabled_rows() {
        let existing = vec![
            KeyValueRow {
                key: "old".into(),
                value: "1".into(),
                ..Default::default()
            },
            KeyValueRow {
                key: "keep".into(),
                value: "2".into(),
                ..Default::default()
            },
        ];
        let merged = merge_url_params(
            existing,
            &[("keep".into(), "2".into()), ("new".into(), "3".into())],
        );
        let keys: Vec<&str> = merged.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["keep", "new"]);
    }

    #[test]
    fn merge_keeps_disabled_rows_not_in_input() {
        let existing = vec![KeyValueRow {
            key: "draft".into(),
            value: "1".into(),
            disabled: true,
            description: Some("测试环境才加".into()),
        }];
        let merged = merge_url_params(existing, &[("a".into(), "1".into())]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].key, "a");
        assert!(merged[1].disabled);
        assert_eq!(merged[1].key, "draft");
    }

    #[test]
    fn merge_incoming_order_wins() {
        let existing = vec![KeyValueRow {
            key: "b".into(),
            value: "2".into(),
            ..Default::default()
        }];
        let merged = merge_url_params(
            existing,
            &[
                ("b".into(), "9".into()),
                ("b".into(), "2".into()),
                ("a".into(), "1".into()),
            ],
        );
        // "b=2" 沿用原行；"b=9" 是新行
        assert_eq!(merged[0].value, "9");
        assert_eq!(merged[1].value, "2");
        assert_eq!(merged[2].key, "a");
    }

    #[test]
    fn encode_keeps_unreserved() {
        assert_eq!(encode_url_component("abc-XYZ_09.~"), "abc-XYZ_09.~");
    }

    #[test]
    fn encode_space_is_percent20_not_plus() {
        assert_eq!(encode_url_component("a b"), "a%20b");
        assert_eq!(encode_url_component("+"), "%2B");
    }

    #[test]
    fn encode_already_escaped_sequence_is_kept() {
        assert_eq!(encode_url_component("a%20b"), "a%20b");
        assert_eq!(encode_url_component("%2F"), "%2F");
        // 大小写十六进制原样保留
        assert_eq!(encode_url_component("%2f"), "%2f");
    }

    #[test]
    fn encode_lone_percent_is_escaped() {
        assert_eq!(encode_url_component("100%"), "100%25");
        // "%2" 不是合法转义，% 要编码
        assert_eq!(encode_url_component("%2"), "%252");
    }

    #[test]
    fn encode_multibyte_utf8() {
        assert_eq!(encode_url_component("中"), "%E4%B8%AD");
        assert_eq!(encode_url_component("a&b=c"), "a%26b%3Dc");
        assert_eq!(encode_url_component("😀"), "%F0%9F%98%80");
    }

    #[test]
    fn encode_empty_and_mixed() {
        assert_eq!(encode_url_component(""), "");
        assert_eq!(encode_url_component("x=1 2&y%20"), "x%3D1%202%26y%20");
    }
}
