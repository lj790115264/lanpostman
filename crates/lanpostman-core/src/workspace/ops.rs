//! 新建集合、文件夹、请求（LP2-03，技术文档 6.1）。

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::format::names::{validate_name, RESERVED_WORKSPACE_DIR};
use crate::model::{CollectionDoc, RequestDoc};
use crate::workspace::documents::atomic_write;

const COLLECTION_META: &str = "_collection.yaml";

fn io(e: std::io::Error) -> CoreError {
    CoreError::Io(e)
}

/// 新建集合：建目录并写入最小 `_collection.yaml`（技术文档 6.1）。
/// 根目录下的集合目录不能叫 `environments`（技术文档 5.1）。
pub fn create_collection(root: &Path, name: &str) -> Result<PathBuf, CoreError> {
    let name = validate_name(name)?;
    if name == RESERVED_WORKSPACE_DIR {
        return Err(CoreError::InvalidName(
            "environments 是环境目录的保留名".to_string(),
        ));
    }
    let dir = root.join(&name);
    if dir.exists() {
        return Err(CoreError::AlreadyExists(dir.to_string_lossy().to_string()));
    }
    fs::create_dir(&dir).map_err(io)?;
    let doc = CollectionDoc::default();
    atomic_write(
        &dir.join(COLLECTION_META),
        &crate::format::emit::emit_collection(&doc),
    )?;
    Ok(dir)
}

/// 新建文件夹：只建目录。`_folder.yaml` 在第一次有内容需要保存时才
/// 创建（技术文档 5.4）。
pub fn create_folder(parent_dir: &Path, name: &str) -> Result<PathBuf, CoreError> {
    let name = validate_name(name)?;
    let dir = parent_dir.join(&name);
    if dir.exists() {
        return Err(CoreError::AlreadyExists(dir.to_string_lossy().to_string()));
    }
    fs::create_dir(&dir).map_err(io)?;
    Ok(dir)
}

/// 新建请求：写入最小请求文件（技术文档 6.1）。
pub fn create_request(dir: &Path, name: &str) -> Result<PathBuf, CoreError> {
    let name = validate_name(name)?;
    let path = dir.join(format!("{name}.yaml"));
    if path.exists() {
        return Err(CoreError::AlreadyExists(path.to_string_lossy().to_string()));
    }
    let doc = RequestDoc::default();
    atomic_write(&path, &crate::format::emit::emit_request(&doc))?;
    Ok(path)
}

/// 写入的请求模板就是可读的最小文件（技术文档 5.2）。
pub fn minimal_request_text() -> String {
    crate::format::emit::emit_request(&RequestDoc::default())
}

// ---------- 文件操作（LP3-01，技术文档 6.1） ----------

const META_FILES: [&str; 2] = ["_collection.yaml", "_folder.yaml"];

/// 重命名请求文件或目录（集合/文件夹）。请求文件保留 `.yaml` 扩展名。
pub fn rename_node(path: &Path, new_name: &str) -> Result<PathBuf, CoreError> {
    let new_name = validate_name(new_name)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| CoreError::NotFound("路径没有文件名".to_string()))?;
    if META_FILES.contains(&file_name.as_str()) {
        return Err(CoreError::Validation(
            "元数据文件随所在目录重命名，请重命名集合或文件夹本身".to_string(),
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::NotFound("路径没有父目录".to_string()))?;
    let target = if path.is_file() {
        parent.join(format!("{new_name}.yaml"))
    } else {
        parent.join(&new_name)
    };
    if target.exists() {
        return Err(CoreError::AlreadyExists(
            target.to_string_lossy().to_string(),
        ));
    }
    fs::rename(path, &target).map_err(io)?;
    Ok(target)
}

/// 删除节点（移入系统回收站，技术文档 6.1）。
pub fn delete_node(path: &Path) -> Result<(), CoreError> {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| CoreError::NotFound("路径没有文件名".to_string()))?;
    if META_FILES.contains(&file_name.as_str()) {
        return Err(CoreError::Validation("元数据文件不能单独删除".to_string()));
    }
    trash::delete(path).map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))
}

/// 移动请求或文件夹到另一个目录。目标重名返回 `ALREADY_EXISTS`。
/// `workspace_root` 用于保留名检查（根目录下的 environments）。
pub fn move_node(
    path: &Path,
    target_dir: &Path,
    workspace_root: &Path,
) -> Result<PathBuf, CoreError> {
    if !target_dir.is_dir() {
        return Err(CoreError::NotFound(format!(
            "目标目录不存在：{}",
            target_dir.display()
        )));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| CoreError::NotFound("路径没有文件名".to_string()))?;
    if target_dir == workspace_root && name == RESERVED_WORKSPACE_DIR {
        return Err(CoreError::InvalidName(
            "environments 是根目录下的保留名".to_string(),
        ));
    }
    let target = target_dir.join(&name);
    if target.exists() {
        return Err(CoreError::AlreadyExists(
            target.to_string_lossy().to_string(),
        ));
    }
    fs::rename(path, &target).map_err(io)?;
    Ok(target)
}

/// 复制集合目录（递归，不跟随符号链接）。新名字与同级重名时自动加序号。
pub fn copy_collection(path: &Path, new_name: &str) -> Result<PathBuf, CoreError> {
    let new_name = validate_name(new_name)?;
    if !path.join("_collection.yaml").is_file() {
        return Err(CoreError::Validation(
            "只能复制集合（含 _collection.yaml 的目录）".to_string(),
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::NotFound("路径没有父目录".to_string()))?;
    let taken: Vec<String> = fs::read_dir(parent)
        .map_err(io)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    let final_name = crate::format::names::unique_name(&taken, &new_name);
    let target = parent.join(&final_name);
    recursive_copy(path, &target)?;
    Ok(target)
}

fn recursive_copy(src: &Path, dst: &Path) -> Result<(), CoreError> {
    fs::create_dir_all(dst).map_err(io)?;
    for entry in fs::read_dir(src).map_err(io)? {
        let entry = entry.map_err(io)?;
        let file_type = entry.file_type().map_err(io)?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            recursive_copy(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(io)?;
        }
        // 符号链接跳过
    }
    Ok(())
}

// ---------- 顺序清单写入（LP3-02 核心，技术文档 5.4） ----------

/// 把顺序清单写进目录的元数据（`_collection.yaml` 优先，其次
/// `_folder.yaml`，都没有时创建 `_folder.yaml`）。
/// 清单会先按 5.4 的规则归一化：去掉不存在的项；与默认排序一致时
/// 清空（输出里不写 order 字段）。
pub fn write_order(dir: &Path, order: Vec<String>) -> Result<(), CoreError> {
    let entries = dir_entries_for_order(dir);
    let cleaned = crate::workspace::order::clean_order(&entries, &order);
    let collection_meta = dir.join("_collection.yaml");
    let folder_meta = dir.join("_folder.yaml");

    if collection_meta.is_file() {
        let text = fs::read_to_string(&collection_meta).map_err(io)?;
        let mut parsed = crate::format::parse::parse_collection(&text, Some("_collection.yaml"))?;
        parsed.doc.order = cleaned;
        crate::workspace::documents::atomic_write(
            &collection_meta,
            &crate::format::emit::emit_collection(&parsed.doc),
        )
    } else if folder_meta.is_file() {
        let text = fs::read_to_string(&folder_meta).map_err(io)?;
        let mut parsed = crate::format::parse::parse_folder(&text, Some("_folder.yaml"))?;
        parsed.doc.order = cleaned;
        crate::workspace::documents::atomic_write(
            &folder_meta,
            &crate::format::emit::emit_folder(&parsed.doc),
        )
    } else if cleaned.is_empty() {
        // 没有元数据文件且清单为空：无事可做
        Ok(())
    } else {
        let doc = crate::model::FolderDoc {
            order: cleaned,
            ..Default::default()
        };
        crate::workspace::documents::atomic_write(
            &folder_meta,
            &crate::format::emit::emit_folder(&doc),
        )
    }
}

/// 恢复默认排序：清空顺序清单（技术文档 5.4 规则 5）。
pub fn reset_order(dir: &Path) -> Result<(), CoreError> {
    write_order(dir, Vec::new())
}

/// 参与排序的目录项名字：子目录用目录名，请求用文件名（含扩展名）。
fn dir_entries_for_order(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|items| {
            items
                .flatten()
                .filter(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    !name.starts_with('.') && !META_FILES.contains(&name.as_str())
                })
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|name| std::path::Path::new(name).is_dir() || name.ends_with(".yaml"))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn create_collection_writes_minimal_meta() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "订单服务").expect("创建失败");
        assert!(dir.is_dir());
        let meta = fs::read_to_string(dir.join("_collection.yaml")).unwrap();
        assert_eq!(meta, "type: collection\nversion: 1\n");
        let parsed = crate::format::parse::parse_collection(&meta, None).unwrap();
        assert_eq!(parsed.doc.version, 1);
    }

    #[test]
    fn create_collection_rejects_environments_and_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let e = create_collection(tmp.path(), "environments").unwrap_err();
        assert!(matches!(e, CoreError::InvalidName(_)));
        create_collection(tmp.path(), "c").unwrap();
        let e = create_collection(tmp.path(), "c").unwrap_err();
        assert!(matches!(e, CoreError::AlreadyExists(_)));
    }

    #[test]
    fn create_folder_is_just_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_folder(tmp.path(), "查询").expect("创建失败");
        assert!(dir.is_dir());
        let entries: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert!(entries.is_empty(), "_folder.yaml 不提前创建");
        let e = create_folder(tmp.path(), "查询").unwrap_err();
        assert!(matches!(e, CoreError::AlreadyExists(_)));
    }

    #[test]
    fn create_request_writes_minimal_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = create_request(tmp.path(), "登录").expect("创建失败");
        assert!(path.ends_with("登录.yaml"));
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, minimal_request_text());
        let parsed = crate::format::parse::parse_request(&text, None).unwrap();
        assert_eq!(parsed.doc.method, "GET");
        let e = create_request(tmp.path(), "登录").unwrap_err();
        assert!(matches!(e, CoreError::AlreadyExists(_)));
    }

    #[test]
    fn names_are_validated() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(create_request(tmp.path(), "a/b").is_err());
        assert!(create_collection(tmp.path(), "").is_err());
        assert!(create_folder(tmp.path(), "  ").is_err());
    }

    // ---------- LP3-01 文件操作 ----------

    fn request_yaml() -> &'static str {
        "type: request\nversion: 1\nmethod: GET\nurl: ''\n"
    }

    fn write(path: &std::path::Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("建目录");
        }
        fs::write(path, content).expect("写文件");
    }

    #[test]
    fn rename_request_keeps_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("登录.yaml");
        write(&file, request_yaml());
        let renamed = rename_node(&file, "注册").expect("重命名失败");
        assert!(renamed.ends_with("注册.yaml"));
        assert!(renamed.exists());
        assert!(!file.exists());
        let e = rename_node(&renamed, "注册").unwrap_err();
        assert!(matches!(e, CoreError::AlreadyExists(_)));
    }

    #[test]
    fn rename_collection_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "订单服务").unwrap();
        let renamed = rename_node(&dir, "用户服务").expect("重命名失败");
        assert!(
            renamed.join("_collection.yaml").is_file(),
            "元数据留在目录里"
        );
        assert!(renamed.is_dir());
    }

    #[test]
    fn rename_meta_file_directly_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "c").unwrap();
        let e = rename_node(&dir.join("_collection.yaml"), "x").unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn delete_node_moves_to_trash() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("r.yaml");
        write(&file, request_yaml());
        delete_node(&file).expect("删除失败");
        assert!(!file.exists(), "回收站删除后原路径不存在");
    }

    #[test]
    fn move_node_checks_target_and_reserved_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("r.yaml");
        write(&file, request_yaml());
        let dst = root.join("dst");
        fs::create_dir_all(&dst).unwrap();

        let moved = move_node(&file, &dst, root).expect("移动失败");
        assert!(moved.ends_with("dst/r.yaml"));
        assert!(!file.exists());

        // 目标重名：dst 里已有 r.yaml，再移入同名文件应报错
        write(&root.join("r.yaml"), request_yaml());
        let e = move_node(&root.join("r.yaml"), &dst, root).unwrap_err();
        assert!(matches!(e, CoreError::AlreadyExists(_)));

        // 根目录下的 environments 保留名
        write(&root.join("sub/environments/x"), "x");
        let e = move_node(&root.join("sub/environments"), root, root).unwrap_err();
        assert!(matches!(e, CoreError::InvalidName(_)));
    }

    #[test]
    fn copy_collection_recursively_with_unique_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "c").unwrap();
        create_request(&dir, "a").unwrap();
        create_folder(&dir, "f").unwrap();
        write(&dir.join("f/b.yaml"), request_yaml());

        let copied = copy_collection(&dir, "c").expect("复制失败");
        assert!(copied.ends_with("c 2"), "与同级重名时自动加序号");
        assert!(copied.join("_collection.yaml").is_file());
        assert!(copied.join("a.yaml").is_file());
        assert!(copied.join("f/b.yaml").is_file());
    }

    // ---------- LP3-02 顺序清单写入 ----------

    #[test]
    fn write_order_to_collection_meta() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "c").unwrap();
        create_request(&dir, "b").unwrap();
        create_request(&dir, "a").unwrap();

        write_order(&dir, vec!["b.yaml".into(), "a.yaml".into()]).unwrap();
        let text = fs::read_to_string(dir.join("_collection.yaml")).unwrap();
        let parsed = crate::format::parse::parse_collection(&text, None).unwrap();
        assert_eq!(parsed.doc.order, vec!["b.yaml", "a.yaml"]);

        // 恢复默认：清单与自然排序一致 → order 字段消失
        reset_order(&dir).unwrap();
        let text = fs::read_to_string(dir.join("_collection.yaml")).unwrap();
        assert!(!text.contains("order"), "恢复默认后不写 order：{text}");
    }

    #[test]
    fn write_order_creates_folder_meta_on_demand() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = create_collection(tmp.path(), "c").unwrap();
        let folder = create_folder(&dir, "f").unwrap();
        create_request(&folder, "x").unwrap();
        create_request(&folder, "y").unwrap();

        // 文件夹没有 _folder.yaml；写入非默认清单时创建
        write_order(&folder, vec!["y.yaml".into(), "x.yaml".into()]).unwrap();
        assert!(folder.join("_folder.yaml").is_file());
        let text = fs::read_to_string(folder.join("_folder.yaml")).unwrap();
        assert!(text.contains("y.yaml"));

        // 清单里不存在的项被清除（技术文档 5.4 规则 4）
        write_order(&folder, vec!["x.yaml".into(), "gone.yaml".into()]).unwrap();
        let text = fs::read_to_string(folder.join("_folder.yaml")).unwrap();
        assert!(text.contains("x.yaml"));
        assert!(!text.contains("gone.yaml"));

        // 清空文件夹元数据的 order：保留文件但去掉字段
        reset_order(&folder).unwrap();
        let text = fs::read_to_string(folder.join("_folder.yaml")).unwrap();
        assert!(!text.contains("order"));
    }
}
