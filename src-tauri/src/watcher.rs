//! 文件监听（LP3-03，技术文档 6.1）。
//!
//! notify 递归监听工作区；200 毫秒防抖批量；应用自己刚写过的路径
//! （core 的 recent_writes 注册表）被过滤；点路径被过滤；分类为
//! structure / content 后通过 `workspace://changed` 事件派发。
//! 监听出错时降级：日志提示 + 界面提供手动"重新扫描"。

use std::path::{Component, Path};
use std::sync::mpsc;
use std::time::Duration;

use notify::Watcher;
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::state::AppState;

pub const EVENT_WORKSPACE_CHANGED: &str = "workspace://changed";

/// 启动递归监听。返回的 watcher 必须保活（drop 即停止）。
pub fn start(
    app: &AppHandle,
    root: &Path,
) -> Result<notify::RecommendedWatcher, lanpostman_core::error::CoreError> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| lanpostman_core::error::CoreError::Io(std::io::Error::other(e.to_string())))?;
    watcher
        .watch(root, notify::RecursiveMode::Recursive)
        .map_err(|e| lanpostman_core::error::CoreError::Io(std::io::Error::other(e.to_string())))?;

    let app_for_thread = app.clone();
    std::thread::spawn(move || batch_loop(rx, app_for_thread));
    Ok(watcher)
}

fn batch_loop(rx: mpsc::Receiver<notify::Result<notify::Event>>, app: AppHandle) {
    let mut buffer: Vec<notify::Event> = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Ok(event)) => buffer.push(event),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "文件监听出错，界面可手动重新扫描");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !buffer.is_empty() {
                    flush(&mut buffer, &app);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// 防抖批次 → 分类 → 派发（技术文档 6.1 的事件表）。
fn flush(buffer: &mut Vec<notify::Event>, app: &AppHandle) {
    let mut structure = false;
    let mut content_paths: Vec<String> = Vec::new();

    for event in buffer.drain(..) {
        // 过滤：路径里有点开头组件（临时文件、.git 等）
        let visible: Vec<String> = event
            .paths
            .iter()
            .filter(|p| !has_dot_component(p))
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        // 过滤：应用自己刚写过的路径
        let visible: Vec<String> = visible
            .into_iter()
            .filter(|p| !lanpostman_core::workspace::documents::is_recent_write(Path::new(p)))
            .collect();
        if visible.is_empty() {
            continue;
        }

        match event.kind {
            notify::EventKind::Create(_) | notify::EventKind::Remove(_) => {
                structure = true;
                content_paths.extend(visible);
            }
            notify::EventKind::Modify(kind) => {
                // notify 9：重命名在 ModifyKind::Name 下
                if matches!(kind, notify::event::ModifyKind::Name(_)) {
                    structure = true;
                } else {
                    content_paths.extend(visible);
                }
            }
            _ => {}
        }
    }

    content_paths.dedup();
    if !structure && content_paths.is_empty() {
        return;
    }
    let kind = if structure { "structure" } else { "content" };
    let payload = json!({
        "kind": kind,
        "paths": if structure { json!([]) } else { json!(content_paths) },
    });
    tracing::debug!(kind, count = content_paths.len(), "工作区变更");
    let _ = app.emit(EVENT_WORKSPACE_CHANGED, payload);
}

fn has_dot_component(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        _ => false,
    })
}

/// 停止监听：AppState 里把 watcher 换成 None（drop 即停止）。
pub fn stop(state: &AppState) {
    if let Ok(mut slot) = state.watcher.lock() {
        *slot = None;
    }
}
