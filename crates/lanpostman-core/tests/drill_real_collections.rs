//! 真实集合演练（LP5-08，技术文档 6.9）。
//!
//! 用贴近真实导出形态的集合（认证嵌套、GraphQL、WebSocket、禁用变量、
//! 集合级脚本、示例响应、本地文件路径、非法名字）走完整的 预览 → 提交
//! 流程，核对导入报告逐条有结论、无静默丢失。演练记录见
//! docs/drill-real-collections.md。

use lanpostman_core::import::plan::{commit_import, preview_import};

const REALISTIC: &str = include_str!("fixtures/postman/drill-realistic-v21.json");
const V20_MINIMAL: &str = include_str!("fixtures/postman/drill-v20-minimal.json");

#[test]
fn drill_realistic_collection_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    // 预览
    let plan = preview_import(root, REALISTIC).unwrap();
    assert_eq!(plan.collection_name, "订单中心 (Production)");

    // 结构核对
    let paths: Vec<String> = plan.files.iter().map(|f| f.path.clone()).collect();
    assert!(paths.contains(&"_collection.yaml".to_string()));
    assert!(paths.contains(&"🔐 认证/_folder.yaml".to_string()));
    assert!(paths.contains(&"🔐 认证/登录获取 token.yaml".to_string()));
    assert!(paths.contains(&"📦 订单/GraphQL 订单统计.yaml".to_string()));
    assert!(paths.contains(&"💰 退款/上传退款凭证.yaml".to_string()));
    // 「临时草稿（勿动）*」的 * 是非法字符 → 清理
    assert!(paths.contains(&"临时草稿（勿动）-/_folder.yaml".to_string()));

    // 提交 + 读回验证
    let report = commit_import(&plan).unwrap();
    assert_eq!(report.written.len(), plan.files.len());
    let target = root.join("订单中心 (Production)");
    let read =
        lanpostman_core::workspace::documents::read_document(&target.join("📦 订单/创建订单.yaml"))
            .expect("导入的请求必须能被工作区读取");
    assert!(matches!(
        read.kind,
        lanpostman_core::workspace::documents::DocKind::Request
    ));

    // 提交（同一个集合已存在）→ 不覆盖，序号追加
    let plan2 = preview_import(root, REALISTIC).unwrap();
    assert_eq!(plan2.collection_name, "订单中心 (Production) 2");
}

#[test]
fn drill_every_problem_has_a_conclusion() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = preview_import(tmp.path(), REALISTIC).unwrap();
    let codes: Vec<&str> = plan.issues.iter().map(|i| i.code.as_str()).collect();

    // oauth2 没有 accessToken → 不支持认证，原文保留
    assert!(codes.contains(&"import.auth_unsupported"), "{codes:?}");
    let collection_yaml = &plan.files[0].content;
    assert!(
        collection_yaml.contains("postman.auth"),
        "oauth2 原始定义必须保留在 _collection.yaml 的 extra"
    );

    // GraphQL / WebSocket → 逐条警告
    assert!(codes.contains(&"import.body_unsupported"), "{codes:?}");
    assert!(codes.contains(&"import.item_unsupported"), "{codes:?}");

    // 示例响应跳过
    assert!(codes.contains(&"import.examples_skipped"), "{codes:?}");

    // 集合 Tests 脚本 → 专码警告
    assert!(
        codes.contains(&"script.collection_not_executed"),
        "{codes:?}"
    );
    // 请求 Tests（登录）→ tests_not_executed
    assert!(codes.contains(&"script.tests_not_executed"), "{codes:?}");

    // 集合级脚本用了 require('crypto-js') → 白名单内，不告警
    assert!(!codes.contains(&"script.unsupported_library"), "{codes:?}");

    // 本地文件路径 → 警告 + 文件名替换
    assert!(codes.contains(&"import.file_path_local"), "{codes:?}");

    // 非法名字 → 清理提示
    assert!(codes.contains(&"import.name_changed"), "{codes:?}");

    // 禁用变量 → 提示
    assert!(codes.contains(&"import.variable_disabled"), "{codes:?}");

    // {{$guid}} 在支持清单内（vars::dynamic），不产生未知动态变量警告
    // （$guid 支持）；其它未知动态变量才会出现
    for issue in &plan.issues {
        assert!(!issue.message.is_empty());
    }
}

#[test]
fn drill_v20_minimal_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = preview_import(tmp.path(), V20_MINIMAL).unwrap();
    assert_eq!(plan.files.len(), 2, "_collection.yaml + 1 个请求");
    let report = commit_import(&plan).unwrap();
    assert_eq!(report.written.len(), 2);
    let target = tmp.path().join("Legacy Export");
    let read = lanpostman_core::workspace::documents::read_document(&target.join("Ping.yaml"))
        .expect("v2.0 请求能读回");
    assert!(matches!(
        read.kind,
        lanpostman_core::workspace::documents::DocKind::Request
    ));
}

#[test]
fn drill_no_silent_loss_in_file_contents() {
    // 「没有静默丢失」：特殊内容必须出现在产出文件里
    let tmp = tempfile::tempdir().unwrap();
    let plan = preview_import(tmp.path(), REALISTIC).unwrap();
    let all: String = plan.files.iter().map(|f| f.content.as_str()).collect();

    // 禁用的 query 参数保留（disabled 标记）
    assert!(all.contains("disabled: true"), "禁用行必须保留");
    // 大整数 id 的原文保留
    assert!(all.contains("{{orderId}}"), "变量占位符原样保留");
    // description 里的 HTML 内容保留
    assert!(all.contains("订单中心对外接口"));
    // basic 认证（退款文件夹级）保留
    assert!(all.contains("refund-bot"));
    // formdata 文件行保留（文件名形式）
    assert!(all.contains("receipt.png"));
    // 集合脚本原文保留
    assert!(all.contains("HmacSHA256"));
}
