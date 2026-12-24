//! 请求历史（LP2-19，技术文档 6.11）。
//!
//! 历史必须放在仓库之外：`<应用数据目录>/history/<工作区键>/requests.jsonl`，
//! 一行一条。不保存响应体；请求体文本超过 256 KiB 时截断。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::model::{Body, RequestDoc};
use crate::settings::Settings;
use crate::vars::dynamic::now_iso;

/// 单条历史记录（技术文档 6.11 的字段表）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: u64,
    pub time: String,
    pub request_path: Option<String>,
    pub request: RequestDoc,
    pub method: String,
    pub url: String,
    pub environment: Option<String>,
    pub response: Option<HistoryResponse>,
    pub run_id: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryResponse {
    pub status: u16,
    pub total_ms: u64,
    pub body_bytes: usize,
}

/// 存储的请求体文本上限（技术文档 6.11）。
const MAX_BODY_TEXT: usize = 256 * 1024;

const FILE_NAME: &str = "requests.jsonl";

/// 工作区键：路径的 FNV-1a 64 位哈希（十六进制）。
/// 历史目录名不含原始路径，避免特殊字符问题。
pub fn workspace_key(root: &Path) -> String {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET;
    for byte in root.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:016x}")
}

pub fn workspace_history_dir(data_dir: &Path, root: &Path) -> PathBuf {
    data_dir.join("history").join(workspace_key(root))
}

/// 当前时间做记录 ID（纳秒时间戳，同机唯一）。
pub fn new_id() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// 追加一条历史记录（技术文档 6.11：管线结束后无论成功失败都写入）。
pub fn record(data_dir: &Path, root: &Path, mut entry: HistoryEntry) -> std::io::Result<()> {
    if entry.time.is_empty() {
        entry.time = now_iso();
    }
    if entry.id == 0 {
        entry.id = new_id();
    }
    truncate_request_body(&mut entry.request);

    let dir = workspace_history_dir(data_dir, root);
    fs::create_dir_all(&dir)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(FILE_NAME))?;
    use std::io::Write;
    writeln!(
        file,
        "{}",
        serde_json::to_string(&entry).expect("序列化不会失败")
    )
}

/// 请求体文本超限时截断；文件字段只保留路径（本就只有路径）。
fn truncate_request_body(doc: &mut RequestDoc) {
    if let Some(body) = &mut doc.body {
        if let Some(raw) = &mut body.raw {
            if raw.text.len() > MAX_BODY_TEXT {
                raw.text = format!(
                    "{}\n…（历史记录中已截断）",
                    raw.text.chars().take(MAX_BODY_TEXT).collect::<String>()
                );
            }
        }
    }
    if let Some(body) = &mut doc.body {
        if let Some(rows) = &mut body.urlencoded {
            for row in rows {
                if row.value.len() > MAX_BODY_TEXT {
                    row.value = row.value.chars().take(MAX_BODY_TEXT).collect();
                }
            }
        }
        let _ = Body::default();
    }
}

/// 按时间倒序列出历史（offset 从最新开始计）。
pub fn list(data_dir: &Path, root: &Path, limit: u32, offset: u32) -> Vec<HistoryEntry> {
    let mut entries = read_all(data_dir, root);
    entries.reverse();
    entries
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect()
}

fn read_all(data_dir: &Path, root: &Path) -> Vec<HistoryEntry> {
    let path = workspace_history_dir(data_dir, root).join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut entries = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<HistoryEntry>(line) {
            Ok(entry) => entries.push(entry),
            Err(e) => warn!(line = i, error = %e, "历史记录行损坏，跳过"),
        }
    }
    entries
}

/// 删除指定 id 的记录，返回删除条数。
pub fn delete_entries(data_dir: &Path, root: &Path, ids: &[u64]) -> Result<usize, std::io::Error> {
    let entries = read_all(data_dir, root);
    let before = entries.len();
    let kept: Vec<&HistoryEntry> = entries.iter().filter(|e| !ids.contains(&e.id)).collect();
    rewrite(data_dir, root, &kept)?;
    Ok(before - kept.len())
}

/// 清空工作区历史，返回删除条数。
pub fn clear(data_dir: &Path, root: &Path) -> Result<usize, std::io::Error> {
    let entries = read_all(data_dir, root);
    let path = workspace_history_dir(data_dir, root).join(FILE_NAME);
    if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(entries.len())
}

/// 保留策略清理（技术文档 6.11：下次启动时执行）。
/// 对历史目录下的每个工作区：超过保留天数的删除，条数超过上限的只留最新。
pub fn cleanup(data_dir: &Path, settings: &Settings) -> usize {
    let history_root = data_dir.join("history");
    let Ok(dirs) = fs::read_dir(&history_root) else {
        return 0;
    };
    let mut removed = 0;
    for dir in dirs.flatten() {
        if !dir.path().is_dir() {
            continue;
        }
        let entries = read_all_dir(&dir.path());
        let cutoff = iso_utc_epoch_minus_days(settings.history.max_age_days);
        let before = entries.len();
        let mut kept: Vec<HistoryEntry> = entries
            .into_iter()
            .filter(|e| iso_to_epoch(&e.time).map(|t| t >= cutoff).unwrap_or(true))
            .collect();
        // 按时间排序后只留最新的 max_entries 条
        kept.sort_by(|a, b| b.time.cmp(&a.time));
        if kept.len() > settings.history.max_entries as usize {
            kept.truncate(settings.history.max_entries as usize);
        }
        removed += before.saturating_sub(kept.len());
        if let Err(e) = rewrite_dir(&dir.path(), &kept.iter().collect::<Vec<_>>()) {
            warn!(dir = %dir.path().display(), error = %e, "历史清理失败");
        }
    }
    if removed > 0 {
        tracing::info!(removed, "历史记录按保留策略清理");
    }
    removed
}

fn read_all_dir(dir: &Path) -> Vec<HistoryEntry> {
    let path = dir.join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<HistoryEntry>(line).ok())
        .collect()
}

fn rewrite(data_dir: &Path, root: &Path, entries: &[&HistoryEntry]) -> Result<(), std::io::Error> {
    rewrite_dir(&workspace_history_dir(data_dir, root), entries)
}

fn rewrite_dir(dir: &Path, entries: &[&HistoryEntry]) -> Result<(), std::io::Error> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".lanpostman-history-{}.tmp", std::process::id()));
    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)?;
        for entry in entries {
            writeln!(
                f,
                "{}",
                serde_json::to_string(entry).expect("序列化不会失败")
            )?;
        }
        f.sync_all()?;
    }
    fs::rename(&tmp, dir.join(FILE_NAME))
}

/// ISO 8601（`YYYY-MM-DDTHH:MM:SSZ`）转 Unix 秒；解析失败返回 None。
fn iso_to_epoch(iso: &str) -> Option<u64> {
    let (date, time) = iso.strip_suffix('Z')?.split_once('T')?;
    let (y, m, d) = {
        let mut it = date.split('-');
        (it.next()?, it.next()?, it.next()?)
    };
    let (h, mi, s) = {
        let mut it = time.split(':');
        (it.next()?, it.next()?, it.next()?)
    };
    let y: i64 = y.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    let d: u32 = d.parse().ok()?;
    let h: u64 = h.parse().ok()?;
    let mi: u64 = mi.parse().ok()?;
    let s: u64 = s.parse().ok()?;
    let days = days_from_civil(y, m, d);
    Some((days as u64) * 86_400 + h * 3600 + mi * 60 + s)
}

/// Howard Hinnant 的 days_from_civil。
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn iso_utc_epoch_minus_days(days: u32) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(u64::from(days) * 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::HistorySettings;

    fn entry(id: u64, time: &str, url: &str) -> HistoryEntry {
        HistoryEntry {
            id,
            time: time.to_string(),
            request_path: None,
            request: RequestDoc {
                url: url.to_string(),
                ..Default::default()
            },
            method: "GET".into(),
            url: url.to_string(),
            environment: Some("dev".into()),
            response: Some(HistoryResponse {
                status: 200,
                total_ms: 42,
                body_bytes: 11,
            }),
            run_id: 1,
        }
    }

    #[test]
    fn record_list_roundtrip_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        fs::create_dir_all(&root).unwrap();
        record(tmp.path(), &root, entry(1, "2026-01-01T00:00:00Z", "/a")).unwrap();
        record(tmp.path(), &root, entry(2, "2026-01-02T00:00:00Z", "/b")).unwrap();
        record(tmp.path(), &root, entry(3, "2026-01-03T00:00:00Z", "/c")).unwrap();

        let listed = list(tmp.path(), &root, 10, 0);
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].url, "/c", "最新的在前");
        assert_eq!(list(tmp.path(), &root, 1, 1)[0].url, "/b");
        assert!(list(tmp.path(), &root, 10, 3).is_empty());
    }

    #[test]
    fn delete_and_clear() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        fs::create_dir_all(&root).unwrap();
        for (id, url) in [(1u64, "/a"), (2, "/b"), (3, "/c")] {
            record(tmp.path(), &root, entry(id, "2026-01-01T00:00:00Z", url)).unwrap();
        }
        assert_eq!(delete_entries(tmp.path(), &root, &[2]).unwrap(), 1);
        let listed = list(tmp.path(), &root, 10, 0);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|e| e.id != 2));

        assert_eq!(clear(tmp.path(), &root).unwrap(), 2);
        assert!(list(tmp.path(), &root, 10, 0).is_empty());
    }

    #[test]
    fn cleanup_drops_old_and_over_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        fs::create_dir_all(&root).unwrap();
        // 时间相对当前时钟生成：400 天前的过期，近 5 天的保留
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let old_time = crate::vars::dynamic::iso_utc(now_secs - 400 * 86_400);
        record(tmp.path(), &root, entry(1, &old_time, "/old")).unwrap();
        for i in 2..=6u64 {
            let t = crate::vars::dynamic::iso_utc(now_secs - (i - 2) * 86_400);
            record(tmp.path(), &root, entry(i, &t, &format!("/{i}"))).unwrap();
        }

        let settings = Settings {
            history: HistorySettings {
                enabled: true,
                max_entries: 3,
                max_age_days: 30,
            },
            ..Default::default()
        };
        let removed = cleanup(tmp.path(), &settings);
        assert_eq!(removed, 3, "1 条过期 + 2 条超限");
        let listed = list(tmp.path(), &root, 10, 0);
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|e| e.id != 1), "过期记录已删");
    }

    #[test]
    fn long_body_is_truncated_in_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        fs::create_dir_all(&root).unwrap();
        let mut doc = RequestDoc {
            ..Default::default()
        };
        doc.body = Some(Body::raw(
            crate::model::RawLanguage::Text,
            "x".repeat(300 * 1024),
        ));
        let mut entry = entry(1, "2026-01-01T00:00:00Z", "/a");
        entry.request = doc;
        record(tmp.path(), &root, entry).unwrap();
        let listed = list(tmp.path(), &root, 1, 0);
        let text = listed[0]
            .request
            .body
            .as_ref()
            .unwrap()
            .raw
            .as_ref()
            .unwrap()
            .text
            .clone();
        assert!(text.len() < 300 * 1024);
        assert!(text.contains("已截断"));
    }

    #[test]
    fn workspace_key_is_stable_and_path_free() {
        let k = workspace_key(Path::new("C:\\work\\api"));
        assert_eq!(k.len(), 16);
        assert_eq!(k, workspace_key(Path::new("C:\\work\\api")));
        assert_ne!(k, workspace_key(Path::new("C:\\work\\other")));
    }

    #[test]
    fn iso_parse_roundtrip() {
        assert_eq!(iso_to_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert!(iso_to_epoch("2026-12-24T00:00:00Z").is_some());
        assert_eq!(iso_to_epoch("garbage"), None);
    }
}
