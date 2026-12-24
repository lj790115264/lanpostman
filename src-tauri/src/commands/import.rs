//! cURL 导入命令（LP2-20）：解析为未保存的请求模型。

use lanpostman_core::{error::IpcError, import::curl::CurlImport};

#[tauri::command]
pub fn parse_curl(text: String) -> Result<CurlImport, IpcError> {
    lanpostman_core::import::curl::parse_curl(&text).map_err(Into::into)
}
