//! 应用数据目录（技术文档 6.12）。

use std::path::PathBuf;

/// 应用数据目录。Windows 上是 `%LOCALAPPDATA%\lanpostman`；
/// 系统没有本地数据目录时退回临时目录（仅开发环境会遇到）。
pub fn app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("lanpostman")
}

/// 日志目录，按天轮转（技术文档 9.2）。
pub fn logs_dir() -> PathBuf {
    app_data_dir().join("logs")
}

/// 历史记录目录。历史记录必须放在仓库之外（技术文档 6.11）。
pub fn history_dir() -> PathBuf {
    app_data_dir().join("history")
}
