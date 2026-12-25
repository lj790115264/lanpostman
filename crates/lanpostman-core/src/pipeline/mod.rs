//! 执行管线（LP2-07，技术文档 6.5）。
//!
//! v0 执行阶段 1、3、4、5（准备、解析、构造、发送）；脚本、提取、
//! 断言在 P4 接入。运行期间通过事件通道报告进度。

pub mod context;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::auth::{auth_injection, effective_auth, effective_headers, Layer};
use crate::http::build::build_request;
use crate::http::client::{build_client, EffectiveNetwork};
use crate::http::send::{send, SendKind};
use crate::model::{Auth, KeyValueRow, RequestDoc};
use crate::settings::Settings;
use crate::vars::{OverlayStore, ResolveContext, ResolveIssue, ResolveSession};
use context::{collect_ancestors, AncestorMeta};

/// 一次发送的输入（技术文档 6.5）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInput {
    /// 请求模型（未保存的请求也可以发送）。
    pub request: RequestDoc,
    /// 请求文件路径；未保存的请求为空。
    pub request_path: Option<PathBuf>,
    /// 选中的环境名。
    pub environment: Option<String>,
    /// 工作区根目录（未打开工作区时为空）。
    pub workspace_root: Option<PathBuf>,
}

/// 管线事件（技术文档 7.3 `run://event` 的载荷）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RunEvent {
    Progress {
        received_bytes: u64,
    },
    /// 控制台条目（LP4-09）：脚本执行期间实时流出。
    Console {
        level: String,
        text: String,
        at_ms: u64,
    },
}

/// 发送的最终形态（不含响应体；响应体在应用壳的运行注册表里）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub outcome: Outcome,
    pub error: Option<String>,
    pub actual_request: ActualRequest,
    pub response: Option<ResponseSummary>,
    pub issues: Vec<ResolveIssue>,
    pub console: Vec<ConsoleEntry>,
    pub extracts: Vec<ExtractOutcome>,
    pub assertions: Vec<AssertOutcome>,
    /// 脚本写入的变量（LP4-09 展示用；技术文档 6.2 脚本写不进文件）。
    pub var_writes: Vec<VarWrite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Ok,
    SendError,
    Cancelled,
    /// 脚本报错（P4 接入；v0 不产生）。
    ScriptError,
}

/// 实际发出的请求（S5 视图）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActualRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body_kind: String,
    pub body_preview: Option<String>,
}

/// 响应摘要（不含响应体字节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseSummary {
    pub status: u16,
    pub reason: String,
    pub http_version: String,
    pub headers: Vec<(String, String)>,
    pub redirect_hops: Vec<crate::http::client::RedirectHop>,
    pub first_byte_ms: u64,
    pub total_ms: u64,
    pub header_bytes: usize,
    pub body_bytes: usize,
    pub body_truncated: bool,
    pub content_type: Option<String>,
    pub is_binary: bool,
}

/// 脚本控制台条目（v0 恒为空，结构先行稳定）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    pub at_ms: u64,
}

/// 提取规则结果（P4 接入；结构先行稳定）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractOutcome {
    pub variable: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 断言结果（P4 接入；结构先行稳定）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssertOutcome {
    pub name: Option<String>,
    pub ok: bool,
    pub actual: Option<String>,
    pub message: Option<String>,
}

/// 脚本写入的变量（LP4-09）。value 为 None 表示脚本删除了该变量。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarWrite {
    /// `environment` | `collection` | `global`。
    pub scope: String,
    pub key: String,
    pub value: Option<String>,
}

/// 管线的完整输出：结果摘要 + 响应体字节（分开存放，技术文档 6.5）。
#[derive(Debug)]
pub struct RunOutcome {
    pub result: RunResult,
    /// 解压后的响应体字节；没有响应或二进制截断时仍含已读字节。
    pub body: Option<Vec<u8>>,
}

/// 事件通道：应用壳把事件转成 `run://event`。
pub type EventSender = tokio::sync::mpsc::UnboundedSender<RunEvent>;

/// 执行管线 v0（技术文档 6.5 阶段 1、3、4、5）。
pub async fn run_pipeline(
    input: RunInput,
    settings: Settings,
    globals: BTreeMap<String, String>,
    overlay: OverlayStore,
    cancel: CancellationToken,
    events: EventSender,
) -> RunOutcome {
    let started = Instant::now();
    let mut console: Vec<ConsoleEntry> = Vec::new();

    // 阶段 1：准备——祖先链、环境、集合变量、覆盖层
    let ancestors: Vec<AncestorMeta> = match (&input.request_path, &input.workspace_root) {
        (Some(path), Some(root)) => collect_ancestors(root, path),
        _ => Vec::new(),
    };
    let collection_vars = ancestors
        .first()
        .map(|a| a.variables.clone())
        .unwrap_or_default();
    let env_vars: BTreeMap<String, String> = match (&input.environment, &input.workspace_root) {
        (Some(name), Some(root)) => match crate::workspace::envs::read_environment(root, name) {
            Ok(doc) => doc.variables,
            Err(e) => {
                return failed_outcome(
                    format!("读取环境失败：{e}"),
                    &mut console,
                    started,
                    Vec::new(),
                )
            }
        },
        _ => BTreeMap::new(),
    };

    // 保存原始请求的提取/断言规则（input 在阶段 2 被部分消耗）
    let extract_rules = input.request.extract.clone();
    let assert_rules = input.request.assert.clone();

    // 阶段 2：脚本执行（LP4-06，技术文档 6.5）
    // Pre-request 脚本修改变量（经覆盖层）并可能修改请求，
    // 这些变更影响阶段 3 的解析和阶段 4 的构造。
    let mut overlay = overlay;
    let mut console: Vec<ConsoleEntry> = Vec::new();
    let mut script_issues: Vec<ResolveIssue> = Vec::new();
    let mut script_error: Option<String> = None;
    // 脚本写入的变量（LP4-09）：函数级声明，构造/发送阶段的失败也要带上
    let mut var_writes: Vec<VarWrite> = Vec::new();
    if let Some(source) = &input.request.pre_request {
        if !source.trim().is_empty() {
            // 构造脚本可见的合并变量视图
            let script_env = {
                let mut m = env_vars.clone();
                if let Some(env_name) = &input.environment {
                    if let Some(bucket) = overlay.environment.get(env_name) {
                        for (k, v) in bucket {
                            m.insert(k.clone(), v.clone());
                        }
                    }
                }
                m
            };
            let script_globals = {
                let mut m = globals.clone();
                for (k, v) in &overlay.global {
                    m.insert(k.clone(), v.clone());
                }
                m
            };
            let script_coll = collection_vars.clone();

            // 控制台实时通道（LP4-09）：引擎每产出一条即经事件通道流出；
            // spawn_blocking 返回后关闭发送端，转发循环排空退出
            let (console_tx, mut console_rx) =
                tokio::sync::mpsc::unbounded_channel::<crate::script::engine::ConsoleEntry>();
            let events_for_console = events.clone();
            let forwarder = tokio::spawn(async move {
                while let Some(entry) = console_rx.recv().await {
                    let _ = events_for_console.send(RunEvent::Console {
                        level: entry.level,
                        text: entry.text,
                        at_ms: entry.at_ms,
                    });
                }
            });

            let script_input = crate::script::engine::ScriptInput {
                source: source.clone(),
                console_tx: Some(console_tx),
                environment: script_env,
                globals: script_globals,
                collection_variables: script_coll,
                request_name: input
                    .request_path
                    .as_ref()
                    .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                    .unwrap_or_else(|| "未命名请求".to_string()),
                request: crate::script::engine::RequestSnapshot {
                    method: input.request.method.clone(),
                    url: input.request.url.clone(),
                    headers: input
                        .request
                        .headers
                        .iter()
                        .filter(|h| !h.disabled)
                        .map(|h| (h.key.clone(), h.value.clone()))
                        .collect(),
                    query: input
                        .request
                        .query
                        .iter()
                        .filter(|q| !q.disabled)
                        .map(|q| (q.key.clone(), q.value.clone()))
                        .collect(),
                },
                timeout_ms: settings.script.script_timeout_ms,
                memory_mb: settings.script.script_memory_mb,
                cancel: cancel.clone(),
            };

            // 阻塞调用：engine::run 自建 current_thread 运行时
            let script_result =
                tokio::task::spawn_blocking(move || crate::script::engine::run(script_input))
                    .await
                    .unwrap_or_else(|e| crate::script::engine::ScriptOutput {
                        error: Some(crate::script::engine::ScriptError {
                            message: format!("脚本线程失败：{e}"),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });

            // 引擎已返回：所有发送端随 Inner 一起销毁，转发任务排空退出
            let _ = forwarder.await;
            console.extend(script_result.console.iter().map(|c| ConsoleEntry {
                level: c.level.clone(),
                text: c.text.clone(),
                at_ms: c.at_ms,
            }));

            // 脚本报错：中止发送（没有签名/时间戳的请求只会得到误判的错误）
            if let Some(err) = &script_result.error {
                script_error = Some(err.message.clone());
            }
            if script_result.stop == Some(crate::script::engine::StopReason::Cancelled) {
                script_error = Some("脚本已取消".to_string());
            }

            // 变量写入清单（LP4-09 展示用；与下面的覆盖层合并一一对应）
            for (k, v) in &script_result.environment.set {
                var_writes.push(VarWrite {
                    scope: "environment".to_string(),
                    key: k.clone(),
                    value: Some(v.clone()),
                });
            }
            for k in &script_result.environment.unset {
                var_writes.push(VarWrite {
                    scope: "environment".to_string(),
                    key: k.clone(),
                    value: None,
                });
            }
            for (k, v) in &script_result.globals.set {
                var_writes.push(VarWrite {
                    scope: "global".to_string(),
                    key: k.clone(),
                    value: Some(v.clone()),
                });
            }
            for k in &script_result.globals.unset {
                var_writes.push(VarWrite {
                    scope: "global".to_string(),
                    key: k.clone(),
                    value: None,
                });
            }
            for (k, v) in &script_result.collection.set {
                var_writes.push(VarWrite {
                    scope: "collection".to_string(),
                    key: k.clone(),
                    value: Some(v.clone()),
                });
            }
            for k in &script_result.collection.unset {
                var_writes.push(VarWrite {
                    scope: "collection".to_string(),
                    key: k.clone(),
                    value: None,
                });
            }

            // 变量变更并入覆盖层（技术文档 6.2：脚本写不进文件）
            for (k, v) in &script_result.environment.set {
                if let Some(env_name) = &input.environment {
                    overlay.set(crate::vars::OverlayScope::Environment, Some(env_name), k, v);
                }
            }
            for key in &script_result.environment.unset {
                if let Some(env_name) = &input.environment {
                    overlay.unset(crate::vars::OverlayScope::Environment, Some(env_name), key);
                }
            }
            for (k, v) in &script_result.globals.set {
                overlay.set(crate::vars::OverlayScope::Global, None, k, v);
            }
            for key in &script_result.globals.unset {
                overlay.unset(crate::vars::OverlayScope::Global, None, key);
            }
            for (k, v) in &script_result.collection.set {
                overlay.set(crate::vars::OverlayScope::Collection, None, k, v);
            }
            for key in &script_result.collection.unset {
                overlay.unset(crate::vars::OverlayScope::Collection, None, key);
            }

            // 脚本对请求的修改（阶段 3 解析后由管线阶段 4 合并）
            script_issues.extend(script_result.request_changes.headers_upserts.iter().map(
                |(k, v)| ResolveIssue {
                    kind: crate::vars::ResolveIssueKind::UndefinedVariable, // 占位
                    name: format!("header:{k}={v}"),
                },
            ));

            if script_error.is_some() {
                // 脚本报错：中止发送
                let error_text = script_error.unwrap_or_default();
                return RunOutcome {
                    result: RunResult {
                        outcome: Outcome::ScriptError,
                        error: Some(error_text),
                        actual_request: ActualRequest {
                            method: String::new(),
                            url: String::new(),
                            headers: Vec::new(),
                            body_kind: "none".to_string(),
                            body_preview: None,
                        },
                        response: None,
                        issues: script_issues,
                        console,
                        extracts: Vec::new(),
                        assertions: Vec::new(),
                        var_writes,
                    },
                    body: None,
                };
            }
        }
    }

    // 阶段 3：变量解析（技术文档 6.2）
    let ctx = ResolveContext {
        environment_name: input.environment.as_deref(),
        environment_vars: &env_vars,
        collection_vars: &collection_vars,
        global_vars: &globals,
        overlay: &overlay,
    };
    let mut session = ResolveSession::new(ctx);
    let mut request = input.request.clone();

    request.url = session.resolve(&request.url);
    for row in &mut request.query {
        if !row.disabled {
            row.key = session.resolve(&row.key);
            row.value = session.resolve(&row.value);
        }
    }
    for row in &mut request.headers {
        if !row.disabled {
            row.key = session.resolve(&row.key);
            row.value = session.resolve(&row.value);
        }
    }
    if let Some(auth) = &mut request.auth {
        resolve_auth_fields(auth, &mut session);
    }
    if let Some(body) = &mut request.body {
        if let Some(raw) = &mut body.raw {
            raw.text = session.resolve(&raw.text);
        }
        for row in body.urlencoded.iter_mut().flatten() {
            if !row.disabled {
                row.key = session.resolve(&row.key);
                row.value = session.resolve(&row.value);
            }
        }
        for row in body.form_data.iter_mut().flatten() {
            if !row.disabled {
                row.key = session.resolve(&row.key);
                if let Some(v) = &mut row.value {
                    *v = session.resolve(v);
                }
                if let Some(src) = &mut row.src {
                    *src = session.resolve(src);
                }
            }
        }
    }

    // 有效认证与请求头（祖先链 + 已解析的请求，技术文档 6.3）
    let request_header_rows: Vec<KeyValueRow> = request
        .headers
        .iter()
        .map(|h| KeyValueRow {
            key: h.key.clone(),
            value: h.value.clone(),
            disabled: h.disabled,
            description: None,
        })
        .collect();
    // 祖先请求头与祖先认证的凭据同样要过变量解析（技术文档 6.2），
    // 与请求本身共用同一个会话（问题列表集中）
    let resolved_ancestor_headers: Vec<Vec<KeyValueRow>> = ancestors
        .iter()
        .map(|a| {
            a.headers
                .iter()
                .map(|h| KeyValueRow {
                    key: session.resolve(&h.key),
                    value: session.resolve(&h.value),
                    disabled: h.disabled,
                    description: h.description.clone(),
                })
                .collect()
        })
        .collect();
    let layers: Vec<Layer> = ancestors
        .iter()
        .enumerate()
        .map(|(i, a)| Layer {
            auth: a.auth.as_ref(),
            headers: &resolved_ancestor_headers[i],
        })
        .collect();
    let (effective, auth_issues) = resolve_owned_auth(
        effective_auth(request.auth.as_ref(), &layers),
        &env_vars,
        &collection_vars,
        &globals,
        &overlay,
        input.environment.as_deref(),
    );
    let injection = auth_injection(&effective);
    let header_rows = effective_headers(&request_header_rows, &layers);
    let mut issues = session.take_issues();
    issues.extend(auth_issues);

    // 阶段 4：构造
    let request_dir = input
        .request_path
        .as_ref()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let built = match build_request(&request, &header_rows, &injection, request_dir.as_deref()) {
        Ok(b) => b,
        Err(e) => return failed_outcome(format!("{e}"), &mut console, started, var_writes.clone()),
    };
    let actual = ActualRequest {
        method: built.method.as_str().to_string(),
        url: built.url.clone(),
        headers: built.headers.clone(),
        body_kind: built.body_kind.to_string(),
        body_preview: built.body_preview.clone(),
    };

    // 阶段 5：发送
    let net = EffectiveNetwork::from(&settings.network, request.settings.as_ref());
    let client = match build_client(&net) {
        Ok(c) => c,
        Err(e) => return failed_outcome(format!("{e}"), &mut console, started, var_writes),
    };
    let max_body = settings.network.max_response_bytes;
    let events2 = events.clone();
    let outcome = send(built, client, max_body, cancel, &|received| {
        let _ = events2.send(RunEvent::Progress {
            received_bytes: received,
        });
    })
    .await;

    match outcome.kind {
        SendKind::Cancelled => RunOutcome {
            result: RunResult {
                outcome: Outcome::Cancelled,
                error: Some("已取消".to_string()),
                actual_request: actual,
                response: None,
                issues,
                console,
                extracts: Vec::new(),
                assertions: Vec::new(),
                var_writes,
            },
            body: None,
        },
        SendKind::Failed { timed_out, message } => {
            let text = if timed_out {
                format!("请求超时：{message}")
            } else {
                message
            };
            RunOutcome {
                result: RunResult {
                    outcome: Outcome::SendError,
                    error: Some(text),
                    actual_request: actual,
                    response: None,
                    issues,
                    console,
                    extracts: Vec::new(),
                    assertions: Vec::new(),
                    var_writes,
                },
                body: None,
            }
        }
        SendKind::Ok => {
            let data = outcome.response.expect("Ok 必有响应");
            let body = data.body.clone();

            // 阶段 6：提取规则（LP4-08，技术文档 6.7）
            let extracts: Vec<ExtractOutcome> = {
                let body_json: Option<serde_json::Value> = if data.is_binary {
                    None
                } else {
                    data.text
                        .as_deref()
                        .and_then(|t| serde_json::from_str(t).ok())
                };
                let results = crate::rules::run_extract(&extract_rules, body_json.as_ref());
                results
                    .into_iter()
                    .map(|(outcome, (scope, key, value))| {
                        // 提取成功的值写入覆盖层（技术文档 6.7）
                        if outcome.ok {
                            // overlay 已在上面 stage 2 被更新，这里追加提取结果
                            // scope 映射
                            match scope {
                                crate::model::ExtractScope::Environment => {
                                    if let Some(env_name) = &input.environment {
                                        overlay.set(
                                            crate::vars::OverlayScope::Environment,
                                            Some(env_name),
                                            &key,
                                            &value,
                                        );
                                    }
                                }
                                crate::model::ExtractScope::Collection => {
                                    overlay.set(
                                        crate::vars::OverlayScope::Collection,
                                        None,
                                        &key,
                                        &value,
                                    );
                                }
                                crate::model::ExtractScope::Global => {
                                    overlay.set(
                                        crate::vars::OverlayScope::Global,
                                        None,
                                        &key,
                                        &value,
                                    );
                                }
                            }
                        }
                        ExtractOutcome {
                            variable: outcome.variable,
                            ok: outcome.ok,
                            error: outcome.error,
                        }
                    })
                    .collect()
            };

            // 阶段 7：断言规则（LP4-08，技术文档 6.7）
            let body_json: Option<serde_json::Value> = if data.is_binary {
                None
            } else {
                data.text
                    .as_deref()
                    .and_then(|t| serde_json::from_str(t).ok())
            };
            let assert_ctx = crate::rules::AssertContext {
                status: data.status,
                headers: &data.headers,
                body_json: body_json.as_ref(),
                body_text: data.text.as_deref(),
                time_ms: data.total_ms,
            };
            let assertions: Vec<AssertOutcome> =
                crate::rules::run_assert(&assert_rules, &assert_ctx)
                    .into_iter()
                    .map(|r| AssertOutcome {
                        name: r.name,
                        ok: r.ok,
                        actual: r.actual,
                        message: r.message,
                    })
                    .collect();

            let summary = ResponseSummary {
                status: data.status,
                reason: data.reason,
                http_version: data.http_version,
                headers: data.headers,
                redirect_hops: data.redirect_hops,
                first_byte_ms: data.first_byte_ms,
                total_ms: data.total_ms,
                header_bytes: data.header_bytes,
                body_bytes: data.body_bytes,
                body_truncated: data.body_truncated,
                content_type: data.content_type,
                is_binary: data.is_binary,
            };
            RunOutcome {
                result: RunResult {
                    outcome: Outcome::Ok,
                    error: None,
                    actual_request: actual,
                    response: Some(summary),
                    issues,
                    console,
                    extracts,
                    assertions,
                    var_writes,
                },
                body: Some(body),
            }
        }
    }
}

/// 空响应的失败结果（准备/构造阶段失败）。var_writes 由调用方提供：
/// 脚本阶段之后的失败也应带上脚本已写入的变量。
fn failed_outcome(
    message: String,
    console: &mut Vec<ConsoleEntry>,
    started: Instant,
    var_writes: Vec<VarWrite>,
) -> RunOutcome {
    console.push(ConsoleEntry {
        level: "error".to_string(),
        text: message.clone(),
        at_ms: started.elapsed().as_millis() as u64,
    });
    RunOutcome {
        result: RunResult {
            outcome: Outcome::SendError,
            error: Some(message),
            actual_request: ActualRequest {
                method: String::new(),
                url: String::new(),
                headers: Vec::new(),
                body_kind: "none".to_string(),
                body_preview: None,
            },
            response: None,
            issues: Vec::new(),
            console: std::mem::take(console),
            extracts: Vec::new(),
            assertions: Vec::new(),
            var_writes,
        },
        body: None,
    }
}

/// 解析请求自身认证的凭据字段（技术文档 6.2）。
fn resolve_auth_fields(auth: &mut Auth, session: &mut ResolveSession) {
    if let Some(b) = &mut auth.basic {
        b.username = session.resolve(&b.username);
        b.password = session.resolve(&b.password);
    }
    if let Some(b) = &mut auth.bearer {
        b.token = session.resolve(&b.token);
    }
    if let Some(a) = &mut auth.apikey {
        a.key = session.resolve(&a.key);
        a.value = session.resolve(&a.value);
    }
}

/// 解析祖先认证（owned 拷贝）的凭据字段，返回认证与解析问题。
fn resolve_owned_auth(
    mut auth: Auth,
    env_vars: &BTreeMap<String, String>,
    collection_vars: &BTreeMap<String, String>,
    globals: &BTreeMap<String, String>,
    overlay: &OverlayStore,
    env_name: Option<&str>,
) -> (Auth, Vec<ResolveIssue>) {
    let ctx = ResolveContext {
        environment_name: env_name,
        environment_vars: env_vars,
        collection_vars,
        global_vars: globals,
        overlay,
    };
    let mut session = ResolveSession::new(ctx);
    resolve_auth_fields(&mut auth, &mut session);
    (auth, session.take_issues())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::Duration;

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn settings() -> Settings {
        Settings::default()
    }

    fn empty_map() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    async fn run(input: RunInput, cancel: CancellationToken) -> RunOutcome {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_pipeline(
            input,
            settings(),
            empty_map(),
            OverlayStore::default(),
            cancel,
            tx,
        )
        .await;
        while rx.try_recv().is_ok() {}
        outcome
    }

    #[tokio::test]
    async fn full_run_resolves_variables_and_captures_response() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/users"))
            .respond_with(
                ResponseTemplate::new(201)
                    .append_header("X-Id", "42")
                    .set_body_string("{\"id\":42}"),
            )
            .mount(&server)
            .await;

        let mut settings = settings();
        settings.network.timeout = 5000;

        // 环境变量从工作区的环境文件读取，写进临时工作区
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("environments")).unwrap();
        fs::write(
            root.join("environments/dev.yaml"),
            format!(
                "type: environment\nversion: 1\nvariables:\n  baseUrl: {}\n",
                server.uri()
            ),
        )
        .unwrap();

        let input = RunInput {
            request: RequestDoc {
                method: "POST".into(),
                url: "{{baseUrl}}/users".into(),
                body: Some(crate::model::Body::raw(
                    crate::model::RawLanguage::Json,
                    "{\"name\":\"{{name}}\"}",
                )),
                ..Default::default()
            },
            request_path: None,
            environment: Some("dev".into()),
            workspace_root: Some(root.to_path_buf()),
        };
        let out = run(input, CancellationToken::new()).await;
        let result = &out.result;
        assert!(matches!(result.outcome, Outcome::Ok), "{:?}", result.error);
        // 变量解析进了 URL；未定义变量保留并记录问题
        assert!(result.actual_request.url.ends_with("/users"));
        assert!(result.issues.iter().any(|i| i.kind
            == crate::vars::ResolveIssueKind::UndefinedVariable
            && i.name == "name"));
        let resp = result.response.as_ref().expect("有响应");
        assert_eq!(resp.status, 201);
        assert_eq!(resp.body_bytes, 9);
        assert!(resp.headers.iter().any(|(k, v)| k == "x-id" && v == "42"));
        assert_eq!(out.body.as_deref(), Some(b"{\"id\":42}".as_slice()));
    }

    // ---------- LP4-09：控制台实时事件 + 变量写入清单 ----------

    #[tokio::test]
    async fn script_console_streams_and_var_writes_collected() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("environments")).unwrap();
        fs::write(
            root.join("environments/dev.yaml"),
            "type: environment\nversion: 1\nvariables:\n  gone: old\n",
        )
        .unwrap();

        let input = RunInput {
            request: RequestDoc {
                method: "GET".into(),
                url: format!("{}/x", server.uri()),
                pre_request: Some(
                    "console.log('hello'); console.error('oops'); \
                     pm.environment.set('token', 't1'); pm.environment.unset('gone'); \
                     pm.globals.set('g', 'g1');"
                        .into(),
                ),
                ..Default::default()
            },
            request_path: None,
            environment: Some("dev".into()),
            workspace_root: Some(root.to_path_buf()),
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_pipeline(
            input,
            settings(),
            empty_map(),
            OverlayStore::default(),
            CancellationToken::new(),
            tx,
        )
        .await;
        let mut console_events: Vec<(String, String)> = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let RunEvent::Console { level, text, .. } = ev {
                console_events.push((level, text));
            }
        }

        assert!(
            matches!(outcome.result.outcome, Outcome::Ok),
            "{:?}",
            outcome.result.error
        );
        // 事件通道里有实时控制台条目（LP4-09 验收：控制台输出实时到达）
        assert!(
            console_events.contains(&("log".into(), "hello".to_string())),
            "{:?}",
            console_events
        );
        assert!(console_events.contains(&("error".into(), "oops".to_string())));
        // 最终结果的控制台字段也是全量
        assert_eq!(outcome.result.console.len(), 2);
        // 变量写入清单：set 与 unset 都在（value 为 None 表示删除）
        let vw = &outcome.result.var_writes;
        assert!(vw.iter().any(|w| w.scope == "environment"
            && w.key == "token"
            && w.value.as_deref() == Some("t1")));
        assert!(vw
            .iter()
            .any(|w| w.scope == "environment" && w.key == "gone" && w.value.is_none()));
        assert!(vw
            .iter()
            .any(|w| w.scope == "global" && w.key == "g" && w.value.as_deref() == Some("g1")));
    }

    #[tokio::test]
    async fn ancestor_auth_and_variables_apply() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(&server)
            .await;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("c/f")).unwrap();
        fs::write(
            root.join("c/_collection.yaml"),
            format!(
                "type: collection\nversion: 1\nvariables:\n  base: {}\nauth:\n  type: bearer\n  bearer:\n    token: coll-token\n",
                server.uri()
            ),
        )
        .unwrap();
        fs::write(
            root.join("c/f/_folder.yaml"),
            "type: folder\nversion: 1\nheaders:\n  - key: X-Folder\n    value: '1'\n",
        )
        .unwrap();
        let request_path = root.join("c/f/r.yaml");
        fs::write(
            &request_path,
            "type: request\nversion: 1\nurl: '{{base}}/x'\n",
        )
        .unwrap();

        let input = RunInput {
            request: RequestDoc {
                method: "GET".into(),
                url: "{{base}}/x".into(),
                ..Default::default()
            },
            request_path: Some(request_path),
            environment: None,
            workspace_root: Some(root.to_path_buf()),
        };
        let out = run(input, CancellationToken::new()).await;
        let result = &out.result;
        assert!(matches!(result.outcome, Outcome::Ok), "{:?}", result.error);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        // 集合认证继承 + 文件夹请求头合并进实际请求
        assert!(result
            .actual_request
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer coll-token"));
        assert!(result
            .actual_request
            .headers
            .iter()
            .any(|(k, v)| k == "X-Folder" && v == "1"));
    }

    #[tokio::test]
    async fn missing_environment_is_send_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let input = RunInput {
            request: RequestDoc {
                url: "https://x.io".into(),
                ..Default::default()
            },
            request_path: None,
            environment: Some("nope".into()),
            workspace_root: Some(root.to_path_buf()),
        };
        let out = run(input, CancellationToken::new()).await;
        assert!(matches!(out.result.outcome, Outcome::SendError));
        assert!(out.result.error.as_deref().unwrap().contains("环境"));
    }

    #[tokio::test]
    async fn cancel_before_send_is_cancelled() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("slow")
                    .set_delay(Duration::from_millis(600)),
            )
            .mount(&server)
            .await;

        let token = CancellationToken::new();
        let t = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            t.cancel();
        });
        let input = RunInput {
            request: RequestDoc {
                url: server.uri(),
                ..Default::default()
            },
            request_path: None,
            environment: None,
            workspace_root: None,
        };
        let out = run(input, token).await;
        assert!(matches!(out.result.outcome, Outcome::Cancelled));
        assert!(out.result.response.is_none());
    }

    #[tokio::test]
    async fn timeout_becomes_send_error_with_timeout_text() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("slow")
                    .set_delay(Duration::from_millis(700)),
            )
            .mount(&server)
            .await;

        let mut settings = settings();
        settings.network.timeout = 120;
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let out = run_pipeline(
            RunInput {
                request: RequestDoc {
                    url: server.uri(),
                    ..Default::default()
                },
                request_path: None,
                environment: None,
                workspace_root: None,
            },
            settings,
            empty_map(),
            OverlayStore::default(),
            CancellationToken::new(),
            tx,
        )
        .await;
        assert!(matches!(out.result.outcome, Outcome::SendError));
        assert!(out.result.error.as_deref().unwrap().contains("超时"));
    }

    #[tokio::test]
    async fn invalid_url_fails_before_sending() {
        let input = RunInput {
            request: RequestDoc {
                url: "not a url".into(),
                ..Default::default()
            },
            request_path: None,
            environment: None,
            workspace_root: None,
        };
        let out = run(input, CancellationToken::new()).await;
        assert!(matches!(out.result.outcome, Outcome::SendError));
        assert!(out.result.response.is_none());
    }
}
