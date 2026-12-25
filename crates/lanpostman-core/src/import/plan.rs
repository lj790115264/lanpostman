//! 导入预览与提交（LP5-04，技术文档 6.9）。
//!
//! 流程：`preview_import` 只解析不写文件，产出计划（文件树 + 内容 +
//! 问题）；前端展示计划并确认目标目录；`commit_import` 按计划写入，
//! 先写到目标旁边的隐藏临时目录再逐个移入，中途失败回滚已移入的文件。
//!
//! 不覆盖承诺：目标目录默认取工作区下与集合同名的**空闲**名字；
//! 提交时每个目的地再查一次（防预览后磁盘变化），已存在的请求/
//! 文件夹追加序号，已存在的元数据（`_collection.yaml` / `_folder.yaml`）
//! 跳过保留现值。全程不会有任何文件被覆盖。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::emit::{emit_collection, emit_folder, emit_request};
use crate::format::names::unique_name;
use crate::import::postman::{parse_postman_collection, PostmanItem};
use crate::import::ImportIssue;
use crate::workspace::documents::atomic_write;

const COLLECTION_META: &str = "_collection.yaml";
const FOLDER_META: &str = "_folder.yaml";

/// 导入计划（预览产出、提交消费；经前端中转，无服务端状态）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
    /// 目标目录（工作区内的绝对路径）。
    pub target_dir: String,
    /// 集合名（目标目录的名字，可能与原集合名不同——重名时加了序号）。
    pub collection_name: String,
    /// 将要创建的文件。`path` 相对 `target_dir`，`/` 分隔。
    pub files: Vec<PlanFile>,
    pub issues: Vec<ImportIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanFile {
    /// 相对路径，如 `用户管理/登录.yaml` 或 `_collection.yaml`。
    pub path: String,
    /// `collection` | `folder` | `request`。
    pub kind: String,
    /// 名字被追加序号时记录原名（提示用）。
    pub renamed_from: Option<String>,
    /// 已生成的 YAML 内容。
    pub content: String,
}

/// 提交报告：实际写入的文件（含提交时因冲突改的名）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub written: Vec<WrittenFile>,
    pub issues: Vec<ImportIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrittenFile {
    /// 实际写入的绝对路径。
    pub path: String,
    pub renamed_from: Option<String>,
}

/// 生成导入计划（只读，不写任何文件）。
///
/// 目标目录取工作区下与集合同名的空闲目录名；同名目录已存在时追加
/// 序号（`name 2`）。计划里的文件名已对计划内冲突去重。
pub fn preview_import(root: &Path, json: &str) -> Result<ImportPlan, CoreError> {
    let imp = parse_postman_collection(json)?;
    let collection_name = unique_name(&list_dir_names(root)?, &imp.collection_name);
    let target = root.join(&collection_name);
    let mut renamed = if collection_name != imp.collection_name {
        Some(imp.collection_name.clone())
    } else {
        None
    };

    let mut files = Vec::new();
    files.push(PlanFile {
        path: COLLECTION_META.to_string(),
        kind: "collection".to_string(),
        renamed_from: renamed.take(),
        content: emit_collection(&imp.collection),
    });

    let mut ctx = PlanCtx::default();
    assign(&imp.items, "", &mut ctx, &mut files);

    let mut issues = imp.issues;
    issues.extend(script_analysis_issues(&imp.collection, &imp.items, ""));

    Ok(ImportPlan {
        target_dir: target.to_string_lossy().to_string(),
        collection_name,
        files,
        issues,
    })
}

/// 脚本静态分析结果并入导入报告（技术文档 6.8）。
///
/// - 集合/文件夹/请求上的 Tests → 专码警告（v1 不执行）；
/// - 所有脚本文本 → `analyze_script` 的逐条问题（行列号并入消息）。
fn script_analysis_issues(
    collection: &crate::model::CollectionDoc,
    items: &[PostmanItem],
    dir: &str,
) -> Vec<ImportIssue> {
    let mut out = Vec::new();
    let push_script = |out: &mut Vec<ImportIssue>, path: String, source: &str| {
        for i in crate::script::analyze::analyze_script(source) {
            out.push(ImportIssue {
                code: i.code.clone(),
                path: path.clone(),
                message: format!("{}（第 {} 行）{}", i.message, i.line, i.snippet),
                level: i.level.clone(),
            });
        }
    };

    // 集合级脚本
    if collection.tests.is_some() {
        out.push(ImportIssue {
            code: "script.collection_not_executed".to_string(),
            path: dir.to_string(),
            message: "集合上的 Tests 脚本保留原文但 v1 不执行".to_string(),
            level: "warning".to_string(),
        });
    }
    if let Some(pre) = &collection.pre_request {
        push_script(&mut out, "collection".to_string(), pre);
    }
    if let Some(tests) = &collection.tests {
        push_script(&mut out, "collection".to_string(), tests);
    }

    // 文件夹与请求（递归）
    fn walk(
        items: &[PostmanItem],
        dir: &str,
        out: &mut Vec<ImportIssue>,
        push_script: &dyn Fn(&mut Vec<ImportIssue>, String, &str),
    ) {
        for it in items {
            match it {
                PostmanItem::Folder {
                    name,
                    doc,
                    children,
                } => {
                    let path = if dir.is_empty() {
                        name.clone()
                    } else {
                        format!("{dir}/{name}")
                    };
                    if doc.tests.is_some() {
                        out.push(ImportIssue {
                            code: "script.folder_not_executed".to_string(),
                            path: path.clone(),
                            message: "文件夹上的 Tests 脚本保留原文但 v1 不执行".to_string(),
                            level: "warning".to_string(),
                        });
                    }
                    if let Some(pre) = &doc.pre_request {
                        push_script(out, path.clone(), pre);
                    }
                    if let Some(tests) = &doc.tests {
                        push_script(out, path.clone(), tests);
                    }
                    walk(children, &path, out, push_script);
                }
                PostmanItem::Request { name, doc } => {
                    let path = if dir.is_empty() {
                        name.clone()
                    } else {
                        format!("{dir}/{name}")
                    };
                    if let Some(pre) = &doc.pre_request {
                        push_script(out, path.clone(), pre);
                    }
                    if let Some(tests) = &doc.tests {
                        push_script(out, path.clone(), tests);
                    }
                }
            }
        }
    }
    walk(items, dir, &mut out, &push_script);
    out
}

#[derive(Default)]
struct PlanCtx {
    /// 每个目录已占用的名字（目录链 → 名字列表），含磁盘现状与计划内。
    taken: BTreeMap<String, Vec<String>>,
}

/// 递归分配文件名并生成文件内容。
fn assign(items: &[PostmanItem], rel_dir: &str, ctx: &mut PlanCtx, files: &mut Vec<PlanFile>) {
    let mut taken = ctx.taken.get(rel_dir).cloned().unwrap_or_default();
    for item in items {
        match item {
            PostmanItem::Folder {
                name,
                doc,
                children,
            } => {
                let final_name = unique_name(&taken, name);
                taken.push(final_name.clone());
                let child_rel = if rel_dir.is_empty() {
                    final_name.clone()
                } else {
                    format!("{rel_dir}/{final_name}")
                };
                // 先递归子项（分配它们的最终名），再把最终名清单作为
                // 文件夹的显示顺序——避免名字被分配两次
                assign(children, &child_rel, ctx, files);
                let child_order = ctx.taken.get(&child_rel).cloned().unwrap_or_default();
                let mut doc = doc.clone();
                doc.order = child_order;
                files.push(PlanFile {
                    path: format!("{child_rel}/{FOLDER_META}"),
                    kind: "folder".to_string(),
                    renamed_from: (final_name != *name).then(|| name.clone()),
                    content: emit_folder(&doc),
                });
            }
            PostmanItem::Request { name, doc } => {
                let final_name = unique_name(&taken, name);
                taken.push(final_name.clone());
                let rel = if rel_dir.is_empty() {
                    format!("{final_name}.yaml")
                } else {
                    format!("{rel_dir}/{final_name}.yaml")
                };
                files.push(PlanFile {
                    path: rel,
                    kind: "request".to_string(),
                    renamed_from: (final_name != *name).then(|| name.clone()),
                    content: emit_request(doc),
                });
            }
        }
    }
    ctx.taken.insert(rel_dir.to_string(), taken);
}

/// 列出目录里的名字（子目录名 + 文件去扩展名的词干），共享一个命名空间。
fn list_dir_names(dir: &Path) -> Result<Vec<String>, CoreError> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(out), // 目录不存在视为空
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let name = name.strip_suffix(".yaml").unwrap_or(&name).to_string();
        out.push(name);
    }
    Ok(out)
}

/// 按计划写入文件（技术文档 6.9 的原子性与不覆盖规则）。
///
/// 文件先写进目标目录旁的隐藏临时目录，全部成功后逐个移入目标位置；
/// 任何一步失败：删除已移入的文件与临时目录，工作区恢复原状。
pub fn commit_import(plan: &ImportPlan) -> Result<ImportReport, CoreError> {
    if plan.files.is_empty() {
        return Err(CoreError::Validation("导入计划是空的".to_string()));
    }
    let target = PathBuf::from(&plan.target_dir);
    if target.file_name().is_none() {
        return Err(CoreError::Validation(format!("目标目录不合法：{target:?}")));
    }
    let parent = target
        .parent()
        .ok_or_else(|| CoreError::Validation(format!("目标目录没有父目录：{target:?}")))?;
    let temp = parent.join(format!(
        ".lanpostman-import-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));

    let mut written: Vec<WrittenFile> = Vec::new();
    let result = write_all(plan, &target, &temp, &mut written);

    match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&temp);
            Ok(ImportReport {
                written,
                issues: plan.issues.clone(),
            })
        }
        Err(e) => {
            // 回滚：逆序删除已移入的文件，再删除临时目录
            for f in written.iter().rev() {
                let _ = std::fs::remove_file(&f.path);
            }
            let _ = std::fs::remove_dir_all(&temp);
            Err(e)
        }
    }
}

fn write_all(
    plan: &ImportPlan,
    target: &Path,
    temp: &Path,
    written: &mut Vec<WrittenFile>,
) -> Result<(), CoreError> {
    // 目标目录链（集合目录本身在第一次移动前创建）
    std::fs::create_dir_all(target).map_err(CoreError::Io)?;

    for f in &plan.files {
        let temp_file = temp.join(&f.path);
        if let Some(dir) = temp_file.parent() {
            std::fs::create_dir_all(dir).map_err(CoreError::Io)?;
        }
        atomic_write(&temp_file, &f.content)?;

        // 目的地重查（预览后磁盘可能变化；不覆盖任何文件）
        let mut dest = target.join(&f.path);
        let mut renamed_from = None;
        let file_name = dest
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if dest.exists() {
            if file_name == COLLECTION_META || file_name == FOLDER_META {
                // 已有集合/文件夹元数据：跳过，保留现值
                continue;
            }
            let dir = dest.parent().unwrap_or(target);
            let stem = file_name
                .strip_suffix(".yaml")
                .unwrap_or(&file_name)
                .to_string();
            let final_stem = unique_name(&list_dir_names(dir)?, &stem);
            if final_stem != stem {
                renamed_from = Some(stem);
            }
            dest = dir.join(format!("{final_stem}.yaml"));
        }

        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(CoreError::Io)?;
        }
        std::fs::rename(&temp_file, &dest).map_err(CoreError::Io)?;
        written.push(WrittenFile {
            path: dest.to_string_lossy().to_string(),
            renamed_from: renamed_from.or_else(|| f.renamed_from.clone()),
        });
    }
    Ok(())
}
