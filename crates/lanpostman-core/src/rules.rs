//! 提取与断言规则（LP4-08，技术文档 6.7）。
//!
//! 阶段 6（提取）在响应到达后执行 JSONPath，结果写入运行时覆盖层；
//! 阶段 7（断言）对响应执行无代码断言，结果记入 RunResult。
//! 单条规则失败不影响其他规则，也不影响 `outcome`。

use crate::jsonpath;
use crate::model::{AssertOp, AssertRule, AssertTarget, ExtractRule};
use serde_json::Value;

/// 提取结果（技术文档 6.5 的 extracts 字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractOutcome {
    pub variable: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 断言结果（技术文档 6.5 的 assertions 字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertOutcome {
    pub name: Option<String>,
    pub ok: bool,
    pub actual: Option<String>,
    pub message: Option<String>,
}

/// 断言上下文：状态码、响应头、响应体（JSON 解析后的值）、耗时。
pub struct AssertContext<'a> {
    pub status: u16,
    pub headers: &'a [(String, String)],
    pub body_json: Option<&'a Value>,
    pub body_text: Option<&'a str>,
    pub time_ms: u64,
}

/// 执行提取规则，返回每条的结果和要写入覆盖层的值。
///
/// 返回 (outcomes, (scope, key, value) 列表)。
pub fn run_extract(
    rules: &[ExtractRule],
    body_json: Option<&Value>,
) -> Vec<(ExtractOutcome, (crate::model::ExtractScope, String, String))> {
    let mut results = Vec::new();
    for rule in rules {
        let outcome = |ok: bool, error: Option<String>| {
            (
                ExtractOutcome {
                    variable: rule.variable.clone(),
                    ok,
                    error,
                },
                (
                    rule.scope,
                    rule.variable.clone(),
                    String::new(), // 占位，成功时替换
                ),
            )
        };

        if rule.json_path.trim().is_empty() || rule.variable.trim().is_empty() {
            results.push(outcome(
                false,
                Some("jsonPath 和 variable 不能为空".to_string()),
            ));
            continue;
        }

        let Some(body) = body_json else {
            results.push(outcome(false, Some("响应体不是 JSON".to_string())));
            continue;
        };

        match jsonpath::evaluate(&rule.json_path, body) {
            Err(e) => {
                results.push(outcome(false, Some(e.message)));
            }
            Ok(result) => {
                if result.values.is_empty() {
                    results.push(outcome(
                        false,
                        Some(format!("JSONPath 未命中：{}", rule.json_path)),
                    ));
                } else {
                    let value = result.values[0].clone();
                    results.push((
                        ExtractOutcome {
                            variable: rule.variable.clone(),
                            ok: true,
                            error: None,
                        },
                        (rule.scope, rule.variable.clone(), value),
                    ));
                }
            }
        }
    }
    results
}

/// 执行断言规则。
pub fn run_assert(rules: &[AssertRule], ctx: &AssertContext<'_>) -> Vec<AssertOutcome> {
    rules.iter().map(|rule| run_one_assert(rule, ctx)).collect()
}

fn run_one_assert(rule: &AssertRule, ctx: &AssertContext<'_>) -> AssertOutcome {
    let fail = |actual: Option<String>, msg: String| AssertOutcome {
        name: rule.name.clone(),
        ok: false,
        actual,
        message: Some(msg),
    };
    let pass = |actual: Option<String>| AssertOutcome {
        name: rule.name.clone(),
        ok: true,
        actual,
        message: None,
    };

    match rule.target {
        AssertTarget::Status => {
            let actual = ctx.status.to_string();
            let actual_c = actual.clone();
            match compare_values(&rule.op, &actual, &rule.value, |a, b| {
                numeric_or_string_cmp(a, b)
            }) {
                Ok(true) => pass(Some(actual_c)),
                Ok(false) => fail(
                    Some(actual.clone()),
                    format!("状态码 {actual} 不满足 {:?}", rule.op),
                ),
                Err(msg) => fail(Some(actual.clone()), msg),
            }
        }
        AssertTarget::Header => {
            let Some(header_name) = &rule.header else {
                return fail(None, "header 断言缺少 header 字段".to_string());
            };
            let actual = ctx
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(header_name))
                .map(|(_, v)| v.clone());
            match &rule.op {
                AssertOp::Exists => {
                    if actual.is_some() {
                        pass(actual)
                    } else {
                        fail(None, format!("响应头 {header_name} 不存在"))
                    }
                }
                AssertOp::NotExists => {
                    if actual.is_none() {
                        pass(None)
                    } else {
                        fail(actual, format!("响应头 {header_name} 存在"))
                    }
                }
                _ => match &actual {
                    None => fail(None, format!("响应头 {header_name} 不存在")),
                    Some(v) => {
                        let v_c = v.clone();
                        match compare_values(&rule.op, &v_c, &rule.value, string_cmp) {
                            Ok(true) => pass(Some(v_c)),
                            Ok(false) => {
                                fail(Some(v_c.clone()), format!("{v_c} 不满足 {:?}", rule.op))
                            }
                            Err(msg) => fail(Some(v_c), msg),
                        }
                    }
                },
            }
        }
        AssertTarget::Body => {
            let Some(path) = &rule.json_path else {
                return fail(None, "body 断言缺少 jsonPath 字段".to_string());
            };
            let Some(body) = ctx.body_json else {
                return fail(None, "响应体不是 JSON".to_string());
            };
            match jsonpath::evaluate(path, body) {
                Err(e) => fail(None, e.message),
                Ok(result) => {
                    if result.values.is_empty() {
                        match &rule.op {
                            AssertOp::NotExists => pass(None),
                            _ => fail(None, format!("JSONPath 未命中：{path}")),
                        }
                    } else {
                        let actual = result.values[0].clone();
                        let actual_c = actual.clone();
                        match compare_values(&rule.op, &actual, &rule.value, |a, b| {
                            numeric_or_string_cmp(a, b)
                        }) {
                            Ok(true) => pass(Some(actual_c)),
                            Ok(false) => fail(
                                Some(actual.clone()),
                                format!("{actual} 不满足 {:?}", rule.op),
                            ),
                            Err(msg) => fail(Some(actual.clone()), msg),
                        }
                    }
                }
            }
        }
        AssertTarget::Time => {
            let actual = ctx.time_ms.to_string();
            let actual_c = actual.clone();
            match compare_values(&rule.op, &actual, &rule.value, |a, b| {
                numeric_or_string_cmp(a, b)
            }) {
                Ok(true) => pass(Some(actual_c)),
                Ok(false) => fail(
                    Some(actual.clone()),
                    format!("{actual}ms 不满足 {:?}", rule.op),
                ),
                Err(msg) => fail(Some(actual.clone()), msg),
            }
        }
    }
}

/// 数值或字符串比较：两边都能解析为数字时按数值比较，否则按字符串。
fn numeric_or_string_cmp(a: &str, b: &str) -> Option<bool> {
    if let (Ok(an), Ok(bn)) = (a.parse::<f64>(), b.parse::<f64>()) {
        return Some(apply_op(an, bn));
    }
    string_cmp(a, b)
}

fn string_cmp(a: &str, b: &str) -> Option<bool> {
    Some(a == b)
}

fn apply_op<T: PartialOrd>(a: T, b: T) -> bool {
    a == b
}

fn compare_values(
    op: &AssertOp,
    actual: &str,
    expected: &str,
    cmp: impl Fn(&str, &str) -> Option<bool>,
) -> Result<bool, String> {
    match op {
        AssertOp::Eq => Ok(cmp(actual, expected).unwrap_or(false)),
        AssertOp::Neq => Ok(!cmp(actual, expected).unwrap_or(false)),
        AssertOp::Lt => numeric_cmp(actual, expected, |a, b| a < b),
        AssertOp::Lte => numeric_cmp(actual, expected, |a, b| a <= b),
        AssertOp::Gt => numeric_cmp(actual, expected, |a, b| a > b),
        AssertOp::Gte => numeric_cmp(actual, expected, |a, b| a >= b),
        AssertOp::Exists => Ok(!actual.is_empty()),
        AssertOp::NotExists => Ok(actual.is_empty()),
        AssertOp::Contains => Ok(actual.contains(expected)),
        AssertOp::NotContains => Ok(!actual.contains(expected)),
        AssertOp::Matches => Ok(regex_lite_match(actual, expected)),
        AssertOp::Type => {
            // expected 为 "string" | "number" | "boolean" | "object" | "array" | "null"
            // 这里由调用方（body 断言）传 actual 为字符串化后的值
            let type_name = if actual.parse::<f64>().is_ok() {
                "number"
            } else if actual == "true" || actual == "false" {
                "boolean"
            } else if actual == "null" {
                "null"
            } else if actual.starts_with('{') || actual.starts_with('[') {
                if actual.starts_with('[') {
                    "array"
                } else {
                    "object"
                }
            } else {
                "string"
            };
            Ok(type_name == expected)
        }
    }
}

fn numeric_cmp(a: &str, b: &str, op: impl Fn(f64, f64) -> bool) -> Result<bool, String> {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(an), Ok(bn)) => Ok(op(an, bn)),
        _ => Err(format!("无法将 {a:?} 或 {b:?} 解析为数字")),
    }
}

/// 极简正则匹配：支持 ^ 前缀锚、$ 后缀锚和字面量 contains。
/// 完整正则在后续版本补充。
fn regex_lite_match(text: &str, pattern: &str) -> bool {
    if let Some(inner) = pattern.strip_prefix('^') {
        if let Some(inner) = inner.strip_suffix('$') {
            return text == inner;
        }
        return text.starts_with(inner);
    }
    if let Some(inner) = pattern.strip_suffix('$') {
        return text.ends_with(inner);
    }
    text.contains(pattern)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn extract_rule(path: &str, var: &str) -> ExtractRule {
        ExtractRule {
            json_path: path.to_string(),
            variable: var.to_string(),
            ..Default::default()
        }
    }

    fn assert_rule(target: AssertTarget, op: AssertOp, value: &str) -> AssertRule {
        AssertRule {
            target,
            op,
            value: value.to_string(),
            ..Default::default()
        }
    }

    fn ctx(status: u16, body: Option<&Value>) -> AssertContext<'static> {
        AssertContext {
            status,
            headers: Box::leak(Box::new(vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("X-Custom".to_string(), "hello".to_string()),
            ])),
            body_json: body.map(|b| Box::leak(Box::new(b.clone())) as &'static Value),
            body_text: None,
            time_ms: 200,
        }
    }

    #[test]
    fn extract_basic() {
        let body = json!({"id": 42, "name": "tom"});
        let rules = vec![
            extract_rule("$.id", "userId"),
            extract_rule("$.nonexistent", "nope"),
        ];
        let results = run_extract(&rules, Some(&body));
        assert_eq!(results.len(), 2);
        assert!(results[0].0.ok);
        assert_eq!(results[0].1 .2, "42");
        assert!(!results[1].0.ok);
    }

    #[test]
    fn extract_not_json_body() {
        let rules = vec![extract_rule("$.id", "userId")];
        let results = run_extract(&rules, None);
        assert!(!results[0].0.ok);
        assert!(results[0].0.error.as_deref().unwrap().contains("JSON"));
    }

    #[test]
    fn assert_status_eq() {
        let results = run_assert(
            &[assert_rule(AssertTarget::Status, AssertOp::Eq, "200")],
            &ctx(200, None),
        );
        assert!(results[0].ok);
        let results = run_assert(
            &[assert_rule(AssertTarget::Status, AssertOp::Eq, "404")],
            &ctx(200, None),
        );
        assert!(!results[0].ok);
    }

    #[test]
    fn assert_status_numeric_comparison() {
        let results = run_assert(
            &[assert_rule(AssertTarget::Status, AssertOp::Lt, "300")],
            &ctx(200, None),
        );
        assert!(results[0].ok);
        let results = run_assert(
            &[assert_rule(AssertTarget::Status, AssertOp::Gt, "300")],
            &ctx(200, None),
        );
        assert!(!results[0].ok);
    }

    #[test]
    fn assert_header_exists_and_value() {
        let results = run_assert(
            &[AssertRule {
                target: AssertTarget::Header,
                op: AssertOp::Exists,
                header: Some("X-Custom".into()),
                ..Default::default()
            }],
            &ctx(200, None),
        );
        assert!(results[0].ok);
    }

    #[test]
    fn assert_body_jsonpath() {
        let body = json!({"data": {"user": {"name": "tom", "age": 25}}});
        let results = run_assert(
            &[AssertRule {
                target: AssertTarget::Body,
                op: AssertOp::Eq,
                value: "tom".into(),
                json_path: Some("$.data.user.name".into()),
                ..Default::default()
            }],
            &ctx(200, Some(&body)),
        );
        assert!(results[0].ok);
    }

    #[test]
    fn assert_body_not_exists_when_path_misses() {
        let body = json!({"a": 1});
        let results = run_assert(
            &[AssertRule {
                target: AssertTarget::Body,
                op: AssertOp::NotExists,
                json_path: Some("$.nonexistent".into()),
                ..Default::default()
            }],
            &ctx(200, Some(&body)),
        );
        assert!(results[0].ok);
    }

    #[test]
    fn assert_time_lt() {
        let results = run_assert(
            &[assert_rule(AssertTarget::Time, AssertOp::Lt, "500")],
            &ctx(200, None),
        );
        assert!(results[0].ok);
    }

    #[test]
    fn assert_type_check() {
        let body = json!({"count": 42, "name": "tom", "items": [1]});
        let results = run_assert(
            &[
                AssertRule {
                    target: AssertTarget::Body,
                    op: AssertOp::Type,
                    value: "number".into(),
                    json_path: Some("$.count".into()),
                    ..Default::default()
                },
                AssertRule {
                    target: AssertTarget::Body,
                    op: AssertOp::Type,
                    value: "string".into(),
                    json_path: Some("$.name".into()),
                    ..Default::default()
                },
                AssertRule {
                    target: AssertTarget::Body,
                    op: AssertOp::Type,
                    value: "array".into(),
                    json_path: Some("$.items".into()),
                    ..Default::default()
                },
            ],
            &ctx(200, Some(&body)),
        );
        assert!(results.iter().all(|r| r.ok), "{:?}", results);
    }

    #[test]
    fn assert_contains_and_matches() {
        let body = json!({"msg": "hello world"});
        let results = run_assert(
            &[
                AssertRule {
                    target: AssertTarget::Body,
                    op: AssertOp::Contains,
                    value: "world".into(),
                    json_path: Some("$.msg".into()),
                    ..Default::default()
                },
                AssertRule {
                    target: AssertTarget::Body,
                    op: AssertOp::Matches,
                    value: "^hello".into(),
                    json_path: Some("$.msg".into()),
                    ..Default::default()
                },
            ],
            &ctx(200, Some(&body)),
        );
        assert!(results.iter().all(|r| r.ok), "{:?}", results);
    }

    #[test]
    fn numeric_or_string_comparison() {
        // 两边都是数字时按数值比较
        assert_eq!(numeric_or_string_cmp("10", "9"), Some(false));
        assert_eq!(numeric_or_string_cmp("10", "10"), Some(true));
        assert_eq!(numeric_or_string_cmp("10", "10"), Some(true));
        // 字符串比较
        assert_eq!(string_cmp("abc", "abc"), Some(true));
        assert_eq!(string_cmp("abc", "abd"), Some(false));
    }
}
