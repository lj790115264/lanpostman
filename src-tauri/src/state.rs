//! 应用状态（技术文档 7.1）。
//!
//! 集中放在一个 `AppState`，用 `Mutex` 共享。
//! 文件监听在 LP3-03 接入；覆盖层按 LP4-09 的界面完善。
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

use lanpostman_core::pipeline::RunResult;
use lanpostman_core::vars::OverlayStore;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Default)]
pub struct AppState {
    /// 当前打开的工作区（技术文档 6.1）。
    pub workspace: Mutex<WorkspaceState>,
    /// 运行时覆盖层：脚本与提取写入的变量（技术文档 6.2）。
    pub overlay: Mutex<OverlayStore>,
    /// 运行注册表：进行中与最近的发送（技术文档 6.5）。
    pub runs: Mutex<RunRegistry>,
    /// 导入计划的暂存区（技术文档 6.9）。
    pub import_plans: Mutex<HashMap<String, serde_json::Value>>,
    /// 文件监听句柄（LP3-03）。drop 即停止监听。
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

impl AppState {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Default)]
pub struct WorkspaceState {
    pub root: Option<PathBuf>,
    /// 当前选中的环境名（技术文档 6.1 界面状态；持久化在 LP3-10）。
    pub selected_environment: Option<String>,
}

/// 运行注册表（技术文档 6.5）：保留最近 20 次发送的结果与响应体，
/// 响应体总量超过 256 MiB 时淘汰最早的已完成记录。
#[derive(Debug, Default)]
pub struct RunRegistry {
    next_id: u64,
    runs: HashMap<u64, RunRecord>,
    /// 插入顺序，用于淘汰最早的记录。
    order: VecDeque<u64>,
    done_body_bytes: usize,
}

const MAX_DONE_RUNS: usize = 20;
const MAX_TOTAL_BODY_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug)]
pub struct RunRecord {
    pub token: CancellationToken,
    pub state: RunState,
}

#[derive(Debug)]
pub enum RunState {
    Running,
    Done(Box<DonePayload>),
}

/// 已完成发送的结果与响应体（Box 打包，避免 `Running` 变体白白放大）。
#[derive(Debug)]
pub struct DonePayload {
    pub result: RunResult,
    pub body: Option<Vec<u8>>,
}

impl RunRegistry {
    /// 登记一次新发送，返回运行 ID。
    pub fn start(&mut self, token: CancellationToken) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.runs.insert(
            id,
            RunRecord {
                token,
                state: RunState::Running,
            },
        );
        id
    }

    /// 发送结束：保存结果并淘汰超限的旧记录。
    pub fn finish(&mut self, id: u64, result: RunResult, body: Option<Vec<u8>>) {
        if let Some(record) = self.runs.get_mut(&id) {
            self.done_body_bytes += body.as_ref().map_or(0, |b| b.len());
            record.state = RunState::Done(Box::new(DonePayload { result, body }));
            self.order.push_back(id);
        }
        // 淘汰最早的已完成记录（运行中的不淘汰）
        loop {
            let done_count = self
                .runs
                .values()
                .filter(|r| matches!(r.state, RunState::Done { .. }))
                .count();
            if done_count <= MAX_DONE_RUNS && self.done_body_bytes <= MAX_TOTAL_BODY_BYTES {
                break;
            }
            let victim = self
                .order
                .iter()
                .find(|id| {
                    self.runs
                        .get(*id)
                        .is_some_and(|r| matches!(r.state, RunState::Done { .. }))
                })
                .cloned();
            match victim {
                Some(id) => {
                    if let Some(record) = self.runs.remove(&id) {
                        if let RunState::Done(payload) = record.state {
                            self.done_body_bytes -= payload.body.as_ref().map_or(0, |b| b.len());
                        }
                    }
                    self.order.retain(|x| *x != id);
                }
                None => break,
            }
        }
    }

    pub fn get_result(&self, id: u64) -> Option<RunResult> {
        match self.runs.get(&id).map(|r| &r.state) {
            Some(RunState::Done(payload)) => Some(payload.result.clone()),
            _ => None,
        }
    }

    pub fn get_body(&self, id: u64) -> Option<Vec<u8>> {
        match self.runs.get(&id).map(|r| &r.state) {
            Some(RunState::Done(payload)) => payload.body.clone(),
            _ => None,
        }
    }

    pub fn cancel(&self, id: u64) {
        if let Some(record) = self.runs.get(&id) {
            record.token.cancel();
        }
    }
}
