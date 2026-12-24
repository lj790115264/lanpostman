//! 历史命令（LP2-19）：列表、删除、清空。

use std::path::PathBuf;

use lanpostman_core::{
    error::{ErrorCode, IpcError},
    history::HistoryEntry,
    paths::app_data_dir,
};
use tauri::State;

use crate::state::AppState;

fn require_root(state: &State<'_, AppState>) -> Result<PathBuf, IpcError> {
    state
        .workspace
        .lock()?
        .root
        .clone()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "尚未打开工作区"))
}

/// 按时间倒序列出历史（offset 从最新开始）。
#[tauri::command]
pub fn list_history(
    state: State<'_, AppState>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<HistoryEntry>, IpcError> {
    let root = require_root(&state)?;
    Ok(lanpostman_core::history::list(
        &app_data_dir(),
        &root,
        limit.unwrap_or(50),
        offset.unwrap_or(0),
    ))
}

/// 删除指定 id 的历史，返回删除条数。
#[tauri::command]
pub fn delete_history(state: State<'_, AppState>, ids: Vec<u64>) -> Result<usize, IpcError> {
    let root = require_root(&state)?;
    lanpostman_core::history::delete_entries(&app_data_dir(), &root, &ids).map_err(IpcError::from)
}

/// 清空历史，返回删除条数。
#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) -> Result<usize, IpcError> {
    let root = require_root(&state)?;
    lanpostman_core::history::clear(&app_data_dir(), &root).map_err(IpcError::from)
}
