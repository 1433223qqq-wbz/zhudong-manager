//! 诛冬AI管家（Zhudong）核心 DTO、换算工具、ID 生成与兜底目录（适配 Sub2API v2.4.63-zhudong）。

use serde::{Deserialize, Serialize};

/// 默认诛冬API 站点根地址
pub const DEFAULT_BASE_URL: &str = "https://zdai.xyz";
/// 历史已迁移的旧站点主机名（仅用于自动迁移与旧配置识别）
pub const LEGACY_ZHUDONG_HOSTS: &[&str] = &["zzz.wbzai.cn"];
/// 默认官方 QQ 交流群号（站点公告未解析出群号时的权威兜底）
pub const DEFAULT_QQ_GROUP: &str = "685293105";
/// 兼容层（`/api/*` 与 `/api/usage/token`）每 ¥1 对应的配额数；
/// **严禁**对原生 Sub2API `/api/v1/*` 或 `/v1/account/*` 的 1:1 人民币元金额做 500,000 换算。
pub const DEFAULT_QUOTA_PER_UNIT: i64 = 500_000;
/// 前端认证状态变更事件名
pub const AUTH_CHANGED_EVENT: &str = "zhudong-auth-changed";
/// 桌面端官方安装包下载与启动进度事件名
pub const INSTALLER_PROGRESS_EVENT: &str = "zhudong-installer-progress";

/// Sub2API 默认控制台外跳相对路径
#[cfg(test)]
pub const DEFAULT_LOGIN_PATH: &str = "/login";
pub const DEFAULT_PURCHASE_PATH: &str = "/purchase";

/// Sub2API 原生三轨登录认证模式 + 历史只读 PAT 过渡模式
pub const AUTH_MODE_PASSWORD_JWT: &str = "password_jwt";
pub const AUTH_MODE_PERSONAL_API_KEY: &str = "personal_api_key";
pub const AUTH_MODE_API_KEY: &str = "api_key";
pub const AUTH_MODE_LEGACY_PAT: &str = "legacy_pat";

/// v0.1.x 持久化历史模式常量（仅用于启动平滑迁移识别，不再用于新登录）
pub const LEGACY_AUTH_MODE_WEB_SESSION: &str = "web_session";
pub const LEGACY_AUTH_MODE_ACCESS_TOKEN: &str = "access_token";

/// 跨平台固定浏览器形态 `User-Agent`：
/// 登录、刷新及全部 `/api/v1/*` 请求 100% 复用同一 UA，同时满足 `session_binding_mode: "loose"`
/// 与 Nginx 反爬白名单（避免 `401 SESSION_BINDING_MISMATCH` 与 `$block_bad_ua` `403`）。
pub fn zhudong_user_agent() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        concat!(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36 ZhudongManager/",
            env!("CARGO_PKG_VERSION")
        )
    }
    #[cfg(target_os = "macos")]
    {
        concat!(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36 ZhudongManager/",
            env!("CARGO_PKG_VERSION")
        )
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        concat!(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36 ZhudongManager/",
            env!("CARGO_PKG_VERSION")
        )
    }
}

/// 会话快照（前端主壳唯一数据源，绝不包含明文密钥、JWT 或密码）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongSessionSnapshot {
    pub authenticated: bool,
    pub auth_mode: Option<String>,
    pub base_url: String,
    pub quota_per_unit: i64,
    pub user: Option<ZhudongUserProfile>,
    pub quick_api_key_masked: Option<String>,
    pub quick_key_group: Option<String>,
    pub quick_key_label: Option<String>,
    pub last_synced_at: Option<i64>,
    pub auto_sync_enabled: bool,
    #[serde(default)]
    pub allow_api_key_write: bool,
    #[serde(default)]
    pub legacy_pat_deprecated: bool,
    #[serde(default)]
    pub personal_api_key_prefix: Option<String>,
}

impl Default for ZhudongSessionSnapshot {
    fn default() -> Self {
        Self {
            authenticated: false,
            auth_mode: None,
            base_url: DEFAULT_BASE_URL.to_string(),
            quota_per_unit: 1,
            user: None,
            quick_api_key_masked: None,
            quick_key_group: None,
            quick_key_label: None,
            last_synced_at: None,
            auto_sync_enabled: true,
            allow_api_key_write: false,
            legacy_pat_deprecated: false,
            personal_api_key_prefix: None,
        }
    }
}

/// 诛冬站内用户画像（Sub2API 原生金额 1:1 人民币元 `f64`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongUserProfile {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub email: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub allowed_groups: Vec<i64>,
    #[serde(default)]
    pub balance: f64,
    #[serde(default)]
    pub total_recharged: f64,
    #[serde(default = "default_user_concurrency")]
    pub concurrency: i64,
    #[serde(default)]
    pub quota: i64,
    #[serde(default)]
    pub used_quota: i64,
    pub quota_cny: f64,
    #[serde(default)]
    pub used_quota_cny: f64,
    #[serde(default)]
    pub request_count: i64,
    #[serde(default)]
    pub aff_code: String,
    #[serde(default = "default_active_status")]
    pub status: i32,
    #[serde(default = "default_active_status_text")]
    pub status_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

fn default_user_concurrency() -> i64 {
    100
}

fn default_active_status() -> i32 {
    1
}

fn default_active_status_text() -> String {
    "active".to_string()
}

fn default_docs_link() -> String {
    format!("{DEFAULT_BASE_URL}/docs?page=quick-start")
}

fn default_qq_group() -> String {
    DEFAULT_QQ_GROUP.to_string()
}

fn default_model_category() -> String {
    "chat".to_string()
}

fn default_true_bool() -> bool {
    true
}

/// Sub2API 公共站点配置（来自 `GET /api/v1/settings/public`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PublicSettings {
    pub site_name: String,
    pub site_subtitle: String,
    pub api_base_url: String,
    pub doc_url: String,
    pub version: String,
    #[serde(default)]
    pub codex_client_version: String,
    pub server_timezone: String,
    pub server_utc_offset: String,
    pub registration_enabled: bool,
    pub email_verify_enabled: bool,
    pub password_reset_enabled: bool,
    pub totp_enabled: bool,
    pub passkey_enabled: bool,
    pub payment_enabled: bool,
    pub purchase_subscription_enabled: bool,
    pub purchase_subscription_url: String,
    pub model_plaza_enabled: bool,
    pub model_plaza_require_auth: bool,
    pub channel_monitor_enabled: bool,
    pub channel_monitor_hide_throughput: bool,
    pub affiliate_enabled: bool,
    pub personal_api_key_enabled: bool,
    pub api_key_create_verification_enabled: bool,
    pub turnstile_enabled: bool,
    pub promo_code_enabled: bool,
    pub teams_enabled: bool,
}

impl Default for Sub2PublicSettings {
    fn default() -> Self {
        Self {
            site_name: "诛冬API".to_string(),
            site_subtitle: String::new(),
            api_base_url: DEFAULT_BASE_URL.to_string(),
            doc_url: default_docs_link(),
            version: String::new(),
            codex_client_version: String::new(),
            server_timezone: "Asia/Shanghai".to_string(),
            server_utc_offset: "+08:00".to_string(),
            registration_enabled: true,
            email_verify_enabled: true,
            password_reset_enabled: true,
            totp_enabled: true,
            passkey_enabled: true,
            payment_enabled: true,
            purchase_subscription_enabled: false,
            purchase_subscription_url: String::new(),
            model_plaza_enabled: true,
            model_plaza_require_auth: true,
            channel_monitor_enabled: true,
            channel_monitor_hide_throughput: true,
            affiliate_enabled: false,
            personal_api_key_enabled: true,
            api_key_create_verification_enabled: true,
            turnstile_enabled: false,
            promo_code_enabled: true,
            teams_enabled: false,
        }
    }
}

/// 站点运行状态（优先来自 `/api/v1/settings/public`，兜底 `/api/status`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongSiteStatus {
    pub system_name: String,
    pub version: String,
    pub email_verification: bool,
    pub turnstile_check: bool,
    pub quota_per_unit: i64,
    pub display_in_currency: bool,
    pub enable_online_topup: bool,
    pub top_up_link: String,
    pub server_address: String,
    #[serde(default = "default_docs_link")]
    pub docs_link: String,
    #[serde(default = "default_qq_group")]
    pub qq_group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_settings: Option<Sub2PublicSettings>,
}

impl Default for ZhudongSiteStatus {
    fn default() -> Self {
        Self {
            system_name: "诛冬API".to_string(),
            version: String::new(),
            email_verification: true,
            turnstile_check: false,
            quota_per_unit: 1,
            display_in_currency: true,
            enable_online_topup: true,
            top_up_link: format!("{DEFAULT_BASE_URL}{DEFAULT_PURCHASE_PATH}"),
            server_address: DEFAULT_BASE_URL.to_string(),
            docs_link: default_docs_link(),
            qq_group: default_qq_group(),
            public_settings: None,
        }
    }
}

/// 原生账密登录入参（`POST /api/v1/auth/login`）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordLoginInput {
    pub base_url: Option<String>,
    pub identifier: String,
    pub password: String,
}

impl std::fmt::Debug for PasswordLoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordLoginInput")
            .field("base_url", &self.base_url)
            .field("identifier", &self.identifier)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// 原生账密登录返回（支持直登成功或进入 2FA 验证步骤）
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PasswordLoginResult {
    pub requires_2fa: bool,
    pub session: Option<ZhudongSessionSnapshot>,
    pub temp_token: Option<String>,
    pub user_email_masked: Option<String>,
    #[serde(default)]
    pub required_factors: Vec<String>,
    #[serde(default)]
    pub passed_factors: Vec<String>,
    pub next_factor: Option<String>,
}

impl std::fmt::Debug for PasswordLoginResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordLoginResult")
            .field("requires_2fa", &self.requires_2fa)
            .field("session", &self.session)
            .field(
                "temp_token",
                &self.temp_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("user_email_masked", &self.user_email_masked)
            .field("required_factors", &self.required_factors)
            .field("passed_factors", &self.passed_factors)
            .field("next_factor", &self.next_factor)
            .finish()
    }
}

/// 2FA TOTP 二步登录入参（`POST /api/v1/auth/login/2fa`）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoFactorLoginInput {
    pub base_url: Option<String>,
    pub temp_token: String,
    pub totp_code: String,
    pub identifier: String,
    pub password: String,
}

impl std::fmt::Debug for TwoFactorLoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TwoFactorLoginInput")
            .field("base_url", &self.base_url)
            .field("temp_token", &"[REDACTED]")
            .field("totp_code", &"[REDACTED]")
            .field("identifier", &self.identifier)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// 个人接口密钥登录入参（`uak_...`，免受 IP/UA 漂移影响）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalApiKeyLoginInput {
    pub base_url: Option<String>,
    pub personal_api_key: String,
}

impl std::fmt::Debug for PersonalApiKeyLoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalApiKeyLoginInput")
            .field("base_url", &self.base_url)
            .field("personal_api_key", &"[REDACTED]")
            .finish()
    }
}

/// 免登 API Key 极速接入入参
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyLoginInput {
    pub base_url: Option<String>,
    pub api_key: String,
    pub group: Option<String>,
    pub label: Option<String>,
}

impl std::fmt::Debug for ApiKeyLoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiKeyLoginInput")
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .field("group", &self.group)
            .field("label", &self.label)
            .finish()
    }
}

/// 令牌列表分页响应
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongTokenListResponse {
    pub items: Vec<ZhudongToken>,
    pub total: usize,
    pub page: u32,
    pub size: u32,
}

/// 站内 API 令牌（Sub2API 原生字段 + 本地加密明文托管状态 + 兼容字段）
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongToken {
    pub id: i64,
    pub name: String,
    /// 仅当 `has_plaintext == true` 时为完整 `sk-...` 明文；远端哈希密钥且本地未保存明文时为空串 `""`
    pub key: String,
    #[serde(default)]
    pub key_prefix: String,
    pub masked_key: String,
    #[serde(default)]
    pub has_plaintext: bool,
    pub status: i32,
    #[serde(default = "default_active_status_text")]
    pub status_text: String,
    pub remain_quota: i64,
    pub used_quota: i64,
    #[serde(default)]
    pub quota_cny: f64,
    pub remain_cny: f64,
    pub used_cny: f64,
    pub unlimited_quota: bool,
    #[serde(default)]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub group_ids: Vec<i64>,
    pub group: String,
    pub expired_time: i64,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub created_time: i64,
    pub accessed_time: i64,
    pub model_limits_enabled: bool,
    pub model_limits: String,
    #[serde(default)]
    pub model_limits_list: Vec<String>,
    #[serde(default)]
    pub concurrency_limit: Option<i64>,
    #[serde(default)]
    pub rate_limit_5h: Option<f64>,
    #[serde(default)]
    pub rate_limit_1d: Option<f64>,
    #[serde(default)]
    pub rate_limit_7d: Option<f64>,
    #[serde(default)]
    pub needs_rotation: bool,
    #[serde(default)]
    pub has_sealed_secret: bool,
}

impl std::fmt::Debug for ZhudongToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZhudongToken")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("key", &"[REDACTED]")
            .field("key_prefix", &self.key_prefix)
            .field("masked_key", &self.masked_key)
            .field("has_plaintext", &self.has_plaintext)
            .field("status", &self.status)
            .field("status_text", &self.status_text)
            .field("quota_cny", &self.quota_cny)
            .field("remain_cny", &self.remain_cny)
            .field("used_cny", &self.used_cny)
            .field("unlimited_quota", &self.unlimited_quota)
            .field("group_id", &self.group_id)
            .field("group_ids", &self.group_ids)
            .field("group", &self.group)
            .field("expired_time", &self.expired_time)
            .field("expires_at", &self.expires_at)
            .field("created_time", &self.created_time)
            .field("accessed_time", &self.accessed_time)
            .field("model_limits_enabled", &self.model_limits_enabled)
            .field("model_limits", &self.model_limits)
            .field("needs_rotation", &self.needs_rotation)
            .finish()
    }
}

/// 建/轮换 Key 时的二次验证因子入参（JWT 模式下按站点安全策略提供密码或 TOTP）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sub2KeyVerificationInput {
    pub method: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub totp_code: Option<String>,
}

impl std::fmt::Debug for Sub2KeyVerificationInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sub2KeyVerificationInput")
            .field("method", &self.method)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("totp_code", &self.totp_code.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// 当前账号建/轮换 Key 所需的二次验证因子配置
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2VerificationFactors {
    pub required: bool,
    pub bypassed_by_api_key: bool,
    pub password_enabled: bool,
    pub totp_enabled: bool,
    pub passkey_enabled: bool,
    #[serde(default)]
    pub methods: Vec<String>,
}

/// 新建令牌入参（`POST /api/v1/keys`）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongCreateTokenInput {
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub group_ids: Option<Vec<i64>>,
    #[serde(default)]
    pub quota_cny: Option<f64>,
    #[serde(default)]
    pub remain_quota: Option<i64>,
    pub unlimited_quota: bool,
    #[serde(default)]
    pub expires_in_days: Option<i64>,
    #[serde(default)]
    pub expired_time: Option<i64>,
    #[serde(default)]
    pub concurrency_limit: Option<i64>,
    #[serde(default)]
    pub rate_limit_5h: Option<f64>,
    #[serde(default)]
    pub rate_limit_1d: Option<f64>,
    #[serde(default)]
    pub rate_limit_7d: Option<f64>,
    #[serde(default)]
    pub model_limits_enabled: Option<bool>,
    #[serde(default)]
    pub model_limits: Option<String>,
    #[serde(default)]
    pub model_limits_list: Option<Vec<String>>,
    #[serde(default)]
    pub verification: Option<Sub2KeyVerificationInput>,
}

impl std::fmt::Debug for ZhudongCreateTokenInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZhudongCreateTokenInput")
            .field("name", &self.name)
            .field("group", &self.group)
            .field("group_id", &self.group_id)
            .field("group_ids", &self.group_ids)
            .field("quota_cny", &self.quota_cny)
            .field("unlimited_quota", &self.unlimited_quota)
            .field("expires_in_days", &self.expires_in_days)
            .field("concurrency_limit", &self.concurrency_limit)
            .field("verification", &self.verification)
            .finish()
    }
}

/// 更新或轮换单个令牌入参（`PUT /api/v1/keys/:id`）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongUpdateTokenInput {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub group_id: Option<i64>,
    #[serde(default)]
    pub group_ids: Option<Vec<i64>>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub quota_cny: Option<f64>,
    #[serde(default)]
    pub expires_in_days: Option<i64>,
    #[serde(default)]
    pub concurrency_limit: Option<i64>,
    #[serde(default)]
    pub rate_limit_5h: Option<f64>,
    #[serde(default)]
    pub rate_limit_1d: Option<f64>,
    #[serde(default)]
    pub rate_limit_7d: Option<f64>,
    #[serde(default)]
    pub regenerate_key: Option<bool>,
    #[serde(default)]
    pub verification: Option<Sub2KeyVerificationInput>,
}

impl std::fmt::Debug for ZhudongUpdateTokenInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZhudongUpdateTokenInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("group_id", &self.group_id)
            .field("status", &self.status)
            .field("quota_cny", &self.quota_cny)
            .field("regenerate_key", &self.regenerate_key)
            .field("verification", &self.verification)
            .finish()
    }
}

/// 本地补录明文 API Key 保存结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLocalSecretResult {
    pub id: i64,
    pub masked_key: String,
    pub has_plaintext: bool,
}

/// 单 Key 模型白名单配置（`GET/PUT /api/v1/keys/:id/model-limits`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2KeyModelLimits {
    pub model_limits_enabled: bool,
    #[serde(default)]
    pub model_limits: Vec<String>,
}

// ============================================================================
// Sub2API 公共状态、峰谷倍率与渠道监控 DTO
// ============================================================================

/// DeepSeek 峰谷实时状态（来自 `GET /api/v1/public/status-meta`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PeakValleyState {
    pub timezone: String,
    pub now: String,
    pub is_workday: bool,
    pub is_peak: bool,
    pub is_valley: bool,
    pub period: String,
    pub current_ratio: f64,
    pub ratio: f64,
    pub multiplier: f64,
    pub peak_ratio: f64,
    pub valley_ratio: f64,
    pub label: String,
    pub next_transition_hint: String,
    pub next_change: String,
    pub next_transition_at: String,
}

/// 公开分组元数据（来自 `GET /api/v1/public/status-meta.groups_meta[]`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2GroupMetaItem {
    pub group_id: i64,
    pub name: String,
    pub group_name: String,
    pub description: String,
    pub platform: String,
    pub rate_multiplier: f64,
    /// `per_call` 分组（如 GPT生图、诛冬重型科研）线上缺省不返回，必须为 `Option<f64>`
    #[serde(default)]
    pub effective_multiplier: Option<f64>,
    pub subscription_type: String,
    #[serde(default)]
    pub is_subscription: bool,
    pub billing_type: String,
    pub billing_label: String,
    pub ratio_label: String,
    /// 仅 `peak_valley` 分组存在
    #[serde(default)]
    pub is_valley: Option<bool>,
    #[serde(default)]
    pub is_peak: Option<bool>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub cache_applicable: bool,
    pub online_accounts: i64,
    pub total_accounts: i64,
    pub online_channels: i64,
    pub total_channels: i64,
    #[serde(default)]
    pub configured_models: Vec<String>,
    pub vendor_cluster: String,
    pub vendor: String,
    pub sort_order: i64,
}

/// `GET /api/v1/public/status-meta` 完整结果
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2StatusMeta {
    pub peak_valley_state: Option<Sub2PeakValleyState>,
    #[serde(default)]
    pub groups_meta: Vec<Sub2GroupMetaItem>,
    pub updated_at: Option<String>,
}

/// 渠道监控延迟统计（TTFT / Duration）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2MonitorLatency {
    pub sample_count: i64,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub p95_ms: f64,
    pub avg_ms: f64,
}

/// 渠道监控指标（吞吐隐藏时 `request_count`/`rpm`/`tpm` 为 0，需看 `has_traffic` 与 `*_rate`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2MonitorMetrics {
    pub success_requests: i64,
    pub error_requests: i64,
    pub request_count: i64,
    pub has_traffic: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cache_read_tokens: i64,
    pub token_count: i64,
    pub rpm: f64,
    pub tpm: f64,
    pub error_rate: f64,
    pub success_rate: f64,
    pub cache_rate: f64,
    pub ttft: Option<Sub2MonitorLatency>,
    pub duration: Option<Sub2MonitorLatency>,
}

/// 渠道监控健康度（分数 0..100）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2MonitorHealth {
    pub overall: String,
    pub error_rate: String,
    pub ttft: String,
    pub cache: String,
    pub score: f64,
    pub error_rate_score: f64,
    pub ttft_score: f64,
    pub cache_score: f64,
    pub minimum_sample: i64,
}

/// 渠道监控时间桶趋势点
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2MonitorTrendPoint {
    pub bucket_start: String,
    pub metrics: Option<Sub2MonitorMetrics>,
    pub health: Option<Sub2MonitorHealth>,
}

/// 渠道监控快照（来自 `GET /api/v1/public/channel-monitor-v2/snapshot`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2ChannelMonitorSnapshot {
    pub enabled: bool,
    pub refresh_interval_seconds: i64,
    pub computed_at: Option<String>,
    pub data_through: Option<String>,
    pub aggregation_lag_seconds: Option<i64>,
    pub metrics: Option<Sub2MonitorMetrics>,
    pub health: Option<Sub2MonitorHealth>,
    #[serde(default)]
    pub trend: Vec<Sub2MonitorTrendPoint>,
    #[serde(default)]
    pub platforms: Vec<String>,
}

// ============================================================================
// Sub2API 分组、模型广场、并发卡、套餐、订阅与支付 DTO
// ============================================================================

/// 当前用户可用分组（来自 `GET /api/v1/groups/available` + `/groups/rates`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2AvailableGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub platform: String,
    pub rate_multiplier: f64,
    pub user_rate_multiplier: Option<f64>,
    pub subscription_type: String,
    pub daily_limit_cny: Option<f64>,
    pub weekly_limit_cny: Option<f64>,
    pub monthly_limit_cny: Option<f64>,
    pub is_exclusive: bool,
    pub status: String,
}

/// 模型单价（1:1 人民币元 / 1M tokens）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2ModelPricing {
    pub input_price: f64,
    pub output_price: f64,
    #[serde(default)]
    pub cache_read_price: Option<f64>,
    #[serde(default)]
    pub cache_creation_price: Option<f64>,
}

/// 模型广场单项模型
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2ModelPlazaModel {
    pub name: String,
    pub platform: String,
    pub pricing: Option<Sub2ModelPricing>,
    pub official_pricing: Option<Sub2ModelPricing>,
    pub long_context_basis: Option<String>,
    pub time_pricing: bool,
    pub context_window: Option<i64>,
    pub max_output_tokens: Option<i64>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub output_modalities: Vec<String>,
    pub reasoning: bool,
    pub tool_call: bool,
    pub family: String,
    pub billing_type: String,
}

/// 模型广场分组
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2ModelPlazaGroup {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub platform: String,
    pub subscription_type: String,
    pub rate_multiplier: f64,
    pub user_rate_multiplier: Option<f64>,
    pub peak_rate_enabled: bool,
    pub peak_start: Option<String>,
    pub peak_end: Option<String>,
    pub peak_rate_multiplier: Option<f64>,
    pub is_exclusive: bool,
    #[serde(default)]
    pub models: Vec<Sub2ModelPlazaModel>,
}

/// 模型广场完整响应（来自 `GET /api/v1/model-plaza`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2ModelPlazaResponse {
    pub description: String,
    #[serde(default)]
    pub groups: Vec<Sub2ModelPlazaGroup>,
}

/// 单张 24h 并发卡记录
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2BoostItem {
    pub id: i64,
    pub user_id: i64,
    pub amount: i64,
    pub starts_at: Option<String>,
    pub expires_at: Option<String>,
    pub status: String,
    pub source_ref: String,
    pub created_at: Option<String>,
}

/// 双通道并发总览（来自 `GET /api/v1/zhudong/boosts`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2BoostSummary {
    pub base_concurrency: i64,
    pub subscription_concurrency: Option<i64>,
    pub boost_delta: i64,
    pub effective_concurrency: i64,
    pub effective_subscription_concurrency: Option<i64>,
    #[serde(default)]
    pub boosts: Vec<Sub2BoostItem>,
}

/// 在售订阅套餐或 24h 并发卡项（来自 `GET /api/v1/zhudong/plans`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PlanItem {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub price: f64,
    pub original_price: Option<f64>,
    pub group_id: Option<i64>,
    pub group_name: String,
    pub validity_days: i64,
    pub validity_hours: Option<i64>,
    pub is_boost: bool,
    pub boost_amount: Option<i64>,
    pub daily_limit_cny: Option<f64>,
    pub weekly_limit_cny: Option<f64>,
    pub monthly_limit_cny: Option<f64>,
    pub concurrency: Option<i64>,
    pub balance_pay_enabled: bool,
    pub status: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 订阅周期（日/周/月）额度进度
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2SubscriptionWindowProgress {
    pub used_cny: f64,
    pub limit_cny: Option<f64>,
    pub remaining_cny: Option<f64>,
    pub percent: f64,
    pub resets_at: Option<String>,
}

/// 单条有效订阅记录
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2SubscriptionItem {
    pub id: i64,
    pub group_id: i64,
    pub group_name: String,
    pub plan_name: String,
    pub status: String,
    pub starts_at: Option<String>,
    pub expires_at: Option<String>,
    pub days_remaining: Option<i64>,
    pub concurrency: Option<i64>,
    pub daily: Option<Sub2SubscriptionWindowProgress>,
    pub weekly: Option<Sub2SubscriptionWindowProgress>,
    pub monthly: Option<Sub2SubscriptionWindowProgress>,
}

/// 订阅总览（聚合 `/api/v1/subscriptions/active` + `/progress` + `/summary`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2SubscriptionOverview {
    pub active_count: usize,
    #[serde(default)]
    pub items: Vec<Sub2SubscriptionItem>,
}

/// 余额直购套餐/并发卡结果（`POST /api/v1/zhudong/subscriptions/balance-pay`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2BalancePurchaseResult {
    pub order_id: i64,
    pub out_trade_no: String,
    pub plan_id: i64,
    pub group_id: Option<i64>,
    pub plan_name: String,
    pub price: f64,
    pub new_balance: f64,
    pub is_boost: bool,
    pub expires_at: Option<String>,
}

/// 在线支付渠道项
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PaymentMethod {
    #[serde(rename = "type")]
    pub payment_type: String,
    pub name: String,
    pub enabled: bool,
    pub fee_rate: f64,
    pub min_amount: Option<f64>,
    pub max_amount: Option<f64>,
}

/// 支付配置（来自 `GET /api/v1/payment/config`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PaymentConfig {
    pub enabled: bool,
    pub currency: String,
    pub min_amount: f64,
    pub max_amount: f64,
    #[serde(default)]
    pub preset_amounts: Vec<f64>,
    #[serde(default)]
    pub methods: Vec<Sub2PaymentMethod>,
    pub balance_pay_enabled: bool,
}

/// 创建在线支付订单入参（`POST /api/v1/payment/orders`）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sub2CreatePaymentOrderInput {
    pub order_type: String,
    #[serde(default)]
    pub amount: Option<f64>,
    #[serde(default)]
    pub plan_id: Option<i64>,
    pub payment_type: String,
    #[serde(default)]
    pub is_mobile: Option<bool>,
}

/// 在线支付订单结果
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2PaymentOrderResult {
    pub order_id: i64,
    pub amount: f64,
    pub pay_amount: f64,
    pub fee_rate: f64,
    pub status: String,
    pub result_type: String,
    pub payment_type: String,
    pub out_trade_no: String,
    pub pay_url: Option<String>,
    pub qr_code: Option<String>,
    pub currency: String,
    pub expires_at: Option<String>,
}

/// 兑换码核销结果（`POST /api/v1/redeem`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongTopupResult {
    pub success: bool,
    pub quota_added: i64,
    pub amount_cny: f64,
    #[serde(default)]
    pub new_balance: Option<f64>,
    #[serde(default)]
    pub redeem_type: String,
    pub message: String,
}

/// 兑换历史单项（`GET /api/v1/redeem/history`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2RedeemHistoryItem {
    pub id: i64,
    pub code: String,
    pub redeem_type: String,
    pub value: f64,
    pub used_at: Option<String>,
    pub notes: String,
}

/// 兑换历史分页列表
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2RedeemHistoryPage {
    #[serde(default)]
    pub items: Vec<Sub2RedeemHistoryItem>,
    pub total: usize,
    pub page: u32,
    pub page_size: u32,
}

// ============================================================================
// 用量中心与日志 DTO（原生 1:1 人民币元）
// ============================================================================

/// 聚合用量统计（来自 `/api/v1/usage/dashboard/snapshot-v2`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2UsageStats {
    pub total_requests: i64,
    pub total_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub total_cost_cny: f64,
    pub actual_cost_cny: f64,
    pub avg_duration_ms: f64,
}

/// 用量趋势单点
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2UsageTrendPoint {
    pub date: String,
    pub requests: i64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cost_cny: f64,
    pub actual_cost_cny: f64,
}

/// 按模型聚合用量项
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2UsageModelStat {
    pub model: String,
    pub requests: i64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cost_cny: f64,
    pub actual_cost_cny: f64,
}

/// 用量中心聚合快照（`GET /api/v1/usage/dashboard/snapshot-v2`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2UsageSnapshot {
    pub stats: Sub2UsageStats,
    #[serde(default)]
    pub trend: Vec<Sub2UsageTrendPoint>,
    #[serde(default)]
    pub models: Vec<Sub2UsageModelStat>,
    pub start_date: String,
    pub end_date: String,
    pub timezone: String,
}

/// 站内调用日志查询入参（支持 `GET /api/v1/usage` 与旧字段平滑兼容）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLogsQuery {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub model_name: Option<String>,
    pub token_name: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<i64>,
    #[serde(default)]
    pub group_id: Option<i64>,
    pub start_timestamp: Option<i64>,
    pub end_timestamp: Option<i64>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub billing_type: Option<String>,
}

/// 站内调用日志分页结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLogsPage {
    pub items: Vec<ZhudongLogItem>,
    pub total: usize,
    pub page: u32,
    pub page_size: u32,
    pub summary: ZhudongLogsSummary,
}

/// 日志汇总（优先反映所选时间区间的全量汇总，必要时回退为当前页统计）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLogsSummary {
    pub total_cny: f64,
    pub total_prompt_tokens: i64,
    pub total_completion_tokens: i64,
    pub total_requests: usize,
    #[serde(default)]
    pub period_cny: Option<f64>,
    #[serde(default)]
    pub period_tokens: Option<i64>,
    #[serde(default)]
    pub is_period_aggregate: bool,
}

/// 单条站内账单日志（原生 1:1 人民币元；订阅套餐调用 `billing_type == "subscription"` 时 `cost_cny == 0.0`，折算参考值保留在 `actual_cost_cny`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLogItem {
    pub id: i64,
    pub created_at: i64,
    pub log_type: i32,
    pub model_name: String,
    pub token_name: String,
    pub group: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub quota: i64,
    pub cost_cny: f64,
    pub use_time: i64,
    pub is_stream: bool,
    pub content: String,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_creation_tokens: i64,
    #[serde(default)]
    pub total_input_tokens: i64,
    /// 单次调用提示词缓存命中率（0.0–1.0）；非文本调用或无可缓存输入时为 None
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
    #[serde(default)]
    pub actual_cost_cny: f64,
    #[serde(default)]
    pub total_cost_cny: f64,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub first_token_ms: Option<i64>,
    #[serde(default)]
    pub billing_type: String,
    #[serde(default)]
    pub billing_mode: String,
    #[serde(default)]
    pub subscription_id: Option<i64>,
    #[serde(default)]
    pub api_key_id: Option<i64>,
    #[serde(default)]
    pub group_id: Option<i64>,
}

/// 定价与分组快照
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongPricingSnapshot {
    /// `"live"`、`"public_meta"` 或 `"fallback"`
    pub source: String,
    pub groups: Vec<ZhudongGroupInfo>,
    pub models: Vec<ZhudongModelInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_valley_state: Option<Sub2PeakValleyState>,
}

/// 商业分组信息
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongGroupInfo {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    pub ratio: f64,
    #[serde(default)]
    pub user_rate_multiplier: Option<f64>,
    #[serde(default)]
    pub effective_multiplier: Option<f64>,
    pub ratio_label: String,
    #[serde(default)]
    pub billing_label: String,
    #[serde(default)]
    pub billing_type: String,
    #[serde(default)]
    pub subscription_type: String,
    #[serde(default)]
    pub is_subscription: bool,
    #[serde(default)]
    pub platform: String,
    pub description: String,
    pub highlight: bool,
    pub usable: bool,
    #[serde(default)]
    pub is_exclusive: bool,
    #[serde(default)]
    pub peak_rate_enabled: bool,
    #[serde(default)]
    pub peak_start: Option<String>,
    #[serde(default)]
    pub peak_end: Option<String>,
    #[serde(default)]
    pub peak_rate_multiplier: Option<f64>,
    #[serde(default)]
    pub valley_rate_multiplier: Option<f64>,
    #[serde(default)]
    pub is_valley: Option<bool>,
    #[serde(default)]
    pub is_peak: Option<bool>,
    #[serde(default)]
    pub online_channels: Option<i64>,
    #[serde(default)]
    pub total_channels: Option<i64>,
}

/// 模型定价信息（1:1 人民币元 / 1M tokens 或按次人民币元）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongModelInfo {
    pub id: String,
    pub vendor: String,
    pub protocol: String,
    pub groups: Vec<String>,
    /// `"token" | "per_call" | "group"`
    pub billing_type: String,
    pub input_price_cny: f64,
    pub output_price_cny: f64,
    pub model_ratio: f64,
    pub completion_ratio: f64,
    pub tag: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cache_read_price_cny: Option<f64>,
    #[serde(default)]
    pub long_context_basis: Option<String>,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub max_output_tokens: Option<i64>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub output_modalities: Vec<String>,
    /// `"chat" | "image" | "tool" | "audio" | "video" | "embedding" | "rerank"`
    #[serde(default = "default_model_category")]
    pub model_category: String,
    #[serde(default = "default_true_bool")]
    pub is_chat_model: bool,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub tool_call: bool,
    #[serde(default)]
    pub family: String,
}

/// `sk-` 自查询可见分组信息（来自 `GET /v1/account/groups` 或 `/v1/account/key.groups`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2AccountGroupInfo {
    pub id: i64,
    pub name: String,
    pub platform: String,
    pub rate_multiplier: f64,
    pub subscription_type: String,
    pub description: String,
}

/// `sk-` 自查询密钥详情（来自 `GET /v1/account/key`）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub2AccountKeyInfo {
    pub id: i64,
    pub name: String,
    pub key_prefix: String,
    pub status: String,
    pub is_usable: bool,
    pub unusable_cause: Option<String>,
    pub expires_at: Option<String>,
    pub days_until_expiry: Option<i64>,
    pub quota_limited: bool,
    pub quota_limit_cny: f64,
    pub quota_used_cny: f64,
    pub quota_remaining_cny: f64,
    pub concurrency_limit: Option<i64>,
    pub route_mode: Option<String>,
    #[serde(default)]
    pub groups: Vec<Sub2AccountGroupInfo>,
}

/// API Key 实时探测与额度结果（优先 `/v1/account/*`，兜底 `/v1/models` + `/api/usage/token`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongKeyBilling {
    pub valid: bool,
    pub hard_limit_usd: f64,
    pub used_usd: f64,
    pub remaining_usd: f64,
    pub models: Vec<String>,
    pub latency_ms: u64,
    pub message: String,
    #[serde(default)]
    pub network_error: bool,
    #[serde(default)]
    pub billing_available: bool,
    #[serde(default)]
    pub http_status: Option<u16>,
    #[serde(default)]
    pub error_kind: Option<String>,
    #[serde(default)]
    pub error_reason: Option<String>,
    #[serde(default)]
    pub retry_after_seconds: Option<u64>,
    #[serde(default)]
    pub account_key: Option<Sub2AccountKeyInfo>,
    #[serde(default)]
    pub account_balance_cny: Option<f64>,
    #[serde(default)]
    pub unlimited_quota: bool,
}

// ============================================================================
// CC Switch 应用桥接、桌面端启动器与安装包 DTO（保持与 bridge.rs / app_launcher.rs 100% 兼容）
// ============================================================================

/// 单个 AI 应用的诛冬同步状态
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongAppSyncStatus {
    pub app: String,
    pub additive: bool,
    pub supports_local_proxy: bool,
    pub has_zhudong_provider: bool,
    pub is_active: bool,
    pub active_provider_id: Option<String>,
    pub active_provider_name: Option<String>,
    pub is_official_active: bool,
    pub zhudong_providers: Vec<ZhudongBridgedProvider>,
    #[serde(default)]
    pub has_legacy_domain: bool,
}

/// 某个应用下由诛冬桥接的供应商条目
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongBridgedProvider {
    pub id: String,
    pub name: String,
    pub group: String,
    pub is_active: bool,
    pub in_live_config: bool,
    pub api_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub uses_legacy_domain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// 历史旧域名供应商迁移结果报告
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLegacyMigrationReport {
    pub migrated_count: usize,
    pub failed_count: usize,
    pub migrated_apps: Vec<String>,
    pub errors: Vec<String>,
}

/// 向目标 AI 应用一键注入/更新诛冬供应商入参
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongInjectRequest {
    pub app: String,
    pub token_id: Option<i64>,
    pub api_key: String,
    #[serde(default)]
    pub key_prefix: Option<String>,
    pub token_name: String,
    pub group: String,
    pub model: Option<String>,
    pub haiku_model: Option<String>,
    pub sonnet_model: Option<String>,
    pub opus_model: Option<String>,
    pub api_format: Option<String>,
    pub activate: bool,
    pub enable_proxy_route: Option<bool>,
    pub extra_models: Option<Vec<String>>,
}

impl std::fmt::Debug for ZhudongInjectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZhudongInjectRequest")
            .field("app", &self.app)
            .field("token_id", &self.token_id)
            .field("api_key", &"[REDACTED]")
            .field("key_prefix", &self.key_prefix)
            .field("token_name", &self.token_name)
            .field("group", &self.group)
            .field("model", &self.model)
            .field("haiku_model", &self.haiku_model)
            .field("sonnet_model", &self.sonnet_model)
            .field("opus_model", &self.opus_model)
            .field("api_format", &self.api_format)
            .field("activate", &self.activate)
            .field("enable_proxy_route", &self.enable_proxy_route)
            .field("extra_models", &self.extra_models)
            .finish()
    }
}

/// 注入/切换结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongInjectResult {
    pub app: String,
    pub provider_id: String,
    pub provider_name: String,
    pub activated: bool,
    pub proxy_routed: bool,
    pub config_summary: String,
}

/// 重启并打开指定 AI 客户端的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongAppLaunchResult {
    pub app: String,
    pub mode: String, // "desktop" | "terminal"
    pub restarted: bool,
    pub target_path: Option<String>,
    pub message: String,
}

/// 下载并启动官方交互式安装包向导的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongInstallerResult {
    pub app: String,
    pub version: Option<String>,
    pub installer_path: String,
    pub launched: bool,
    pub message: String,
}

/// 安装包下载与启动向导的实时进度事件负载
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongInstallerProgressPayload {
    pub app: String,
    pub stage: String, // "resolving" | "downloading" | "verifying" | "launching" | "done" | "error"
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
}

/// 本机常见官方桌面客户端安装检测状态（只读检测，不中断运行中进程）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongDesktopClientsStatus {
    pub workbuddy: bool,
    pub dsh: bool,
    pub dsh_desktop: bool,
    pub codex: bool,
    pub kimi: bool,
    pub opencode: bool,
    pub claude_desktop: bool,
}

// ============================================================================
// 通用规范化与换算工具函数
// ============================================================================

fn is_disallowed_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        // 0.0.0.0/8 ("this network")
        || a == 0
        // 100.64.0.0/10 (CGNAT / RFC 6598)
        || (a == 100 && (64..=127).contains(&b))
        // 198.18.0.0/15 (benchmarking)
        || (a == 198 && (b == 18 || b == 19))
        // 240.0.0.0/4 (reserved)
        || a >= 240
}

fn is_disallowed_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    let seg = ip.segments();
    // Unique local (fc00::/7), link-local unicast (fe80::/10), deprecated site-local (fec0::/10)
    if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 || (seg[0] & 0xffc0) == 0xfec0 {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(v4);
    }
    // IPv4-compatible (::a.b.c.d) or NAT64 (64:ff9b::/96)
    if seg[..6] == [0, 0, 0, 0, 0, 0]
        || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0])
    {
        let embedded = std::net::Ipv4Addr::from((u32::from(seg[6]) << 16) | u32::from(seg[7]));
        return is_disallowed_ipv4(embedded);
    }
    false
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        std::net::IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

/// 判断主机名是否属于已退役的诛冬历史域名（去空白、去末尾 `.`、忽略大小写）
pub fn is_legacy_zhudong_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    LEGACY_ZHUDONG_HOSTS
        .iter()
        .any(|legacy| *legacy == normalized)
}

/// 判断主机名是否属于已知诛冬官方站点（现役 `zdai.xyz` 或历史旧域名）
pub fn is_known_zhudong_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    normalized == "zdai.xyz" || is_legacy_zhudong_host(&normalized)
}

/// 将历史诛冬站点根地址规范迁移至现役 `DEFAULT_BASE_URL`；非历史根地址仅去除首尾空白与末尾斜杠。
pub fn canonicalize_zhudong_base_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        if parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.port().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && matches!(parsed.path(), "" | "/" | "/v1" | "/v1/")
            && parsed.host_str().is_some_and(is_legacy_zhudong_host)
        {
            return DEFAULT_BASE_URL.to_string();
        }
    }
    trimmed.trim_end_matches('/').to_string()
}

/// 规范化站点根地址：去除末尾斜杠与 `/v1`，自动将历史诛冬域名规范为现役域名，
/// 严格要求 `https://` 且禁止内网/回环/凭据/查询参数。
pub fn normalize_base_url(raw: Option<&str>) -> Result<String, String> {
    let trimmed = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BASE_URL);
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("无效的站点地址: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("站点地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("站点地址禁止包含用户名或密码".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("站点地址禁止包含查询参数或锚点片段".to_string());
    }
    match parsed.host() {
        Some(url::Host::Domain(domain)) => {
            let host = domain.trim_end_matches('.').to_ascii_lowercase();
            if host.is_empty()
                || host == "localhost"
                || host.ends_with(".localhost")
                || host.ends_with(".local")
                || host.ends_with(".internal")
            {
                return Err("站点地址禁止指向本地或内网主机".to_string());
            }
            let unwrapped = host
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(host.as_str());
            if unwrapped
                .parse::<std::net::IpAddr>()
                .is_ok_and(is_disallowed_ip)
            {
                return Err("站点地址禁止指向回环、内网或保留 IP 地址".to_string());
            }
        }
        Some(url::Host::Ipv4(v4)) => {
            if is_disallowed_ipv4(v4) {
                return Err("站点地址禁止指向回环、内网或保留 IP 地址".to_string());
            }
        }
        Some(url::Host::Ipv6(v6)) => {
            if is_disallowed_ipv6(v6) {
                return Err("站点地址禁止指向回环、内网或保留 IP 地址".to_string());
            }
        }
        None => {
            return Err("站点地址必须包含有效域名".to_string());
        }
    }
    let mut normalized = parsed.as_str().trim_end_matches('/').to_string();
    if let Some(stripped) = normalized.strip_suffix("/v1") {
        normalized = stripped.trim_end_matches('/').to_string();
    }
    Ok(canonicalize_zhudong_base_url(&normalized))
}

/// 校验站内相对路径（防止开放重定向与跨源跳转）。
#[cfg(test)]
pub fn validate_same_origin_path(base_url: &str, path: Option<&str>) -> Result<url::Url, String> {
    let normalized_base = normalize_base_url(Some(base_url))?;
    let base = url::Url::parse(&normalized_base).map_err(|e| format!("无效的站点地址: {e}"))?;
    let raw_path = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LOGIN_PATH);

    if !raw_path.starts_with('/')
        || raw_path.starts_with("//")
        || raw_path.contains('\\')
        || raw_path.contains("..")
        || raw_path.chars().any(char::is_control)
    {
        return Err(format!(
            "仅允许同源相对路径（如 {DEFAULT_LOGIN_PATH}），收到: {raw_path}"
        ));
    }

    let target = base
        .join(raw_path)
        .map_err(|e| format!("构造站内地址失败: {e}"))?;

    if target.scheme() != base.scheme()
        || target.host_str() != base.host_str()
        || target.port_or_known_default() != base.port_or_known_default()
    {
        return Err("目标页面必须与站点保持同源".to_string());
    }

    Ok(target)
}

/// 判断是否为 Sub2API 个人接口密钥（`uak_` 前缀）
pub fn is_personal_api_key(raw: &str) -> bool {
    raw.trim().starts_with("uak_")
}

/// 确保推理 API Key 始终带 `sk-` 前缀。
pub fn normalize_api_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("sk-") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("SK-") {
        format!("sk-{rest}")
    } else {
        format!("sk-{trimmed}")
    }
}

/// 判断密钥是否处于服务端脱敏打码状态（如 `sk-abcd**********gjTb` 或 `sk-abcd••••gjTb`）。
///
/// 真实 API 密钥绝不会包含 `*` 或 `•`，因此一旦检测到掩码字符即禁止直接写入客户端配置或剪贴板。
pub fn is_masked_api_key(key: &str) -> bool {
    let trimmed = key.trim();
    !trimmed.is_empty() && (trimmed.contains('*') || trimmed.contains('•'))
}

/// 从服务端返回的 `key_prefix`（可能是纯前缀如 `sk-9f2a1`，也可能带脱敏尾缀如 `sk-9f2a1****` /
/// `sk-9f2a1...` / `sk-9f2a1…` / `sk-9f2a1••••`）中提取字面前缀。
///
/// 与前端 `MyAiAppsView.tsx` 手动补录校验的切分口径保持 100% 一致。
pub fn extract_literal_key_prefix(server_prefix: &str) -> &str {
    let trimmed = server_prefix.trim();
    let mut cut = trimmed.len();
    if let Some(idx) = trimmed.find(['*', '•', '…']) {
        cut = cut.min(idx);
    }
    if let Some(idx) = trimmed.find("...") {
        cut = cut.min(idx);
    }
    trimmed[..cut].trim()
}

/// 校验本地缓存的明文推理 API Key 是否与服务端最新 `key_prefix` 匹配。
///
/// 规则（与 Sub2API `APIKeyPrefixFromPlaintext` 及前端 `MyAiAppsView.tsx` 补录校验保持一致）：
/// 1. 本地明文为空、仅空白或包含脱敏掩码（`*` / `•` / `…` / `...`）时，返回 `false`。
/// 2. 服务端 `server_prefix` 为空、仅空白或去掉脱敏尾缀后为空时，视为无前缀可比对，返回 `true`（绝不误拒合法密钥）。
/// 3. 服务端字面前缀仅为泛前缀 `sk-`（不区分 `SK-`，不含任何区分字符）时，返回 `true`（与前端 `literalPrefix.length > 3` 口径一致）。
/// 4. 其余非空字面前缀（如 Sub2API 标准 8 位 `sk-9f2a1` 或自定义前缀）：
///    - `sk-` / `SK-` 开头：要求本地明文（原样去空白或经 `normalize_api_key` 补齐 `sk-` 后）精确以该字面前缀开头（主体区分大小写）；
///    - 非 `sk-` 自定义前缀：要求本地明文（原样去空白）精确以该字面前缀开头。
pub fn local_plaintext_matches_server_prefix(plain: &str, server_prefix: &str) -> bool {
    let trimmed_plain = plain.trim();
    if trimmed_plain.is_empty()
        || is_masked_api_key(trimmed_plain)
        || trimmed_plain.contains("...")
        || trimmed_plain.contains('…')
    {
        return false;
    }

    let literal_prefix = extract_literal_key_prefix(server_prefix);
    if literal_prefix.is_empty() || literal_prefix.eq_ignore_ascii_case("sk-") {
        return true;
    }

    if literal_prefix.starts_with("sk-") {
        let normalized_plain = normalize_api_key(trimmed_plain);
        return trimmed_plain.starts_with(literal_prefix)
            || normalized_plain.starts_with(literal_prefix);
    }

    if let Some(rest) = literal_prefix.strip_prefix("SK-") {
        let normalized_plain = normalize_api_key(trimmed_plain);
        let lower_prefix = format!("sk-{rest}");
        return trimmed_plain.starts_with(literal_prefix)
            || normalized_plain.starts_with(&lower_prefix);
    }

    trimmed_plain.starts_with(literal_prefix)
}

/// 构造「本地缓存明文因跨端轮换而过期」的结构化中文错误提示（绝不包含任何明文密钥）。
pub fn format_local_secret_stale_error(server_prefix: &str) -> String {
    let display_prefix = extract_literal_key_prefix(server_prefix);
    if display_prefix.is_empty() || display_prefix.eq_ignore_ascii_case("sk-") {
        "[LOCAL_KEY_SECRET_STALE] 检测到该密钥可能已在其他设备重新生成或轮换，本地缓存的明文密钥已失效，已阻止写入客户端配置。请先刷新密钥列表，点击「补录本地明文」更新最新密钥，或在本应用内「轮换生成新密钥」".to_string()
    } else {
        format!(
            "[LOCAL_KEY_SECRET_STALE] 检测到该密钥已在其他设备重新生成或轮换，本地缓存的明文与服务端最新前缀（{display_prefix}****）不一致，已阻止写入客户端配置。请先刷新密钥列表，点击「补录本地明文」更新最新密钥，或在本应用内「轮换生成新密钥」"
        )
    }
}

/// 脱敏展示密钥（用于 UI 展示与安全日志，绝不泄漏完整凭据）。
pub fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        let prefix: String = chars.iter().take(3).collect();
        return format!("{prefix}****");
    }
    let head: String = chars.iter().take(7).collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

/// 保留 4 位小数的人民币元金额舍入（仅用于 1:1 原生 CNY 数值规范化，不做任何 500,000 缩放）。
pub fn round_cny(amount: f64) -> f64 {
    if !amount.is_finite() {
        return 0.0;
    }
    (amount * 10_000.0).round() / 10_000.0
}

/// 兼容层旧配额转人民币元（**仅用于**兼容层 `/api/*` 与 `/api/usage/token` 兜底，默认 500,000 = ¥1.00）。
pub fn quota_to_cny(quota: i64, quota_per_unit: i64) -> f64 {
    let unit = if quota_per_unit > 0 {
        quota_per_unit
    } else {
        DEFAULT_QUOTA_PER_UNIT
    };
    let raw = quota as f64 / unit as f64;
    round_cny(raw)
}

/// 生成满足所有应用校验器（含 Dsh `[a-z0-9-]`、MCode、Copilot <= 64 字符）的确定性供应商 ID。
///
/// - 站内令牌：`zhudong-tok-{id}`
/// - 极速接入密钥：`zhudong-quick-{app_slug}`
pub fn deterministic_provider_id(app_id: &str, token_id: Option<i64>) -> String {
    if let Some(id) = token_id.filter(|&id| id > 0) {
        return format!("zhudong-tok-{id}");
    }
    let slug = sanitize_slug(app_id);
    let slug = if slug.is_empty() {
        "app"
    } else {
        slug.as_str()
    };
    let mut id = format!("zhudong-quick-{slug}");
    if id.len() > 64 {
        id.truncate(64);
        id = id.trim_end_matches('-').to_string();
    }
    id
}

/// 将任意字符串转为严格 `[a-z0-9-]` 无连续连字符的 slug。
pub fn sanitize_slug(input: &str) -> String {
    input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| part.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("-")
}

// ============================================================================
// 内置权威兜底目录（与 zdai.xyz Sub2API v2.4.63-zhudong 线上 status-meta 同步）
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn mk_group(
    id: Option<i64>,
    name: &str,
    ratio: f64,
    ratio_label: &str,
    billing_type: &str,
    subscription_type: &str,
    platform: &str,
    description: &str,
    highlight: bool,
) -> ZhudongGroupInfo {
    let is_subscription = billing_type.eq_ignore_ascii_case("subscription")
        || subscription_type.eq_ignore_ascii_case("subscription");
    let effective_billing_type = if is_subscription {
        "subscription"
    } else {
        billing_type
    };
    let effective_ratio = if is_subscription { 0.0 } else { ratio };
    let billing_label = if is_subscription {
        "套餐不限量".to_string()
    } else if effective_billing_type == "per_call" {
        ratio_label.to_string()
    } else {
        String::new()
    };
    ZhudongGroupInfo {
        id,
        name: name.into(),
        ratio: effective_ratio,
        user_rate_multiplier: None,
        effective_multiplier: if is_subscription || effective_billing_type == "per_call" {
            None
        } else {
            Some(effective_ratio)
        },
        ratio_label: ratio_label.into(),
        billing_label,
        billing_type: effective_billing_type.into(),
        subscription_type: if is_subscription {
            "subscription".into()
        } else {
            subscription_type.into()
        },
        is_subscription,
        platform: platform.into(),
        description: description.into(),
        highlight,
        usable: true,
        is_exclusive: false,
        peak_rate_enabled: effective_billing_type == "peak_valley",
        // 绝不伪造硬编码峰谷时段，由实时 status-meta / model-plaza 动态提供
        peak_start: None,
        peak_end: None,
        peak_rate_multiplier: (effective_billing_type == "peak_valley").then_some(0.70),
        valley_rate_multiplier: (effective_billing_type == "peak_valley").then_some(0.35),
        is_valley: None,
        is_peak: None,
        online_channels: None,
        total_channels: None,
    }
}

/// 诛冬分组兜底列表（与 Sub2API `zdai.xyz` 线上 `groups_meta` + 订阅卡分组保持一致）
pub fn fallback_groups() -> Vec<ZhudongGroupInfo> {
    vec![
        mk_group(
            Some(7),
            "Claude Code官方纯血max-可外接",
            1.38,
            "1.38x",
            "token",
            "standard",
            "anthropic",
            "官方满血号池，支持1M上下文，95%缓存，微注防封提示词，可外接",
            true,
        ),
        mk_group(
            Some(6),
            "Claude Kiro 正价满智商",
            0.32,
            "0.32x",
            "token",
            "standard",
            "anthropic",
            "KIRO官号号池，智商在线。满血缓存85%左右",
            false,
        ),
        mk_group(
            Some(16),
            "Claude Kiro 科研",
            0.66,
            "0.66x",
            "token",
            "standard",
            "anthropic",
            "KIRO官号号池，智商在线 科研",
            false,
        ),
        mk_group(
            Some(4),
            "GPT Ultra Fast",
            0.22,
            "0.22x",
            "token",
            "standard",
            "openai",
            "原生不降智，禁止蒸馏，缓存95；默认Ultra Fast（免费）",
            true,
        ),
        mk_group(
            Some(3),
            "ChatGPT【企业】pro",
            0.20,
            "0.20x",
            "token",
            "standard",
            "openai",
            "ChatGPT 企业线路，全模型不降智",
            false,
        ),
        mk_group(
            Some(5),
            "ChatGPTpro",
            0.16,
            "0.16x",
            "token",
            "standard",
            "openai",
            "高性价比 ChatGPT Pro 线路，全模型不降智",
            false,
        ),
        mk_group(
            Some(11),
            "GPT生图",
            1.0,
            "单张 ¥0.05-0.07",
            "per_call",
            "standard",
            "openai",
            "单张0.05-0.07元，支持 gpt-image-2 / 2.5 / 2.6 系列",
            false,
        ),
        mk_group(
            Some(2),
            "deepseek",
            0.12,
            "0.12x",
            "token",
            "standard",
            "deepseek",
            "支持 DeepSeek 模型，等同于官 Key，日常95+缓存",
            true,
        ),
        mk_group(
            Some(14),
            "deepseek科研",
            0.18,
            "0.18x",
            "token",
            "standard",
            "deepseek",
            "激活词：猪猪侠，自带科研功能",
            false,
        ),
        mk_group(
            Some(12),
            "deepseek官key",
            0.70,
            "0.70x 高峰 / 0.35x 低谷",
            "peak_valley",
            "standard",
            "deepseek",
            "官方原生key，低谷0.35倍率 高峰0.7倍率 自动调换倍率",
            false,
        ),
        mk_group(
            Some(17),
            "无审查国模",
            1.0,
            "1.00x",
            "token",
            "standard",
            "openai",
            "FP8 无审查模型，禁渗透 ds/glm/qwen/kimi 模型单独定价，请看模型广场",
            false,
        ),
        mk_group(
            Some(13),
            "MiniMax科研分组",
            0.18,
            "0.18x",
            "token",
            "standard",
            "minimax",
            "MiniMax-M4 自带科研",
            true,
        ),
        mk_group(
            Some(8),
            "高稳kimi-k3",
            0.12,
            "0.12x",
            "token",
            "standard",
            "kimi",
            "支持 kimi-k3 / kimi-k3.1-pro，正常缓存",
            false,
        ),
        mk_group(
            Some(9),
            "GLM",
            0.12,
            "0.12x",
            "token",
            "standard",
            "zhipu",
            "支持 glm-5.4 / glm-5.3 / glm-5.2 / glm-5.3-flash，正常缓存",
            false,
        ),
        mk_group(
            Some(15),
            "诛冬重型科研",
            1.0,
            "单次 ¥0.005",
            "per_call",
            "standard",
            "openai",
            "单次调用0.005，激活词诛冬，专属科研模型",
            true,
        ),
        mk_group(
            None,
            "deepseek不限量科研卡专属",
            0.0,
            "套餐专属",
            "subscription",
            "subscription",
            "deepseek",
            "配合 DeepSeek 不限量科研订阅卡使用",
            false,
        ),
        mk_group(
            None,
            "deepseek不限量卡专属",
            0.0,
            "套餐专属",
            "subscription",
            "subscription",
            "deepseek",
            "配合 DeepSeek 不限量订阅卡使用",
            false,
        ),
        mk_group(
            None,
            "deepseek低速高并发不限量科研卡专属",
            0.0,
            "套餐专属",
            "subscription",
            "subscription",
            "deepseek",
            "配合 DeepSeek 低速高并发不限量科研订阅卡使用",
            false,
        ),
        mk_group(
            None,
            "deepseek低速高并发不限量卡专属",
            0.0,
            "套餐专属",
            "subscription",
            "subscription",
            "deepseek",
            "配合 DeepSeek 低速高并发不限量订阅卡使用",
            false,
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn mk_model(
    id: &str,
    vendor: &str,
    protocol: &str,
    groups: &[&str],
    billing_type: &str,
    input_price_cny: f64,
    output_price_cny: f64,
    cache_read_price_cny: Option<f64>,
    tag: &str,
) -> ZhudongModelInfo {
    let model_ratio = if billing_type == "token" && input_price_cny > 0.0 {
        round_cny(input_price_cny / 2.0)
    } else {
        0.0
    };
    let completion_ratio = if input_price_cny > 0.0 && output_price_cny > 0.0 {
        (output_price_cny / input_price_cny * 100.0).round() / 100.0
    } else {
        1.0
    };
    let category = classify_model_category(id, &[], &[]);
    let (input_modalities, output_modalities) = infer_default_modalities(id, category);
    ZhudongModelInfo {
        id: id.into(),
        vendor: vendor.into(),
        protocol: protocol.into(),
        groups: groups.iter().map(|g| (*g).to_string()).collect(),
        billing_type: billing_type.into(),
        input_price_cny,
        output_price_cny,
        model_ratio,
        completion_ratio,
        tag: tag.into(),
        description: String::new(),
        cache_read_price_cny,
        long_context_basis: None,
        context_window: None,
        max_output_tokens: None,
        input_modalities,
        output_modalities,
        model_category: category.into(),
        is_chat_model: category == "chat",
        reasoning: false,
        tool_call: false,
        family: String::new(),
    }
}

/// 诛冬活跃模型兜底目录（1.0x 基准价：token 计费为 ¥/1M tokens，per_call 为 ¥/次；与 Sub2API 线上同步）
pub fn fallback_models() -> Vec<ZhudongModelInfo> {
    vec![
        // Anthropic Claude (15)
        mk_model(
            "claude-opus-5-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "Claude Kiro 科研",
                "default",
            ],
            "token",
            4.0,
            20.0,
            Some(0.20),
            "旗舰",
        ),
        mk_model(
            "claude-sonnet-5-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "Claude Kiro 科研",
                "default",
            ],
            "token",
            2.0,
            10.0,
            Some(0.10),
            "热门",
        ),
        mk_model(
            "claude-sonnet-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "Claude Kiro 科研",
                "default",
            ],
            "token",
            2.0,
            10.0,
            Some(0.20),
            "",
        ),
        mk_model(
            "claude-opus-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "Claude Kiro 科研",
                "default",
            ],
            "token",
            5.0,
            25.0,
            Some(0.50),
            "",
        ),
        mk_model(
            "claude-fable-5-1",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 科研",
                "default",
            ],
            "token",
            10.0,
            50.0,
            Some(0.25),
            "",
        ),
        mk_model(
            "claude-fable-5-2",
            "Anthropic",
            "Anthropic / OpenAI",
            &["Claude Code官方纯血max-可外接"],
            "token",
            8.0,
            40.0,
            Some(0.20),
            "长文",
        ),
        mk_model(
            "claude-fable-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &["Claude Code官方纯血max-可外接"],
            "token",
            10.0,
            50.0,
            Some(1.0),
            "",
        ),
        mk_model(
            "claude-opus-4-8",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            5.0,
            25.0,
            Some(0.50),
            "",
        ),
        mk_model(
            "claude-opus-4-7",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            5.0,
            25.0,
            Some(0.50),
            "",
        ),
        mk_model(
            "claude-opus-4-6",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            5.0,
            25.0,
            Some(0.50),
            "",
        ),
        mk_model(
            "claude-opus-4-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            5.0,
            25.0,
            Some(0.50),
            "",
        ),
        mk_model(
            "claude-sonnet-4-6",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            3.0,
            15.0,
            Some(0.30),
            "",
        ),
        mk_model(
            "claude-haiku-5-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            0.1,
            0.5,
            Some(0.01),
            "极速",
        ),
        mk_model(
            "claude-haiku-4-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &[
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "default",
            ],
            "token",
            1.0,
            5.0,
            Some(0.10),
            "",
        ),
        mk_model(
            "claude-sonnet-4-5",
            "Anthropic",
            "Anthropic / OpenAI",
            &["Claude Kiro 正价满智商", "default"],
            "token",
            3.0,
            15.0,
            Some(0.30),
            "",
        ),
        // OpenAI GPT (8)
        mk_model(
            "gpt-6.3-astra",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            8.0,
            40.0,
            Some(0.40),
            "新旗舰",
        ),
        mk_model(
            "gpt-6.2-sol",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            2.0,
            10.0,
            Some(0.10),
            "热门",
        ),
        mk_model(
            "gpt-6.2-astra",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            8.0,
            40.0,
            Some(0.40),
            "旗舰",
        ),
        mk_model(
            "gpt-6.1-sol",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            2.0,
            10.0,
            Some(0.10),
            "",
        ),
        mk_model(
            "gpt-6-astra",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            10.0,
            50.0,
            Some(1.0),
            "",
        ),
        mk_model(
            "gpt-6-sol",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            2.0,
            10.0,
            Some(0.20),
            "",
        ),
        mk_model(
            "gpt-5.6-sol",
            "OpenAI",
            "OpenAI Chat / Responses",
            &[
                "GPT Ultra Fast",
                "ChatGPT【企业】pro",
                "ChatGPTpro",
                "default",
            ],
            "token",
            4.0,
            20.0,
            Some(0.40),
            "",
        ),
        mk_model(
            "gpt-5.6-terra",
            "OpenAI",
            "OpenAI Chat / Responses",
            &["ChatGPT【企业】pro", "ChatGPTpro", "default"],
            "token",
            2.0,
            12.0,
            Some(0.20),
            "",
        ),
        // OpenAI Image (6)
        mk_model(
            "gpt-image-2.6-sunburst",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.0635,
            0.0,
            None,
            "生图",
        ),
        mk_model(
            "gpt-image-2.6-flare",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.0635,
            0.0,
            None,
            "生图",
        ),
        mk_model(
            "gpt-image-2.5-sunburst",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.0635,
            0.0,
            None,
            "生图",
        ),
        mk_model(
            "gpt-image-2.5-flare",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.0635,
            0.0,
            None,
            "生图",
        ),
        mk_model(
            "gpt-image-2.5",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.08025,
            0.0,
            None,
            "生图",
        ),
        mk_model(
            "gpt-image-2",
            "OpenAI",
            "OpenAI Images",
            &["GPT生图", "default"],
            "per_call",
            0.0635,
            0.0,
            None,
            "生图",
        ),
        // DeepSeek (3)
        mk_model(
            "deepseek-v4.1-flash",
            "DeepSeek",
            "OpenAI Chat",
            &[
                "deepseek",
                "deepseek科研",
                "deepseek官key",
                "deepseek不限量卡专属",
                "deepseek不限量科研卡专属",
                "deepseek低速高并发不限量卡专属",
                "deepseek低速高并发不限量科研卡专属",
                "default",
            ],
            "token",
            2.0,
            8.0,
            Some(0.04),
            "高速",
        ),
        mk_model(
            "deepseek-v4-pro",
            "DeepSeek",
            "OpenAI Chat",
            &["deepseek官key", "default"],
            "token",
            9.0,
            27.0,
            Some(0.30),
            "推理",
        ),
        mk_model(
            "deepseek-v4.1-flash-abliterated",
            "DeepSeek",
            "OpenAI Chat",
            &["无审查国模", "default"],
            "token",
            1.32,
            5.4,
            Some(0.72),
            "无审查",
        ),
        // Zhipu GLM (5)
        mk_model(
            "glm-5.4",
            "智谱 GLM",
            "OpenAI Chat",
            &["GLM", "default"],
            "token",
            8.0,
            28.0,
            Some(2.0),
            "新",
        ),
        mk_model(
            "glm-5.3",
            "智谱 GLM",
            "OpenAI Chat",
            &["GLM", "default"],
            "token",
            8.0,
            28.0,
            Some(2.0),
            "国模",
        ),
        mk_model(
            "glm-5.2",
            "智谱 GLM",
            "OpenAI Chat",
            &["GLM", "default"],
            "token",
            8.0,
            28.0,
            Some(2.0),
            "",
        ),
        mk_model(
            "glm-5.3-flash",
            "智谱 GLM",
            "OpenAI Chat",
            &["GLM", "default"],
            "token",
            0.8,
            2.8,
            Some(0.23),
            "超值",
        ),
        mk_model(
            "glm-5.3-abliterated",
            "智谱 GLM",
            "OpenAI Chat",
            &["无审查国模", "default"],
            "token",
            4.0,
            14.0,
            Some(1.0),
            "无审查",
        ),
        // Moonshot Kimi (3)
        mk_model(
            "kimi-k3.1-pro",
            "Moonshot Kimi",
            "OpenAI Chat",
            &["高稳kimi-k3", "default"],
            "token",
            13.0,
            68.0,
            Some(1.30),
            "新",
        ),
        mk_model(
            "kimi-k3",
            "Moonshot Kimi",
            "OpenAI Chat",
            &["高稳kimi-k3", "default"],
            "token",
            20.0,
            100.0,
            Some(2.0),
            "高稳",
        ),
        mk_model(
            "kimi-k3.1-pro-abliterated",
            "Moonshot Kimi",
            "OpenAI Chat",
            &["无审查国模", "default"],
            "token",
            6.5,
            34.0,
            Some(0.65),
            "无审查",
        ),
        // Qwen Abliterated (1)
        mk_model(
            "qwen4-35b-abliterated",
            "通义千问",
            "OpenAI Chat",
            &["无审查国模", "default"],
            "token",
            1.5,
            6.0,
            Some(0.30),
            "无审查",
        ),
        // MiniMax (1)
        mk_model(
            "MiniMax-M4",
            "MiniMax",
            "OpenAI / Anthropic",
            &["MiniMax科研分组", "default"],
            "token",
            5.0,
            20.0,
            Some(0.30),
            "科研",
        ),
        // Zhudong (1)
        mk_model(
            "诛冬",
            "诛冬",
            "OpenAI Chat",
            &["诛冬重型科研"],
            "per_call",
            0.005,
            0.0,
            None,
            "科研",
        ),
    ]
}

/// 根据模型 ID 推断厂商名（用于在线接口未返回厂商字段时补充展示）
pub fn infer_vendor(model_id: &str) -> String {
    let lower = model_id.to_ascii_lowercase();
    if lower.starts_with("claude") {
        "Anthropic".into()
    } else if lower.starts_with("gpt")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
    {
        "OpenAI".into()
    } else if lower.starts_with("deepseek") {
        "DeepSeek".into()
    } else if lower.starts_with("glm") {
        "智谱 GLM".into()
    } else if lower.starts_with("kimi") || lower.starts_with("moonshot") {
        "Moonshot Kimi".into()
    } else if lower.starts_with("gemini") {
        "Google".into()
    } else if lower.starts_with("grok") {
        "xAI".into()
    } else if lower.starts_with("qwen") {
        "通义千问".into()
    } else if lower.contains("minimax") || lower.starts_with("abab") {
        "MiniMax".into()
    } else if model_id.contains("诛冬") {
        "诛冬".into()
    } else {
        "其他".into()
    }
}

/// 综合模型 ID 命名规范与服务端 `input_modalities` / `output_modalities` 将模型精准归类：
/// `"chat" | "image" | "tool" | "audio" | "video" | "embedding" | "rerank"`。
pub fn classify_model_category(
    model_id: &str,
    input_modalities: &[String],
    output_modalities: &[String],
) -> &'static str {
    let lower = model_id.trim().to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let has_token = |needle: &str| tokens.contains(&needle);

    // 1. 语音 / 音频模型（含 deepseek-tools-asr / deepseek-tools-tts / whisper / realtime）
    if has_token("asr")
        || has_token("tts")
        || has_token("whisper")
        || has_token("speech")
        || has_token("transcribe")
        || has_token("stt")
        || has_token("realtime")
        || has_token("audio")
        || lower.contains("audio-preview")
    {
        return "audio";
    }

    // 2. 生图 / 图像生成模型（含 gpt-image-* / dall-e* / imagen / midjourney / flux）
    if lower.starts_with("gpt-image")
        || lower.starts_with("dall-e")
        || lower.starts_with("dalle")
        || has_token("image")
        || has_token("imagen")
        || has_token("midjourney")
        || has_token("flux")
        || has_token("ideogram")
        || has_token("recraft")
        || has_token("sdxl")
        || has_token("seedream")
        || has_token("kolors")
    {
        return "image";
    }

    // 3. 视频生成模型
    if has_token("sora")
        || has_token("veo")
        || has_token("kling")
        || has_token("video")
        || has_token("runway")
        || has_token("luma")
        || has_token("pika")
        || has_token("seedance")
        || has_token("wanx")
    {
        return "video";
    }

    // 4. 向量嵌入模型
    if has_token("embedding")
        || has_token("embeddings")
        || has_token("embed")
        || has_token("bge")
        || lower.contains("embedding")
    {
        return "embedding";
    }

    // 5. 重排模型
    if has_token("rerank") || has_token("reranker") || lower.contains("rerank") {
        return "rerank";
    }

    // 6. 工具 / 检索 / OCR / 审核辅助模型（含 deepseek-tools-fetch / ocr / search）
    if has_token("tools")
        || has_token("ocr")
        || has_token("fetch")
        || has_token("moderation")
        || lower.contains("-tool-")
        || lower.ends_with("-tool")
        || lower.starts_with("tool-")
        || (has_token("search")
            && (has_token("tool") || has_token("tools") || lower.starts_with("search-")))
    {
        return "tool";
    }

    // 7. 动态服务端输出模态校验（非 text 输出即视为专用非对话模型）
    let out_mods: Vec<String> = output_modalities
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !out_mods.is_empty() {
        let has_text_out = out_mods
            .iter()
            .any(|m| matches!(m.as_str(), "text" | "chat" | "code" | "markdown"));
        if !has_text_out {
            if out_mods.iter().any(|m| m.contains("image")) {
                return "image";
            }
            if out_mods
                .iter()
                .any(|m| m.contains("audio") || m.contains("speech"))
            {
                return "audio";
            }
            if out_mods.iter().any(|m| m.contains("video")) {
                return "video";
            }
            if out_mods.iter().any(|m| m.contains("embed")) {
                return "embedding";
            }
            if out_mods.iter().any(|m| m.contains("rerank")) {
                return "rerank";
            }
            return "tool";
        }
    }

    // 8. 动态服务端输入模态校验（纯非 text 输入如纯音频 ASR 或纯图像 OCR）
    let in_mods: Vec<String> = input_modalities
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !in_mods.is_empty() {
        let has_text_in = in_mods
            .iter()
            .any(|m| matches!(m.as_str(), "text" | "chat" | "code" | "markdown"));
        if !has_text_in {
            if in_mods
                .iter()
                .any(|m| m.contains("audio") || m.contains("speech"))
            {
                return "audio";
            }
            if in_mods.iter().any(|m| m.contains("video")) {
                return "video";
            }
            return "tool";
        }
    }

    "chat"
}

/// 判断模型是否适用于对话/编程客户端（排除工具/生图/语音/视频/向量/重排模型）
pub fn is_chat_capable_model(
    model_id: &str,
    input_modalities: &[String],
    output_modalities: &[String],
) -> bool {
    classify_model_category(model_id, input_modalities, output_modalities) == "chat"
}

/// 在服务端未返回模态列表时（如 `public_meta` 或 `fallback`），按模型类别推导默认输入/输出模态
pub fn infer_default_modalities(model_id: &str, category: &str) -> (Vec<String>, Vec<String>) {
    let lower = model_id.trim().to_ascii_lowercase();
    match category {
        "image" => (vec!["text".into()], vec!["image".into()]),
        "video" => (vec!["text".into()], vec!["video".into()]),
        "audio" => {
            let is_asr = lower.contains("asr")
                || lower.contains("whisper")
                || lower.contains("transcribe")
                || lower.contains("stt");
            if is_asr {
                (vec!["audio".into()], vec!["text".into()])
            } else {
                (vec!["text".into()], vec!["audio".into()])
            }
        }
        "embedding" => (vec!["text".into()], vec!["embedding".into()]),
        "rerank" => (vec!["text".into()], vec!["rerank".into()]),
        "tool" => (vec!["text".into()], vec!["tool".into()]),
        _ => (vec!["text".into()], vec!["text".into()]),
    }
}

/// 当列表同时包含对话模型与工具/非对话模型时，仅保留对话模型；若全为非对话模型（如 `GPT生图`）则原样保留。
pub fn filter_chat_models_if_any(models: &[String]) -> Vec<String> {
    let chat_only: Vec<String> = models
        .iter()
        .filter(|m| is_chat_capable_model(m, &[], &[]))
        .cloned()
        .collect();
    if chat_only.is_empty() {
        models.to_vec()
    } else {
        chat_only
    }
}

/// 构造内置兜底定价快照
#[cfg(test)]
pub fn fallback_pricing_snapshot() -> ZhudongPricingSnapshot {
    ZhudongPricingSnapshot {
        source: "fallback".to_string(),
        groups: fallback_groups(),
        models: fallback_models(),
        peak_valley_state: None,
    }
}

/// 依据单 Key 实测 `/v1/models` 返回的真实可用模型列表，优先对照实时 `status-meta`（离线时才回退内置兜底目录）
/// 校准用户所选分组并锁定该 Key 实测模型集合。
pub fn resolve_quick_key_group_and_models(
    selected_group: Option<&str>,
    probed_models: &[String],
    live_meta: Option<&Sub2StatusMeta>,
) -> (String, bool, String) {
    let selected = selected_group.map(str::trim).unwrap_or("");
    let mut cleaned_models: Vec<String> = Vec::new();
    for m in probed_models {
        let trimmed = m.trim();
        if !trimmed.is_empty() && !cleaned_models.iter().any(|existing| existing == trimmed) {
            cleaned_models.push(trimmed.to_string());
        }
    }

    if cleaned_models.is_empty() {
        let fallback_group = if selected.is_empty() {
            "default".to_string()
        } else {
            selected.to_string()
        };
        return (fallback_group, false, String::new());
    }

    // 若同时存在对话模型与工具模型（如 deepseek官key 的 deepseek-tools-*），匹配分组时以对话模型为准
    let match_models = filter_chat_models_if_any(&cleaned_models);

    // 优先使用实时 status-meta 的全量分组与配置模型，避免新上架/更名分组无法识别
    let live_groups: Vec<(String, Vec<String>)> = live_meta
        .filter(|m| !m.groups_meta.is_empty())
        .map(|m| {
            m.groups_meta
                .iter()
                .filter(|g| !g.name.trim().is_empty())
                .map(|g| (g.name.trim().to_string(), g.configured_models.clone()))
                .collect()
        })
        .unwrap_or_default();

    let group_catalog: Vec<(String, Vec<String>)> = if !live_groups.is_empty() {
        live_groups
    } else {
        let catalog = fallback_models();
        let mut group_order: Vec<String> = fallback_groups().into_iter().map(|g| g.name).collect();
        for m in &catalog {
            for g in &m.groups {
                let name = g.trim();
                if !name.is_empty()
                    && name != "default"
                    && !group_order.iter().any(|existing| existing == name)
                {
                    group_order.push(name.to_string());
                }
            }
        }
        group_order
            .into_iter()
            .filter(|name| name != "default")
            .map(|group_name| {
                let models = catalog
                    .iter()
                    .filter(|m| m.groups.iter().any(|g| g.trim() == group_name))
                    .map(|m| m.id.clone())
                    .collect();
                (group_name, models)
            })
            .collect()
    };

    let selected_known_models: Vec<&str> = if selected.is_empty() {
        Vec::new()
    } else {
        group_catalog
            .iter()
            .find(|(name, _)| name == selected)
            .map(|(_, models)| models.iter().map(String::as_str).collect())
            .unwrap_or_default()
    };

    let resolved_group = if !selected.is_empty()
        && !selected_known_models.is_empty()
        && match_models
            .iter()
            .any(|pm| selected_known_models.contains(&pm.as_str()))
    {
        selected.to_string()
    } else {
        let mut best_group: Option<(String, usize, usize, bool)> = None;
        for (group_name, gm) in &group_catalog {
            if group_name == "default" || gm.is_empty() {
                continue;
            }
            let overlap = match_models.iter().filter(|&pm| gm.contains(pm)).count();
            if overlap == 0 {
                continue;
            }
            let exact_subset = overlap == match_models.len();
            let extra = gm.len().saturating_sub(overlap);
            let is_better = match &best_group {
                None => true,
                Some((_, best_overlap, best_extra, best_exact)) => {
                    (exact_subset && !*best_exact)
                        || (exact_subset == *best_exact
                            && (overlap > *best_overlap
                                || (overlap == *best_overlap && extra < *best_extra)))
                }
            };
            if is_better {
                best_group = Some((group_name.clone(), overlap, extra, exact_subset));
            }
        }

        if let Some((matched, _, _, _)) = best_group {
            matched
        } else if !selected.is_empty() && selected_known_models.is_empty() {
            selected.to_string()
        } else {
            String::new()
        }
    };

    (resolved_group, true, match_models.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_api_key_always_adds_sk_prefix() {
        assert_eq!(normalize_api_key("abc123"), "sk-abc123");
        assert_eq!(normalize_api_key("  sk-abc123 \n"), "sk-abc123");
        assert_eq!(normalize_api_key("SK-AbC123"), "sk-AbC123");
        assert_eq!(normalize_api_key("   "), "");
    }

    #[test]
    fn local_plaintext_matches_server_prefix_covers_rotation_and_edge_cases() {
        // 1. Standard Sub2API 8-char matching prefix (with & without whitespace)
        assert!(local_plaintext_matches_server_prefix(
            "sk-9f2a1b3c4d5e6f708192a3b4",
            "sk-9f2a1"
        ));
        assert!(local_plaintext_matches_server_prefix(
            "  sk-9f2a1b3c4d5e6f708192  \n",
            "  sk-9f2a1  "
        ));

        // 2. Cross-device rotated key -> prefix mismatch MUST be rejected
        assert!(!local_plaintext_matches_server_prefix(
            "sk-3c8b7f0a1122334455667788",
            "sk-9f2a1"
        ));
        // Case sensitivity on key body after sk-
        assert!(!local_plaintext_matches_server_prefix(
            "sk-9f2a1b3c4d5e6f70",
            "sk-9F2A1"
        ));

        // 3. Masked server_prefix suffixes (*, •, …, ...) consistent with MyAiAppsView.tsx
        for suffix in ["****", "...", "••••", "…"] {
            let masked_prefix = format!("sk-9f2a1{suffix}");
            assert!(
                local_plaintext_matches_server_prefix("sk-9f2a1b3c4d5e6f70", &masked_prefix),
                "expected match for {masked_prefix}"
            );
            assert!(
                !local_plaintext_matches_server_prefix("sk-3c8b7f0a11223344", &masked_prefix),
                "expected mismatch for {masked_prefix}"
            );
        }

        // 4. Empty / whitespace / pure-mask / bare "sk-" prefix MUST NOT false-reject valid keys
        for uninformative in [
            "",
            "   ",
            "****",
            "...",
            "••••",
            "sk-",
            "SK-",
            "sk-****",
            "sk-...",
        ] {
            assert!(
                local_plaintext_matches_server_prefix("sk-9f2a1b3c4d5e6f70", uninformative),
                "uninformative prefix {uninformative:?} must not false-reject valid key"
            );
        }

        // 5. SK- normalization & unprefixed raw body compatibility
        assert!(local_plaintext_matches_server_prefix(
            "SK-9f2a1b3c4d5e6f70",
            "sk-9f2a1"
        ));
        assert!(local_plaintext_matches_server_prefix(
            "sk-9f2a1b3c4d5e6f70",
            "SK-9f2a1"
        ));
        assert!(local_plaintext_matches_server_prefix(
            "9f2a1b3c4d5e6f70",
            "sk-9f2a1"
        ));
        assert!(!local_plaintext_matches_server_prefix(
            "3c8b7f0a11223344",
            "sk-9f2a1"
        ));

        // 6. Non-sk- custom key prefix
        assert!(local_plaintext_matches_server_prefix(
            "fixture1-secret-value-0001",
            "fixture1"
        ));
        assert!(!local_plaintext_matches_server_prefix(
            "fixture1-secret-value-0001",
            "fixture2"
        ));

        // 7. Empty or masked plaintext is ALWAYS rejected even when server_prefix is empty
        for bad_plain in [
            "",
            "   ",
            "sk-9f2a1****abcd",
            "sk-9f2a1••••abcd",
            "sk-9f2a1...abcd",
            "sk-9f2a1…abcd",
        ] {
            assert!(
                !local_plaintext_matches_server_prefix(bad_plain, ""),
                "bad plaintext {bad_plain:?} must always be rejected"
            );
            assert!(
                !local_plaintext_matches_server_prefix(bad_plain, "sk-9f2a1"),
                "bad plaintext {bad_plain:?} must always be rejected"
            );
        }
    }

    #[test]
    fn personal_api_key_prefix_detection() {
        assert!(is_personal_api_key("uak_abc123456"));
        assert!(is_personal_api_key("  uak_abc123456\n"));
        assert!(!is_personal_api_key("sk-abc123456"));
        assert!(!is_personal_api_key("legacy-pat-token"));
    }

    #[test]
    fn user_agent_is_browser_like_and_fixed() {
        let ua = zhudong_user_agent();
        assert!(ua.starts_with("Mozilla/5.0 "));
        assert!(ua.contains("Chrome/134.0.0.0"));
        assert!(ua.contains(concat!("ZhudongManager/", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn mask_secret_hides_middle_bytes() {
        let masked = mask_secret("sk-1234567890abcdef");
        assert!(masked.starts_with("sk-1234"));
        assert!(masked.ends_with("cdef"));
        assert!(masked.contains("****"));
        assert!(!masked.contains("567890ab"));
        assert_eq!(mask_secret("short"), "sho****");
        assert_eq!(mask_secret(""), "");
    }

    #[test]
    fn round_cny_and_compat_quota_conversion() {
        assert!((round_cny(12.34567) - 12.3457).abs() < 1e-6);
        assert!((round_cny(f64::NAN) - 0.0).abs() < 1e-6);
        assert!((quota_to_cny(500_000, 500_000) - 1.0).abs() < 1e-6);
        assert!((quota_to_cny(1_250_000, 500_000) - 2.5).abs() < 1e-6);
        assert!((quota_to_cny(500_000, 0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn deterministic_provider_id_satisfies_strict_slug_validators() {
        let ids = vec![
            deterministic_provider_id("claude", Some(42)),
            deterministic_provider_id("dsh", Some(1001)),
            deterministic_provider_id("claude-desktop", None),
            deterministic_provider_id("dsh", None),
            deterministic_provider_id("WorkBuddy_Custom", None),
        ];
        assert_eq!(ids[0], "zhudong-tok-42");
        assert_eq!(ids[1], "zhudong-tok-1001");
        assert_eq!(ids[2], "zhudong-quick-claude-desktop");
        assert_eq!(ids[3], "zhudong-quick-dsh");
        assert_eq!(ids[4], "zhudong-quick-workbuddy-custom");

        for id in ids {
            assert!(!id.is_empty());
            assert!(id.len() <= 64);
            assert!(!id.starts_with('-'));
            assert!(!id.ends_with('-'));
            assert!(!id.contains("--"));
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "invalid id: {id}"
            );
        }
    }

    #[test]
    fn validate_same_origin_path_defaults_to_login_and_blocks_traversal() {
        let ok = validate_same_origin_path(DEFAULT_BASE_URL, Some("/purchase")).unwrap();
        assert_eq!(ok.as_str(), "https://zdai.xyz/purchase");
        let default = validate_same_origin_path(DEFAULT_BASE_URL, None).unwrap();
        assert_eq!(default.as_str(), "https://zdai.xyz/login");

        for bad in [
            "https://evil.example/login",
            "//evil.example/login",
            "javascript:alert(1)",
            "/../etc/passwd",
            "/login\r\nHost: evil.com",
            "login",
        ] {
            assert!(
                validate_same_origin_path(DEFAULT_BASE_URL, Some(bad)).is_err(),
                "must reject {bad:?}"
            );
        }
    }

    #[test]
    fn normalize_base_url_enforces_https_and_blocks_ssrf_and_userinfo() {
        assert_eq!(normalize_base_url(None).unwrap(), DEFAULT_BASE_URL);
        assert_eq!(normalize_base_url(Some("")).unwrap(), DEFAULT_BASE_URL);
        assert_eq!(
            normalize_base_url(Some("https://zdai.xyz/v1/")).unwrap(),
            "https://zdai.xyz"
        );
        assert_eq!(
            normalize_base_url(Some("https://zzz.wbzai.cn")).unwrap(),
            "https://zdai.xyz"
        );
        assert_eq!(
            normalize_base_url(Some("https://api.example.com:8443/sub/v1")).unwrap(),
            "https://api.example.com:8443/sub"
        );

        for bad in [
            "http://zdai.xyz",
            "https://user:pass@zdai.xyz",
            "https://zdai.xyz?token=1",
            "https://localhost",
            "https://127.0.0.1",
            "https://10.0.0.1",
            "https://169.254.169.254",
            "https://[::1]",
        ] {
            assert!(
                normalize_base_url(Some(bad)).is_err(),
                "must reject {bad:?}"
            );
        }
    }

    #[test]
    fn default_site_status_uses_sub2api_purchase_link() {
        let default_status = ZhudongSiteStatus::default();
        assert_eq!(default_status.top_up_link, "https://zdai.xyz/purchase");
        assert_eq!(default_status.server_address, "https://zdai.xyz");
        assert_eq!(
            default_status.docs_link,
            "https://zdai.xyz/docs?page=quick-start"
        );
        assert_eq!(default_status.qq_group, DEFAULT_QQ_GROUP);
    }

    #[test]
    fn sub2api_dtos_serialize_exact_camel_case_keys() {
        let login_res = PasswordLoginResult {
            requires_2fa: true,
            session: None,
            temp_token: Some("tmp-secret".into()),
            user_email_masked: Some("u***@qq.com".into()),
            required_factors: vec!["totp".into()],
            passed_factors: vec![],
            next_factor: Some("totp".into()),
        };
        let v = serde_json::to_value(&login_res).unwrap();
        assert_eq!(v["requires2fa"], serde_json::json!(true));
        assert_eq!(v["tempToken"], serde_json::json!("tmp-secret"));
        assert_eq!(v["nextFactor"], serde_json::json!("totp"));

        let dbg = format!("{login_res:?}");
        assert!(!dbg.contains("tmp-secret"));
        assert!(dbg.contains("[REDACTED]"));

        let latency = Sub2MonitorLatency {
            sample_count: 0,
            p50_ms: 5000.0,
            p90_ms: 15000.0,
            p95_ms: 30000.0,
            avg_ms: 6271.4,
        };
        let lv = serde_json::to_value(&latency).unwrap();
        assert_eq!(lv["p50Ms"], serde_json::json!(5000.0));
        assert_eq!(lv["p90Ms"], serde_json::json!(15000.0));
        assert_eq!(lv["p95Ms"], serde_json::json!(30000.0));
        assert_eq!(lv["avgMs"], serde_json::json!(6271.4));
    }

    #[test]
    fn fallback_pricing_matches_live_sub2api_catalog() {
        let snapshot = fallback_pricing_snapshot();
        assert_eq!(snapshot.source, "fallback");
        assert!(snapshot.groups.iter().any(|g| g.name == "无审查国模"));
        assert!(snapshot.groups.iter().any(|g| g.name == "MiniMax科研分组"));
        assert!(snapshot.models.iter().any(|m| m.id == "glm-5.4"));
        assert!(snapshot
            .models
            .iter()
            .any(|m| m.id == "qwen4-35b-abliterated"));
        assert!(snapshot.models.iter().any(|m| m.id == "MiniMax-M4"));
        assert!(snapshot.models.iter().any(|m| m.id == "诛冬"));
    }

    #[test]
    fn secret_bearing_types_redact_credentials_in_debug() {
        let pwd = PasswordLoginInput {
            base_url: None,
            identifier: "alice@example.com".into(),
            password: "super-secret-password".into(),
        };
        let pwd_dbg = format!("{pwd:?}");
        assert!(!pwd_dbg.contains("super-secret-password"));
        assert!(pwd_dbg.contains("[REDACTED]"));

        let twofa = TwoFactorLoginInput {
            base_url: None,
            temp_token: "tmp-tok-999".into(),
            totp_code: "123456".into(),
            identifier: "alice@example.com".into(),
            password: "super-secret-password".into(),
        };
        let twofa_dbg = format!("{twofa:?}");
        assert!(!twofa_dbg.contains("tmp-tok-999"));
        assert!(!twofa_dbg.contains("123456"));
        assert!(!twofa_dbg.contains("super-secret-password"));

        let pak = PersonalApiKeyLoginInput {
            base_url: None,
            personal_api_key: "uak_super_secret_personal_key".into(),
        };
        let pak_dbg = format!("{pak:?}");
        assert!(!pak_dbg.contains("uak_super_secret_personal_key"));
        assert!(pak_dbg.contains("[REDACTED]"));

        let ver = Sub2KeyVerificationInput {
            method: "password".into(),
            password: Some("verify-pass-777".into()),
            totp_code: Some("654321".into()),
        };
        let ver_dbg = format!("{ver:?}");
        assert!(!ver_dbg.contains("verify-pass-777"));
        assert!(!ver_dbg.contains("654321"));
    }

    #[test]
    fn masked_api_key_detector_flags_asterisks_and_allows_real_keys() {
        assert!(is_masked_api_key("sk-abcd**********gjTb"));
        assert!(is_masked_api_key("sk-abcd••••gjTb"));
        assert!(!is_masked_api_key(""));
        assert!(!is_masked_api_key("sk-test-plain-key-1234"));
    }

    #[test]
    fn model_classification_separates_chat_from_tools_audio_image_video_embedding() {
        // DeepSeek tools / audio utility models must NEVER be classified as chat
        assert_eq!(
            classify_model_category("deepseek-tools-asr", &[], &[]),
            "audio"
        );
        assert_eq!(
            classify_model_category("deepseek-tools-tts", &[], &[]),
            "audio"
        );
        assert_eq!(
            classify_model_category("deepseek-tools-ocr", &[], &[]),
            "tool"
        );
        assert_eq!(
            classify_model_category("deepseek-tools-fetch", &[], &[]),
            "tool"
        );
        assert_eq!(
            classify_model_category("deepseek-tools-search", &[], &[]),
            "tool"
        );
        for m in [
            "deepseek-tools-asr",
            "deepseek-tools-tts",
            "deepseek-tools-ocr",
            "deepseek-tools-fetch",
            "deepseek-tools-search",
            "gpt-image-2.6-sunburst",
            "dall-e-3",
            "whisper-1",
            "text-embedding-3-large",
            "bge-reranker-v2-m3",
            "sora-2",
        ] {
            assert!(
                !is_chat_capable_model(m, &[], &[]),
                "{m} must not be chat-capable"
            );
        }

        // Chat / reasoning / research LLMs (including future versions) must remain chat
        for m in [
            "deepseek-v4.1-flash",
            "deepseek-v4-pro",
            "deepseek-v5-pro",
            "claude-sonnet-5-5",
            "gpt-6.3-astra",
            "glm-5.4",
            "kimi-k3.1-pro",
            "MiniMax-M4",
            "诛冬",
        ] {
            assert_eq!(classify_model_category(m, &[], &[]), "chat", "{m}");
            assert!(is_chat_capable_model(m, &[], &[]), "{m}");
        }

        // Dynamic server modalities: multimodal vision chat (text+image -> text) stays chat
        assert_eq!(
            classify_model_category(
                "future-multimodal-llm",
                &["text".into(), "image".into()],
                &["text".into()]
            ),
            "chat"
        );
        // Dynamic server modalities: unknown non-text output models are classified accurately
        assert_eq!(
            classify_model_category("acme-paint-v3", &["text".into()], &["image".into()]),
            "image"
        );
        assert_eq!(
            classify_model_category("acme-voice-v2", &["text".into()], &["audio".into()]),
            "audio"
        );
        assert_eq!(
            classify_model_category("acme-transcribe-v1", &["audio".into()], &["text".into()]),
            "audio"
        );
        assert_eq!(
            classify_model_category("acme-scan-v1", &["image".into()], &["text".into()]),
            "tool"
        );
    }

    #[test]
    fn resolve_quick_key_uses_live_status_meta_and_excludes_tools_from_mixed_models() {
        let live_meta = Sub2StatusMeta {
            peak_valley_state: None,
            groups_meta: vec![
                Sub2GroupMetaItem {
                    group_id: 99,
                    name: "DeepSeek V5 新专线".into(),
                    group_name: "DeepSeek V5 新专线".into(),
                    description: String::new(),
                    platform: "deepseek".into(),
                    rate_multiplier: 0.2,
                    effective_multiplier: Some(0.2),
                    subscription_type: "standard".into(),
                    is_subscription: false,
                    billing_type: "token".into(),
                    billing_label: String::new(),
                    ratio_label: "0.20x".into(),
                    is_valley: None,
                    is_peak: None,
                    tags: Vec::new(),
                    cache_applicable: true,
                    online_accounts: 1,
                    total_accounts: 1,
                    online_channels: 1,
                    total_channels: 1,
                    configured_models: vec!["deepseek-v5-pro".into(), "deepseek-v5-flash".into()],
                    vendor_cluster: "DeepSeek".into(),
                    vendor: "deepseek".into(),
                    sort_order: 1,
                },
                Sub2GroupMetaItem {
                    group_id: 11,
                    name: "GPT生图".into(),
                    group_name: "GPT生图".into(),
                    description: String::new(),
                    platform: "openai".into(),
                    rate_multiplier: 1.0,
                    effective_multiplier: None,
                    subscription_type: "standard".into(),
                    is_subscription: false,
                    billing_type: "per_call".into(),
                    billing_label: "单张 ¥0.05-0.07".into(),
                    ratio_label: "单张 ¥0.05-0.07".into(),
                    is_valley: None,
                    is_peak: None,
                    tags: Vec::new(),
                    cache_applicable: false,
                    online_accounts: 1,
                    total_accounts: 1,
                    online_channels: 1,
                    total_channels: 1,
                    configured_models: vec!["gpt-image-2.6-sunburst".into()],
                    vendor_cluster: "OpenAI".into(),
                    vendor: "openai".into(),
                    sort_order: 2,
                },
            ],
            updated_at: None,
        };

        // Newly added group with mixed tool + chat models resolves to new group and keeps chat models
        let probed = vec![
            "deepseek-tools-asr".into(),
            "deepseek-tools-ocr".into(),
            "deepseek-v5-pro".into(),
            "deepseek-v5-flash".into(),
        ];
        let (group, enabled, limits) =
            resolve_quick_key_group_and_models(None, &probed, Some(&live_meta));
        assert_eq!(group, "DeepSeek V5 新专线");
        assert!(enabled);
        assert_eq!(limits, "deepseek-v5-pro,deepseek-v5-flash");

        // Pure non-chat group preserves its models so FE shows non-chat-only indicator
        let img_probed = vec!["gpt-image-2.6-sunburst".into()];
        let (img_group, img_enabled, img_limits) =
            resolve_quick_key_group_and_models(None, &img_probed, Some(&live_meta));
        assert_eq!(img_group, "GPT生图");
        assert!(img_enabled);
        assert_eq!(img_limits, "gpt-image-2.6-sunburst");
    }

    #[test]
    fn fallback_groups_and_models_serialize_v021_camel_case_fields_without_fabricated_peak_hours() {
        let snapshot = fallback_pricing_snapshot();
        let pv = snapshot
            .groups
            .iter()
            .find(|g| g.name == "deepseek官key")
            .expect("deepseek官key fallback");
        assert!(pv.peak_start.is_none());
        assert!(pv.peak_end.is_none());
        assert_eq!(pv.valley_rate_multiplier, Some(0.35));

        let sub = snapshot
            .groups
            .iter()
            .find(|g| g.name == "deepseek不限量卡专属")
            .expect("subscription fallback");
        assert!(sub.is_subscription);
        assert!((sub.ratio - 0.0).abs() < 1e-6);
        assert_eq!(sub.billing_label, "套餐不限量");
        let sub_json = serde_json::to_value(sub).unwrap();
        assert_eq!(sub_json["isSubscription"], serde_json::json!(true));
        assert_eq!(sub_json["billingLabel"], serde_json::json!("套餐不限量"));
        assert!(sub_json.get("isValley").is_some());
        assert!(sub_json.get("isPeak").is_some());
        assert!(sub_json.get("valleyRateMultiplier").is_some());

        let img = snapshot
            .models
            .iter()
            .find(|m| m.id == "gpt-image-2.6-sunburst")
            .expect("gpt-image fallback");
        assert_eq!(img.model_category, "image");
        assert!(!img.is_chat_model);
        let img_json = serde_json::to_value(img).unwrap();
        assert_eq!(img_json["modelCategory"], serde_json::json!("image"));
        assert_eq!(img_json["isChatModel"], serde_json::json!(false));
        assert_eq!(img_json["outputModalities"], serde_json::json!(["image"]));
    }
}
