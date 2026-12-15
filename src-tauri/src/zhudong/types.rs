//! 诛冬AI管家（Zhudong）核心 DTO、换算工具、ID 生成与 19 分组 / 40 模型兜底目录。

use serde::{Deserialize, Serialize};

/// 默认诛冬API 站点根地址
pub const DEFAULT_BASE_URL: &str = "https://zdai.xyz";
/// 历史已迁移的旧站点主机名（仅用于自动迁移与旧配置识别）
pub const LEGACY_ZHUDONG_HOSTS: &[&str] = &["zzz.wbzai.cn"];
/// 默认官方 QQ 交流群号（站点公告未解析出群号时的权威兜底）
pub const DEFAULT_QQ_GROUP: &str = "685293105";
/// 默认每 ¥1 对应的配额数（new-api `quota_per_unit`）
pub const DEFAULT_QUOTA_PER_UNIT: i64 = 500_000;
/// 网页安全登录弹窗的 Tauri 窗口标签（必须在 lib.rs 中豁免退出与状态持久化）
pub const LOGIN_WINDOW_LABEL: &str = "zhudong-login";
/// 前端认证状态变更事件名
pub const AUTH_CHANGED_EVENT: &str = "zhudong-auth-changed";
/// 独立网页安全登录弹窗登录完成事件名（仅由 `poll_login_window` 在真实登录成功后广播）
pub const WEB_LOGIN_COMPLETED_EVENT: &str = "zhudong-web-login-completed";
/// 桌面端官方安装包下载与启动进度事件名
pub const INSTALLER_PROGRESS_EVENT: &str = "zhudong-installer-progress";

/// 登录认证模式
pub const AUTH_MODE_WEB_SESSION: &str = "web_session";
pub const AUTH_MODE_ACCESS_TOKEN: &str = "access_token";
pub const AUTH_MODE_API_KEY: &str = "api_key";

/// 会话快照（前端主壳唯一数据源，绝不包含明文密钥或 Cookie）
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
}

impl Default for ZhudongSessionSnapshot {
    fn default() -> Self {
        Self {
            authenticated: false,
            auth_mode: None,
            base_url: DEFAULT_BASE_URL.to_string(),
            quota_per_unit: DEFAULT_QUOTA_PER_UNIT,
            user: None,
            quick_api_key_masked: None,
            quick_key_group: None,
            quick_key_label: None,
            last_synced_at: None,
            auto_sync_enabled: true,
        }
    }
}

/// 诛冬站内用户画像
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongUserProfile {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub group: String,
    pub quota: i64,
    pub used_quota: i64,
    pub quota_cny: f64,
    pub used_quota_cny: f64,
    pub request_count: i64,
    pub aff_code: String,
    pub status: i32,
}

fn default_docs_link() -> String {
    format!("{DEFAULT_BASE_URL}/docs?page=quick-start")
}

fn default_qq_group() -> String {
    DEFAULT_QQ_GROUP.to_string()
}

/// 站点运行状态（来自 `/api/status`）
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
}

impl Default for ZhudongSiteStatus {
    fn default() -> Self {
        Self {
            system_name: "诛冬API".to_string(),
            version: String::new(),
            email_verification: true,
            turnstile_check: false,
            quota_per_unit: DEFAULT_QUOTA_PER_UNIT,
            display_in_currency: true,
            enable_online_topup: true,
            top_up_link: format!("{DEFAULT_BASE_URL}/console/topup"),
            server_address: DEFAULT_BASE_URL.to_string(),
            docs_link: default_docs_link(),
            qq_group: default_qq_group(),
        }
    }
}

/// 打开网页登录弹窗结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLoginWindowResult {
    pub opened: bool,
    pub url: String,
}

/// Access Token 登录入参
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessTokenLoginInput {
    pub base_url: Option<String>,
    pub access_token: String,
    pub user_id: Option<i64>,
}

impl std::fmt::Debug for AccessTokenLoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessTokenLoginInput")
            .field("base_url", &self.base_url)
            .field("access_token", &"[REDACTED]")
            .field("user_id", &self.user_id)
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

/// 站内 API 令牌
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongToken {
    pub id: i64,
    pub name: String,
    /// 始终规范化为以 `sk-` 开头
    pub key: String,
    pub masked_key: String,
    pub status: i32,
    pub remain_quota: i64,
    pub used_quota: i64,
    pub remain_cny: f64,
    pub used_cny: f64,
    pub unlimited_quota: bool,
    pub group: String,
    pub expired_time: i64,
    pub created_time: i64,
    pub accessed_time: i64,
    pub model_limits_enabled: bool,
    pub model_limits: String,
}

impl std::fmt::Debug for ZhudongToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZhudongToken")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("key", &"[REDACTED]")
            .field("masked_key", &self.masked_key)
            .field("status", &self.status)
            .field("remain_quota", &self.remain_quota)
            .field("used_quota", &self.used_quota)
            .field("remain_cny", &self.remain_cny)
            .field("used_cny", &self.used_cny)
            .field("unlimited_quota", &self.unlimited_quota)
            .field("group", &self.group)
            .field("expired_time", &self.expired_time)
            .field("created_time", &self.created_time)
            .field("accessed_time", &self.accessed_time)
            .field("model_limits_enabled", &self.model_limits_enabled)
            .field("model_limits", &self.model_limits)
            .finish()
    }
}

/// 新建令牌入参
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongCreateTokenInput {
    pub name: String,
    pub group: String,
    pub remain_quota: Option<i64>,
    pub unlimited_quota: bool,
    pub expired_time: Option<i64>,
    pub model_limits_enabled: Option<bool>,
    pub model_limits: Option<String>,
}

/// 站内调用日志查询入参
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongLogsQuery {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub model_name: Option<String>,
    pub token_name: Option<String>,
    pub start_timestamp: Option<i64>,
    pub end_timestamp: Option<i64>,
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

/// 单条站内账单日志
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
}

/// 定价与分组快照
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongPricingSnapshot {
    /// `"live"` 或 `"fallback"`
    pub source: String,
    pub groups: Vec<ZhudongGroupInfo>,
    pub models: Vec<ZhudongModelInfo>,
}

/// 商业分组信息
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongGroupInfo {
    pub name: String,
    pub ratio: f64,
    pub ratio_label: String,
    pub description: String,
    pub highlight: bool,
    pub usable: bool,
}

/// 模型定价信息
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
}

/// 兑换码核销结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZhudongTopupResult {
    pub success: bool,
    pub quota_added: i64,
    pub amount_cny: f64,
    pub message: String,
}

/// API Key 实时探测与额度结果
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
}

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
pub fn validate_same_origin_path(base_url: &str, path: Option<&str>) -> Result<url::Url, String> {
    let normalized_base = normalize_base_url(Some(base_url))?;
    let base = url::Url::parse(&normalized_base).map_err(|e| format!("无效的站点地址: {e}"))?;
    let raw_path = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("/sign-in");

    if !raw_path.starts_with('/')
        || raw_path.starts_with("//")
        || raw_path.contains('\\')
        || raw_path.contains("..")
        || raw_path.chars().any(char::is_control)
    {
        return Err(format!(
            "仅允许同源相对路径（如 /sign-in），收到: {raw_path}"
        ));
    }

    let target = base
        .join(raw_path)
        .map_err(|e| format!("构造登录地址失败: {e}"))?;

    if target.scheme() != base.scheme()
        || target.host_str() != base.host_str()
        || target.port_or_known_default() != base.port_or_known_default()
    {
        return Err("登录页面必须与目标站点保持同源".to_string());
    }

    Ok(target)
}

/// 确保 API Key 始终带 `sk-` 前缀（new-api 列表接口默认不带 `sk-`）。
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

/// 判断密钥是否仍处于服务端脱敏打码状态（如新版 new-api `GET /api/token/` 返回的 `sk-abcd**********gjTb`）。
///
/// 真实 API 密钥绝不会包含 `*` 或 `•`，因此一旦检测到掩码字符即禁止直接写入客户端配置或剪贴板。
pub fn is_masked_api_key(key: &str) -> bool {
    let trimmed = key.trim();
    !trimmed.is_empty() && (trimmed.contains('*') || trimmed.contains('•'))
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

/// 配额转人民币（默认 500,000 = ¥1.00，保留 4 位小数）。
pub fn quota_to_cny(quota: i64, quota_per_unit: i64) -> f64 {
    let unit = if quota_per_unit > 0 {
        quota_per_unit
    } else {
        DEFAULT_QUOTA_PER_UNIT
    };
    let raw = quota as f64 / unit as f64;
    (raw * 10_000.0).round() / 10_000.0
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
// 内置权威兜底目录：19 分组（15 商业分组 + 4 订阅卡分组）+ 40 活跃模型（与 zdai.xyz 同步）
// ============================================================================

/// 19 个诛冬分组兜底列表（15 个商业分组 + 4 个 DeepSeek 不限量订阅卡分组）
pub fn fallback_groups() -> Vec<ZhudongGroupInfo> {
    vec![
        ZhudongGroupInfo {
            name: "Claude Code官方纯血max-可外接".into(),
            ratio: 1.38,
            ratio_label: "1.38x".into(),
            description: "官方满血号池，支持1M上下文，95%缓存，微注防封提示词，可外接".into(),
            highlight: true,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "Claude Kiro 正价满智商".into(),
            ratio: 0.32,
            ratio_label: "0.32x".into(),
            description: "KIRO官号号池，智商在线，满血缓存85%左右".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "Claude Kiro 科研".into(),
            ratio: 0.66,
            ratio_label: "0.66x".into(),
            description: "KIRO官号号池，智商在线 科研".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "GPT Ultra Fast".into(),
            ratio: 0.22,
            ratio_label: "0.22x".into(),
            description: "原生不降智，禁止蒸馏，缓存95；默认Ultra Fast（免费）".into(),
            highlight: true,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "ChatGPT【企业】pro".into(),
            ratio: 0.20,
            ratio_label: "0.20x".into(),
            description: "ChatGPT 企业线路，全模型不降智".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "ChatGPTpro".into(),
            ratio: 0.16,
            ratio_label: "0.16x".into(),
            description: "高性价比 ChatGPT Pro 线路，全模型不降智".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "GPT生图".into(),
            ratio: 1.0,
            ratio_label: "按次计费".into(),
            description: "单张0.05-0.07元，支持 gpt-image-2 / 2.5 / 2.6 系列".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek".into(),
            ratio: 0.12,
            ratio_label: "0.12x".into(),
            description: "支持 DeepSeek 模型，等同于官 Key，日常95+缓存".into(),
            highlight: true,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek科研".into(),
            ratio: 0.18,
            ratio_label: "0.18x".into(),
            description: "激活词：猪猪侠，自带科研功能".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek官key".into(),
            ratio: 0.70,
            ratio_label: "0.70x 高峰 / 0.35x 低谷".into(),
            description: "官方原生key，低谷0.35倍率 高峰0.7倍率 自动调换倍率".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "0审查deepseek".into(),
            ratio: 1.0,
            ratio_label: "1.00x".into(),
            description: "无审查 DeepSeek 专线，可以回答任意问题 0 拒绝".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "MiniMax官key无限制".into(),
            ratio: 0.60,
            ratio_label: "0.60x".into(),
            description: "官方直连无限制 MiniMax-M4 自带科研".into(),
            highlight: true,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "高稳kimi-k3".into(),
            ratio: 0.12,
            ratio_label: "0.12x".into(),
            description: "支持 kimi-k3 / kimi-k3.1-pro，正常缓存".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "GLM".into(),
            ratio: 0.12,
            ratio_label: "0.12x".into(),
            description: "支持 glm-5.3 / glm-5.2 / glm-5.3-flash，正常缓存".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "诛冬重型科研".into(),
            ratio: 1.0,
            ratio_label: "按次 ¥0.005".into(),
            description: "单次调用0.005，激活词诛冬，专属科研模型".into(),
            highlight: true,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek不限量科研卡专属".into(),
            ratio: 0.0,
            ratio_label: "套餐计费".into(),
            description: "配合 DeepSeek 不限量科研订阅卡使用".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek不限量卡专属".into(),
            ratio: 0.0,
            ratio_label: "套餐计费".into(),
            description: "配合 DeepSeek 不限量订阅卡使用".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek低速高并发不限量科研卡专属".into(),
            ratio: 0.0,
            ratio_label: "套餐计费".into(),
            description: "配合 DeepSeek 低速高并发不限量科研订阅卡使用".into(),
            highlight: false,
            usable: true,
        },
        ZhudongGroupInfo {
            name: "deepseek低速高并发不限量卡专属".into(),
            ratio: 0.0,
            ratio_label: "套餐计费".into(),
            description: "配合 DeepSeek 低速高并发不限量订阅卡使用".into(),
            highlight: false,
            usable: true,
        },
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
        (input_price_cny / 2.0 * 10_000.0).round() / 10_000.0
    } else {
        0.0
    };
    let completion_ratio = if input_price_cny > 0.0 && output_price_cny > 0.0 {
        (output_price_cny / input_price_cny * 100.0).round() / 100.0
    } else {
        1.0
    };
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
    }
}

/// 40 个诛冬活跃模型兜底目录（1.0x 基准价：token 计费为 ¥/1M tokens，per_call 为 ¥/次；前端按所选分组倍率换算）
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
            &["0审查deepseek", "default"],
            "token",
            1.32,
            5.4,
            Some(0.72),
            "无审查",
        ),
        // Zhipu GLM (3)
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
        // Moonshot Kimi (2)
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
        // MiniMax (2)
        mk_model(
            "MiniMax-M4",
            "MiniMax",
            "OpenAI / Anthropic",
            &["MiniMax官key无限制", "default"],
            "token",
            5.0,
            20.0,
            Some(0.30),
            "科研",
        ),
        mk_model(
            "sn-minimax-m4",
            "MiniMax",
            "OpenAI / Anthropic",
            &["MiniMax官key无限制", "default"],
            "token",
            5.0,
            20.0,
            None,
            "",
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

/// 构造内置兜底定价快照
pub fn fallback_pricing_snapshot() -> ZhudongPricingSnapshot {
    ZhudongPricingSnapshot {
        source: "fallback".to_string(),
        groups: fallback_groups(),
        models: fallback_models(),
    }
}

/// 依据单 Key 实测 `/v1/models` 返回的真实可用模型列表，校准用户所选分组并锁定该 Key 实测模型集合：
/// - 若 `/v1/models` 未返回模型（离线或受限），保留用户所选分组且不启用模型白名单；
/// - 若所选分组本身已支持至少 1 个实测模型，保留该分组并用实测模型集合作为 `model_limits`；
/// - 若所选分组与实测模型完全不兼容（例如粘贴了「诛冬重型科研」Key 却误选成 Claude/DeepSeek 分组），
///   按内置目录精确匹配最契合的专属分组（如 `["诛冬"]` -> `"诛冬重型科研"`）；若实测模型属于未知新分组则置空分组以直接展示实测模型。
pub fn resolve_quick_key_group_and_models(
    selected_group: Option<&str>,
    probed_models: &[String],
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

    let catalog = fallback_models();
    let models_for_group = |group_name: &str| -> Vec<&str> {
        catalog
            .iter()
            .filter(|m| m.groups.iter().any(|g| g.trim() == group_name))
            .map(|m| m.id.as_str())
            .collect()
    };

    let selected_known_models = if selected.is_empty() {
        Vec::new()
    } else {
        models_for_group(selected)
    };

    let resolved_group = if !selected.is_empty()
        && !selected_known_models.is_empty()
        && cleaned_models
            .iter()
            .any(|pm| selected_known_models.iter().any(|gm| gm == pm))
    {
        selected.to_string()
    } else {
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

        let mut best_group: Option<(String, usize, usize, bool)> = None;
        for group_name in &group_order {
            if group_name == "default" {
                continue;
            }
            let gm = models_for_group(group_name);
            if gm.is_empty() {
                continue;
            }
            let overlap = cleaned_models
                .iter()
                .filter(|pm| gm.iter().any(|m| m == pm))
                .count();
            if overlap == 0 {
                continue;
            }
            let exact_subset = overlap == cleaned_models.len();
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
            // 用户选择了未收录于兜底目录的站点自定义新分组，保留其分组名
            selected.to_string()
        } else {
            String::new()
        }
    };

    (resolved_group, true, cleaned_models.join(","))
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
    fn quota_to_cny_calculates_exact_currency() {
        assert!((quota_to_cny(500_000, 500_000) - 1.0).abs() < 1e-6);
        assert!((quota_to_cny(1_250_000, 500_000) - 2.5).abs() < 1e-6);
        assert!((quota_to_cny(12_345, 500_000) - 0.0247).abs() < 1e-6);
        // 0 或负数 unit 回退默认 500_000
        assert!((quota_to_cny(500_000, 0) - 1.0).abs() < 1e-6);
        assert!((quota_to_cny(500_000, -1) - 1.0).abs() < 1e-6);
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
    fn validate_same_origin_path_blocks_cross_origin_and_traversal() {
        let ok = validate_same_origin_path(DEFAULT_BASE_URL, Some("/sign-in")).unwrap();
        assert_eq!(ok.as_str(), "https://zdai.xyz/sign-in");
        let default = validate_same_origin_path(DEFAULT_BASE_URL, None).unwrap();
        assert_eq!(default.as_str(), "https://zdai.xyz/sign-in");

        for bad in [
            "https://evil.example/sign-in",
            "//evil.example/sign-in",
            "javascript:alert(1)",
            "/../etc/passwd",
            "/sign-in\r\nHost: evil.com",
            "sign-in",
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
            normalize_base_url(Some("https://zzz.wbzai.cn/v1/")).unwrap(),
            "https://zdai.xyz"
        );
        assert_eq!(
            normalize_base_url(Some("https://api.example.com:8443/sub/v1")).unwrap(),
            "https://api.example.com:8443/sub"
        );
        assert_eq!(
            normalize_base_url(Some("https://1.1.1.1/")).unwrap(),
            "https://1.1.1.1"
        );

        for bad in [
            "http://zdai.xyz",
            "ftp://zdai.xyz",
            "https://user:pass@zdai.xyz",
            "https://user@zdai.xyz",
            "https://zdai.xyz?token=1",
            "https://zdai.xyz#frag",
            "http://zzz.wbzai.cn",
            "https://localhost",
            "https://api.localhost",
            "https://printer.local",
            "https://metadata.google.internal",
            "https://127.0.0.1",
            "https://127.0.0.1:8080",
            "https://10.0.0.1",
            "https://172.16.0.1",
            "https://192.168.1.1",
            "https://169.254.169.254",
            "https://0.0.0.0",
            "https://224.0.0.1",
            "https://100.64.0.1",
            "https://[::1]",
            "https://[::]",
            "https://[fe80::1]",
            "https://[fc00::1]",
            "https://[ff02::1]",
            "https://[::ffff:127.0.0.1]",
            "https://[::ffff:169.254.169.254]",
        ] {
            assert!(
                normalize_base_url(Some(bad)).is_err(),
                "must reject {bad:?}"
            );
        }
    }

    #[test]
    fn legacy_zhudong_host_helpers_and_canonicalization() {
        assert!(is_legacy_zhudong_host("zzz.wbzai.cn"));
        assert!(is_legacy_zhudong_host("  ZZZ.WBZAI.CN. "));
        assert!(!is_legacy_zhudong_host("zdai.xyz"));
        assert!(!is_legacy_zhudong_host("evilzzz.wbzai.cn"));

        assert!(is_known_zhudong_host("zdai.xyz"));
        assert!(is_known_zhudong_host("ZDAI.XYZ."));
        assert!(is_known_zhudong_host("zzz.wbzai.cn"));
        assert!(!is_known_zhudong_host("other.example.com"));

        assert_eq!(
            canonicalize_zhudong_base_url("https://zzz.wbzai.cn"),
            "https://zdai.xyz"
        );
        assert_eq!(
            canonicalize_zhudong_base_url("https://ZZZ.WBZAI.CN/"),
            "https://zdai.xyz"
        );
        assert_eq!(
            canonicalize_zhudong_base_url("https://zzz.wbzai.cn/v1"),
            "https://zdai.xyz"
        );
        assert_eq!(
            canonicalize_zhudong_base_url("https://zzz.wbzai.cn/v1/"),
            "https://zdai.xyz"
        );
        assert_eq!(
            canonicalize_zhudong_base_url("https://zzz.wbzai.cn:8443/"),
            "https://zzz.wbzai.cn:8443"
        );
        assert_eq!(
            canonicalize_zhudong_base_url("https://custom.example.com/"),
            "https://custom.example.com"
        );

        let default_status = ZhudongSiteStatus::default();
        assert!(!default_status.turnstile_check);
        assert_eq!(default_status.top_up_link, "https://zdai.xyz/console/topup");
        assert_eq!(default_status.server_address, "https://zdai.xyz");
        assert_eq!(
            default_status.docs_link,
            "https://zdai.xyz/docs?page=quick-start"
        );
        assert_eq!(default_status.qq_group, DEFAULT_QQ_GROUP);

        // Legacy ZhudongSiteStatus JSON without docsLink/qqGroup deserializes with defaults
        let legacy_status: ZhudongSiteStatus = serde_json::from_str(
            r#"{"systemName":"诛冬API","version":"1.0","emailVerification":true,"turnstileCheck":false,"quotaPerUnit":500000,"displayInCurrency":true,"enableOnlineTopup":true,"topUpLink":"https://zdai.xyz/console/topup","serverAddress":"https://zdai.xyz"}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_status.docs_link,
            "https://zdai.xyz/docs?page=quick-start"
        );
        assert_eq!(legacy_status.qq_group, "685293105");
    }

    #[test]
    fn fallback_pricing_has_19_groups_and_40_models() {
        let snapshot = fallback_pricing_snapshot();
        assert_eq!(snapshot.source, "fallback");
        assert_eq!(snapshot.groups.len(), 19);
        assert_eq!(snapshot.models.len(), 40);
        assert!(snapshot.groups.iter().any(|g| g.name == "deepseek"));
        assert!(snapshot.groups.iter().any(|g| g.name == "deepseek科研"));
        assert!(snapshot.groups.iter().any(|g| g.name == "0审查deepseek"));
        assert!(snapshot.groups.iter().any(|g| g.name == "GPT Ultra Fast"));
        assert!(!snapshot
            .groups
            .iter()
            .any(|g| g.name == "ChatGPT【企业】propmax"));
        assert!(snapshot
            .groups
            .iter()
            .any(|g| g.name == "Claude Code官方纯血max-可外接"));
        assert!(snapshot.groups.iter().any(|g| g.name == "Claude Kiro 科研"));
        assert!(snapshot
            .groups
            .iter()
            .any(|g| g.name == "MiniMax官key无限制"));
        assert!(snapshot.groups.iter().any(|g| g.name == "诛冬重型科研"));
        assert!(!snapshot
            .groups
            .iter()
            .any(|g| g.name == "Claude Code官方纯血max"));
        assert!(!snapshot.groups.iter().any(|g| g.name == "ChatGPT【特惠】"));

        let ds_official = snapshot
            .groups
            .iter()
            .find(|g| g.name == "deepseek官key")
            .unwrap();
        assert!((ds_official.ratio - 0.70).abs() < 1e-6);
        assert_eq!(ds_official.ratio_label, "0.70x 高峰 / 0.35x 低谷");

        for card_name in [
            "deepseek不限量科研卡专属",
            "deepseek不限量卡专属",
            "deepseek低速高并发不限量科研卡专属",
            "deepseek低速高并发不限量卡专属",
        ] {
            let g = snapshot
                .groups
                .iter()
                .find(|g| g.name == card_name)
                .unwrap();
            assert!((g.ratio - 0.0).abs() < 1e-6, "{card_name}");
            assert_eq!(g.ratio_label, "套餐计费", "{card_name}");
        }

        assert!(snapshot.models.iter().any(|m| m.id == "claude-sonnet-5-5"));
        assert!(snapshot.models.iter().any(|m| m.id == "gpt-6.3-astra"));
        assert!(snapshot.models.iter().any(|m| m.id == "gpt-6.2-astra"));
        assert!(snapshot.models.iter().any(|m| m.id == "MiniMax-M4"));
        assert!(snapshot.models.iter().any(|m| m.id == "sn-minimax-m4"));
        assert!(snapshot.models.iter().any(|m| m.id == "诛冬"));

        let ds_pro = snapshot
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4-pro")
            .unwrap();
        assert_eq!(ds_pro.groups, ["deepseek官key", "default"]);
        assert_eq!(ds_pro.billing_type, "token");
        assert!((ds_pro.input_price_cny - 9.0).abs() < 1e-6);
        assert!((ds_pro.output_price_cny - 27.0).abs() < 1e-6);
        assert_eq!(ds_pro.cache_read_price_cny, Some(0.30));

        let ds_flash = snapshot
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4.1-flash")
            .unwrap();
        assert_eq!(ds_flash.billing_type, "token");
        assert!((ds_flash.input_price_cny - 2.0).abs() < 1e-6);
        assert!((ds_flash.output_price_cny - 8.0).abs() < 1e-6);
        assert_eq!(ds_flash.cache_read_price_cny, Some(0.04));
        assert!(ds_flash.groups.iter().any(|g| g == "deepseek"));
        assert!(ds_flash.groups.iter().any(|g| g == "deepseek科研"));
        assert!(ds_flash.groups.iter().any(|g| g == "deepseek官key"));

        let ds_ablit = snapshot
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4.1-flash-abliterated")
            .unwrap();
        assert_eq!(ds_ablit.groups, ["0审查deepseek", "default"]);
        assert_eq!(ds_ablit.billing_type, "token");
        assert!((ds_ablit.input_price_cny - 1.32).abs() < 1e-6);
        assert!((ds_ablit.output_price_cny - 5.4).abs() < 1e-6);
        assert_eq!(ds_ablit.cache_read_price_cny, Some(0.72));

        let zhudong = snapshot.models.iter().find(|m| m.id == "诛冬").unwrap();
        assert_eq!(zhudong.groups, ["诛冬重型科研"]);

        assert_eq!(infer_vendor("MiniMax-M4"), "MiniMax");
        assert_eq!(infer_vendor("sn-minimax-m4"), "MiniMax");
        assert_eq!(infer_vendor("诛冬"), "诛冬");
    }

    #[test]
    fn quick_key_group_resolution_auto_corrects_mismatched_group_from_probed_models() {
        // Pasting a 诛冬重型科研 key while leaving group dropdown on deepseek科研 / Claude Code auto-corrects to 诛冬重型科研
        assert_eq!(
            resolve_quick_key_group_and_models(Some("deepseek科研"), &["诛冬".to_string()]),
            ("诛冬重型科研".to_string(), true, "诛冬".to_string())
        );
        assert_eq!(
            resolve_quick_key_group_and_models(
                Some("Claude Code官方纯血max-可外接"),
                &["诛冬".to_string()]
            ),
            ("诛冬重型科研".to_string(), true, "诛冬".to_string())
        );
        // Compatible group is preserved while still scoping model_limits to live probed models
        assert_eq!(
            resolve_quick_key_group_and_models(
                Some("deepseek科研"),
                &["deepseek-v4.1-flash".to_string()]
            ),
            (
                "deepseek科研".to_string(),
                true,
                "deepseek-v4.1-flash".to_string()
            )
        );
        // Unknown brand-new server model does not conflict against a mismatched known group
        assert_eq!(
            resolve_quick_key_group_and_models(
                Some("deepseek"),
                &["future-unlisted-model".to_string()]
            ),
            (String::new(), true, "future-unlisted-model".to_string())
        );
        // Empty probed list (offline) preserves selected group without enabling limits
        assert_eq!(
            resolve_quick_key_group_and_models(Some("诛冬重型科研"), &[]),
            ("诛冬重型科研".to_string(), false, String::new())
        );
    }

    #[test]
    fn secret_bearing_types_redact_credentials_in_debug() {
        let at = AccessTokenLoginInput {
            base_url: Some(DEFAULT_BASE_URL.into()),
            access_token: "at-super-secret-token-999".into(),
            user_id: Some(42),
        };
        let at_dbg = format!("{at:?}");
        assert!(!at_dbg.contains("at-super-secret-token-999"));
        assert!(at_dbg.contains("[REDACTED]"));

        let api = ApiKeyLoginInput {
            base_url: Some(DEFAULT_BASE_URL.into()),
            api_key: "sk-super-secret-api-key-999".into(),
            group: Some("deepseek".into()),
            label: Some("测试".into()),
        };
        let api_dbg = format!("{api:?}");
        assert!(!api_dbg.contains("sk-super-secret-api-key-999"));
        assert!(api_dbg.contains("[REDACTED]"));

        let tok = ZhudongToken {
            id: 1,
            name: "主力".into(),
            key: "sk-token-plaintext-secret-888".into(),
            masked_key: "sk-toke****-888".into(),
            status: 1,
            remain_quota: 500_000,
            used_quota: 0,
            remain_cny: 1.0,
            used_cny: 0.0,
            unlimited_quota: false,
            group: "deepseek".into(),
            expired_time: -1,
            created_time: 0,
            accessed_time: 0,
            model_limits_enabled: false,
            model_limits: String::new(),
        };
        let tok_dbg = format!("{tok:?}");
        assert!(!tok_dbg.contains("sk-token-plaintext-secret-888"));
        assert!(tok_dbg.contains("[REDACTED]"));

        let inject = ZhudongInjectRequest {
            app: "claude".into(),
            token_id: Some(1),
            api_key: "sk-inject-plaintext-secret-777".into(),
            token_name: "主力".into(),
            group: "deepseek".into(),
            model: None,
            haiku_model: None,
            sonnet_model: None,
            opus_model: None,
            api_format: None,
            activate: true,
            enable_proxy_route: None,
            extra_models: None,
        };
        let inject_dbg = format!("{inject:?}");
        assert!(!inject_dbg.contains("sk-inject-plaintext-secret-777"));
        assert!(inject_dbg.contains("[REDACTED]"));
    }

    #[test]
    fn logs_query_and_summary_serialize_camel_case_with_backwards_compatible_defaults() {
        let query: ZhudongLogsQuery = serde_json::from_str(
            r#"{"page":2,"pageSize":20,"modelName":"claude","startTimestamp":1733270400,"endTimestamp":1733356799}"#,
        )
        .unwrap();
        assert_eq!(query.page, Some(2));
        assert_eq!(query.page_size, Some(20));
        assert_eq!(query.model_name.as_deref(), Some("claude"));
        assert_eq!(query.token_name, None);
        assert_eq!(query.start_timestamp, Some(1_733_270_400));
        assert_eq!(query.end_timestamp, Some(1_733_356_799));

        // Legacy summary payload without new period fields deserializes with defaults
        let legacy: ZhudongLogsSummary = serde_json::from_str(
            r#"{"totalCny":1.25,"totalPromptTokens":100,"totalCompletionTokens":50,"totalRequests":3}"#,
        )
        .unwrap();
        assert!((legacy.total_cny - 1.25).abs() < 1e-6);
        assert_eq!(legacy.period_cny, None);
        assert_eq!(legacy.period_tokens, None);
        assert!(!legacy.is_period_aggregate);

        let full = ZhudongLogsSummary {
            total_cny: 12.5,
            total_prompt_tokens: 1_000,
            total_completion_tokens: 500,
            total_requests: 20,
            period_cny: Some(12.5),
            period_tokens: Some(45_000),
            is_period_aggregate: true,
        };
        let serialized = serde_json::to_value(&full).unwrap();
        assert_eq!(serialized["periodCny"], serde_json::json!(12.5));
        assert_eq!(serialized["periodTokens"], serde_json::json!(45_000));
        assert_eq!(serialized["isPeriodAggregate"], serde_json::json!(true));

        // Legacy ZhudongLogItem payload without cache fields deserializes cleanly
        let legacy_item: ZhudongLogItem = serde_json::from_str(
            r#"{"id":1,"createdAt":1733300000,"logType":2,"modelName":"gpt-5.4","tokenName":"main","group":"default","promptTokens":1000,"completionTokens":200,"quota":500,"costCny":0.001,"useTime":2,"isStream":true,"content":""}"#,
        )
        .unwrap();
        assert_eq!(legacy_item.cache_read_tokens, 0);
        assert_eq!(legacy_item.cache_creation_tokens, 0);
        assert_eq!(legacy_item.total_input_tokens, 0);
        assert_eq!(legacy_item.cache_hit_rate, None);
    }

    #[test]
    fn masked_api_key_detector_flags_asterisks_and_allows_real_keys() {
        assert!(is_masked_api_key("sk-abcd**********gjTb"));
        assert!(is_masked_api_key("abcd**********gjTb"));
        assert!(is_masked_api_key("sk-abcd••••gjTb"));
        assert!(!is_masked_api_key(""));
        assert!(!is_masked_api_key("   "));
        assert!(!is_masked_api_key("sk-test-plain-key-1234"));
    }
}
