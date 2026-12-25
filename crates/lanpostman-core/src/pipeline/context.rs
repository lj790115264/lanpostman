//! 管线准备的祖先链收集（技术文档 6.3、6.5 阶段 1）。

use std::fs;
use std::path::{Path, PathBuf};

use tracing::warn;

use crate::format::parse;
use crate::model::{Auth, KeyValueRow};

/// 祖先链上的一层：集合或文件夹元数据的有效内容。
/// 数组顺序：从外层（集合根）到内层（最近的文件夹）（技术文档 2.3）。
#[derive(Debug, Clone)]
pub struct AncestorMeta {
    pub dir: PathBuf,
    pub auth: Option<Auth>,
    pub headers: Vec<KeyValueRow>,
    pub variables: std::collections::BTreeMap<String, String>,
    /// 集合/文件夹上的 Pre-request 脚本原文（LP5-06：v1 不执行，提示用）。
    pub pre_request: Option<String>,
    /// 集合/文件夹上的 Tests 脚本原文（仅保留）。
    pub tests: Option<String>,
}

/// 从请求路径向上收集祖先链，直到集合根（含）或工作区根（不含）。
/// 元数据解析失败时跳过该层（顺序、认证等回退默认），不阻断发送。
pub fn collect_ancestors(workspace_root: &Path, request_path: &Path) -> Vec<AncestorMeta> {
    let mut layers: Vec<AncestorMeta> = Vec::new();
    let mut dir = match request_path.parent() {
        Some(d) => d.to_path_buf(),
        None => return layers,
    };
    loop {
        if dir == workspace_root || !dir.starts_with(workspace_root) {
            break;
        }
        if let Some(meta) = read_meta(&dir) {
            layers.push(meta);
        }
        if dir.join("_collection.yaml").is_file() {
            break; // 集合根已收集，不再向上
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => break,
        }
    }
    layers.reverse();
    layers
}

fn read_meta(dir: &Path) -> Option<AncestorMeta> {
    let folder_meta = dir.join("_folder.yaml");
    let collection_meta = dir.join("_collection.yaml");
    let (meta_path, is_collection) = if collection_meta.is_file() {
        (collection_meta, true)
    } else if folder_meta.is_file() {
        (folder_meta, false)
    } else {
        return None;
    };
    let text = match fs::read_to_string(&meta_path) {
        Ok(t) => t,
        Err(e) => {
            warn!(meta = %meta_path.display(), error = %e, "祖先元数据读取失败");
            return None;
        }
    };
    let parsed = if is_collection {
        parse::parse_collection(&text, Some("_collection.yaml")).map(|p| {
            (
                p.doc.auth,
                p.doc.headers,
                p.doc.variables,
                p.doc.pre_request,
                p.doc.tests,
            )
        })
    } else {
        parse::parse_folder(&text, Some("_folder.yaml")).map(|p| {
            (
                p.doc.auth,
                p.doc.headers,
                std::collections::BTreeMap::new(),
                p.doc.pre_request,
                p.doc.tests,
            )
        })
    };
    match parsed {
        Ok((auth, headers, variables, pre_request, tests)) => Some(AncestorMeta {
            dir: dir.to_path_buf(),
            auth,
            headers,
            variables,
            pre_request,
            tests,
        }),
        Err(e) => {
            warn!(meta = %meta_path.display(), error = %e, "祖先元数据解析失败，该层忽略");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn collects_collection_and_folders_outermost_first() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("c/_collection.yaml"),
            "type: collection\nversion: 1\nvariables:\n  baseUrl: https://x.io\n",
        );
        write(&root.join("c/f/_folder.yaml"), "type: folder\nversion: 1\n");
        let request = root.join("c/f/r.yaml");
        write(&request, "type: request\nversion: 1\nurl: /x\n");

        let ancestors = collect_ancestors(root, &request);
        assert_eq!(ancestors.len(), 2);
        assert!(ancestors[0].dir.ends_with("c"), "集合在最外层");
        assert!(ancestors[0].variables.contains_key("baseUrl"));
        assert!(ancestors[1].dir.ends_with("f"), "文件夹在内层");
    }

    #[test]
    fn request_outside_workspace_has_no_ancestors() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        fs::create_dir_all(&root).unwrap();
        let outside = tmp.path().join("other/r.yaml");
        write(&outside, "type: request\nversion: 1\nurl: /x\n");
        assert!(collect_ancestors(&root, &outside).is_empty());
    }

    #[test]
    fn broken_meta_is_skipped_not_fatal() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("c/_collection.yaml"),
            "type: collection\nversion: [ broken\n",
        );
        let request = root.join("c/r.yaml");
        write(&request, "type: request\nversion: 1\nurl: /x\n");
        let ancestors = collect_ancestors(root, &request);
        assert!(ancestors.is_empty(), "解析失败的元数据层被跳过");
    }

    #[test]
    fn stops_at_collection_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("c/_collection.yaml"),
            "type: collection\nversion: 1\n",
        );
        // 集合里的嵌套文件夹没有 _folder.yaml → 没有该层
        let request = root.join("c/deep/deeper/r.yaml");
        write(&request, "type: request\nversion: 1\nurl: /x\n");
        let ancestors = collect_ancestors(root, &request);
        assert_eq!(ancestors.len(), 1);
        assert!(ancestors[0].dir.ends_with("c"));
    }
}
