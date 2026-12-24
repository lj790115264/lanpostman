//! YAML 输出（技术文档 5.6，LP1-03）。
//!
//! 自研 emitter：现有库无法控制多行文本的块式写法与表格行的单行流式写法，
//! 而这两点决定 diff 可读性。规则见技术文档 5.6。
//!
//! 保证（技术文档 5.8）：输出为 UTF-8、LF、单个末尾换行、2 空格缩进；
//! `emit(parse(x)) == x`（字节相等）与 `parse(emit(m)) == m`。

use crate::model::{
    ApiKeyIn, AssertOp, AssertRule, AssertTarget, Auth, AuthType, Body, BodyMode, CollectionDoc,
    EnvironmentDoc, ExtractRule, ExtractScope, FolderDoc, FormDataRow, FormDataType, KeyValueRow,
    RawLanguage, RequestDoc, RequestSettings, VarFileKind,
};
use serde_json::Value;
use std::collections::BTreeMap;

struct W {
    s: String,
}

impl W {
    fn new() -> Self {
        Self { s: String::new() }
    }

    fn line(&mut self, indent: usize, content: &str) {
        for _ in 0..indent {
            self.s.push(' ');
        }
        self.s.push_str(content);
        self.s.push('\n');
    }

    /// 块标量内容里的空行不加缩进。
    fn blank(&mut self) {
        self.s.push('\n');
    }

    fn finish(self) -> String {
        self.s
    }
}

fn quote_single(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// 双引号兜底：处理含换行、回车等无法用单行单引号安全表达的内容。
fn quote_double(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 是否为 YAML 会解析成布尔、空值或数字的写法（技术文档 5.6.3.2）。
fn is_special_word(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    if matches!(
        t.as_str(),
        "true"
            | "false"
            | "null"
            | "~"
            | "yes"
            | "no"
            | "on"
            | "off"
            | ".inf"
            | "-.inf"
            | "+.inf"
            | ".nan"
    ) {
        return true;
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(&t);
    if let Some(rest) = unsigned.strip_prefix("0x") {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit());
    }
    if let Some(rest) = unsigned.strip_prefix("0o") {
        return !rest.is_empty() && rest.chars().all(|c| ('0'..='7').contains(&c));
    }
    // 整数、小数、指数形式
    let (mantissa, has_exp) = match unsigned.split_once('e') {
        Some((m, e)) => {
            if e.is_empty() || !e.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            (m, true)
        }
        None => (unsigned, false),
    };
    if mantissa.is_empty() {
        return false;
    }
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mantissa, None),
    };
    if !int_part.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if let Some(f) = frac_part {
        if !f.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    let has_dot = frac_part.is_some();
    has_dot || has_exp || !int_part.is_empty()
}

/// 裸写是否安全（技术文档 5.6.3.2）。
fn is_bare_safe(text: &str, flow: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let first = text.chars().next().expect("非空");
    if "-?:,[]{}#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if text.starts_with(' ') || text.starts_with('\t') {
        return false;
    }
    if text.ends_with(' ') || text.ends_with('\t') {
        return false;
    }
    if text.contains('\t') {
        return false;
    }
    if text.contains(": ") || text.ends_with(':') {
        return false;
    }
    if text.contains(" #") {
        return false;
    }
    if flow && text.contains([',', '[', ']', '{', '}']) {
        return false;
    }
    !is_special_word(text)
}

/// 流式（单行）标量。含 `\r` 或 `\n` 时用双引号兜底（裸写与单引号里的
/// 回车/换行可能被解析器当作换行或折叠）。
fn inline_scalar(text: &str, flow: bool) -> String {
    if text.contains('\r') || text.contains('\n') {
        quote_double(text)
    } else if is_bare_safe(text, flow) {
        text.to_string()
    } else {
        quote_single(text)
    }
}

/// 是否应该写成字面量块：含换行、不含回车、且不只是换行
/// （只有换行的文本块标量无法表达，走双引号）。
fn real_block(text: &str) -> bool {
    text.contains('\n') && !text.contains('\r') && !text.trim_end_matches('\n').is_empty()
}

/// 映射键的标量形式。键含换行时退回双引号。
fn scalar_key(text: &str) -> String {
    if text.contains('\n') || text.contains('\r') {
        quote_double(text)
    } else {
        inline_scalar(text, false)
    }
}

/// 行内容是否可以放进单行流式写法（没有换行、回车）。
fn flow_ok(parts: &[&str]) -> bool {
    parts.iter().all(|p| !p.contains('\n') && !p.contains('\r'))
}

/// 块标量的头：`|`、`|-`、`|+`，首个非空行带前导空白时加缩进指示符 `2`。
fn block_header(text: &str) -> String {
    let base = text.trim_end_matches('\n');
    let trailing = text.len() - base.len();
    let needs_indicator = base
        .lines()
        .find(|l| !l.is_empty())
        .is_some_and(|l| l.starts_with(' ') || l.starts_with('\t'));
    let chomp = match trailing {
        0 => "-",
        1 => "",
        _ => "+",
    };
    let ind = if needs_indicator { "2" } else { "" };
    format!("|{ind}{chomp}")
}

/// 块标量的内容行：去掉末尾换行，多个末尾换行补空行。
fn block_lines(text: &str) -> Vec<String> {
    let base = text.trim_end_matches('\n');
    let trailing = text.len() - base.len();
    let mut lines: Vec<String> = base.split('\n').map(str::to_string).collect();
    if trailing >= 2 {
        for _ in 0..(trailing - 1) {
            lines.push(String::new());
        }
    }
    lines
}

/// 写一个"键: 标量"字段；多行文本用字面量块（技术文档 5.6.3.1）。
/// 含 `\r` 或只有换行的文本退回双引号（块标量里的回车会被解析器
/// 归一成换行；空块无法表达换行）。
fn write_scalar_field(w: &mut W, indent: usize, key: &str, text: &str) {
    if real_block(text) {
        w.line(
            indent,
            &format!("{}: {}", scalar_key(key), block_header(text)),
        );
        for l in block_lines(text) {
            if l.is_empty() {
                w.blank();
            } else {
                w.line(indent + 2, &l);
            }
        }
    } else {
        w.line(
            indent,
            &format!("{}: {}", scalar_key(key), inline_scalar(text, false)),
        );
    }
}

/// 流式上下文里遇到多行文本时的块式退回（技术文档 5.6：该行退回块式写法）。
/// `header_suffix` 是已经写在 `- ` 或键名之后的接续文本（如 `"key: "`），
/// 块标量头直接接在其后，内容从 `content_indent` 开始。
fn write_inline_block(w: &mut W, content_indent: usize, header_suffix: &str, text: &str) {
    w.s.push_str(header_suffix);
    w.s.push_str(&block_header(text));
    w.s.push('\n');
    for l in block_lines(text) {
        if l.is_empty() {
            w.blank();
        } else {
            w.line(content_indent, &l);
        }
    }
}

// ---------- 表格行 ----------

fn write_kv_rows(w: &mut W, indent: usize, key: &str, rows: &[KeyValueRow]) {
    if rows.is_empty() {
        return;
    }
    w.line(indent, &format!("{}:", key));
    for row in rows {
        let desc = row.description.as_deref().unwrap_or("");
        if flow_ok(&[&row.key, &row.value, desc]) {
            let mut parts = vec![
                format!("key: {}", inline_scalar(&row.key, true)),
                format!("value: {}", inline_scalar(&row.value, true)),
            ];
            if row.disabled {
                parts.push("disabled: true".to_string());
            }
            if let Some(d) = &row.description {
                parts.push(format!("description: {}", inline_scalar(d, true)));
            }
            w.line(indent + 2, &format!("- {{ {} }}", parts.join(", ")));
        } else {
            // 行内有多行文本：该行退回块式映射
            let item_indent = indent + 2;
            let field_indent = item_indent + 2;
            w.s.push_str(&" ".repeat(item_indent));
            if real_block(&row.key) {
                w.s.push_str("- ");
                // 映射的缩进是 key 所在列，块内容要比它更深一格层级
                write_inline_block(w, field_indent + 2, "key: ", &row.key);
            } else if row.disabled {
                w.s.push_str("- disabled: true\n");
                write_scalar_field(w, field_indent, "key", &row.key);
            } else {
                w.s.push_str(&format!("- key: {}\n", inline_scalar(&row.key, false)));
            }
            write_scalar_field(w, field_indent, "value", &row.value);
            if let Some(d) = &row.description {
                write_scalar_field(w, field_indent, "description", d);
            }
        }
    }
}

fn form_type_name(kind: FormDataType) -> &'static str {
    match kind {
        FormDataType::Text => "text",
        FormDataType::File => "file",
    }
}

fn write_form_rows(w: &mut W, indent: usize, key: &str, rows: &[FormDataRow]) {
    if rows.is_empty() {
        return;
    }
    w.line(indent, &format!("{}:", key));
    for row in rows {
        let value = row.value.as_deref().unwrap_or("");
        let src = row.src.as_deref().unwrap_or("");
        let desc = row.description.as_deref().unwrap_or("");
        if flow_ok(&[&row.key, value, src, desc]) {
            let mut parts = vec![
                format!("key: {}", inline_scalar(&row.key, true)),
                format!("type: {}", form_type_name(row.kind)),
            ];
            match row.kind {
                FormDataType::Text => parts.push(format!("value: {}", inline_scalar(value, true))),
                FormDataType::File => parts.push(format!("src: {}", inline_scalar(src, true))),
            }
            if row.disabled {
                parts.push("disabled: true".to_string());
            }
            if let Some(d) = &row.description {
                parts.push(format!("description: {}", inline_scalar(d, true)));
            }
            w.line(indent + 2, &format!("- {{ {} }}", parts.join(", ")));
        } else {
            let item_indent = indent + 2;
            let field_indent = item_indent + 2;
            w.s.push_str(&" ".repeat(item_indent));
            if real_block(&row.key) {
                w.s.push_str("- ");
                write_inline_block(w, field_indent + 2, "key: ", &row.key);
            } else {
                w.s.push_str(&format!("- key: {}\n", inline_scalar(&row.key, false)));
            }
            w.line(field_indent, &format!("type: {}", form_type_name(row.kind)));
            match row.kind {
                FormDataType::Text => write_scalar_field(w, field_indent, "value", value),
                FormDataType::File => write_scalar_field(w, field_indent, "src", src),
            }
            if row.disabled {
                w.line(field_indent, "disabled: true");
            }
            if let Some(d) = &row.description {
                write_scalar_field(w, field_indent, "description", d);
            }
        }
    }
}

// ---------- 认证 ----------

fn auth_kind_name(kind: AuthType) -> &'static str {
    match kind {
        AuthType::Inherit => "inherit",
        AuthType::None => "none",
        AuthType::Basic => "basic",
        AuthType::Bearer => "bearer",
        AuthType::ApiKey => "apikey",
    }
}

fn apikey_in_name(in_: ApiKeyIn) -> &'static str {
    match in_ {
        ApiKeyIn::Header => "header",
        ApiKeyIn::Query => "query",
    }
}

fn write_auth(w: &mut W, indent: usize, auth: &Auth) {
    let kind = auth_kind_name(auth.kind);
    let flow = match auth.kind {
        AuthType::Basic => auth
            .basic
            .as_ref()
            .is_some_and(|b| flow_ok(&[&b.username, &b.password])),
        AuthType::Bearer => auth.bearer.as_ref().is_some_and(|b| flow_ok(&[&b.token])),
        AuthType::ApiKey => auth
            .apikey
            .as_ref()
            .is_some_and(|a| flow_ok(&[&a.key, &a.value])),
        AuthType::Inherit | AuthType::None => true,
    };
    if flow {
        let mut parts = vec![format!("type: {kind}")];
        match auth.kind {
            AuthType::Basic => {
                let b = auth.basic.as_ref().expect("Basic");
                parts.push(format!(
                    "basic: {{ username: {}, password: {} }}",
                    inline_scalar(&b.username, true),
                    inline_scalar(&b.password, true)
                ));
            }
            AuthType::Bearer => {
                let b = auth.bearer.as_ref().expect("Bearer");
                parts.push(format!(
                    "bearer: {{ token: {} }}",
                    inline_scalar(&b.token, true)
                ));
            }
            AuthType::ApiKey => {
                let a = auth.apikey.as_ref().expect("ApiKey");
                parts.push(format!(
                    "apikey: {{ key: {}, value: {}, in: {} }}",
                    inline_scalar(&a.key, true),
                    inline_scalar(&a.value, true),
                    apikey_in_name(a.in_)
                ));
            }
            AuthType::Inherit | AuthType::None => {}
        }
        w.line(indent, &format!("auth: {{ {} }}", parts.join(", ")));
    } else {
        // 凭据含多行文本：退回块式
        w.line(indent, "auth:");
        w.line(indent + 2, &format!("type: {kind}"));
        match auth.kind {
            AuthType::Basic => {
                let b = auth.basic.as_ref().expect("Basic");
                w.line(indent + 2, "basic:");
                write_scalar_field(w, indent + 4, "username", &b.username);
                write_scalar_field(w, indent + 4, "password", &b.password);
            }
            AuthType::Bearer => {
                let b = auth.bearer.as_ref().expect("Bearer");
                w.line(indent + 2, "bearer:");
                write_scalar_field(w, indent + 4, "token", &b.token);
            }
            AuthType::ApiKey => {
                let a = auth.apikey.as_ref().expect("ApiKey");
                w.line(indent + 2, "apikey:");
                write_scalar_field(w, indent + 4, "key", &a.key);
                write_scalar_field(w, indent + 4, "value", &a.value);
                w.line(indent + 4, &format!("in: {}", apikey_in_name(a.in_)));
            }
            AuthType::Inherit | AuthType::None => {}
        }
    }
}

// ---------- 请求体 ----------

fn raw_language_name(lang: RawLanguage) -> &'static str {
    match lang {
        RawLanguage::Json => "json",
        RawLanguage::Xml => "xml",
        RawLanguage::Text => "text",
        RawLanguage::Html => "html",
        RawLanguage::JavaScript => "javascript",
    }
}

fn write_body(w: &mut W, indent: usize, body: &Body) {
    match body.mode {
        BodyMode::None => w.line(indent, "body: { mode: none }"),
        BodyMode::Raw => {
            let raw = body.raw.as_ref().expect("Raw 请求体必有 raw");
            w.line(indent, "body:");
            w.line(indent + 2, "mode: raw");
            w.line(indent + 2, "raw:");
            w.line(
                indent + 4,
                &format!("language: {}", raw_language_name(raw.language)),
            );
            write_scalar_field(w, indent + 4, "text", &raw.text);
        }
        BodyMode::Urlencoded => {
            let rows = body.urlencoded.as_ref().expect("Urlencoded 必有行");
            w.line(indent, "body:");
            w.line(indent + 2, "mode: urlencoded");
            write_kv_rows(w, indent + 2, "urlencoded", rows);
        }
        BodyMode::FormData => {
            let rows = body.form_data.as_ref().expect("FormData 必有行");
            w.line(indent, "body:");
            w.line(indent + 2, "mode: form-data");
            write_form_rows(w, indent + 2, "formData", rows);
        }
    }
}

// ---------- 提取、断言、设置 ----------

fn extract_scope_name(scope: ExtractScope) -> &'static str {
    match scope {
        ExtractScope::Environment => "environment",
        ExtractScope::Collection => "collection",
        ExtractScope::Global => "global",
    }
}

fn write_extract(w: &mut W, indent: usize, rules: &[ExtractRule]) {
    if rules.is_empty() {
        return;
    }
    w.line(indent, "extract:");
    for r in rules {
        let mut parts = vec![
            format!("jsonPath: {}", inline_scalar(&r.json_path, true)),
            format!("variable: {}", inline_scalar(&r.variable, true)),
            format!("scope: {}", extract_scope_name(r.scope)),
        ];
        if !r.overwrite {
            parts.push("overwrite: false".to_string());
        }
        w.line(indent + 2, &format!("- {{ {} }}", parts.join(", ")));
    }
}

fn assert_op_name(op: AssertOp) -> &'static str {
    match op {
        AssertOp::Eq => "eq",
        AssertOp::Neq => "neq",
        AssertOp::Lt => "lt",
        AssertOp::Lte => "lte",
        AssertOp::Gt => "gt",
        AssertOp::Gte => "gte",
        AssertOp::Exists => "exists",
        AssertOp::NotExists => "notExists",
        AssertOp::Contains => "contains",
        AssertOp::NotContains => "notContains",
        AssertOp::Matches => "matches",
        AssertOp::Type => "type",
    }
}

fn assert_target_name(t: AssertTarget) -> &'static str {
    match t {
        AssertTarget::Status => "status",
        AssertTarget::Header => "header",
        AssertTarget::Body => "body",
        AssertTarget::Time => "time",
    }
}

fn write_assert(w: &mut W, indent: usize, rules: &[AssertRule]) {
    if rules.is_empty() {
        return;
    }
    w.line(indent, "assert:");
    for r in rules {
        let mut parts = vec![
            format!("target: {}", assert_target_name(r.target)),
            format!("op: {}", assert_op_name(r.op)),
            format!("value: {}", inline_scalar(&r.value, true)),
        ];
        if let Some(p) = &r.json_path {
            parts.push(format!("jsonPath: {}", inline_scalar(p, true)));
        }
        if let Some(h) = &r.header {
            parts.push(format!("header: {}", inline_scalar(h, true)));
        }
        if let Some(n) = &r.name {
            parts.push(format!("name: {}", inline_scalar(n, true)));
        }
        w.line(indent + 2, &format!("- {{ {} }}", parts.join(", ")));
    }
}

fn write_request_settings(w: &mut W, indent: usize, settings: &RequestSettings) {
    let mut parts = Vec::new();
    if let Some(t) = settings.timeout {
        parts.push(format!("timeout: {t}"));
    }
    if let Some(f) = settings.follow_redirects {
        parts.push(format!("followRedirects: {f}"));
    }
    if let Some(s) = settings.ssl_verify {
        parts.push(format!("sslVerify: {s}"));
    }
    if parts.is_empty() {
        w.line(indent, "settings: {}");
    } else {
        w.line(indent, &format!("settings: {{ {} }}", parts.join(", ")));
    }
}

// ---------- 未知字段 ----------

fn number_text(n: &serde_json::Number) -> String {
    serde_json::to_string(n).expect("Number 序列化不会失败")
}

/// 通用 JSON 值写入（未知字段的嵌套结构），块式。
fn write_json_value(w: &mut W, indent: usize, v: &Value) {
    match v {
        Value::Object(o) => {
            for (k, val) in o {
                match val {
                    Value::Object(_) | Value::Array(_) => {
                        w.line(indent, &format!("{}:", scalar_key(k)));
                        write_json_value(w, indent + 2, val);
                    }
                    Value::String(s) => write_scalar_field(w, indent, k, s),
                    Value::Number(n) => {
                        w.line(indent, &format!("{}: {}", scalar_key(k), number_text(n)))
                    }
                    Value::Bool(b) => w.line(indent, &format!("{}: {b}", scalar_key(k))),
                    Value::Null => w.line(indent, &format!("{}: null", scalar_key(k))),
                }
            }
        }
        Value::Array(a) => {
            for item in a {
                match item {
                    Value::Object(_) | Value::Array(_) => {
                        w.line(indent, "-");
                        write_json_value(w, indent + 2, item);
                    }
                    Value::String(s) if real_block(s) => {
                        w.s.push_str(&" ".repeat(indent));
                        w.s.push_str("- ");
                        write_inline_block(w, indent + 2, "", s);
                    }
                    Value::String(s) => w.line(indent, &format!("- {}", inline_scalar(s, false))),
                    Value::Number(n) => w.line(indent, &format!("- {}", number_text(n))),
                    Value::Bool(b) => w.line(indent, &format!("- {b}")),
                    Value::Null => w.line(indent, "- null"),
                }
            }
        }
        Value::String(s) => write_scalar_field(w, indent, "", s),
        Value::Number(n) => w.line(indent, &number_text(n)),
        Value::Bool(b) => w.line(indent, &b.to_string()),
        Value::Null => w.line(indent, "null"),
    }
}

fn write_extra(w: &mut W, indent: usize, extra: &BTreeMap<String, Value>) {
    for (k, v) in extra {
        match v {
            Value::Object(_) | Value::Array(_) => {
                w.line(indent, &format!("{}:", scalar_key(k)));
                write_json_value(w, indent + 2, v);
            }
            Value::String(s) => write_scalar_field(w, indent, k, s),
            Value::Number(n) => w.line(indent, &format!("{}: {}", scalar_key(k), number_text(n))),
            Value::Bool(b) => w.line(indent, &format!("{}: {b}", scalar_key(k))),
            Value::Null => w.line(indent, &format!("{}: null", scalar_key(k))),
        }
    }
}

// ---------- 四种文档 ----------

/// 请求文件输出（技术文档 5.2）。
pub fn emit_request(doc: &RequestDoc) -> String {
    let mut w = W::new();
    w.line(0, "type: request");
    w.line(0, &format!("version: {}", doc.version));
    w.line(0, &format!("method: {}", inline_scalar(&doc.method, false)));
    write_scalar_field(&mut w, 0, "url", &doc.url);
    write_kv_rows(&mut w, 0, "query", &doc.query);
    write_kv_rows(&mut w, 0, "headers", &doc.headers);
    if let Some(auth) = &doc.auth {
        write_auth(&mut w, 0, auth);
    }
    if let Some(body) = &doc.body {
        write_body(&mut w, 0, body);
    }
    if let Some(pre) = &doc.pre_request {
        write_scalar_field(&mut w, 0, "preRequest", pre);
    }
    if let Some(tests) = &doc.tests {
        write_scalar_field(&mut w, 0, "tests", tests);
    }
    write_extract(&mut w, 0, &doc.extract);
    write_assert(&mut w, 0, &doc.assert);
    if let Some(d) = &doc.description {
        write_scalar_field(&mut w, 0, "description", d);
    }
    if let Some(s) = &doc.settings {
        write_request_settings(&mut w, 0, s);
    }
    write_extra(&mut w, 0, &doc.extra);
    w.finish()
}

/// 集合元数据输出（技术文档 5.3）。
pub fn emit_collection(doc: &CollectionDoc) -> String {
    let mut w = W::new();
    w.line(0, "type: collection");
    w.line(0, &format!("version: {}", doc.version));
    if let Some(d) = &doc.description {
        write_scalar_field(&mut w, 0, "description", d);
    }
    if !doc.variables.is_empty() {
        w.line(0, "variables:");
        for (k, v) in &doc.variables {
            write_scalar_field(&mut w, 2, k, v);
        }
    }
    if let Some(auth) = &doc.auth {
        write_auth(&mut w, 0, auth);
    }
    write_kv_rows(&mut w, 0, "headers", &doc.headers);
    if let Some(pre) = &doc.pre_request {
        write_scalar_field(&mut w, 0, "preRequest", pre);
    }
    if let Some(tests) = &doc.tests {
        write_scalar_field(&mut w, 0, "tests", tests);
    }
    if !doc.order.is_empty() {
        w.line(0, "order:");
        for name in &doc.order {
            w.line(2, &format!("- {}", inline_scalar(name, false)));
        }
    }
    if let Some(p) = &doc.postman {
        w.line(
            0,
            &format!(
                "postman: {{ id: {}, schema: {} }}",
                inline_scalar(&p.id, true),
                inline_scalar(&p.schema, true)
            ),
        );
    }
    write_extra(&mut w, 0, &doc.extra);
    w.finish()
}

/// 文件夹元数据输出（技术文档 5.4）。
pub fn emit_folder(doc: &FolderDoc) -> String {
    let mut w = W::new();
    w.line(0, "type: folder");
    w.line(0, &format!("version: {}", doc.version));
    if let Some(d) = &doc.description {
        write_scalar_field(&mut w, 0, "description", d);
    }
    if let Some(auth) = &doc.auth {
        write_auth(&mut w, 0, auth);
    }
    write_kv_rows(&mut w, 0, "headers", &doc.headers);
    if let Some(pre) = &doc.pre_request {
        write_scalar_field(&mut w, 0, "preRequest", pre);
    }
    if let Some(tests) = &doc.tests {
        write_scalar_field(&mut w, 0, "tests", tests);
    }
    if !doc.order.is_empty() {
        w.line(0, "order:");
        for name in &doc.order {
            w.line(2, &format!("- {}", inline_scalar(name, false)));
        }
    }
    write_extra(&mut w, 0, &doc.extra);
    w.finish()
}

/// 环境与全局变量输出（技术文档 5.5）。键按字典序输出。
pub fn emit_environment(doc: &EnvironmentDoc) -> String {
    let kind = match doc.doc_type {
        VarFileKind::Environment => "environment",
        VarFileKind::Global => "global",
    };
    let mut w = W::new();
    w.line(0, &format!("type: {kind}"));
    w.line(0, &format!("version: {}", doc.version));
    if !doc.variables.is_empty() {
        w.line(0, "variables:");
        for (k, v) in &doc.variables {
            write_scalar_field(&mut w, 2, k, v);
        }
    }
    write_extra(&mut w, 0, &doc.extra);
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emit_desc(text: &str) -> String {
        let doc = crate::model::RequestDoc {
            description: Some(text.to_string()),
            ..Default::default()
        };
        emit_request(&doc)
    }

    // 技术文档 5.6.3 的标量写法规则
    #[test]
    fn scalar_quoting_rules() {
        assert_eq!(inline_scalar("plain", false), "plain");
        assert_eq!(inline_scalar("中文值", false), "中文值");
        assert_eq!(inline_scalar("12:30", false), "12:30");
        assert_eq!(inline_scalar("https://x.io/a", false), "https://x.io/a");
        assert_eq!(inline_scalar("a.b-c_d~e", false), "a.b-c_d~e");

        // 数字、布尔、空值形态要加引号
        assert_eq!(inline_scalar("123", false), "'123'");
        assert_eq!(inline_scalar("-42", false), "'-42'");
        assert_eq!(inline_scalar("1.5", false), "'1.5'");
        assert_eq!(inline_scalar("1e10", false), "'1e10'");
        assert_eq!(inline_scalar(".5", false), "'.5'");
        assert_eq!(inline_scalar("0x1F", false), "'0x1F'");
        assert_eq!(inline_scalar("true", false), "'true'");
        assert_eq!(inline_scalar("Yes", false), "'Yes'");
        assert_eq!(inline_scalar("null", false), "'null'");
        assert_eq!(inline_scalar("~", false), "'~'");
        assert_eq!(inline_scalar(".inf", false), "'.inf'");

        // 结构性字符
        assert_eq!(inline_scalar("", false), "''");
        assert_eq!(inline_scalar(" x", false), "' x'");
        assert_eq!(inline_scalar("x ", false), "'x '");
        assert_eq!(inline_scalar("a: b", false), "'a: b'");
        assert_eq!(inline_scalar("end:", false), "'end:'");
        assert_eq!(inline_scalar("a #b", false), "'a #b'");
        assert_eq!(inline_scalar("-x", false), "'-x'");
        assert_eq!(inline_scalar("{a}", false), "'{a}'");
        assert_eq!(inline_scalar("{{var}}", false), "'{{var}}'");
        assert_eq!(inline_scalar("a\tb", false), "'a\tb'");

        // 流式上下文额外禁止的字符
        assert_eq!(inline_scalar("a,b", true), "'a,b'");
        assert_eq!(inline_scalar("a,b", false), "a,b");
        assert_eq!(inline_scalar("a[b]", true), "'a[b]'");

        // 回车走双引号
        assert_eq!(inline_scalar("a\rb", false), "\"a\\rb\"");
    }

    #[test]
    fn special_word_edge_cases_are_plain() {
        // 这些不是数字或布尔，必须裸写
        assert_eq!(inline_scalar("e5", false), "e5");
        assert_eq!(inline_scalar("1e", false), "1e");
        assert_eq!(inline_scalar("12:30", false), "12:30");
        assert_eq!(inline_scalar("1.2.3", false), "1.2.3");
        assert_eq!(inline_scalar("v2", false), "v2");
    }

    // 技术文档 5.6.3.1：块标量的 chomping 与缩进指示符
    #[test]
    fn block_scalar_chomping() {
        assert_eq!(
            emit_desc("a\nb"),
            "type: request\nversion: 1\nmethod: GET\nurl: ''\ndescription: |-\n  a\n  b\n"
        );
        assert!(emit_desc("a\nb\n").contains("description: |\n  a\n  b\n"));
        assert!(emit_desc("a\nb\n\n").contains("description: |+\n  a\n  b\n\n"));
        // 只有换行：块标量无法表达，退回双引号
        assert!(emit_desc("\n").contains("description: \"\\n\"\n"));
    }

    #[test]
    fn block_scalar_with_leading_space_first_line_uses_indicator() {
        let out = emit_desc("  a\nb");
        assert!(out.contains("description: |2-\n"), "{out}");
        // 内容保持原样：解析回来必须相等
        let parsed = crate::format::parse::parse_request(&out, None).unwrap();
        assert_eq!(parsed.doc.description.as_deref(), Some("  a\nb"));
    }

    #[test]
    fn multiline_value_in_flow_row_falls_back_to_block() {
        let doc = crate::model::RequestDoc {
            query: vec![crate::model::KeyValueRow {
                key: "a".into(),
                value: "line1\nline2".into(),
                disabled: true,
                description: None,
            }],
            ..Default::default()
        };
        let out = emit_request(&doc);
        assert_eq!(
            out,
            "type: request\nversion: 1\nmethod: GET\nurl: ''\nquery:\n  - disabled: true\n    key: a\n    value: |-\n      line1\n      line2\n"
        );
        let parsed = crate::format::parse::parse_request(&out, None).unwrap();
        assert_eq!(parsed.doc.query, doc.query);
    }

    #[test]
    fn default_request_is_four_lines() {
        assert_eq!(
            emit_request(&crate::model::RequestDoc::default()),
            "type: request\nversion: 1\nmethod: GET\nurl: ''\n"
        );
    }

    #[test]
    fn body_shapes() {
        let urlencoded = crate::model::RequestDoc {
            body: Some(crate::model::Body {
                mode: crate::model::BodyMode::Urlencoded,
                urlencoded: Some(vec![crate::model::KeyValueRow {
                    key: "a".into(),
                    value: "1".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            emit_request(&urlencoded),
            "type: request\nversion: 1\nmethod: GET\nurl: ''\nbody:\n  mode: urlencoded\n  urlencoded:\n    - { key: a, value: '1' }\n"
        );

        let form = crate::model::RequestDoc {
            body: Some(crate::model::Body {
                mode: crate::model::BodyMode::FormData,
                form_data: Some(vec![
                    crate::model::FormDataRow {
                        key: "name".into(),
                        kind: crate::model::FormDataType::Text,
                        value: Some("tom".into()),
                        ..Default::default()
                    },
                    crate::model::FormDataRow {
                        key: "avatar".into(),
                        kind: crate::model::FormDataType::File,
                        src: Some("../../../assets/a.png".into()),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            emit_request(&form),
            "type: request\nversion: 1\nmethod: GET\nurl: ''\nbody:\n  mode: form-data\n  formData:\n    - { key: name, type: text, value: tom }\n    - { key: avatar, type: file, src: ../../../assets/a.png }\n"
        );

        let none = crate::model::RequestDoc {
            body: Some(crate::model::Body::default()),
            ..Default::default()
        };
        assert!(emit_request(&none).contains("body: { mode: none }"));
    }

    #[test]
    fn auth_shapes() {
        let doc = |auth| crate::model::RequestDoc {
            auth: Some(auth),
            ..Default::default()
        };
        assert!(emit_request(&doc(crate::model::Auth {
            kind: crate::model::AuthType::None,
            ..Default::default()
        }))
        .contains("auth: { type: none }"));
        assert!(
            emit_request(&doc(crate::model::Auth::basic("tom", "s'ec\"ret")))
                .contains("auth: { type: basic, basic: { username: tom, password: s'ec\"ret } }"),
            "双引号不在禁用表里，流式上下文里可以裸写"
        );
        assert!(emit_request(&doc(crate::model::Auth::apikey(
            "X-Api-Key",
            "{{k}}",
            crate::model::ApiKeyIn::Query
        )))
        .contains("auth: { type: apikey, apikey: { key: X-Api-Key, value: '{{k}}', in: query } }"));

        // 多行凭据退回块式
        let multi = doc(crate::model::Auth::bearer("line1\nline2"));
        let out = emit_request(&multi);
        assert!(
            out.contains(
                "auth:\n  type: bearer\n  bearer:\n    token: |-\n      line1\n      line2\n"
            ),
            "{out}"
        );
        let parsed = crate::format::parse::parse_request(&out, None).unwrap();
        assert_eq!(parsed.doc.auth, multi.auth);
    }

    #[test]
    fn settings_with_all_none_is_empty_flow_map() {
        let doc = crate::model::RequestDoc {
            settings: Some(crate::model::RequestSettings::default()),
            ..Default::default()
        };
        assert!(emit_request(&doc).contains("settings: {}"));
    }

    #[test]
    fn output_invariants_hold() {
        for text in ["x", "a\nb", "a\n\n\n", "'quoted'", "\ttab\t", "中\n文"] {
            let out = emit_desc(text);
            assert!(out.ends_with('\n'));
            assert!(!out.contains('\r'));
            // 双引号里的转义 \r 除外，这里不含
        }
    }
}
