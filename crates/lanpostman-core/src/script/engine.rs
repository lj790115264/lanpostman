//! 脚本引擎（LP4-02 起，技术文档 6.6）。
//!
//! 每次执行新建独立的 QuickJS 运行时与上下文（隔离），执行完即销毁。
//! 约束来自 LP4-01 验证（docs/script-lab-findings.md）：
//! - 沙箱必须单线程：本模块的 `run` 是同步函数，内部自建
//!   current_thread 运行时并 block_on，可在任意阻塞线程调用；
//! - 不启用 rust-alloc/allocator，否则 set_memory_limit 失效；
//! - AsyncContext 克隆不能逃逸出 with/async_with 作用域。

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rquickjs::{
    function::{Async, Rest},
    AsyncContext, AsyncRuntime, Ctx, Function, Object, Value,
};
use tokio_util::sync::CancellationToken;

/// reqwest 错误转 rquickjs 错误（脚本内报错用）。
fn js_err(e: impl std::fmt::Display) -> rquickjs::Error {
    rquickjs::Error::Io(std::io::Error::other(e.to_string()))
}

/// 脚本执行输入（技术文档 6.5 阶段 2 的上下文）。
#[derive(Debug, Clone, Default)]
pub struct ScriptInput {
    pub source: String,
    /// 环境变量初值（含覆盖层已合并的结果，技术文档 6.2）。
    pub environment: BTreeMap<String, String>,
    pub globals: BTreeMap<String, String>,
    pub collection_variables: BTreeMap<String, String>,
    pub request_name: String,
    /// pm.info.requestId 与 pm.request 的初值（未解析的模板）。
    pub request: RequestSnapshot,
    /// 执行时限（毫秒）；0 表示不限。
    pub timeout_ms: u32,
    /// 内存上限（MiB）；0 表示不限。
    pub memory_mb: u32,
    /// 控制台实时通道（LP4-09）：每产出一条控制台条目立即转发，
    /// 让界面在脚本执行期间就能看到输出（技术文档 7.3 `run://event`）。
    pub console_tx: Option<tokio::sync::mpsc::UnboundedSender<ConsoleEntry>>,
    pub cancel: CancellationToken,
}

/// pm.request 的初值快照（未解析的模板）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestSnapshot {
    pub method: String,
    pub url: String,
    /// 请求头（原始大小写，未解析）。
    pub headers: Vec<(String, String)>,
    /// 查询参数（未解析）。
    pub query: Vec<(String, String)>,
}

/// 脚本对请求的修改（LP4-03，技术文档 6.6）。
/// 管线在阶段 3 变量解析后把这些并入实际请求：
/// 请求头键不区分大小写（upsert/remove 的键小写化存储），查询键区分大小写。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestChanges {
    /// headers.upsert 修改的值（键为小写）。
    pub headers_upserts: Vec<(String, String)>,
    /// headers.add 追加的行（原样大小写）。
    pub headers_adds: Vec<(String, String)>,
    /// headers.remove 的键（小写）。
    pub headers_removes: Vec<String>,
    /// url.query.upsert 修改的值。
    pub query_upserts: Vec<(String, String)>,
    /// url.query.add 追加的行。
    pub query_adds: Vec<(String, String)>,
    /// url.query.remove 的键。
    pub query_removes: Vec<String>,
}

/// 中断原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Timeout,
    Cancelled,
}

/// 脚本错误（技术文档 6.6：消息、栈、行列）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptError {
    pub message: String,
    pub stack: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// 一个作用域的变更：set 的值 + unset 的键（技术文档 6.2）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeChanges {
    pub set: BTreeMap<String, String>,
    pub unset: Vec<String>,
}

/// 控制台条目（技术文档 6.6）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    pub at_ms: u64,
}

/// 一次 pm.sendRequest 的结果记录（不写历史，技术文档 6.6）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendRecord {
    pub url: String,
    pub status: u16,
    pub body_bytes: usize,
    pub ms: u64,
    pub error: Option<String>,
}

/// 脚本执行输出：各作用域变更 + 请求修改 + 控制台 + 错误。
#[derive(Debug, Clone, Default)]
pub struct ScriptOutput {
    pub environment: ScopeChanges,
    pub globals: ScopeChanges,
    pub collection: ScopeChanges,
    /// pm.variables（本地作用域）：仅本次执行有效，不进覆盖层。
    pub local: BTreeMap<String, String>,
    /// 脚本对请求的修改（LP4-03）。
    pub request_changes: RequestChanges,
    /// pm.sendRequest 的调用记录（LP4-04，控制台展示用）。
    pub send_records: Vec<SendRecord>,
    pub console: Vec<ConsoleEntry>,
    pub error: Option<ScriptError>,
    pub stop: Option<StopReason>,
}

/// 执行脚本。同步函数：内部自建 current_thread 运行时并阻塞运行，
/// 调用方应在阻塞线程（如 `spawn_blocking`）里调用。
pub fn run(input: ScriptInput) -> ScriptOutput {
    let built = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let rt = match built {
        Ok(rt) => rt,
        Err(e) => {
            return failed_output(format!("脚本运行时启动失败：{e}"));
        }
    };
    rt.block_on(run_async(input))
}

fn failed_output(message: String) -> ScriptOutput {
    ScriptOutput {
        error: Some(ScriptError {
            message,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// 沙箱内部共享状态。
struct Inner {
    environment: BTreeMap<String, String>,
    globals: BTreeMap<String, String>,
    collection: BTreeMap<String, String>,
    local: BTreeMap<String, String>,
    changes: ScopeMap,
    /// pm.request 的工作副本（脚本可就地修改，结束时与初值 diff）。
    request: RequestSnapshot,
    send_records: Vec<SendRecord>,
    console: Vec<ConsoleEntry>,
    console_tx: Option<tokio::sync::mpsc::UnboundedSender<ConsoleEntry>>,
    started: Instant,
}

#[derive(Default)]
struct ScopeMap {
    environment: ScopeChanges,
    globals: ScopeChanges,
    collection: ScopeChanges,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Environment,
    Globals,
    Collection,
    Local,
}

impl Inner {
    /// 按作用域取值。pm.variables 按 6.2 的完整优先级：
    /// local > environment > collection > globals。
    fn get(&self, scope: Scope, key: &str) -> Option<String> {
        match scope {
            Scope::Environment => self.environment.get(key).cloned(),
            Scope::Globals => self.globals.get(key).cloned(),
            Scope::Collection => self.collection.get(key).cloned(),
            Scope::Local => self
                .local
                .get(key)
                .cloned()
                .or_else(|| self.environment.get(key).cloned())
                .or_else(|| self.collection.get(key).cloned())
                .or_else(|| self.globals.get(key).cloned()),
        }
    }

    fn set(&mut self, scope: Scope, key: String, value: String) {
        let (map, changes) = match scope {
            Scope::Environment => (&mut self.environment, &mut self.changes.environment),
            Scope::Globals => (&mut self.globals, &mut self.changes.globals),
            Scope::Collection => (&mut self.collection, &mut self.changes.collection),
            Scope::Local => {
                self.local.insert(key, value);
                return;
            }
        };
        map.insert(key.clone(), value.clone());
        changes.set.insert(key, value);
    }

    fn unset(&mut self, scope: Scope, key: &str) {
        match scope {
            Scope::Environment => {
                self.environment.remove(key);
                self.changes.environment.unset.push(key.to_string());
            }
            Scope::Globals => {
                self.globals.remove(key);
                self.changes.globals.unset.push(key.to_string());
            }
            Scope::Collection => {
                self.collection.remove(key);
                self.changes.collection.unset.push(key.to_string());
            }
            Scope::Local => {
                self.local.remove(key);
            }
        }
    }

    fn log(&mut self, level: &str, text: String) {
        let entry = ConsoleEntry {
            level: level.to_string(),
            text,
            at_ms: self.started.elapsed().as_millis() as u64,
        };
        // 实时转发（LP4-09）：unbounded send 不需要运行时；发送失败
        // 只说明接收端已关闭，条目仍保留在输出里
        if let Some(tx) = &self.console_tx {
            let _ = tx.send(entry.clone());
        }
        self.console.push(entry);
    }
}

type Shared = Arc<Mutex<Inner>>;

async fn run_async(input: ScriptInput) -> ScriptOutput {
    let started = Instant::now();
    let inner = Arc::new(Mutex::new(Inner {
        environment: input.environment.clone(),
        globals: input.globals.clone(),
        collection: input.collection_variables.clone(),
        local: BTreeMap::new(),
        changes: ScopeMap::default(),
        request: input.request.clone(),
        send_records: Vec::new(),
        console: Vec::new(),
        console_tx: input.console_tx.clone(),
        started,
    }));

    let rt = match AsyncRuntime::new() {
        Ok(rt) => rt,
        Err(e) => return failed_output(format!("脚本引擎初始化失败：{e}")),
    };
    if input.memory_mb > 0 {
        rt.set_memory_limit(input.memory_mb as usize * 1024 * 1024)
            .await;
    }

    // 中断处理器：超时与取消都在这里拦截（LP4-01 验证结论）
    let stop: Arc<Mutex<Option<StopReason>>> = Arc::new(Mutex::new(None));
    let stop_for_handler = stop.clone();
    let cancel = input.cancel.clone();
    let deadline = if input.timeout_ms > 0 {
        Some(started + Duration::from_millis(input.timeout_ms as u64))
    } else {
        None
    };
    rt.set_interrupt_handler(Some(Box::new(move || {
        if cancel.is_cancelled() {
            *stop_for_handler.lock().expect("stop") = Some(StopReason::Cancelled);
            return true;
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                *stop_for_handler.lock().expect("stop") = Some(StopReason::Timeout);
                return true;
            }
        }
        false
    })))
    .await;

    let ctx = match AsyncContext::full(&rt).await {
        Ok(ctx) => ctx,
        Err(e) => return failed_output(format!("脚本上下文创建失败：{e}")),
    };

    let request_name = input.request_name.clone();
    let source = input.source.clone();
    let cancel_for_pm = input.cancel.clone();
    let eval = ctx
        .async_with(async |ctx| {
            mount_pm(&ctx, inner.clone(), &request_name, cancel_for_pm)?;
            ctx.eval::<(), _>(source.as_str())?;
            Ok::<(), rquickjs::Error>(())
        })
        .await;

    // 异常必须先于 idle 取出（idle 的 job 会消费掉它）
    let mut error: Option<ScriptError> = match &eval {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(ctx.with(|ctx| serialize_error(&ctx, e)).await),
        Err(job) => Some(ScriptError {
            message: job.to_string(),
            ..Default::default()
        }),
    };
    let stop = *stop.lock().expect("stop");

    // promise 副作用（如 .then 里的变量写入）由 idle 驱动；
    // 仅在没有 eval 错误时执行，避免消费掉已取出的异常
    if error.is_none() {
        match rt.idle().await {
            Ok(()) => {}
            Err(job) => {
                error = Some(ScriptError {
                    message: job.to_string(),
                    ..Default::default()
                });
            }
        }
    }

    if let Some(reason) = stop {
        error = Some(match reason {
            StopReason::Timeout => ScriptError {
                message: format!("脚本执行超时（{} 毫秒）", input.timeout_ms),
                ..Default::default()
            },
            StopReason::Cancelled => ScriptError {
                message: "脚本已取消".to_string(),
                ..Default::default()
            },
        });
    }

    let guard = inner.lock().expect("store");
    let request_changes = diff_request(&input.request, &guard.request);
    let console = guard.console.clone();
    let send_records = guard.send_records.clone();
    ScriptOutput {
        environment: guard.changes.environment.clone(),
        globals: guard.changes.globals.clone(),
        collection: guard.changes.collection.clone(),
        local: guard.local.clone(),
        request_changes,
        send_records,
        console,
        error,
        stop,
    }
}

/// 挂载 pm 对象（变量、pm.request、控制台、sendRequest）。
fn mount_pm<'js>(
    ctx: &Ctx<'js>,
    inner: Shared,
    request_name: &str,
    cancel: CancellationToken,
) -> Result<(), rquickjs::Error> {
    let global = ctx.globals();

    let pm = Object::new(ctx.clone())?;
    pm.set(
        "environment",
        scope_object(ctx, Scope::Environment, inner.clone())?,
    )?;
    pm.set("globals", scope_object(ctx, Scope::Globals, inner.clone())?)?;
    pm.set(
        "collectionVariables",
        scope_object(ctx, Scope::Collection, inner.clone())?,
    )?;
    pm.set("variables", scope_object(ctx, Scope::Local, inner.clone())?)?;

    // pm.request（LP4-03，技术文档 6.6）：脚本就地修改工作副本
    let request_obj = Object::new(ctx.clone())?;
    request_obj.set(
        "method",
        inner.lock().expect("store").request.method.clone(),
    )?;
    request_obj.set("url", request_url_object(ctx.clone(), inner.clone())?)?;
    request_obj.set("headers", headers_object(ctx.clone(), inner.clone())?)?;
    pm.set("request", request_obj)?;

    let info = Object::new(ctx.clone())?;
    info.set("requestName", request_name)?;
    info.set(
        "requestId",
        inner.lock().expect("store").request.url.clone(),
    )?;
    pm.set("info", info)?;

    let console = Object::new(ctx.clone())?;
    for level in ["log", "info", "warn", "error"] {
        let c_inner = inner.clone();
        console.set(
            level,
            Function::new(ctx.clone(), move |ctx: Ctx<'js>, args: Rest<Value<'js>>| {
                let text = join_values(&ctx, args.0.iter().cloned());
                c_inner.lock().expect("store").log(level, text);
            })?,
        )?;
    }
    global.set("console", console)?;

    // crypto.getRandomValues shim（uuid 等库依赖，LP4-05）
    mount_crypto_shim(ctx)?;

    // 内置库预加载（LP4-05，技术文档 6.6）：在脚本 eval 之前加载，
    // 避免脚本里的 const 与 IIFE 的 var 冲突
    for (lib_name, lib_source) in BUILTIN_SOURCES {
        let global_name = builtin_global_name(lib_name);
        // var Name = ... → globalThis.Name = ...（避免 const/var 冲突）
        let assignment = lib_source.replace(
            &format!("var {global_name}="),
            &format!("globalThis.{global_name}="),
        );
        let _ = ctx.eval::<(), _>(assignment.as_str());
    }
    global.set(
        "require",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: String| -> Result<Value<'js>, rquickjs::Error> {
                let global_name = builtin_global_name(&name);
                if global_name.is_empty() {
                    return Err(rquickjs::Error::new_from_js_message(
                        "require",
                        "builtin",
                        format!("未知内置库：{name}"),
                    ));
                }
                let g = ctx.globals();
                g.get(global_name).map_err(|_e| {
                    rquickjs::Error::Io(std::io::Error::other(format!("未知内置库：{name}")))
                })
            },
        )?,
    )?;

    global.set("pm", pm)?;
    mount_send(ctx, inner.clone(), cancel)?;
    Ok(())
}

/// 内置库白名单（技术文档 6.6）。
/// 编译期嵌入的内置库 IIFE 产物。
const BUILTIN_SOURCES: &[(&str, &str)] = &[
    (
        "crypto-js",
        include_str!("../../vendor/js/cryptojs.iife.js"),
    ),
    ("lodash", include_str!("../../vendor/js/lodash.iife.js")),
    ("moment", include_str!("../../vendor/js/moment.iife.js")),
    ("uuid", include_str!("../../vendor/js/uuid.iife.js")),
];

/// 内置库的全局名（IIFE 挂载点）。
fn builtin_global_name(name: &str) -> &'static str {
    match name {
        "crypto-js" => "CryptoJS",
        "lodash" => "_",
        "moment" => "moment",
        "uuid" => "__uuid",
        _ => "",
    }
}

/// Rust 侧注入 crypto.getRandomValues（uuid 等库依赖）。
/// 使用系统随机源（不用于密码学安全场景以外的用途）。
fn mount_crypto_shim(ctx: &Ctx<'_>) -> Result<(), rquickjs::Error> {
    ctx.eval::<(), _>(
        r#"
        if (!globalThis.crypto) {
            globalThis.crypto = {};
        }
        if (!globalThis.crypto.getRandomValues) {
            globalThis.crypto.getRandomValues = function (array) {
                for (let i = 0; i < array.length; i++) {
                    array[i] = (Math.random() * 256) | 0;
                }
                return array;
            };
        }
    "#,
    )?;
    Ok(())
}

fn scope_object<'js>(
    ctx: &Ctx<'js>,
    scope: Scope,
    inner: Shared,
) -> Result<Object<'js>, rquickjs::Error> {
    let obj = Object::new(ctx.clone())?;

    let get_inner = inner.clone();
    obj.set(
        "get",
        Function::new(ctx.clone(), move |key: String| -> Option<String> {
            get_inner.lock().expect("store").get(scope, &key)
        })?,
    )?;
    let set_inner = inner.clone();
    obj.set(
        "set",
        Function::new(ctx.clone(), move |key: String, value: String| {
            set_inner.lock().expect("store").set(scope, key, value);
        })?,
    )?;
    let has_inner = inner.clone();
    obj.set(
        "has",
        Function::new(ctx.clone(), move |key: String| -> bool {
            has_inner.lock().expect("store").get(scope, &key).is_some()
        })?,
    )?;
    let unset_inner = inner.clone();
    obj.set(
        "unset",
        Function::new(ctx.clone(), move |key: String| {
            unset_inner.lock().expect("store").unset(scope, &key);
        })?,
    )?;
    let to_object_inner = inner.clone();
    obj.set(
        "toObject",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> Object<'js> {
            let guard = to_object_inner.lock().expect("store");
            let map: BTreeMap<String, String> = match scope {
                Scope::Environment => guard.environment.clone(),
                Scope::Globals => guard.globals.clone(),
                Scope::Collection => guard.collection.clone(),
                // pm.variables.toObject 返回合并视图（技术文档 6.6）
                Scope::Local => {
                    let mut merged = guard.globals.clone();
                    for (k, v) in &guard.collection {
                        merged.insert(k.clone(), v.clone());
                    }
                    for (k, v) in &guard.environment {
                        merged.insert(k.clone(), v.clone());
                    }
                    merged
                }
            };
            drop(guard);
            to_js_object(ctx, &map)
        })?,
    )?;
    Ok(obj)
}

fn to_js_object<'js>(ctx: Ctx<'js>, map: &BTreeMap<String, String>) -> Object<'js> {
    let obj = Object::new(ctx.clone()).expect("Object::new");
    for (k, v) in map {
        obj.set(k.as_str(), v.as_str()).expect("set");
    }
    obj
}

fn join_values<'js>(ctx: &Ctx<'js>, values: impl Iterator<Item = Value<'js>>) -> String {
    values
        .map(|v| value_to_string(ctx, v))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 控制台值的字符串化：字符串原样，其余 JSON 化（失败时回退占位）。
fn value_to_string<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> String {
    if let Some(s) = value.as_string() {
        return s.to_string().unwrap_or_default();
    }
    if let Some(n) = value.as_number() {
        return if n.fract() == 0.0 && n.abs() < 1e15 {
            format!("{}", n as i64)
        } else {
            n.to_string()
        };
    }
    if value.is_bool() {
        return value.as_bool().unwrap_or(false).to_string();
    }
    if value.is_null() || value.is_undefined() {
        return "null".to_string();
    }
    match ctx.json_stringify(value.clone()) {
        Ok(Some(json)) => json.to_string().unwrap_or_default(),
        _ => "[object]".to_string(),
    }
}

/// `pm.request.headers`（LP4-03）：就地修改工作副本。
/// upsert 键不区分大小写（替换已有或追加），add 恒追加，remove 删除。
fn headers_object<'js>(ctx: Ctx<'js>, inner: Shared) -> Result<Object<'js>, rquickjs::Error> {
    let obj = Object::new(ctx.clone())?;

    let get_inner = inner.clone();
    obj.set(
        "get",
        Function::new(ctx.clone(), move |name: String| -> Option<String> {
            let guard = get_inner.lock().expect("store");
            guard
                .request
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&name))
                .map(|(_, v)| v.clone())
        })?,
    )?;
    let has_inner = inner.clone();
    obj.set(
        "has",
        Function::new(ctx.clone(), move |name: String| -> bool {
            has_inner
                .lock()
                .expect("store")
                .request
                .headers
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&name))
        })?,
    )?;
    // upsert({ key, value })：Postman 风格对象参数，键不区分大小写
    let upsert_inner = inner.clone();
    obj.set(
        "upsert",
        Function::new(
            ctx.clone(),
            move |_ctx: Ctx<'js>, val: Value<'js>| -> Result<(), rquickjs::Error> {
                let obj = val.as_object().ok_or_else(|| {
                    rquickjs::Error::new_from_js_message(
                        "arg",
                        "Object",
                        "参数必须是 { key, value }",
                    )
                })?;
                let key: String = obj.get("key")?;
                let value: String = obj.get("value")?;
                let mut guard = upsert_inner.lock().expect("store");
                if let Some(slot) = guard
                    .request
                    .headers
                    .iter_mut()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&key))
                {
                    slot.1 = value;
                } else {
                    guard.request.headers.push((key, value));
                }
                Ok(())
            },
        )?,
    )?;
    // add(key, value)：恒追加
    let add_inner = inner.clone();
    obj.set(
        "add",
        Function::new(ctx.clone(), move |key: String, value: String| {
            add_inner
                .lock()
                .expect("store")
                .request
                .headers
                .push((key, value));
        })?,
    )?;
    let remove_inner = inner.clone();
    obj.set(
        "remove",
        Function::new(ctx.clone(), move |name: String| {
            remove_inner
                .lock()
                .expect("store")
                .request
                .headers
                .retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
        })?,
    )?;
    Ok(obj)
}

/// `pm.request.url`（LP4-03）：toString 与查询参数操作。
fn request_url_object<'js>(ctx: Ctx<'js>, inner: Shared) -> Result<Object<'js>, rquickjs::Error> {
    let obj = Object::new(ctx.clone())?;

    let to_string_inner = inner.clone();
    obj.set(
        "toString",
        Function::new(ctx.clone(), move || -> String {
            let guard = to_string_inner.lock().expect("store");
            let mut out = guard.request.url.clone();
            if !guard.request.query.is_empty() {
                let qs = guard
                    .request
                    .query
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("&");
                let sep = if out.contains('?') { '&' } else { '?' };
                out.push(sep);
                out.push_str(&qs);
            }
            out
        })?,
    )?;

    let query = Object::new(ctx.clone())?;
    let q_get_inner = inner.clone();
    query.set(
        "get",
        Function::new(ctx.clone(), move |key: String| -> Option<String> {
            q_get_inner
                .lock()
                .expect("store")
                .request
                .query
                .iter()
                .find(|(k, _)| k == &key)
                .map(|(_, v)| v.clone())
        })?,
    )?;
    let q_upsert_inner = inner.clone();
    query.set(
        "upsert",
        Function::new(ctx.clone(), move |key: String, value: String| {
            let mut guard = q_upsert_inner.lock().expect("store");
            if let Some(slot) = guard.request.query.iter_mut().find(|(k, _)| k == &key) {
                slot.1 = value;
            } else {
                guard.request.query.push((key, value));
            }
        })?,
    )?;
    let q_add_inner = inner.clone();
    query.set(
        "add",
        Function::new(ctx.clone(), move |key: String, value: String| {
            q_add_inner
                .lock()
                .expect("store")
                .request
                .query
                .push((key, value));
        })?,
    )?;
    let q_remove_inner = inner.clone();
    query.set(
        "remove",
        Function::new(ctx.clone(), move |key: String| {
            q_remove_inner
                .lock()
                .expect("store")
                .request
                .query
                .retain(|(k, _)| k != &key);
        })?,
    )?;
    obj.set("query", query)?;

    Ok(obj)
}

/// 把脚本对请求的修改与初值 diff 成变更集（LP4-03，技术文档 6.3 的
/// 合并语义在管线阶段 3 应用）。
///
/// - 请求头键不区分大小写：初值有而终值没有 → remove；都有但值不同 →
///   upsert（键小写化）；初值没有 → add（原样）。
/// - 查询键区分大小写，规则相同。
fn diff_request(initial: &RequestSnapshot, final_state: &RequestSnapshot) -> RequestChanges {
    let mut changes = RequestChanges::default();

    let header_lc = |name: &str| name.to_ascii_lowercase();
    for (name, value) in &final_state.headers {
        let lc = header_lc(name);
        match initial.headers.iter().find(|(n, _)| header_lc(n) == lc) {
            Some((_, old)) if old == value => {}
            Some(_) => changes.headers_upserts.push((lc, value.clone())),
            None => changes.headers_adds.push((name.clone(), value.clone())),
        }
    }
    for (name, _) in &initial.headers {
        let lc = header_lc(name);
        if !final_state.headers.iter().any(|(n, _)| header_lc(n) == lc) {
            changes.headers_removes.push(lc);
        }
    }

    for (key, value) in &final_state.query {
        match initial.query.iter().find(|(k, _)| k == key) {
            Some((_, old)) if old == value => {}
            Some(_) => changes.query_upserts.push((key.clone(), value.clone())),
            None => changes.query_adds.push((key.clone(), value.clone())),
        }
    }
    for (key, _) in &initial.query {
        if !final_state.query.iter().any(|(k, _)| k == key) {
            changes.query_removes.push(key.clone());
        }
    }
    changes
}

/// `pm.sendRequest`（LP4-04，技术文档 6.6）。
///
/// LP4-01 验证的设计：Rust 只暴露 `__send(url) -> Promise<JSON字符串>`
/// （闭包只捕获 'static 的 Arc），Postman 的回调语义与响应对象由
/// JS shim 实现。子请求不用认证、不写历史，结果记入 send_records。
fn mount_send<'js>(
    ctx: &Ctx<'js>,
    inner: Shared,
    _cancel: CancellationToken,
) -> Result<(), rquickjs::Error> {
    let client = Arc::new(reqwest::Client::new());
    let global = ctx.globals();
    let pm = global.get::<_, Object>("pm")?;
    let inner_for_send = inner.clone();
    pm.set(
        "__send",
        Function::new(
            ctx.clone(),
            Async(move |url: String| {
                let client = client.clone();
                let inner = inner_for_send.clone();
                async move {
                    let started = Instant::now();
                    match client.get(&url).send().await {
                        Ok(resp) => {
                            let status = resp.status().as_u16();
                            let body = resp.text().await.unwrap_or_default();
                            let record = SendRecord {
                                url: url.clone(),
                                status,
                                body_bytes: body.len(),
                                ms: started.elapsed().as_millis() as u64,
                                error: None,
                            };
                            let mut guard = inner.lock().expect("store");
                            // 记入脚本控制台（技术文档 6.6：URL、状态码、耗时）
                            guard.log(
                                "info",
                                format!(
                                    "sendRequest {} → {}（{} ms，{} B）",
                                    url, record.status, record.ms, record.body_bytes
                                ),
                            );
                            guard.send_records.push(record);
                            Ok::<_, rquickjs::Error>(
                                serde_json::json!({ "code": status, "body": body }).to_string(),
                            )
                        }
                        Err(e) => {
                            let mut guard = inner.lock().expect("store");
                            guard.log("error", format!("sendRequest {} → 失败（{}）", url, e));
                            guard.send_records.push(SendRecord {
                                url,
                                status: 0,
                                body_bytes: 0,
                                ms: started.elapsed().as_millis() as u64,
                                error: Some(e.to_string()),
                            });
                            Err(js_err(e))
                        }
                    }
                }
            }),
        ),
    )?;

    // shim：Postman 回调语义 + 响应包装（code/status/body/json()）
    ctx.eval::<(), _>(
        r#"
        pm.__sendOriginal = pm.__send;
        pm.sendRequest = function (req, cb) {
            const url = typeof req === "string" ? req : req.url;
            const p = pm.__sendOriginal(url).then((json) => {
                const raw = JSON.parse(json);
                return {
                    code: raw.code,
                    status: raw.code === 0 ? "" : String(raw.code),
                    body: raw.body,
                    json() {
                        try { return JSON.parse(raw.body); } catch { throw new Error("响应体不是合法 JSON"); }
                    },
                };
            });
            if (cb === undefined) {
                return p;
            }
            return p.then(
                (res) => { cb(null, res); return res; },
                (err) => { cb(err, null); throw err; },
            );
        };
    "#,
    )?;
    Ok(())
}

/// 把 rquickjs 错误转成结构化脚本错误；Exception 时取出消息与栈。
fn serialize_error(ctx: &Ctx<'_>, e: &rquickjs::Error) -> ScriptError {
    if let rquickjs::Error::Exception = e {
        let caught = ctx.catch();
        // 异常值可能是 Error 对象（读 .message）或普通值（字符串化）
        let mut message: Option<String> = None;
        if let Some(obj) = caught.as_object() {
            message = obj.get::<_, Option<String>>("message").ok().flatten();
        }
        let message = message
            .or_else(|| caught.as_string().and_then(|s| s.to_string().ok()))
            .unwrap_or_else(|| "脚本抛出异常".to_string());
        let stack = caught
            .as_object()
            .and_then(|o| o.get::<_, Option<String>>("stack").ok())
            .flatten();
        let (line, column) = stack.as_deref().map(parse_line_col).unwrap_or((None, None));
        // QuickJS 的内存超限以 InternalError: out of memory 异常形式出现
        let message = if message.contains("out of memory") {
            "脚本超出内存上限".to_string()
        } else {
            message
        };
        return ScriptError {
            message,
            stack,
            line,
            column,
        };
    }
    if let rquickjs::Error::Allocation = e {
        return ScriptError {
            message: "脚本超出内存上限".to_string(),
            ..Default::default()
        };
    }
    ScriptError {
        message: e.to_string(),
        ..Default::default()
    }
}

/// 从栈文本里提取最后的 `行:列`（如 `eval:1:15`）。
fn parse_line_col(stack: &str) -> (Option<u32>, Option<u32>) {
    let mut last: Option<(u32, u32)> = None;
    for token in stack.split(['(', ' ', ')']) {
        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() >= 3 {
            if let (Ok(line), Ok(col)) = (
                parts[parts.len() - 2].trim().parse::<u32>(),
                parts[parts.len() - 1].trim().parse::<u32>(),
            ) {
                last = Some((line, col));
            }
        }
    }
    last.map(|(line, column)| (Some(line), Some(column)))
        .unwrap_or((None, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(source: &str) -> ScriptInput {
        ScriptInput {
            source: source.to_string(),
            timeout_ms: 5000,
            memory_mb: 64,
            ..Default::default()
        }
    }

    fn input_with_env(source: &str, env: &[(&str, &str)]) -> ScriptInput {
        let mut input = input(source);
        input.environment = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        input
    }

    #[test]
    fn runs_script_and_collects_variables_and_console() {
        let out = run(input(
            r#"
            pm.environment.set("token", "abc");
            pm.globals.set("g", "1");
            pm.collectionVariables.set("c", "2");
            pm.variables.set("local", "3");
            console.log("hello", 42, { a: 1 });
            console.error("oops");
        "#,
        ));

        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("token").map(String::as_str),
            Some("abc")
        );
        assert_eq!(out.globals.set.get("g").map(String::as_str), Some("1"));
        assert_eq!(out.collection.set.get("c").map(String::as_str), Some("2"));
        assert_eq!(out.local.get("local").map(String::as_str), Some("3"));
        assert_eq!(out.console.len(), 2);
        assert_eq!(out.console[0].level, "log");
        assert_eq!(out.console[0].text, "hello 42 {\"a\":1}");
        assert_eq!(out.console[1].level, "error");
    }

    #[test]
    fn pm_variables_priority_and_scope_isolation() {
        let out = run(input_with_env(
            r#"
            pm.variables.set("shared", "local-override");
            pm.environment.set("v2", "from-env");
            // 优先级：local > env > collection > global
            const viaVariables = pm.variables.get("shared");
            const viaEnv = pm.environment.get("shared");
            pm.environment.set("observed", viaVariables + "|" + viaEnv);
        "#,
            &[("shared", "env-value"), ("v2", "placeholder")],
        ));

        assert!(out.error.is_none(), "{:?}", out.error);
        // local 优先于环境文件
        assert_eq!(
            out.environment.set.get("observed").map(String::as_str),
            Some("local-override|env-value")
        );
        // pm.variables.set 不会写进 environment 变更
        assert!(!out.environment.set.contains_key("v"));
        assert_eq!(
            out.local.get("shared").map(String::as_str),
            Some("local-override")
        );
        // env 的 v2 被脚本覆盖
        assert_eq!(
            out.environment.set.get("v2").map(String::as_str),
            Some("from-env")
        );
    }

    #[test]
    fn pm_variables_get_falls_back_through_scopes() {
        let mut input = input(
            r#"
            pm.environment.set("observed", String(pm.variables.get("onlyGlobal")));
        "#,
        );
        input.globals.insert("onlyGlobal".into(), "g!".into());
        let out = run(input);
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("observed").map(String::as_str),
            Some("g!")
        );
    }

    #[test]
    fn unset_removes_keys_and_records_changes() {
        let out = run(input_with_env(
            r#"
            pm.environment.unset("gone");
            pm.environment.set("kept", "1");
        "#,
            &[("gone", "x"), ("kept", "y")],
        ));
        assert!(out.error.is_none());
        assert!(out.environment.unset.contains(&"gone".to_string()));
        assert!(out.environment.set.contains_key("kept"));
    }

    #[test]
    fn to_object_returns_merged_snapshot() {
        let out = run(input_with_env(
            r#"
            pm.environment.set("extra", "1");
            const snapshot = pm.environment.toObject();
            pm.environment.set("merged", String(snapshot.existing) + snapshot.extra);
        "#,
            &[("existing", "yes")],
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("merged").map(String::as_str),
            Some("yes1")
        );
    }

    #[test]
    fn syntax_error_has_line_and_column() {
        let out = run(input("const = broken"));
        let e = out.error.expect("语法错误必须报错");
        assert!(e.line.is_some(), "语法错误应有行号：{e:?}");
        assert!(e.column.is_some());
    }

    #[test]
    fn runtime_error_carries_message() {
        let out = run(input("throw new Error('boom');"));
        let e = out.error.expect("运行时错误必须报错");
        assert!(e.message.contains("boom"), "{e:?}");
    }

    #[test]
    fn promise_side_effects_are_drained() {
        let out = run(input(
            r#"
            Promise.resolve().then(() => {
                pm.environment.set("later", "1");
            });
        "#,
        ));
        assert!(out.error.is_none());
        assert_eq!(
            out.environment.set.get("later").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn infinite_loop_hits_timeout() {
        let mut input = input("while (true) { }");
        input.timeout_ms = 300;
        let started = std::time::Instant::now();
        let out = run(input);
        let elapsed = started.elapsed();

        assert_eq!(out.stop, Some(StopReason::Timeout));
        let e = out.error.expect("超时必须报错");
        assert!(e.message.contains("超时"), "{e:?}");
        assert!(elapsed < std::time::Duration::from_secs(5), "{elapsed:?}");
    }

    #[test]
    fn cancel_stops_running_script() {
        let cancel = CancellationToken::new();
        let cancel_thread = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                cancel.cancel();
            })
        };
        let mut input = input("while (true) { }");
        input.cancel = cancel;
        let out = run(input);
        cancel_thread.join().unwrap();

        assert_eq!(out.stop, Some(StopReason::Cancelled));
        assert!(out
            .error
            .as_ref()
            .expect("取消必须报错")
            .message
            .contains("取消"));
    }

    #[test]
    fn memory_limit_reports_error() {
        let mut input = input(
            r#"
            const chunks = [];
            for (let i = 0; i < 100000; i++) {
                chunks.push(new Array(256).fill("0123456789abcdef"));
            }
        "#,
        );
        input.memory_mb = 2;
        let out = run(input);
        assert!(out.error.is_some(), "超限必须报错：{:?}", out.error);
    }

    #[test]
    fn thousand_runs_stay_isolated() {
        for i in 0..1000 {
            let out = run(input_with_env(
                &format!(
                    r#"
                    pm.environment.set("n", String({i}));
                    if (pm.environment.get("n") !== "{i}") {{
                        throw new Error("状态泄漏");
                    }}
                "#
                ),
                &[("prev", "value")],
            ));
            assert!(out.error.is_none(), "第 {i} 次：{:?}", out.error);
            assert_eq!(
                out.environment.set.get("n").map(String::as_str),
                Some(i.to_string()).as_deref()
            );
        }
    }

    #[test]
    fn cancel_before_run_returns_cancelled() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let mut input = input("pm.environment.set('x', '1');");
        input.cancel = cancel;
        let out = run(input);
        // 取消已发生：脚本不应产生变更
        assert_eq!(out.stop, Some(StopReason::Cancelled));
        assert!(out.environment.set.is_empty(), "{:?}", out.environment.set);
    }

    #[test]
    fn console_handles_numbers_and_objects() {
        let out = run(input(r#"console.log(1, "str", null, { x: [1,2] });"#));
        assert!(out.error.is_none());
        assert_eq!(out.console[0].text, "1 str null {\"x\":[1,2]}");
    }

    // ---------- LP4-03：pm.request 与 info ----------

    fn snapshot() -> RequestSnapshot {
        RequestSnapshot {
            method: "POST".into(),
            url: "https://{{baseUrl}}/x".into(),
            headers: vec![
                ("X-Existing".into(), "old".into()),
                ("Authorization".into(), "Bearer {{token}}".into()),
            ],
            query: vec![("page".into(), "1".into())],
        }
    }

    fn request_input(source: &str) -> ScriptInput {
        let mut input = input(source);
        input.request = snapshot();
        input.request_name = "创建订单".to_string();
        input
    }

    #[test]
    fn pm_request_method_and_url_tostring() {
        let out = run(request_input(
            r#"
            pm.environment.set("m", String(pm.request.method));
            pm.environment.set("raw", pm.request.url.toString());
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("m").map(String::as_str),
            Some("POST")
        );
        // toString 含未解析的查询参数（技术文档 6.5：脚本先于解析执行）
        assert_eq!(
            out.environment.set.get("raw").map(String::as_str),
            Some("https://{{baseUrl}}/x?page=1")
        );
    }

    #[test]
    fn pm_request_headers_get_has_upsert_add_remove() {
        let out = run(request_input(
            r#"
            const existing = pm.request.headers.get("x-existing");
            pm.environment.set("existing", existing ?? "none");
            pm.environment.set("hasAuth", String(pm.request.headers.has("authorization")));

            // upsert：已有的覆盖（大小写不敏感），没有的新增
            pm.request.headers.upsert({ key: "X-Existing", value: "new" });
            pm.request.headers.upsert({ key: "X-Added", value: "v2" });

            // add：恒追加
            pm.request.headers.add("X-Extra", "extra");

            // remove：删除
            pm.request.headers.remove("authorization");
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("existing").map(String::as_str),
            Some("old")
        );
        assert_eq!(
            out.environment.set.get("hasAuth").map(String::as_str),
            Some("true")
        );

        let rc = &out.request_changes;
        // X-Existing 值不同 → upsert（键小写化）
        assert!(rc
            .headers_upserts
            .contains(&("x-existing".to_string(), "new".to_string())));
        // X-Added 初值没有 → add
        assert!(rc
            .headers_adds
            .contains(&("X-Added".to_string(), "v2".to_string())));
        // X-Extra 初值没有 → add
        assert!(rc
            .headers_adds
            .contains(&("X-Extra".to_string(), "extra".to_string())));
        // authorization 被删 → remove（小写）
        assert!(rc.headers_removes.contains(&"authorization".to_string()));
    }

    #[test]
    fn pm_request_query_operations() {
        let out = run(request_input(
            r#"
            pm.request.url.query.upsert("page", "2");
            pm.request.url.query.upsert("expand", "profile");
            pm.request.url.query.add("tag", "a");
            pm.request.url.query.remove("page");
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        let rc = &out.request_changes;
        // page 先 upsert 后 remove：最终列表里没有 → remove
        assert!(rc.query_removes.contains(&"page".to_string()));
        assert!(rc
            .query_adds
            .contains(&("expand".to_string(), "profile".to_string())));
        assert!(rc
            .query_adds
            .contains(&("tag".to_string(), "a".to_string())));
    }

    #[test]
    fn pm_info_carries_name_and_id() {
        let out = run(request_input(
            r#"
            pm.environment.set("name", pm.info.requestName);
            pm.environment.set("id", pm.info.requestId);
        "#,
        ));
        assert!(out.error.is_none());
        assert_eq!(
            out.environment.set.get("name").map(String::as_str),
            Some("创建订单")
        );
        assert_eq!(
            out.environment.set.get("id").map(String::as_str),
            Some("https://{{baseUrl}}/x")
        );
    }

    // ---------- LP4-04：pm.sendRequest ----------

    #[tokio::test(flavor = "current_thread")]
    async fn send_request_promise_and_callback_styles() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(201).set_body_string(r#"{"ok":true}"#))
            .mount(&server)
            .await;

        let source = r#"
                pm.sendRequest("__URL__/promise").then((res) => {
                    pm.environment.set("code", String(res.code));
                });
                pm.sendRequest("__URL__/callback", (err, res) => {
                    if (!err) {
                        pm.environment.set("body", res.json().ok ? "parsed" : "no");
                        pm.environment.set("status", res.status);
                    }
                });
            "#
        .replace("__URL__", &server.uri());
        let mut input = request_input(&source);
        input.environment.insert("code".into(), "0".into());
        input.environment.insert("body".into(), "".into());
        input.environment.insert("status".into(), "".into());
        let out = tokio::task::spawn_blocking(move || run(input))
            .await
            .expect("spawn_blocking");

        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("code").map(String::as_str),
            Some("201")
        );
        assert_eq!(
            out.environment.set.get("body").map(String::as_str),
            Some("parsed")
        );
        assert_eq!(
            out.environment.set.get("status").map(String::as_str),
            Some("201")
        );
        assert_eq!(out.send_records.len(), 2);
        assert!(out
            .send_records
            .iter()
            .all(|r| r.status == 201 && r.error.is_none()));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_request_error_is_recorded() {
        let mut input = request_input(
            r#"
            pm.sendRequest("http://127.0.0.1:1/nope", (err, res) => {
                pm.environment.set("failed", err ? "1" : "0");
            });
        "#,
        );
        input.environment.insert("failed".into(), "".into());
        let out = tokio::task::spawn_blocking(move || run(input))
            .await
            .expect("spawn_blocking");
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("failed").map(String::as_str),
            Some("1")
        );
        assert!(out.send_records.iter().any(|r| r.error.is_some()));
    }

    // ---------- LP4-09：控制台实时转发与 sendRequest 记入控制台 ----------

    #[test]
    fn console_entries_forward_live() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut inp = input("console.log('a'); console.warn('b')");
        inp.console_tx = Some(tx);
        let out = run(inp);

        // 输出里收集完整，通道里也收到了同样条目（run 返回后发送端已全部销毁）
        assert_eq!(out.console.len(), 2);
        let mut got = Vec::new();
        while let Ok(entry) = rx.try_recv() {
            got.push(entry);
        }
        assert_eq!(got.len(), 2, "实时通道应收到的条目数");
        assert_eq!(got[0].text, "a");
        assert_eq!(got[0].level, "log");
        assert_eq!(got[1].level, "warn");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_request_logged_to_console() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("hi"))
            .mount(&server)
            .await;

        let source = format!(
            r#"
            pm.sendRequest("{}/ok", (err) => {{ if (err) pm.globals.set("e", "1"); }});
            pm.sendRequest("http://127.0.0.1:1/nope", (err) => {{ if (err) pm.globals.set("e", err.message); }});
        "#,
            server.uri()
        );
        let out = tokio::task::spawn_blocking(move || run(input(&source)))
            .await
            .expect("spawn_blocking");

        assert!(out.error.is_none(), "{:?}", out.error);
        let infos: Vec<_> = out
            .console
            .iter()
            .filter(|e| e.text.starts_with("sendRequest") && e.level == "info")
            .collect();
        let errs: Vec<_> = out
            .console
            .iter()
            .filter(|e| e.text.starts_with("sendRequest") && e.level == "error")
            .collect();
        assert_eq!(
            infos.len(),
            1,
            "成功的 sendRequest 记一条 info：{:?}",
            out.console
        );
        assert!(infos[0].text.contains("200"));
        assert_eq!(errs.len(), 1, "失败的 sendRequest 记一条 error");
    }

    // ---------- LP4-05：内置库 ----------

    #[test]
    fn require_crypto_js_hmac() {
        let out = run(input(
            r#"
            const CryptoJS = require("crypto-js");
            const sig = CryptoJS.HmacSHA256("payload", "secret").toString();
            pm.environment.set("sig", sig);
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        let sig = out.environment.set.get("sig").expect("sig");
        assert_eq!(sig.len(), 64, "HMAC-SHA256 输出 64 位十六进制");
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn require_lodash_and_moment() {
        let out = run(input(
            r#"
            const _ = require("lodash");
            const moment = require("moment");
            const chunked = JSON.stringify(_.chunk([1, 2, 3, 4], 2));
            const formatted = moment(1709164800000).utc().format("YYYY-MM-DD");
            pm.environment.set("chunked", chunked);
            pm.environment.set("formatted", formatted);
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.environment.set.get("chunked").map(String::as_str),
            Some("[[1,2],[3,4]]")
        );
        assert_eq!(
            out.environment.set.get("formatted").map(String::as_str),
            Some("2024-02-29")
        );
    }

    #[test]
    fn require_uuid_with_crypto_shim() {
        let out = run(input(
            r#"
            const uuid = require("uuid");
            const id = uuid.v4();
            pm.environment.set("id", id);
            pm.environment.set("hasDashes", String(id.split("-").length === 5));
        "#,
        ));
        assert!(out.error.is_none(), "{:?}", out.error);
        let id = out.environment.set.get("id").expect("uuid").clone();
        assert_eq!(id.len(), 36);
        assert_eq!(id.split('-').count(), 5);
        assert_eq!(id.as_bytes()[14] as char, '4', "版本位");
    }

    #[test]
    fn require_unknown_library_fails() {
        let out = run(input("require('nonexistent-lib');"));
        assert!(out.error.is_some(), "未知库必须报错");
        assert!(out.error.as_ref().unwrap().message.contains("未知内置库"));
    }

    #[test]
    fn require_returns_cached_global() {
        let out = run(input(
            r#"
            const _1 = require("lodash");
            const _2 = require("lodash");
            pm.environment.set("same", String(_1 === _2));
        "#,
        ));
        assert!(out.error.is_none());
        assert_eq!(
            out.environment.set.get("same").map(String::as_str),
            Some("true")
        );
    }
}
