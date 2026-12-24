//! 工作区扫描（LP2-01，技术文档 5.1、6.1）。
//!
//! 扫描只列目录和读取每个集合 / 文件夹的小元数据文件（取顺序清单），
//! 不读请求文件，几千个请求也在毫秒级完成。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::error::CoreError;
use crate::format::parse;
use crate::workspace::order::{natural_sorted, sorted_children};

/// 扫描结果：只含名称与路径的树（技术文档 6.1）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub root: PathBuf,
    pub collections: Vec<CollectionNode>,
    pub environments: Vec<EnvironmentRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionNode {
    pub name: String,
    pub path: PathBuf,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Node {
    Folder(FolderNode),
    Request(RequestNode),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNode {
    pub name: String,
    pub path: PathBuf,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestNode {
    /// 文件名去掉扩展名。
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentRef {
    pub name: String,
    pub path: PathBuf,
}

const COLLECTION_META: &str = "_collection.yaml";
const FOLDER_META: &str = "_folder.yaml";
const ENVIRONMENTS_DIR: &str = "environments";

/// 扫描工作区（技术文档 5.1 扫描规则）。
pub fn scan(root: &Path) -> Result<WorkspaceSnapshot, CoreError> {
    if !root.is_dir() {
        return Err(CoreError::NotFound(format!(
            "目录不存在：{}",
            root.display()
        )));
    }

    let mut collections = Vec::new();
    for entry in sorted_dir_entries(root)? {
        if !entry.file_type().map_err(io)?.is_dir() {
            // 根目录下的文件忽略
            continue;
        }
        if entry.file_name() == ENVIRONMENTS_DIR {
            continue;
        }
        let dir = entry.path();
        if !dir.join(COLLECTION_META).is_file() {
            // 不含 _collection.yaml 的一级目录不是集合
            continue;
        }
        collections.push(scan_collection(&dir));
    }
    collections.sort_by(|a, b| crate::workspace::order::natural_cmp(&a.name, &b.name));

    let environments = scan_environments(root);

    Ok(WorkspaceSnapshot {
        root: root.to_path_buf(),
        collections,
        environments,
    })
}

fn io(e: std::io::Error) -> CoreError {
    CoreError::Io(e)
}

/// 列目录项，跳过以 `.` 开头的名字，按名字排序保证输出稳定。
fn sorted_dir_entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>, CoreError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        entries.push(entry);
    }
    entries.sort_by_key(|e| e.file_name());
    Ok(entries)
}

fn scan_collection(dir: &Path) -> CollectionNode {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let order = read_order(dir, COLLECTION_META);
    let children = scan_children(dir, &order);
    CollectionNode {
        name,
        path: dir.to_path_buf(),
        children,
    }
}

/// 递归扫描集合内目录：子目录是文件夹，`.yaml` 文件是请求（技术文档 5.1）。
/// 不跟随目录符号链接。
fn scan_children(dir: &Path, order: &[String]) -> Vec<Node> {
    let mut entries: Vec<(String, Node)> = Vec::new();
    let Ok(items) = sorted_dir_entries(dir) else {
        return Vec::new();
    };
    for entry in items {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let raw_name = entry.file_name().to_string_lossy().to_string();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let folder_order = read_order(&path, FOLDER_META);
            let children = scan_children(&path, &folder_order);
            entries.push((
                raw_name.clone(),
                Node::Folder(FolderNode {
                    name: raw_name,
                    path,
                    children,
                }),
            ));
        } else if file_type.is_file() && raw_name.ends_with(".yaml") {
            if raw_name == COLLECTION_META || raw_name == FOLDER_META {
                continue;
            }
            let name = raw_name.trim_end_matches(".yaml").to_string();
            entries.push((raw_name, Node::Request(RequestNode { name, path })));
        }
        // 其他扩展名与符号链接文件忽略
    }
    apply_order(entries, order)
}

/// 读取元数据文件里的 order 清单；文件不存在或解析失败时为空
/// （顺序清单只存在于元数据文件里，技术文档 5.4）。
fn read_order(dir: &Path, meta_name: &str) -> Vec<String> {
    let meta = dir.join(meta_name);
    let Ok(text) = fs::read_to_string(&meta) else {
        return Vec::new();
    };
    let parsed = match meta_name {
        COLLECTION_META => parse::parse_collection(&text, Some(meta_name)).map(|p| p.doc.order),
        _ => parse::parse_folder(&text, Some(meta_name)).map(|p| p.doc.order),
    };
    match parsed {
        Ok(order) => order,
        Err(e) => {
            warn!(meta = %meta.display(), error = %e, "元数据文件解析失败，顺序清单忽略");
            Vec::new()
        }
    }
}

/// 按显示名应用顺序清单（技术文档 5.4：清单优先，未列出的自然排序追加）。
fn apply_order(entries: Vec<(String, Node)>, order: &[String]) -> Vec<Node> {
    let names: Vec<String> = entries.iter().map(|(name, _)| name.clone()).collect();
    let sorted = sorted_children(&names, order);
    let mut nodes: Vec<Option<Node>> = entries.into_iter().map(|(_, node)| Some(node)).collect();
    let mut lookup: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, name) in names.iter().enumerate() {
        lookup.insert(name.clone(), i);
    }
    sorted
        .into_iter()
        .filter_map(|name| lookup.get(&name).and_then(|&i| nodes[i].take()))
        .collect()
}

fn scan_environments(root: &Path) -> Vec<EnvironmentRef> {
    let env_dir = root.join(ENVIRONMENTS_DIR);
    if !env_dir.is_dir() {
        return Vec::new();
    }
    let mut refs = Vec::new();
    for entry in sorted_dir_entries(&env_dir).unwrap_or_default() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".yaml") {
            continue;
        }
        refs.push(EnvironmentRef {
            name: name.trim_end_matches(".yaml").to_string(),
            path: entry.path(),
        });
    }
    refs.sort_by(|a, b| crate::workspace::order::natural_cmp(&a.name, &b.name));
    refs
}

/// 供命令层使用：环境名按自然排序展示。
pub fn sorted_environment_names(refs: &[EnvironmentRef]) -> Vec<String> {
    natural_sorted(&refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("建目录");
        }
        fs::write(path, content).expect("写文件");
    }

    fn request_yaml() -> &'static str {
        "type: request\nversion: 1\nmethod: GET\nurl: ''\n"
    }

    #[test]
    fn scan_discovers_collections_folders_requests_and_environments() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("environments/dev.yaml"),
            "type: environment\nversion: 1\nvariables: {}\n",
        );
        write(
            &root.join("订单服务/_collection.yaml"),
            "type: collection\nversion: 1\n",
        );
        write(&root.join("订单服务/创建订单.yaml"), request_yaml());
        write(
            &root.join("订单服务/查询/_folder.yaml"),
            "type: folder\nversion: 1\n",
        );
        write(&root.join("订单服务/查询/查询详情.yaml"), request_yaml());
        write(&root.join("订单服务/查询/查询列表.yaml"), request_yaml());
        // 干扰项：无元数据的目录、根级文件、点目录、非 yaml
        write(&root.join("docs/readme.md"), "x");
        write(&root.join(".git/config"), "x");
        write(&root.join("订单服务/notes.txt"), "x");

        let snap = scan(root).expect("扫描失败");
        assert_eq!(snap.collections.len(), 1);
        assert_eq!(snap.environments.len(), 1);
        assert_eq!(snap.environments[0].name, "dev");

        let c = &snap.collections[0];
        assert_eq!(c.name, "订单服务");
        assert_eq!(
            c.children.len(),
            2,
            "创建订单.yaml + 查询/（notes.txt 忽略）"
        );
        let names: Vec<&str> = c
            .children
            .iter()
            .map(|n| match n {
                Node::Request(r) => r.name.as_str(),
                Node::Folder(_) => "查询",
            })
            .collect();
        assert!(names.contains(&"创建订单"));

        let folder = c
            .children
            .iter()
            .find_map(|n| match n {
                Node::Folder(f) => Some(f),
                _ => None,
            })
            .expect("文件夹");
        assert_eq!(folder.children.len(), 2);
        let req_names: Vec<&str> = folder
            .children
            .iter()
            .map(|n| match n {
                Node::Request(r) => r.name.as_str(),
                Node::Folder(_) => "",
            })
            .collect();
        // 自然排序：列(U+5217) < 详(U+8BE6)
        assert_eq!(req_names, vec!["查询列表", "查询详情"]);
    }

    #[test]
    fn scan_applies_order_list_from_meta() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("c/_collection.yaml"),
            "type: collection\nversion: 1\norder:\n  - b.yaml\n  - a.yaml\n",
        );
        write(&root.join("c/a.yaml"), request_yaml());
        write(&root.join("c/b.yaml"), request_yaml());
        // 新同事加的文件：不在清单里，按默认顺序追加在末尾
        write(&root.join("c/new.yaml"), request_yaml());

        let snap = scan(root).expect("扫描失败");
        let names: Vec<String> = snap.collections[0]
            .children
            .iter()
            .map(|n| match n {
                Node::Request(r) => r.name.clone(),
                Node::Folder(f) => f.name.clone(),
            })
            .collect();
        assert_eq!(names, vec!["b", "a", "new"]);
    }

    #[test]
    fn scan_reads_folder_order_too() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(
            &root.join("c/_collection.yaml"),
            "type: collection\nversion: 1\n",
        );
        write(
            &root.join("c/f/_folder.yaml"),
            "type: folder\nversion: 1\norder:\n  - 2.yaml\n  - 1.yaml\n",
        );
        write(&root.join("c/f/1.yaml"), request_yaml());
        write(&root.join("c/f/2.yaml"), request_yaml());

        let snap = scan(root).expect("扫描失败");
        let folder = snap.collections[0]
            .children
            .iter()
            .find_map(|n| match n {
                Node::Folder(f) => Some(f),
                _ => None,
            })
            .expect("文件夹");
        let names: Vec<String> = folder
            .children
            .iter()
            .map(|n| match n {
                Node::Request(r) => r.name.clone(),
                Node::Folder(_) => "".to_string(),
            })
            .collect();
        assert_eq!(names, vec!["2", "1"]);
    }

    #[test]
    fn scan_skips_symlinked_directories() {
        #[cfg(unix)]
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            write(
                &root.join("c/_collection.yaml"),
                "type: collection\nversion: 1\n",
            );
            write(&root.join("outside/x.yaml"), request_yaml());
            std::os::unix::fs::symlink(root.join("outside"), root.join("c/link")).expect("symlink");
            let snap = scan(root).expect("扫描失败");
            let folder = snap.collections[0].children.iter().find_map(|n| match n {
                Node::Folder(f) => Some(f),
                _ => None,
            });
            assert!(folder.is_none(), "符号链接目录不跟随");
        }
    }

    #[test]
    fn scan_missing_root_is_not_found() {
        let tmp = tempfile::tempdir().unwrap();
        let e = scan(&tmp.path().join("nope")).unwrap_err();
        assert!(matches!(e, CoreError::NotFound(_)));
    }

    #[test]
    fn snapshot_serializes_for_ipc() {
        let snap = WorkspaceSnapshot {
            root: PathBuf::from("/w"),
            collections: vec![CollectionNode {
                name: "c".into(),
                path: PathBuf::from("/w/c"),
                children: vec![Node::Request(RequestNode {
                    name: "r".into(),
                    path: PathBuf::from("/w/c/r.yaml"),
                })],
            }],
            environments: vec![EnvironmentRef {
                name: "dev".into(),
                path: PathBuf::from("/w/environments/dev.yaml"),
            }],
        };
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["collections"][0]["children"][0]["kind"], "request");
        assert_eq!(json["environments"][0]["name"], "dev");
    }
}
