//! 环境文件操作、globals、覆盖层落盘（LP2-08，技术文档 5.5、6.2）。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::names::validate_name;
use crate::format::parse::parse_environment;
use crate::model::{EnvironmentDoc, VarFileKind};
use crate::vars::OverlayStore;

const ENVIRONMENTS_DIR: &str = "environments";
const GLOBALS_FILE: &str = "globals.yaml";

fn io(e: std::io::Error) -> CoreError {
    CoreError::Io(e)
}

fn env_dir(root: &Path) -> PathBuf {
    root.join(ENVIRONMENTS_DIR)
}

fn env_file(root: &Path, name: &str) -> PathBuf {
    env_dir(root).join(format!("{name}.yaml"))
}

/// 新建环境：写入最小环境文件（技术文档 5.5）。
pub fn create_environment(root: &Path, name: &str) -> Result<PathBuf, CoreError> {
    let name = validate_name(name)?;
    let path = env_file(root, &name);
    if path.exists() {
        return Err(CoreError::AlreadyExists(path.to_string_lossy().to_string()));
    }
    let doc = EnvironmentDoc::default();
    crate::workspace::documents::atomic_write(&path, &crate::format::emit::emit_environment(&doc))?;
    Ok(path)
}

/// 重命名环境。
pub fn rename_environment(root: &Path, old: &str, new: &str) -> Result<PathBuf, CoreError> {
    let new = validate_name(new)?;
    let old_path = env_file(root, old);
    if !old_path.exists() {
        return Err(CoreError::NotFound(old.to_string()));
    }
    let new_path = env_file(root, &new);
    if new_path.exists() {
        return Err(CoreError::AlreadyExists(
            new_path.to_string_lossy().to_string(),
        ));
    }
    fs::rename(&old_path, &new_path).map_err(io)?;
    Ok(new_path)
}

/// 删除环境文件。v1 直接删除文件（集合与请求的删除走回收站，见
/// 技术文档 6.1；环境是单个小文件，界面删除前有确认）。
pub fn delete_environment(root: &Path, name: &str) -> Result<(), CoreError> {
    let path = env_file(root, name);
    if !path.exists() {
        return Err(CoreError::NotFound(name.to_string()));
    }
    fs::remove_file(&path).map_err(io)
}

/// 复制环境：读原文件内容，写到新名字（技术文档 6.1）。
pub fn copy_environment(root: &Path, src: &str, new_name: &str) -> Result<PathBuf, CoreError> {
    let new_name = validate_name(new_name)?;
    let src_path = env_file(root, src);
    if !src_path.exists() {
        return Err(CoreError::NotFound(src.to_string()));
    }
    let new_path = env_file(root, &new_name);
    if new_path.exists() {
        return Err(CoreError::AlreadyExists(
            new_path.to_string_lossy().to_string(),
        ));
    }
    let text = fs::read_to_string(&src_path).map_err(io)?;
    let parsed = parse_environment(&text, VarFileKind::Environment, Some(src))?;
    crate::workspace::documents::atomic_write(
        &new_path,
        &crate::format::emit::emit_environment(&parsed.doc),
    )?;
    Ok(new_path)
}

/// 读取环境文件内容。文件不存在返回 `NOT_FOUND`。
pub fn read_environment(root: &Path, name: &str) -> Result<EnvironmentDoc, CoreError> {
    let path = env_file(root, name);
    if !path.exists() {
        return Err(CoreError::NotFound(name.to_string()));
    }
    let text = fs::read_to_string(&path).map_err(io)?;
    Ok(parse_environment(&text, VarFileKind::Environment, Some(name))?.doc)
}

/// 读取全局变量（应用数据目录的 globals.yaml）。文件缺失时返回默认值。
pub fn get_globals(data_dir: &Path) -> EnvironmentDoc {
    let path = data_dir.join(GLOBALS_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => parse_environment(&text, VarFileKind::Global, Some("globals.yaml"))
            .map(|p| p.doc)
            .unwrap_or_default(),
        Err(_) => EnvironmentDoc {
            doc_type: VarFileKind::Global,
            ..Default::default()
        },
    }
}

/// 保存全局变量。`doc.doc_type` 必须是 `Global`。
pub fn save_globals(data_dir: &Path, doc: &EnvironmentDoc) -> Result<(), CoreError> {
    if doc.doc_type != VarFileKind::Global {
        return Err(CoreError::Validation(
            "globals 的 type 必须是 global".to_string(),
        ));
    }
    crate::workspace::documents::atomic_write(
        &data_dir.join(GLOBALS_FILE),
        &crate::format::emit::emit_environment(doc),
    )
}

/// 覆盖层落盘的目标作用域（技术文档 7.2 `persist_overlay`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistScope {
    Environment,
    Collection,
    Global,
}

/// 把覆盖层里指定作用域的值写回对应文件（技术文档 6.2："写入文件"）。
///
/// - environment：合并进 `environments/<env>.yaml`（必须已选中环境）；
/// - collection：合并进指定集合的 `_collection.yaml`；
/// - global：合并进应用数据目录的 globals.yaml。
///
/// `key` 为空时合并该作用域的全部值。返回写入的变量个数。
pub fn persist_overlay(
    root: &Path,
    data_dir: &Path,
    overlay: &OverlayStore,
    scope: PersistScope,
    env_name: Option<&str>,
    key: Option<&str>,
    collection_dir: Option<&Path>,
) -> Result<usize, CoreError> {
    let merge = |target: &mut std::collections::BTreeMap<String, String>,
                 source: &std::collections::BTreeMap<String, String>|
     -> usize {
        let mut count = 0;
        for (k, v) in source {
            if key.map(|kk| kk == k).unwrap_or(true) {
                target.insert(k.clone(), v.clone());
                count += 1;
            }
        }
        count
    };

    match scope {
        PersistScope::Environment => {
            let env_name = env_name.ok_or_else(|| {
                CoreError::Validation("environment 作用域需要先选中环境".to_string())
            })?;
            let mut doc = read_environment(root, env_name)?;
            let bucket = overlay
                .environment
                .get(env_name)
                .cloned()
                .unwrap_or_default();
            let count = merge(&mut doc.variables, &bucket);
            crate::workspace::documents::atomic_write(
                &env_file(root, env_name),
                &crate::format::emit::emit_environment(&doc),
            )?;
            Ok(count)
        }
        PersistScope::Collection => {
            let dir = collection_dir.ok_or_else(|| {
                CoreError::Validation("collection 作用域需要集合目录".to_string())
            })?;
            let meta = dir.join("_collection.yaml");
            let text = fs::read_to_string(&meta).map_err(io)?;
            let mut parsed =
                crate::format::parse::parse_collection(&text, Some("_collection.yaml"))?;
            let count = merge(&mut parsed.doc.variables, &overlay.collection);
            crate::workspace::documents::atomic_write(
                &meta,
                &crate::format::emit::emit_collection(&parsed.doc),
            )?;
            Ok(count)
        }
        PersistScope::Global => {
            let mut doc = get_globals(data_dir);
            let count = merge(&mut doc.variables, &overlay.global);
            save_globals(data_dir, &doc)?;
            Ok(count)
        }
    }
}
