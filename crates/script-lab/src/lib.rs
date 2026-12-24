//! LP4-01 脚本引擎技术验证（技术文档 6.6、任务拆分 P4）。
//!
//! 每一项验证对应一个测试，结论汇总在 `docs/script-lab-findings.md`。
//! 本 crate 是验证工程，生产实现在 LP4-02 起进入 lanpostman-core。
//!
//! 设计结论（验证产生）：Rust 侧只暴露 Promise 风格的 `__send(url)`，
//! Postman 的回调语义由一小段 JS shim 实现——这样 Rust 闭包不需要
//! 借用 JS 生命周期参数，`Async` 包装器的 HRTB 问题完全绕开。

// 验证专用 crate：全部辅助代码只在测试里使用
#![cfg_attr(not(test), allow(dead_code))]

use std::sync::{Arc, Mutex};

use rquickjs::{
    function::{Async, Rest},
    AsyncContext, AsyncRuntime, Function, Object,
};
use tokio_util::sync::CancellationToken;

/// reqwest 错误转 rquickjs 错误（脚本内报错用）。
#[cfg_attr(not(test), allow(dead_code))]
fn js_err(e: impl std::fmt::Display) -> rquickjs::Error {
    rquickjs::Error::Io(std::io::Error::other(e.to_string()))
}

/// 脚本共享的运行时存储：pm.environment / pm.globals 的背后，
/// 以及 console 输出。
#[derive(Debug, Default)]
pub struct Store {
    pub environment: std::collections::BTreeMap<String, String>,
    pub globals: std::collections::BTreeMap<String, String>,
    pub console: Vec<(String, String)>,
}

type Shared = Arc<Mutex<Store>>;

/// 搭建运行时 + 上下文，并挂上 pm / console。
async fn make_sandbox(store: Shared) -> Result<(AsyncRuntime, AsyncContext), rquickjs::Error> {
    let rt = AsyncRuntime::new()?;
    let ctx = AsyncContext::full(&rt).await?;

    ctx.with(|ctx| {
        let global = ctx.globals();

        let pm = Object::new(ctx.clone())?;
        let env = Object::new(ctx.clone())?;
        let globals_obj = Object::new(ctx.clone())?;

        let env_store = store.clone();
        env.set(
            "set",
            Function::new(ctx.clone(), move |key: String, value: String| {
                env_store
                    .lock()
                    .expect("store")
                    .environment
                    .insert(key, value);
            })?,
        )?;
        let env_store2 = store.clone();
        env.set(
            "get",
            Function::new(ctx.clone(), move |key: String| -> Option<String> {
                env_store2
                    .lock()
                    .expect("store")
                    .environment
                    .get(&key)
                    .cloned()
            })?,
        )?;
        let env_store3 = store.clone();
        env.set(
            "has",
            Function::new(ctx.clone(), move |key: String| -> bool {
                env_store3
                    .lock()
                    .expect("store")
                    .environment
                    .contains_key(&key)
            })?,
        )?;
        let env_store4 = store.clone();
        env.set(
            "unset",
            Function::new(ctx.clone(), move |key: String| {
                env_store4.lock().expect("store").environment.remove(&key);
            })?,
        )?;

        let g_store = store.clone();
        globals_obj.set(
            "set",
            Function::new(ctx.clone(), move |key: String, value: String| {
                g_store.lock().expect("store").globals.insert(key, value);
            })?,
        )?;
        let g_store2 = store.clone();
        globals_obj.set(
            "get",
            Function::new(ctx.clone(), move |key: String| -> Option<String> {
                g_store2.lock().expect("store").globals.get(&key).cloned()
            })?,
        )?;

        pm.set("environment", env)?;
        pm.set("globals", globals_obj)?;
        global.set("pm", pm)?;

        let console = Object::new(ctx.clone())?;
        for level in ["log", "info", "warn", "error"] {
            let c_store = store.clone();
            console.set(
                level,
                Function::new(ctx.clone(), move |args: Rest<String>| {
                    let text = args.0.to_vec().join(" ");
                    c_store
                        .lock()
                        .expect("store")
                        .console
                        .push((level.to_string(), text));
                })?,
            )?;
        }
        global.set("console", console)?;
        Ok::<(), rquickjs::Error>(())
    })
    .await?;

    Ok((rt, ctx))
}

/// 挂载 Rust 侧的 `__send(url) -> Promise<json字符串>`（可感知取消），
/// 并在其上注入回调风格的 shim。
/// 关键设计：Async 闭包不捕获任何 JS 生命周期相关的值（ctx 等），
/// 只捕获 'static 的 Arc——响应对象在 shim 里用 JSON.parse 构建。
async fn mount_send(ctx: &AsyncContext, cancel: CancellationToken) -> Result<(), rquickjs::Error> {
    let client = Arc::new(reqwest::Client::new());
    ctx.async_with(async |ctx| {
        let global = ctx.globals();
        let pm = global.get::<_, Object>("pm")?;
        pm.set(
            "__send",
            Function::new(
                ctx.clone(),
                Async(move |url: String| {
                    let client = client.clone();
                    let cancel = cancel.clone();
                    async move {
                        let resp = tokio::select! {
                            r = client.get(&url).send() => r.map_err(js_err)?,
                            _ = cancel.cancelled() => {
                                // 取消：cancelled 标记，shim 转成 err 回调
                                return Ok::<_, rquickjs::Error>(
                                    serde_json::json!({ "code": 0, "cancelled": true }).to_string(),
                                );
                            }
                        };
                        let code = resp.status().as_u16();
                        let body = resp.text().await.unwrap_or_default();
                        Ok::<_, rquickjs::Error>(
                            serde_json::json!({ "code": code, "body": body }).to_string(),
                        )
                    }
                }),
            )?,
        )?;

        // shim：Postman 回调语义 + 取消转 err + JSON.parse
        ctx.eval::<(), _>(
            r#"
            pm.__sendOriginal = pm.__send;
            pm.sendRequest = function (req, cb) {
                const url = typeof req === "string" ? req : req.url;
                const p = pm.__sendOriginal(url).then((json) => JSON.parse(json));
                if (cb === undefined) {
                    return p.then((res) => {
                        if (res.cancelled) { throw new Error("cancelled"); }
                        return res;
                    });
                }
                return p.then(
                    (res) => {
                        if (res.cancelled) {
                            cb({ message: "cancelled" }, null);
                            throw new Error("cancelled");
                        }
                        cb(null, res);
                        return res;
                    },
                    (err) => { cb(err, null); throw err; },
                );
            };
        "#,
        )?;
        Ok::<(), rquickjs::Error>(())
    })
    .await
    .map_err(|e| rquickjs::Error::Io(std::io::Error::other(e.to_string())))?
}

/// 验证 1：脚本 eval、pm 变量读写、控制台输出、runtime 空闲判定。
#[tokio::test(flavor = "current_thread")]
async fn v1_eval_pm_variables_console_and_idle() {
    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");

    ctx.with(|ctx| {
        ctx.eval::<(), _>(
            r#"
            pm.environment.set("token", "abc123");
            console.log("hello from script");
            console.warn("multi", "part");
            if (!pm.environment.has("missing")) {
                pm.globals.set("g1", "global-value");
            }
            const t = pm.environment.get("token");
            console.log("got:", t);
        "#,
        )
    })
    .await
    .expect("eval 失败");

    // 空闲判定（LP4-01 关键问题 1）：无 pending job 时立即完成
    rt.idle().await.expect("idle 失败");

    let s = store.lock().unwrap();
    assert_eq!(
        s.environment.get("token").map(String::as_str),
        Some("abc123")
    );
    assert_eq!(
        s.globals.get("g1").map(String::as_str),
        Some("global-value")
    );
    assert_eq!(s.console[0], ("log".into(), "hello from script".into()));
    assert_eq!(s.console[1], ("warn".into(), "multi part".into()));
    assert_eq!(s.console[2], ("log".into(), "got: abc123".into()));
}

/// 验证 2：pm.sendRequest 的 Promise 写法——`Async` 包装的 Rust 异步
/// 函数暴露为 JS 函数返回 Promise；`rt.idle()` 等待其完成。
#[tokio::test(flavor = "current_thread")]
async fn v2_send_request_promise_style() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .mount(&server)
        .await;

    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");
    mount_send(&ctx, CancellationToken::new())
        .await
        .expect("挂载 sendRequest 失败");

    let script = format!(
        r#"
            pm.sendRequest("{}/login").then((res) => {{
                pm.environment.set("code", String(res.code));
                pm.environment.set("body", res.body);
            }});
        "#,
        server.uri()
    );
    ctx.with(|ctx| ctx.eval::<(), _>(script))
        .await
        .expect("eval 失败");

    // 关键：idle 会把 pending 的 Promise 任务全部跑完（LP4-01 关键问题 1）
    rt.idle().await.expect("idle 失败");

    let s = store.lock().unwrap();
    assert_eq!(s.environment.get("code").map(String::as_str), Some("200"));
    assert_eq!(s.environment.get("body").map(String::as_str), Some("ok"));
}

/// 验证 3：pm.sendRequest 的回调写法——Postman 风格 (err, res) 回调
/// 由 JS shim 实现，语义与 Postman 一致。
#[tokio::test(flavor = "current_thread")]
async fn v3_send_request_callback_style() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(201).set_body_string("created"))
        .mount(&server)
        .await;

    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");
    mount_send(&ctx, CancellationToken::new())
        .await
        .expect("挂载 sendRequest 失败");

    let script = format!(
        r#"
            pm.sendRequest("{}/signup", (err, res) => {{
                if (err) {{
                    pm.environment.set("failed", "1");
                }} else {{
                    pm.environment.set("code", String(res.code));
                }}
            }});
        "#,
        server.uri()
    );
    ctx.with(|ctx| ctx.eval::<(), _>(script))
        .await
        .expect("eval 失败");

    rt.idle().await.expect("idle 失败");

    let s = store.lock().unwrap();
    assert_eq!(s.environment.get("code").map(String::as_str), Some("201"));
    assert!(!s.environment.contains_key("failed"));
}

/// 验证 4：无限循环 + 中断处理器——执行时限到达时脚本被终止并报错。
#[tokio::test(flavor = "current_thread")]
async fn v4_infinite_loop_interrupted_by_deadline() {
    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    rt.set_interrupt_handler(Some(Box::new(move || {
        std::time::Instant::now() >= deadline
    })))
    .await;

    let started = std::time::Instant::now();
    let result = ctx
        .with(|ctx| ctx.eval::<(), _>(r#"while (true) { }"#).map(|_: ()| ()))
        .await;
    let elapsed = started.elapsed();

    assert!(result.is_err(), "无限循环必须报错");
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "中断必须在时限附近生效，实际 {:?}",
        elapsed
    );
}

/// 验证 5：内存上限——超限分配报错而不是崩溃。默认特性（只有 std，
/// 无自定义分配器）下 set_memory_limit 生效。
#[tokio::test(flavor = "current_thread")]
async fn v5_memory_limit_enforced() {
    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");

    rt.set_memory_limit(2 * 1024 * 1024).await; // 2 MiB
    let result = ctx
        .with(|ctx| {
            ctx.eval::<(), _>(
                r#"
                const chunks = [];
                for (let i = 0; i < 100000; i++) {
                    chunks.push(new Array(256).fill("0123456789abcdef"));
                }
            "#,
            )
            .map(|_: ()| ())
        })
        .await;

    assert!(result.is_err(), "超限分配必须报错（内存上限必须生效）");
}

/// 验证 6：内置库——esbuild 打包的 crypto-js IIFE 在沙箱里运行；
/// Rust 注入的 crypto.getRandomValues 机制可用（uuid 类库依赖）。
#[tokio::test(flavor = "current_thread")]
async fn v6_bundled_cryptojs_and_random_shim() {
    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (_rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");

    let crypto_bundle = include_str!("../vendor/cryptojs.iife.js");

    ctx.with(|ctx| {
        // Rust 侧注入 crypto.getRandomValues（uuid 等库依赖；机制验证）
        ctx.eval::<(), _>(
            r#"
            globalThis.__rngCalls = 0;
            globalThis.crypto = {
                getRandomValues(array) {
                    globalThis.__rngCalls++;
                    for (let i = 0; i < array.length; i++) {
                        array[i] = (i * 31 + 7) % 256;
                    }
                    return array;
                },
            };
        "#,
        )?;
        // 内置库以 IIFE 形式 eval，挂到 globalThis.CryptoJS
        ctx.eval::<(), _>(crypto_bundle)?;
        Ok::<(), rquickjs::Error>(())
    })
    .await
    .expect("加载内置库失败");

    let hash: String = ctx
        .with(|ctx| {
            ctx.eval(
                r#"
                const sig = CryptoJS.HmacSHA256("payload", "secret").toString();
                const rand = crypto.getRandomValues(new Uint8Array(8));
                JSON.stringify({ rngCalls: globalThis.__rngCalls, len: rand.length });
            "#,
            )
        })
        .await
        .expect("crypto-js 执行失败");

    assert!(
        hash.contains("\"rngCalls\":1"),
        "random shim 被调用了 1 次：{hash}"
    );
    assert!(hash.contains("\"len\":8"), "返回了 8 字节：{hash}");
}

/// 验证 6b：HMAC-SHA256 输出为 64 位十六进制（长度与字符集正确）。
#[tokio::test(flavor = "current_thread")]
async fn v6b_hmac_value_shape() {
    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (_rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");
    let crypto_bundle = include_str!("../vendor/cryptojs.iife.js");

    ctx.with(|ctx| {
        ctx.eval::<(), _>(crypto_bundle)?;
        Ok::<(), rquickjs::Error>(())
    })
    .await
    .expect("加载内置库失败");

    let sig: String = ctx
        .with(|ctx| ctx.eval("CryptoJS.HmacSHA256(\"payload\", \"secret\").toString()"))
        .await
        .expect("HMAC 执行失败");

    assert_eq!(sig.len(), 64, "HMAC-SHA256 输出 64 位十六进制：{sig}");
    assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
}

/// 验证 7：取消联动——sendRequest pending 中的脚本随取消令牌终止，
/// 回调以 err 形式收到通知，idle 立即返回。
#[tokio::test(flavor = "current_thread")]
async fn v7_cancel_during_pending_send_request() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("slow")
                .set_delay(std::time::Duration::from_secs(3)),
        )
        .mount(&server)
        .await;

    let store: Shared = Arc::new(Mutex::new(Store::default()));
    let (rt, ctx) = make_sandbox(store.clone()).await.expect("沙箱创建");
    let cancel = CancellationToken::new();
    mount_send(&ctx, cancel.clone())
        .await
        .expect("挂载 sendRequest 失败");

    let script = format!(
        r#"
            pm.sendRequest("{}/x", (err, res) => {{
                if (err) {{
                    pm.environment.set("failed", "1");
                }} else {{
                    pm.environment.set("code", String(res.code));
                }}
            }});
        "#,
        server.uri()
    );
    ctx.with(|ctx| ctx.eval::<(), _>(script))
        .await
        .expect("eval 失败");

    // 取消令牌在请求 pending 时触发；shim 把 {cancelled:true} 转成 err
    // 回调，随后抛出的错误使 idle 返回 JobError
    cancel.cancel();
    let started = std::time::Instant::now();
    let idle = rt.idle().await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "取消后 idle 必须立即返回，实际 {:?}",
        started.elapsed()
    );
    // 未处理的 rejected promise 让 idle 报错，属预期之一
    let _ = idle;
    let s = store.lock().unwrap();
    assert_eq!(
        s.environment.get("failed").map(String::as_str),
        Some("1"),
        "取消必须以 err 形式通知回调"
    );
}
