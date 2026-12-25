//! 导入与导出命令（LP2-20、LP5-02/03/04/07）。

use lanpostman_core::error::IpcError;
use lanpostman_core::import::curl::CurlImport;
use lanpostman_core::script::analyze::ScriptIssue;
use serde_json::json;

/// cURL 导入（LP2-20）：解析为未保存的请求模型。
#[tauri::command]
pub fn parse_curl(text: String) -> Result<CurlImport, IpcError> {
    lanpostman_core::import::curl::parse_curl(&text).map_err(Into::into)
}

/// Postman 集合导入预览（LP5-04）：只解析不写文件。
#[tauri::command]
pub fn import_preview(
    workspace_root: String,
    json: String,
) -> Result<lanpostman_core::import::plan::ImportPlan, IpcError> {
    lanpostman_core::import::plan::preview_import(std::path::Path::new(&workspace_root), &json)
        .map_err(Into::into)
}

/// Postman 集合导入提交（LP5-04）：按计划写入（临时目录 + 移入 + 回滚）。
#[tauri::command]
pub fn import_commit(
    plan: lanpostman_core::import::plan::ImportPlan,
) -> Result<lanpostman_core::import::plan::ImportReport, IpcError> {
    lanpostman_core::import::plan::commit_import(&plan).map_err(Into::into)
}

/// Postman 环境导入（LP5-02）：解析并写入 environments/。
#[tauri::command]
pub fn import_postman_environment(
    workspace_root: String,
    json: String,
) -> Result<serde_json::Value, IpcError> {
    let root = std::path::Path::new(&workspace_root);
    let parsed = lanpostman_core::export::postman_env::parse_postman_environment(&json)?;
    let path = lanpostman_core::export::postman_env::commit_environment_import(root, &parsed)?;
    Ok(json!({
        "path": path.to_string_lossy(),
        "name": parsed.name,
        "issues": parsed.issues,
    }))
}

/// Postman 环境导出（LP5-02）：lanpostman 环境 YAML → Postman JSON。
#[tauri::command]
pub fn export_postman_environment(path: String) -> Result<String, IpcError> {
    let p = std::path::Path::new(&path);
    let name = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "environment".to_string());
    let text = std::fs::read_to_string(p).map_err(IpcError::from)?;
    lanpostman_core::export::postman_env::export_postman_environment(&text, &name)
        .map_err(Into::into)
}

/// cURL 导出（LP5-07）：请求文档 → cURL 命令。
#[tauri::command]
pub fn export_curl(doc: lanpostman_core::model::RequestDoc) -> Result<String, IpcError> {
    Ok(lanpostman_core::export::curl::export_curl(&doc))
}

/// 脚本静态分析（LP5-03）：编辑器保存提示、导入报告共用。
#[tauri::command]
pub fn analyze_script(source: String) -> Result<Vec<ScriptIssue>, IpcError> {
    Ok(lanpostman_core::script::analyze::analyze_script(&source))
}

/// 祖先链上的脚本（LP5-06）：v1 不执行集合/文件夹脚本，脚本页提示用。
#[tauri::command]
pub fn get_effective_scripts(
    workspace_root: String,
    request_path: String,
) -> Result<serde_json::Value, IpcError> {
    use lanpostman_core::pipeline::context::collect_ancestors;
    let layers = collect_ancestors(
        std::path::Path::new(&workspace_root),
        std::path::Path::new(&request_path),
    );
    let scripts: Vec<serde_json::Value> = layers
        .iter()
        .filter(|l| !l.pre_request.as_deref().unwrap_or("").trim().is_empty())
        .map(|l| {
            json!({
                "dir": l.dir.to_string_lossy(),
                "name": l.dir.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                "source": l.pre_request,
            })
        })
        .collect();
    Ok(json!({ "preRequests": scripts }))
}

/// 通用文本落盘（导出对话框的保存目标）。
#[tauri::command]
pub fn save_text_file(path: String, content: String) -> Result<(), IpcError> {
    std::fs::write(&path, content).map_err(IpcError::from)
}
