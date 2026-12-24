//! 工作区命令（LP2-01 / LP2-03 / LP3-01 / LP3-02 / LP3-10）。

use std::path::{Path, PathBuf};

use lanpostman_core::{
    error::{ErrorCode, IpcError},
    paths::app_data_dir,
    workspace::{
        ops,
        recent::{self, WorkspaceUi},
        scan::{self, WorkspaceSnapshot},
    },
};
use tauri::{AppHandle, State};

use crate::state::{AppState, WorkspaceState};

/// 打开工作区并返回集合树；记录最近列表、重启文件监听、清空覆盖层
/// （技术文档 6.2：切换工作区清空覆盖层）。
#[tauri::command]
pub fn open_workspace(
    state: State<'_, AppState>,
    app: AppHandle,
    path: String,
) -> Result<WorkspaceSnapshot, IpcError> {
    let root = PathBuf::from(path);
    let snapshot = scan::scan(&root)?;
    *state.workspace.lock()? = WorkspaceState {
        root: Some(root.clone()),
        selected_environment: None,
    };
    state.overlay.lock()?.clear();
    recent::record_recent(&app_data_dir(), &root).map_err(IpcError::from)?;
    // 文件监听（LP3-03）：出错降级为手动扫描，不阻断打开
    crate::watcher::stop(&state);
    match crate::watcher::start(&app, &root) {
        Ok(watcher) => {
            *state.watcher.lock()? = Some(watcher);
        }
        Err(e) => {
            tracing::warn!(error = %e, "文件监听启动失败，仅手动刷新可用");
        }
    }
    Ok(snapshot)
}

/// 重新扫描当前工作区。
#[tauri::command]
pub fn rescan_workspace(state: State<'_, AppState>) -> Result<WorkspaceSnapshot, IpcError> {
    let root = require_root(&state)?;
    scan::scan(&root).map_err(Into::into)
}

/// 最近打开的工作区列表。
#[tauri::command]
pub fn list_recent_workspaces() -> Result<Vec<PathBuf>, IpcError> {
    Ok(recent::load_recent(&app_data_dir()))
}

fn require_root(state: &State<'_, AppState>) -> Result<PathBuf, IpcError> {
    state
        .workspace
        .lock()?
        .root
        .clone()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "尚未打开工作区"))
}

#[tauri::command]
pub fn create_collection(state: State<'_, AppState>, name: String) -> Result<PathBuf, IpcError> {
    let root = require_root(&state)?;
    ops::create_collection(&root, &name).map_err(Into::into)
}

#[tauri::command]
pub fn create_folder(parent_dir: String, name: String) -> Result<PathBuf, IpcError> {
    ops::create_folder(&PathBuf::from(parent_dir), &name).map_err(Into::into)
}

#[tauri::command]
pub fn create_request(dir: String, name: String) -> Result<PathBuf, IpcError> {
    ops::create_request(&PathBuf::from(dir), &name).map_err(Into::into)
}

// ---------- LP3-01 文件操作 ----------

#[tauri::command]
pub fn rename_node(path: String, new_name: String) -> Result<PathBuf, IpcError> {
    ops::rename_node(&PathBuf::from(path), &new_name).map_err(Into::into)
}

#[tauri::command]
pub fn delete_node(path: String) -> Result<(), IpcError> {
    ops::delete_node(&PathBuf::from(path)).map_err(Into::into)
}

#[tauri::command]
pub fn move_node(
    state: State<'_, AppState>,
    path: String,
    target_dir: String,
) -> Result<PathBuf, IpcError> {
    let root = require_root(&state)?;
    ops::move_node(&PathBuf::from(path), &PathBuf::from(target_dir), &root).map_err(Into::into)
}

#[tauri::command]
pub fn copy_collection(path: String, new_name: String) -> Result<PathBuf, IpcError> {
    ops::copy_collection(&PathBuf::from(path), &new_name).map_err(Into::into)
}

// ---------- LP3-02 顺序清单 ----------

#[tauri::command]
pub fn reorder(dir_path: String, order: Vec<String>) -> Result<(), IpcError> {
    ops::write_order(&PathBuf::from(dir_path), order).map_err(Into::into)
}

#[tauri::command]
pub fn reset_order(dir_path: String) -> Result<(), IpcError> {
    ops::reset_order(&PathBuf::from(dir_path)).map_err(Into::into)
}

// ---------- LP3-10 界面状态 ----------

#[tauri::command]
pub fn load_workspace_ui(path: String) -> Result<WorkspaceUi, IpcError> {
    Ok(recent::load_ui(&app_data_dir(), &PathBuf::from(path)))
}

#[tauri::command]
pub fn save_workspace_ui(path: String, ui: WorkspaceUi) -> Result<(), IpcError> {
    recent::save_ui(&app_data_dir(), &PathBuf::from(path), &ui).map_err(IpcError::from)
}

// ---------- 环境 ----------

/// 选择环境并持久化到该工作区的界面状态（LP3-10）。
#[tauri::command]
pub fn select_environment(
    state: State<'_, AppState>,
    name: Option<String>,
) -> Result<(), IpcError> {
    let root = require_root(&state)?;
    if let Some(n) = &name {
        let path = root.join("environments").join(format!("{n}.yaml"));
        if !path.exists() {
            return Err(IpcError::new(
                ErrorCode::NotFound,
                format!("环境不存在：{n}"),
            ));
        }
    }
    // 切环境时清空覆盖层（技术文档 6.2）
    state.overlay.lock()?.clear();
    state.workspace.lock()?.selected_environment = name.clone();
    // 持久化（静默失败：只是界面状态）
    let _ = recent::save_ui(
        &app_data_dir(),
        &root,
        &WorkspaceUi {
            selected_environment: name,
            ..load_ui_for(&root)
        },
    );
    Ok(())
}

fn load_ui_for(root: &Path) -> WorkspaceUi {
    recent::load_ui(&app_data_dir(), root)
}
