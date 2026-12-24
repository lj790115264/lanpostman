//! 环境与变量命令（LP2-08）：环境文件操作、globals、有效变量、覆盖层。

use std::collections::BTreeMap;
use std::path::PathBuf;

use lanpostman_core::{
    error::{ErrorCode, IpcError},
    model::EnvironmentDoc,
    paths::app_data_dir,
    vars::{effective_variables, VarEntry},
    workspace::envs::{self, PersistScope},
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

fn selected_env(state: &State<'_, AppState>) -> Option<String> {
    state.workspace.lock().ok()?.selected_environment.clone()
}

#[tauri::command]
pub fn create_environment(state: State<'_, AppState>, name: String) -> Result<PathBuf, IpcError> {
    let root = require_root(&state)?;
    envs::create_environment(&root, &name).map_err(Into::into)
}

#[tauri::command]
pub fn rename_environment(
    state: State<'_, AppState>,
    old: String,
    new: String,
) -> Result<PathBuf, IpcError> {
    let root = require_root(&state)?;
    envs::rename_environment(&root, &old, &new).map_err(Into::into)
}

#[tauri::command]
pub fn delete_environment(state: State<'_, AppState>, name: String) -> Result<(), IpcError> {
    let root = require_root(&state)?;
    envs::delete_environment(&root, &name).map_err(Into::into)
}

#[tauri::command]
pub fn copy_environment(
    state: State<'_, AppState>,
    src: String,
    new_name: String,
) -> Result<PathBuf, IpcError> {
    let root = require_root(&state)?;
    envs::copy_environment(&root, &src, &new_name).map_err(Into::into)
}

#[tauri::command]
pub fn get_globals() -> Result<EnvironmentDoc, IpcError> {
    Ok(envs::get_globals(&app_data_dir()))
}

#[tauri::command]
pub fn save_globals(data: EnvironmentDoc) -> Result<(), IpcError> {
    envs::save_globals(&app_data_dir(), &data).map_err(Into::into)
}

/// 三个作用域合并后的有效变量，每个键带来源标记（技术文档 7.2）。
/// `request_path` 用来定位所属集合并带上集合变量。
#[tauri::command]
pub fn get_effective_variables(
    state: State<'_, AppState>,
    request_path: Option<String>,
) -> Result<BTreeMap<String, VarEntry>, IpcError> {
    let root = require_root(&state)?;
    let env_name = selected_env(&state);

    let env_vars = match &env_name {
        Some(n) => envs::read_environment(&root, n)?.variables,
        None => BTreeMap::new(),
    };
    let global_vars = envs::get_globals(&app_data_dir()).variables;

    let collection_vars = match &request_path {
        Some(p) => collection_variables_for(&root, PathBuf::from(p))?,
        None => None,
    };

    let overlay = state.overlay.lock()?.clone();
    Ok(effective_variables(
        env_name.as_deref(),
        &env_vars,
        collection_vars.as_ref(),
        &global_vars,
        &overlay,
    ))
}

/// 从请求路径向上找集合根，读取集合变量。
/// 请求不在集合内时返回 `None`。
fn collection_variables_for(
    root: &std::path::Path,
    request_path: PathBuf,
) -> Result<Option<BTreeMap<String, String>>, IpcError> {
    let mut dir = request_path
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "请求路径没有父目录"))?;
    loop {
        if dir == root {
            return Ok(None);
        }
        let meta = dir.join("_collection.yaml");
        if meta.exists() {
            let text =
                std::fs::read_to_string(&meta).map_err(lanpostman_core::error::CoreError::Io)?;
            let parsed =
                lanpostman_core::format::parse::parse_collection(&text, Some("_collection.yaml"))
                    .map_err(Into::<IpcError>::into)?;
            return Ok(Some(parsed.doc.variables));
        }
        dir = dir
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "请求不在工作区内"))?;
    }
}

/// 把覆盖层的值写入对应作用域的文件（技术文档 6.2 的"写入文件"）。
/// 返回写入的变量个数。
#[tauri::command]
pub fn persist_overlay(
    state: State<'_, AppState>,
    scope: PersistScope,
    env_name: Option<String>,
    key: Option<String>,
    collection_dir: Option<String>,
) -> Result<usize, IpcError> {
    let root = require_root(&state)?;
    let env_name = match scope {
        PersistScope::Environment => match env_name.or_else(|| selected_env(&state)) {
            Some(n) => Some(n),
            None => {
                return Err(IpcError::new(
                    ErrorCode::Validation,
                    "environment 作用域需要先选中环境",
                ))
            }
        },
        _ => env_name,
    };
    let overlay = state.overlay.lock()?.clone();
    envs::persist_overlay(
        &root,
        &app_data_dir(),
        &overlay,
        scope,
        env_name.as_deref(),
        key.as_deref(),
        collection_dir.as_deref().map(std::path::Path::new),
    )
    .map_err(Into::into)
}

/// 清空覆盖层（技术文档 6.2）。
#[tauri::command]
pub fn clear_overlay(state: State<'_, AppState>, scope: Option<String>) -> Result<(), IpcError> {
    let mut overlay = state.overlay.lock()?;
    match scope.as_deref() {
        None => overlay.clear(),
        Some(_) => {
            // 单作用域清空在 LP2-18 界面接入时按需细化；当前整体清空
            overlay.clear();
        }
    }
    Ok(())
}
