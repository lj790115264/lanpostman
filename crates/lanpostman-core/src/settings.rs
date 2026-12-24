//! 应用设置（技术文档 6.12）。
//!
//! 存放在应用数据目录的 `settings.json`。文件缺失或损坏时回退到默认值；
//! 应用不认识的字段原样保留，保存时写回。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};
use tracing::warn;

pub const FILE_NAME: &str = "settings.json";

pub const DEFAULT_TIMEOUT_MS: u32 = 30000;
pub const DEFAULT_MAX_REDIRECTS: u32 = 10;
pub const DEFAULT_MAX_RESPONSE_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_SCRIPT_TIMEOUT_MS: u32 = 10000;
pub const DEFAULT_SCRIPT_MEMORY_MB: u32 = 64;
pub const DEFAULT_AUTOSAVE_DELAY_MS: u32 = 1000;
pub const DEFAULT_HISTORY_MAX_ENTRIES: u32 = 500;
pub const DEFAULT_HISTORY_MAX_AGE_DAYS: u32 = 30;
pub const DEFAULT_FONT_SIZE: u32 = 14;

/// 完整的应用设置。`extra` 保存应用不认识的字段，保证无损往返。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub network: NetworkSettings,
    pub script: ScriptSettings,
    pub editor: EditorSettings,
    pub history: HistorySettings,
    pub ui: UiSettings,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// 代理模式：跟随系统、不使用代理、手动指定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    System,
    None,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkSettings {
    /// 请求超时，毫秒；0 表示不限（技术文档 6.4）。
    pub timeout: u32,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub ssl_verify: bool,
    /// 追加信任的 CA，PEM 文本列表（技术文档 6.4）。
    pub custom_ca_pems: Vec<String>,
    pub proxy_mode: ProxyMode,
    pub proxy_url: String,
    /// 响应体读取上限，字节（技术文档 6.4）。
    pub max_response_bytes: u64,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT_MS,
            follow_redirects: true,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            ssl_verify: true,
            custom_ca_pems: Vec::new(),
            proxy_mode: ProxyMode::System,
            proxy_url: String::new(),
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptSettings {
    pub script_timeout_ms: u32,
    pub script_memory_mb: u32,
}

impl Default for ScriptSettings {
    fn default() -> Self {
        Self {
            script_timeout_ms: DEFAULT_SCRIPT_TIMEOUT_MS,
            script_memory_mb: DEFAULT_SCRIPT_MEMORY_MB,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EditorSettings {
    /// 自动保存（技术文档 6.1）。
    pub autosave: bool,
    pub autosave_delay_ms: u32,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            autosave: true,
            autosave_delay_ms: DEFAULT_AUTOSAVE_DELAY_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistorySettings {
    pub enabled: bool,
    pub max_entries: u32,
    pub max_age_days: u32,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: DEFAULT_HISTORY_MAX_ENTRIES,
            max_age_days: DEFAULT_HISTORY_MAX_AGE_DAYS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiSettings {
    /// v1 只有 zh-CN（技术文档 8.6）。
    pub language: String,
    pub font_size: u32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: "zh-CN".to_string(),
            font_size: DEFAULT_FONT_SIZE,
        }
    }
}

/// 读取设置。文件缺失、无法读取或损坏时返回默认值并记日志。
pub fn load_settings(dir: &Path) -> Settings {
    let path = dir.join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "读取设置文件失败，使用默认设置");
            return Settings::default();
        }
    };
    match serde_json::from_str(&text) {
        Ok(settings) => settings,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "设置文件损坏，使用默认设置");
            Settings::default()
        }
    }
}

/// 保存设置。目录不存在时创建。
pub fn save_settings(dir: &Path, settings: &Settings) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(settings).expect("Settings 序列化不会失败");
    fs::write(dir.join(FILE_NAME), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_returns_defaults() {
        let dir = tempdir().unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s, Settings::default());
        assert_eq!(s.network.timeout, DEFAULT_TIMEOUT_MS);
        assert_eq!(s.network.proxy_mode, ProxyMode::System);
        assert_eq!(s.ui.language, "zh-CN");
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), "{ not json").unwrap();
        assert_eq!(load_settings(dir.path()), Settings::default());
    }

    #[test]
    fn wrong_typed_field_falls_back_to_defaults() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(FILE_NAME),
            r#"{ "network": { "timeout": "abc" } }"#,
        )
        .unwrap();
        assert_eq!(load_settings(dir.path()), Settings::default());
    }

    #[test]
    fn partial_settings_merge_with_defaults() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(FILE_NAME),
            r#"{ "network": { "timeout": 1, "followRedirects": false }, "history": { "enabled": false } }"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.network.timeout, 1);
        assert!(!s.network.follow_redirects);
        // 未指定的字段保持默认值
        assert_eq!(s.network.max_redirects, DEFAULT_MAX_REDIRECTS);
        assert!(!s.history.enabled);
        assert_eq!(s.history.max_entries, DEFAULT_HISTORY_MAX_ENTRIES);
    }

    #[test]
    fn unknown_fields_survive_roundtrip() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(FILE_NAME),
            r#"{ "network": { "timeout": 1 }, "futureTopLevel": true, "nested": { "x": [1] } }"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.extra.get("futureTopLevel"), Some(&Value::Bool(true)));
        assert_eq!(s.extra.get("nested").unwrap()["x"], serde_json::json!([1]));

        save_settings(dir.path(), &s).unwrap();
        let reloaded = load_settings(dir.path());
        assert_eq!(reloaded, s);
        let text = fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(text.contains("futureTopLevel"), "未知字段必须写回文件");
    }

    #[test]
    fn save_creates_missing_directory_and_roundtrips() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("a/b");
        let mut s = Settings::default();
        s.network.timeout = 5000;
        s.network.proxy_mode = ProxyMode::Custom;
        s.network.proxy_url = "http://proxy:8080".into();
        save_settings(&target, &s).unwrap();
        assert_eq!(load_settings(&target), s);
    }

    #[test]
    fn proxy_mode_uses_snake_case_values() {
        let json = serde_json::to_value(ProxyMode::Custom).unwrap();
        assert_eq!(json, "custom");
        let json = serde_json::to_value(ProxyMode::None).unwrap();
        assert_eq!(json, "none");
        let json = serde_json::to_value(ProxyMode::System).unwrap();
        assert_eq!(json, "system");
    }
}
