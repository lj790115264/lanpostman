//! 认证与请求头的有效值查询（LP3-06，技术文档 6.3）。
//!
//! 给请求编辑器展示"继承自谁"：集合/文件夹的认证与请求头按层级
//! 合并后的结果。凭据不做变量替换，按原样显示（`{{token}}` 等）。

use std::path::PathBuf;

use lanpostman_core::{
    auth::{auth_injection, effective_auth, effective_headers, Layer},
    error::{ErrorCode, IpcError},
    pipeline::context::collect_ancestors,
    workspace::documents::{self, DocumentData},
};
use serde::Serialize;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveAuthView {
    /// 解析后的有效认证（inherit 已消解）。
    pub auth: lanpostman_core::model::Auth,
    /// 合并并注入后的请求头（含认证注入，凭据未做变量替换）。
    pub headers: Vec<(String, String)>,
}

#[tauri::command]
pub fn get_effective_auth(
    state: State<'_, AppState>,
    request_path: String,
) -> Result<EffectiveAuthView, IpcError> {
    let root = state
        .workspace
        .lock()?
        .root
        .clone()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "尚未打开工作区"))?;
    let path = PathBuf::from(request_path);

    let ancestors = collect_ancestors(&root, &path);
    let layers: Vec<Layer> = ancestors
        .iter()
        .map(|a| Layer {
            auth: a.auth.as_ref(),
            headers: &a.headers,
        })
        .collect();

    // 请求自身的 auth 与 headers
    let read = documents::read_document(&path)?;
    let (request_auth, request_headers) = match read.data {
        DocumentData::Request(doc) => (doc.auth, doc.headers),
        _ => {
            return Err(IpcError::new(
                ErrorCode::Validation,
                "只能对请求文件查询有效认证",
            ))
        }
    };

    let effective = effective_auth(request_auth.as_ref(), &layers);
    let header_rows = effective_headers(&request_headers, &layers);
    let injection = auth_injection(&effective);

    // 与构造阶段一致：注入覆盖用户同名请求头（不区分大小写）
    let mut final_headers: Vec<(String, String)> = header_rows
        .iter()
        .filter(|r| !r.disabled)
        .map(|r| (r.key.clone(), r.value.clone()))
        .collect();
    for (k, v) in &injection.headers {
        match final_headers
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(k))
        {
            Some(slot) => slot.1 = v.clone(),
            None => final_headers.push((k.clone(), v.clone())),
        }
    }

    Ok(EffectiveAuthView {
        auth: effective,
        headers: final_headers,
    })
}
