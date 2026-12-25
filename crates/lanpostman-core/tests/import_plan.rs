//! 导入预览与提交测试（LP5-04，技术文档 6.9）。

use std::fs;
use std::path::Path;

use lanpostman_core::import::plan::{commit_import, preview_import, ImportPlan};

const FULL: &str = include_str!("fixtures/postman/full-collection.json");

fn preview_in(root: &Path) -> ImportPlan {
    preview_import(root, FULL).expect("预览应成功")
}

// ---------- 预览 ----------

#[test]
fn preview_produces_file_tree_without_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plan = preview_in(root);

    // 目标目录 = 集合名（清理后）
    assert_eq!(plan.collection_name, "My Collection -demo-");
    // _collection.yaml + 10 个请求 + 2 个 _folder.yaml = 13 个文件
    assert_eq!(plan.files.len(), 13);
    let paths: Vec<_> = plan.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"_collection.yaml"));
    assert!(paths.contains(&"获取用户.yaml"));
    assert!(paths.contains(&"订单-管理/_folder.yaml"));
    assert!(paths.contains(&"订单-管理/子文件夹/_folder.yaml"));
    assert!(paths.contains(&"订单-管理/列表.yaml"));
    // 预览不写任何文件
    assert!(!root.join("My Collection -demo-").exists());
    // 计划内容是合法 YAML 文本（冒烟：请求文件含 type/version）
    for f in &plan.files {
        assert!(f.content.contains("type:"), "{}", f.path);
    }
}

#[test]
fn preview_avoids_existing_collection_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("My Collection -demo-")).unwrap();
    fs::create_dir_all(root.join("My Collection -demo- 2")).unwrap();

    let plan = preview_in(root);
    assert_eq!(plan.collection_name, "My Collection -demo- 3");
    assert!(plan.files[0].renamed_from.is_some(), "集合名变更应记录原名");
}

#[test]
fn preview_dedupes_duplicate_names_in_plan() {
    let json = r#"{
        "info": { "name": "Dup", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
        "item": [
            { "name": "同名", "request": { "method": "GET", "url": "http://x/1" } },
            { "name": "同名", "request": { "method": "GET", "url": "http://x/2" } }
        ]
    }"#;
    let tmp = tempfile::tempdir().unwrap();
    let plan = preview_import(tmp.path(), json).unwrap();
    let paths: Vec<_> = plan.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"同名.yaml"));
    assert!(paths.contains(&"同名 2.yaml"));
    // 第二个文件记录了原名
    let second = plan.files.iter().find(|f| f.path == "同名 2.yaml").unwrap();
    assert_eq!(second.renamed_from.as_deref(), Some("同名"));
}

// ---------- 提交 ----------

#[test]
fn commit_writes_all_files_and_parses_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plan = preview_in(root);
    let report = commit_import(&plan).expect("提交应成功");

    assert_eq!(report.written.len(), plan.files.len());
    let target = root.join("My Collection -demo-");
    assert!(target.join("_collection.yaml").exists());
    assert!(target.join("获取用户.yaml").exists());
    assert!(target.join("订单-管理/列表.yaml").exists());
    // 隐藏临时目录已清理
    let leftovers: Vec<_> = fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".lanpostman-import")
        })
        .collect();
    assert!(leftovers.is_empty(), "临时目录应删除");
    // 写出的文件能被工作区读取
    let read = lanpostman_core::workspace::documents::read_document(&target.join("获取用户.yaml"));
    assert!(read.is_ok(), "{read:?}");
}

#[test]
fn reimport_never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    // 第一次导入
    let plan1 = preview_in(root);
    commit_import(&plan1).unwrap();
    let target = root.join("My Collection -demo-");
    let first = fs::read_to_string(target.join("获取用户.yaml")).unwrap();

    // 手动构造一个指向已存在目录的第二次导入（模拟用户选了同一个目录）
    let plan2 = ImportPlan {
        target_dir: target.to_string_lossy().to_string(),
        collection_name: "My Collection -demo-".to_string(),
        files: plan1.files.clone(),
        issues: Vec::new(),
    };
    let report = commit_import(&plan2).unwrap();

    // 请求文件不覆盖：追加序号；元数据跳过
    let paths: Vec<_> = report.written.iter().map(|w| w.path.clone()).collect();
    assert!(paths.iter().any(|p| p.ends_with("获取用户 2.yaml")));
    assert!(
        !paths.iter().any(|p| p.ends_with("_collection.yaml")),
        "元数据应跳过"
    );
    assert_eq!(
        fs::read_to_string(target.join("获取用户.yaml")).unwrap(),
        first,
        "原文件内容不变"
    );
}

#[test]
fn commit_failure_rolls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut plan = preview_in(root);

    // 在计划的中间插入一个非法路径（含 NUL 字节），写到它时失败
    let illegal = lanpostman_core::import::plan::PlanFile {
        path: "bad\u{0}name.yaml".to_string(),
        kind: "request".to_string(),
        renamed_from: None,
        content: "type: request\nversion: 1\n".to_string(),
    };
    let idx = plan.files.len() / 2;
    plan.files.insert(idx, illegal);

    let err = commit_import(&plan);
    assert!(err.is_err(), "非法路径应失败");
    let target = root.join("My Collection -demo-");
    // 已移入的文件被回滚
    assert!(
        !target.exists() || fs::read_dir(&target).unwrap().count() == 0,
        "回滚后不应留下文件"
    );
    // 隐藏临时目录清理
    let leftovers: Vec<_> = fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".lanpostman-import")
        })
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn empty_plan_rejected() {
    let plan = ImportPlan {
        target_dir: "/tmp/whatever".to_string(),
        collection_name: "x".to_string(),
        files: Vec::new(),
        issues: Vec::new(),
    };
    assert!(commit_import(&plan).is_err());
}
