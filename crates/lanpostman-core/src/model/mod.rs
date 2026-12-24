//! 领域模型（技术文档第 5 章）。
//!
//! 这些结构体的 JSON 形式同时用于 IPC 与前端编辑缓冲区；
//! YAML 文件格式由 `format` 模块负责（LP1-02 / LP1-03），本模块只定义模型。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 当前文件格式的版本号（技术文档 5.2）。
pub const CURRENT_VERSION: u32 = 1;

fn is_true(v: &bool) -> bool {
    *v
}

/// 参数、请求头、urlencoded 表格的一行（技术文档 5.2）。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyValueRow {
    pub key: String,
    pub value: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// 认证类型（技术文档 5.2、6.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    /// 向上一级继承。
    #[default]
    Inherit,
    None,
    Basic,
    Bearer,
    /// 文档约定的键名是 `apikey`（技术文档 5.2），不是 serde 默认的 `api_key`。
    #[serde(rename = "apikey")]
    ApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BasicAuth {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BearerAuth {
    pub token: String,
}

/// API Key 放在请求头还是查询参数（技术文档 6.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyIn {
    #[default]
    Header,
    Query,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyAuth {
    pub key: String,
    pub value: String,
    #[serde(rename = "in")]
    pub in_: ApiKeyIn,
}

/// 认证定义。字段名与技术文档 5.2 的 YAML 写法一致：
/// `auth: { type: bearer, bearer: { token: … } }`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Auth {
    #[serde(rename = "type")]
    pub kind: AuthType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basic: Option<BasicAuth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bearer: Option<BearerAuth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apikey: Option<ApiKeyAuth>,
}

impl Auth {
    pub fn inherit() -> Self {
        Self::default()
    }

    pub fn basic(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            kind: AuthType::Basic,
            basic: Some(BasicAuth {
                username: username.into(),
                password: password.into(),
            }),
            bearer: None,
            apikey: None,
        }
    }

    pub fn bearer(token: impl Into<String>) -> Self {
        Self {
            kind: AuthType::Bearer,
            basic: None,
            bearer: Some(BearerAuth {
                token: token.into(),
            }),
            apikey: None,
        }
    }

    pub fn apikey(key: impl Into<String>, value: impl Into<String>, in_: ApiKeyIn) -> Self {
        Self {
            kind: AuthType::ApiKey,
            basic: None,
            bearer: None,
            apikey: Some(ApiKeyAuth {
                key: key.into(),
                value: value.into(),
                in_,
            }),
        }
    }
}

/// 请求体模式（技术文档 5.2）。`form-data` 是文档里约定的键名。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BodyMode {
    #[default]
    None,
    Raw,
    Urlencoded,
    FormData,
}

/// raw 请求体的语言，只影响高亮和自动 Content-Type（技术文档 5.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RawLanguage {
    #[default]
    Json,
    Xml,
    Text,
    Html,
    #[serde(rename = "javascript")]
    JavaScript,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RawBody {
    pub language: RawLanguage,
    pub text: String,
}

/// form-data 行的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FormDataType {
    #[default]
    Text,
    File,
}

/// form-data 的一行。`type` 为 `file` 时用 `src`（技术文档 5.2）。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FormDataRow {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: FormDataType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    pub mode: BodyMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<RawBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urlencoded: Option<Vec<KeyValueRow>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form_data: Option<Vec<FormDataRow>>,
}

impl Body {
    pub fn raw(language: RawLanguage, text: impl Into<String>) -> Self {
        Self {
            mode: BodyMode::Raw,
            raw: Some(RawBody {
                language,
                text: text.into(),
            }),
            urlencoded: None,
            form_data: None,
        }
    }
}

/// 提取规则的目标作用域。值写入运行时覆盖层（技术文档 6.2、6.7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractScope {
    #[default]
    Environment,
    Collection,
    Global,
}

/// 响应提取规则（T10，技术文档 5.2、6.7）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtractRule {
    pub json_path: String,
    pub variable: String,
    pub scope: ExtractScope,
    /// 默认 `true`；只有 `false` 时写出。
    #[serde(skip_serializing_if = "is_true")]
    pub overwrite: bool,
}

impl Default for ExtractRule {
    fn default() -> Self {
        Self {
            json_path: String::new(),
            variable: String::new(),
            scope: ExtractScope::Environment,
            overwrite: true,
        }
    }
}

/// 断言的目标（技术文档 5.2、6.7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssertTarget {
    #[default]
    Status,
    Header,
    Body,
    Time,
}

/// 断言操作符（技术文档 5.2：多词操作符用驼峰 `notExists`、`notContains`）。
/// 每个 target 只允许其中一部分，校验在保存时做（LP1-09 之后接入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssertOp {
    #[default]
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Exists,
    #[serde(rename = "notExists")]
    NotExists,
    Contains,
    #[serde(rename = "notContains")]
    NotContains,
    Matches,
    Type,
}

/// 无代码断言（T5，技术文档 5.2、6.7）。`value` 恒为字符串，可含 `{{}}`。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AssertRule {
    pub target: AssertTarget,
    pub op: AssertOp,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// 请求级设置覆盖（技术文档 5.2）。缺省的字段继承全局设置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RequestSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssl_verify: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RequestDocType {
    #[default]
    Request,
}

/// 一个请求（技术文档 5.2）。`extra` 保留未知字段，保证无损往返。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RequestDoc {
    #[serde(rename = "type")]
    pub doc_type: RequestDocType,
    pub version: u32,
    pub method: String,
    pub url: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<KeyValueRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValueRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Pre-request 脚本。v1 执行（技术文档 6.6）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_request: Option<String>,
    /// Tests 脚本原文。v1 不执行，仅保留。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tests: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extract: Vec<ExtractRule>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assert: Vec<AssertRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<RequestSettings>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for RequestDoc {
    fn default() -> Self {
        Self {
            doc_type: RequestDocType::Request,
            version: CURRENT_VERSION,
            method: "GET".to_string(),
            url: String::new(),
            query: Vec::new(),
            headers: Vec::new(),
            auth: None,
            body: None,
            pre_request: None,
            tests: None,
            extract: Vec::new(),
            assert: Vec::new(),
            description: None,
            settings: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CollectionDocType {
    #[default]
    Collection,
}

/// Postman 导入来源信息（技术文档 5.3），只作追溯用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PostmanMeta {
    pub id: String,
    pub schema: String,
}

/// 集合元数据 `_collection.yaml`（技术文档 5.3）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CollectionDoc {
    #[serde(rename = "type")]
    pub doc_type: CollectionDocType,
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValueRow>,
    /// 集合级脚本原文。v1 不执行，仅保留（技术文档 1.4、5.3）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_request: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tests: Option<String>,
    /// 直接子项的显示顺序（技术文档 5.4）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postman: Option<PostmanMeta>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for CollectionDoc {
    fn default() -> Self {
        Self {
            doc_type: CollectionDocType::Collection,
            version: CURRENT_VERSION,
            description: None,
            variables: BTreeMap::new(),
            auth: None,
            headers: Vec::new(),
            pre_request: None,
            tests: None,
            order: Vec::new(),
            postman: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderDocType {
    #[default]
    Folder,
}

/// 文件夹元数据 `_folder.yaml`（技术文档 5.4）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderDoc {
    #[serde(rename = "type")]
    pub doc_type: FolderDocType,
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValueRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_request: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tests: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for FolderDoc {
    fn default() -> Self {
        Self {
            doc_type: FolderDocType::Folder,
            version: CURRENT_VERSION,
            description: None,
            auth: None,
            headers: Vec::new(),
            pre_request: None,
            tests: None,
            order: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// 环境与全局变量共用的文件类型（技术文档 5.5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VarFileKind {
    #[default]
    Environment,
    Global,
}

/// 环境文件，以及应用数据目录里的 `globals.yaml`（技术文档 5.5）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvironmentDoc {
    #[serde(rename = "type")]
    pub doc_type: VarFileKind,
    pub version: u32,
    /// 键按字典序输出（技术文档 5.5）。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for EnvironmentDoc {
    fn default() -> Self {
        Self {
            doc_type: VarFileKind::Environment,
            version: CURRENT_VERSION,
            variables: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests;
