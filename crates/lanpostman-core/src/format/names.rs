//! 名称规则（技术文档 5.1）。
//!
//! 请求、文件夹、集合、环境通用的名称校验、导入清理和重名加序号。

use crate::error::CoreError;

/// 名称的最大长度（字符数，技术文档 5.1）。
pub const MAX_NAME_LEN: usize = 100;

/// 工作区根目录下保留给环境目录的名字（技术文档 5.1）。
pub const RESERVED_WORKSPACE_DIR: &str = "environments";

/// Windows 保留设备名，不区分大小写（技术文档 5.1）。
const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 名称里禁止出现的字符（技术文档 5.1）。
const FORBIDDEN_CHARS: [char; 9] = ['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// 校验名称，返回去掉了首尾空白的名称。
///
/// 规则（技术文档 5.1）：不含 `/\:*?"<>|` 和控制字符；不是 `.` 或 `..`；
/// 不以 `.` 开头；不是 Windows 保留名；不超过 [`MAX_NAME_LEN`] 个字符。
pub fn validate_name(name: &str) -> Result<String, CoreError> {
    let trimmed = name.trim();
    let reject = |reason: String| Err(CoreError::InvalidName(reason))?;

    if trimmed.is_empty() {
        return reject("名称不能为空".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return reject(format!("名称不能是“{trimmed}”"));
    }
    if trimmed.starts_with('.') {
        return reject("名称不能以“.”开头".to_string());
    }
    if let Some(ch) = trimmed
        .chars()
        .find(|c| FORBIDDEN_CHARS.contains(c) || c.is_control())
    {
        return reject(format!("名称不能包含字符“{ch}”"));
    }
    if is_windows_reserved(trimmed) {
        return reject(format!("“{trimmed}”是 Windows 保留名"));
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return reject(format!("名称不能超过 {MAX_NAME_LEN} 个字符"));
    }
    Ok(trimmed.to_string())
}

/// 名字去掉扩展名之后（第一个 `.` 之前的部分）是否为 Windows 保留名。
pub fn is_windows_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    WINDOWS_RESERVED.contains(&base.to_ascii_uppercase().as_str())
}

/// 导入时把外部名称清理成合法名称（技术文档 6.9 的 `import.name_changed`）。
///
/// 替换非法字符为 `-`、去掉开头的 `.`、保留名前加 `_`、截断到最大长度；
/// 清理后为空时返回“未命名”。
pub fn sanitize_name(name: &str) -> String {
    let mut cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if FORBIDDEN_CHARS.contains(&c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();

    cleaned = cleaned.trim_start_matches('.').to_string();
    if is_windows_reserved(&cleaned) {
        cleaned = format!("_{cleaned}");
    }
    if cleaned.chars().count() > MAX_NAME_LEN {
        cleaned = cleaned.chars().take(MAX_NAME_LEN).collect();
    }
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "未命名".to_string()
    } else {
        cleaned
    }
}

/// 目标名称已被占用时追加序号：`name`、`name 2`、`name 3`……
///
/// `taken` 是已占用的名称集合（不含扩展名，已按调用方的命名空间传入）。
pub fn unique_name(taken: &[String], desired: &str) -> String {
    let exists = |n: &str| taken.iter().any(|t| t == n);
    if !exists(desired) {
        return desired.to_string();
    }
    for n in 2.. {
        let candidate = format!("{desired} {n}");
        if !exists(&candidate) {
            return candidate;
        }
    }
    unreachable!("序号不会用尽")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_names_pass_and_are_trimmed() {
        assert_eq!(validate_name("创建订单").unwrap(), "创建订单");
        assert_eq!(validate_name("  login v2  ").unwrap(), "login v2");
        assert_eq!(validate_name("api.v1.backup").unwrap(), "api.v1.backup");
    }

    #[test]
    fn empty_and_whitespace_are_rejected() {
        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
    }

    #[test]
    fn dot_names_are_rejected() {
        assert!(validate_name(".").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name(".hidden").is_err());
    }

    #[test]
    fn forbidden_and_control_chars_are_rejected() {
        for bad in [
            "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b",
        ] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        assert!(validate_name("a\u{0007}b").is_err());
    }

    #[test]
    fn windows_reserved_names_are_rejected_case_insensitively() {
        for bad in ["CON", "con", "Con", "NUL", "com1", "LPT9"] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        // 保留名判断看第一个点之前的部分
        assert!(validate_name("CON.yaml").is_err());
        assert!(validate_name("constant").is_ok());
        assert!(validate_name("con.radix").is_err());
    }

    #[test]
    fn overlong_names_are_rejected() {
        let ok = "名".repeat(MAX_NAME_LEN);
        assert!(validate_name(&ok).is_ok());
        let too_long = "名".repeat(MAX_NAME_LEN + 1);
        assert!(validate_name(&too_long).is_err());
    }

    #[test]
    fn error_is_invalid_name() {
        let e = validate_name("a/b").unwrap_err();
        assert!(matches!(e, CoreError::InvalidName(_)));
    }

    #[test]
    fn sanitize_replaces_forbidden_chars() {
        assert_eq!(sanitize_name("a/b\\c:d"), "a-b-c-d");
        assert_eq!(sanitize_name("  平台/订单  "), "平台-订单");
    }

    #[test]
    fn sanitize_strips_leading_dots_and_handles_reserved() {
        assert_eq!(sanitize_name(".hidden"), "hidden");
        assert_eq!(sanitize_name("CON"), "_CON");
        assert_eq!(sanitize_name("com1"), "_com1");
    }

    #[test]
    fn sanitize_truncates_and_falls_back() {
        assert_eq!(
            sanitize_name(&"a".repeat(150)).chars().count(),
            MAX_NAME_LEN
        );
        assert_eq!(sanitize_name("///"), "---");
        assert_eq!(sanitize_name("   .   "), "未命名");
    }

    #[test]
    fn unique_name_appends_counter() {
        let taken: Vec<String> = vec!["查询".into()];
        assert_eq!(unique_name(&taken, "创建"), "创建");
        assert_eq!(unique_name(&taken, "查询"), "查询 2");

        let taken: Vec<String> = vec!["x".into(), "x 2".into(), "x 3".into()];
        assert_eq!(unique_name(&taken, "x"), "x 4");
    }

    #[test]
    fn reserved_workspace_dir_is_exposed() {
        assert_eq!(RESERVED_WORKSPACE_DIR, "environments");
    }
}
