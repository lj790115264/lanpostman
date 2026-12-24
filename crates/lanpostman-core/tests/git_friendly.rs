//! G2 验收测试（LP3-09，技术文档 5.8）：Git 仓库里"不改动的保存产生空 diff"。
//!
//! 依赖本机有 git 命令；没有时跳过（CI 三个系统都有）。

use std::path::Path;
use std::process::Command;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// 在目录里执行 git 命令，失败即 panic。
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.email=test@lanpostman.dev",
            "-c",
            "user.name=test",
        ])
        // 中文文件名按原样输出，否则是八进制转义
        .args(["-c", "core.quotepath=false"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git 命令执行失败");
    assert!(
        output.status.success(),
        "git {:?} 失败：{}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn porcelain(dir: &Path) -> String {
    git(dir, &["status", "--porcelain"]).trim().to_string()
}

#[test]
fn noop_save_produces_empty_git_diff() {
    if !git_available() {
        eprintln!("跳过：本机没有 git 命令");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);

    // 用应用自己的操作建集合与请求
    lanpostman_core::workspace::ops::create_collection(root, "订单服务").unwrap();
    let request =
        lanpostman_core::workspace::ops::create_request(&root.join("订单服务"), "创建订单")
            .unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "init"]);

    assert_eq!(
        porcelain(root),
        "",
        "基线应当是干净的（emitter 输出必须是 LF 且可复现）"
    );

    // 不改内容直接保存（读取 → 原样写回）
    let read = lanpostman_core::workspace::documents::read_document(&request).unwrap();
    lanpostman_core::workspace::documents::write_document(&request, read.data, Some(read.mtime))
        .unwrap();

    assert_eq!(
        porcelain(root),
        "",
        "G2 验收：打开文件不做修改直接保存，git diff 必须为空"
    );

    // 调整顺序：修改只应落在集合元数据上（新请求是未跟踪文件，属预期）
    lanpostman_core::workspace::ops::create_request(&root.join("订单服务"), "查询详情").unwrap();
    lanpostman_core::workspace::ops::write_order(
        &root.join("订单服务"),
        vec!["查询详情.yaml".into(), "创建订单.yaml".into()],
    )
    .unwrap();
    let status = porcelain(root);
    for line in status.lines() {
        if line.starts_with("??") {
            assert!(
                line.contains("查询详情"),
                "未跟踪的应是刚创建的请求：{line}"
            );
        } else {
            assert!(
                line.contains("_collection.yaml"),
                "调整顺序只应影响集合元数据：{line}"
            );
        }
    }
}
