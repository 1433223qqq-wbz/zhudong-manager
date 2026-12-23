//! 诛冬AI管家 ↔ CC Switch 核心引擎桥接层。
//!
//! 职责：
//! - 查询各 AI 应用当前的诛冬同步状态与官方激活状态
//! - 依据 CC Switch v4.0.47 校验器为 18 款受管应用构造合法的 `settingsConfig` 与 `ProviderMeta`
//! - 幂等原地更新（`zhudong-tok-{id}` / `zhudong-quick-{app}`），避免重复卡片
//! - 一键激活、可选开启本地路由（跨协议调用）、一键切回官方账号，并统一刷新托盘与广播 `provider-switched`

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use std::sync::{Arc, LazyLock};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::app_config::AppType;
use crate::claude_desktop_config::{is_claude_safe_model_id, DEFAULT_PROXY_ROUTES};
use crate::database::{
    is_official_seed_id, CLAUDE_DESKTOP_OFFICIAL_PROVIDER_ID, CODEX_OFFICIAL_PROVIDER_ID,
    GROKBUILD_OFFICIAL_PROVIDER_ID,
};
use crate::live::project::claude::{ClaudeProjection, PROXY_TOKEN_PLACEHOLDER};
use crate::provider::{
    ClaudeDesktopMode, ClaudeDesktopModelRoute, OpenCodeConfigFormat, Provider, ProviderMeta,
};
use crate::services::provider::provider_exists_in_live_config;
use crate::services::ProviderService;
use crate::store::AppState;

use super::store::{PreZhudongRestoreTarget, ZhudongStore};
use super::types::{
    deterministic_provider_id, format_local_secret_stale_error, is_known_zhudong_host,
    is_masked_api_key, local_plaintext_matches_server_prefix, normalize_api_key,
    ZhudongAppSyncStatus, ZhudongBridgedProvider, ZhudongInjectRequest, ZhudongInjectResult,
    ZhudongLegacyMigrationReport, DEFAULT_BASE_URL, LEGACY_ZHUDONG_HOSTS,
};

const CLAUDE_OFFICIAL_SEED_ID: &str = "claude-official";
const GEMINI_OFFICIAL_SEED_ID: &str = "gemini-official";
const AGY_OFFICIAL_SEED_ID: &str = "agy-official";
const KIMI_DEFAULT_CONTEXT_SIZE: u64 = 131_072;
const ZHUDONG_GROUP_TAG_PREFIX: &str = "[zhudong-group:";
const USER_BACKUP_ID_PREFIX: &str = "user-backup-";
const USER_BACKUP_NOTES: &str = "诛冬AI管家在切换前自动备份的原有本地配置（可在专家模式随时切回）";

/// 默认巡检的核心应用清单（不含仅由 Qoder 页单独编辑的 Qoder）
pub const DEFAULT_SYNC_APPS: &[&str] = &[
    "claude",
    "claude-desktop",
    "codex",
    "gemini",
    "opencode",
    "openclaw",
    "hermes",
    "pi",
    "omp",
    "mcode",
    "kimi",
    "dsh",
    "copilot",
    "grokbuild",
    "agy",
    "workbuddy",
    "codebuddy",
    "zcode",
];

fn default_chat_model_for_app(app_type: &AppType) -> &'static str {
    match app_type {
        AppType::Claude | AppType::ClaudeDesktop => "claude-sonnet-5-5",
        AppType::Codex | AppType::GrokBuild => "gpt-6.2-astra",
        AppType::Gemini | AppType::Agy => "gemini-2.5-pro",
        AppType::Dsh => "deepseek-v4.1-flash",
        AppType::Kimi => "kimi-k3.1-pro",
        _ => "claude-sonnet-5-5",
    }
}

/// 按应用与分组推荐默认对话/编程模型（绝不返回生图、语音或工具类非对话模型）
pub fn recommended_model_for(app_type: &AppType, group: &str) -> &'static str {
    let lower = group.to_ascii_lowercase();
    if group.contains("诛冬") || group.contains("重型科研") || group.contains("重型破甲")
    {
        return "诛冬";
    }
    // 非对话专用分组（如 GPT生图 / 语音 / 工具）绝不向对话编程客户端注入非对话模型
    if group.contains("生图")
        || lower.contains("image")
        || lower.contains("tts")
        || lower.contains("asr")
        || lower.contains("tools")
    {
        return default_chat_model_for_app(app_type);
    }
    if lower.contains("minimax") {
        return "MiniMax-M4";
    }
    if lower.contains("deepseek") {
        if lower.contains("官key") || lower.contains("official") {
            return "deepseek-v4-pro";
        }
        if lower.contains("0审查") || lower.contains("无审查") {
            return "deepseek-v4.1-flash-abliterated";
        }
        return "deepseek-v4.1-flash";
    }
    if lower.contains("无审查") || lower.contains("0审查") {
        return "deepseek-v4.1-flash-abliterated";
    }
    if lower.contains("glm") {
        return "glm-5.4";
    }
    if lower.contains("kimi") {
        return "kimi-k3.1-pro";
    }
    if lower.contains("chatgpt") || lower.contains("gpt") {
        if lower.contains("特惠") {
            return "gpt-6.2-sol";
        }
        return "gpt-6.2-astra";
    }
    if lower.contains("claude") {
        return "claude-sonnet-5-5";
    }

    default_chat_model_for_app(app_type)
}

/// 解析标准化接口格式字符串
fn normalize_api_format(app_type: &AppType, raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some("anthropic") => "anthropic",
        Some("openai_chat") => "openai_chat",
        Some("openai_responses") => "openai_responses",
        Some("gemini_native") => "gemini_native",
        _ => match app_type {
            AppType::Claude | AppType::ClaudeDesktop => "anthropic",
            AppType::Codex | AppType::GrokBuild => "openai_responses",
            AppType::Gemini | AppType::Agy => "gemini_native",
            _ => "openai_chat",
        },
    }
}

/// 构造某应用对应的诛冬网关 Endpoint
pub fn endpoint_for_app(base_url: &str, app_type: &AppType, api_format: &str) -> String {
    let root = base_url.trim().trim_end_matches('/');
    match app_type {
        AppType::Claude | AppType::ClaudeDesktop => {
            if api_format == "anthropic" {
                root.to_string()
            } else {
                format!("{root}/v1")
            }
        }
        AppType::Gemini | AppType::Agy => root.to_string(),
        AppType::WorkBuddy => format!("{root}/v1/chat/completions"),
        AppType::Codebuddy => format!("{root}/v1/chat/completions"),
        // OpenCode 的 @ai-sdk/anthropic 追加 `/messages` 而非 `/v1/messages`，因此 Anthropic 与 OpenAI 均需保留 `/v1`
        AppType::OpenCode => {
            if api_format == "gemini_native" {
                root.to_string()
            } else {
                format!("{root}/v1")
            }
        }
        AppType::OpenClaw | AppType::Pi | AppType::Omp | AppType::Kimi => {
            if api_format == "anthropic" || api_format == "gemini_native" {
                root.to_string()
            } else {
                format!("{root}/v1")
            }
        }
        // Dsh / Mcode / Copilot / Hermes / ZCode 在 gemini_native 下回退到 OpenAI 兼容格式，需保留 `/v1`
        AppType::Dsh
        | AppType::Mcode
        | AppType::Copilot
        | AppType::Hermes
        | AppType::ZCode
        | AppType::Codex
        | AppType::GrokBuild => {
            if api_format == "anthropic" {
                root.to_string()
            } else {
                format!("{root}/v1")
            }
        }
        AppType::Qoder => format!("{root}/v1"),
    }
}

fn format_provider_notes(group: &str, token_name: &str) -> String {
    let g = group.trim();
    let label = token_name.trim();
    if g.is_empty() {
        format!("由诛冬AI管家自动桥接 · {label}")
    } else {
        format!("{ZHUDONG_GROUP_TAG_PREFIX}{g}] 由诛冬AI管家自动桥接 · {label}")
    }
}

pub fn extract_group_from_notes(notes: Option<&str>) -> String {
    let Some(text) = notes else {
        return String::new();
    };
    if let Some(start) = text.find(ZHUDONG_GROUP_TAG_PREFIX) {
        let rest = &text[start + ZHUDONG_GROUP_TAG_PREFIX.len()..];
        if let Some(end) = rest.find(']') {
            return rest[..end].trim().to_string();
        }
    }
    String::new()
}

fn host_of_url(raw: &str) -> Option<String> {
    url::Url::parse(raw.trim()).ok().and_then(|u| {
        u.host_str()
            .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
            .filter(|h| !h.is_empty())
    })
}

fn is_zhudong_host(host: &str, active_base_host: Option<&str>) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if is_known_zhudong_host(&normalized) {
        return true;
    }
    active_base_host
        .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
        .is_some_and(|target| !target.is_empty() && normalized == target)
}

fn url_matches_zhudong_host(raw: &str, active_base_host: Option<&str>) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed
        .host_str()
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
    else {
        return false;
    };
    if is_known_zhudong_host(&host) {
        // 已知诛冬公网域名仅匹配标准 443/80 端口，避免将同域名自定义端口的独立服务（如 :9455）误判为诛冬主站路线
        return parsed.port().is_none();
    }
    active_base_host.is_some_and(|active| host.eq_ignore_ascii_case(active))
}

fn is_codebuddy_zhudong_entry(entry: &Value, active_base_host: Option<&str>) -> bool {
    entry
        .get("vendor")
        .and_then(Value::as_str)
        .is_some_and(|v| v.trim() == "诛冬API")
        || entry
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|u| url_matches_zhudong_host(u, active_base_host))
}

fn legacy_zhudong_url_regex() -> &'static regex::Regex {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        let hosts = LEGACY_ZHUDONG_HOSTS
            .iter()
            .copied()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join("|");
        regex::Regex::new(&format!(
            r#"(?i)(?:https://(?:{hosts})(?::443)?|http://(?:{hosts})(?::80)?)\.?(?P<tail>$|[/?#"'\s,)\]}};])"#
        ))
        .expect("valid legacy zhudong host regex")
    });
    &RE
}

fn str_contains_legacy_zhudong_url(input: &str) -> bool {
    legacy_zhudong_url_regex().is_match(input)
}

fn rewrite_legacy_zhudong_urls_in_str(input: &str) -> (String, bool) {
    let re = legacy_zhudong_url_regex();
    let replacement = format!("{DEFAULT_BASE_URL}${{tail}}");
    match re.replace_all(input, replacement.as_str()) {
        Cow::Borrowed(_) => (input.to_string(), false),
        Cow::Owned(rewritten) => {
            let changed = rewritten != input;
            (rewritten, changed)
        }
    }
}

/// 递归将 JSON 值（含嵌套对象、数组及 Codex/GrokBuild 的 TOML 字符串）中的历史诛冬域名改写为现役域名。
pub(crate) fn rewrite_legacy_zhudong_urls_in_value(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let (rewritten, changed) = rewrite_legacy_zhudong_urls_in_str(text);
            if changed {
                *text = rewritten;
            }
            changed
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                if rewrite_legacy_zhudong_urls_in_value(item) {
                    changed = true;
                }
            }
            changed
        }
        Value::Object(map) => {
            let mut changed = false;
            for val in map.values_mut() {
                if rewrite_legacy_zhudong_urls_in_value(val) {
                    changed = true;
                }
            }
            changed
        }
        _ => false,
    }
}

fn is_bare_zhudong_v1_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    is_known_zhudong_host(host) && parsed.path().trim_end_matches('/') == "/v1"
}

fn normalize_workbuddy_zhudong_urls_in_settings(settings: &mut Value) -> bool {
    let target = format!("{DEFAULT_BASE_URL}/v1/chat/completions");
    let mut changed = false;
    if let Some(Value::String(url)) = settings.get_mut("url") {
        if is_bare_zhudong_v1_url(url) {
            *url = target.clone();
            changed = true;
        }
    }
    if let Some(models) = settings.get_mut("models").and_then(Value::as_array_mut) {
        for model in models {
            if let Some(Value::String(url)) = model.get_mut("url") {
                if is_bare_zhudong_v1_url(url) {
                    *url = target.clone();
                    changed = true;
                }
            }
        }
    }
    changed
}

/// 若该供应商包含可迁移的旧域名（默认端口 `zzz.wbzai.cn`）或旧版 WorkBuddy 裸 `/v1` 地址，
/// 返回改写后的完整 `Provider`；否则返回 `None`。
///
/// `provider_uses_legacy_domain` 与 `migrate_legacy_domain_providers` 共用此函数，
/// 确保「待迁移横幅提示」与「一键迁移实际执行」100% 口径一致。
fn rewrite_provider_for_legacy_migration(
    app_type: &AppType,
    provider: &Provider,
) -> Option<Provider> {
    if *app_type == AppType::Qoder || provider.id.starts_with(USER_BACKUP_ID_PREFIX) {
        return None;
    }

    let mut updated = provider.clone();
    let mut changed = false;

    if let Some(website) = updated.website_url.as_mut() {
        let (rewritten, url_changed) = rewrite_legacy_zhudong_urls_in_str(website);
        if url_changed {
            *website = rewritten;
            changed = true;
        }
    }

    if let Some(meta) = updated.meta.as_mut() {
        let has_legacy_ep = meta.custom_endpoints.iter().any(|(k, v)| {
            str_contains_legacy_zhudong_url(k) || str_contains_legacy_zhudong_url(&v.url)
        });
        if has_legacy_ep {
            let mut next_endpoints = HashMap::with_capacity(meta.custom_endpoints.len());
            for (key, mut ep) in meta.custom_endpoints.drain() {
                let (new_key, key_changed) = rewrite_legacy_zhudong_urls_in_str(&key);
                let (new_url, url_changed) = rewrite_legacy_zhudong_urls_in_str(&ep.url);
                if key_changed || url_changed {
                    changed = true;
                }
                ep.url = new_url;
                next_endpoints.entry(new_key).or_insert(ep);
            }
            meta.custom_endpoints = next_endpoints;
        }
        if let Some(url) = meta.usage_script.as_mut().and_then(|s| s.base_url.as_mut()) {
            let (rewritten, url_changed) = rewrite_legacy_zhudong_urls_in_str(url);
            if url_changed {
                *url = rewritten;
                changed = true;
            }
        }
    }

    if rewrite_legacy_zhudong_urls_in_value(&mut updated.settings_config) {
        changed = true;
    }

    if *app_type == AppType::WorkBuddy
        && normalize_workbuddy_zhudong_urls_in_settings(&mut updated.settings_config)
    {
        changed = true;
    }

    changed.then_some(updated)
}

fn provider_uses_legacy_domain(app_type: &AppType, provider: &Provider) -> bool {
    rewrite_provider_for_legacy_migration(app_type, provider).is_some()
}

fn extract_primary_model(app_type: &AppType, provider: &Provider) -> Option<String> {
    let settings = &provider.settings_config;
    let pick = |val: Option<&Value>| {
        val.and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    match app_type {
        AppType::Claude | AppType::ClaudeDesktop => pick(settings.pointer("/env/ANTHROPIC_MODEL"))
            .or_else(|| pick(settings.pointer("/env/ANTHROPIC_DEFAULT_SONNET_MODEL"))),
        AppType::Codex => settings
            .get("config")
            .and_then(Value::as_str)
            .and_then(|cfg| {
                cfg.trim_start_matches('\u{feff}')
                    .parse::<toml::Value>()
                    .ok()
            })
            .and_then(|doc| {
                doc.get("model")
                    .and_then(toml::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }),
        AppType::Gemini => pick(settings.pointer("/env/GEMINI_MODEL"))
            .or_else(|| pick(settings.pointer("/config/model/name"))),
        AppType::Agy => pick(settings.pointer("/gateway/defaultModel"))
            .or_else(|| {
                settings
                    .pointer("/gateway/models")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| pick(settings.pointer("/config/model/name"))),
        AppType::GrokBuild => settings
            .get("config")
            .and_then(Value::as_str)
            .and_then(crate::grok_config::extract_model_config)
            .map(|cfg| cfg.model.trim().to_string())
            .filter(|s| !s.is_empty()),
        AppType::OpenCode | AppType::Mcode | AppType::Dsh | AppType::ZCode => settings
            .get("models")
            .and_then(Value::as_object)
            .and_then(|map| map.keys().next())
            .map(|k| k.trim().to_string())
            .filter(|s| !s.is_empty()),
        AppType::Kimi => settings
            .get("models")
            .and_then(Value::as_object)
            .and_then(|map| {
                map.iter().next().and_then(|(k, v)| {
                    pick(v.get("model")).or_else(|| {
                        let raw = k.split_once('/').map_or(k.as_str(), |(_, m)| m).trim();
                        (!raw.is_empty()).then(|| raw.to_string())
                    })
                })
            }),
        AppType::OpenClaw
        | AppType::Hermes
        | AppType::Pi
        | AppType::Omp
        | AppType::Copilot
        | AppType::WorkBuddy => settings
            .get("models")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|m| pick(m.get("id")).or_else(|| pick(m.get("name")))),
        AppType::Codebuddy => {
            let trimmed = provider.id.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        AppType::Qoder => None,
    }
}

fn is_zhudong_managed_provider(provider: &Provider) -> bool {
    if provider.id.starts_with(USER_BACKUP_ID_PREFIX) {
        return false;
    }
    provider.id.starts_with("zhudong-")
        || provider.notes.as_deref().is_some_and(|n| {
            n.contains(ZHUDONG_GROUP_TAG_PREFIX) || n.contains("由诛冬AI管家自动桥接")
        })
}

fn is_zhudong_provider(app_type: &AppType, provider: &Provider, base_host: Option<&str>) -> bool {
    if provider.id.starts_with(USER_BACKUP_ID_PREFIX) {
        return false;
    }
    if is_zhudong_managed_provider(provider) {
        return true;
    }
    if provider
        .website_url
        .as_deref()
        .is_some_and(|u| url_matches_zhudong_host(u, base_host))
    {
        return true;
    }
    let (base_url, _) = provider.resolve_usage_credentials(app_type);
    url_matches_zhudong_host(&base_url, base_host)
}

fn collect_models(primary: &str, extra: Option<&[String]>) -> Vec<String> {
    let mut models = Vec::new();
    let p = primary.trim();
    if !p.is_empty() {
        models.push(p.to_string());
    }
    if let Some(extras) = extra {
        for m in extras {
            let trimmed = m.trim();
            if !trimmed.is_empty() && !models.iter().any(|existing| existing == trimmed) {
                models.push(trimmed.to_string());
            }
        }
    }
    models
}

fn official_seed_id_for_app(app_type: &AppType) -> Option<&'static str> {
    match app_type {
        AppType::Claude => Some(CLAUDE_OFFICIAL_SEED_ID),
        AppType::ClaudeDesktop => Some(CLAUDE_DESKTOP_OFFICIAL_PROVIDER_ID),
        AppType::Codex => Some(CODEX_OFFICIAL_PROVIDER_ID),
        AppType::Gemini => Some(GEMINI_OFFICIAL_SEED_ID),
        AppType::GrokBuild => Some(GROKBUILD_OFFICIAL_PROVIDER_ID),
        _ => None,
    }
}

fn is_official_provider_entry(app_type: &AppType, id: &str, provider: &Provider) -> bool {
    provider.has_official_category()
        || official_seed_id_for_app(app_type) == Some(id)
        || is_official_seed_id(id)
        || (*app_type == AppType::Agy
            && crate::services::provider::agy_direct::is_official(provider))
}

fn validate_bridge_field(field_name: &str, value: &str) -> Result<(), String> {
    if value.chars().any(char::is_control) {
        return Err(format!("{field_name} 包含非法控制字符"));
    }
    let lower = value.to_ascii_lowercase();
    if lower.contains("${") || lower.contains("{env:") || lower.contains("{file:") {
        return Err(format!("{field_name} 包含不安全的动态引用语法"));
    }
    Ok(())
}

fn contains_bare_env_var(value: &str) -> bool {
    value
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'$' && (w[1].is_ascii_alphabetic() || w[1] == b'_'))
}

fn validate_pi_field(field_name: &str, value: &str) -> Result<(), String> {
    if contains_bare_env_var(value) || value.starts_with('!') {
        return Err(format!("{field_name} 包含 Pi 不允许的环境变量或命令语法"));
    }
    Ok(())
}

/// 构建目标应用的完整 `Provider` 结构体（含 `settingsConfig`、`ProviderMeta` 与确定性 ID）。
///
/// 返回 `(provider, needs_proxy_route, config_summary)`。
pub fn build_bridged_provider(
    app_type: &AppType,
    base_url: &str,
    request: &ZhudongInjectRequest,
) -> Result<(Provider, bool, String), String> {
    if matches!(app_type, AppType::Qoder) {
        return Err(
            "Qoder CLI 需在 Qoder 专属模型页直接编辑，暂不支持通用供应商表注入".to_string(),
        );
    }

    let api_key = normalize_api_key(&request.api_key);
    if api_key.is_empty() {
        return Err("API Key 不能为空".to_string());
    }
    if is_masked_api_key(&api_key) {
        return Err(
            "检测到脱敏密钥（含 * 号），已阻止写入客户端配置；请刷新密钥列表或重新登录后重试"
                .to_string(),
        );
    }
    if let Some(expected_prefix) = request
        .key_prefix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !local_plaintext_matches_server_prefix(&api_key, expected_prefix) {
            return Err(format_local_secret_stale_error(expected_prefix));
        }
    }

    let group = request.group.trim();
    let token_name = request.token_name.trim();
    let api_format = normalize_api_format(app_type, request.api_format.as_deref());
    let endpoint = endpoint_for_app(base_url, app_type, api_format);
    let primary_model = request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| recommended_model_for(app_type, group))
        .to_string();
    let all_models = collect_models(&primary_model, request.extra_models.as_deref());

    validate_bridge_field("API Key", &api_key)?;
    validate_bridge_field("令牌名称", token_name)?;
    validate_bridge_field("分组名称", group)?;
    validate_bridge_field("接口地址", &endpoint)?;
    validate_bridge_field("主模型", &primary_model)?;
    if let Some(extras) = request.extra_models.as_deref() {
        for extra in extras {
            let trimmed = extra.trim();
            if !trimmed.is_empty() {
                validate_bridge_field("附加模型", trimmed)?;
            }
        }
    }
    if let Some(haiku) = request
        .haiku_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_bridge_field("Haiku 模型", haiku)?;
    }
    if let Some(sonnet) = request
        .sonnet_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_bridge_field("Sonnet 模型", sonnet)?;
    }
    if let Some(opus) = request
        .opus_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_bridge_field("Opus 模型", opus)?;
    }
    if matches!(app_type, AppType::Pi) {
        validate_pi_field("API Key", &api_key)?;
        validate_pi_field("接口地址", &endpoint)?;
        for model in &all_models {
            validate_pi_field("模型名称", model)?;
        }
    }

    let provider_name = if token_name.is_empty() {
        if group.is_empty() {
            "诛冬API".to_string()
        } else {
            format!("诛冬API · {group}")
        }
    } else if token_name.contains("诛冬") {
        token_name.to_string()
    } else {
        format!("诛冬 · {token_name}")
    };

    // CodeBuddy 以 provider_id 作为 models.json 中的真实模型 ID，须使用清洗后的 primary_model
    let provider_id = if matches!(app_type, AppType::Codebuddy) {
        let clean_model: String = primary_model
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if clean_model.is_empty() {
            return Err("CodeBuddy 模型 ID 不能为空".to_string());
        }
        clean_model
    } else {
        deterministic_provider_id(app_type.as_str(), request.token_id)
    };

    let mut meta = ProviderMeta {
        common_config_enabled: matches!(
            app_type,
            AppType::Claude | AppType::Codex | AppType::Gemini
        )
        .then_some(true),
        ..Default::default()
    };
    let mut needs_proxy_route = request.enable_proxy_route.unwrap_or(false);

    let settings_config: Value = match app_type {
        AppType::Claude => {
            let mut env = Map::new();
            env.insert("ANTHROPIC_BASE_URL".into(), json!(endpoint));
            env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(api_key));
            env.insert("ANTHROPIC_MODEL".into(), json!(primary_model));
            let haiku = request
                .haiku_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&primary_model);
            let sonnet = request
                .sonnet_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&primary_model);
            let opus = request
                .opus_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&primary_model);
            env.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), json!(haiku));
            env.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".into(), json!(sonnet));
            env.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".into(), json!(opus));
            meta.api_format = Some(api_format.to_string());
            if api_format != "anthropic" {
                needs_proxy_route = true;
            }
            json!({ "env": env })
        }

        AppType::ClaudeDesktop => {
            let mut env = Map::new();
            env.insert("ANTHROPIC_BASE_URL".into(), json!(endpoint));
            env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(api_key));
            env.insert("ANTHROPIC_MODEL".into(), json!(primary_model));
            if let Some(haiku) = request
                .haiku_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                env.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), json!(haiku));
            }
            if let Some(sonnet) = request
                .sonnet_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                env.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".into(), json!(sonnet));
            }
            if let Some(opus) = request
                .opus_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                env.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".into(), json!(opus));
            }

            let tier_models: Vec<String> = [
                Some(primary_model.as_str()),
                request.sonnet_model.as_deref(),
                request.opus_model.as_deref(),
                request.haiku_model.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

            let use_direct = !needs_proxy_route
                && api_format == "anthropic"
                && tier_models.iter().all(|m| is_claude_safe_model_id(m));

            if use_direct {
                meta.claude_desktop_mode = Some(ClaudeDesktopMode::Direct);
                meta.api_format = Some("anthropic".to_string());
                meta.claude_desktop_model_routes = tier_models
                    .into_iter()
                    .map(|m| {
                        let route = ClaudeDesktopModelRoute {
                            model: m.clone(),
                            label_override: None,
                            supports_1m: None,
                        };
                        (m, route)
                    })
                    .collect();
            } else {
                needs_proxy_route = true;
                meta.claude_desktop_mode = Some(ClaudeDesktopMode::Proxy);
                meta.api_format = Some(api_format.to_string());
                let mut routes = HashMap::new();
                for route in DEFAULT_PROXY_ROUTES {
                    let upstream = match route.env_key {
                        "ANTHROPIC_DEFAULT_SONNET_MODEL" => request
                            .sonnet_model
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&primary_model),
                        "ANTHROPIC_DEFAULT_OPUS_MODEL" => request
                            .opus_model
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&primary_model),
                        "ANTHROPIC_DEFAULT_HAIKU_MODEL" => request
                            .haiku_model
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&primary_model),
                        _ => &primary_model,
                    };
                    routes.insert(
                        route.route_id.to_string(),
                        ClaudeDesktopModelRoute {
                            model: upstream.to_string(),
                            label_override: Some(upstream.to_string()),
                            supports_1m: None,
                        },
                    );
                }
                meta.claude_desktop_model_routes = routes;
            }
            json!({ "env": env })
        }

        AppType::Codex => {
            let wire_api = match api_format {
                "openai_chat" => "chat",
                "anthropic" => "anthropic",
                _ => "responses",
            };
            if api_format != "openai_responses" {
                meta.api_format = Some(api_format.to_string());
                needs_proxy_route = true;
            }
            let safe_name = provider_name
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>();
            let name_toml = toml_edit::Value::from(safe_name.as_str()).to_string();
            let model_toml = toml_edit::Value::from(primary_model.as_str()).to_string();
            let endpoint_toml = toml_edit::Value::from(endpoint.as_str()).to_string();
            let wire_toml = toml_edit::Value::from(wire_api).to_string();

            let config_toml = format!(
                "model_provider = \"custom\"\n\
model = {model_toml}\n\
model_reasoning_effort = \"high\"\n\
disable_response_storage = true\n\
\n\
[model_providers.custom]\n\
name = {name_toml}\n\
base_url = {endpoint_toml}\n\
wire_api = {wire_toml}\n\
requires_openai_auth = true\n"
            );
            let catalog_models: Vec<Value> =
                all_models.iter().map(|m| json!({ "model": m })).collect();
            json!({
                "auth": {
                    "OPENAI_API_KEY": api_key,
                },
                "config": config_toml,
                "modelCatalog": {
                    "models": catalog_models,
                },
            })
        }

        AppType::Gemini => {
            let mut env = Map::new();
            env.insert("GEMINI_API_KEY".into(), json!(api_key));
            env.insert("GOOGLE_GEMINI_BASE_URL".into(), json!(endpoint));
            if !primary_model.is_empty() {
                env.insert("GEMINI_MODEL".into(), json!(primary_model));
            }
            json!({ "env": env })
        }

        AppType::Agy => {
            let mut env = Map::new();
            env.insert("GEMINI_API_KEY".into(), json!(api_key));
            env.insert("GOOGLE_GEMINI_BASE_URL".into(), json!(endpoint));
            let wire_protocol = if api_format == "gemini_native" {
                "genai"
            } else {
                "openai"
            };
            let clean_models: Vec<String> = all_models
                .iter()
                .map(|m| {
                    m.trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                })
                .filter(|m| !m.is_empty())
                .collect();
            let clean_default: String = primary_model
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            json!({
                "env": env,
                "gateway": {
                    "wireProtocol": wire_protocol,
                    "models": clean_models,
                    "defaultModel": clean_default,
                }
            })
        }

        AppType::GrokBuild => {
            let clean_primary_model = primary_model.trim();
            let profile_key = format!("zhudong-{clean_primary_model}");
            let profile_key_toml = toml_edit::Value::from(profile_key.as_str()).to_string();
            let model_toml = toml_edit::Value::from(clean_primary_model).to_string();
            let name_toml = toml_edit::Value::from(provider_name.as_str()).to_string();
            let endpoint_toml = toml_edit::Value::from(endpoint.as_str()).to_string();
            let key_toml = toml_edit::Value::from(api_key.as_str()).to_string();
            let api_backend = match api_format {
                "openai_chat" => "chat_completions",
                "openai_responses" => crate::grok_config::DEFAULT_API_BACKEND,
                _ => {
                    needs_proxy_route = true;
                    crate::grok_config::DEFAULT_API_BACKEND
                }
            };
            if api_format != "openai_responses" {
                meta.api_format = Some(api_format.to_string());
            }
            let backend_toml = toml_edit::Value::from(api_backend).to_string();
            json!({
                "config": format!(
                    "[models]\ndefault = {profile_key_toml}\n\n[model.{profile_key_toml}]\nmodel = {model_toml}\nbase_url = {endpoint_toml}\nname = {name_toml}\napi_key = {key_toml}\napi_backend = {backend_toml}\ncontext_window = {}\n",
                    crate::grok_config::DEFAULT_CONTEXT_WINDOW,
                )
            })
        }

        AppType::OpenCode => {
            let npm = match api_format {
                "anthropic" => "@ai-sdk/anthropic",
                "openai_responses" => "@ai-sdk/openai",
                "gemini_native" => "@ai-sdk/google",
                _ => "@ai-sdk/openai-compatible",
            };
            let mut models_map = Map::new();
            for m in &all_models {
                models_map.insert(m.clone(), json!({ "name": m }));
            }
            json!({
                "npm": npm,
                "name": provider_name,
                "options": {
                    "baseURL": endpoint,
                    "apiKey": api_key,
                },
                "models": models_map,
            })
        }

        AppType::OpenClaw => {
            let api = match api_format {
                "anthropic" => "anthropic-messages",
                "openai_responses" => "openai-responses",
                "gemini_native" => "google-generative-ai",
                _ => "openai-completions",
            };
            let models_arr: Vec<Value> = all_models
                .iter()
                .map(|m| json!({ "id": m, "name": m }))
                .collect();
            json!({
                "baseUrl": endpoint,
                "apiKey": api_key,
                "api": api,
                "models": models_arr,
            })
        }

        AppType::Hermes => {
            let api_mode = match api_format {
                "anthropic" => "anthropic_messages",
                "openai_responses" => "codex_responses",
                _ => "chat_completions",
            };
            let models_arr: Vec<Value> = all_models
                .iter()
                .map(|m| json!({ "id": m, "name": m }))
                .collect();
            json!({
                "name": provider_name,
                "base_url": endpoint,
                "api_key": api_key,
                "api_mode": api_mode,
                "models": models_arr,
            })
        }

        AppType::Pi => {
            let api = match api_format {
                "anthropic" => "anthropic-messages",
                "openai_responses" => "openai-responses",
                "gemini_native" => "google-generative-ai",
                _ => "openai-completions",
            };
            let models_arr: Vec<Value> = all_models
                .iter()
                .map(|m| json!({ "id": m, "name": m }))
                .collect();
            json!({
                "name": provider_name,
                "baseUrl": endpoint,
                "apiKey": api_key,
                "api": api,
                "models": models_arr,
            })
        }

        AppType::Omp => {
            let api = match api_format {
                "anthropic" => "anthropic-messages",
                "openai_responses" => "openai-responses",
                "gemini_native" => "google-generative-ai",
                _ => "openai-completions",
            };
            let models_arr: Vec<Value> = all_models
                .iter()
                .map(|m| json!({ "id": m, "name": m }))
                .collect();
            json!({
                "baseUrl": endpoint,
                "apiKey": api_key,
                "api": api,
                "models": models_arr,
            })
        }

        AppType::Mcode | AppType::Dsh => {
            let api = match api_format {
                "anthropic" => "anthropic-messages",
                "openai_responses" => "openai-responses",
                _ => "openai-completions",
            };
            let mut models_map = Map::new();
            for m in &all_models {
                models_map.insert(m.clone(), json!({ "name": m }));
            }
            json!({
                "name": provider_name,
                "kind": "custom",
                "enabled": true,
                "api": api,
                "options": {
                    "baseURL": endpoint,
                    "apiKey": api_key,
                },
                "models": models_map,
            })
        }

        AppType::Kimi => {
            let kimi_type = match api_format {
                "anthropic" => "anthropic",
                "openai_responses" => "openai_responses",
                "gemini_native" => "google-genai",
                _ => "openai",
            };
            // Kimi 模型键必须带 `<provider_id>/` 命名空间前缀，防止与其他供应商冲突
            let mut models_map = Map::new();
            for m in &all_models {
                models_map.insert(
                    format!("{provider_id}/{m}"),
                    json!({
                        "model": m,
                        "max_context_size": KIMI_DEFAULT_CONTEXT_SIZE,
                        "capabilities": ["tool_use"],
                    }),
                );
            }
            json!({
                "provider": {
                    "type": kimi_type,
                    "base_url": endpoint,
                    "api_key": api_key,
                },
                "models": models_map,
            })
        }

        AppType::Copilot => {
            let mut provider_node = Map::new();
            match api_format {
                "anthropic" => {
                    provider_node.insert("type".into(), json!("anthropic"));
                }
                "openai_responses" => {
                    provider_node.insert("type".into(), json!("openai"));
                    provider_node.insert("wireApi".into(), json!("responses"));
                }
                _ => {
                    provider_node.insert("type".into(), json!("openai"));
                    provider_node.insert("wireApi".into(), json!("completions"));
                }
            }
            provider_node.insert("baseUrl".into(), json!(endpoint));
            provider_node.insert("apiKey".into(), json!(api_key));
            let models_arr: Vec<Value> = all_models.iter().map(|m| json!({ "id": m })).collect();
            json!({
                "provider": provider_node,
                "models": models_arr,
            })
        }

        AppType::WorkBuddy => {
            let models_arr: Vec<Value> = all_models
                .iter()
                .map(|m| {
                    let lower = m.to_ascii_lowercase();
                    let supports_images = lower.contains("claude")
                        || lower.contains("gpt")
                        || lower.contains("gemini")
                        || lower.contains("kimi")
                        || lower.contains("glm");
                    let supports_reasoning = lower.contains("claude")
                        || lower.contains("gpt")
                        || lower.contains("deepseek")
                        || lower.contains("gemini")
                        || lower.contains("kimi")
                        || lower.contains("glm")
                        || lower.contains("o1")
                        || lower.contains("o3")
                        || lower.contains("o4");
                    json!({
                        "id": m,
                        "supportsToolCall": true,
                        "supportsImages": supports_images,
                        "supportsReasoning": supports_reasoning,
                        "useCustomProtocol": false,
                    })
                })
                .collect();
            json!({
                "vendor": provider_name,
                "url": endpoint,
                "apiKey": api_key,
                "models": models_arr,
            })
        }

        AppType::Codebuddy => {
            json!({
                "name": provider_name,
                "vendor": "诛冬API",
                "url": endpoint,
                "apiKey": api_key,
                "api": "openai-completions",
            })
        }

        AppType::ZCode => {
            let kind = match api_format {
                "anthropic" => "anthropic",
                "openai_responses" => "openai",
                _ => "openai-compatible",
            };
            let mut models_map = Map::new();
            for m in &all_models {
                models_map.insert(m.clone(), json!({}));
            }
            json!({
                "name": provider_name,
                "kind": kind,
                "options": {
                    "baseURL": endpoint,
                    "apiKey": api_key,
                },
                "models": models_map,
            })
        }

        AppType::Qoder => unreachable!(),
    };

    let mut provider = Provider::with_id(
        provider_id,
        provider_name,
        settings_config,
        Some(base_url.to_string()),
    );
    provider.category = Some("custom".to_string());
    provider.notes = Some(format_provider_notes(group, token_name));
    provider.icon = Some("zhudong".to_string());
    provider.icon_color = Some("#b45309".to_string());
    provider.meta = Some(meta);

    let summary = format!(
        "{} · {} · {} ({})",
        app_type.display_name(),
        endpoint,
        primary_model,
        if group.is_empty() { "default" } else { group }
    );

    Ok((provider, needs_proxy_route, summary))
}

/// 查询各应用与诛冬API 的桥接同步状态
pub fn get_apps_sync_status(
    state: &AppState,
    base_url: &str,
    apps: Option<Vec<String>>,
) -> Result<Vec<ZhudongAppSyncStatus>, String> {
    let target_apps: Vec<AppType> = match apps {
        Some(list) if !list.is_empty() => {
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                let parsed = AppType::from_str(&item).map_err(|e| e.to_string())?;
                if parsed != AppType::Qoder {
                    out.push(parsed);
                }
            }
            out
        }
        _ => DEFAULT_SYNC_APPS
            .iter()
            .filter_map(|id| AppType::from_str(id).ok())
            .collect(),
    };

    let base_host = host_of_url(base_url);
    let mut results = Vec::with_capacity(target_apps.len());

    for app_type in target_apps {
        let spec = app_type.spec();
        let providers = match ProviderService::list(state, app_type.clone()) {
            Ok(map) => map,
            Err(err) => {
                log::warn!(
                    "[ZhudongBridge] 读取 {} 供应商列表失败，跳过: {err}",
                    app_type.as_str()
                );
                Default::default()
            }
        };
        let current_id = ProviderService::current(state, app_type.clone()).unwrap_or_default();
        let active_provider = if current_id.is_empty() {
            None
        } else {
            providers.get(&current_id)
        };
        let is_official_active = active_provider
            .is_some_and(|p| is_official_provider_entry(&app_type, &current_id, p))
            || (!current_id.is_empty()
                && (official_seed_id_for_app(&app_type) == Some(current_id.as_str())
                    || is_official_seed_id(&current_id)));

        let mut zhudong_providers = Vec::new();
        for (id, p) in &providers {
            if !is_zhudong_provider(&app_type, p, base_host.as_deref()) {
                continue;
            }
            let in_live_config = if spec.additive {
                provider_exists_in_live_config(&app_type, id).unwrap_or_else(|_| {
                    p.meta
                        .as_ref()
                        .and_then(|m| m.live_config_managed)
                        .unwrap_or(false)
                })
            } else {
                current_id == *id
            };
            let is_active = if spec.additive {
                in_live_config
            } else {
                current_id == *id
            };
            let (resolved_base, _) = p.resolve_usage_credentials(&app_type);
            let endpoint = {
                let trimmed = resolved_base.trim();
                if trimmed.is_empty() {
                    p.website_url
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    Some(trimmed.to_string())
                }
            };
            let uses_legacy_domain = provider_uses_legacy_domain(&app_type, p);
            let model = extract_primary_model(&app_type, p);
            zhudong_providers.push(ZhudongBridgedProvider {
                id: id.clone(),
                name: p.name.clone(),
                group: extract_group_from_notes(p.notes.as_deref()),
                is_active,
                in_live_config,
                api_format: p.meta.as_ref().and_then(|m| m.api_format.clone()),
                endpoint,
                uses_legacy_domain,
                model,
            });
        }

        let has_zhudong_provider = !zhudong_providers.is_empty();
        let has_legacy_domain = zhudong_providers.iter().any(|p| p.uses_legacy_domain);
        let is_active = zhudong_providers.iter().any(|p| p.is_active);
        let active_provider_id = if !current_id.is_empty() {
            Some(current_id.clone())
        } else if spec.additive {
            zhudong_providers
                .iter()
                .find(|p| p.in_live_config)
                .map(|p| p.id.clone())
        } else {
            None
        };
        let active_provider_name = active_provider.map(|p| p.name.clone()).or_else(|| {
            active_provider_id
                .as_deref()
                .and_then(|id| providers.get(id).map(|p| p.name.clone()))
        });

        results.push(ZhudongAppSyncStatus {
            app: app_type.as_str().to_string(),
            additive: spec.additive,
            supports_local_proxy: spec.local_proxy || spec.route_mode,
            has_zhudong_provider,
            is_active,
            active_provider_id,
            active_provider_name,
            is_official_active,
            zhudong_providers,
            has_legacy_domain,
        });
    }

    Ok(results)
}

/// 将所有受管应用中仍指向已退役旧域名（`zzz.wbzai.cn`）的诛冬供应商配置无损迁移至现役域名（`zdai.xyz`）。
///
/// - 绝不触碰 `user-backup-*` 备份卡片与第三方中转站配置
/// - 单条更新失败时不中断其余应用与供应商迁移，完整记录在 `errors` 中
pub fn migrate_legacy_domain_providers(state: &AppState) -> ZhudongLegacyMigrationReport {
    let mut report = ZhudongLegacyMigrationReport::default();

    for app_id in DEFAULT_SYNC_APPS {
        let Ok(app_type) = AppType::from_str(app_id) else {
            continue;
        };
        if app_type == AppType::Qoder {
            continue;
        }
        let providers = match ProviderService::list(state, app_type.clone()) {
            Ok(map) => map,
            Err(err) => {
                log::warn!(
                    "[ZhudongBridge] 域名迁移读取 {} 供应商列表失败，跳过: {err}",
                    app_type.as_str()
                );
                continue;
            }
        };

        for (provider_id, provider) in providers {
            if provider_id.starts_with(USER_BACKUP_ID_PREFIX)
                || !is_zhudong_provider(&app_type, &provider, Some("zdai.xyz"))
            {
                continue;
            }

            let Some(updated) = rewrite_provider_for_legacy_migration(&app_type, &provider) else {
                continue;
            };

            match ProviderService::update(
                state,
                app_type.clone(),
                Some(provider_id.as_str()),
                updated,
            ) {
                Ok(_) => {
                    report.migrated_count += 1;
                    let app_str = app_type.as_str();
                    if !report.migrated_apps.iter().any(|a| a == app_str) {
                        report.migrated_apps.push(app_str.to_string());
                    }
                    log::info!(
                        "[ZhudongBridge] 已将旧域名供应商迁移至 {DEFAULT_BASE_URL}: app={app_str}, id={provider_id}"
                    );
                }
                Err(err) => {
                    report.failed_count += 1;
                    let msg = format!("{}/{}: {err}", app_type.as_str(), provider_id);
                    log::warn!("[ZhudongBridge] 旧域名供应商迁移失败: {msg}");
                    report.errors.push(msg);
                }
            }
        }
    }

    report
}

/// 广播 `provider-switched` 与 `zhudong-synced`，并按需刷新托盘（与 `tray.rs` / `commands/profile.rs` 载荷形状完全一致）。
/// 绝不在 Tokio async worker 上同步读取设备模式文件或争用 SQLite DB 锁。
pub async fn notify_provider_switched(
    app: &AppHandle,
    state: &AppState,
    app_type: &AppType,
    provider_id: &str,
    refresh_tray: bool,
) {
    let state_clone = state.clone();
    let app_type_clone = app_type.clone();
    let (proxy_enabled, auto_failover_enabled) = tauri::async_runtime::spawn_blocking(move || {
        let proxy_enabled = crate::mode::current::is_proxy(&app_type_clone);
        let (_, auto_failover_enabled) = state_clone.db.get_proxy_flags_sync(&app_type_clone);
        (proxy_enabled, auto_failover_enabled)
    })
    .await
    .unwrap_or((false, false));

    let event_data = json!({
        "appType": app_type.as_str(),
        "proxyEnabled": proxy_enabled,
        "autoFailoverEnabled": auto_failover_enabled,
        "providerId": provider_id,
    });
    if let Err(err) = app.emit("provider-switched", event_data.clone()) {
        log::warn!("[ZhudongBridge] 广播 provider-switched 失败: {err}");
    }
    if let Err(err) = app.emit("zhudong-synced", event_data) {
        log::warn!("[ZhudongBridge] 广播 zhudong-synced 失败: {err}");
    }
    if refresh_tray {
        crate::tray::refresh_tray_menu(app);
    }
}

struct UserBackupCandidate {
    backup_id: String,
    name: String,
    settings_config: Value,
    meta: Option<ProviderMeta>,
    base_url: Option<String>,
    api_key: Option<String>,
}

fn deterministic_backup_id(app: &str, fingerprint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(app.as_bytes());
    hasher.update(b":");
    hasher.update(fingerprint.as_bytes());
    let digest = hasher.finalize();
    let hex8 = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    format!("{USER_BACKUP_ID_PREFIX}{app}-{hex8}")
}

fn backup_card_name(app_type: &AppType, base_url: Option<&str>) -> String {
    if let Some(host) = base_url.and_then(host_of_url) {
        format!("原配置备份 ({host})")
    } else {
        format!("原配置备份 ({})", app_type.display_name())
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

fn normalize_url_for_cmp(url: Option<&str>) -> String {
    url.unwrap_or("").trim().trim_end_matches('/').to_string()
}

fn json_non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn json_is_truthy(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(text)) => matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        _ => false,
    }
}

fn merge_existing_provider_fields(app_type: &AppType, existing: &Provider, updated: &mut Provider) {
    updated.created_at = existing.created_at;
    updated.sort_index = existing.sort_index;
    updated.in_failover_queue = existing.in_failover_queue;

    let new_meta = updated.meta.take().unwrap_or_default();
    let merged_meta = match existing.meta.clone() {
        Some(mut prev) => {
            prev.api_format = new_meta.api_format;
            if matches!(app_type, AppType::ClaudeDesktop) {
                prev.claude_desktop_mode = new_meta.claude_desktop_mode;
                prev.claude_desktop_model_routes = new_meta.claude_desktop_model_routes;
            }
            if prev.common_config_enabled.is_none() {
                prev.common_config_enabled = new_meta.common_config_enabled;
            }
            prev
        }
        None => new_meta,
    };
    updated.meta = Some(merged_meta);
}

fn user_backup_row_matches(
    app_type: &AppType,
    provider: &Provider,
    candidate: &UserBackupCandidate,
) -> bool {
    if let Some(expected_key) = candidate
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (row_base, row_key) = provider.resolve_usage_credentials(app_type);
        return row_key.trim() == expected_key
            && normalize_url_for_cmp(Some(&row_base))
                == normalize_url_for_cmp(candidate.base_url.as_deref());
    }
    if matches!(app_type, AppType::Claude) {
        return ClaudeProjection::of(&provider.settings_config)
            == ClaudeProjection::of(&candidate.settings_config);
    }
    provider.settings_config == candidate.settings_config
}

fn upsert_user_backup_card(
    state: &AppState,
    app_type: &AppType,
    candidate: UserBackupCandidate,
) -> Result<String, String> {
    let existing_rows = state
        .db
        .get_provider_rows(app_type)
        .map_err(|e| e.to_string())?
        .readable;
    let current_id = ProviderService::current(state, app_type.clone())
        .ok()
        .filter(|id| !id.is_empty());

    // 优先复用当前正在使用的非诛冬、非官方卡片（免生成重复备份卡）
    if let Some(cur_id) = current_id.as_deref() {
        if let Some(cur_provider) = existing_rows.get(cur_id) {
            if !is_zhudong_managed_provider(cur_provider)
                && !is_official_provider_entry(app_type, cur_id, cur_provider)
                && user_backup_row_matches(app_type, cur_provider, &candidate)
            {
                return Ok(cur_id.to_string());
            }
        }
    }

    // 命中同确定性 backup_id：仅在内容变化时原地刷新
    if let Some(existing) = existing_rows.get(&candidate.backup_id) {
        if !is_zhudong_managed_provider(existing)
            && !is_official_provider_entry(app_type, &existing.id, existing)
        {
            if existing.settings_config != candidate.settings_config {
                let mut updated = existing.clone();
                updated.settings_config = candidate.settings_config;
                if candidate.meta.is_some() {
                    updated.meta = candidate.meta;
                }
                state
                    .db
                    .save_provider(app_type, &updated)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(candidate.backup_id);
        }
    }

    // 命中任意已有的非诛冬、非官方卡片（同密钥 + 同网关）时直接复用
    for (id, provider) in &existing_rows {
        if is_zhudong_managed_provider(provider)
            || is_official_provider_entry(app_type, id, provider)
        {
            continue;
        }
        if user_backup_row_matches(app_type, provider, &candidate) {
            return Ok(id.clone());
        }
    }

    let mut card = Provider::with_id(
        candidate.backup_id.clone(),
        candidate.name,
        candidate.settings_config,
        None,
    );
    card.category = Some("custom".to_string());
    card.notes = Some(USER_BACKUP_NOTES.to_string());
    card.meta = candidate.meta;
    state
        .db
        .save_provider(app_type, &card)
        .map_err(|e| e.to_string())?;
    log::info!(
        "[ZhudongBridge] 已自动备份用户原有本地配置: app={}, backup_id={}",
        app_type.as_str(),
        card.id
    );
    Ok(card.id)
}

fn backup_claude_live(state: &AppState, store: &ZhudongStore, base_host: Option<&str>) -> bool {
    let Ok(live) = crate::services::provider::read_live_settings(AppType::Claude) else {
        return false;
    };
    let mut proj = ClaudeProjection::of(&live);
    proj.env
        .retain(|_, v| !v.as_str().is_some_and(|s| s.trim().is_empty()));
    proj.exclusive
        .retain(|_, v| !v.as_str().is_some_and(|s| s.trim().is_empty()));

    for key in [
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_API_KEY",
        "OPENROUTER_API_KEY",
        "OPENAI_API_KEY",
    ] {
        if proj.env.get(key).and_then(Value::as_str) == Some(PROXY_TOKEN_PLACEHOLDER) {
            return false;
        }
    }

    let gw_base_url = json_non_empty_str(proj.env.get("ANTHROPIC_BASE_URL"))
        .or_else(|| json_non_empty_str(proj.top.get("apiBaseUrl")));
    if gw_base_url
        .as_deref()
        .and_then(host_of_url)
        .is_some_and(|h| is_zhudong_host(&h, base_host))
    {
        return false;
    }

    let api_key = json_non_empty_str(proj.env.get("ANTHROPIC_AUTH_TOKEN"))
        .or_else(|| json_non_empty_str(proj.env.get("ANTHROPIC_API_KEY")))
        .or_else(|| json_non_empty_str(proj.env.get("AWS_BEARER_TOKEN_BEDROCK")))
        .or_else(|| json_non_empty_str(proj.top.get("apiKey")));
    let has_top_credential = [
        "apiKeyHelper",
        "apiBaseUrl",
        "apiKey",
        "awsAuthRefresh",
        "awsCredentialExport",
        "gcpAuthRefresh",
    ]
    .iter()
    .any(|k| json_non_empty_str(proj.top.get(*k)).is_some());
    let has_cloud_env = proj.env.iter().any(|(k, v)| {
        (k.starts_with("AWS_")
            || k.starts_with("VERTEX_REGION_")
            || matches!(
                k.as_str(),
                "CLOUD_ML_REGION" | "GOOGLE_APPLICATION_CREDENTIALS"
            ))
            && json_non_empty_str(Some(v)).is_some()
    });
    let has_protocol_selector = crate::live::floor::CLAUDE_PROTOCOL_SELECTORS
        .iter()
        .any(|k| json_is_truthy(proj.env.get(*k)));

    if gw_base_url.is_none()
        && api_key.is_none()
        && !has_top_credential
        && !has_cloud_env
        && !has_protocol_selector
    {
        return false;
    }

    let settings_config = crate::live::project::claude::store_into_row(&json!({}), &proj);
    let fingerprint = match (gw_base_url.as_deref(), api_key.as_deref()) {
        (Some(u), Some(k)) => format!("{u}|{k}"),
        (Some(u), None) => format!("{u}|{settings_config}"),
        (None, Some(k)) => format!("|{k}"),
        (None, None) => settings_config.to_string(),
    };
    let backup_id = deterministic_backup_id(AppType::Claude.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::Claude, gw_base_url.as_deref());
    let candidate = UserBackupCandidate {
        backup_id,
        name,
        settings_config,
        meta: None,
        base_url: gw_base_url,
        api_key,
    };
    match upsert_user_backup_card(state, &AppType::Claude, candidate) {
        Ok(provider_id) => {
            if let Err(err) = store.set_pre_zhudong_restore_if_absent(
                AppType::Claude.as_str(),
                PreZhudongRestoreTarget::Provider { provider_id },
            ) {
                log::warn!("[ZhudongBridge] 记录 Claude 还原目标失败: {err}");
            }
            true
        }
        Err(err) => {
            log::warn!("[ZhudongBridge] 备份 Claude 本地配置失败: {err}");
            false
        }
    }
}

fn backup_codex_live(state: &AppState, store: &ZhudongStore, base_host: Option<&str>) -> bool {
    let Ok(live) = crate::codex_config::read_codex_live_settings() else {
        return false;
    };
    let config_text = live.get("config").and_then(Value::as_str).unwrap_or("");
    if config_text.trim().is_empty() {
        return false;
    }
    let auth_val = live.get("auth");
    if auth_val
        .and_then(crate::codex_config::extract_codex_auth_api_key)
        .as_deref()
        == Some(PROXY_TOKEN_PLACEHOLDER)
        || crate::codex_config::extract_codex_experimental_bearer_token(config_text).as_deref()
            == Some(PROXY_TOKEN_PLACEHOLDER)
        || crate::codex_config::codex_config_has_official_proxy_route(config_text)
        || crate::services::provider::codex_direct::routes_official_to_proxy(&state.db, config_text)
    {
        return false;
    }

    let Ok(doc) = config_text
        .trim_start_matches('\u{feff}')
        .parse::<toml::Value>()
    else {
        return false;
    };
    let active_table_base_url = doc
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .and_then(|active| {
            doc.get("model_providers")?
                .get(active)?
                .get("base_url")?
                .as_str()
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let top_base_url = doc
        .get("openai_base_url")
        .or_else(|| doc.get("base_url"))
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(gw_base_url) = active_table_base_url.or(top_base_url) else {
        return false;
    };
    let Some(host) = host_of_url(gw_base_url) else {
        return false;
    };
    if is_zhudong_host(&host, base_host) || is_loopback_host(&host) {
        return false;
    }

    let clean_auth_key = auth_val
        .and_then(crate::codex_config::extract_codex_auth_api_key)
        .filter(|k| k != PROXY_TOKEN_PLACEHOLDER);
    let bearer_token = crate::codex_config::extract_codex_experimental_bearer_token(config_text)
        .filter(|k| k != PROXY_TOKEN_PLACEHOLDER);

    let auth_json = match clean_auth_key.as_deref() {
        Some(key) => json!({ "OPENAI_API_KEY": key }),
        None => json!({}),
    };
    let settings_config = json!({
        "auth": auth_json,
        "config": config_text,
    });
    if crate::codex_config::validate_config_toml(config_text).is_err() {
        return false;
    }

    let effective_key = clean_auth_key.or(bearer_token);
    let fingerprint = match effective_key.as_deref() {
        Some(k) => format!("{gw_base_url}|{k}"),
        None => format!("{gw_base_url}|{config_text}"),
    };
    let backup_id = deterministic_backup_id(AppType::Codex.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::Codex, Some(gw_base_url));
    let mut check_provider = Provider::with_id(
        backup_id.clone(),
        name.clone(),
        settings_config.clone(),
        None,
    );
    check_provider.category = Some("custom".to_string());
    if let Err(err) = crate::services::provider::codex_direct::preflight(&state.db, &check_provider)
    {
        log::warn!("[ZhudongBridge] 跳过未通过预检的 Codex 本地配置备份: {err}");
        return false;
    }

    let candidate = UserBackupCandidate {
        backup_id,
        name,
        settings_config,
        meta: None,
        base_url: Some(gw_base_url.to_string()),
        api_key: effective_key,
    };
    match upsert_user_backup_card(state, &AppType::Codex, candidate) {
        Ok(provider_id) => {
            if let Err(err) = store.set_pre_zhudong_restore_if_absent(
                AppType::Codex.as_str(),
                PreZhudongRestoreTarget::Provider { provider_id },
            ) {
                log::warn!("[ZhudongBridge] 记录 Codex 还原目标失败: {err}");
            }
            true
        }
        Err(err) => {
            log::warn!("[ZhudongBridge] 备份 Codex 本地配置失败: {err}");
            false
        }
    }
}

fn backup_gemini_live(state: &AppState, store: &ZhudongStore, base_host: Option<&str>) -> bool {
    let Ok(raw_env) = crate::gemini_config::read_gemini_env() else {
        return false;
    };
    let floor_env: BTreeMap<String, String> = raw_env
        .into_iter()
        .filter(|(k, v)| crate::live::floor::gemini_floor_env(k) && !v.trim().is_empty())
        .map(|(k, v)| (k, v.trim().to_string()))
        .collect();

    let has_third_party = [
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "GOOGLE_GEMINI_BASE_URL",
        "GOOGLE_GENAI_USE_VERTEXAI",
    ]
    .iter()
    .any(|k| floor_env.contains_key(*k));
    if !has_third_party {
        return false;
    }
    if floor_env.get("GEMINI_API_KEY").map(String::as_str) == Some(PROXY_TOKEN_PLACEHOLDER)
        || floor_env.get("GOOGLE_API_KEY").map(String::as_str) == Some(PROXY_TOKEN_PLACEHOLDER)
    {
        return false;
    }
    let gw_base_url = floor_env.get("GOOGLE_GEMINI_BASE_URL").cloned();
    if gw_base_url
        .as_deref()
        .and_then(host_of_url)
        .is_some_and(|h| is_zhudong_host(&h, base_host))
    {
        return false;
    }

    let model_name = {
        let settings_path = crate::gemini_config::get_gemini_settings_path();
        if settings_path.exists() {
            crate::config::read_json_file::<Value>(&settings_path)
                .ok()
                .and_then(|v| json_non_empty_str(v.pointer("/model/name")))
        } else {
            None
        }
    };
    let env_json: Map<String, Value> = floor_env
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    let settings_config = match model_name {
        Some(name) => json!({ "env": env_json, "config": { "model": { "name": name } } }),
        None => json!({ "env": env_json }),
    };
    if crate::gemini_config::validate_gemini_settings(&settings_config).is_err() {
        return false;
    }

    let api_key = floor_env
        .get("GEMINI_API_KEY")
        .or_else(|| floor_env.get("GOOGLE_API_KEY"))
        .cloned();
    let fingerprint = match (gw_base_url.as_deref(), api_key.as_deref()) {
        (Some(u), Some(k)) => format!("{u}|{k}"),
        (Some(u), None) => format!("{u}|{settings_config}"),
        (None, Some(k)) => format!("|{k}"),
        (None, None) => settings_config.to_string(),
    };
    let backup_id = deterministic_backup_id(AppType::Gemini.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::Gemini, gw_base_url.as_deref());
    let strict_ok = crate::gemini_config::validate_gemini_settings_strict(&settings_config).is_ok();
    let candidate = UserBackupCandidate {
        backup_id,
        name,
        settings_config,
        meta: None,
        base_url: gw_base_url,
        api_key,
    };
    match upsert_user_backup_card(state, &AppType::Gemini, candidate) {
        Ok(provider_id) => {
            if strict_ok {
                if let Err(err) = store.set_pre_zhudong_restore_if_absent(
                    AppType::Gemini.as_str(),
                    PreZhudongRestoreTarget::Provider { provider_id },
                ) {
                    log::warn!("[ZhudongBridge] 记录 Gemini 还原目标失败: {err}");
                }
            }
            true
        }
        Err(err) => {
            log::warn!("[ZhudongBridge] 备份 Gemini 本地配置失败: {err}");
            false
        }
    }
}

fn build_claude_desktop_backup_card(
    base_url: &str,
    api_key: &str,
    models: &[String],
) -> Option<UserBackupCandidate> {
    let base_url = base_url.trim();
    let api_key = api_key.trim();
    if base_url.is_empty()
        || api_key.is_empty()
        || api_key == PROXY_TOKEN_PLACEHOLDER
        || base_url.contains("/claude-desktop")
    {
        return None;
    }
    let clean_models: Vec<String> = models
        .iter()
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .collect();
    let mut env = Map::new();
    env.insert("ANTHROPIC_BASE_URL".into(), json!(base_url));
    env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(api_key));
    if let Some(first) = clean_models.first() {
        env.insert("ANTHROPIC_MODEL".into(), json!(first));
    }
    let settings_config = json!({ "env": env });

    let mut meta = ProviderMeta {
        api_format: Some("anthropic".to_string()),
        ..Default::default()
    };
    if clean_models.iter().all(|m| is_claude_safe_model_id(m)) {
        meta.claude_desktop_mode = Some(ClaudeDesktopMode::Direct);
        meta.claude_desktop_model_routes = clean_models
            .iter()
            .map(|m| {
                (
                    m.clone(),
                    ClaudeDesktopModelRoute {
                        model: m.clone(),
                        label_override: None,
                        supports_1m: None,
                    },
                )
            })
            .collect();
    } else {
        meta.claude_desktop_mode = Some(ClaudeDesktopMode::Proxy);
        let primary = clean_models
            .first()
            .map(String::as_str)
            .unwrap_or("claude-sonnet-5-5");
        let mut routes = HashMap::new();
        for route in DEFAULT_PROXY_ROUTES {
            routes.insert(
                route.route_id.to_string(),
                ClaudeDesktopModelRoute {
                    model: primary.to_string(),
                    label_override: Some(primary.to_string()),
                    supports_1m: None,
                },
            );
        }
        meta.claude_desktop_model_routes = routes;
    }

    let fingerprint = format!("{base_url}|{api_key}");
    let backup_id = deterministic_backup_id(AppType::ClaudeDesktop.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::ClaudeDesktop, Some(base_url));
    let mut check_provider = Provider::with_id(
        backup_id.clone(),
        name.clone(),
        settings_config.clone(),
        None,
    );
    check_provider.category = Some("custom".to_string());
    check_provider.meta = Some(meta.clone());
    if let Err(err) = crate::claude_desktop_config::validate_provider(&check_provider) {
        log::warn!("[ZhudongBridge] 跳过未通过校验的 Claude Desktop 备份快照: {err}");
        return None;
    }
    Some(UserBackupCandidate {
        backup_id,
        name,
        settings_config,
        meta: Some(meta),
        base_url: Some(base_url.to_string()),
        api_key: Some(api_key.to_string()),
    })
}

fn backup_claude_desktop_live(
    state: &AppState,
    store: &ZhudongStore,
    base_host: Option<&str>,
) -> bool {
    let snap = match crate::claude_desktop_config::read_live_external_snapshot() {
        Ok(Some(snap)) => snap,
        Ok(None) => return false,
        Err(err) => {
            log::debug!("[ZhudongBridge] 读取 Claude Desktop live 快照跳过: {err}");
            return false;
        }
    };

    let mut backed_up = false;
    let is_zhudong_url = |url: Option<&str>| {
        url.and_then(host_of_url)
            .is_some_and(|h| is_zhudong_host(&h, base_host))
    };

    // Case 1: 外部自定义 profile（applied_id != PROFILE_ID）
    if snap.applied_is_external_profile {
        if let Some(applied_id) = snap
            .applied_profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !is_zhudong_url(snap.active_base_url.as_deref()) {
                let target = PreZhudongRestoreTarget::DesktopExternal {
                    applied_id: applied_id.to_string(),
                    normal_mode: snap.normal_deployment_mode.clone(),
                    threep_mode: snap.threep_deployment_mode.clone(),
                };
                if let Err(err) =
                    store.set_pre_zhudong_restore_if_absent(AppType::ClaudeDesktop.as_str(), target)
                {
                    log::warn!("[ZhudongBridge] 记录 Claude Desktop 外部还原目标失败: {err}");
                }
                backed_up = true;

                // 同步存一份 SQLite 兜底卡片
                if let (Some(url), Some(key)) = (
                    snap.active_base_url.as_deref(),
                    snap.active_api_key.as_deref(),
                ) {
                    if let Some(candidate) =
                        build_claude_desktop_backup_card(url, key, &snap.active_models)
                    {
                        if let Err(err) =
                            upsert_user_backup_card(state, &AppType::ClaudeDesktop, candidate)
                        {
                            log::warn!(
                                "[ZhudongBridge] 保存 Claude Desktop 外部配置兜底卡片失败: {err}"
                            );
                        }
                    }
                }
            }
        }
    } else if let (Some(url), Some(key)) = (
        snap.active_base_url.as_deref(),
        snap.active_api_key.as_deref(),
    ) {
        // Case 3: 非外部 profile，但当前 live profile 带有非诛冬第三方密钥
        if !is_zhudong_url(Some(url)) {
            if let Some(candidate) = build_claude_desktop_backup_card(url, key, &snap.active_models)
            {
                match upsert_user_backup_card(state, &AppType::ClaudeDesktop, candidate) {
                    Ok(provider_id) => {
                        let _ = store.set_pre_zhudong_restore_if_absent(
                            AppType::ClaudeDesktop.as_str(),
                            PreZhudongRestoreTarget::Provider { provider_id },
                        );
                        backed_up = true;
                    }
                    Err(err) => {
                        log::warn!("[ZhudongBridge] 保存 Claude Desktop 备份卡片失败: {err}");
                    }
                }
            }
        }
    }

    // Case 2: 旧版企业网关凭据（非诛冬、非代理占位符）
    if let (Some(url), Some(key)) = (
        snap.legacy_enterprise_base_url.as_deref(),
        snap.legacy_enterprise_api_key.as_deref(),
    ) {
        if !is_zhudong_url(Some(url)) {
            if let Some(candidate) = build_claude_desktop_backup_card(url, key, &snap.active_models)
            {
                match upsert_user_backup_card(state, &AppType::ClaudeDesktop, candidate) {
                    Ok(provider_id) => {
                        let _ = store.set_pre_zhudong_restore_if_absent(
                            AppType::ClaudeDesktop.as_str(),
                            PreZhudongRestoreTarget::Provider { provider_id },
                        );
                        backed_up = true;
                    }
                    Err(err) => {
                        log::warn!(
                            "[ZhudongBridge] 保存 Claude Desktop 旧版企业网关备份卡片失败: {err}"
                        );
                    }
                }
            }
        }
    }

    backed_up
}

fn backup_grokbuild_live(state: &AppState, store: &ZhudongStore, base_host: Option<&str>) -> bool {
    let Ok(mut settings) = crate::grok_config::read_grok_live_settings() else {
        return false;
    };
    let config_text = settings
        .get("config")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if crate::grok_config::is_official_live_config(&config_text)
        || crate::grok_config::has_proxy_placeholder(&config_text, PROXY_TOKEN_PLACEHOLDER)
    {
        return false;
    }
    let Some(model_cfg) = crate::grok_config::extract_model_config(&config_text) else {
        return false;
    };
    if model_cfg.api_key.as_deref() == Some(PROXY_TOKEN_PLACEHOLDER) {
        return false;
    }
    if host_of_url(&model_cfg.base_url).is_some_and(|h| is_zhudong_host(&h, base_host)) {
        return false;
    }
    if crate::grok_config::strip_grok_mcp_servers_from_settings(&mut settings).is_err() {
        return false;
    }
    let clean_toml = settings.get("config").and_then(Value::as_str).unwrap_or("");
    if crate::grok_config::validate_config_toml(clean_toml).is_err() {
        return false;
    }

    let fingerprint = match model_cfg.api_key.as_deref() {
        Some(k) => format!("{}|{k}", model_cfg.base_url),
        None => format!("{}|{clean_toml}", model_cfg.base_url),
    };
    let backup_id = deterministic_backup_id(AppType::GrokBuild.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::GrokBuild, Some(&model_cfg.base_url));
    let candidate = UserBackupCandidate {
        backup_id,
        name,
        settings_config: settings,
        meta: None,
        base_url: Some(model_cfg.base_url),
        api_key: model_cfg.api_key,
    };
    match upsert_user_backup_card(state, &AppType::GrokBuild, candidate) {
        Ok(provider_id) => {
            if let Err(err) = store.set_pre_zhudong_restore_if_absent(
                AppType::GrokBuild.as_str(),
                PreZhudongRestoreTarget::Provider { provider_id },
            ) {
                log::warn!("[ZhudongBridge] 记录 Grok Build 还原目标失败: {err}");
            }
            true
        }
        Err(err) => {
            log::warn!("[ZhudongBridge] 备份 Grok Build 本地配置失败: {err}");
            false
        }
    }
}

fn backup_agy_live(state: &AppState, store: &ZhudongStore, base_host: Option<&str>) -> bool {
    let Ok(Some(settings)) = crate::agy_config::read_gateway_settings_including_disabled() else {
        return false;
    };
    let env = settings.get("env").and_then(Value::as_object);
    let Some(api_key) = json_non_empty_str(env.and_then(|e| e.get("GEMINI_API_KEY"))) else {
        return false;
    };
    let Some(gw_base_url) = json_non_empty_str(env.and_then(|e| e.get("GOOGLE_GEMINI_BASE_URL")))
    else {
        return false;
    };
    if api_key == PROXY_TOKEN_PLACEHOLDER {
        return false;
    }
    if host_of_url(&gw_base_url).is_some_and(|h| is_zhudong_host(&h, base_host)) {
        return false;
    }
    if crate::gemini_config::validate_gemini_settings(&settings).is_err() {
        return false;
    }

    let fingerprint = format!("{gw_base_url}|{api_key}");
    let backup_id = deterministic_backup_id(AppType::Agy.as_str(), &fingerprint);
    let name = backup_card_name(&AppType::Agy, Some(&gw_base_url));
    let mut check_provider =
        Provider::with_id(backup_id.clone(), name.clone(), settings.clone(), None);
    check_provider.category = Some("custom".to_string());
    if crate::services::provider::agy_direct::projection(&check_provider).is_err() {
        return false;
    }

    let candidate = UserBackupCandidate {
        backup_id,
        name,
        settings_config: settings,
        meta: None,
        base_url: Some(gw_base_url),
        api_key: Some(api_key),
    };
    match upsert_user_backup_card(state, &AppType::Agy, candidate) {
        Ok(provider_id) => {
            if let Err(err) = store.set_pre_zhudong_restore_if_absent(
                AppType::Agy.as_str(),
                PreZhudongRestoreTarget::Provider { provider_id },
            ) {
                log::warn!("[ZhudongBridge] 记录 Antigravity 还原目标失败: {err}");
            }
            true
        }
        Err(err) => {
            log::warn!("[ZhudongBridge] 备份 Antigravity 本地配置失败: {err}");
            false
        }
    }
}

fn backup_hermes_live(store: &ZhudongStore, base_host: Option<&str>) {
    let Ok(Some(model_cfg)) = crate::hermes_config::get_model_config() else {
        return;
    };
    if model_cfg
        .provider
        .as_deref()
        .is_some_and(|p| p.starts_with("zhudong-"))
    {
        return;
    }
    if model_cfg
        .base_url
        .as_deref()
        .and_then(host_of_url)
        .is_some_and(|h| is_zhudong_host(&h, base_host))
    {
        return;
    }
    if model_cfg.provider.is_none() && model_cfg.default.is_none() && model_cfg.base_url.is_none() {
        return;
    }
    let target = PreZhudongRestoreTarget::HermesModel {
        provider: model_cfg.provider,
        default: model_cfg.default,
        base_url: model_cfg.base_url,
    };
    if let Err(err) = store.set_pre_zhudong_restore_if_absent(AppType::Hermes.as_str(), target) {
        log::warn!("[ZhudongBridge] 记录 Hermes 原有默认模型失败: {err}");
    }
}

fn backup_kimi_live(store: &ZhudongStore) {
    let Ok(Some(dm)) = crate::kimi_config::read_default_model() else {
        return;
    };
    let trimmed = dm.trim();
    if trimmed.is_empty() || trimmed.starts_with("zhudong-") {
        return;
    }
    let target = PreZhudongRestoreTarget::KimiDefaultModel {
        default_model: trimmed.to_string(),
    };
    if let Err(err) = store.set_pre_zhudong_restore_if_absent(AppType::Kimi.as_str(), target) {
        log::warn!("[ZhudongBridge] 记录 Kimi 原有默认模型失败: {err}");
    }
}

/// 在覆盖本地客户端配置前自动备份用户原有的第三方密钥与还原目标。
///
/// - 代理模式或 live 含 `PROXY_MANAGED` 占位符时跳过（避免误备份代理契约）
/// - 即使当前激活卡已是诛冬，若用户在磁盘手动写入了新的非诛冬第三方密钥，仍为其生成 `user-backup-*` 卡片
/// - `pre_zhudong_restore` 仅在缺失时写入，确保诛冬 Key A -> Key B 切换不覆盖用户原还原目标
fn backup_live_before_zhudong_inject(
    state: &AppState,
    store: &ZhudongStore,
    app_type: &AppType,
    base_url: &str,
) {
    let base_host = host_of_url(base_url);
    let base_host_ref = base_host.as_deref();

    let current_id = ProviderService::current(state, app_type.clone()).unwrap_or_default();
    let current_provider = if current_id.is_empty() {
        None
    } else {
        state
            .db
            .get_provider_by_id(&current_id, app_type)
            .ok()
            .flatten()
    };
    let current_is_zhudong = current_provider
        .as_ref()
        .is_some_and(|p| is_zhudong_provider(app_type, p, base_host_ref));

    let record_current_provider_if_eligible = || {
        if !current_is_zhudong {
            if let Some(cur) = current_provider.as_ref() {
                if !is_official_provider_entry(app_type, &cur.id, cur) {
                    let _ = store.set_pre_zhudong_restore_if_absent(
                        app_type.as_str(),
                        PreZhudongRestoreTarget::Provider {
                            provider_id: cur.id.clone(),
                        },
                    );
                }
            }
        }
    };

    if (app_type.spec().route_mode && crate::mode::current::is_proxy(app_type))
        || state.proxy_service.live_has_proxy_placeholder(app_type)
    {
        record_current_provider_if_eligible();
        return;
    }

    let live_backed_up = match app_type {
        AppType::Claude => backup_claude_live(state, store, base_host_ref),
        AppType::Codex => backup_codex_live(state, store, base_host_ref),
        AppType::Gemini => backup_gemini_live(state, store, base_host_ref),
        AppType::ClaudeDesktop => backup_claude_desktop_live(state, store, base_host_ref),
        AppType::GrokBuild => backup_grokbuild_live(state, store, base_host_ref),
        AppType::Agy => backup_agy_live(state, store, base_host_ref),
        AppType::Hermes => {
            backup_hermes_live(store, base_host_ref);
            return;
        }
        AppType::Kimi => {
            backup_kimi_live(store);
            return;
        }
        _ => return,
    };

    // 若 live 文件暂缺，但数据库当前激活着一张非诛冬、非官方的卡片，仍记录其为关闭时的还原目标
    if !live_backed_up {
        record_current_provider_if_eligible();
    }
}

/// 向目标应用幂等注入或更新诛冬供应商，按需激活与启用/退出本地路由。
pub async fn inject_provider(
    app_handle: &AppHandle,
    state: &AppState,
    store: &Arc<ZhudongStore>,
    base_url: &str,
    request: ZhudongInjectRequest,
    refresh_ui: bool,
) -> Result<ZhudongInjectResult, String> {
    let app_type = AppType::from_str(&request.app).map_err(|e| e.to_string())?;
    let (provider, needs_proxy_route, config_summary) =
        build_bridged_provider(&app_type, base_url, &request)?;
    let provider_id = provider.id.clone();
    let provider_name = provider.name.clone();
    let additive = app_type.spec().additive;
    let route_mode_supported = app_type.spec().route_mode;
    let should_route = request.activate && needs_proxy_route && route_mode_supported;

    // 0. 若显式关闭本地代理（enable_proxy_route == Some(false)）且目标配置不需要代理，
    // 在写回直连切换前先退出当前应用的代理模式，避免仅改代理路由而未退出代理。
    if request.activate
        && request.enable_proxy_route == Some(false)
        && !needs_proxy_route
        && route_mode_supported
    {
        let app_for_proxy_check = app_type.clone();
        let is_proxy_active = tauri::async_runtime::spawn_blocking(move || {
            crate::mode::current::is_proxy(&app_for_proxy_check)
        })
        .await
        .map_err(|e| format!("检查代理模式状态失败: {e}"))?;
        if is_proxy_active {
            crate::mode::controller::exit(state, &app_type).await?;
        }
    }

    // 1. 在 blocking 线程池内完成所有权校验、切前备份、DB 写入与客户端配置落盘
    let state_clone = state.clone();
    let store_clone = store.clone();
    let app_type_clone = app_type.clone();
    let provider_id_clone = provider_id.clone();
    let base_url_owned = base_url.to_string();
    let activate = request.activate;

    let (mut activated, rollback_desktop_prev) = tauri::async_runtime::spawn_blocking(
        move || -> Result<(bool, Option<Provider>), String> {
            let exists = state_clone
                .db
                .provider_exists(&provider_id_clone, &app_type_clone)
                .map_err(|e| e.to_string())?;
            let existing_row = if exists {
                state_clone
                    .db
                    .read_provider(&app_type_clone, &provider_id_clone)
                    .ok()
                    .flatten()
                    .and_then(Result::ok)
            } else {
                None
            };

            // 严格所有权校验：绝不覆盖用户自行配置的同名模型/供应商（例如 CodeBuddy 同名模型冲突）；
            // 若冲突项明确属于诛冬站点（含旧域名或 vendor == "诛冬API"），则允许平滑接管。
            let base_host = host_of_url(&base_url_owned);
            let mut codebuddy_live_takeover = false;
            if exists {
                let owned = match existing_row.as_ref() {
                    Some(row) => {
                        is_zhudong_managed_provider(row)
                            || (app_type_clone == AppType::Codebuddy
                                && is_codebuddy_zhudong_entry(
                                    &row.settings_config,
                                    base_host.as_deref(),
                                ))
                    }
                    None => provider_id_clone.starts_with("zhudong-"),
                };
                if !owned {
                    return Err(format!(
                        "本地已存在您自行配置的同名模型/供应商「{provider_id_clone}」，为保护原有密钥已自动跳过覆盖；请更换其他模型或在专家模式手动管理"
                    ));
                }
            }
            if app_type_clone == AppType::Codebuddy {
                let live_providers =
                    crate::codebuddy_config::get_providers().map_err(|e| e.to_string())?;
                if let Some(live_entry) = live_providers.get(&provider_id_clone) {
                    if is_codebuddy_zhudong_entry(live_entry, base_host.as_deref()) {
                        if !exists {
                            codebuddy_live_takeover = true;
                        }
                    } else {
                        return Err(format!(
                            "本地已存在您自行配置的同名模型/供应商「{provider_id_clone}」，为保护原有密钥已自动跳过覆盖；请更换其他模型或在专家模式手动管理"
                        ));
                    }
                }
            }

            // 激活前自动备份用户原有本地配置与还原目标（所有权校验通过后再执行，拒绝时不污染状态）
            if activate {
                backup_live_before_zhudong_inject(
                    &state_clone,
                    &store_clone,
                    &app_type_clone,
                    &base_url_owned,
                );
            }

            let mut updated_provider = provider;
            if let Some(ref existing) = existing_row {
                merge_existing_provider_fields(&app_type_clone, existing, &mut updated_provider);
            }

            // Kimi 激活：原子替换并切换默认模型，避免 ProviderService::update 的 active-default-model 死锁
            if app_type_clone == AppType::Kimi && activate {
                let _native_guard = futures::executor::block_on(
                    state_clone
                        .proxy_service
                        .lock_switch_for_app(app_type_clone.as_str()),
                );
                crate::kimi_config::validate_provider(
                    &provider_id_clone,
                    &updated_provider.settings_config,
                )
                .map_err(|e| e.to_string())?;
                updated_provider
                    .meta
                    .get_or_insert_with(Default::default)
                    .live_config_managed = Some(true);
                crate::kimi_config::replace_and_switch_and_commit(
                    &provider_id_clone,
                    updated_provider.settings_config.clone(),
                    |committed| {
                        updated_provider.settings_config = committed;
                        state_clone
                            .db
                            .save_provider(&AppType::Kimi, &updated_provider)
                    },
                )
                .map_err(|e| e.to_string())?;
                return Ok((true, None));
            }

            // Hermes 激活：直写 custom_providers 与默认模型，避开 ProviderService::switch 误清用户 MCP 的副作用
            if app_type_clone == AppType::Hermes && activate {
                crate::hermes_config::set_provider(
                    &provider_id_clone,
                    updated_provider.settings_config.clone(),
                )
                .map_err(|e| e.to_string())?;
                crate::hermes_config::apply_zhudong_switch_defaults(
                    &provider_id_clone,
                    &updated_provider.settings_config,
                )
                .map_err(|e| e.to_string())?;
                updated_provider
                    .meta
                    .get_or_insert_with(Default::default)
                    .live_config_managed = Some(true);
                state_clone
                    .db
                    .save_provider(&AppType::Hermes, &updated_provider)
                    .map_err(|e| e.to_string())?;
                return Ok((true, None));
            }

            // OpenCode 激活既有行：直写 opencode.json(c) V1 节点并标记 live_config_managed，
            // 避开 ProviderService::switch 重投影 MCP 时误删用户已有 MCP 配置
            if app_type_clone == AppType::OpenCode && exists && activate {
                crate::opencode_config::set_provider_with_format(
                    &provider_id_clone,
                    updated_provider.settings_config.clone(),
                    OpenCodeConfigFormat::V1,
                )
                .map_err(|e| e.to_string())?;
                updated_provider
                    .meta
                    .get_or_insert_with(Default::default)
                    .live_config_managed = Some(true);
                state_clone
                    .db
                    .save_provider(&AppType::OpenCode, &updated_provider)
                    .map_err(|e| e.to_string())?;
                return Ok((true, None));
            }

            let mut rollback_desktop_prev: Option<Provider> = None;

            if exists {
                // ClaudeDesktop 直连 -> 代理原地升级：若该供应商当前为直连激活态，
                // ProviderService::update 会因 switch.desktop_needs_routing 拒绝直连写回；
                // 此处在切换锁内完成校验并仅写 DB 行，随后由外层 enter_with_route 原子切入代理路由。
                if app_type_clone == AppType::ClaudeDesktop
                    && should_route
                    && !crate::mode::current::is_proxy(&app_type_clone)
                {
                    let _switch_guard = crate::mode::controller::lock_settled_blocking(
                        &state_clone,
                        &app_type_clone,
                    )
                    .map_err(|e| e.to_string())?;
                    crate::claude_desktop_config::validate_provider(&updated_provider)
                        .map_err(|e| e.to_string())?;
                    rollback_desktop_prev = existing_row;
                    state_clone
                        .db
                        .save_provider(&app_type_clone, &updated_provider)
                        .map_err(|e| e.to_string())?;
                } else if app_type_clone == AppType::Kimi
                    && !activate
                    && !provider_exists_in_live_config(&AppType::Kimi, &provider_id_clone)
                        .unwrap_or(false)
                {
                    crate::kimi_config::validate_provider(
                        &provider_id_clone,
                        &updated_provider.settings_config,
                    )
                    .map_err(|e| e.to_string())?;
                    updated_provider
                        .meta
                        .get_or_insert_with(Default::default)
                        .live_config_managed = Some(false);
                    state_clone
                        .db
                        .save_provider(&AppType::Kimi, &updated_provider)
                        .map_err(|e| e.to_string())?;
                } else {
                    ProviderService::update(
                        &state_clone,
                        app_type_clone.clone(),
                        Some(&provider_id_clone),
                        updated_provider,
                    )
                    .map_err(|e| e.to_string())?;
                }
            } else if additive {
                if codebuddy_live_takeover && app_type_clone == AppType::Codebuddy {
                    let _native_guard = futures::executor::block_on(
                        state_clone
                            .proxy_service
                            .lock_switch_for_app(app_type_clone.as_str()),
                    );
                    crate::codebuddy_config::validate_provider(
                        &provider_id_clone,
                        &updated_provider.settings_config,
                    )
                    .map_err(|e| e.to_string())?;
                    updated_provider
                        .meta
                        .get_or_insert_with(Default::default)
                        .live_config_managed = Some(true);
                    if activate {
                        crate::codebuddy_config::set_provider(
                            &provider_id_clone,
                            updated_provider.settings_config.clone(),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    state_clone
                        .db
                        .save_provider(&AppType::Codebuddy, &updated_provider)
                        .map_err(|e| e.to_string())?;
                    return Ok((activate, None));
                }

                // 修复 Dsh / Mcode / Copilot / Pi / Omp 的 DB-vs-live 失同步：
                // 磁盘已留存同名 zhudong-* 节点时原地刷新并补库，避免 ProviderService::add 报 already exists
                let stale_live_zhudong = provider_id_clone.starts_with("zhudong-")
                    && match app_type_clone {
                        AppType::Dsh => {
                            provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                                .unwrap_or(false)
                                || crate::dsh_config::provider_key_exists(&provider_id_clone)
                                    .unwrap_or(false)
                        }
                        AppType::Mcode => {
                            provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                                .unwrap_or(false)
                                || crate::mcode_config::provider_key_exists(&provider_id_clone)
                                    .unwrap_or(false)
                        }
                        AppType::Copilot => {
                            provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                                .unwrap_or(false)
                                || crate::copilot_config::provider_key_exists(&provider_id_clone)
                                    .unwrap_or(false)
                        }
                        AppType::Pi => {
                            provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                                .unwrap_or(false)
                                || crate::pi_config::pi_provider_exists(&provider_id_clone)
                                    .unwrap_or(false)
                        }
                        AppType::Omp => {
                            provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                                .unwrap_or(false)
                                || crate::omp_config::get_providers()
                                    .map(|m| m.contains_key(&provider_id_clone))
                                    .unwrap_or(false)
                        }
                        _ => false,
                    };
                if stale_live_zhudong {
                    let _native_guard = futures::executor::block_on(
                        state_clone
                            .proxy_service
                            .lock_switch_for_app(app_type_clone.as_str()),
                    );
                    updated_provider
                        .meta
                        .get_or_insert_with(Default::default)
                        .live_config_managed = Some(true);
                    match app_type_clone {
                        AppType::Dsh => {
                            crate::dsh_config::validate_provider(
                                &provider_id_clone,
                                &updated_provider.settings_config,
                            )
                            .map_err(|e| e.to_string())?;
                            if activate {
                                crate::dsh_config::save_and_commit(
                                    &provider_id_clone,
                                    Some(updated_provider.settings_config.clone()),
                                    false,
                                    || {
                                        state_clone
                                            .db
                                            .save_provider(&AppType::Dsh, &updated_provider)
                                    },
                                )
                                .map_err(|e| e.to_string())?;
                            } else {
                                state_clone
                                    .db
                                    .save_provider(&AppType::Dsh, &updated_provider)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        AppType::Mcode => {
                            crate::mcode_config::validate_provider(
                                &provider_id_clone,
                                &updated_provider.settings_config,
                            )
                            .map_err(|e| e.to_string())?;
                            if activate {
                                crate::mcode_config::set_provider(
                                    &provider_id_clone,
                                    updated_provider.settings_config.clone(),
                                )
                                .map_err(|e| e.to_string())?;
                            }
                            state_clone
                                .db
                                .save_provider(&AppType::Mcode, &updated_provider)
                                .map_err(|e| e.to_string())?;
                        }
                        AppType::Copilot => {
                            crate::copilot_config::validate_provider(
                                &provider_id_clone,
                                &updated_provider.settings_config,
                            )
                            .map_err(|e| e.to_string())?;
                            if activate {
                                crate::copilot_config::save_and_commit(
                                    &provider_id_clone,
                                    Some(&updated_provider.settings_config),
                                    false,
                                    || {
                                        state_clone
                                            .db
                                            .save_provider(&AppType::Copilot, &updated_provider)
                                    },
                                )
                                .map_err(|e| e.to_string())?;
                            } else {
                                state_clone
                                    .db
                                    .save_provider(&AppType::Copilot, &updated_provider)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        AppType::Pi => {
                            crate::pi_config::validate_provider_node(
                                &provider_id_clone,
                                &updated_provider.settings_config,
                            )
                            .map_err(|e| e.to_string())?;
                            if activate {
                                let previous_native = crate::pi_config::replace_pi_provider_if_present(
                                    &provider_id_clone,
                                    &updated_provider.settings_config,
                                )
                                .map_err(|e| e.to_string())?;
                                let inserted = if previous_native.is_none() {
                                    crate::pi_config::insert_pi_provider(
                                        &provider_id_clone,
                                        &updated_provider.settings_config,
                                    )
                                    .map_err(|e| e.to_string())?
                                } else {
                                    false
                                };
                                if let Err(err) =
                                    state_clone.db.save_provider(&AppType::Pi, &updated_provider)
                                {
                                    if let Some(prev) = previous_native.as_ref() {
                                        let _ = crate::pi_config::replace_pi_provider(
                                            &provider_id_clone,
                                            &updated_provider.settings_config,
                                            prev,
                                        );
                                    } else if inserted {
                                        let _ = crate::pi_config::remove_pi_provider_if_matches(
                                            &provider_id_clone,
                                            &updated_provider.settings_config,
                                        );
                                    }
                                    return Err(err.to_string());
                                }
                            } else {
                                state_clone
                                    .db
                                    .save_provider(&AppType::Pi, &updated_provider)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        AppType::Omp => {
                            crate::omp_config::validate_provider(
                                &provider_id_clone,
                                &updated_provider.settings_config,
                            )
                            .map_err(|e| e.to_string())?;
                            if activate {
                                let replaced = crate::omp_config::change_and_commit(
                                    &provider_id_clone,
                                    Some(&updated_provider.settings_config),
                                    crate::omp_config::Change::ReplaceIfPresent,
                                    |old| {
                                        if old.is_some() {
                                            state_clone
                                                .db
                                                .save_provider(&AppType::Omp, &updated_provider)?;
                                            Ok(true)
                                        } else {
                                            Ok(false)
                                        }
                                    },
                                )
                                .map_err(|e| e.to_string())?;
                                if !replaced {
                                    crate::omp_config::change_and_commit(
                                        &provider_id_clone,
                                        Some(&updated_provider.settings_config),
                                        crate::omp_config::Change::Insert,
                                        |_| {
                                            state_clone
                                                .db
                                                .save_provider(&AppType::Omp, &updated_provider)
                                        },
                                    )
                                    .map_err(|e| e.to_string())?;
                                }
                            } else {
                                state_clone
                                    .db
                                    .save_provider(&AppType::Omp, &updated_provider)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        _ => unreachable!(),
                    }
                    return Ok((activate, None));
                }

                let add_to_live =
                    activate && !matches!(app_type_clone, AppType::Hermes | AppType::Kimi);
                ProviderService::add(
                    &state_clone,
                    app_type_clone.clone(),
                    updated_provider,
                    add_to_live,
                )
                .map_err(|e| e.to_string())?;
            } else {
                // 若稍后要进入代理路由（例如 Claude Desktop 映射卡），先不直接切换以免直连校验拦截
                ProviderService::add_without_switching(
                    &state_clone,
                    app_type_clone.clone(),
                    updated_provider,
                )
                .map_err(|e| e.to_string())?;
            }

            if !activate {
                return Ok((false, rollback_desktop_prev));
            }

            if should_route {
                // 路由激活留给外层 async 调用 mode::controller::enter_with_route
                return Ok((false, rollback_desktop_prev));
            }

            if additive {
                let in_live =
                    provider_exists_in_live_config(&app_type_clone, &provider_id_clone)
                        .unwrap_or(false);
                if !in_live {
                    if matches!(app_type_clone, AppType::Copilot) {
                        ProviderService::add_to_live_config(
                            &state_clone,
                            app_type_clone.clone(),
                            &provider_id_clone,
                        )
                        .map_err(|e| e.to_string())?;
                    } else if matches!(app_type_clone, AppType::OpenCode) {
                        if let Some(mut saved) = state_clone
                            .db
                            .get_provider_by_id(&provider_id_clone, &AppType::OpenCode)
                            .map_err(|e| e.to_string())?
                        {
                            crate::opencode_config::set_provider_with_format(
                                &provider_id_clone,
                                saved.settings_config.clone(),
                                OpenCodeConfigFormat::V1,
                            )
                            .map_err(|e| e.to_string())?;
                            saved
                                .meta
                                .get_or_insert_with(Default::default)
                                .live_config_managed = Some(true);
                            state_clone
                                .db
                                .save_provider(&AppType::OpenCode, &saved)
                                .map_err(|e| e.to_string())?;
                        }
                    } else {
                        ProviderService::switch(
                            &state_clone,
                            app_type_clone.clone(),
                            &provider_id_clone,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
                Ok((true, rollback_desktop_prev))
            } else {
                ProviderService::switch(&state_clone, app_type_clone.clone(), &provider_id_clone)
                    .map_err(|e| e.to_string())?;
                Ok((true, rollback_desktop_prev))
            }
        },
    )
    .await
    .map_err(|e| format!("供应商写入任务失败: {e}"))??;

    // 2. 如需开启本地路由模式（如跨协议调用或 Claude Desktop Proxy 映射卡）
    let mut proxy_routed = false;
    if should_route {
        if let Err(err) =
            crate::mode::controller::enter_with_route(state, &app_type, false, Some(&provider_id))
                .await
        {
            if let Some(prev) = rollback_desktop_prev {
                let state_rb = state.clone();
                let app_rb = app_type.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    let _ = state_rb.db.save_provider(&app_rb, &prev);
                })
                .await;
            }
            return Err(err);
        }
        proxy_routed = true;
        activated = true;
    }

    if refresh_ui && (activated || proxy_routed) {
        notify_provider_switched(app_handle, state, &app_type, &provider_id, true).await;
    }

    log::info!(
        "[ZhudongBridge] 注入供应商完成: app={}, id={}, activated={}, proxy_routed={}",
        app_type.as_str(),
        provider_id,
        activated,
        proxy_routed
    );

    Ok(ZhudongInjectResult {
        app: app_type.as_str().to_string(),
        provider_id,
        provider_name,
        activated,
        proxy_routed,
        config_summary,
    })
}

fn resolve_or_ensure_official_provider(
    state: &AppState,
    app_type: &AppType,
) -> Result<(String, String, bool), String> {
    let is_proxy_now = app_type.spec().route_mode && crate::mode::current::is_proxy(app_type);
    let providers = ProviderService::list(state, app_type.clone()).map_err(|e| e.to_string())?;
    if let Some((id, p)) = providers
        .iter()
        .find(|(id, p)| is_official_provider_entry(app_type, id, p))
    {
        return Ok((id.clone(), p.name.clone(), is_proxy_now));
    }

    if *app_type == AppType::Agy {
        let mut official = Provider::with_id(
            AGY_OFFICIAL_SEED_ID.to_string(),
            "Google Official".to_string(),
            json!({ "env": {}, "config": {} }),
            None,
        );
        official.category = Some("official".to_string());
        ProviderService::add_without_switching(state, AppType::Agy, official.clone())
            .map_err(|e| e.to_string())?;
        return Ok((official.id, official.name, is_proxy_now));
    }

    let Some(seed_id) = official_seed_id_for_app(app_type) else {
        return Err(format!(
            "{} 暂未找到内置官方账号条目，请先在专家模式中配置官方登录",
            app_type.display_name()
        ));
    };

    state
        .db
        .ensure_official_seed_by_id(seed_id, app_type.clone())
        .map_err(|e| e.to_string())?;
    let seeded = state
        .db
        .get_provider_by_id(seed_id, app_type)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("补齐 {} 官方入口失败", app_type.display_name()))?;
    Ok((seeded.id, seeded.name, is_proxy_now))
}

fn validate_non_additive_deactivate(
    state: &AppState,
    app_type: &AppType,
    requested_id: Option<&str>,
) -> Result<(), String> {
    let current_id =
        ProviderService::current(state, app_type.clone()).map_err(|e| e.to_string())?;
    if current_id.is_empty() {
        return Err(if requested_id.is_some() {
            format!(
                "该密钥当前未在 {} 中启用，无需关闭",
                app_type.display_name()
            )
        } else {
            format!("{} 当前没有已启用的诛冬配置", app_type.display_name())
        });
    }
    if let Some(id) = requested_id {
        if current_id != id {
            return Err(format!(
                "该密钥当前未在 {} 中启用，无需关闭",
                app_type.display_name()
            ));
        }
    }
    let current_provider = state
        .db
        .get_provider_by_id(&current_id, app_type)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{} 当前没有已启用的诛冬配置", app_type.display_name()))?;
    if !is_zhudong_managed_provider(&current_provider) {
        return Err(format!(
            "{} 当前启用的并非诛冬托管配置，为保护原有密钥已取消关闭",
            app_type.display_name()
        ));
    }
    Ok(())
}

/// 切回目标应用的官方账号（缺失官方种子时自动补齐，处于本地代理模式且不允许官方接管时先平滑退出代理；
/// 切换前自动备份磁盘上尚未入库的第三方本地密钥，避免意外丢失）
pub async fn switch_official(
    app_handle: &AppHandle,
    state: &AppState,
    store: &Arc<ZhudongStore>,
    app: String,
) -> Result<ZhudongInjectResult, String> {
    let app_type = AppType::from_str(&app).map_err(|e| e.to_string())?;
    if app_type.spec().additive {
        return Err(format!(
            "{} 为累加式多供应商模式，无需切回官方；在应用内选择官方模型或移除诛冬节点即可",
            app_type.display_name()
        ));
    }

    // 1. 在 blocking 线程池内查找/补齐官方供应商条目，并同步读取当前代理状态（避免在 async worker 读盘）
    let state_clone = state.clone();
    let app_type_clone = app_type.clone();
    let (official_id, official_name, is_proxy_now) =
        tauri::async_runtime::spawn_blocking(move || {
            resolve_or_ensure_official_provider(&state_clone, &app_type_clone)
        })
        .await
        .map_err(|e| format!("查找官方供应商任务失败: {e}"))??;

    // 2. 若该应用当前处于代理路由模式，先退出代理再切回官方（含 Codex），
    //    避免触发 switch.official_blocked_by_proxy 或后续退出代理时误将直连切回诛冬。
    if is_proxy_now {
        crate::mode::controller::exit(state, &app_type).await?;
    }

    // 3. 切回官方前先备份未入库的第三方密钥，再调用上游 ProviderService::switch 写回官方 live 配置
    let state_switch = state.clone();
    let store_switch = store.clone();
    let app_switch = app_type.clone();
    let id_switch = official_id.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let (base_url, _) = store_switch.base_url_and_unit();
        backup_live_before_zhudong_inject(&state_switch, &store_switch, &app_switch, &base_url);
        ProviderService::switch(&state_switch, app_switch.clone(), &id_switch)
            .map(|_| ())
            .map_err(|e| e.to_string())?;
        let _ = store_switch.clear_pre_zhudong_restore(app_switch.as_str());
        Ok(())
    })
    .await
    .map_err(|e| format!("切换官方账号任务失败: {e}"))??;

    notify_provider_switched(app_handle, state, &app_type, &official_id, true).await;

    log::info!(
        "[ZhudongBridge] 已切回官方账号: app={}, id={}",
        app_type.as_str(),
        official_id
    );

    Ok(ZhudongInjectResult {
        app: app_type.as_str().to_string(),
        provider_id: official_id,
        provider_name: official_name.clone(),
        activated: true,
        proxy_routed: false,
        config_summary: format!("{} 已还原为 {official_name}", app_type.display_name()),
    })
}

/// 一键关闭/停用指定应用中正在启用的诛冬配置
/// （累加式应用从 live 移除并按需还原默认模型；切换式应用优先还原接入诛冬前的原有本地配置，无则切回官方）
pub async fn deactivate_provider(
    app_handle: &AppHandle,
    state: &AppState,
    store: &Arc<ZhudongStore>,
    _base_url: &str,
    app: String,
    provider_id: Option<String>,
) -> Result<ZhudongInjectResult, String> {
    let app_type = AppType::from_str(&app).map_err(|e| e.to_string())?;
    if matches!(app_type, AppType::Qoder) {
        return Err("Qoder CLI 需在 Qoder 专属模型页直接编辑，暂不支持一键关闭".to_string());
    }

    let requested_id = provider_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if app_type.spec().additive {
        let state_clone = state.clone();
        let store_clone = store.clone();
        let app_type_clone = app_type.clone();
        let (target_id, target_name, restored_default) = tauri::async_runtime::spawn_blocking(
            move || -> Result<(String, String, bool), String> {
                let providers = ProviderService::list(&state_clone, app_type_clone.clone())
                    .map_err(|e| e.to_string())?;

                let (target_id, target_name) = if let Some(id) = requested_id {
                    let existing = providers.get(&id);
                    let in_live =
                        provider_exists_in_live_config(&app_type_clone, &id).unwrap_or(false);
                    let db_row = if existing.is_none() {
                        state_clone
                            .db
                            .get_provider_by_id(&id, &app_type_clone)
                            .ok()
                            .flatten()
                    } else {
                        None
                    };
                    let effective_provider = existing.or(db_row.as_ref());
                    let in_db = effective_provider.is_some()
                        || state_clone
                            .db
                            .provider_exists(&id, &app_type_clone)
                            .unwrap_or(false);
                    if !in_live && !in_db {
                        return Err(format!(
                            "未在 {} 中找到可关闭的配置",
                            app_type_clone.display_name()
                        ));
                    }
                    // 严格所有权校验：绝不允许停用/删除非诛冬托管的客户配置
                    let managed = match effective_provider {
                        Some(p) => is_zhudong_managed_provider(p),
                        None => id.starts_with("zhudong-"),
                    };
                    if !managed {
                        let label = effective_provider
                            .map(|p| p.name.as_str())
                            .unwrap_or(id.as_str());
                        return Err(format!(
                            "「{label}」并非由诛冬AI管家托管的配置，为保护原有密钥已取消关闭"
                        ));
                    }
                    let name = effective_provider
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| id.clone());
                    (id, name)
                } else {
                    providers
                        .iter()
                        .find(|(id, p)| {
                            is_zhudong_managed_provider(p)
                                && provider_exists_in_live_config(&app_type_clone, id)
                                    .unwrap_or(false)
                        })
                        .map(|(id, p)| (id.clone(), p.name.clone()))
                        .ok_or_else(|| {
                            format!("{} 当前没有已启用的诛冬配置", app_type_clone.display_name())
                        })?
                };

                let mut restored_default = false;
                if app_type_clone == AppType::Hermes {
                    let cur_model = crate::hermes_config::get_model_config()
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    let saved_model =
                        match store_clone.get_pre_zhudong_restore(AppType::Hermes.as_str()) {
                            Some(PreZhudongRestoreTarget::HermesModel {
                                provider,
                                default,
                                base_url,
                            }) => Some(crate::hermes_config::HermesModelConfig {
                                provider,
                                default,
                                base_url,
                                context_length: cur_model.context_length,
                                max_tokens: cur_model.max_tokens,
                                extra: cur_model.extra,
                            }),
                            _ => None,
                        };
                    restored_default = crate::hermes_config::remove_provider_and_restore_model(
                        &target_id,
                        saved_model.as_ref(),
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(mut p) = state_clone
                        .db
                        .get_provider_by_id(&target_id, &AppType::Hermes)
                        .map_err(|e| e.to_string())?
                    {
                        p.meta
                            .get_or_insert_with(Default::default)
                            .live_config_managed = Some(false);
                        state_clone
                            .db
                            .save_provider(&AppType::Hermes, &p)
                            .map_err(|e| e.to_string())?;
                    }
                    let no_active_zhudong = match crate::hermes_config::get_model_config() {
                        Ok(Some(model)) => model.provider.as_deref().is_none_or(|active_id| {
                            !active_id.starts_with("zhudong-")
                                && providers
                                    .get(active_id)
                                    .is_none_or(|p| !is_zhudong_managed_provider(p))
                        }),
                        Ok(None) => true,
                        Err(_) => false,
                    };
                    if restored_default || no_active_zhudong {
                        let _ = store_clone.clear_pre_zhudong_restore(AppType::Hermes.as_str());
                    }
                } else if app_type_clone == AppType::Kimi {
                    let _native_guard = futures::executor::block_on(
                        state_clone
                            .proxy_service
                            .lock_switch_for_app(AppType::Kimi.as_str()),
                    );
                    let saved_default =
                        match store_clone.get_pre_zhudong_restore(AppType::Kimi.as_str()) {
                            Some(PreZhudongRestoreTarget::KimiDefaultModel { default_model }) => {
                                Some(default_model)
                            }
                            _ => None,
                        };
                    restored_default =
                        crate::kimi_config::remove_provider_and_restore_default_and_commit(
                            &target_id,
                            saved_default.as_deref(),
                            || {
                                if let Some(mut p) = state_clone
                                    .db
                                    .get_provider_by_id(&target_id, &AppType::Kimi)?
                                {
                                    p.meta
                                        .get_or_insert_with(Default::default)
                                        .live_config_managed = Some(false);
                                    state_clone.db.save_provider(&AppType::Kimi, &p)?;
                                }
                                Ok(())
                            },
                        )
                        .map_err(|e| e.to_string())?;
                    let no_active_zhudong = match crate::kimi_config::current_provider() {
                        Ok(active_id) if active_id.is_empty() => true,
                        Ok(active_id) => {
                            !active_id.starts_with("zhudong-")
                                && providers
                                    .get(&active_id)
                                    .is_none_or(|p| !is_zhudong_managed_provider(p))
                        }
                        Err(_) => false,
                    };
                    if restored_default || no_active_zhudong {
                        let _ = store_clone.clear_pre_zhudong_restore(AppType::Kimi.as_str());
                    }
                } else {
                    ProviderService::remove_from_live_config(
                        &state_clone,
                        app_type_clone,
                        &target_id,
                    )
                    .map_err(|e| e.to_string())?;
                }

                Ok((target_id, target_name, restored_default))
            },
        )
        .await
        .map_err(|e| format!("关闭供应商配置任务失败: {e}"))??;

        notify_provider_switched(app_handle, state, &app_type, "", true).await;

        log::info!(
            "[ZhudongBridge] 已关闭诛冬配置: app={}, id={}, restored_default={}",
            app_type.as_str(),
            target_id,
            restored_default
        );

        let config_summary = if restored_default {
            format!(
                "已关闭「{target_name}」，已从 {} 移除并还原原有默认模型（站内密钥保留）",
                app_type.display_name()
            )
        } else {
            format!(
                "已关闭「{target_name}」，已从 {} 当前配置中移除（站内密钥保留）",
                app_type.display_name()
            )
        };
        return Ok(ZhudongInjectResult {
            app: app_type.as_str().to_string(),
            provider_id: target_id,
            provider_name: target_name,
            activated: false,
            proxy_routed: false,
            config_summary,
        });
    }

    let (mut is_proxy_now, restore_target) = {
        let state_clone = state.clone();
        let store_clone = store.clone();
        let app_type_clone = app_type.clone();
        tauri::async_runtime::spawn_blocking(
            move || -> Result<(bool, Option<PreZhudongRestoreTarget>), String> {
                validate_non_additive_deactivate(
                    &state_clone,
                    &app_type_clone,
                    requested_id.as_deref(),
                )?;
                let is_proxy_now = app_type_clone.spec().route_mode
                    && crate::mode::current::is_proxy(&app_type_clone);
                let restore_target = store_clone.get_pre_zhudong_restore(app_type_clone.as_str());
                Ok((is_proxy_now, restore_target))
            },
        )
        .await
        .map_err(|e| format!("校验当前激活配置任务失败: {e}"))??
    };

    let restore_card: Option<Provider> = match restore_target {
        Some(PreZhudongRestoreTarget::DesktopExternal {
            applied_id,
            normal_mode,
            threep_mode,
        }) if app_type == AppType::ClaudeDesktop => {
            if is_proxy_now {
                crate::mode::controller::exit(state, &app_type).await?;
                is_proxy_now = false;
            }
            let state_restore = state.clone();
            let store_restore = store.clone();
            let applied_id_clone = applied_id.clone();
            let restored = tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
                let ok = crate::claude_desktop_config::restore_external_profile(
                    &state_restore.db,
                    &applied_id_clone,
                    normal_mode.as_deref(),
                    threep_mode.as_deref(),
                )
                .map_err(|e| e.to_string())?;
                if ok {
                    let _ =
                        store_restore.clear_pre_zhudong_restore(AppType::ClaudeDesktop.as_str());
                }
                Ok(ok)
            })
            .await
            .map_err(|e| format!("还原 Claude Desktop 外部配置任务失败: {e}"))??;

            if restored {
                notify_provider_switched(app_handle, state, &app_type, "", true).await;
                log::info!(
                    "[ZhudongBridge] 已关闭诛冬并还原 Claude Desktop 外部配置: applied_id={applied_id}"
                );
                return Ok(ZhudongInjectResult {
                    app: app_type.as_str().to_string(),
                    provider_id: applied_id,
                    provider_name: "原有 Claude Desktop 外部配置".to_string(),
                    activated: false,
                    proxy_routed: false,
                    config_summary: "已关闭诛冬配置，已为您自动还原原有 Claude Desktop 外部配置"
                        .to_string(),
                });
            }

            // 外部 profile 还原返回 false（已被删除或不可用）时，优先回退到 SQLite 中保存的 user-backup-claude-desktop-* 兜底卡片
            let state_lookup = state.clone();
            tauri::async_runtime::spawn_blocking(move || -> Result<Option<Provider>, String> {
                let prefix = format!(
                    "{USER_BACKUP_ID_PREFIX}{}-",
                    AppType::ClaudeDesktop.as_str()
                );
                let rows = state_lookup
                    .db
                    .get_provider_rows(&AppType::ClaudeDesktop)
                    .map_err(|e| e.to_string())?
                    .readable;
                Ok(rows
                    .into_iter()
                    .filter(|(id, p)| {
                        id.starts_with(&prefix)
                            && !is_zhudong_managed_provider(p)
                            && !is_official_provider_entry(&AppType::ClaudeDesktop, id, p)
                    })
                    .max_by_key(|(_, p)| p.created_at.unwrap_or(0))
                    .map(|(_, p)| p))
            })
            .await
            .map_err(|e| format!("查询 Claude Desktop 兜底备份卡片任务失败: {e}"))??
        }
        Some(PreZhudongRestoreTarget::Provider {
            provider_id: restore_id,
        }) => {
            let state_lookup = state.clone();
            let app_lookup = app_type.clone();
            tauri::async_runtime::spawn_blocking(move || {
                state_lookup
                    .db
                    .get_provider_by_id(&restore_id, &app_lookup)
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| format!("查询原本地配置卡片任务失败: {e}"))??
        }
        _ => None,
    };

    if let Some(restore_card) = restore_card {
        if !is_zhudong_managed_provider(&restore_card) {
            let restore_id = restore_card.id.clone();
            let restore_name = restore_card.name.clone();
            let desktop_needs_route = app_type == AppType::ClaudeDesktop
                && crate::claude_desktop_config::needs_routing(&restore_card);
            let proxy_routed = if desktop_needs_route {
                crate::mode::controller::enter_with_route(
                    state,
                    &app_type,
                    false,
                    Some(&restore_id),
                )
                .await?;
                true
            } else {
                if is_proxy_now {
                    crate::mode::controller::exit(state, &app_type).await?;
                }
                let state_sw = state.clone();
                let app_sw = app_type.clone();
                let id_sw = restore_id.clone();
                tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
                    ProviderService::switch(&state_sw, app_sw, &id_sw)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| format!("还原原有本地配置任务失败: {e}"))??;
                false
            };

            let store_clear = store.clone();
            let app_clear = app_type.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let _ = store_clear.clear_pre_zhudong_restore(app_clear.as_str());
            })
            .await;

            notify_provider_switched(app_handle, state, &app_type, &restore_id, true).await;
            log::info!(
                "[ZhudongBridge] 已关闭诛冬并还原原有本地配置: app={}, restore_id={}",
                app_type.as_str(),
                restore_id
            );
            return Ok(ZhudongInjectResult {
                app: app_type.as_str().to_string(),
                provider_id: restore_id,
                provider_name: restore_name.clone(),
                activated: false,
                proxy_routed,
                config_summary: format!(
                    "已关闭诛冬配置，已为您自动还原原有本地配置「{restore_name}」"
                ),
            });
        }
    }

    let official_res = switch_official(app_handle, state, store, app).await?;
    Ok(ZhudongInjectResult {
        app: official_res.app,
        provider_id: official_res.provider_id,
        provider_name: official_res.provider_name.clone(),
        activated: false,
        proxy_routed: false,
        config_summary: format!(
            "已关闭当前诛冬配置，{} 已还原为 {}",
            app_type.display_name(),
            official_res.provider_name
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request(app: &str, group: &str) -> ZhudongInjectRequest {
        ZhudongInjectRequest {
            app: app.to_string(),
            token_id: Some(99),
            api_key: "raw_secret_key_without_prefix".to_string(),
            key_prefix: None,
            token_name: "主力开发".to_string(),
            group: group.to_string(),
            model: None,
            haiku_model: None,
            sonnet_model: None,
            opus_model: None,
            api_format: None,
            activate: true,
            enable_proxy_route: None,
            extra_models: Some(vec!["deepseek-v4.1-flash".to_string()]),
        }
    }

    #[test]
    fn build_bridged_provider_produces_valid_settings_for_all_managed_apps() {
        let cases = [
            ("claude", "Claude Code官方纯血max-可外接"),
            ("claude-desktop", "Claude Code官方纯血max-可外接"),
            ("codex", "GPT Ultra Fast"),
            ("gemini", "default"),
            ("grokbuild", "GPT Ultra Fast"),
            ("opencode", "Claude Code官方纯血max-可外接"),
            ("openclaw", "deepseek"),
            ("hermes", "deepseek"),
            ("pi", "GLM"),
            ("omp", "GLM"),
            ("mcode", "Claude Code官方纯血max-可外接"),
            ("kimi", "高稳kimi-k3"),
            ("dsh", "deepseek"),
            ("copilot", "ChatGPT【企业】pro"),
            ("agy", "default"),
            ("workbuddy", "deepseek"),
            ("codebuddy", "deepseek"),
            ("zcode", "Claude Code官方纯血max-可外接"),
        ];

        for (app, group) in cases {
            let app_type = AppType::from_str(app).unwrap();
            let req = sample_request(app, group);
            let (provider, _needs_route, summary) =
                build_bridged_provider(&app_type, DEFAULT_BASE_URL, &req)
                    .unwrap_or_else(|e| panic!("build failed for {app}: {e}"));

            if app_type == AppType::Codebuddy {
                assert_eq!(provider.id, "deepseek-v4.1-flash", "{app}");
            } else {
                assert_eq!(provider.id, "zhudong-tok-99", "{app}");
            }
            assert!(!summary.is_empty(), "{app}");
            assert_eq!(
                extract_group_from_notes(provider.notes.as_deref()),
                group,
                "group tag roundtrip failed for {app}"
            );

            // 校验密钥均规范化为 sk- 前缀
            let (_base, key) = provider.resolve_usage_credentials(&app_type);
            assert!(
                key.starts_with("sk-"),
                "{app}: resolved key should start with sk-, got {key:?}"
            );

            // 使用各应用真实原生校验器逐一验证
            match app_type {
                AppType::Claude => assert!(
                    provider.settings_config["env"]["ANTHROPIC_BASE_URL"]
                        .as_str()
                        .unwrap()
                        == DEFAULT_BASE_URL
                ),
                AppType::ClaudeDesktop => {
                    crate::claude_desktop_config::validate_provider(&provider).unwrap();
                }
                AppType::Codex => {
                    let cfg = provider.settings_config["config"].as_str().unwrap();
                    crate::codex_config::validate_config_toml(cfg).unwrap();
                }
                AppType::Gemini => {
                    crate::gemini_config::validate_gemini_settings(&provider.settings_config)
                        .unwrap();
                }
                AppType::Agy => {
                    crate::gemini_config::validate_gemini_settings(&provider.settings_config)
                        .unwrap();
                    let proj =
                        crate::services::provider::agy_direct::projection(&provider).unwrap();
                    assert_eq!(proj.wire_protocol(), Some("genai"));
                }
                AppType::GrokBuild => {
                    let cfg = provider.settings_config["config"].as_str().unwrap();
                    crate::grok_config::validate_config_toml(cfg).unwrap();
                }
                AppType::Dsh => {
                    crate::dsh_config::validate_provider(&provider.id, &provider.settings_config)
                        .unwrap();
                }
                AppType::Mcode => {
                    crate::mcode_config::validate_provider(&provider.id, &provider.settings_config)
                        .unwrap();
                }
                AppType::Kimi => {
                    crate::kimi_config::validate_provider(&provider.id, &provider.settings_config)
                        .unwrap();
                    let models = provider.settings_config["models"].as_object().unwrap();
                    assert!(models.keys().all(|k| k.starts_with("zhudong-tok-99/")));
                }
                AppType::Copilot => {
                    crate::copilot_config::validate_provider(
                        &provider.id,
                        &provider.settings_config,
                    )
                    .unwrap();
                }
                AppType::Pi => {
                    crate::pi_config::validate_provider_node(
                        &provider.id,
                        &provider.settings_config,
                    )
                    .unwrap();
                }
                AppType::Omp => {
                    crate::omp_config::validate_provider(&provider.id, &provider.settings_config)
                        .unwrap();
                }
                AppType::WorkBuddy => {
                    crate::workbuddy_config::validate_provider(&provider.settings_config).unwrap();
                }
                AppType::Codebuddy => {
                    crate::codebuddy_config::validate_provider(
                        &provider.id,
                        &provider.settings_config,
                    )
                    .unwrap();
                }
                AppType::OpenCode | AppType::OpenClaw | AppType::Hermes | AppType::ZCode => {
                    assert!(provider.settings_config.is_object());
                }
                AppType::Qoder => unreachable!(),
            }
        }
    }

    #[test]
    fn claude_desktop_switches_to_proxy_mode_for_non_claude_models() {
        let mut req = sample_request("claude-desktop", "deepseek");
        req.model = Some("deepseek-v4-pro".into());
        req.api_format = Some("openai_chat".into());

        let (provider, needs_route, _) =
            build_bridged_provider(&AppType::ClaudeDesktop, DEFAULT_BASE_URL, &req).unwrap();
        assert!(needs_route);
        let meta = provider.meta.as_ref().unwrap();
        assert_eq!(meta.claude_desktop_mode, Some(ClaudeDesktopMode::Proxy));
        assert!(!meta.claude_desktop_model_routes.is_empty());
        crate::claude_desktop_config::validate_provider(&provider).unwrap();
    }

    #[test]
    fn opencode_keeps_v1_for_anthropic_format() {
        assert_eq!(
            endpoint_for_app(DEFAULT_BASE_URL, &AppType::OpenCode, "anthropic"),
            "https://zdai.xyz/v1"
        );
        assert_eq!(
            endpoint_for_app(DEFAULT_BASE_URL, &AppType::OpenCode, "openai_chat"),
            "https://zdai.xyz/v1"
        );
        let mut req = sample_request("opencode", "Claude Code官方纯血max-可外接");
        req.api_format = Some("anthropic".into());
        let (provider, _, _) =
            build_bridged_provider(&AppType::OpenCode, DEFAULT_BASE_URL, &req).unwrap();
        assert_eq!(provider.settings_config["npm"], "@ai-sdk/anthropic");
        assert_eq!(
            provider.settings_config["options"]["baseURL"],
            "https://zdai.xyz/v1"
        );
    }

    #[test]
    fn workbuddy_endpoint_uses_full_chat_completions_url() {
        assert_eq!(
            endpoint_for_app(DEFAULT_BASE_URL, &AppType::WorkBuddy, "openai_chat"),
            "https://zdai.xyz/v1/chat/completions"
        );
        let req = sample_request("workbuddy", "deepseek");
        let (provider, _, _) =
            build_bridged_provider(&AppType::WorkBuddy, DEFAULT_BASE_URL, &req).unwrap();
        assert_eq!(
            provider.settings_config["url"],
            "https://zdai.xyz/v1/chat/completions"
        );
        crate::workbuddy_config::validate_provider(&provider.settings_config).unwrap();
    }

    #[test]
    fn codebuddy_uses_primary_model_as_provider_id() {
        let mut req = sample_request("codebuddy", "deepseek");
        req.model = Some("  deepseek-v4-pro \n".into());
        let (provider, _, _) =
            build_bridged_provider(&AppType::Codebuddy, DEFAULT_BASE_URL, &req).unwrap();
        assert_eq!(provider.id, "deepseek-v4-pro");
        crate::codebuddy_config::validate_provider(&provider.id, &provider.settings_config)
            .unwrap();
    }

    #[test]
    fn agy_emits_enterprise_gateway_schema() {
        let mut req = sample_request("agy", "deepseek");
        req.model = Some("deepseek-v4-pro".into());
        req.api_format = Some("openai_chat".into());
        let (provider, _, _) =
            build_bridged_provider(&AppType::Agy, DEFAULT_BASE_URL, &req).unwrap();
        let gw = &provider.settings_config["gateway"];
        assert_eq!(gw["wireProtocol"], "openai");
        assert_eq!(gw["defaultModel"], "deepseek-v4-pro");
        assert_eq!(
            gw["models"],
            json!(["deepseek-v4-pro", "deepseek-v4.1-flash"])
        );
        let proj = crate::services::provider::agy_direct::projection(&provider).unwrap();
        assert_eq!(proj.wire_protocol(), Some("openai"));
    }

    #[test]
    fn grokbuild_aligns_api_backend_and_proxy_route_with_api_format() {
        let mut chat_req = sample_request("grokbuild", "deepseek");
        chat_req.api_format = Some("openai_chat".into());
        let (chat_provider, chat_needs_proxy, _) =
            build_bridged_provider(&AppType::GrokBuild, DEFAULT_BASE_URL, &chat_req).unwrap();
        assert!(!chat_needs_proxy);
        let cfg = chat_provider.settings_config["config"].as_str().unwrap();
        assert!(cfg.contains("api_backend = \"chat_completions\""));
        crate::grok_config::validate_config_toml(cfg).unwrap();

        let mut anth_req = sample_request("grokbuild", "Claude Code官方纯血max-可外接");
        anth_req.api_format = Some("anthropic".into());
        let (anth_provider, anth_needs_proxy, _) =
            build_bridged_provider(&AppType::GrokBuild, DEFAULT_BASE_URL, &anth_req).unwrap();
        assert!(anth_needs_proxy);
        assert_eq!(
            anth_provider
                .meta
                .as_ref()
                .and_then(|m| m.api_format.as_deref()),
            Some("anthropic")
        );
        let cfg = anth_provider.settings_config["config"].as_str().unwrap();
        assert!(cfg.contains("api_backend = \"responses\""));
        crate::grok_config::validate_config_toml(cfg).unwrap();
    }

    #[test]
    fn official_provider_predicate_recognizes_seed_ids_even_without_category() {
        let mut p = Provider::with_id(
            CODEX_OFFICIAL_PROVIDER_ID.to_string(),
            "OpenAI Official".to_string(),
            json!({"auth":{},"config":""}),
            None,
        );
        p.category = None;
        assert!(is_official_provider_entry(&AppType::Codex, &p.id, &p));
        let mut p2 = Provider::with_id(
            GROKBUILD_OFFICIAL_PROVIDER_ID.to_string(),
            "Grok Official".to_string(),
            json!({"config":""}),
            None,
        );
        p2.category = None;
        assert!(is_official_provider_entry(&AppType::GrokBuild, &p2.id, &p2));
    }

    #[test]
    fn build_bridged_provider_rejects_control_chars_and_dynamic_references() {
        // Newline injection in api_key
        let mut req = sample_request("claude", "deepseek");
        req.api_key = "sk-good\nEVIL=1".into();
        assert!(build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).is_err());

        // Control char in model
        let mut req = sample_request("codex", "deepseek");
        req.model = Some("gpt-6\r\n[evil]".into());
        assert!(build_bridged_provider(&AppType::Codex, DEFAULT_BASE_URL, &req).is_err());

        // Dynamic file exfiltration reference (case-insensitive)
        let mut req = sample_request("opencode", "deepseek");
        req.api_key = "{file:/etc/passwd}".into();
        assert!(build_bridged_provider(&AppType::OpenCode, DEFAULT_BASE_URL, &req).is_err());

        let mut req = sample_request("opencode", "deepseek");
        req.token_name = "{FILE:/etc/shadow}".into();
        assert!(build_bridged_provider(&AppType::OpenCode, DEFAULT_BASE_URL, &req).is_err());

        // Dynamic env interpolation reference
        let mut req = sample_request("claude", "deepseek");
        req.api_key = "${SECRET}".into();
        assert!(build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).is_err());

        let mut req = sample_request("claude", "deepseek");
        req.haiku_model = Some("{ENV:AWS_SECRET}".into());
        assert!(build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).is_err());

        let mut req = sample_request("claude", "deepseek");
        req.extra_models = Some(vec!["good-model".into(), "${LEAK}".into()]);
        assert!(build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).is_err());

        // Pi bare $VAR rejection in api_key, endpoint, and model
        let mut req = sample_request("pi", "GLM");
        req.api_key = "sk-$OPENAI_API_KEY".into();
        assert!(build_bridged_provider(&AppType::Pi, DEFAULT_BASE_URL, &req).is_err());

        let req = sample_request("pi", "GLM");
        assert!(build_bridged_provider(&AppType::Pi, "https://zdai.xyz/$TOKEN", &req).is_err());

        let mut req = sample_request("pi", "GLM");
        req.model = Some("$MY_MODEL".into());
        assert!(build_bridged_provider(&AppType::Pi, DEFAULT_BASE_URL, &req).is_err());
    }

    #[test]
    #[serial_test::serial]
    fn switch_official_synthesizes_agy_official_when_missing() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);

        let (id, name, _is_proxy) =
            resolve_or_ensure_official_provider(&state, &AppType::Agy).unwrap();
        assert_eq!(id, AGY_OFFICIAL_SEED_ID);
        assert_eq!(name, "Google Official");

        let saved = state
            .db
            .get_provider_by_id(AGY_OFFICIAL_SEED_ID, &AppType::Agy)
            .unwrap()
            .expect("agy-official should be persisted");
        assert_eq!(saved.category.as_deref(), Some("official"));
        assert_eq!(saved.settings_config, json!({ "env": {}, "config": {} }));
        assert!(is_official_provider_entry(&AppType::Agy, &saved.id, &saved));
        let proj = crate::services::provider::agy_direct::projection(&saved).unwrap();
        assert!(proj.is_login());
    }

    #[test]
    #[serial_test::serial]
    fn non_additive_deactivate_guard_rejects_empty_mismatched_or_non_zhudong_active() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);

        // 1. Empty current_id: both Some(id) and None must be rejected
        assert!(
            validate_non_additive_deactivate(&state, &AppType::Claude, Some("zhudong-tok-99"),)
                .is_err()
        );
        assert!(validate_non_additive_deactivate(&state, &AppType::Claude, None).is_err());

        // 2. Active provider is a non-Zhudong third-party provider -> None, mismatched Some, and matching Some all rejected
        let third_party = Provider::with_id(
            "other-third-party".into(),
            "Other Provider".into(),
            json!({ "env": { "ANTHROPIC_BASE_URL": "https://other.example.com", "ANTHROPIC_AUTH_TOKEN": "sk-other" } }),
            Some("https://other.example.com".into()),
        );
        state
            .db
            .save_provider(&AppType::Claude, &third_party)
            .unwrap();
        state
            .db
            .set_current_provider(&AppType::Claude, "other-third-party")
            .unwrap();
        assert!(validate_non_additive_deactivate(&state, &AppType::Claude, None).is_err());
        assert!(
            validate_non_additive_deactivate(&state, &AppType::Claude, Some("zhudong-tok-99"),)
                .is_err()
        );
        assert!(validate_non_additive_deactivate(
            &state,
            &AppType::Claude,
            Some("other-third-party"),
        )
        .is_err());

        // 2b. Active provider is a user-backup-* card -> rejected even with matching Some(id)
        let mut backup_card = Provider::with_id(
            "user-backup-claude-deadbeef".into(),
            "原配置备份".into(),
            json!({ "env": { "ANTHROPIC_BASE_URL": DEFAULT_BASE_URL, "ANTHROPIC_AUTH_TOKEN": "sk-user" } }),
            Some(DEFAULT_BASE_URL.into()),
        );
        backup_card.notes = Some(format!(
            "{ZHUDONG_GROUP_TAG_PREFIX}default] 由诛冬AI管家自动桥接"
        ));
        state
            .db
            .save_provider(&AppType::Claude, &backup_card)
            .unwrap();
        state
            .db
            .set_current_provider(&AppType::Claude, "user-backup-claude-deadbeef")
            .unwrap();
        assert!(validate_non_additive_deactivate(&state, &AppType::Claude, None).is_err());
        assert!(validate_non_additive_deactivate(
            &state,
            &AppType::Claude,
            Some("user-backup-claude-deadbeef"),
        )
        .is_err());

        // 3. Active provider is a Zhudong provider -> both None and matching Some succeed
        let (zd_provider, _, _) = build_bridged_provider(
            &AppType::Claude,
            DEFAULT_BASE_URL,
            &sample_request("claude", "Claude Code官方纯血max-可外接"),
        )
        .unwrap();
        let zd_id = zd_provider.id.clone();
        state
            .db
            .save_provider(&AppType::Claude, &zd_provider)
            .unwrap();
        state
            .db
            .set_current_provider(&AppType::Claude, &zd_id)
            .unwrap();
        assert!(validate_non_additive_deactivate(&state, &AppType::Claude, None).is_ok());
        assert!(validate_non_additive_deactivate(&state, &AppType::Claude, Some(&zd_id)).is_ok());
        assert!(validate_non_additive_deactivate(
            &state,
            &AppType::Claude,
            Some("zhudong-tok-other"),
        )
        .is_err());
    }

    #[test]
    fn grokbuild_uses_namespaced_zhudong_profile_table_and_validates() {
        let mut req = sample_request("grokbuild", "GPT Ultra Fast");
        req.model = Some("gpt-6.2-astra".into());
        let (provider, _, _) =
            build_bridged_provider(&AppType::GrokBuild, DEFAULT_BASE_URL, &req).unwrap();
        let cfg = provider.settings_config["config"].as_str().unwrap();
        assert!(cfg.contains("default = \"zhudong-gpt-6.2-astra\""), "{cfg}");
        assert!(cfg.contains("[model.\"zhudong-gpt-6.2-astra\"]"), "{cfg}");
        assert!(cfg.contains("model = \"gpt-6.2-astra\""), "{cfg}");
        crate::grok_config::validate_config_toml(cfg).unwrap();
        let extracted = crate::grok_config::extract_model_config(cfg).unwrap();
        assert_eq!(extracted.profile, "zhudong-gpt-6.2-astra");
        assert_eq!(extracted.model, "gpt-6.2-astra");
    }

    #[test]
    fn user_backup_prefix_is_never_classified_as_zhudong() {
        let mut backup = Provider::with_id(
            "user-backup-claude-01234567".into(),
            "原配置备份".into(),
            json!({ "env": { "ANTHROPIC_BASE_URL": DEFAULT_BASE_URL, "ANTHROPIC_AUTH_TOKEN": "sk-user" } }),
            Some(DEFAULT_BASE_URL.into()),
        );
        backup.notes = Some("[zhudong-group:default] 由诛冬AI管家自动桥接 · test".into());
        assert!(!is_zhudong_provider(
            &AppType::Claude,
            &backup,
            host_of_url(DEFAULT_BASE_URL).as_deref()
        ));
        assert!(!is_zhudong_managed_provider(&backup));

        // CodeBuddy Zhudong-managed card (non-zhudong- ID, recognized via notes)
        let mut req = sample_request("codebuddy", "deepseek");
        req.model = Some("deepseek-v4-pro".into());
        let (cb_provider, _, _) =
            build_bridged_provider(&AppType::Codebuddy, DEFAULT_BASE_URL, &req).unwrap();
        assert_eq!(cb_provider.id, "deepseek-v4-pro");
        assert!(is_zhudong_managed_provider(&cb_provider));

        // Customer's own CodeBuddy card pointing at another host or even same host without notes
        let customer_cb = Provider::with_id(
            "deepseek-v4-pro".into(),
            "My Model".into(),
            json!({
                "name": "My Model",
                "url": format!("{DEFAULT_BASE_URL}/v1/chat/completions"),
                "apiKey": "sk-customer",
                "api": "openai-completions"
            }),
            None,
        );
        assert!(!is_zhudong_managed_provider(&customer_cb));
    }

    #[test]
    fn gemini_native_endpoint_respects_native_vs_openai_fallback_apps() {
        for app in [
            AppType::Gemini,
            AppType::Agy,
            AppType::OpenCode,
            AppType::OpenClaw,
            AppType::Pi,
            AppType::Omp,
            AppType::Kimi,
        ] {
            assert_eq!(
                endpoint_for_app(DEFAULT_BASE_URL, &app, "gemini_native"),
                "https://zdai.xyz",
                "{app:?} should keep root for gemini_native"
            );
        }
        for app in [
            AppType::Dsh,
            AppType::Mcode,
            AppType::Copilot,
            AppType::Hermes,
            AppType::ZCode,
        ] {
            assert_eq!(
                endpoint_for_app(DEFAULT_BASE_URL, &app, "gemini_native"),
                "https://zdai.xyz/v1",
                "{app:?} falls back to OpenAI format and must keep /v1"
            );
        }
    }

    #[test]
    fn merge_existing_provider_fields_preserves_user_meta() {
        let mut existing = Provider::with_id(
            "zhudong-tok-99".into(),
            "Old".into(),
            json!({ "env": {} }),
            None,
        );
        existing.created_at = Some(12345);
        existing.sort_index = Some(4);
        existing.in_failover_queue = true;
        existing.meta = Some(ProviderMeta {
            cost_multiplier: Some("0.5".into()),
            is_partner: Some(true),
            partner_promotion_key: Some("promo-key".into()),
            live_config_managed: Some(true),
            common_config_enabled: Some(false),
            api_format: Some("openai_chat".into()),
            ..Default::default()
        });

        let mut req = sample_request("claude", "Claude Code官方纯血max-可外接");
        req.api_format = Some("anthropic".into());
        let (mut updated, _, _) =
            build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).unwrap();
        merge_existing_provider_fields(&AppType::Claude, &existing, &mut updated);

        assert_eq!(updated.created_at, Some(12345));
        assert_eq!(updated.sort_index, Some(4));
        assert!(updated.in_failover_queue);
        let meta = updated.meta.as_ref().unwrap();
        assert_eq!(meta.cost_multiplier.as_deref(), Some("0.5"));
        assert_eq!(meta.is_partner, Some(true));
        assert_eq!(meta.partner_promotion_key.as_deref(), Some("promo-key"));
        assert_eq!(meta.live_config_managed, Some(true));
        assert_eq!(meta.common_config_enabled, Some(false));
        assert_eq!(meta.api_format.as_deref(), Some("anthropic"));
    }

    #[test]
    #[serial_test::serial]
    fn backup_live_saves_third_party_claude_codex_gemini_grok_and_skips_placeholders() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);
        let dir = tempfile::tempdir().unwrap();
        let store = ZhudongStore::with_backend(dir.path().join("zhudong.json"), None);

        // 1. Claude live with third-party key + unrelated user hooks -> only floor/exclusive backed up
        let claude_path = crate::config::get_claude_settings_path();
        std::fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
        std::fs::write(
            &claude_path,
            serde_json::to_string_pretty(&json!({
                "hooks": { "Stop": ["echo hi"] },
                "env": {
                    "ANTHROPIC_BASE_URL": "https://relay.customer.example",
                    "ANTHROPIC_AUTH_TOKEN": "sk-customer-claude-123",
                    "ANTHROPIC_MODEL": "claude-sonnet-4-6"
                }
            }))
            .unwrap(),
        )
        .unwrap();
        backup_live_before_zhudong_inject(&state, &store, &AppType::Claude, DEFAULT_BASE_URL);
        let Some(PreZhudongRestoreTarget::Provider { provider_id }) =
            store.get_pre_zhudong_restore("claude")
        else {
            panic!("expected Claude restore target");
        };
        assert!(provider_id.starts_with(USER_BACKUP_ID_PREFIX));
        let saved = state
            .db
            .get_provider_by_id(&provider_id, &AppType::Claude)
            .unwrap()
            .expect("Claude backup card saved");
        assert!(saved.settings_config.get("hooks").is_none());
        assert_eq!(
            saved.settings_config["env"]["ANTHROPIC_AUTH_TOKEN"],
            "sk-customer-claude-123"
        );

        // Repeat call is idempotent and does not duplicate cards
        backup_live_before_zhudong_inject(&state, &store, &AppType::Claude, DEFAULT_BASE_URL);
        assert_eq!(
            state
                .db
                .get_provider_rows(&AppType::Claude)
                .unwrap()
                .readable
                .len(),
            1
        );

        // 2. Proxy placeholder in Claude live is never backed up
        std::fs::write(
            &claude_path,
            serde_json::to_string_pretty(&json!({
                "env": {
                    "ANTHROPIC_BASE_URL": "http://127.0.0.1:15721",
                    "ANTHROPIC_AUTH_TOKEN": PROXY_TOKEN_PLACEHOLDER
                }
            }))
            .unwrap(),
        )
        .unwrap();
        backup_live_before_zhudong_inject(&state, &store, &AppType::Claude, DEFAULT_BASE_URL);
        assert_eq!(
            state
                .db
                .get_provider_rows(&AppType::Claude)
                .unwrap()
                .readable
                .len(),
            1
        );

        // 3. Codex live with third-party provider + API key -> backed up and passes preflight
        let codex_dir = crate::codex_config::get_codex_config_dir();
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(
            crate::codex_config::get_codex_auth_path(),
            serde_json::to_string_pretty(&json!({ "OPENAI_API_KEY": "sk-customer-codex-456" }))
                .unwrap(),
        )
        .unwrap();
        std::fs::write(
            crate::codex_config::get_codex_config_path(),
            "model_provider = \"custom\"\nmodel = \"gpt-5\"\n\n[model_providers.custom]\nname = \"Relay\"\nbase_url = \"https://codex.customer.example/v1\"\nwire_api = \"responses\"\nrequires_openai_auth = true\n",
        )
        .unwrap();
        backup_live_before_zhudong_inject(&state, &store, &AppType::Codex, DEFAULT_BASE_URL);
        let Some(PreZhudongRestoreTarget::Provider {
            provider_id: codex_backup_id,
        }) = store.get_pre_zhudong_restore("codex")
        else {
            panic!("expected Codex restore target");
        };
        assert!(codex_backup_id.starts_with(USER_BACKUP_ID_PREFIX));

        // 4. Gemini live .env -> backed up
        let gemini_env = crate::gemini_config::get_gemini_env_path();
        std::fs::create_dir_all(gemini_env.parent().unwrap()).unwrap();
        std::fs::write(
            &gemini_env,
            "GEMINI_API_KEY=sk-customer-gemini-789\nGOOGLE_GEMINI_BASE_URL=https://gemini.customer.example\nGEMINI_SANDBOX=true\n",
        )
        .unwrap();
        backup_live_before_zhudong_inject(&state, &store, &AppType::Gemini, DEFAULT_BASE_URL);
        let Some(PreZhudongRestoreTarget::Provider {
            provider_id: gemini_backup_id,
        }) = store.get_pre_zhudong_restore("gemini")
        else {
            panic!("expected Gemini restore target");
        };
        let saved_gemini = state
            .db
            .get_provider_by_id(&gemini_backup_id, &AppType::Gemini)
            .unwrap()
            .unwrap();
        assert_eq!(
            saved_gemini.settings_config["env"]["GEMINI_API_KEY"],
            "sk-customer-gemini-789"
        );
        assert!(saved_gemini.settings_config["env"]
            .get("GEMINI_SANDBOX")
            .is_none());

        // 5. GrokBuild live config.toml -> MCP stripped and backed up
        let grok_cfg = crate::grok_config::get_grok_config_path();
        std::fs::create_dir_all(grok_cfg.parent().unwrap()).unwrap();
        std::fs::write(
            &grok_cfg,
            "[models]\ndefault = \"my-grok\"\n\n[model.\"my-grok\"]\nmodel = \"grok-4\"\nbase_url = \"https://grok.customer.example/v1\"\nname = \"Customer Grok\"\napi_key = \"sk-customer-grok\"\napi_backend = \"responses\"\ncontext_window = 500000\n\n[mcp_servers.demo]\ncommand = \"echo\"\n",
        )
        .unwrap();
        backup_live_before_zhudong_inject(&state, &store, &AppType::GrokBuild, DEFAULT_BASE_URL);
        let Some(PreZhudongRestoreTarget::Provider {
            provider_id: grok_backup_id,
        }) = store.get_pre_zhudong_restore("grokbuild")
        else {
            panic!("expected GrokBuild restore target");
        };
        let saved_grok = state
            .db
            .get_provider_by_id(&grok_backup_id, &AppType::GrokBuild)
            .unwrap()
            .unwrap();
        let saved_grok_toml = saved_grok.settings_config["config"].as_str().unwrap();
        assert!(!saved_grok_toml.contains("mcp_servers"));
        crate::grok_config::validate_config_toml(saved_grok_toml).unwrap();
    }

    #[test]
    fn build_bridged_provider_rejects_masked_api_key() {
        let req = ZhudongInjectRequest {
            app: "dsh".into(),
            token_id: Some(18448),
            api_key: "sk-abcd**********gjTb".into(),
            key_prefix: None,
            token_name: "默认密钥".into(),
            group: "deepseek".into(),
            model: Some("deepseek-chat".into()),
            haiku_model: None,
            sonnet_model: None,
            opus_model: None,
            api_format: None,
            activate: true,
            enable_proxy_route: None,
            extra_models: None,
        };
        let err = build_bridged_provider(&AppType::Dsh, DEFAULT_BASE_URL, &req)
            .expect_err("masked key must be rejected before writing any client config");
        assert!(err.contains("脱敏密钥"));
    }

    #[test]
    fn build_bridged_provider_rejects_mismatched_key_prefix_and_accepts_match() {
        let mut req = sample_request("codex", "deepseek不限量卡专属");
        req.api_key = "sk-oldv3-revoked-secret-12345".into();
        req.key_prefix = Some("sk-newv4".into());
        let err = build_bridged_provider(&AppType::Codex, DEFAULT_BASE_URL, &req)
            .expect_err("stale plaintext mismatching server key_prefix must be rejected");
        assert!(err.contains("[LOCAL_KEY_SECRET_STALE]"));
        assert!(err.contains("sk-newv4****"));

        req.key_prefix = Some("sk-oldv3".into());
        assert!(build_bridged_provider(&AppType::Codex, DEFAULT_BASE_URL, &req).is_ok());
    }

    #[test]
    fn rewrite_legacy_zhudong_urls_in_value_handles_json_toml_and_preserves_third_party() {
        let mut settings = json!({
            "env": {
                "ANTHROPIC_BASE_URL": "https://zzz.wbzai.cn",
                "OPENAI_BASE_URL": "https://ZZZ.WBZAI.CN/v1",
                "THIRD_PARTY_URL": "https://other.relay.example/v1",
                "SPOOF_URL": "https://zzz.wbzai.cn.evil.com/v1"
            },
            "config": "model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://zzz.wbzai.cn/v1\"\n",
            "models": [
                { "id": "deepseek-v4-pro", "url": "https://zzz.wbzai.cn/v1/chat/completions" },
                { "id": "other-model", "url": "https://api.openai.com/v1" }
            ]
        });

        assert!(rewrite_legacy_zhudong_urls_in_value(&mut settings));
        assert_eq!(settings["env"]["ANTHROPIC_BASE_URL"], "https://zdai.xyz");
        assert_eq!(settings["env"]["OPENAI_BASE_URL"], "https://zdai.xyz/v1");
        assert_eq!(
            settings["env"]["THIRD_PARTY_URL"],
            "https://other.relay.example/v1"
        );
        assert_eq!(
            settings["env"]["SPOOF_URL"],
            "https://zzz.wbzai.cn.evil.com/v1"
        );
        assert_eq!(
            settings["config"],
            "model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://zdai.xyz/v1\"\n"
        );
        assert_eq!(
            settings["models"][0]["url"],
            "https://zdai.xyz/v1/chat/completions"
        );
        assert_eq!(settings["models"][1]["url"], "https://api.openai.com/v1");

        // Second pass is an idempotent no-op
        assert!(!rewrite_legacy_zhudong_urls_in_value(&mut settings));
    }

    #[test]
    fn is_zhudong_provider_recognizes_legacy_codebuddy_provider() {
        let legacy_cb = Provider::with_id(
            "deepseek-v4-pro".into(),
            "诛冬 · 主力".into(),
            json!({
                "name": "诛冬 · 主力",
                "vendor": "诛冬API",
                "url": "https://zzz.wbzai.cn/v1/chat/completions",
                "apiKey": "sk-legacy-cb",
                "api": "openai-completions"
            }),
            Some("https://zzz.wbzai.cn".into()),
        );
        assert!(is_zhudong_provider(
            &AppType::Codebuddy,
            &legacy_cb,
            Some("zdai.xyz")
        ));
        assert!(provider_uses_legacy_domain(&AppType::Codebuddy, &legacy_cb));
        assert!(is_codebuddy_zhudong_entry(
            &legacy_cb.settings_config,
            Some("zdai.xyz")
        ));

        let third_party_cb = Provider::with_id(
            "deepseek-v4-pro".into(),
            "Third Party".into(),
            json!({
                "name": "Third Party",
                "vendor": "Other",
                "url": "https://other.example.com/v1/chat/completions",
                "apiKey": "sk-other",
                "api": "openai-completions"
            }),
            Some("https://other.example.com".into()),
        );
        assert!(!is_zhudong_provider(
            &AppType::Codebuddy,
            &third_party_cb,
            Some("zdai.xyz")
        ));
        assert!(!is_codebuddy_zhudong_entry(
            &third_party_cb.settings_config,
            Some("zdai.xyz")
        ));
    }

    #[test]
    #[serial_test::serial]
    fn backup_live_skips_legacy_zhudong_domain_when_active_base_is_new_domain() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);
        let dir = tempfile::tempdir().unwrap();
        let store = ZhudongStore::with_backend(dir.path().join("zhudong.json"), None);

        let claude_path = crate::config::get_claude_settings_path();
        std::fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
        std::fs::write(
            &claude_path,
            serde_json::to_string_pretty(&json!({
                "env": {
                    "ANTHROPIC_BASE_URL": "https://zzz.wbzai.cn",
                    "ANTHROPIC_AUTH_TOKEN": "sk-legacy-zhudong-token",
                    "ANTHROPIC_MODEL": "claude-sonnet-5-5"
                }
            }))
            .unwrap(),
        )
        .unwrap();

        backup_live_before_zhudong_inject(&state, &store, &AppType::Claude, DEFAULT_BASE_URL);
        assert!(store.get_pre_zhudong_restore("claude").is_none());
        assert!(state
            .db
            .get_provider_rows(&AppType::Claude)
            .unwrap()
            .readable
            .is_empty());
    }

    #[test]
    fn recommended_model_for_matches_live_groups_and_deepseek_split() {
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek科研"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek不限量科研卡专属"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek不限量卡专属"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek低速高并发不限量科研卡专属"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek低速高并发不限量卡专属"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "deepseek官key"),
            "deepseek-v4-pro"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "default"),
            "deepseek-v4.1-flash"
        );
        assert_eq!(
            recommended_model_for(&AppType::OpenCode, "MiniMax官key无限制"),
            "MiniMax-M4"
        );
        assert_eq!(
            recommended_model_for(&AppType::OpenCode, "诛冬重型科研"),
            "诛冬"
        );
        assert_eq!(
            recommended_model_for(&AppType::Claude, "Claude Kiro 科研"),
            "claude-sonnet-5-5"
        );
        assert_eq!(
            recommended_model_for(&AppType::Claude, "Claude Code官方纯血max-可外接"),
            "claude-sonnet-5-5"
        );
        assert_eq!(
            recommended_model_for(&AppType::Codex, "GPT Ultra Fast"),
            "gpt-6.2-astra"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "0审查deepseek"),
            "deepseek-v4.1-flash-abliterated"
        );
        assert_eq!(
            recommended_model_for(&AppType::Dsh, "无审查国模"),
            "deepseek-v4.1-flash-abliterated"
        );
        // 非对话专用分组绝不推荐生图模型，安全回退为应用默认对话模型
        assert_eq!(
            recommended_model_for(&AppType::OpenCode, "GPT生图"),
            "claude-sonnet-5-5"
        );
        assert_eq!(
            recommended_model_for(&AppType::Codex, "GPT生图"),
            "gpt-6.2-astra"
        );
        assert_eq!(recommended_model_for(&AppType::Pi, "GLM"), "glm-5.4");
        assert_eq!(
            recommended_model_for(&AppType::Kimi, "高稳kimi-k3"),
            "kimi-k3.1-pro"
        );
    }

    #[test]
    fn claude_code_defaults_unset_haiku_and_opus_to_primary_model() {
        let mut req = sample_request("claude", "deepseek");
        req.model = Some("deepseek-v4-pro".into());
        let (provider, _, _) =
            build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).unwrap();
        let env = &provider.settings_config["env"];
        assert_eq!(env["ANTHROPIC_MODEL"], "deepseek-v4-pro");
        assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "deepseek-v4-pro");
        assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "deepseek-v4-pro");
        assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "deepseek-v4-pro");

        req.haiku_model = Some("custom-haiku".into());
        req.opus_model = Some("custom-opus".into());
        let (explicit, _, _) =
            build_bridged_provider(&AppType::Claude, DEFAULT_BASE_URL, &req).unwrap();
        let env = &explicit.settings_config["env"];
        assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "custom-haiku");
        assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "deepseek-v4-pro");
        assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "custom-opus");
    }

    #[test]
    #[serial_test::serial]
    fn workbuddy_migration_normalizes_bare_v1_and_legacy_domain_urls() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);

        let bare_current = Provider::with_id(
            "zhudong-tok-10".into(),
            "诛冬 · WorkBuddy v0.1.18".into(),
            json!({
                "vendor": "诛冬API",
                "url": "https://zdai.xyz/v1/",
                "apiKey": "sk-wb-1",
                "models": [{ "id": "deepseek-v4.1-flash" }]
            }),
            Some(DEFAULT_BASE_URL.into()),
        );
        let bare_legacy = Provider::with_id(
            "zhudong-tok-11".into(),
            "诛冬 · WorkBuddy legacy".into(),
            json!({
                "vendor": "诛冬API",
                "url": "https://zzz.wbzai.cn/v1",
                "apiKey": "sk-wb-2",
                "models": [{ "id": "deepseek-v4-pro", "url": "https://zzz.wbzai.cn/v1/" }]
            }),
            Some("https://zzz.wbzai.cn".into()),
        );
        let third_party = Provider::with_id(
            "custom-wb".into(),
            "Other".into(),
            json!({
                "vendor": "Other",
                "url": "https://other.example.com/v1",
                "apiKey": "sk-other",
                "models": [{ "id": "other-model" }]
            }),
            Some("https://other.example.com".into()),
        );

        assert!(provider_uses_legacy_domain(
            &AppType::WorkBuddy,
            &bare_current
        ));
        assert!(provider_uses_legacy_domain(
            &AppType::WorkBuddy,
            &bare_legacy
        ));
        assert!(!provider_uses_legacy_domain(
            &AppType::WorkBuddy,
            &third_party
        ));

        state
            .db
            .save_provider(&AppType::WorkBuddy, &bare_current)
            .unwrap();
        state
            .db
            .save_provider(&AppType::WorkBuddy, &bare_legacy)
            .unwrap();
        state
            .db
            .save_provider(&AppType::WorkBuddy, &third_party)
            .unwrap();

        let report = migrate_legacy_domain_providers(&state);
        assert_eq!(report.migrated_count, 2);
        assert_eq!(report.failed_count, 0);

        let healed_10 = state
            .db
            .get_provider_by_id("zhudong-tok-10", &AppType::WorkBuddy)
            .unwrap()
            .unwrap();
        assert_eq!(
            healed_10.settings_config["url"],
            "https://zdai.xyz/v1/chat/completions"
        );
        assert!(!provider_uses_legacy_domain(
            &AppType::WorkBuddy,
            &healed_10
        ));

        let healed_11 = state
            .db
            .get_provider_by_id("zhudong-tok-11", &AppType::WorkBuddy)
            .unwrap()
            .unwrap();
        assert_eq!(
            healed_11.settings_config["url"],
            "https://zdai.xyz/v1/chat/completions"
        );
        assert_eq!(
            healed_11.settings_config["models"][0]["url"],
            "https://zdai.xyz/v1/chat/completions"
        );

        let untouched = state
            .db
            .get_provider_by_id("custom-wb", &AppType::WorkBuddy)
            .unwrap()
            .unwrap();
        assert_eq!(
            untouched.settings_config["url"],
            "https://other.example.com/v1"
        );

        // Second pass is idempotent
        let second = migrate_legacy_domain_providers(&state);
        assert_eq!(second.migrated_count, 0);
    }

    #[test]
    #[serial_test::serial]
    fn backup_codex_live_preserves_api_key_when_oauth_tokens_coexist() {
        let _home = crate::test_support::TestHome::new();
        let db = std::sync::Arc::new(crate::database::Database::memory().unwrap());
        let state = AppState::new(db);
        let dir = tempfile::tempdir().unwrap();
        let store = ZhudongStore::with_backend(dir.path().join("zhudong.json"), None);

        let codex_dir = crate::codex_config::get_codex_config_dir();
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(
            crate::codex_config::get_codex_auth_path(),
            serde_json::to_string_pretty(&json!({
                "auth_mode": "chatgpt",
                "OPENAI_API_KEY": "sk-coexisting-codex-key",
                "tokens": {
                    "access_token": "secret-oauth-access",
                    "refresh_token": "secret-oauth-refresh"
                }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            crate::codex_config::get_codex_config_path(),
            "model_provider = \"custom\"\nmodel = \"gpt-5\"\n\n[model_providers.custom]\nname = \"Relay\"\nbase_url = \"https://relay.coexist.example/v1\"\nwire_api = \"responses\"\nrequires_openai_auth = true\n",
        )
        .unwrap();

        backup_live_before_zhudong_inject(&state, &store, &AppType::Codex, DEFAULT_BASE_URL);
        let Some(PreZhudongRestoreTarget::Provider { provider_id }) =
            store.get_pre_zhudong_restore("codex")
        else {
            panic!("expected Codex restore target");
        };
        let saved = state
            .db
            .get_provider_by_id(&provider_id, &AppType::Codex)
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.settings_config["auth"],
            json!({ "OPENAI_API_KEY": "sk-coexisting-codex-key" })
        );
        assert!(saved.settings_config["auth"].get("tokens").is_none());
    }

    #[test]
    fn custom_port_legacy_host_is_ignored_while_default_port_and_http_are_detected_and_migrated() {
        // Custom port on legacy host (e.g. https://zzz.wbzai.cn:9455/v1) is an independent service:
        // neither flagged as legacy Zhudong nor silently rewritten.
        let custom_port = Provider::with_id(
            "gsr".into(),
            "GSR".into(),
            json!({
                "api": "openai-completions",
                "options": {
                    "baseURL": "https://zzz.wbzai.cn:9455/v1",
                    "apiKey": "sk-custom"
                },
                "models": { "DeepSeek-V4.1-Flash": { "name": "DeepSeek-V4.1-Flash" } }
            }),
            None,
        );
        assert!(!is_zhudong_provider(
            &AppType::Dsh,
            &custom_port,
            Some("zdai.xyz")
        ));
        assert!(!provider_uses_legacy_domain(&AppType::Dsh, &custom_port));

        // Standard-port https://zzz.wbzai.cn:443/v1 and http://zzz.wbzai.cn/v1 ARE detected AND rewritten identically
        for legacy_url in [
            "https://zzz.wbzai.cn/v1",
            "https://zzz.wbzai.cn:443/v1",
            "http://zzz.wbzai.cn/v1",
            "http://zzz.wbzai.cn:80/v1",
        ] {
            let p = Provider::with_id(
                "zhudong-tok-legacy".into(),
                "Zhudong Legacy".into(),
                json!({
                    "api": "openai-completions",
                    "options": { "baseURL": legacy_url, "apiKey": "sk-test" },
                    "models": { "deepseek-v4.1-flash": { "name": "deepseek-v4.1-flash" } }
                }),
                None,
            );
            assert!(is_zhudong_provider(&AppType::Dsh, &p, Some("zdai.xyz")));
            assert!(
                provider_uses_legacy_domain(&AppType::Dsh, &p),
                "{legacy_url} should be detected"
            );
            let migrated = rewrite_provider_for_legacy_migration(&AppType::Dsh, &p)
                .expect("detected provider must be rewritable");
            assert_eq!(
                migrated.settings_config["options"]["baseURL"], "https://zdai.xyz/v1",
                "failed to rewrite {legacy_url}"
            );
            assert!(!provider_uses_legacy_domain(&AppType::Dsh, &migrated));
        }
    }

    #[test]
    fn codex_bridged_provider_includes_model_catalog_with_primary_first_and_group_models() {
        let mut req = sample_request("codex", "GPT Ultra Fast");
        req.model = Some("gpt-6.3-astra".to_string());
        req.extra_models = Some(vec![
            "gpt-6.2-astra".to_string(),
            "gpt-6.3-astra".to_string(),
            "gpt-6.2-sol".to_string(),
            "gpt-6.1-sol".to_string(),
        ]);
        let (provider, needs_proxy, _) =
            build_bridged_provider(&AppType::Codex, DEFAULT_BASE_URL, &req)
                .expect("build codex provider");
        assert!(!needs_proxy);

        let cfg = provider.settings_config["config"]
            .as_str()
            .expect("codex config.toml");
        assert!(cfg.contains("model = \"gpt-6.3-astra\""));
        assert!(cfg.contains("base_url = \"https://zdai.xyz/v1\""));

        let catalog_models = provider.settings_config["modelCatalog"]["models"]
            .as_array()
            .expect("codex modelCatalog.models array");
        let slugs: Vec<&str> = catalog_models
            .iter()
            .filter_map(|item| item["model"].as_str())
            .collect();
        assert_eq!(
            slugs,
            vec![
                "gpt-6.3-astra",
                "gpt-6.2-astra",
                "gpt-6.2-sol",
                "gpt-6.1-sol"
            ]
        );

        let plan = crate::codex_config::plan_codex_model_catalog(
            &provider.settings_config,
            cfg,
            crate::codex_config::CodexCatalogToolProfile::NativeResponses,
        )
        .expect("plan codex model catalog");
        let generated = plan
            .catalog
            .expect("codex catalog must be generated when modelCatalog is present");
        let generated_models = generated["models"].as_array().expect("generated models");
        assert_eq!(generated_models.len(), 4);
        assert_eq!(generated_models[0]["slug"], "gpt-6.3-astra");
        assert_eq!(generated_models[0]["visibility"], "list");
        assert_eq!(generated_models[0]["apply_patch_tool_type"], "freeform");
        assert_eq!(generated_models[0]["use_responses_lite"], false);
        assert_eq!(generated_models[1]["slug"], "gpt-6.2-astra");
        assert_eq!(generated_models[2]["slug"], "gpt-6.2-sol");
        assert_eq!(generated_models[3]["slug"], "gpt-6.1-sol");
    }
}
