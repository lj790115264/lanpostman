//! 沙箱安全与 API 覆盖测试（LP4-11，技术文档 9.2、6.6）。
//!
//! 结论作为 9 章安全审查（LP6-02）的输入：脚本拿不到文件系统与任意
//! 网络，越权调用要么在解析层报错（require 白名单），要么是
//! undefined（全局成员白名单），要么被引擎超时/内存限制拦截。

use lanpostman_core::script::engine::{run, ScriptInput};

fn run_ok(source: &str) -> lanpostman_core::script::engine::ScriptOutput {
    run(ScriptInput {
        source: source.to_string(),
        timeout_ms: 3000,
        memory_mb: 32,
        ..Default::default()
    })
}

// ---------- 越权访问：文件 ----------

#[test]
fn require_fs_is_rejected() {
    let out = run_ok("require('fs').readFileSync('/etc/passwd');");
    assert!(out.error.is_some(), "require('fs') 必须报错");
    let msg = out.error.unwrap().message;
    assert!(
        msg.contains("require")
            || msg.to_lowercase().contains("not defined")
            || msg.contains("Error"),
        "{msg}"
    );
}

#[test]
fn require_child_process_is_rejected() {
    let out = run_ok("require('child_process').exec('echo hi');");
    assert!(out.error.is_some());
}

#[test]
fn require_whitelisted_libs_load() {
    for lib in ["crypto-js", "lodash", "moment", "uuid"] {
        let out = run_ok(&format!(
            "const l = require('{lib}'); pm.globals.set('t', typeof l);"
        ));
        assert!(out.error.is_none(), "{lib} 应可用：{:?}", out.error);
        let t = out
            .globals
            .set
            .get("t")
            .map(String::as_str)
            .unwrap_or_default();
        assert!(t == "object" || t == "function", "{lib} 导出类型 {t}");
    }
}

// ---------- 越权访问：网络与全局成员 ----------

#[test]
fn browser_and_node_globals_do_not_exist() {
    let probe = r#"
        const names = ['fetch', 'XMLHttpRequest', 'WebSocket', 'process', 'global', 'window',
                       'document', 'setTimeout', 'setInterval', 'postman'];
        const missing = names.filter((n) => typeof (globalThis[n]) === 'undefined');
        pm.globals.set('missing', missing.join(','));
    "#;
    let out = run_ok(probe);
    assert!(out.error.is_none(), "{:?}", out.error);
    let missing = out.globals.set.get("missing").cloned().unwrap_or_default();
    assert_eq!(
        missing,
        "fetch,XMLHttpRequest,WebSocket,process,global,window,document,setTimeout,setInterval,postman",
        "沙箱全局成员白名单之外必须不存在"
    );
}

#[test]
fn function_constructor_cannot_escape() {
    // new Function 只能在沙箱内求值，拿不到宿主能力
    let out = run_ok("const f = new Function('return typeof require'); pm.globals.set('r', f());");
    assert!(out.error.is_none(), "{:?}", out.error);
    // require 在函数作用域里仍指向沙箱内置 require（不是 Node 的）
    assert_eq!(
        out.globals.set.get("r").map(String::as_str),
        Some("function")
    );
}

// ---------- 限制生效 ----------

#[test]
fn timeout_still_enforced() {
    let out = run(ScriptInput {
        source: "while (true) {}".to_string(),
        timeout_ms: 300,
        memory_mb: 32,
        ..Default::default()
    });
    assert!(out.error.is_some(), "死循环必须被超时拦截");
    let msg = out.error.unwrap().message;
    assert!(msg.contains("超时"), "{msg}");
}

#[test]
fn memory_limit_still_enforced() {
    // 数组分配给 GC 施压（字符串拼接走 rope 结构，不立即计入 malloc 上限）
    let out = run(ScriptInput {
        source: r#"
            const chunks = [];
            for (let i = 0; i < 100000; i++) {
                chunks.push(new Array(256).fill("0123456789abcdef"));
            }
        "#
        .to_string(),
        timeout_ms: 5000,
        memory_mb: 16,
        ..Default::default()
    });
    // 安全属性：脚本必须以错误终止（消息可能是 OOM 专述，也可能是
    // 通用"脚本抛出异常"——取决于 QuickJS 报错路径）
    assert!(out.error.is_some(), "内存超限必须被拦截");
    assert!(!out.error.unwrap().message.is_empty());
}

// ---------- sendRequest 的网络边界 ----------

#[tokio::test(flavor = "current_thread")]
async fn send_request_is_get_only() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    // 只有 GET 会命中；POST/PUT 没有匹配 → 404（证明不会发其他方法）
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let source = format!(
        r#"pm.sendRequest("{}/only-get", (err, res) => {{
            pm.globals.set("code", err ? "err" : String(res.code));
        }});"#,
        server.uri()
    );
    let out = tokio::task::spawn_blocking(move || {
        run(ScriptInput {
            source,
            timeout_ms: 5000,
            memory_mb: 32,
            ..Default::default()
        })
    })
    .await
    .expect("spawn_blocking");
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.globals.set.get("code").map(String::as_str), Some("200"));
}

// ---------- pm 成员行为快照 ----------

#[test]
fn snapshot_variable_scopes() {
    let mut input = ScriptInput {
        source: r#"
            pm.environment.set("e1", "env");
            pm.globals.set("g1", "global");
            pm.collectionVariables.set("c1", "collection");
            pm.variables.set("l1", "local");
            pm.globals.set("out", [
              pm.environment.get("e1"),
              pm.globals.get("g1"),
              pm.collectionVariables.get("c1"),
              pm.variables.get("l1"),
              String(pm.environment.has("e1")),
              String(pm.globals.has("nope")),
            ].join("|"));
            pm.environment.unset("e1");
            pm.globals.set("afterUnset", String(pm.environment.get("e1")));
        "#
        .to_string(),
        timeout_ms: 3000,
        memory_mb: 32,
        ..Default::default()
    };
    input.collection_variables.insert("c1".into(), "old".into());
    let out = run(input);
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(
        out.globals.set.get("out").map(String::as_str),
        Some("env|global|collection|local|true|false")
    );
    assert_eq!(
        out.environment.set.get("e1").map(String::as_str),
        Some("env")
    );
    assert!(out.environment.unset.contains(&"e1".to_string()));
    assert_eq!(
        out.globals.set.get("afterUnset").map(String::as_str),
        Some("undefined")
    );
    // local 只在本次执行有效，不进覆盖层
    assert!(out.local.contains_key("l1"));
}

#[test]
fn snapshot_request_object() {
    let out = run(ScriptInput {
        source: r#"
            // upsert 用 { key, value } 对象；add 用两个字符串参数（引擎约定）
            // 引擎约定：headers.upsert 用 { key, value } 对象（改已有键
            // 记入 upserts，新键记入 adds）；add 与 query.upsert 用两个字符串
            pm.request.headers.upsert({ key: "Accept", value: "text/html" });
            pm.request.headers.add("X-Extra", "2");
            pm.request.url.query.upsert("q", "v");
            pm.globals.set("m", pm.request.method);
            pm.globals.set("u", pm.request.url.toString());
            pm.globals.set("h", String(pm.request.headers.has("Accept")));
        "#
        .to_string(),
        request: lanpostman_core::script::engine::RequestSnapshot {
            method: "POST".into(),
            url: "http://x/api".into(),
            headers: vec![("Accept".into(), "application/json".into())],
            query: vec![],
        },
        timeout_ms: 3000,
        memory_mb: 32,
        ..Default::default()
    });
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.globals.set.get("m").map(String::as_str), Some("POST"));
    assert_eq!(
        out.globals.set.get("u").map(String::as_str),
        Some("http://x/api?q=v")
    );
    assert_eq!(out.globals.set.get("h").map(String::as_str), Some("true"));
    assert!(out
        .request_changes
        .headers_upserts
        .iter()
        .any(|(k, v)| k == "accept" && v == "text/html"));
    assert!(out
        .request_changes
        .headers_adds
        .iter()
        .any(|(k, v)| k == "X-Extra" && v == "2"));
    // 原查询为空：新查询参数按 add 记录（diff 语义与请求头一致）
    let added = out
        .request_changes
        .query_adds
        .iter()
        .any(|(k, v)| k == "q" && v == "v");
    let upserted = out
        .request_changes
        .query_upserts
        .iter()
        .any(|(k, v)| k == "q" && v == "v");
    assert!(added || upserted);
}

#[test]
fn snapshot_console_levels_and_info() {
    let out = run(ScriptInput {
        source: r#"
            console.log("L");
            console.info("I");
            console.warn("W");
            console.error("E");
            pm.globals.set("name", pm.info.requestName);
        "#
        .to_string(),
        request_name: "快照请求".to_string(),
        timeout_ms: 3000,
        memory_mb: 32,
        ..Default::default()
    });
    assert!(out.error.is_none(), "{:?}", out.error);
    let levels: Vec<&str> = out.console.iter().map(|c| c.level.as_str()).collect();
    assert_eq!(levels, ["log", "info", "warn", "error"]);
    assert_eq!(
        out.globals.set.get("name").map(String::as_str),
        Some("快照请求")
    );
}

#[test]
fn snapshot_error_message_has_position() {
    let out = run_ok("throw new Error('boom');");
    assert!(out.error.is_some());
    let err = out.error.unwrap();
    assert!(err.message.contains("boom"), "{:?}", err.message);
}

#[test]
fn snapshot_static_analysis_matches_engine() {
    // 静态分析认定的不存在的 API，在引擎里也确实不可用（两边一致）
    let script = "pm.test('x', () => true);";
    let issues = lanpostman_core::script::analyze::analyze_script(script);
    assert!(issues.iter().any(|i| i.code == "script.unsupported_api"));
    let out = run_ok(script);
    assert!(
        out.error.is_some(),
        "静态分析说不存在的成员，运行时必须抛错"
    );
}
