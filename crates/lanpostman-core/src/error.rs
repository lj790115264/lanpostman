//! 错误模型（技术文档 7.4、9.1）。
//!
//! 核心用 [`CoreError`] 表达错误；应用壳把它映射成 [`IpcError`]
//! 返回给前端。`IpcError` 的 JSON 形式是 `{ code, message, details }`。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 错误码。命名与技术文档 7.4 的表格一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidName,
    AlreadyExists,
    NotFound,
    ParseError,
    Validation,
    Conflict,
    IoError,
    Cancelled,
    Timeout,
    ScriptError,
    Unsupported,
    Internal,
}

/// 传给前端的错误。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl IpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

/// 核心错误。
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("名称不合法：{0}")]
    InvalidName(String),

    #[error("目标已存在：{0}")]
    AlreadyExists(String),

    #[error("未找到：{0}")]
    NotFound(String),

    #[error("解析失败：{message}")]
    ParseError {
        message: String,
        path: Option<String>,
        line: Option<u32>,
        column: Option<u32>,
    },

    #[error("{0}")]
    Validation(String),

    #[error("内容已过期，拒绝覆盖：{0}")]
    Conflict(String),

    #[error("读写失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("已取消")]
    Cancelled,

    #[error("请求超时")]
    Timeout,

    #[error("脚本错误：{0}")]
    ScriptError(String),

    #[error("不支持：{0}")]
    Unsupported(String),

    #[error("内部错误：{0}")]
    Internal(String),
}

impl CoreError {
    /// 每种核心错误对应一个错误码。穷尽匹配：新增变体时这里会编译失败。
    pub fn code(&self) -> ErrorCode {
        match self {
            CoreError::InvalidName(_) => ErrorCode::InvalidName,
            CoreError::AlreadyExists(_) => ErrorCode::AlreadyExists,
            CoreError::NotFound(_) => ErrorCode::NotFound,
            CoreError::ParseError { .. } => ErrorCode::ParseError,
            CoreError::Validation(_) => ErrorCode::Validation,
            CoreError::Conflict(_) => ErrorCode::Conflict,
            CoreError::Io(_) => ErrorCode::IoError,
            CoreError::Cancelled => ErrorCode::Cancelled,
            CoreError::Timeout => ErrorCode::Timeout,
            CoreError::ScriptError(_) => ErrorCode::ScriptError,
            CoreError::Unsupported(_) => ErrorCode::Unsupported,
            CoreError::Internal(_) => ErrorCode::Internal,
        }
    }

    /// 解析错误附带的定位信息，前端用它跳转到出错的位置。
    fn details(&self) -> Option<Value> {
        match self {
            CoreError::ParseError {
                path, line, column, ..
            } => Some(serde_json::json!({
                "path": path,
                "line": line,
                "column": column,
            })),
            CoreError::Io(io) => {
                // Debug 形式（如 PermissionDenied）跨平台稳定，适合给前端做机读判断
                Some(serde_json::json!({ "kind": format!("{:?}", io.kind()) }))
            }
            _ => None,
        }
    }
}

impl From<CoreError> for IpcError {
    fn from(e: CoreError) -> Self {
        let mut ipc = IpcError::new(e.code(), e.to_string());
        if let Some(details) = e.details() {
            ipc = ipc.with_details(details);
        }
        ipc
    }
}

/// `io::Error` 直接出现在命令层时（如保存设置），也能映射成 IPC 错误。
impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        IpcError::from(CoreError::Io(e))
    }
}

/// 状态锁被毒化（某个持有者 panic 过）：继续运行，按内部错误报告。
impl<T> From<std::sync::PoisonError<T>> for IpcError {
    fn from(_: std::sync::PoisonError<T>) -> Self {
        IpcError::new(ErrorCode::Internal, "内部状态锁被毒化")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 技术文档 LP0-03：每个错误码都有映射测试。
    #[test]
    fn every_variant_maps_to_its_code() {
        let cases: Vec<(CoreError, ErrorCode)> = vec![
            (CoreError::InvalidName("a/b".into()), ErrorCode::InvalidName),
            (
                CoreError::AlreadyExists("x.yaml".into()),
                ErrorCode::AlreadyExists,
            ),
            (CoreError::NotFound("y.yaml".into()), ErrorCode::NotFound),
            (
                CoreError::ParseError {
                    message: "bad".into(),
                    path: Some("z.yaml".into()),
                    line: Some(3),
                    column: Some(7),
                },
                ErrorCode::ParseError,
            ),
            (
                CoreError::Validation("bad rule".into()),
                ErrorCode::Validation,
            ),
            (CoreError::Conflict("mtime".into()), ErrorCode::Conflict),
            (
                CoreError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "no file")),
                ErrorCode::IoError,
            ),
            (CoreError::Cancelled, ErrorCode::Cancelled),
            (CoreError::Timeout, ErrorCode::Timeout),
            (
                CoreError::ScriptError("boom".into()),
                ErrorCode::ScriptError,
            ),
            (
                CoreError::Unsupported("oauth2".into()),
                ErrorCode::Unsupported,
            ),
            (CoreError::Internal("bug".into()), ErrorCode::Internal),
        ];
        for (e, expected) in cases {
            assert_eq!(e.code(), expected, "variant {:?}", e);
        }
    }

    #[test]
    fn parse_error_carries_location_details() {
        let e = CoreError::ParseError {
            message: "unknown key".into(),
            path: Some("a.yaml".into()),
            line: Some(2),
            column: Some(1),
        };
        let ipc = IpcError::from(e);
        assert_eq!(ipc.code, ErrorCode::ParseError);
        let details = ipc.details.expect("details");
        assert_eq!(details["path"], "a.yaml");
        assert_eq!(details["line"], 2);
        assert_eq!(details["column"], 1);
    }

    #[test]
    fn io_error_carries_kind() {
        let e = CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        let ipc = IpcError::from(e);
        assert_eq!(ipc.code, ErrorCode::IoError);
        assert_eq!(ipc.details.expect("details")["kind"], "PermissionDenied");
    }

    #[test]
    fn ipc_error_serializes_as_code_message_details() {
        let ipc = IpcError::new(ErrorCode::NotFound, "nope");
        let json: Value = serde_json::to_value(&ipc).unwrap();
        assert_eq!(json["code"], "NOT_FOUND");
        assert_eq!(json["message"], "nope");
        assert!(json.get("details").is_none());
    }
}
