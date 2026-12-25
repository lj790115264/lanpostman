//! 脚本静态分析（LP5-03，技术文档 6.8）。
//!
//! 只把脚本解析成 AST（oxc），绝不执行——导入他人集合时的安全前提。
//! 检查项按 6.8 的表：问题码、级别、行列号、命中的代码片段、可执行的
//! 说明。局限（6.8）：静态分析看不到运行时信息（如把 `pm` 赋给别的
//! 变量再调用），结果只作提示，运行时以沙箱实际行为为准。

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, MemberExpression, NewExpression, StaticMemberExpression};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};

/// 单条分析结果（问题码、级别、行列号、片段、可执行的说明）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptIssue {
    pub code: String,
    /// `info` | `warning` | `error`。
    pub level: String,
    /// 1 起始行号。
    pub line: u32,
    /// 1 起始列号。
    pub column: u32,
    /// 命中的代码片段。
    pub snippet: String,
    pub message: String,
}

/// 引擎实际挂载的 pm 成员（技术文档 6.6）。
const PM_SUPPORTED: [&str; 7] = [
    "environment",
    "globals",
    "collection",
    "variables",
    "request",
    "info",
    "sendRequest",
];

/// 明确不支持的 pm 成员（Postman 语义，沙箱永不存在）。
const PM_KNOWN_UNSUPPORTED: [&str; 6] = [
    "test",
    "response",
    "assertion",
    "expect",
    "respondTo",
    "execution",
];

/// 不支持的全局函数（6.8 示例清单 + 常见的沙箱外 API）。
const UNSUPPORTED_GLOBALS: [&str; 6] = [
    "setTimeout",
    "setInterval",
    "clearTimeout",
    "clearInterval",
    "fetch",
    "XMLHttpRequest",
];

/// require 白名单（内置库，技术文档 6.6）。
const REQUIRE_WHITELIST: [&str; 4] = ["crypto-js", "lodash", "moment", "uuid"];

/// 分析一个脚本（不执行）。返回问题列表；语法错误只有一条
/// `script.syntax_error`。
pub fn analyze_script(source: &str) -> Vec<ScriptIssue> {
    let allocator = Allocator::default();
    // 脚本（非模块）：与 QuickJS 沙箱的执行形态一致
    let source_type = SourceType::default().with_module(false);
    let ret = Parser::new(&allocator, source, source_type).parse();

    let mut issues = Vec::new();
    if !ret.diagnostics.is_empty() {
        for d in ret.diagnostics.errors() {
            let spans = d.labels.iter().map(|l| l.span());
            let (line, column) = first_position(source, spans.clone());
            issues.push(ScriptIssue {
                code: "script.syntax_error".to_string(),
                level: "error".to_string(),
                line,
                column,
                snippet: first_label_snippet(source, spans),
                message: format!("脚本无法解析：{}", d.message),
            });
        }
        return issues;
    }

    let mut walker = Analyzer {
        source,
        issues: &mut issues,
    };
    walker.visit_program(&ret.program);
    issues
}

struct Analyzer<'s, 'i> {
    source: &'s str,
    issues: &'i mut Vec<ScriptIssue>,
}

impl<'s, 'i> Analyzer<'s, 'i> {
    fn push(&mut self, code: &str, level: &str, span: Span, message: impl Into<String>) {
        let (line, column) = position_of(self.source, span.start);
        let snippet = snippet_of(self.source, span);
        self.issues.push(ScriptIssue {
            code: code.to_string(),
            level: level.to_string(),
            line,
            column,
            snippet,
            message: message.into(),
        });
    }

    /// 静态成员访问：`pm.xxx`、`postman.xxx`。
    fn check_static_member(&mut self, expr: &StaticMemberExpression<'_>) {
        let Expression::Identifier(obj) = &expr.object else {
            return;
        };
        match obj.name.as_str() {
            "pm" => {
                let prop = expr.property.name.as_str();
                if PM_KNOWN_UNSUPPORTED.contains(&prop) {
                    self.push(
                        "script.unsupported_api",
                        "warning",
                        expr.span,
                        format!("沙箱不提供 pm.{prop}；断言用提取/断言规则，读响应用发送结果面板"),
                    );
                } else if !PM_SUPPORTED.contains(&prop) {
                    self.push(
                        "script.unknown_api",
                        "warning",
                        expr.span,
                        format!(
                            "pm.{prop} 不在支持的 API 清单里；可用 pm.environment / globals / collection / variables / request / info / sendRequest"
                        ),
                    );
                }
            }
            "postman" => {
                self.push(
                    "script.unsupported_api",
                    "warning",
                    expr.span,
                    format!(
                        "沙箱不提供 postman.*（如 postman.{}）；请改用 pm.*",
                        expr.property.name
                    ),
                );
            }
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for Analyzer<'_, '_> {
    fn visit_member_expression(&mut self, expr: &MemberExpression<'a>) {
        match expr {
            MemberExpression::StaticMemberExpression(e) => self.check_static_member(e),
            MemberExpression::ComputedMemberExpression(e) => {
                // pm[key]：计算属性访问，静态分析看不到属性名
                if let Expression::Identifier(obj) = &e.object {
                    if obj.name == "pm" {
                        self.push(
                            "script.unanalyzable",
                            "info",
                            e.span,
                            "用计算属性访问 pm（pm[...]），静态分析无法检查；建议改成 pm.environment.get(\"…\") 等固定写法".to_string(),
                        );
                    }
                }
            }
            MemberExpression::PrivateFieldExpression(_) => {}
        }
        // 继续遍历子节点（pm.environment.set 的外层也是成员表达式）
        oxc_ast_visit::walk::walk_member_expression(self, expr);
    }

    fn visit_call_expression(&mut self, expr: &oxc_ast::ast::CallExpression<'a>) {
        if let Expression::Identifier(id) = &expr.callee {
            {
                let name = id.name.as_str();
                if name == "require" {
                    match expr.arguments.first().and_then(|a| a.as_expression()) {
                        Some(Expression::StringLiteral(s)) => {
                            if !REQUIRE_WHITELIST
                                .iter()
                                .any(|w| Some(*w) == s.value.as_str())
                            {
                                self.push(
                                    "script.unsupported_library",
                                    "warning",
                                    expr.span,
                                    format!(
                                        "require(\"{}\") 不在内置库清单（crypto-js / lodash / moment / uuid）",
                                        s.value.as_str().unwrap_or("")
                                    ),
                                );
                            }
                        }
                        _ => {
                            self.push(
                                "script.dynamic_require",
                                "info",
                                expr.span,
                                "require 的参数不是字符串字面量，无法静态检查",
                            );
                        }
                    }
                } else if name == "eval" {
                    self.push(
                        "script.unanalyzable",
                        "info",
                        expr.span,
                        "用了 eval()，静态分析跳过；沙箱允许执行，但请确认来源可信",
                    );
                } else if UNSUPPORTED_GLOBALS.contains(&name) {
                    self.push(
                        "script.unsupported_api",
                        "warning",
                        expr.span,
                        format!("沙箱不提供 {name}()"),
                    );
                }
            }
        }
        oxc_ast_visit::walk::walk_call_expression(self, expr);
    }

    fn visit_new_expression(&mut self, expr: &NewExpression<'a>) {
        if let Expression::Identifier(id) = &expr.callee {
            match id.name.as_str() {
                "Function" => {
                    self.push(
                        "script.unanalyzable",
                        "info",
                        expr.span,
                        "用了 new Function()，静态分析跳过；请确认来源可信",
                    );
                }
                n if UNSUPPORTED_GLOBALS.contains(&n) => {
                    self.push(
                        "script.unsupported_api",
                        "warning",
                        expr.span,
                        format!("沙箱不提供 {n}"),
                    );
                }
                _ => {}
            }
        }
        oxc_ast_visit::walk::walk_new_expression(self, expr);
    }
}

/// 1 起始的行列号。
fn position_of(source: &str, offset: u32) -> (u32, u32) {
    let offset = (offset as usize).min(source.len());
    let before = &source[..offset];
    let line = before.matches('\n').count() as u32 + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map(|s| s.chars().count())
        .unwrap_or(0) as u32
        + 1;
    (line, column)
}

fn snippet_of(source: &str, span: Span) -> String {
    let start = (span.start as usize).min(source.len());
    let end = (span.end as usize).min(source.len());
    if end <= start {
        return String::new();
    }
    let text = &source[start..end];
    let mut out: String = text.chars().take(80).collect();
    if text.chars().count() > 80 {
        out.push('…');
    }
    out
}

fn first_position(source: &str, mut spans: impl Iterator<Item = Span>) -> (u32, u32) {
    spans
        .next()
        .map(|s| position_of(source, s.start))
        .unwrap_or((1, 1))
}

fn first_label_snippet(source: &str, mut spans: impl Iterator<Item = Span>) -> String {
    spans
        .next()
        .map(|s| snippet_of(source, s))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(source: &str) -> Vec<String> {
        analyze_script(source).into_iter().map(|i| i.code).collect()
    }

    #[test]
    fn clean_script_has_no_issues() {
        assert!(codes(
            "console.log('hi'); pm.environment.set('k', 'v'); const x = require('crypto-js');"
        )
        .is_empty());
    }

    #[test]
    fn syntax_error_reported() {
        let issues = analyze_script("const = ;");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "script.syntax_error");
        assert_eq!(issues[0].level, "error");
        assert!(issues[0].line >= 1);
    }

    #[test]
    fn unsupported_pm_and_globals() {
        let codes = codes(
            "pm.test('x'); postman.setEnvironmentVariable('k', 'v'); setTimeout(f, 1); fetch(u);",
        );
        assert!(
            codes
                .iter()
                .filter(|c| *c == "script.unsupported_api")
                .count()
                >= 4,
            "{codes:?}"
        );
    }

    #[test]
    fn unknown_pm_member() {
        let codes = codes("pm.enviroment.get('a');");
        assert_eq!(codes, ["script.unknown_api"]);
        let issues = analyze_script("pm.enviroment.get('a');");
        assert_eq!(issues[0].level, "warning");
    }

    #[test]
    fn unsupported_and_dynamic_require() {
        assert!(codes("require('axios');").contains(&"script.unsupported_library".to_string()));
        let src = "const x = 1; require(x);";
        assert!(codes(src).contains(&"script.dynamic_require".to_string()));
        // 白名单库不告警
        assert!(codes("require('lodash');").is_empty());
    }

    #[test]
    fn unanalyzable_constructs() {
        let codes = codes("eval('x'); new Function('y'); pm['test'];");
        assert_eq!(
            codes.iter().filter(|c| *c == "script.unanalyzable").count(),
            3,
            "{codes:?}"
        );
        // 全部是提示级别
        assert!(analyze_script("eval('x'); new Function('y'); pm['test'];")
            .iter()
            .all(|i| i.level == "info"));
    }

    #[test]
    fn line_column_and_snippet_present() {
        let issues = analyze_script("pm.test('x');");
        assert_eq!(issues[0].line, 1);
        assert!(issues[0].column >= 1);
        assert!(issues[0].snippet.contains("pm.test"));
    }

    #[test]
    fn member_chain_checked_only_at_pm_root() {
        // pm.environment.set 合法；外层链不误报
        assert!(codes("pm.environment.set('k', pm.environment.get('k'));").is_empty());
        // console.log 等内建不告警
        assert!(codes("console.log('a'); console.error('b');").is_empty());
    }
}
