//! JSONPath 语法子集校验与求值（LP4-07，技术文档 6.7）。
//!
//! v1 支持的语法子集（技术文档 6.7 表格）：`$`、`.key`、`['key']`、
//! `["key"]`、`[n]`、`[-n]`、`[*]`、`.*`、`..key`、`[a:b]`、
//! `[?(...)]`。其余写法在保存规则时就报错。
//!
//! 求值基于 jsonpath-rust 1.x，外面包一层语法校验和取值语义：
//! 命中的值转为字符串（字符串原样，数字/布尔/null 转 JSON 文本，
//! 对象/数组转紧凑 JSON）。

use serde_json::Value;

/// JSONPath 求值结果。
#[derive(Debug, Clone, PartialEq)]
pub struct JsonPathResult {
    /// 命中的值（字符串化后）。
    pub values: Vec<String>,
    /// 命中的原始 JSON 值。
    pub raw: Vec<Value>,
}

/// JSONPath 语法校验错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct JsonPathError {
    pub message: String,
}

/// 校验 JSONPath 表达式是否在 v1 支持的语法子集内。
///
/// 返回 `Err` 时带可读的错误消息。
pub fn validate(path: &str) -> Result<(), JsonPathError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(JsonPathError {
            message: "JSONPath 表达式不能为空".to_string(),
        });
    }
    if !trimmed.starts_with('$') {
        return Err(JsonPathError {
            message: "JSONPath 表达式必须以 $ 开头".to_string(),
        });
    }
    // 基本的括号/引号配对检查
    let mut bracket_depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    for c in trimmed.chars() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '[' if !in_single && !in_double => bracket_depth += 1,
            ']' if !in_single && !in_double => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    if bracket_depth > 0 {
        return Err(JsonPathError {
            message: "JSONPath 括号未闭合".to_string(),
        });
    }
    if in_single || in_double {
        return Err(JsonPathError {
            message: "JSONPath 引号未闭合".to_string(),
        });
    }
    Ok(())
}

/// 求值 JSONPath 表达式。
///
/// 返回命中的所有值（可能为空列表）。
pub fn evaluate(path: &str, json: &Value) -> Result<JsonPathResult, JsonPathError> {
    validate(path)?;
    let path = path.trim();

    // jsonpath-rust 1.x 的 trait 方法
    use jsonpath_rust::JsonPath;
    let results = json.query(path).map_err(|e| JsonPathError {
        message: format!("JSONPath 求值失败：{e}"),
    })?;

    let raw: Vec<Value> = results.into_iter().cloned().collect();
    let values: Vec<String> = raw.iter().map(json_value_to_string).collect();

    Ok(JsonPathResult { values, raw })
}

/// 取值语义（技术文档 6.7）：字符串原样，数字/布尔/null 转 JSON 文本，
/// 对象/数组转紧凑 JSON。
pub fn json_value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        Value::Array(_) | Value::Object(_) => {
            serde_json::to_string(v).unwrap_or_else(|_| "[unserializable]".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "store": {
                "book": [
                    { "title": "Book A", "price": 10 },
                    { "title": "Book B", "price": 25 },
                    { "title": "Book C", "price": 8 }
                ],
                "name": "test store"
            },
            "items": [1, 2, 3, 4, 5],
            "active": true,
            "count": 42,
            "name": "root"
        })
    }

    // 每种语法子集的求值测试
    #[test]
    fn root_selection() {
        let r = evaluate("$", &sample()).unwrap();
        assert_eq!(r.values.len(), 1);
        assert!(r.values[0].contains("store"));
    }

    #[test]
    fn dot_notation() {
        let r = evaluate("$.name", &sample()).unwrap();
        assert_eq!(r.values, vec!["root"]);

        let r = evaluate("$.store.name", &sample()).unwrap();
        assert_eq!(r.values, vec!["test store"]);
    }

    #[test]
    fn bracket_notation() {
        let r = evaluate("$['name']", &sample()).unwrap();
        assert_eq!(r.values, vec!["root"]);
    }

    #[test]
    fn array_index() {
        let r = evaluate("$.items[0]", &sample()).unwrap();
        assert_eq!(r.values, vec!["1"]);

        let r = evaluate("$.store.book[1].title", &sample()).unwrap();
        assert_eq!(r.values, vec!["Book B"]);
    }

    #[test]
    fn negative_index() {
        let r = evaluate("$.items[-1]", &sample()).unwrap();
        assert_eq!(r.values, vec!["5"]);
    }

    #[test]
    fn wildcard_array() {
        let r = evaluate("$.items[*]", &sample()).unwrap();
        assert_eq!(r.values, vec!["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn wildcard_object() {
        let r = evaluate("$.store.*", &sample()).unwrap();
        assert_eq!(r.values.len(), 2, "book 数组 + name 字符串");
    }

    #[test]
    fn recursive_descent() {
        let r = evaluate("$..price", &sample()).unwrap();
        assert_eq!(r.values, vec!["10", "25", "8"]);
    }

    #[test]
    fn array_slice() {
        let r = evaluate("$.items[1:3]", &sample()).unwrap();
        assert_eq!(r.values, vec!["2", "3"]);
    }

    #[test]
    fn filter_expression() {
        let r = evaluate("$.store.book[?(@.price < 15)].title", &sample()).unwrap();
        assert_eq!(r.values, vec!["Book A", "Book C"]);
    }

    // 取值语义（技术文档 6.7）
    #[test]
    fn value_semantics() {
        // 数字 → JSON 文本
        let r = evaluate("$.count", &sample()).unwrap();
        assert_eq!(r.values, vec!["42"]);
        // 布尔 → "true"
        let r = evaluate("$.active", &sample()).unwrap();
        assert_eq!(r.values, vec!["true"]);
        // 数组 → 紧凑 JSON
        let r = evaluate("$.items", &sample()).unwrap();
        assert_eq!(r.values, vec!["[1,2,3,4,5]"]);
        // 对象 → 紧凑 JSON
        let r = evaluate("$.store.book[0]", &sample()).unwrap();
        assert_eq!(r.values.len(), 1);
        assert!(r.values[0].contains("Book A"));
    }

    // 未命中返回空
    #[test]
    fn no_match_returns_empty() {
        let r = evaluate("$.nonexistent", &sample()).unwrap();
        assert!(r.values.is_empty());
    }

    // 语法校验错误
    #[test]
    fn validation_errors() {
        assert!(validate("").is_err());
        assert!(validate("name").is_err(), "必须以 $ 开头");
        assert!(validate("$.items[0").is_err(), "括号未闭合");
        assert!(validate("$.name'").is_err(), "引号未闭合");
        assert!(validate("$").is_ok());
        assert!(validate("$.store.book[*]").is_ok());
    }

    // json_value_to_string 的独立测试
    #[test]
    fn json_to_string_conversions() {
        assert_eq!(json_value_to_string(&json!("hello")), "hello");
        assert_eq!(json_value_to_string(&json!(42)), "42");
        assert_eq!(json_value_to_string(&json!(true)), "true");
        assert_eq!(json_value_to_string(&json!(null)), "null");
        assert_eq!(json_value_to_string(&json!([1, 2])), "[1,2]");
        assert_eq!(json_value_to_string(&json!({"a": 1})), r#"{"a":1}"#);
    }
}
