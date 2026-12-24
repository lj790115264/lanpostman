//! 工作区相关纯规则。
//!
//! - `scan`：目录扫描与集合树（LP2-01）
//! - `documents`：文档读写、kind 识别、原子写（LP2-02）
//! - `ops`：新建集合 / 文件夹 / 请求（LP2-03）
//! - `envs`：环境文件操作、globals、覆盖层落盘（LP2-08）
//! - `recent`：最近打开的工作区（LP2-01）

pub mod documents;
pub mod envs;
pub mod ops;
pub mod order;
pub mod recent;
pub mod scan;
