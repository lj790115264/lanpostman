//! 发送命令（LP2-07）：start_run / cancel_run / get_run / 响应体存取。

use lanpostman_core::{
    error::{ErrorCode, IpcError},
    paths::app_data_dir,
    pipeline::{run_pipeline, RunInput, RunResult},
    vars::OverlayStore,
    workspace::envs,
};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::AppState;

/// 发送事件（技术文档 7.3 `run://event`）。
const EVENT_RUN_EVENT: &str = "run://event";
/// 发送结束事件（`run://done`）。
const EVENT_RUN_DONE: &str = "run://done";

/// 启动一次发送。立即返回运行 ID；结果通过 `run://done` 事件送达，
/// 进度通过 `run://event`。
#[tauri::command]
pub fn start_run(
    state: State<'_, AppState>,
    app: AppHandle,
    input: RunInput,
) -> Result<u64, IpcError> {
    let settings = lanpostman_core::settings::load_settings(&app_data_dir());
    let globals = envs::get_globals(&app_data_dir()).variables;
    let overlay: OverlayStore = state.overlay.lock()?.clone();
    let history_root = state.workspace.lock()?.root.clone();
    // 历史记录要用到的输入快照（input 即将 move 进管线）
    let history_input = lanpostman_core::pipeline::RunInput {
        request: input.request.clone(),
        request_path: input.request_path.clone(),
        environment: input.environment.clone(),
        workspace_root: input.workspace_root.clone(),
    };

    let token = tokio_util::sync::CancellationToken::new();
    let run_id = state.runs.lock()?.start(token.clone());

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    // 事件转发：run_pipeline 结束后 tx 被 drop，转发循环自然退出
    let app_for_events = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            let mut payload = match serde_json::to_value(&event) {
                Ok(v) => v,
                Err(_) => continue,
            };
            payload["runId"] = json!(run_id);
            let _ = app_for_events.emit(EVENT_RUN_EVENT, payload);
        }
    });

    let app_for_run = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = run_pipeline(input, settings.clone(), globals, overlay, token, tx).await;
        {
            let state = app_for_run.state::<AppState>();
            let mut runs = state.runs.lock().ok();
            if let Some(r) = runs.as_mut() {
                r.finish(run_id, outcome.result.clone(), outcome.body);
            }
        }
        // 历史记录（技术文档 6.11：无论成功失败都写入；响应体不入历史）
        if settings.history.enabled {
            if let Some(root) = history_root {
                let entry = lanpostman_core::history::HistoryEntry {
                    id: 0,
                    time: String::new(),
                    request_path: history_input
                        .request_path
                        .map(|p| p.to_string_lossy().to_string()),
                    request: history_input.request,
                    method: outcome.result.actual_request.method.clone(),
                    url: outcome.result.actual_request.url.clone(),
                    environment: history_input.environment,
                    response: outcome.result.response.as_ref().map(|r| {
                        lanpostman_core::history::HistoryResponse {
                            status: r.status,
                            total_ms: r.total_ms,
                            body_bytes: r.body_bytes,
                        }
                    }),
                    run_id,
                };
                if let Err(e) = lanpostman_core::history::record(&app_data_dir(), &root, entry) {
                    tracing::warn!(error = %e, "历史记录写入失败");
                }
            }
        }
        let _ = app_for_run.emit(
            EVENT_RUN_DONE,
            json!({ "runId": run_id, "result": outcome.result }),
        );
    });

    Ok(run_id)
}

/// 取消进行中的发送（技术文档 6.5）。
#[tauri::command]
pub fn cancel_run(state: State<'_, AppState>, run_id: u64) -> Result<(), IpcError> {
    state.runs.lock()?.cancel(run_id);
    Ok(())
}

/// 读取结果摘要（不含响应体）。
#[tauri::command]
pub fn get_run(state: State<'_, AppState>, run_id: u64) -> Result<Option<RunResult>, IpcError> {
    Ok(state.runs.lock()?.get_result(run_id))
}

/// 读取响应体的原始字节（解压后）。没有结果或响应体为空时返回空。
#[tauri::command]
pub fn get_response_body(state: State<'_, AppState>, run_id: u64) -> Result<Vec<u8>, IpcError> {
    Ok(state.runs.lock()?.get_body(run_id).unwrap_or_default())
}

/// 把响应体保存到文件（技术文档 7.2 `save_response_body`）。
#[tauri::command]
pub fn save_response_body(
    state: State<'_, AppState>,
    run_id: u64,
    path: String,
) -> Result<(), IpcError> {
    let body = state
        .runs
        .lock()?
        .get_body(run_id)
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "没有可保存的响应体"))?;
    std::fs::write(&path, body).map_err(IpcError::from)?;
    Ok(())
}
