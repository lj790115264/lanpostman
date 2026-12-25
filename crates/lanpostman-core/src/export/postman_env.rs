//! Postman 环境导入与导出（LP5-02，技术文档 6.9）。
//!
//! `values[]` ⇆ `variables`，键按字典序输出；`enabled` 为 `false` 的值
//! 导入时丢弃并记提示。导入的文件写到 `environments/`，重名追加序号。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::json;
use serde_json::Value;

use crate::error::CoreError;
use crate::format::emit::emit_environment;
use crate::format::names::{sanitize_name, unique_name, validate_name};
use crate::import::ImportIssue;
use crate::model::{EnvironmentDoc, VarFileKind, CURRENT_VERSION};
use crate::workspace::documents::atomic_write;

/// 环境导入结果。
#[derive(Debug, Clone)]
pub struct PostmanEnvImport {
    pub name: String,
    pub variables: BTreeMap<String, String>,
    pub issues: Vec<ImportIssue>,
}

/// 解析 Postman 环境文件（`{ name, values: [{key, value, enabled}] }`）。
pub fn parse_postman_environment(text: &str) -> Result<PostmanEnvImport, CoreError> {
    let root: Value = serde_json::from_str(text).map_err(|e| CoreError::ParseError {
        message: format!("不是合法的 JSON：{e}"),
        path: None,
        line: None,
        column: None,
    })?;

    let raw_name = root.get("name").and_then(Value::as_str).unwrap_or("");
    let name = validate_name(&sanitize_name(raw_name))?;

    let mut variables = BTreeMap::new();
    let mut issues = Vec::new();
    if let Some(values) = root.get("values").and_then(Value::as_array) {
        for v in values {
            let Some(key) = v.get("key").and_then(Value::as_str) else {
                continue;
            };
            if !v.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                issues.push(ImportIssue {
                    code: "import.variable_disabled".to_string(),
                    path: name.clone(),
                    message: format!("变量“{key}”已禁用，未导入"),
                    level: "info".to_string(),
                });
                continue;
            }
            let value = match v.get("value") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            };
            variables.insert(key.to_string(), value);
        }
    }

    Ok(PostmanEnvImport {
        name,
        variables,
        issues,
    })
}

/// 把解析结果写进 `environments/<name>.yaml`（重名追加序号）。
pub fn commit_environment_import(
    root: &std::path::Path,
    parsed: &PostmanEnvImport,
) -> Result<PathBuf, CoreError> {
    let dir = root.join("environments");
    std::fs::create_dir_all(&dir).map_err(CoreError::Io)?;
    let final_name = unique_name(&list_env_names(&dir)?, &parsed.name);

    let doc = EnvironmentDoc {
        doc_type: VarFileKind::Environment,
        version: CURRENT_VERSION,
        variables: parsed.variables.clone(),
        ..Default::default()
    };
    let path = dir.join(format!("{final_name}.yaml"));
    atomic_write(&path, &emit_environment(&doc))?;
    Ok(path)
}

fn list_env_names(dir: &std::path::Path) -> Result<Vec<String>, CoreError> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(out),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        out.push(name.strip_suffix(".yaml").unwrap_or(&name).to_string());
    }
    Ok(out)
}

/// 导出 lanpostman 环境 YAML 文本为 Postman 环境格式（键按字典序）。
///
/// `name` 用环境名（文件名词干）。导出的文件人工验证过能被 Postman
/// 导入（LP5-02 验收）。
pub fn export_postman_environment(yaml_text: &str, name: &str) -> Result<String, CoreError> {
    let parsed = crate::format::parse::parse_environment(
        yaml_text,
        crate::model::VarFileKind::Environment,
        None,
    )?;
    let values: Vec<_> = parsed
        .doc
        .variables
        .iter()
        .map(|(k, v)| json!({ "key": k, "value": v, "enabled": true }))
        .collect();
    Ok(json!({ "name": name, "values": values }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_commit_roundtrip() {
        let json = r#"{
            "name": "dev env",
            "values": [
                { "key": "baseUrl", "value": "https://api.example.com", "enabled": true },
                { "key": "off", "value": "x", "enabled": false }
            ]
        }"#;
        let parsed = parse_postman_environment(json).unwrap();
        assert_eq!(parsed.name, "dev env");
        assert_eq!(parsed.variables.len(), 1);
        assert!(parsed
            .issues
            .iter()
            .any(|i| i.code == "import.variable_disabled"));

        let tmp = tempfile::tempdir().unwrap();
        let path = commit_environment_import(tmp.path(), &parsed).unwrap();
        assert!(path.ends_with("environments/dev env.yaml"));
        // 写出的文件能被读回
        let doc = crate::workspace::envs::read_environment(tmp.path(), "dev env").unwrap();
        assert_eq!(
            doc.variables.get("baseUrl").map(String::as_str),
            Some("https://api.example.com")
        );
    }

    #[test]
    fn commit_dedupes_existing_names() {
        let parsed = parse_postman_environment(r#"{ "name": "dev", "values": [] }"#).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        commit_environment_import(tmp.path(), &parsed).unwrap();
        let path = commit_environment_import(tmp.path(), &parsed).unwrap();
        assert!(path.ends_with("dev 2.yaml"));
    }

    #[test]
    fn export_produces_postman_shape() {
        let yaml = "type: environment\nversion: 1\nvariables:\n  b: 2\n  a: 1\n";
        let out = export_postman_environment(yaml, "dev").unwrap();
        assert!(out.contains("\"name\":\"dev\""));
        // 键按字典序输出
        let a = out.find("\"key\":\"a\"").unwrap();
        let b = out.find("\"key\":\"b\"").unwrap();
        assert!(a < b);
    }

    #[test]
    fn import_export_roundtrip_keeps_keys() {
        let json =
            r#"{ "name": "rt", "values": [ { "key": "k", "value": "v", "enabled": true } ] }"#;
        let parsed = parse_postman_environment(json).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = commit_environment_import(tmp.path(), &parsed).unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();
        let exported = export_postman_environment(&yaml, "rt").unwrap();
        assert!(exported.contains("\"key\":\"k\"") && exported.contains("\"value\":\"v\""));
    }
}
