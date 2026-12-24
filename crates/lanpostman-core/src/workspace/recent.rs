//! 最近打开的工作区（LP2-01，技术文档 6.12）。
//!
//! 记录在应用数据目录的 `workspaces.json`；文件损坏时回退为空。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

const FILE_NAME: &str = "workspaces.json";
const MAX_RECENT: usize = 10;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RecentWorkspaces {
    recent: Vec<PathBuf>,
    /// 每个工作区的界面状态（LP3-10，技术文档 6.1）。
    ui: BTreeMap<String, WorkspaceUi>,
}

/// 工作区的界面状态：选中环境、展开的目录、打开的标签页路径。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceUi {
    pub selected_environment: Option<String>,
    pub expanded_paths: Vec<String>,
    pub open_tab_paths: Vec<String>,
}

fn read_file(data_dir: &Path) -> RecentWorkspaces {
    let path = data_dir.join(FILE_NAME);
    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<RecentWorkspaces>(&text) {
            Ok(parsed) => parsed,
            Err(e) => {
                warn!(path = %path.display(), error = %e, "workspaces.json 损坏，忽略");
                RecentWorkspaces::default()
            }
        },
        Err(_) => RecentWorkspaces::default(),
    }
}

/// 最近打开的工作区列表，最近的在前。
pub fn load_recent(data_dir: &Path) -> Vec<PathBuf> {
    read_file(data_dir).recent
}

/// 读取工作区的界面状态；文件缺失或损坏时返回默认值。
pub fn load_ui(data_dir: &Path, root: &Path) -> WorkspaceUi {
    read_file(data_dir)
        .ui
        .get(&root.to_string_lossy().to_string())
        .cloned()
        .unwrap_or_default()
}

/// 保存工作区的界面状态（保留其他工作区的条目与最近列表）。
pub fn save_ui(data_dir: &Path, root: &Path, ui: &WorkspaceUi) -> Result<(), std::io::Error> {
    let mut parsed = read_file(data_dir);
    parsed
        .ui
        .insert(root.to_string_lossy().to_string(), ui.clone());
    fs::create_dir_all(data_dir)?;
    let text = serde_json::to_string_pretty(&parsed).expect("序列化不会失败");
    fs::write(data_dir.join(FILE_NAME), text)
}

/// 记录一次打开：去重、提到最前、上限 [`MAX_RECENT`]。
pub fn record_recent(data_dir: &Path, root: &Path) -> Result<(), std::io::Error> {
    let mut parsed = read_file(data_dir);
    parsed.recent.retain(|p| p != root);
    parsed.recent.insert(0, root.to_path_buf());
    parsed.recent.truncate(MAX_RECENT);

    fs::create_dir_all(data_dir)?;
    let text = serde_json::to_string_pretty(&parsed).expect("序列化不会失败");
    fs::write(data_dir.join(FILE_NAME), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_dedupes_and_caps() {
        let tmp = tempfile::tempdir().unwrap();
        let mk = |i| tmp.path().join(format!("w{i}"));
        for i in 0..12 {
            record_recent(tmp.path(), &mk(i)).unwrap();
        }
        let recent = load_recent(tmp.path());
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!(recent[0], mk(11));

        // 重新打开旧的：提到最前，不重复
        record_recent(tmp.path(), &mk(9)).unwrap();
        let recent = load_recent(tmp.path());
        assert_eq!(recent[0], mk(9));
        assert_eq!(recent.iter().filter(|p| *p == &mk(9)).count(), 1);
    }

    #[test]
    fn missing_file_is_empty_and_corrupt_is_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load_recent(tmp.path()).is_empty());
        std::fs::write(tmp.path().join(FILE_NAME), "{ not json").unwrap();
        assert!(load_recent(tmp.path()).is_empty());
    }

    #[test]
    fn ui_state_roundtrip_per_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w1");
        let other = tmp.path().join("w2");
        let ui = WorkspaceUi {
            selected_environment: Some("dev".into()),
            expanded_paths: vec!["/w1/c".into()],
            open_tab_paths: vec!["/w1/c/r.yaml".into()],
        };
        save_ui(tmp.path(), &root, &ui).unwrap();
        // 另一个工作区互不影响
        assert_eq!(load_ui(tmp.path(), &other), WorkspaceUi::default());
        // 记录最近打开不覆盖 ui
        record_recent(tmp.path(), &root).unwrap();
        assert_eq!(load_ui(tmp.path(), &root), ui);
        // 更新另一个工作区的 ui，前者不变
        save_ui(tmp.path(), &other, &WorkspaceUi::default()).unwrap();
        assert_eq!(load_ui(tmp.path(), &root), ui);
    }
}
