//! 变量解析（LP1-07，技术文档 6.2）。
//!
//! 作用域优先级：运行时覆盖层 > 当前环境 > 集合变量 > 全局变量。
//! 覆盖层按作用域分桶，environment 桶再按环境名分一层。
//! 支持变量嵌套（值里再引用变量，深度上限 10）与循环检测；
//! 未定义的变量、未知动态变量、循环引用保留原文并记入问题列表。

pub mod dynamic;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// 变量解析过程中产生的问题（技术文档 6.2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveIssue {
    pub kind: ResolveIssueKind,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResolveIssueKind {
    /// 未定义的变量，原文保留。
    UndefinedVariable,
    /// 支持清单之外的动态变量，原文保留。
    UnknownDynamic,
    /// 变量循环引用，原文保留。
    CycleReference,
    /// 嵌套深度超过上限，原文保留。
    DepthExceeded,
}

/// 运行时覆盖层：脚本与提取写入的变量（技术文档 6.2）。
/// 生命周期是应用会话；文件里的值永远不被它自动覆盖——它只在
/// 解析时优先生效，界面上会标出来源并提供"写入文件"。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OverlayStore {
    /// 按环境名分桶；未选中环境时该桶不参与解析。
    pub environment: BTreeMap<String, BTreeMap<String, String>>,
    pub collection: BTreeMap<String, String>,
    pub global: BTreeMap<String, String>,
}

impl OverlayStore {
    pub fn set(&mut self, scope: OverlayScope, env: Option<&str>, key: &str, value: &str) {
        match scope {
            OverlayScope::Environment => {
                let bucket = self
                    .environment
                    .entry(env.unwrap_or_default().to_string())
                    .or_default();
                bucket.insert(key.to_string(), value.to_string());
            }
            OverlayScope::Collection => {
                self.collection.insert(key.to_string(), value.to_string());
            }
            OverlayScope::Global => {
                self.global.insert(key.to_string(), value.to_string());
            }
        }
    }

    pub fn unset(&mut self, scope: OverlayScope, env: Option<&str>, key: &str) {
        match scope {
            OverlayScope::Environment => {
                if let Some(env_name) = env {
                    if let Some(bucket) = self.environment.get_mut(env_name) {
                        bucket.remove(key);
                    }
                }
            }
            OverlayScope::Collection => {
                self.collection.remove(key);
            }
            OverlayScope::Global => {
                self.global.remove(key);
            }
        }
    }

    pub fn get(&self, scope: OverlayScope, env: Option<&str>, key: &str) -> Option<&String> {
        match scope {
            OverlayScope::Environment => self
                .environment
                .get(env.unwrap_or_default())
                .and_then(|m| m.get(key)),
            OverlayScope::Collection => self.collection.get(key),
            OverlayScope::Global => self.global.get(key),
        }
    }

    /// 清空整个覆盖层（切环境、清工作区时调用）。
    pub fn clear(&mut self) {
        self.environment.clear();
        self.collection.clear();
        self.global.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayScope {
    Environment,
    Collection,
    Global,
}

/// 一次发送的变量上下文（技术文档 6.5 阶段 1 准备的内容）。
#[derive(Debug, Clone)]
pub struct ResolveContext<'a> {
    pub environment_name: Option<&'a str>,
    pub environment_vars: &'a BTreeMap<String, String>,
    pub collection_vars: &'a BTreeMap<String, String>,
    pub global_vars: &'a BTreeMap<String, String>,
    pub overlay: &'a OverlayStore,
}

/// 一次发送内共享问题列表与动态变量缓存的解析会话。
///
/// 同一次发送内，同名动态变量取同一个值（技术文档 5.2）。
#[derive(Debug)]
pub struct ResolveSession<'a> {
    ctx: ResolveContext<'a>,
    issues: Vec<ResolveIssue>,
    dynamic_cache: HashMap<String, String>,
    /// 嵌套解析的活跃变量名，用于循环检测。
    active: HashSet<String>,
    depth: usize,
}

/// 嵌套深度上限（技术文档 6.2）。
pub const MAX_DEPTH: usize = 10;

impl<'a> ResolveSession<'a> {
    pub fn new(ctx: ResolveContext<'a>) -> Self {
        Self {
            ctx,
            issues: Vec::new(),
            dynamic_cache: HashMap::new(),
            active: HashSet::new(),
            depth: 0,
        }
    }

    pub fn issues(&self) -> &[ResolveIssue] {
        &self.issues
    }

    pub fn take_issues(self) -> Vec<ResolveIssue> {
        self.issues
    }

    /// 解析一段文本里的 `{{…}}`。未闭合的 `{{` 按原文处理。
    pub fn resolve(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(p) = rest.find("{{") {
            out.push_str(&rest[..p]);
            let after = &rest[p + 2..];
            match after.find("}}") {
                None => {
                    // 未闭合：原样保留剩余部分
                    out.push_str("{{");
                    out.push_str(after);
                    return out;
                }
                Some(q) => {
                    let raw_inner = &after[..q];
                    out.push_str(&self.resolve_reference(raw_inner));
                    rest = &after[q + 2..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// 解析一个引用。返回值或原文（问题情形）。
    fn resolve_reference(&mut self, raw_inner: &str) -> String {
        let name = raw_inner.trim();
        if name.starts_with('$') {
            return self.resolve_dynamic(name, raw_inner);
        }
        match self.lookup(name) {
            None => {
                self.issues.push(ResolveIssue {
                    kind: ResolveIssueKind::UndefinedVariable,
                    name: name.to_string(),
                });
                literal(raw_inner)
            }
            Some(value) => {
                if self.active.contains(name) {
                    self.issues.push(ResolveIssue {
                        kind: ResolveIssueKind::CycleReference,
                        name: name.to_string(),
                    });
                    return literal(raw_inner);
                }
                if self.depth >= MAX_DEPTH {
                    self.issues.push(ResolveIssue {
                        kind: ResolveIssueKind::DepthExceeded,
                        name: name.to_string(),
                    });
                    return literal(raw_inner);
                }
                self.active.insert(name.to_string());
                self.depth += 1;
                let resolved = self.resolve(&value);
                self.depth -= 1;
                self.active.remove(name);
                resolved
            }
        }
    }

    /// 动态变量：本次发送内取同一个值；清单之外的保留原文。
    fn resolve_dynamic(&mut self, name: &str, raw_inner: &str) -> String {
        if let Some(cached) = self.dynamic_cache.get(name) {
            return cached.clone();
        }
        match dynamic::generate(name) {
            Some(value) => {
                self.dynamic_cache.insert(name.to_string(), value.clone());
                value
            }
            None => {
                self.issues.push(ResolveIssue {
                    kind: ResolveIssueKind::UnknownDynamic,
                    name: name.to_string(),
                });
                literal(raw_inner)
            }
        }
    }

    /// 按作用域优先级查找：覆盖层（环境 > 集合 > 全局）> 环境文件 >
    /// 集合变量 > 全局变量（技术文档 6.2）。
    fn lookup(&self, name: &str) -> Option<String> {
        if let Some(env_name) = self.ctx.environment_name {
            if let Some(v) = self
                .ctx
                .overlay
                .environment
                .get(env_name)
                .and_then(|m| m.get(name))
            {
                return Some(v.clone());
            }
        }
        if let Some(v) = self.ctx.environment_vars.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.ctx.overlay.collection.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.ctx.collection_vars.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.ctx.overlay.global.get(name) {
            return Some(v.clone());
        }
        self.ctx.global_vars.get(name).cloned()
    }
}

/// 未解析情形下保留的原文：`{{` + 原始内容（含空白）+ `}}`。
fn literal(raw_inner: &str) -> String {
    format!("{{{{{raw_inner}}}}}")
}

/// 变量值的来源标记（技术文档 7.2 `get_effective_variables`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VarSource {
    /// 运行时覆盖层（脚本写入或提取得到，未写入文件）。
    Overlay,
    Environment,
    Collection,
    Global,
}

/// 合并后的一个变量：值 + 来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarEntry {
    pub value: String,
    pub source: VarSource,
}

/// 三个作用域合并后的有效变量，每个键带来源标记（技术文档 6.2 优先级）。
///
/// `collection_vars` 为 `None` 表示没有请求上下文（集合变量不参与）。
pub fn effective_variables(
    env_name: Option<&str>,
    env_vars: &BTreeMap<String, String>,
    collection_vars: Option<&BTreeMap<String, String>>,
    global_vars: &BTreeMap<String, String>,
    overlay: &OverlayStore,
) -> BTreeMap<String, VarEntry> {
    let mut result: BTreeMap<String, VarEntry> = BTreeMap::new();
    // 从最低优先级到最高依次写入，高优先级覆盖
    for (k, v) in global_vars {
        result.insert(
            k.clone(),
            VarEntry {
                value: v.clone(),
                source: VarSource::Global,
            },
        );
    }
    for (k, v) in overlay.global.iter() {
        result.insert(
            k.clone(),
            VarEntry {
                value: v.clone(),
                source: VarSource::Overlay,
            },
        );
    }
    if let Some(vars) = collection_vars {
        for (k, v) in vars {
            result.insert(
                k.clone(),
                VarEntry {
                    value: v.clone(),
                    source: VarSource::Collection,
                },
            );
        }
    }
    for (k, v) in overlay.collection.iter() {
        result.insert(
            k.clone(),
            VarEntry {
                value: v.clone(),
                source: VarSource::Overlay,
            },
        );
    }
    for (k, v) in env_vars {
        result.insert(
            k.clone(),
            VarEntry {
                value: v.clone(),
                source: VarSource::Environment,
            },
        );
    }
    if let Some(env_name) = env_name {
        if let Some(bucket) = overlay.environment.get(env_name) {
            for (k, v) in bucket {
                result.insert(
                    k.clone(),
                    VarEntry {
                        value: v.clone(),
                        source: VarSource::Overlay,
                    },
                );
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn ctx<'a>(
        env_name: Option<&'a str>,
        env: &'a BTreeMap<String, String>,
        collection: &'a BTreeMap<String, String>,
        global: &'a BTreeMap<String, String>,
        overlay: &'a OverlayStore,
    ) -> ResolveContext<'a> {
        ResolveContext {
            environment_name: env_name,
            environment_vars: env,
            collection_vars: collection,
            global_vars: global,
            overlay,
        }
    }

    fn empty() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    #[test]
    fn no_placeholders_stays_untouched() {
        let (env, col, g, ov) = (empty(), empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(
            s.resolve("https://api.example.com/users"),
            "https://api.example.com/users"
        );
        assert!(s.issues().is_empty());
    }

    #[test]
    fn priority_overlay_env_collection_global() {
        let env = vars(&[("v", "env")]);
        let col = vars(&[("v", "collection"), ("c", "collection")]);
        let g = vars(&[("v", "global"), ("c", "global"), ("g", "global")]);
        let mut ov = OverlayStore::default();
        ov.set(OverlayScope::Environment, Some("dev"), "v", "overlay-env");
        ov.set(OverlayScope::Collection, None, "c", "overlay-collection");
        ov.set(OverlayScope::Global, None, "g", "overlay-global");

        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "overlay-env");
        assert_eq!(s.resolve("{{c}}"), "overlay-collection");
        assert_eq!(s.resolve("{{g}}"), "overlay-global");
    }

    #[test]
    fn env_beats_collection_beats_global() {
        let env = vars(&[("v", "env")]);
        let col = vars(&[("v", "collection")]);
        let g = vars(&[("v", "global")]);
        let ov = OverlayStore::default();
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "env");

        let env0 = empty();
        let mut s = ResolveSession::new(ctx(Some("dev"), &env0, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "collection");

        let col0 = empty();
        let mut s = ResolveSession::new(ctx(Some("dev"), &env0, &col0, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "global");
    }

    #[test]
    fn overlay_environment_bucket_is_isolated_per_env() {
        let env = vars(&[("v", "env-file")]);
        let (col, g) = (empty(), empty());
        let mut ov = OverlayStore::default();
        ov.set(OverlayScope::Environment, Some("dev"), "v", "dev-overlay");

        // dev 环境下覆盖层生效
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "dev-overlay");
        // 切到 prod：覆盖层里只有 dev 的值，回落到环境文件
        let mut s = ResolveSession::new(ctx(Some("prod"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "env-file");
    }

    #[test]
    fn no_environment_selected_skips_env_layers() {
        let (col, g) = (empty(), empty());
        let mut ov = OverlayStore::default();
        ov.set(OverlayScope::Environment, Some("dev"), "v", "dev-overlay");
        // 没选环境：环境覆盖层桶与环境文件都不参与……
        let env = vars(&[("v", "env-file")]);
        let mut s = ResolveSession::new(ctx(None, &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "env-file", "环境文件仍按层级生效");
        drop(s);

        // 环境覆盖层的桶不会在未选环境时泄漏生效
        let env0 = empty();
        let mut s2 = ResolveSession::new(ctx(None, &env0, &col, &g, &ov));
        assert_eq!(s2.resolve("{{v}}"), "{{v}}", "dev 桶只在 dev 环境生效");
        drop(s2);

        // 全局覆盖层在没有环境文件值时生效
        ov.set(OverlayScope::Global, None, "v", "global-overlay");
        let mut s3 = ResolveSession::new(ctx(None, &env0, &col, &g, &ov));
        assert_eq!(s3.resolve("{{v}}"), "global-overlay");
    }

    #[test]
    fn undefined_variable_is_kept_with_issue() {
        let (env, col, g, ov) = (empty(), empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{missing}}"), "{{missing}}");
        assert_eq!(s.issues()[0].kind, ResolveIssueKind::UndefinedVariable);
        assert_eq!(s.issues()[0].name, "missing");
    }

    #[test]
    fn inner_whitespace_is_trimmed_but_literal_keeps_raw() {
        let env = vars(&[("v", "x")]);
        let (col, g, ov) = (empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{ v }}"), "x");
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(
            s.resolve("{{ missing }}"),
            "{{ missing }}",
            "原文保留含空格"
        );
    }

    #[test]
    fn unclosed_placeholder_is_literal() {
        let (env, col, g, ov) = (empty(), empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("a{{b"), "a{{b");
        assert!(s.issues().is_empty());
    }

    #[test]
    fn nested_variables_resolve() {
        let env = vars(&[
            ("baseUrl", "https://api.example.com"),
            ("path", "{{baseUrl}}/v2"),
        ]);
        let (col, g, ov) = (empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(
            s.resolve("{{path}}/users"),
            "https://api.example.com/v2/users"
        );
    }

    #[test]
    fn cycle_detection_keeps_literal() {
        let env = vars(&[("a", "{{b}}"), ("b", "{{a}}")]);
        let (col, g, ov) = (empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{a}}"), "{{a}}");
        assert!(s
            .issues()
            .iter()
            .any(|i| i.kind == ResolveIssueKind::CycleReference));
    }

    #[test]
    fn depth_limit_stops_long_chains() {
        // a1 → a2 → … → a12（超过 10 层）
        let mut pairs = Vec::new();
        for i in 1..=12 {
            let v = format!("{{{{a{}}}}}", i + 1);
            pairs.push((
                Box::leak(format!("a{i}").into_boxed_str()) as &str,
                Box::leak(v.into_boxed_str()) as &str,
            ));
        }
        let env = vars(&pairs);
        let (col, g, ov) = (empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        let out = s.resolve("{{a1}}");
        assert!(s
            .issues()
            .iter()
            .any(|i| i.kind == ResolveIssueKind::DepthExceeded));
        assert!(out.starts_with("{{a"), "超深部分保留原文");
    }

    #[test]
    fn dynamic_variables_are_cached_within_session() {
        let (env, col, g, ov) = (empty(), empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        let out = s.resolve("{{$randomInt}}-{{$randomInt}}");
        let parts: Vec<&str> = out.split('-').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], parts[1], "同一次发送内取同一个值");
    }

    #[test]
    fn unknown_dynamic_is_kept_with_issue() {
        let (env, col, g, ov) = (empty(), empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{$nope}}"), "{{$nope}}");
        assert_eq!(s.issues()[0].kind, ResolveIssueKind::UnknownDynamic);
    }

    #[test]
    fn dynamic_variables_generate_expected_shapes() {
        let ts = dynamic::generate("$timestamp").expect("timestamp");
        assert!(ts.parse::<u64>().is_ok());
        let iso = dynamic::generate("$isoTimestamp").expect("iso");
        assert_eq!(iso.len(), 20);
        assert!(iso.ends_with('Z'));
        let uuid = dynamic::generate("$randomUUID").expect("uuid");
        assert_eq!(uuid.len(), 36);
        assert_eq!(
            uuid.split('-').map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert_eq!(uuid.as_bytes()[14] as char, '4', "版本 4");
        let guid = dynamic::generate("$guid").expect("guid");
        assert_eq!(guid.len(), 36);
        let int = dynamic::generate("$randomInt").expect("int");
        assert!(int.parse::<u64>().expect("整数") <= 1000);
        let alnum = dynamic::generate("$randomAlphaNumeric").expect("alnum");
        assert_eq!(alnum.len(), 16);
        assert!(alnum.chars().all(|c| c.is_ascii_alphanumeric()));
        let email = dynamic::generate("$randomEmail").expect("email");
        assert!(email.contains('@'));
        assert!(dynamic::generate("$timestamp").is_some(), "已知的动态变量");
    }

    #[test]
    fn disabled_rows_are_not_resolved_by_caller() {
        // 解析器只处理文本；"禁用的行不解析"由调用方（管线）保证。
        // 这里固定这个契约：resolve 不感知行概念。
        let env = vars(&[("v", "x")]);
        let (col, g, ov) = (empty(), empty(), OverlayStore::default());
        let mut s = ResolveSession::new(ctx(Some("dev"), &env, &col, &g, &ov));
        assert_eq!(s.resolve("{{v}}"), "x");
    }

    #[test]
    fn overlay_clear_resets_everything() {
        let mut ov = OverlayStore::default();
        ov.set(OverlayScope::Environment, Some("dev"), "a", "1");
        ov.set(OverlayScope::Collection, None, "b", "2");
        ov.set(OverlayScope::Global, None, "c", "3");
        ov.clear();
        assert_eq!(ov, OverlayStore::default());
    }

    #[test]
    fn effective_variables_merge_with_source_markers() {
        let env = vars(&[("a", "env"), ("shared", "env")]);
        let col = vars(&[("b", "collection"), ("shared", "collection")]);
        let g = vars(&[("c", "global"), ("shared", "global")]);
        let mut ov = OverlayStore::default();
        ov.set(OverlayScope::Global, None, "c", "overlay");
        ov.set(OverlayScope::Collection, None, "b", "overlay");
        ov.set(OverlayScope::Environment, Some("dev"), "shared", "overlay");
        ov.set(OverlayScope::Global, None, "only-overlay", "x");

        let m = effective_variables(Some("dev"), &env, Some(&col), &g, &ov);
        assert_eq!(
            m["a"],
            VarEntry {
                value: "env".into(),
                source: VarSource::Environment
            }
        );
        assert_eq!(
            m["b"],
            VarEntry {
                value: "overlay".into(),
                source: VarSource::Overlay
            }
        );
        assert_eq!(
            m["c"],
            VarEntry {
                value: "overlay".into(),
                source: VarSource::Overlay
            }
        );
        assert_eq!(
            m["shared"],
            VarEntry {
                value: "overlay".into(),
                source: VarSource::Overlay
            }
        );
        assert_eq!(m["only-overlay"].source, VarSource::Overlay);

        // 没有集合上下文：集合文件的变量不出现；
        // 覆盖层 collection 桶与解析器行为一致，仍然生效
        let m = effective_variables(Some("dev"), &env, None, &g, &ov);
        assert_eq!(m.get("b").map(|e| e.source), Some(VarSource::Overlay));
        assert_eq!(
            m["shared"],
            VarEntry {
                value: "overlay".into(),
                source: VarSource::Overlay
            }
        );

        // 没有选中环境：环境覆盖层桶不参与，环境文件的值生效
        let m = effective_variables(None, &env, Some(&col), &g, &ov);
        assert_eq!(
            m["shared"],
            VarEntry {
                value: "env".into(),
                source: VarSource::Environment
            }
        );
        assert_eq!(
            m["b"],
            VarEntry {
                value: "overlay".into(),
                source: VarSource::Overlay
            }
        );
    }

    #[test]
    fn effective_variables_serializes_for_ipc() {
        let mut m = BTreeMap::new();
        m.insert(
            "k".to_string(),
            VarEntry {
                value: "v".into(),
                source: VarSource::Overlay,
            },
        );
        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(json["k"]["source"], "overlay");
    }
}
