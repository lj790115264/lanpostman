//! 日志初始化（技术文档 9.2）。
//!
//! 结构化日志写入应用数据目录的 `logs/`，按天轮转；
//! `RUST_LOG` 环境变量可以覆盖级别（开发时输出到控制台用）。

use std::fs;
use tracing_subscriber::{fmt, EnvFilter};

pub fn init() {
    let logs_dir = lanpostman_core::paths::logs_dir();
    if let Err(e) = fs::create_dir_all(&logs_dir) {
        // 日志目录建不出来只影响排障，不阻断启动
        eprintln!("无法创建日志目录 {}: {e}", logs_dir.display());
        return;
    }

    let (writer, guard) = tracing_appender::non_blocking(tracing_appender::rolling::daily(
        &logs_dir,
        "lanpostman.log",
    ));
    // guard 的 drop 负责最终 flush；应用进程与日志写入器同生命周期，
    // 这里有意放弃退出时的最终 flush（技术文档 9.2 的取舍）。
    std::mem::forget(guard);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .init();
}
