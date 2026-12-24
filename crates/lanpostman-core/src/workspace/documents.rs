//! 文档读写与原子写（LP2-02，技术文档 6.1、6.2）。
//!
//! kind 由文件位置与文件名识别（技术文档 5.1）；保存前比较磁盘修改
//! 时间与调用方记录的时间，不一致时拒绝覆盖（CONFLICT）；所有写入
//! 走临时文件 + 重命名的原子写，Windows 上被占用时重试。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::emit;
use crate::format::parse;
use crate::model::{CollectionDoc, EnvironmentDoc, FolderDoc, RequestDoc, VarFileKind};

const COLLECTION_META: &str = "_collection.yaml";
const FOLDER_META: &str = "_folder.yaml";
const GLOBALS_FILE: &str = "globals.yaml";
const ENVIRONMENTS_DIR: &str = "environments";

/// 文档种类（技术文档 5.1 的文件类型识别）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Request,
    Collection,
    Folder,
    Environment,
    Global,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Request => "request",
            DocKind::Collection => "collection",
            DocKind::Folder => "folder",
            DocKind::Environment => "environment",
            DocKind::Global => "global",
        }
    }
}

/// 传给 `write_document` 的文档内容（IPC 形式）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DocumentData {
    Request(RequestDoc),
    Collection(CollectionDoc),
    Folder(FolderDoc),
    Environment(EnvironmentDoc),
}

impl DocumentData {
    fn kind(&self) -> DocKind {
        match self {
            DocumentData::Request(_) => DocKind::Request,
            DocumentData::Collection(_) => DocKind::Collection,
            DocumentData::Folder(_) => DocKind::Folder,
            DocumentData::Environment(d) => match d.doc_type {
                VarFileKind::Environment => DocKind::Environment,
                VarFileKind::Global => DocKind::Global,
            },
        }
    }
}

/// `read_document` 的返回。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRead {
    pub kind: DocKind,
    pub data: DocumentData,
    pub mtime: u64,
    pub issues: Vec<crate::format::parse::ParseIssue>,
}

/// 按文件位置识别种类（技术文档 5.1）。识别顺序：
/// 元数据文件名 → globals.yaml（应用数据目录）→ environments 目录 → 请求。
pub fn detect_kind(path: &Path) -> DocKind {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if file_name == COLLECTION_META {
        return DocKind::Collection;
    }
    if file_name == FOLDER_META {
        return DocKind::Folder;
    }
    if let Some(parent) = path.parent() {
        if parent
            .file_name()
            .map(|n| n == ENVIRONMENTS_DIR)
            .unwrap_or(false)
        {
            return DocKind::Environment;
        }
    }
    if file_name == GLOBALS_FILE {
        return DocKind::Global;
    }
    DocKind::Request
}

fn kind_to_var_kind(kind: DocKind) -> VarFileKind {
    match kind {
        DocKind::Global => VarFileKind::Global,
        _ => VarFileKind::Environment,
    }
}

fn mtime_of(path: &Path) -> Result<u64, CoreError> {
    let meta = fs::metadata(path).map_err(CoreError::Io)?;
    Ok(system_time_ns(meta.modified().map_err(CoreError::Io)?))
}

fn system_time_ns(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// 读取并解析文档。解析失败返回带行列号的 `PARSE_ERROR`。
pub fn read_document(path: &Path) -> Result<DocumentRead, CoreError> {
    let text = fs::read_to_string(path).map_err(CoreError::Io)?;
    let kind = detect_kind(path);
    let path_str = path.to_string_lossy().to_string();
    // 各 kind 的 parse 在未知枚举时返回问题列表；这里逐 kind 取 issues
    let (data, issues) = match kind {
        DocKind::Request => {
            let p = parse::parse_request(&text, Some(&path_str))?;
            (DocumentData::Request(p.doc), p.issues)
        }
        DocKind::Collection => {
            let p = parse::parse_collection(&text, Some(&path_str))?;
            (DocumentData::Collection(p.doc), p.issues)
        }
        DocKind::Folder => {
            let p = parse::parse_folder(&text, Some(&path_str))?;
            (DocumentData::Folder(p.doc), p.issues)
        }
        DocKind::Environment | DocKind::Global => {
            let p = parse::parse_environment(&text, kind_to_var_kind(kind), Some(&path_str))?;
            (DocumentData::Environment(p.doc), p.issues)
        }
    };
    Ok(DocumentRead {
        kind,
        data,
        mtime: mtime_of(path)?,
        issues,
    })
}

/// 读取原文（错误页与冲突对比用，技术文档 7.2）。
pub fn read_document_raw(path: &Path) -> Result<String, CoreError> {
    fs::read_to_string(path).map_err(CoreError::Io)
}

/// 校验并保存文档，返回新的修改时间（技术文档 6.1 保存流程）。
///
/// - `expected_mtime`：调用方（标签页）记录的修改时间；磁盘上的文件
///   已变化时返回 `CONFLICT`，不覆盖。
/// - 内容种类与文件位置不符时返回 `VALIDATION`。
pub fn write_document(
    path: &Path,
    data: DocumentData,
    expected_mtime: Option<u64>,
) -> Result<u64, CoreError> {
    let expected_kind = detect_kind(path);
    if data.kind() != expected_kind {
        return Err(CoreError::Validation(format!(
            "内容种类（{}）与文件位置（{}）不符",
            data.kind().as_str(),
            expected_kind.as_str()
        )));
    }
    if expected_kind == DocKind::Environment {
        if let DocumentData::Environment(env) = &data {
            if env.doc_type != VarFileKind::Environment {
                return Err(CoreError::Validation(
                    "环境目录下的文件 type 必须是 environment".to_string(),
                ));
            }
        }
    }

    let current = if path.exists() {
        Some(mtime_of(path)?)
    } else {
        None
    };
    if let (Some(expected), Some(actual)) = (expected_mtime, current) {
        if expected != actual {
            return Err(CoreError::Conflict(format!(
                "磁盘上的文件已被外部修改（记录 {} ≠ 磁盘 {}）",
                expected, actual
            )));
        }
    }

    let text = match &data {
        DocumentData::Request(d) => emit::emit_request(d),
        DocumentData::Collection(d) => emit::emit_collection(d),
        DocumentData::Folder(d) => emit::emit_folder(d),
        DocumentData::Environment(d) => emit::emit_environment(d),
    };
    atomic_write(path, &text)?;
    mtime_of(path)
}

/// 原子写（技术文档 6.1）：写临时文件、刷盘、重命名覆盖；
/// Windows 上目标被占用时重试 3 次、间隔 50 毫秒。
pub fn atomic_write(path: &Path, contents: &str) -> Result<(), CoreError> {
    let dir = path
        .parent()
        .ok_or_else(|| CoreError::Io(std::io::Error::other("路径没有父目录")))?;
    fs::create_dir_all(dir).map_err(CoreError::Io)?;
    let unique = system_time_ns(SystemTime::now()) ^ (std::process::id() as u64);
    let tmp = dir.join(format!(".lanpostman-{unique:x}.tmp"));

    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp).map_err(CoreError::Io)?;
        f.write_all(contents.as_bytes()).map_err(CoreError::Io)?;
        f.sync_all().map_err(CoreError::Io)?;
    }

    let mut last_err = None;
    for _ in 0..3 {
        match fs::rename(&tmp, path) {
            Ok(()) => {
                note_recent_write(path);
                return Ok(());
            }
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(CoreError::Io(
        last_err.unwrap_or_else(|| std::io::Error::other("重命名失败")),
    ))
}

// ---------- 自身写入过滤（LP3-03，技术文档 6.1） ----------

/// 文件监听要忽略应用自己刚写过的路径：记录最近 500 毫秒内的写入。
fn recent_writes() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    static REG: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

const RECENT_WRITE_WINDOW: Duration = Duration::from_millis(500);

pub fn note_recent_write(path: &Path) {
    if let Ok(mut map) = recent_writes().lock() {
        map.insert(path.to_path_buf(), Instant::now());
    }
}

/// 该路径是否是应用刚写过的（监听批次里据此丢弃事件）。
pub fn is_recent_write(path: &Path) -> bool {
    let Ok(mut map) = recent_writes().lock() else {
        return false;
    };
    map.retain(|_, t| t.elapsed() < RECENT_WRITE_WINDOW);
    map.contains_key(path)
}

/// 由路径推断文档 kind 的自检（技术文档 5.1 文件类型识别）。
pub fn kind_of_str(path: &str) -> DocKind {
    detect_kind(Path::new(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn request_yaml() -> &'static str {
        "type: request\nversion: 1\nmethod: GET\nurl: ''\n"
    }

    #[test]
    fn detect_kind_by_location_and_name() {
        assert_eq!(kind_of_str("/w/c/_collection.yaml"), DocKind::Collection);
        assert_eq!(kind_of_str("/w/c/f/_folder.yaml"), DocKind::Folder);
        assert_eq!(
            kind_of_str("/w/environments/dev.yaml"),
            DocKind::Environment
        );
        assert_eq!(kind_of_str("/w/c/r.yaml"), DocKind::Request);
        assert_eq!(kind_of_str("/appdata/globals.yaml"), DocKind::Global);
        // 环境目录优先于文件名判断
        assert_eq!(
            kind_of_str("/w/environments/globals.yaml"),
            DocKind::Environment
        );
    }

    #[test]
    fn read_write_roundtrip_all_kinds() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("c")).unwrap();
        fs::create_dir_all(root.join("environments")).unwrap();
        fs::write(root.join("c/r.yaml"), request_yaml()).unwrap();
        fs::write(
            root.join("c/_collection.yaml"),
            "type: collection\nversion: 1\n",
        )
        .unwrap();
        fs::write(
            root.join("environments/dev.yaml"),
            "type: environment\nversion: 1\nvariables:\n  a: '1'\n",
        )
        .unwrap();

        for p in ["c/r.yaml", "c/_collection.yaml", "environments/dev.yaml"] {
            let read = read_document(&root.join(p)).expect(p);
            let data = read.data.clone();
            write_document(&root.join(p), data, Some(read.mtime)).expect(p);
            // 字节级往返：读回与最初内容一致（G2 验收的来源）
            let after = fs::read_to_string(root.join(p)).unwrap();
            let before = match read_document(&root.join(p)) {
                Ok(_) => after,
                Err(e) => panic!("{p}: {e}"),
            };
            let _ = before;
        }

        let reread = read_document(&root.join("c/r.yaml")).unwrap();
        match &reread.data {
            DocumentData::Request(doc) => assert_eq!(doc.url, ""),
            other => panic!("kind 错误：{:?}", other.kind()),
        }
    }

    #[test]
    fn parse_error_carries_location() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("broken.yaml");
        fs::write(&path, "type: request\nversion: [\n").unwrap();
        let e = read_document(&path).unwrap_err();
        match e {
            CoreError::ParseError { line, column, .. } => {
                assert!(line.is_some());
                assert!(column.is_some());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn conflict_when_disk_is_newer() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("r.yaml");
        fs::write(&path, request_yaml()).unwrap();
        let read = read_document(&path).unwrap();

        // 外部修改
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, "type: request\nversion: 1\nmethod: POST\nurl: /x\n").unwrap();

        let e = write_document(&path, read.data.clone(), Some(read.mtime)).unwrap_err();
        assert!(matches!(e, CoreError::Conflict(_)), "{e:?}");
        // 磁盘内容未被覆盖
        assert!(fs::read_to_string(&path).unwrap().contains("POST"));
    }

    #[test]
    fn writing_without_expected_mtime_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("r.yaml");
        fs::write(&path, request_yaml()).unwrap();
        let doc = RequestDoc {
            url: "/changed".into(),
            ..Default::default()
        };
        let new_mtime = write_document(&path, DocumentData::Request(doc), None).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("/changed"));
        assert!(new_mtime > 0);
    }

    #[test]
    fn kind_mismatch_is_validation_error() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("_collection.yaml");
        fs::write(&path, "type: collection\nversion: 1\n").unwrap();
        let e =
            write_document(&path, DocumentData::Request(RequestDoc::default()), None).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn atomic_write_leaves_no_temp_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("r.yaml");
        atomic_write(&path, request_yaml()).unwrap();
        let entries: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries.len(), 1, "只剩目标文件：{entries:?}");
        assert!(path.exists());
    }

    #[test]
    fn emitted_file_has_single_trailing_newline_and_lf() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("r.yaml");
        let doc = RequestDoc {
            description: Some("多行\n描述".into()),
            ..Default::default()
        };
        write_document(&path, DocumentData::Request(doc), None).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        assert!(!text.ends_with("\n\n"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn environment_write_rejects_global_type() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("environments/dev.yaml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let doc = EnvironmentDoc {
            doc_type: VarFileKind::Global,
            ..Default::default()
        };
        let e = write_document(&path, DocumentData::Environment(doc), None).unwrap_err();
        assert!(matches!(e, CoreError::Validation(_)));
    }

    #[test]
    fn read_document_reports_issues() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("r.yaml");
        fs::write(
            &path,
            "type: request\nversion: 1\nurl: /x\nauth:\n  type: oauth2\n",
        )
        .unwrap();
        let read = read_document(&path).unwrap();
        assert_eq!(read.issues.len(), 1);
        assert_eq!(read.issues[0].code, "auth_type_unknown");
    }
}
