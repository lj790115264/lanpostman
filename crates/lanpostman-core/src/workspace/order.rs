//! 排序与顺序清单（LP1-06，技术文档 5.4）。
//!
//! 默认顺序是自然排序：不区分大小写，数字段按数值比较，文件夹与
//! 请求混排；完全相同的名字按码点比较。`order` 清单里的项排在前面，
//! 未列出的项按默认顺序追加在后面。

/// 自然排序比较器（技术文档 5.4 规则 3）。
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let (mut ia, mut ib) = (a.chars().peekable(), b.chars().peekable());
    while ia.peek().is_some() && ib.peek().is_some() {
        let ca = *ia.peek().expect("peek 过");
        let cb = *ib.peek().expect("peek 过");
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            // 数字段按数值比较：先比位数，再比字典序
            let mut da = String::new();
            while ia.peek().is_some_and(|c| c.is_ascii_digit()) {
                da.push(ia.next().expect("peek 过"));
            }
            let mut db = String::new();
            while ib.peek().is_some_and(|c| c.is_ascii_digit()) {
                db.push(ib.next().expect("peek 过"));
            }
            let ta = da.trim_start_matches('0');
            let tb = db.trim_start_matches('0');
            let ord = ta
                .len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| da.len().cmp(&db.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let la = ca.to_lowercase().next().unwrap_or(ca);
            let lb = cb.to_lowercase().next().unwrap_or(cb);
            let ord = la.cmp(&lb);
            if ord != Ordering::Equal {
                return ord;
            }
            ia.next();
            ib.next();
        }
    }
    // 前缀相等：短的在前；剩下部分继续自然比较
    match (ia.peek().is_some(), ib.peek().is_some()) {
        (false, false) => a.cmp(b),
        (false, true) => Ordering::Less,
        (true, false) => Ordering::Greater,
        (true, true) => unreachable!("循环条件保证"),
    }
}

/// 默认顺序：按自然排序。
pub fn natural_sorted<T: AsRef<str>>(entries: &[T]) -> Vec<String> {
    let mut names: Vec<String> = entries.iter().map(|e| e.as_ref().to_string()).collect();
    names.sort_by(|a, b| natural_cmp(a, b));
    names
}

/// 合并顺序清单与默认顺序（技术文档 5.4 规则 1、2）。
///
/// 清单里仍存在的项按清单顺序排前，未列出的项按自然排序追加在后。
/// 清单里指向不存在文件的项由 [`clean_order`] 在保存时清除。
pub fn sorted_children(entries: &[String], order: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::with_capacity(entries.len());
    let mut remaining: Vec<&String> = entries.iter().collect();
    for listed in order {
        if let Some(pos) = remaining.iter().position(|e| *e == listed) {
            result.push(remaining.remove(pos).clone());
        }
    }
    remaining.sort_by(|a, b| natural_cmp(a, b));
    result.extend(remaining.into_iter().cloned());
    result
}

/// 清除清单里指向不存在文件的项（技术文档 5.4 规则 4）。
/// 清单为空或与默认顺序一致时返回空清单（规则 5：没有 order 字段就是纯默认排序）。
pub fn clean_order(entries: &[String], order: &[String]) -> Vec<String> {
    let cleaned: Vec<String> = order
        .iter()
        .filter(|o| entries.contains(o))
        .filter(|o| !o.is_empty())
        .cloned()
        .collect();
    if cleaned.is_empty() || cleaned == natural_sorted(entries) {
        Vec::new()
    } else {
        cleaned
    }
}

/// 当前清单是否等价于默认排序（用于决定要不要写 order 字段）。
pub fn is_default_order(entries: &[String], order: &[String]) -> bool {
    clean_order(entries, order).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort_numbers_numerically() {
        let mut names = vec!["项10".to_string(), "项2".to_string(), "项1".to_string()];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["项1", "项2", "项10"]);
    }

    #[test]
    fn natural_sort_is_case_insensitive_then_codepoint() {
        let mut names = vec![
            "banana".to_string(),
            "Apple".to_string(),
            "apple2".to_string(),
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["Apple", "apple2", "banana"]);
        // 忽略大小写相同时按码点：大写在前
        let mut same = vec!["apple".to_string(), "Apple".to_string()];
        same.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(same, vec!["Apple", "apple"]);
    }

    #[test]
    fn natural_sort_mixed_digits_and_text() {
        let mut names = vec![
            "a10b".to_string(),
            "a9c".to_string(),
            "a9".to_string(),
            "a01".to_string(),
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["a01", "a9", "a9c", "a10b"]);
    }

    #[test]
    fn leading_zeros_compare_by_value_then_length() {
        // 数值相等时，位数少的排前面（与 Windows 资源管理器一致）
        assert_eq!(natural_cmp("a7", "a007"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("a0", "a000"), std::cmp::Ordering::Less);
    }

    #[test]
    fn prefix_ordering() {
        assert_eq!(natural_cmp("查询", "查询详情"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("查询详情", "查询"), std::cmp::Ordering::Greater);
        assert_eq!(natural_cmp("same", "same"), std::cmp::Ordering::Equal);
    }

    #[test]
    fn folders_and_files_sort_together() {
        let entries = vec![
            "查询列表.yaml".to_string(),
            "查询".to_string(),
            "创建订单.yaml".to_string(),
        ];
        assert_eq!(
            natural_sorted(&entries),
            vec!["创建订单.yaml", "查询", "查询列表.yaml"]
        );
    }

    #[test]
    fn order_list_takes_priority_unlisted_appended() {
        let entries: Vec<String> = vec!["a.yaml".into(), "b.yaml".into(), "c.yaml".into()];
        let order: Vec<String> = vec!["c.yaml".into()];
        assert_eq!(
            sorted_children(&entries, &order),
            vec!["c.yaml", "a.yaml", "b.yaml"]
        );
    }

    #[test]
    fn missing_entries_do_not_break_order_list() {
        let entries: Vec<String> = vec!["a.yaml".into(), "b.yaml".into()];
        let order: Vec<String> = vec!["gone.yaml".into(), "b.yaml".into()];
        assert_eq!(sorted_children(&entries, &order), vec!["b.yaml", "a.yaml"]);
    }

    #[test]
    fn clean_order_removes_missing_and_defaults() {
        let entries: Vec<String> = vec!["b.yaml".into(), "a.yaml".into()];
        // 清理后与自然排序一致（a、b）→ 返回空（不写 order 字段）
        let order: Vec<String> = vec!["gone.yaml".into(), "a.yaml".into(), "b.yaml".into()];
        assert!(clean_order(&entries, &order).is_empty());

        // 清理后与自然排序不一致 → 保留用户的手工顺序
        let order: Vec<String> = vec!["gone.yaml".into(), "b.yaml".into()];
        assert_eq!(clean_order(&entries, &order), vec!["b.yaml"]);
    }

    #[test]
    fn is_default_order_detects_effective_default() {
        let entries: Vec<String> = vec!["b".into(), "a".into()];
        assert!(is_default_order(&entries, &[]));
        assert!(is_default_order(&entries, &["a".into(), "b".into()]));
        assert!(!is_default_order(&entries, &["b".into()]));
    }
}
