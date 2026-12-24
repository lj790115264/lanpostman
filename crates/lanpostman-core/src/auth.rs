//! 认证与请求头继承（LP1-08，技术文档 6.3）。
//!
//! 有效认证与有效请求头由集合、途经文件夹、请求三级共同决定：
//! 认证从请求开始向上找第一个非 `inherit` 的定义；请求头三层合并，
//! 键名相同（不区分大小写）以更近的层级为准，禁用的行不参与。

use crate::model::{ApiKeyAuth, ApiKeyIn, Auth, AuthType, KeyValueRow};

/// 祖先链上的一层（集合或文件夹的元数据）。数组顺序：从外层（集合）
/// 到内层（最近的文件夹）（技术文档 2.3 的"祖先链"）。
#[derive(Debug, Clone, Copy)]
pub struct Layer<'a> {
    pub auth: Option<&'a Auth>,
    pub headers: &'a [KeyValueRow],
}

/// 有效认证。请求省略 `auth` 等于 `inherit`；到集合都没有找到时按
/// `none` 处理（技术文档 6.3）。
pub fn effective_auth(request_auth: Option<&Auth>, ancestors: &[Layer]) -> Auth {
    let chain = std::iter::once(request_auth).chain(ancestors.iter().rev().map(|l| l.auth));
    for auth in chain.flatten() {
        if auth.kind != AuthType::Inherit {
            return auth.clone();
        }
    }
    Auth {
        kind: AuthType::None,
        basic: None,
        bearer: None,
        apikey: None,
    }
}

/// 有效请求头：从外层到内层合并，更近的同名行（不区分大小写）覆盖
/// 更远的，并保持首次出现的位置；禁用的行跳过（技术文档 6.3）。
pub fn effective_headers(request_headers: &[KeyValueRow], ancestors: &[Layer]) -> Vec<KeyValueRow> {
    let mut result: Vec<KeyValueRow> = Vec::new();
    let layers = ancestors
        .iter()
        .map(|l| l.headers)
        .chain(std::iter::once(request_headers));
    for rows in layers {
        for row in rows.iter().filter(|r| !r.disabled) {
            match result
                .iter_mut()
                .find(|r| r.key.eq_ignore_ascii_case(&row.key))
            {
                Some(existing) => *existing = row.clone(),
                None => result.push(row.clone()),
            }
        }
    }
    result
}

/// 认证注入到请求上的凭据：追加的请求头与查询参数（技术文档 6.3）。
/// 调用方（管线）负责让这些值覆盖用户手写的同名项。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthInjection {
    pub headers: Vec<(String, String)>,
    pub query: Vec<(String, String)>,
}

/// 由已解析的有效认证计算注入内容。变量替换发生在管线阶段，
/// 这里的值可能仍含 `{{}}`。
pub fn auth_injection(auth: &Auth) -> AuthInjection {
    match auth.kind {
        AuthType::None | AuthType::Inherit => AuthInjection::default(),
        AuthType::Basic => {
            let creds = auth
                .basic
                .as_ref()
                .map(|b| format!("{}:{}", b.username, b.password))
                .unwrap_or_default();
            AuthInjection {
                headers: vec![(
                    "Authorization".to_string(),
                    format!("Basic {}", base64_encode(creds.as_bytes())),
                )],
                query: Vec::new(),
            }
        }
        AuthType::Bearer => {
            let token = auth
                .bearer
                .as_ref()
                .map(|b| b.token.clone())
                .unwrap_or_default();
            AuthInjection {
                headers: vec![("Authorization".to_string(), format!("Bearer {token}"))],
                query: Vec::new(),
            }
        }
        AuthType::ApiKey => {
            let a: &ApiKeyAuth = auth.apikey.as_ref().expect("ApiKey 认证必有 apikey 字段");
            match a.in_ {
                ApiKeyIn::Header => AuthInjection {
                    headers: vec![(a.key.clone(), a.value.clone())],
                    query: Vec::new(),
                },
                ApiKeyIn::Query => AuthInjection {
                    headers: Vec::new(),
                    query: vec![(a.key.clone(), a.value.clone())],
                },
            }
        }
    }
}

/// 标准 Base64（RFC 4648，带填充）。只用于 Basic 认证，不引依赖。
pub fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BasicAuth, BearerAuth};

    fn rows(pairs: &[(&str, &str)]) -> Vec<KeyValueRow> {
        pairs
            .iter()
            .map(|(k, v)| KeyValueRow {
                key: k.to_string(),
                value: v.to_string(),
                ..Default::default()
            })
            .collect()
    }

    fn auth_of(kind: AuthType) -> Auth {
        Auth {
            kind,
            basic: None,
            bearer: None,
            apikey: None,
        }
    }

    #[test]
    fn request_auth_wins_over_ancestors() {
        let collection = Auth::basic("c", "c");
        let folder = Auth::bearer("f");
        let request = Auth::apikey("X", "v", ApiKeyIn::Header);
        let ancestors = [
            Layer {
                auth: Some(&collection),
                headers: &[],
            },
            Layer {
                auth: Some(&folder),
                headers: &[],
            },
        ];
        assert_eq!(
            effective_auth(Some(&request), &ancestors),
            Auth::apikey("X", "v", ApiKeyIn::Header)
        );
    }

    // 技术文档 10.2"认证"：中间一层设为 none 会阻断继承
    #[test]
    fn none_in_middle_blocks_inheritance() {
        let collection = Auth::bearer("collection-token");
        let folder = auth_of(AuthType::None);
        let ancestors = [
            Layer {
                auth: Some(&collection),
                headers: &[],
            },
            Layer {
                auth: Some(&folder),
                headers: &[],
            },
        ];
        assert_eq!(effective_auth(None, &ancestors), auth_of(AuthType::None));
    }

    #[test]
    fn nearest_ancestor_wins() {
        let collection = Auth::basic("c", "c");
        let folder = Auth::bearer("{{folder-token}}");
        let ancestors = [
            Layer {
                auth: Some(&collection),
                headers: &[],
            },
            Layer {
                auth: Some(&folder),
                headers: &[],
            },
        ];
        assert_eq!(
            effective_auth(None, &ancestors),
            Auth {
                kind: AuthType::Bearer,
                basic: None,
                bearer: Some(BearerAuth {
                    token: "{{folder-token}}".to_string()
                }),
                apikey: None,
            }
        );
    }

    #[test]
    fn everything_inherit_falls_back_to_none() {
        let folder = auth_of(AuthType::Inherit);
        let ancestors = [Layer {
            auth: Some(&folder),
            headers: &[],
        }];
        assert_eq!(effective_auth(None, &ancestors), auth_of(AuthType::None));
    }

    #[test]
    fn headers_merge_case_insensitive_nearer_wins() {
        let collection_rows = rows(&[("X-Tenant", "demo"), ("Authorization", "Bearer old")]);
        let folder_rows = rows(&[("authorization", "Bearer new"), ("X-Section", "query")]);
        let request_rows = rows(&[("x-tenant", "req")]);
        let ancestors = [
            Layer {
                auth: None,
                headers: &collection_rows,
            },
            Layer {
                auth: None,
                headers: &folder_rows,
            },
        ];
        let effective = effective_headers(&request_rows, &ancestors);
        let pairs: Vec<(String, String)> = effective
            .iter()
            .map(|r| (r.key.clone(), r.value.clone()))
            .collect();
        // 同名键保持首次出现的位置，值取更近的层级
        assert_eq!(
            pairs,
            vec![
                ("x-tenant".to_string(), "req".to_string()),
                ("authorization".to_string(), "Bearer new".to_string()),
                ("X-Section".to_string(), "query".to_string()),
            ]
        );
    }

    #[test]
    fn disabled_rows_are_skipped() {
        let collection_rows = vec![KeyValueRow {
            key: "A".into(),
            value: "1".into(),
            disabled: true,
            ..Default::default()
        }];
        let request_rows = rows(&[("b", "2")]);
        let ancestors = [Layer {
            auth: None,
            headers: &collection_rows,
        }];
        let effective = effective_headers(&request_rows, &ancestors);
        let keys: Vec<&str> = effective.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["b"]);
    }

    #[test]
    fn basic_injection_uses_standard_base64() {
        let auth = Auth {
            kind: AuthType::Basic,
            basic: Some(BasicAuth {
                username: "user".to_string(),
                password: "pass".to_string(),
            }),
            bearer: None,
            apikey: None,
        };
        assert_eq!(
            auth_injection(&auth).headers,
            vec![(
                "Authorization".to_string(),
                "Basic dXNlcjpwYXNz".to_string()
            )]
        );
    }

    #[test]
    fn bearer_injection() {
        let auth = Auth::bearer("{{token}}");
        assert_eq!(
            auth_injection(&auth).headers,
            vec![("Authorization".to_string(), "Bearer {{token}}".to_string())]
        );
        assert!(auth_injection(&auth).query.is_empty());
    }

    #[test]
    fn apikey_header_and_query() {
        let header_auth = Auth::apikey("X-Api-Key", "{{apiKey}}", ApiKeyIn::Header);
        assert_eq!(
            auth_injection(&header_auth).headers,
            vec![("X-Api-Key".to_string(), "{{apiKey}}".to_string())]
        );
        let query_auth = Auth::apikey("apiKey", "{{apiKey}}", ApiKeyIn::Query);
        let inj = auth_injection(&query_auth);
        assert!(inj.headers.is_empty());
        assert_eq!(
            inj.query,
            vec![("apiKey".to_string(), "{{apiKey}}".to_string())]
        );
    }

    #[test]
    fn none_and_inherit_inject_nothing() {
        assert_eq!(
            auth_injection(&auth_of(AuthType::None)),
            AuthInjection::default()
        );
        assert_eq!(
            auth_injection(&auth_of(AuthType::Inherit)),
            AuthInjection::default()
        );
    }

    // RFC 4648 的标准测试向量
    #[test]
    fn base64_standard_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        // Basic 认证的真实样例
        assert_eq!(base64_encode(b"tom:secret"), "dG9tOnNlY3JldA==");
    }
}
