//! 性能基准（LP6-01，技术文档 9.3/8.6、任务验收目标）。
//!
//! 目标值：5000 个请求的工作区扫描 ≤ 1 秒；脚本冷启动 ≤ 50 毫秒
//! （release）；大响应体（10 MiB）可滚动和搜索（前端窗格渲染，
//! 见 ResponseArea 的 LargeBodyView）。

use std::fs;
use std::time::Instant;

use lanpostman_core::workspace::scan::{self, Node};

fn write_request(dir: &std::path::Path, name: &str) {
    let content = format!(
        "type: request\nversion: 1\nmethod: GET\nurl: https://api.example.com/{}/x\n",
        name
    );
    fs::write(dir.join(format!("{name}.yaml")), content).unwrap();
}

#[test]
fn scan_5000_requests_within_one_second() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // 三个集合，每个 ~1666 个请求，模拟真实规模
    for c in 0..3 {
        let dir = root.join(format!("集合{c}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("_collection.yaml"),
            "type: collection\nversion: 1\n",
        )
        .unwrap();
        for i in 0..1666 {
            write_request(&dir, &format!("request_{c}_{i}"));
        }
    }

    // 预热一次（首次含磁盘缓存建立，不计入基准）
    let _ = scan::scan(root);

    let started = Instant::now();
    let snapshot = scan::scan(root).expect("扫描应成功");
    let elapsed = started.elapsed();

    let total: usize = snapshot
        .collections
        .iter()
        .map(|c| count_requests(&c.children))
        .sum();
    assert_eq!(total, 1666 * 3);
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "扫描 5000 个请求应在 1 秒内，实际 {} ms",
        elapsed.as_millis()
    );
    println!("扫描 5000 请求耗时：{} ms", elapsed.as_millis());
}

fn count_requests(items: &[Node]) -> usize {
    items
        .iter()
        .map(|n| match n {
            Node::Request(_) => 1,
            Node::Folder(f) => count_requests(&f.children),
        })
        .sum()
}

#[test]
fn script_cold_start_under_50ms_on_release() {
    // 冷启动：全新运行时 + 全新 QuickJS 上下文 + 空脚本
    let mut worst = std::time::Duration::ZERO;
    for i in 0..10 {
        let started = Instant::now();
        let out =
            lanpostman_core::script::engine::run(lanpostman_core::script::engine::ScriptInput {
                source: "pm.globals.set('cold', 'start');".to_string(),
                timeout_ms: 5000,
                memory_mb: 32,
                ..Default::default()
            });
        worst = worst.max(started.elapsed());
        assert!(out.error.is_none(), "第 {i} 次：{:?}", out.error);
    }
    println!("脚本冷启动最慢一次：{} ms", worst.as_millis());
    if !cfg!(debug_assertions) {
        assert!(
            worst.as_millis() <= 50,
            "release 下脚本冷启动应 ≤ 50 ms，实际 {} ms",
            worst.as_millis()
        );
    }
}
