//! 文档命令（LP2-02）：读取、读原文、写入。

use std::path::PathBuf;

use lanpostman_core::{
    error::IpcError,
    workspace::documents::{self, DocumentData, DocumentRead},
};

#[tauri::command]
pub fn read_document(path: String) -> Result<DocumentRead, IpcError> {
    documents::read_document(&PathBuf::from(path)).map_err(Into::into)
}

#[tauri::command]
pub fn read_document_raw(path: String) -> Result<String, IpcError> {
    documents::read_document_raw(&PathBuf::from(path)).map_err(Into::into)
}

#[tauri::command]
pub fn write_document(
    path: String,
    data: DocumentData,
    expected_mtime: Option<u64>,
) -> Result<u64, IpcError> {
    documents::write_document(&PathBuf::from(path), data, expected_mtime).map_err(Into::into)
}
