//! 诛冬API（Sub2API v2.4.63-zhudong 原生后端）HTTP 客户端。
//!
//! - 复用上游 `crate::proxy::http_client::no_redirect_for_url`（禁止跨主机重定向泄密与协议降级，同时遵守全局代理与直连自愈）
//! - 全程固定跨平台浏览器形态 `User-Agent`（登录、刷新与全部 `/api/v1/*` 100% 一致，防 `SESSION_BINDING_MISMATCH` 与反爬 `403`）
//! - 严格解析 Sub2API `{"code": 0, "message": "success", "data": ...}` 信封，兼容多态 `code`（int / string）与 `reason` / `metadata`
//! - 金额与配额全链路 1:1 人民币元 `f64`，绝不对原生 `/api/v1/*` 或 `/v1/account/*` 做 500,000 换算
//! - 彻底移除旧版 `POST /api/token/batch/keys`；严禁在日志或错误文本中泄漏任何明文凭据

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use futures::StreamExt;
use regex::Regex;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CACHE_CONTROL,
    CONTENT_ENCODING, CONTENT_TYPE, RETRY_AFTER, USER_AGENT,
};
use serde_json::{json, Value};

use super::types::{
    classify_model_category, fallback_groups, fallback_models, infer_default_modalities,
    infer_vendor, is_known_zhudong_host, is_legacy_zhudong_host, is_masked_api_key, mask_secret,
    normalize_api_key, quota_to_cny, round_cny, zhudong_user_agent, Sub2AccountGroupInfo,
    Sub2AccountKeyInfo, Sub2AvailableGroup, Sub2BalancePurchaseResult, Sub2BoostItem,
    Sub2BoostSummary, Sub2ChannelMonitorSnapshot, Sub2CreatePaymentOrderInput, Sub2GroupMetaItem,
    Sub2KeyModelLimits, Sub2KeyVerificationInput, Sub2ModelPlazaGroup, Sub2ModelPlazaModel,
    Sub2ModelPlazaResponse, Sub2ModelPricing, Sub2MonitorHealth, Sub2MonitorLatency,
    Sub2MonitorMetrics, Sub2MonitorTrendPoint, Sub2PaymentConfig, Sub2PaymentMethod,
    Sub2PaymentOrderResult, Sub2PeakValleyState, Sub2PlanItem, Sub2PublicSettings,
    Sub2RedeemHistoryItem, Sub2RedeemHistoryPage, Sub2StatusMeta, Sub2SubscriptionItem,
    Sub2SubscriptionOverview, Sub2SubscriptionWindowProgress, Sub2UsageModelStat,
    Sub2UsageSnapshot, Sub2UsageStats, Sub2UsageTrendPoint, Sub2VerificationFactors,
    ZhudongCreateTokenInput, ZhudongGroupInfo, ZhudongKeyBilling, ZhudongLogItem, ZhudongLogsPage,
    ZhudongLogsQuery, ZhudongLogsSummary, ZhudongModelInfo, ZhudongPricingSnapshot,
    ZhudongSiteStatus, ZhudongToken, ZhudongTokenListResponse, ZhudongTopupResult,
    ZhudongUpdateTokenInput, ZhudongUserProfile, DEFAULT_PURCHASE_PATH, DEFAULT_QQ_GROUP,
    DEFAULT_QUOTA_PER_UNIT,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const X_API_KEY_HEADER: &str = "X-API-Key";
const NEW_API_USER_HEADER: &str = "New-Api-User";
const LEGACY_PAT_DEPRECATED_HEADER: &str = "x-zhudong-legacy-pat-deprecated";
/// 单次 HTTP 响应体最大原始字节数（16 MiB）
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
/// 单次 HTTP 响应解压后的最大字节数（32 MiB，防压缩炸弹 OOM）
const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

/// 站内管理面鉴权上下文（仅进程内存短生命周期使用）
#[derive(Clone)]
pub enum ZhudongAuth {
    /// Sub2API 原生账密登录签发的短期 Bearer JWT
    Jwt { access_token: String },
    /// Sub2API 个人接口密钥（`uak_...`，通过 `X-API-Key` 发送，免受 IP/UA 漂移影响且不附带 `New-Api-User`）
    PersonalApiKey { api_key: String },
    /// v0.1.x 升级过渡期的历史只读 PAT（仅用于兼容读取并提示迁移）
    LegacyPat { token: String, user_id: Option<i64> },
}

impl std::fmt::Debug for ZhudongAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZhudongAuth::Jwt { .. } => f
                .debug_struct("Jwt")
                .field("access_token", &"[REDACTED]")
                .finish(),
            ZhudongAuth::PersonalApiKey { .. } => f
                .debug_struct("PersonalApiKey")
                .field("api_key", &"[REDACTED]")
                .finish(),
            ZhudongAuth::LegacyPat { user_id, .. } => f
                .debug_struct("LegacyPat")
                .field("token", &"[REDACTED]")
                .field("user_id", user_id)
                .finish(),
        }
    }
}

impl ZhudongAuth {
    pub fn is_jwt(&self) -> bool {
        matches!(self, ZhudongAuth::Jwt { .. })
    }

    pub fn is_personal_api_key(&self) -> bool {
        matches!(self, ZhudongAuth::PersonalApiKey { .. })
    }

    pub fn is_legacy_pat(&self) -> bool {
        matches!(self, ZhudongAuth::LegacyPat { .. })
    }

    pub fn jwt_access_token(&self) -> Option<&str> {
        match self {
            ZhudongAuth::Jwt { access_token } => {
                let t = access_token.trim();
                (!t.is_empty()).then_some(t)
            }
            _ => None,
        }
    }

    fn apply_headers(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, String> {
        let mut req = apply_base_headers(builder);
        match self {
            ZhudongAuth::Jwt { access_token } => {
                let bearer = format!("Bearer {}", access_token.trim());
                let mut val = HeaderValue::from_str(&bearer)
                    .map_err(|_| "JWT Access Token 包含非法请求头字符".to_string())?;
                val.set_sensitive(true);
                req = req.header(AUTHORIZATION, val);
            }
            ZhudongAuth::PersonalApiKey { api_key } => {
                let mut val = HeaderValue::from_str(api_key.trim())
                    .map_err(|_| "个人接口密钥包含非法请求头字符".to_string())?;
                val.set_sensitive(true);
                // Sub2API 个人接口密钥走 X-API-Key，绝不附带 New-Api-User
                req = req.header(X_API_KEY_HEADER, val);
            }
            ZhudongAuth::LegacyPat { token, user_id } => {
                let bearer = format!("Bearer {}", token.trim());
                let mut val = HeaderValue::from_str(&bearer)
                    .map_err(|_| "历史 Access Token 包含非法请求头字符".to_string())?;
                val.set_sensitive(true);
                req = req.header(AUTHORIZATION, val);
                if let Some(uid) = user_id.filter(|&id| id > 0) {
                    req = req.header(NEW_API_USER_HEADER, uid.to_string());
                }
            }
        }
        Ok(req)
    }

    fn active_secrets(&self) -> Vec<&str> {
        match self {
            ZhudongAuth::Jwt { access_token } => {
                let t = access_token.trim();
                if t.is_empty() {
                    Vec::new()
                } else {
                    vec![t]
                }
            }
            ZhudongAuth::PersonalApiKey { api_key } => {
                let k = api_key.trim();
                if k.is_empty() {
                    Vec::new()
                } else {
                    vec![k]
                }
            }
            ZhudongAuth::LegacyPat { token, .. } => {
                let t = token.trim();
                if t.is_empty() {
                    Vec::new()
                } else {
                    vec![t]
                }
            }
        }
    }
}

/// 账密登录成功签发的完整会话包
#[derive(Clone)]
pub struct NativeAuthSessionBundle {
    pub access_token: String,
    pub refresh_token: String,
    pub access_expires_at: Option<i64>,
    pub user: Option<ZhudongUserProfile>,
}

impl std::fmt::Debug for NativeAuthSessionBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeAuthSessionBundle")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("access_expires_at", &self.access_expires_at)
            .field("user_id", &self.user.as_ref().map(|u| u.id))
            .finish()
    }
}

/// `POST /api/v1/auth/login` 解析结果
#[derive(Debug)]
pub enum NativeLoginOutcome {
    Authenticated(Box<NativeAuthSessionBundle>),
    Requires2fa {
        temp_token: String,
        user_email_masked: Option<String>,
        required_factors: Vec<String>,
        passed_factors: Vec<String>,
        next_factor: Option<String>,
    },
}

/// `POST /api/v1/auth/refresh` 语义结果
#[derive(Debug)]
pub enum JwtRefreshResult {
    Refreshed {
        access_token: String,
        refresh_token: String,
        access_expires_at: Option<i64>,
    },
    /// 401（含 `SESSION_BINDING_MISMATCH` / `TOKEN_REVOKED` 等）：会话彻底失效，需清空本地登录态并提示重登
    Unauthorized {
        reason: Option<String>,
        message: String,
    },
    /// 网络/5xx/429 瞬时错误：保留本地会话，不误清空
    TransientError(String),
}

fn apply_base_headers(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder
        .header(USER_AGENT, zhudong_user_agent())
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "identity")
}

/// 检测服务端响应头是否携带 `X-Zhudong-Legacy-PAT-Deprecated: true`
pub fn has_legacy_pat_deprecated_header(headers: &HeaderMap) -> bool {
    headers
        .get(LEGACY_PAT_DEPRECATED_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

/// 从 `Retry-After` 响应头提取等待秒数
pub fn parse_retry_after_seconds(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&secs| secs > 0)
}

/// 判断站内接口错误是否属于 401 鉴权失效（仅管理面 JWT 触发一次单飞刷新并重试）
pub fn is_unauthorized_error(err: &str) -> bool {
    let upper = err.to_ascii_uppercase();
    upper.contains("(HTTP 401)")
        || upper.contains("[UNAUTHORIZED]")
        || upper.contains("[SESSION_BINDING_MISMATCH]")
        || upper.contains("[TOKEN_REVOKED]")
        || err.contains("登录凭据无效或已过期")
}

/// 统一规范化 1-based 分页页码
pub(crate) fn normalize_page_number(page: Option<u32>) -> u32 {
    page.unwrap_or(1).max(1)
}

fn read_bounded<R: Read>(reader: R) -> std::io::Result<Result<Vec<u8>, String>> {
    let mut out = Vec::new();
    reader
        .take((MAX_DECOMPRESSED_BYTES + 1) as u64)
        .read_to_end(&mut out)?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Ok(Err("响应解压后超过安全体积上限".to_string()));
    }
    Ok(Ok(out))
}

/// 解压响应字节并转为 UTF-8 文本（支持空体短路与 gzip / deflate / br / zstd，严格限制解压体积）
pub(crate) fn decode_response_bytes(raw: &[u8], content_encoding: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let encoding = content_encoding.to_ascii_lowercase();
    let decoded = if encoding.contains("gzip") {
        read_bounded(flate2::read::GzDecoder::new(raw))
            .map_err(|e| format!("解压 gzip 响应失败: {e}"))??
    } else if encoding.contains("deflate") {
        match read_bounded(flate2::read::ZlibDecoder::new(raw)) {
            Ok(res) => res?,
            Err(zlib_err) => {
                read_bounded(flate2::read::DeflateDecoder::new(raw)).map_err(|raw_err| {
                    format!("解压 deflate 响应失败 (zlib: {zlib_err}; raw: {raw_err})")
                })??
            }
        }
    } else if encoding.contains("br") {
        read_bounded(brotli::Decompressor::new(raw, 4096))
            .map_err(|e| format!("解压 brotli 响应失败: {e}"))??
    } else if encoding.contains("zstd") {
        let decoder = zstd::stream::read::Decoder::new(raw)
            .map_err(|e| format!("初始化 zstd 解压失败: {e}"))?;
        read_bounded(decoder).map_err(|e| format!("解压 zstd 响应失败: {e}"))??
    } else {
        if raw.len() > MAX_DECOMPRESSED_BYTES {
            return Err("响应解压后超过安全体积上限".to_string());
        }
        raw.to_vec()
    };

    Ok(String::from_utf8_lossy(&decoded).to_string())
}

async fn read_response_text(resp: reqwest::Response) -> Result<(u16, HeaderMap, String), String> {
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err("响应体超过安全体积上限".to_string());
    }

    let mut raw = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取响应体失败: {e}"))?;
        if raw.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("响应体超过安全体积上限".to_string());
        }
        raw.extend_from_slice(&chunk);
    }

    let encoding = headers
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let text = decode_response_bytes(&raw, encoding)?;
    Ok((status, headers, text))
}

/// 对上游返回的错误文本与非 JSON 片段做严格脱敏：
/// 1. 精确抹除当前请求携带的全部活跃密钥（`crate::redact_known_secrets_strict`）；
/// 2. 兜底抹除 `sk-...`、`uak_...`、JWT（`eyJ...`）与 `Bearer <token>` 形态的凭据回显。
pub(crate) fn sanitize_upstream_text(raw: &str, active_secrets: &[&str]) -> String {
    static RE_SK_KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?-u:\b)(?:sk-|uak_)[A-Za-z0-9_-]{8,}").expect("valid key redaction regex")
    });
    static RE_JWT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?-u:\b)")
            .expect("valid JWT redaction regex")
    });
    static RE_BEARER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?-u:\b)Bearer\s+[^\s"',;()\[\]{}<>]+"#)
            .expect("valid Bearer redaction regex")
    });

    let mut known: Vec<String> = active_secrets
        .iter()
        .copied()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    known.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    known.dedup();

    let after_known = crate::redact_known_secrets_strict(raw, &known);
    let after_bearer = RE_BEARER.replace_all(&after_known, "Bearer [REDACTED]");
    let after_jwt = RE_JWT.replace_all(&after_bearer, "[REDACTED_JWT]");
    RE_SK_KEY.replace_all(&after_jwt, "[REDACTED]").into_owned()
}

/// 提取 Sub2API 响应体中的机器原因码（兼容 `reason`、字符串型 `code`、`error.code`、`error.type`）
pub(crate) fn extract_sub2_error_reason(json: &Value) -> Option<String> {
    if let Some(reason) = json
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(reason.to_ascii_uppercase());
    }
    if let Some(code_str) = json
        .get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s.eq_ignore_ascii_case("0")
                && !s.eq_ignore_ascii_case("ok")
                && !s.eq_ignore_ascii_case("success")
        })
    {
        return Some(code_str.to_ascii_uppercase());
    }
    for ptr in ["/error/code", "/error/type", "/data/reason"] {
        if let Some(s) = json
            .pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_ascii_uppercase());
        }
    }
    None
}

fn extract_sub2_error_message(json: &Value, active_secrets: &[&str]) -> String {
    let raw = json
        .get("message")
        .or_else(|| json.pointer("/error/message"))
        .or_else(|| json.get("error").filter(|v| v.is_string()))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    sanitize_upstream_text(raw, active_secrets)
}

/// 判断 Sub2API 信封是否表示失败（兼容多态 `code`: int 0 / string "0"/"OK"/"SUCCESS" 与 compat `success: false`）
pub(crate) fn is_sub2_envelope_error(status: u16, json: &Value) -> bool {
    if !(200..300).contains(&status) {
        return true;
    }
    if json.get("success") == Some(&Value::Bool(false)) {
        return true;
    }
    match json.get("code") {
        Some(Value::Number(n)) => n.as_i64() != Some(0) && n.as_u64() != Some(0),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            !trimmed.is_empty()
                && trimmed != "0"
                && !trimmed.eq_ignore_ascii_case("ok")
                && !trimmed.eq_ignore_ascii_case("success")
        }
        Some(Value::Bool(false)) => true,
        _ => false,
    }
}

/// 将 Sub2API HTTP 状态码 + `reason` + `Retry-After` 精确映射为带结构化前缀 `[CODE]` 的中文错误提示
pub(crate) fn format_sub2_api_error(
    status: u16,
    reason: Option<&str>,
    sanitized_msg: &str,
    retry_after: Option<u64>,
    endpoint: &str,
) -> String {
    let norm_reason = reason.map(|r| r.trim().to_ascii_uppercase());
    let reason_ref = norm_reason.as_deref();
    let lower_msg = sanitized_msg.to_ascii_lowercase();

    match status {
        401 => match reason_ref {
            Some("SESSION_BINDING_MISMATCH") => {
                "[SESSION_BINDING_MISMATCH] 登录会话安全校验失效，请重新登录 (HTTP 401)".to_string()
            }
            Some("TOKEN_REVOKED") => {
                "[TOKEN_REVOKED] 登录会话已被吊销，请重新登录 (HTTP 401)".to_string()
            }
            Some(code) => {
                let detail = if sanitized_msg.is_empty() {
                    "登录凭据无效或已过期，请重新登录"
                } else {
                    sanitized_msg
                };
                format!("[{code}] {detail} (HTTP 401)")
            }
            None => {
                let detail = if sanitized_msg.is_empty() {
                    "登录凭据无效或已过期，请重新登录"
                } else {
                    sanitized_msg
                };
                format!("[UNAUTHORIZED] {detail} (HTTP 401)")
            }
        },
        402 => {
            let suffix = if sanitized_msg.is_empty() {
                String::new()
            } else {
                format!("（{sanitized_msg}）")
            };
            format!(
                "[INSUFFICIENT_QUOTA] 账户余额、密钥额度或套餐周期额度已耗尽，请前往充值页面补充额度{suffix} (HTTP 402)"
            )
        }
        403 => match reason_ref {
            Some("PERSONAL_API_KEY_FORBIDDEN") => {
                "[PERSONAL_API_KEY_FORBIDDEN] 当前个人接口密钥未开启写权限或该操作仅支持账密登录，请前往个人安全设置开启写权限或改用账密登录 (HTTP 403)".to_string()
            }
            Some("SUBSCRIPTION_NOT_FOUND") => {
                "[SUBSCRIPTION_NOT_FOUND] 未找到对应的有效订阅套餐，请检查分组权限或前往购买套餐 (HTTP 403)".to_string()
            }
            Some("SUBSCRIPTION_INVALID") => {
                "[SUBSCRIPTION_INVALID] 当前订阅套餐无效或已过期，请续费后重试 (HTTP 403)".to_string()
            }
            Some("SUBSCRIPTION_SUSPENDED") => {
                "[SUBSCRIPTION_SUSPENDED] 当前订阅套餐已暂停，请检查订阅状态或联系客服 (HTTP 403)".to_string()
            }
            Some("API_KEY_EXPIRED") => {
                "[API_KEY_EXPIRED] 当前 API Key 已过期，请轮换或新建密钥 (HTTP 403)".to_string()
            }
            Some("BALANCE_DISABLED") => {
                "[BALANCE_DISABLED] 当前账号按量余额已禁用，请使用有效订阅套餐或联系客服 (HTTP 403)".to_string()
            }
            Some("BALANCE_PAY_NOT_ALLOWED") => {
                "[BALANCE_PAY_NOT_ALLOWED] 该套餐暂不支持余额直购，请使用在线支付购买 (HTTP 403)".to_string()
            }
            Some("CAPTCHA_REQUIRED") => {
                "[CAPTCHA_REQUIRED] 触发安全人机校验，请前往网页端完成验证后再试 (HTTP 403)".to_string()
            }
            Some(code) => {
                let detail = if sanitized_msg.is_empty() {
                    "无权执行该操作或访问受限"
                } else {
                    sanitized_msg
                };
                format!("[{code}] {detail} (HTTP 403)")
            }
            None => {
                if lower_msg.contains("allow_api_key_write")
                    || lower_msg.contains("personal api key")
                {
                    "[PERSONAL_API_KEY_FORBIDDEN] 当前个人接口密钥未开启写权限，请前往个人安全设置开启写权限或改用账密登录 (HTTP 403)".to_string()
                } else {
                    let detail = if sanitized_msg.is_empty() {
                        "无权访问该接口或操作受限"
                    } else {
                        sanitized_msg
                    };
                    format!("[FORBIDDEN] {detail} (HTTP 403)")
                }
            }
        },
        409 => match reason_ref {
            Some("SUBSCRIPTION_GROUP_CONFLICT") => {
                "[SUBSCRIPTION_GROUP_CONFLICT] 您已拥有冲突分组的有效订阅套餐，无法重复购买 (HTTP 409)".to_string()
            }
            Some("SUBSCRIPTION_ALREADY_ACTIVE") => {
                "[SUBSCRIPTION_ALREADY_ACTIVE] 该订阅套餐当前已在有效期内，无需重复购买 (HTTP 409)".to_string()
            }
            Some("USER_INFLIGHT_REQUESTS_ACTIVE") => {
                "[USER_INFLIGHT_REQUESTS_ACTIVE] 您当前有正在进行的 API 请求，请等待完成后再试 (HTTP 409)".to_string()
            }
            Some("USER_UNSETTLED_BILLING") => {
                "[USER_UNSETTLED_BILLING] 您有尚未结算的账单，请稍后重试 (HTTP 409)".to_string()
            }
            Some(code) => {
                let detail = if sanitized_msg.is_empty() {
                    "请求存在状态冲突，请刷新后重试"
                } else {
                    sanitized_msg
                };
                format!("[{code}] {detail} (HTTP 409)")
            }
            None => {
                let detail = if sanitized_msg.is_empty() {
                    "请求存在状态冲突，请刷新后重试"
                } else {
                    sanitized_msg
                };
                format!("[CONFLICT] {detail} (HTTP 409)")
            }
        },
        429 => {
            let is_concurrency = reason_ref == Some("GATEWAY_CONCURRENCY_LIMIT")
                || lower_msg.contains("concurrency")
                || lower_msg.contains("并发");
            let base_msg = if is_concurrency {
                "触发并发上限（按量通道与订阅套餐并发相互隔离），可稍后重试或购买 24 小时并发卡扩容"
            } else if sanitized_msg.is_empty() {
                "请求过于频繁，请稍后重试"
            } else {
                sanitized_msg
            };
            match retry_after {
                Some(secs) => format!(
                    "[RATE_LIMITED] {base_msg}，请等待 {secs} 秒后再试 (HTTP 429, Retry-After: {secs}s)"
                ),
                None => format!("[RATE_LIMITED] {base_msg} (HTTP 429)"),
            }
        }
        502 => "[UPSTREAM_ERROR] 上游通道临时异常，与您的密钥无关，请稍后重试或切换分组/模型 (HTTP 502)".to_string(),
        _ => {
            let code = reason_ref.unwrap_or("API_ERROR");
            if sanitized_msg.is_empty() {
                format!("[{code}] {endpoint} 请求失败 (HTTP {status})")
            } else {
                format!("[{code}] {sanitized_msg} (HTTP {status})")
            }
        }
    }
}

fn parse_sub2_json_and_check(
    status: u16,
    headers: &HeaderMap,
    body: &str,
    endpoint: &str,
    active_secrets: &[&str],
) -> Result<Value, String> {
    let retry_after = parse_retry_after_seconds(headers);
    let json = match serde_json::from_str::<Value>(body) {
        Ok(v) => v,
        Err(e) => {
            if !(200..300).contains(&status) {
                return Err(format_sub2_api_error(
                    status,
                    None,
                    "",
                    retry_after,
                    endpoint,
                ));
            }
            let prefix: String = body.chars().take(1024).collect();
            let snippet: String = sanitize_upstream_text(&prefix, active_secrets)
                .chars()
                .take(140)
                .collect();
            let safe_err = sanitize_upstream_text(&e.to_string(), active_secrets);
            return Err(format!(
                "[INVALID_RESPONSE] 接口 {endpoint} 返回非 JSON 响应 (HTTP {status}): {safe_err}{}",
                if snippet.is_empty() {
                    String::new()
                } else {
                    format!(" — {snippet}")
                }
            ));
        }
    };

    if is_sub2_envelope_error(status, &json) {
        let reason = extract_sub2_error_reason(&json);
        let msg = extract_sub2_error_message(&json, active_secrets);
        let effective_status = if (200..300).contains(&status) {
            json.get("code")
                .and_then(Value::as_u64)
                .and_then(|c| u16::try_from(c).ok())
                .filter(|c| (400..600).contains(c))
                .unwrap_or(status)
        } else {
            status
        };
        return Err(format_sub2_api_error(
            effective_status,
            reason.as_deref(),
            &msg,
            retry_after,
            endpoint,
        ));
    }

    Ok(json)
}

// ============================================================================
// JSON 字段提取与类型安全转换工具
// ============================================================================

fn str_field(obj: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    String::new()
}

fn opt_str_field(obj: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(s) = obj
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

fn coerce_i64(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(n) = v.as_u64() {
        return i64::try_from(n).ok();
    }
    if let Some(n) = v.as_f64() {
        if n.is_finite() {
            return Some(n.round() as i64);
        }
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if let Ok(n) = trimmed.parse::<i64>() {
            return Some(n);
        }
        if let Ok(n) = trimmed.parse::<f64>() {
            if n.is_finite() {
                return Some(n.round() as i64);
            }
        }
    }
    None
}

fn i64_field(obj: &Value, keys: &[&str]) -> i64 {
    for key in keys {
        if let Some(n) = obj.get(key).and_then(coerce_i64) {
            return n;
        }
    }
    0
}

fn opt_i64_field(obj: &Value, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(v) = obj.get(key) {
            if !v.is_null() {
                if let Some(n) = coerce_i64(v) {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn coerce_f64(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
        return Some(n);
    }
    if let Some(n) = v.as_i64() {
        return Some(n as f64);
    }
    if let Some(n) = v.as_u64() {
        return Some(n as f64);
    }
    v.as_str()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn f64_field(obj: &Value, keys: &[&str]) -> f64 {
    for key in keys {
        if let Some(n) = obj.get(key).and_then(coerce_f64) {
            return n;
        }
    }
    0.0
}

fn opt_f64_field(obj: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(v) = obj.get(key) {
            if !v.is_null() {
                if let Some(n) = coerce_f64(v) {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn bool_field(obj: &Value, keys: &[&str]) -> bool {
    opt_bool_field(obj, keys).unwrap_or(false)
}

fn opt_bool_field(obj: &Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(v) = obj.get(key) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(n) = v.as_i64() {
                return Some(n != 0);
            }
        }
    }
    None
}

fn str_vec_field(obj: &Value, keys: &[&str]) -> Vec<String> {
    for key in keys {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            return arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
    }
    Vec::new()
}

fn i64_vec_field(obj: &Value, keys: &[&str]) -> Vec<i64> {
    for key in keys {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            return arr.iter().filter_map(coerce_i64).collect();
        }
    }
    Vec::new()
}

fn parse_timestamp_secs(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    if v.is_null() {
        return None;
    }
    if let Some(ts) = coerce_i64(v) {
        if ts > 0 {
            return Some(if ts > 1_000_000_000_000 {
                ts / 1000
            } else {
                ts
            });
        }
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp())
}

fn unix_ts_to_shanghai_date(ts: i64) -> Option<String> {
    let offset = chrono::FixedOffset::east_opt(8 * 3600)?;
    let dt = chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&offset);
    Some(dt.format("%Y-%m-%d").to_string())
}

fn shanghai_today_date() -> String {
    let offset = chrono::FixedOffset::east_opt(8 * 3600).expect("valid UTC+8 offset");
    chrono::Utc::now()
        .with_timezone(&offset)
        .format("%Y-%m-%d")
        .to_string()
}

fn shanghai_days_ago_date(days: i64) -> String {
    let offset = chrono::FixedOffset::east_opt(8 * 3600).expect("valid UTC+8 offset");
    (chrono::Utc::now() - chrono::Duration::days(days))
        .with_timezone(&offset)
        .format("%Y-%m-%d")
        .to_string()
}

// ============================================================================
// Sub2API 原生对象解析器（严格 1:1 人民币元，无 500,000 缩放）
// ============================================================================

/// 解析 Sub2API 原生用户对象（`/api/v1/user/profile`、`/api/v1/auth/me`、`/api/v1/auth/login.data.user`）
pub(crate) fn parse_sub2_user_profile(data: &Value) -> Result<ZhudongUserProfile, String> {
    let obj = data.get("user").filter(|u| u.is_object()).unwrap_or(data);
    if !obj.is_object() {
        return Err("用户信息格式异常（缺少用户对象）".to_string());
    }
    let id = i64_field(obj, &["id", "user_id"]);
    let email = str_field(obj, &["email"]);
    let username = {
        let u = str_field(obj, &["username"]);
        if u.trim().is_empty() {
            email.split('@').next().unwrap_or_default().to_string()
        } else {
            u
        }
    };
    if id <= 0 && username.is_empty() && email.is_empty() {
        return Err("未能识别有效的登录用户信息".to_string());
    }
    let display_name = {
        let raw = str_field(obj, &["display_name", "displayName", "nickname"]);
        if raw.trim().is_empty() {
            username.clone()
        } else {
            raw
        }
    };
    let balance = round_cny(f64_field(obj, &["balance"]));
    let total_recharged = round_cny(f64_field(obj, &["total_recharged", "totalRecharged"]));
    let concurrency = {
        let c = i64_field(obj, &["concurrency"]);
        if c > 0 {
            c
        } else {
            100
        }
    };
    let status_text = {
        let s = str_field(obj, &["status"]);
        if s.trim().is_empty() {
            "active".to_string()
        } else {
            s
        }
    };
    let status = if status_text.eq_ignore_ascii_case("active")
        || status_text == "1"
        || i64_field(obj, &["status"]) == 1
    {
        1
    } else {
        0
    };
    let allowed_groups = i64_vec_field(obj, &["allowed_groups", "allowedGroups"]);
    let group = {
        let g = str_field(obj, &["group"]);
        if g.trim().is_empty() {
            "default".to_string()
        } else {
            g
        }
    };

    Ok(ZhudongUserProfile {
        id,
        username,
        display_name,
        email,
        role: {
            let r = str_field(obj, &["role"]);
            if r.is_empty() {
                "user".to_string()
            } else {
                r
            }
        },
        group,
        allowed_groups,
        balance,
        total_recharged,
        concurrency,
        quota: 0,
        used_quota: 0,
        quota_cny: balance,
        used_quota_cny: round_cny((total_recharged - balance).max(0.0)),
        request_count: i64_field(obj, &["request_count", "requestCount"]),
        aff_code: str_field(obj, &["aff_code", "affCode", "referral_code"]),
        status,
        status_text,
        created_at: opt_str_field(obj, &["created_at", "createdAt"]),
        updated_at: opt_str_field(obj, &["updated_at", "updatedAt"]),
    })
}

/// 兼容层解析旧 `/api/user/self`（仅用于升级前残留的非 `uak_` PAT 过渡读取）
fn parse_legacy_user_profile(
    data: &Value,
    quota_per_unit: i64,
) -> Result<ZhudongUserProfile, String> {
    if !data.is_object() {
        return Err("用户信息格式异常（缺少 data 对象）".to_string());
    }
    let id = i64_field(data, &["id"]);
    let username = str_field(data, &["username"]);
    if id <= 0 && username.is_empty() {
        return Err("未能识别有效的登录用户信息".to_string());
    }
    let display_name = {
        let raw = str_field(data, &["display_name", "displayName"]);
        if raw.trim().is_empty() {
            username.clone()
        } else {
            raw
        }
    };
    let quota = i64_field(data, &["quota"]);
    let used_quota = i64_field(data, &["used_quota", "usedQuota"]);
    let balance = quota_to_cny(quota, quota_per_unit);
    let used_cny = quota_to_cny(used_quota, quota_per_unit);
    Ok(ZhudongUserProfile {
        id,
        username,
        display_name,
        email: str_field(data, &["email"]),
        role: "user".to_string(),
        group: {
            let g = str_field(data, &["group"]);
            if g.is_empty() {
                "default".to_string()
            } else {
                g
            }
        },
        allowed_groups: Vec::new(),
        balance,
        total_recharged: round_cny(balance + used_cny),
        concurrency: 100,
        quota,
        used_quota,
        quota_cny: balance,
        used_quota_cny: used_cny,
        request_count: i64_field(data, &["request_count", "requestCount"]),
        aff_code: str_field(data, &["aff_code", "affCode"]),
        status: i32::try_from(i64_field(data, &["status"])).unwrap_or(1),
        status_text: "active".to_string(),
        created_at: None,
        updated_at: None,
    })
}

/// 解析 Sub2API `GET /api/v1/settings/public`
pub(crate) fn parse_public_settings(data: &Value, base_url: &str) -> Sub2PublicSettings {
    let defaults = Sub2PublicSettings::default();
    let site_name = {
        let s = str_field(data, &["site_name", "siteName"]);
        if s.is_empty() {
            defaults.site_name
        } else {
            s
        }
    };
    let api_base_url = {
        let sanitized =
            sanitize_site_url(&str_field(data, &["api_base_url", "apiBaseUrl"]), base_url);
        if sanitized.is_empty() {
            base_url.trim_end_matches('/').to_string()
        } else {
            sanitized.trim_end_matches('/').to_string()
        }
    };
    let doc_url = {
        let sanitized = sanitize_site_url(&str_field(data, &["doc_url", "docUrl"]), base_url);
        if sanitized.is_empty() {
            format!("{api_base_url}/docs?page=quick-start")
        } else {
            sanitized
        }
    };

    Sub2PublicSettings {
        site_name,
        site_subtitle: str_field(data, &["site_subtitle", "siteSubtitle"]),
        api_base_url,
        doc_url,
        version: str_field(data, &["version"]),
        codex_client_version: str_field(data, &["codex_client_version", "codexClientVersion"]),
        server_timezone: {
            let tz = str_field(data, &["server_timezone", "serverTimezone"]);
            if tz.is_empty() {
                defaults.server_timezone
            } else {
                tz
            }
        },
        server_utc_offset: {
            let off = str_field(data, &["server_utc_offset", "serverUtcOffset"]);
            if off.is_empty() {
                defaults.server_utc_offset
            } else {
                off
            }
        },
        registration_enabled: opt_bool_field(
            data,
            &["registration_enabled", "registrationEnabled"],
        )
        .unwrap_or(defaults.registration_enabled),
        email_verify_enabled: opt_bool_field(data, &["email_verify_enabled", "emailVerifyEnabled"])
            .unwrap_or(defaults.email_verify_enabled),
        password_reset_enabled: opt_bool_field(
            data,
            &["password_reset_enabled", "passwordResetEnabled"],
        )
        .unwrap_or(defaults.password_reset_enabled),
        totp_enabled: opt_bool_field(data, &["totp_enabled", "totpEnabled"])
            .unwrap_or(defaults.totp_enabled),
        passkey_enabled: opt_bool_field(data, &["passkey_enabled", "passkeyEnabled"])
            .unwrap_or(defaults.passkey_enabled),
        payment_enabled: opt_bool_field(data, &["payment_enabled", "paymentEnabled"])
            .unwrap_or(defaults.payment_enabled),
        purchase_subscription_enabled: bool_field(
            data,
            &[
                "purchase_subscription_enabled",
                "purchaseSubscriptionEnabled",
            ],
        ),
        purchase_subscription_url: sanitize_site_url(
            &str_field(
                data,
                &["purchase_subscription_url", "purchaseSubscriptionUrl"],
            ),
            base_url,
        ),
        model_plaza_enabled: opt_bool_field(data, &["model_plaza_enabled", "modelPlazaEnabled"])
            .unwrap_or(defaults.model_plaza_enabled),
        model_plaza_require_auth: opt_bool_field(
            data,
            &["model_plaza_require_auth", "modelPlazaRequireAuth"],
        )
        .unwrap_or(defaults.model_plaza_require_auth),
        channel_monitor_enabled: opt_bool_field(
            data,
            &["channel_monitor_enabled", "channelMonitorEnabled"],
        )
        .unwrap_or(defaults.channel_monitor_enabled),
        channel_monitor_hide_throughput: bool_field(
            data,
            &[
                "channel_monitor_hide_throughput",
                "channelMonitorHideThroughput",
            ],
        ),
        affiliate_enabled: bool_field(data, &["affiliate_enabled", "affiliateEnabled"]),
        personal_api_key_enabled: opt_bool_field(
            data,
            &["personal_api_key_enabled", "personalApiKeyEnabled"],
        )
        .unwrap_or(defaults.personal_api_key_enabled),
        api_key_create_verification_enabled: bool_field(
            data,
            &[
                "api_key_create_verification_enabled",
                "apiKeyCreateVerificationEnabled",
            ],
        ),
        turnstile_enabled: bool_field(data, &["turnstile_enabled", "turnstileEnabled"]),
        promo_code_enabled: opt_bool_field(data, &["promo_code_enabled", "promoCodeEnabled"])
            .unwrap_or(defaults.promo_code_enabled),
        teams_enabled: bool_field(data, &["teams_enabled", "teamsEnabled"]),
    }
}

/// 解析 `GET /api/v1/public/status-meta`（兼容 `effective_multiplier` 缺省与 `is_valley`/`is_peak` 仅在峰谷组出现）
pub(crate) fn parse_status_meta(data: &Value) -> Sub2StatusMeta {
    let peak_valley_state = data
        .get("peak_valley_state")
        .filter(|v| v.is_object())
        .map(|pv| Sub2PeakValleyState {
            timezone: str_field(pv, &["timezone"]),
            now: str_field(pv, &["now"]),
            is_workday: bool_field(pv, &["is_workday", "isWorkday"]),
            is_peak: bool_field(pv, &["is_peak", "isPeak"]),
            is_valley: bool_field(pv, &["is_valley", "isValley"]),
            period: str_field(pv, &["period"]),
            current_ratio: f64_field(pv, &["current_ratio", "ratio", "multiplier"]),
            ratio: f64_field(pv, &["ratio", "current_ratio", "multiplier"]),
            multiplier: f64_field(pv, &["multiplier", "current_ratio", "ratio"]),
            peak_ratio: f64_field(pv, &["peak_ratio", "peakRatio"]),
            valley_ratio: f64_field(pv, &["valley_ratio", "valleyRatio"]),
            label: str_field(pv, &["label"]),
            next_transition_hint: str_field(
                pv,
                &["next_transition_hint", "next_change", "nextTransitionHint"],
            ),
            next_change: str_field(pv, &["next_change", "next_transition_hint"]),
            next_transition_at: str_field(pv, &["next_transition_at", "nextTransitionAt"]),
        });

    let groups_meta = data
        .get("groups_meta")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    if !g.is_object() {
                        return None;
                    }
                    let name = str_field(g, &["name", "group_name", "groupName"]);
                    if name.trim().is_empty() {
                        return None;
                    }
                    let group_name = {
                        let gn = str_field(g, &["group_name", "groupName"]);
                        if gn.is_empty() {
                            name.clone()
                        } else {
                            gn
                        }
                    };
                    let subscription_type = {
                        let s = str_field(g, &["subscription_type", "subscriptionType"]);
                        if s.is_empty() {
                            "standard".to_string()
                        } else {
                            s
                        }
                    };
                    let billing_type = {
                        let b = str_field(g, &["billing_type", "billingType"]);
                        if b.is_empty() {
                            "token".to_string()
                        } else {
                            b
                        }
                    };
                    let is_subscription = opt_bool_field(g, &["is_subscription", "isSubscription"])
                        .unwrap_or_else(|| {
                            billing_type.eq_ignore_ascii_case("subscription")
                                || subscription_type.eq_ignore_ascii_case("subscription")
                        });
                    Some(Sub2GroupMetaItem {
                        group_id: i64_field(g, &["group_id", "id"]),
                        name,
                        group_name,
                        description: str_field(g, &["description"]),
                        platform: str_field(g, &["platform"]),
                        rate_multiplier: f64_field(g, &["rate_multiplier", "rateMultiplier"]),
                        effective_multiplier: opt_f64_field(
                            g,
                            &["effective_multiplier", "effectiveMultiplier"],
                        ),
                        subscription_type,
                        is_subscription,
                        billing_type,
                        billing_label: str_field(g, &["billing_label", "billingLabel"]),
                        ratio_label: str_field(g, &["ratio_label", "ratioLabel", "billing_label"]),
                        is_valley: opt_bool_field(g, &["is_valley", "isValley"]),
                        is_peak: opt_bool_field(g, &["is_peak", "isPeak"]),
                        tags: str_vec_field(g, &["tags"]),
                        cache_applicable: bool_field(g, &["cache_applicable", "cacheApplicable"]),
                        online_accounts: i64_field(g, &["online_accounts", "onlineAccounts"]),
                        total_accounts: i64_field(g, &["total_accounts", "totalAccounts"]),
                        online_channels: i64_field(g, &["online_channels", "onlineChannels"]),
                        total_channels: i64_field(g, &["total_channels", "totalChannels"]),
                        configured_models: str_vec_field(
                            g,
                            &["configured_models", "configuredModels"],
                        ),
                        vendor_cluster: str_field(g, &["vendor_cluster", "vendorCluster"]),
                        vendor: str_field(g, &["vendor"]),
                        sort_order: i64_field(g, &["sort_order", "sortOrder"]),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Sub2StatusMeta {
        peak_valley_state,
        groups_meta,
        updated_at: opt_str_field(data, &["updated_at", "updatedAt"]),
    }
}

fn parse_monitor_latency(val: Option<&Value>) -> Option<Sub2MonitorLatency> {
    let obj = val?.as_object()?;
    let v = Value::Object(obj.clone());
    Some(Sub2MonitorLatency {
        sample_count: i64_field(&v, &["sample_count", "sampleCount"]),
        p50_ms: f64_field(&v, &["p50_ms", "p50Ms"]),
        p90_ms: f64_field(&v, &["p90_ms", "p90Ms"]),
        p95_ms: f64_field(&v, &["p95_ms", "p95Ms"]),
        avg_ms: f64_field(&v, &["avg_ms", "avgMs"]),
    })
}

fn parse_monitor_metrics(val: Option<&Value>) -> Option<Sub2MonitorMetrics> {
    let v = val.filter(|v| v.is_object())?;
    Some(Sub2MonitorMetrics {
        success_requests: i64_field(v, &["success_requests", "successRequests"]),
        error_requests: i64_field(v, &["error_requests", "errorRequests"]),
        request_count: i64_field(v, &["request_count", "requestCount"]),
        has_traffic: bool_field(v, &["has_traffic", "hasTraffic"]),
        input_tokens: i64_field(v, &["input_tokens", "inputTokens"]),
        output_tokens: i64_field(v, &["output_tokens", "outputTokens"]),
        cache_creation_tokens: i64_field(v, &["cache_creation_tokens", "cacheCreationTokens"]),
        cache_read_tokens: i64_field(v, &["cache_read_tokens", "cacheReadTokens"]),
        token_count: i64_field(v, &["token_count", "tokenCount"]),
        rpm: f64_field(v, &["rpm"]),
        tpm: f64_field(v, &["tpm"]),
        error_rate: f64_field(v, &["error_rate", "errorRate"]),
        success_rate: f64_field(v, &["success_rate", "successRate"]),
        cache_rate: f64_field(v, &["cache_rate", "cacheRate"]),
        ttft: parse_monitor_latency(v.get("ttft")),
        duration: parse_monitor_latency(v.get("duration")),
    })
}

fn parse_monitor_health(val: Option<&Value>) -> Option<Sub2MonitorHealth> {
    let v = val.filter(|v| v.is_object())?;
    Some(Sub2MonitorHealth {
        overall: str_field(v, &["overall"]),
        error_rate: str_field(v, &["error_rate", "errorRate"]),
        ttft: str_field(v, &["ttft"]),
        cache: str_field(v, &["cache"]),
        score: f64_field(v, &["score"]),
        error_rate_score: f64_field(v, &["error_rate_score", "errorRateScore"]),
        ttft_score: f64_field(v, &["ttft_score", "ttftScore"]),
        cache_score: f64_field(v, &["cache_score", "cacheScore"]),
        minimum_sample: i64_field(v, &["minimum_sample", "minimumSample"]),
    })
}

/// 解析 `GET /api/v1/public/channel-monitor-v2/snapshot`（兼容可空数组与吞吐隐藏模式）
pub(crate) fn parse_channel_monitor_snapshot(data: &Value) -> Sub2ChannelMonitorSnapshot {
    let config = data.get("config").unwrap_or(&Value::Null);
    let coverage = data.get("coverage").unwrap_or(&Value::Null);
    let platforms = config
        .get("platforms")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|p| opt_bool_field(p, &["enabled"]).unwrap_or(true))
                .filter_map(|p| opt_str_field(p, &["platform", "name"]))
                .collect()
        })
        .unwrap_or_default();
    let trend = data
        .get("trend")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|p| p.is_object())
                .map(|p| Sub2MonitorTrendPoint {
                    bucket_start: str_field(p, &["bucket_start", "bucketStart", "timestamp"]),
                    metrics: parse_monitor_metrics(p.get("metrics")),
                    health: parse_monitor_health(p.get("health")),
                })
                .collect()
        })
        .unwrap_or_default();

    Sub2ChannelMonitorSnapshot {
        enabled: opt_bool_field(config, &["enabled"]).unwrap_or(true),
        refresh_interval_seconds: {
            let secs = i64_field(
                config,
                &["refresh_interval_seconds", "refreshIntervalSeconds"],
            );
            if secs > 0 {
                secs
            } else {
                60
            }
        },
        computed_at: opt_str_field(coverage, &["computed_at", "computedAt"]),
        data_through: opt_str_field(coverage, &["data_through", "dataThrough"]),
        aggregation_lag_seconds: opt_i64_field(
            coverage,
            &["aggregation_lag_seconds", "aggregationLagSeconds"],
        ),
        metrics: parse_monitor_metrics(data.get("metrics")),
        health: parse_monitor_health(data.get("health")),
        trend,
        platforms,
    }
}

/// 解析 Sub2API 原生 Key 条目（`/api/v1/keys` 列表、创建或轮换返回；1:1 人民币元，绝不乘除 500,000）
pub(crate) fn parse_sub2_key_item(
    item: &Value,
    group_name_map: &HashMap<i64, String>,
) -> ZhudongToken {
    let id = i64_field(item, &["id"]);
    let raw_key = str_field(item, &["key"]);
    let has_plaintext = !raw_key.trim().is_empty() && !is_masked_api_key(&raw_key);
    let key = if has_plaintext {
        normalize_api_key(&raw_key)
    } else {
        String::new()
    };
    let key_prefix = {
        let raw_prefix = str_field(item, &["key_prefix", "keyPrefix"]);
        if !raw_prefix.trim().is_empty() {
            raw_prefix
        } else if has_plaintext {
            key.chars().take(10).collect()
        } else {
            String::new()
        }
    };
    let masked_key = if has_plaintext {
        mask_secret(&key)
    } else if !key_prefix.is_empty() {
        if key_prefix.contains('*') || key_prefix.contains("...") {
            key_prefix.clone()
        } else {
            format!("{key_prefix}****")
        }
    } else {
        "sk-****".to_string()
    };

    let status_text = {
        let s = str_field(item, &["status"]);
        if s.trim().is_empty() {
            "active".to_string()
        } else {
            s
        }
    };
    let status = if status_text.eq_ignore_ascii_case("active")
        || status_text == "1"
        || i64_field(item, &["status"]) == 1
    {
        1
    } else {
        0
    };

    // Sub2API 原生字段：`quota`（人民币元，0 = 无限）、`quota_used`（已用人民币元）
    let quota_cny = round_cny(f64_field(item, &["quota"]));
    let used_cny = round_cny(f64_field(item, &["quota_used", "quotaUsed"]));
    let unlimited_quota = quota_cny <= 0.0;
    let remain_cny = if unlimited_quota {
        0.0
    } else {
        round_cny((quota_cny - used_cny).max(0.0))
    };

    let mut group_ids = i64_vec_field(item, &["group_ids", "groupIds"]);
    let group_id = opt_i64_field(item, &["group_id", "groupId"])
        .filter(|&gid| gid > 0)
        .or_else(|| group_ids.iter().copied().find(|&gid| gid > 0));
    if let Some(gid) = group_id {
        if !group_ids.contains(&gid) {
            group_ids.insert(0, gid);
        }
    }
    let group = item
        .pointer("/group/name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| opt_str_field(item, &["group_name", "groupName"]))
        .or_else(|| group_id.and_then(|gid| group_name_map.get(&gid).cloned()))
        .or_else(|| {
            group_ids
                .iter()
                .find_map(|gid| group_name_map.get(gid).cloned())
        })
        .or_else(|| {
            item.get("group")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "default".to_string());

    let expires_at = opt_str_field(item, &["expires_at", "expiresAt"]);
    let expired_time =
        parse_timestamp_secs(item.get("expires_at").or_else(|| item.get("expiresAt")))
            .unwrap_or(-1);
    let created_time =
        parse_timestamp_secs(item.get("created_at").or_else(|| item.get("createdAt"))).unwrap_or(0);
    let accessed_time = parse_timestamp_secs(
        item.get("last_used_at")
            .or_else(|| item.get("updated_at"))
            .or_else(|| item.get("updatedAt")),
    )
    .unwrap_or(created_time);

    let model_limits_enabled = bool_field(item, &["model_limits_enabled", "modelLimitsEnabled"]);
    let model_limits_list = str_vec_field(item, &["model_limits", "modelLimits"]);
    let model_limits = if !model_limits_list.is_empty() {
        model_limits_list.join(",")
    } else {
        str_field(item, &["model_limits", "modelLimits"])
    };

    ZhudongToken {
        id,
        name: str_field(item, &["name"]),
        key,
        key_prefix,
        masked_key,
        has_plaintext,
        status,
        status_text,
        remain_quota: 0,
        used_quota: 0,
        quota_cny,
        remain_cny,
        used_cny,
        unlimited_quota,
        group_id,
        group_ids,
        group,
        expired_time,
        expires_at,
        created_time,
        accessed_time,
        model_limits_enabled,
        model_limits,
        model_limits_list,
        concurrency_limit: opt_i64_field(item, &["concurrency_limit", "concurrencyLimit"])
            .filter(|&v| v > 0),
        rate_limit_5h: opt_f64_field(item, &["rate_limit_5h", "rateLimit5h"]).filter(|&v| v > 0.0),
        rate_limit_1d: opt_f64_field(item, &["rate_limit_1d", "rateLimit1d"]).filter(|&v| v > 0.0),
        rate_limit_7d: opt_f64_field(item, &["rate_limit_7d", "rateLimit7d"]).filter(|&v| v > 0.0),
        needs_rotation: bool_field(item, &["needs_rotation", "needsRotation"]),
        has_sealed_secret: bool_field(item, &["has_sealed_secret", "hasSealedSecret"]),
    }
}

fn parse_model_pricing(val: Option<&Value>) -> Option<Sub2ModelPricing> {
    let obj = val.filter(|v| v.is_object())?;
    let input_price = round_cny(f64_field(
        obj,
        &[
            "input_price",
            "inputPrice",
            "input",
            "per_call",
            "perCall",
            "price",
        ],
    ));
    let output_price = round_cny(f64_field(obj, &["output_price", "outputPrice", "output"]));
    let cache_read_price =
        opt_f64_field(obj, &["cache_read_price", "cacheReadPrice", "cache_read"]).map(round_cny);
    let cache_creation_price = opt_f64_field(
        obj,
        &["cache_creation_price", "cacheCreationPrice", "cache_write"],
    )
    .map(round_cny);
    Some(Sub2ModelPricing {
        input_price,
        output_price,
        cache_read_price,
        cache_creation_price,
    })
}

/// 解析 `GET /api/v1/model-plaza`
pub(crate) fn parse_model_plaza(data: &Value) -> Sub2ModelPlazaResponse {
    let description = str_field(data, &["description"]);
    let groups = data
        .get("groups")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|g| g.is_object())
                .map(|g| {
                    let models = g
                        .get("models")
                        .and_then(Value::as_array)
                        .map(|m_arr| {
                            m_arr
                                .iter()
                                .filter(|m| m.is_object())
                                .map(|m| {
                                    let name = str_field(m, &["name", "id"]);
                                    let billing_type = {
                                        let bt = str_field(m, &["billing_type", "billingType"]);
                                        if bt.is_empty() {
                                            "token".to_string()
                                        } else {
                                            bt
                                        }
                                    };
                                    Sub2ModelPlazaModel {
                                        name,
                                        platform: str_field(m, &["platform"]),
                                        pricing: parse_model_pricing(m.get("pricing")),
                                        official_pricing: parse_model_pricing(
                                            m.get("official_pricing")
                                                .or_else(|| m.get("officialPricing")),
                                        ),
                                        long_context_basis: opt_str_field(
                                            m,
                                            &["long_context_basis", "longContextBasis"],
                                        ),
                                        time_pricing: bool_field(
                                            m,
                                            &["time_pricing", "timePricing"],
                                        ),
                                        context_window: opt_i64_field(
                                            m,
                                            &["context_window", "contextWindow"],
                                        ),
                                        max_output_tokens: opt_i64_field(
                                            m,
                                            &["max_output_tokens", "maxOutputTokens"],
                                        ),
                                        input_modalities: str_vec_field(
                                            m,
                                            &["input_modalities", "inputModalities"],
                                        ),
                                        output_modalities: str_vec_field(
                                            m,
                                            &["output_modalities", "outputModalities"],
                                        ),
                                        reasoning: bool_field(m, &["reasoning"]),
                                        tool_call: bool_field(m, &["tool_call", "toolCall"]),
                                        family: str_field(m, &["family"]),
                                        billing_type,
                                    }
                                })
                                .filter(|m| !m.name.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();

                    Sub2ModelPlazaGroup {
                        id: i64_field(g, &["id", "group_id"]),
                        name: str_field(g, &["name"]),
                        description: str_field(g, &["description"]),
                        platform: str_field(g, &["platform"]),
                        subscription_type: {
                            let s = str_field(g, &["subscription_type", "subscriptionType"]);
                            if !s.is_empty() {
                                s
                            } else if bool_field(g, &["is_subscription", "isSubscription"])
                                || str_field(g, &["billing_type", "billingType"])
                                    .eq_ignore_ascii_case("subscription")
                            {
                                "subscription".to_string()
                            } else {
                                "standard".to_string()
                            }
                        },
                        rate_multiplier: f64_field(g, &["rate_multiplier", "rateMultiplier"]),
                        user_rate_multiplier: opt_f64_field(
                            g,
                            &["user_rate_multiplier", "userRateMultiplier"],
                        ),
                        peak_rate_enabled: bool_field(g, &["peak_rate_enabled", "peakRateEnabled"]),
                        peak_start: opt_str_field(g, &["peak_start", "peakStart"]),
                        peak_end: opt_str_field(g, &["peak_end", "peakEnd"]),
                        peak_rate_multiplier: opt_f64_field(
                            g,
                            &["peak_rate_multiplier", "peakRateMultiplier"],
                        ),
                        is_exclusive: bool_field(g, &["is_exclusive", "isExclusive"]),
                        models,
                    }
                })
                .filter(|g| !g.name.is_empty())
                .collect()
        })
        .unwrap_or_default();

    Sub2ModelPlazaResponse {
        description,
        groups,
    }
}

fn normalize_model_billing_type(raw: &str, group_billing_type: &str) -> String {
    let r = raw.trim();
    if r.eq_ignore_ascii_case("per_call") || group_billing_type.eq_ignore_ascii_case("per_call") {
        "per_call".to_string()
    } else if r.eq_ignore_ascii_case("group") {
        "group".to_string()
    } else {
        "token".to_string()
    }
}

fn resolve_model_modalities_and_category(
    model_id: &str,
    raw_in: &[String],
    raw_out: &[String],
) -> (Vec<String>, Vec<String>, String, bool) {
    let category = classify_model_category(model_id, raw_in, raw_out);
    let (def_in, def_out) = infer_default_modalities(model_id, category);
    let input_modalities = if raw_in.is_empty() {
        def_in
    } else {
        raw_in.to_vec()
    };
    let output_modalities = if raw_out.is_empty() {
        def_out
    } else {
        raw_out.to_vec()
    };
    (
        input_modalities,
        output_modalities,
        category.to_string(),
        category == "chat",
    )
}

fn build_group_info_from_meta(
    g: &Sub2GroupMetaItem,
    avail: Option<&Sub2AvailableGroup>,
    has_avail_filter: bool,
    peak_valley_state: Option<&Sub2PeakValleyState>,
    fallback_g: &[ZhudongGroupInfo],
) -> ZhudongGroupInfo {
    let is_subscription = g.is_subscription
        || g.billing_type.eq_ignore_ascii_case("subscription")
        || g.subscription_type.eq_ignore_ascii_case("subscription")
        || avail.is_some_and(|a| a.subscription_type.eq_ignore_ascii_case("subscription"));
    let billing_type = if is_subscription {
        "subscription".to_string()
    } else if !g.billing_type.is_empty() {
        g.billing_type.clone()
    } else {
        "token".to_string()
    };
    let subscription_type = if is_subscription {
        "subscription".to_string()
    } else if !g.subscription_type.is_empty() {
        g.subscription_type.clone()
    } else {
        "standard".to_string()
    };
    let is_peak_valley = billing_type.eq_ignore_ascii_case("peak_valley");
    let user_mult = avail.and_then(|a| a.user_rate_multiplier);
    let base_rate = if g.rate_multiplier > 0.0 {
        g.rate_multiplier
    } else {
        avail.map(|a| a.rate_multiplier).unwrap_or(0.0)
    };
    let pv = peak_valley_state.filter(|_| is_peak_valley);
    let live_pv_ratio = g
        .effective_multiplier
        .or_else(|| pv.map(|p| p.current_ratio).filter(|&v| v > 0.0));
    let (ratio, effective_multiplier) = if is_subscription {
        (0.0, None)
    } else if billing_type.eq_ignore_ascii_case("per_call") {
        (user_mult.unwrap_or(base_rate), g.effective_multiplier)
    } else {
        let r = user_mult.or(live_pv_ratio).unwrap_or(base_rate);
        (r, user_mult.or(live_pv_ratio).or(Some(base_rate)))
    };
    let billing_label = if !g.billing_label.is_empty() {
        g.billing_label.clone()
    } else if is_subscription {
        "套餐不限量".to_string()
    } else {
        String::new()
    };
    let ratio_label = if !g.ratio_label.is_empty() {
        g.ratio_label.clone()
    } else if !billing_label.is_empty() {
        billing_label.clone()
    } else if is_subscription {
        "套餐专属".to_string()
    } else if billing_type.eq_ignore_ascii_case("per_call") {
        "按次计费".to_string()
    } else {
        format!("{ratio:.2}x")
    };
    let description = if !g.description.trim().is_empty() {
        g.description.clone()
    } else {
        avail.map(|a| a.description.clone()).unwrap_or_default()
    };
    let platform = if !g.platform.trim().is_empty() {
        g.platform.clone()
    } else {
        avail.map(|a| a.platform.clone()).unwrap_or_default()
    };
    let is_valley = g.is_valley.or_else(|| pv.map(|p| p.is_valley));
    let is_peak = g.is_peak.or_else(|| pv.map(|p| p.is_peak));
    let peak_rate_multiplier = pv.map(|p| p.peak_ratio).filter(|&v| v > 0.0);
    let valley_rate_multiplier = pv.map(|p| p.valley_ratio).filter(|&v| v > 0.0);

    ZhudongGroupInfo {
        id: (g.group_id > 0).then_some(g.group_id),
        name: g.name.clone(),
        ratio,
        user_rate_multiplier: user_mult,
        effective_multiplier,
        ratio_label,
        billing_label,
        billing_type,
        subscription_type,
        is_subscription,
        platform,
        description,
        highlight: fallback_g
            .iter()
            .find(|fg| fg.name == g.name)
            .is_some_and(|fg| fg.highlight),
        usable: !has_avail_filter || avail.is_some(),
        is_exclusive: avail.is_some_and(|a| a.is_exclusive),
        peak_rate_enabled: is_peak_valley,
        // 绝不伪造硬编码峰谷时段，由服务端动态提供
        peak_start: None,
        peak_end: None,
        peak_rate_multiplier,
        valley_rate_multiplier,
        is_valley,
        is_peak,
        online_channels: Some(g.online_channels),
        total_channels: Some(g.total_channels),
    }
}

fn build_group_info_from_available(
    a: &Sub2AvailableGroup,
    fallback_g: &[ZhudongGroupInfo],
) -> ZhudongGroupInfo {
    let is_subscription = a.subscription_type.eq_ignore_ascii_case("subscription");
    let billing_type = if is_subscription {
        "subscription".to_string()
    } else {
        "token".to_string()
    };
    let ratio = if is_subscription {
        0.0
    } else {
        a.user_rate_multiplier.unwrap_or(a.rate_multiplier)
    };
    let billing_label = if is_subscription {
        "套餐不限量".to_string()
    } else {
        String::new()
    };
    let ratio_label = if is_subscription {
        "套餐专属".to_string()
    } else {
        format!("{ratio:.2}x")
    };
    ZhudongGroupInfo {
        id: (a.id > 0).then_some(a.id),
        name: a.name.clone(),
        ratio,
        user_rate_multiplier: a.user_rate_multiplier,
        effective_multiplier: (!is_subscription).then_some(ratio),
        ratio_label,
        billing_label,
        billing_type,
        subscription_type: if is_subscription {
            "subscription".to_string()
        } else {
            a.subscription_type.clone()
        },
        is_subscription,
        platform: a.platform.clone(),
        description: a.description.clone(),
        highlight: fallback_g
            .iter()
            .find(|fg| fg.name == a.name)
            .is_some_and(|fg| fg.highlight),
        usable: true,
        is_exclusive: a.is_exclusive,
        peak_rate_enabled: false,
        peak_start: None,
        peak_end: None,
        peak_rate_multiplier: None,
        valley_rate_multiplier: None,
        is_valley: None,
        is_peak: None,
        online_channels: None,
        total_channels: None,
    }
}

fn push_meta_configured_models(
    g: &Sub2GroupMetaItem,
    fallback_model_map: &HashMap<&str, &ZhudongModelInfo>,
    model_order: &mut Vec<String>,
    model_map: &mut HashMap<String, ZhudongModelInfo>,
) {
    let normalized_group_billing = normalize_model_billing_type("", &g.billing_type);
    for model_id in &g.configured_models {
        if let Some(existing) = model_map.get_mut(model_id) {
            if !existing.groups.contains(&g.name) {
                existing.groups.push(g.name.clone());
            }
        } else {
            let (input_modalities, output_modalities, model_category, is_chat_model) =
                resolve_model_modalities_and_category(model_id, &[], &[]);
            let info = if let Some(fb) = fallback_model_map.get(model_id.as_str()) {
                let mut cloned = (*fb).clone();
                cloned.groups = vec![g.name.clone()];
                cloned.billing_type =
                    normalize_model_billing_type(&cloned.billing_type, &g.billing_type);
                cloned.input_modalities = input_modalities;
                cloned.output_modalities = output_modalities;
                cloned.model_category = model_category;
                cloned.is_chat_model = is_chat_model;
                cloned
            } else {
                ZhudongModelInfo {
                    id: model_id.clone(),
                    vendor: infer_vendor(model_id),
                    protocol: if g.platform.eq_ignore_ascii_case("anthropic") {
                        "Anthropic / OpenAI".to_string()
                    } else if model_category == "image" {
                        "OpenAI Images".to_string()
                    } else {
                        "OpenAI Chat".to_string()
                    },
                    groups: vec![g.name.clone()],
                    billing_type: normalized_group_billing.clone(),
                    input_price_cny: 0.0,
                    output_price_cny: 0.0,
                    model_ratio: 0.0,
                    completion_ratio: 1.0,
                    tag: String::new(),
                    description: String::new(),
                    cache_read_price_cny: None,
                    long_context_basis: None,
                    context_window: None,
                    max_output_tokens: None,
                    input_modalities,
                    output_modalities,
                    model_category,
                    is_chat_model,
                    reasoning: false,
                    tool_call: false,
                    family: String::new(),
                }
            };
            model_order.push(model_id.clone());
            model_map.insert(model_id.clone(), info);
        }
    }
}

/// 将在线模型广场、公开 `status-meta`、当前用户可用分组与内置兜底合并为统一的 `ZhudongPricingSnapshot`：
/// - 在线数据（`model-plaza` / `status-meta` / `available`）100% 权威，绝不复活已下架的兜底分组或模型；
/// - 优先按 `group_id` 关联元数据（兜底按 `name`），支持分组更名与实时新增/下架同步；
/// - 完整透传模型 `input_modalities` / `output_modalities` / `model_category` / `is_chat_model`。
pub fn build_pricing_from_plaza_and_meta(
    plaza: Option<&Sub2ModelPlazaResponse>,
    meta: Option<&Sub2StatusMeta>,
    available: Option<&[Sub2AvailableGroup]>,
) -> ZhudongPricingSnapshot {
    let peak_valley_state = meta.and_then(|m| m.peak_valley_state.clone());
    let fallback_g = fallback_groups();
    let fallback_m = fallback_models();

    let meta_by_id: HashMap<i64, &Sub2GroupMetaItem> = meta
        .map(|m| {
            m.groups_meta
                .iter()
                .filter(|g| g.group_id > 0)
                .map(|g| (g.group_id, g))
                .collect()
        })
        .unwrap_or_default();
    let meta_by_name: HashMap<&str, &Sub2GroupMetaItem> = meta
        .map(|m| m.groups_meta.iter().map(|g| (g.name.as_str(), g)).collect())
        .unwrap_or_default();
    let avail_by_id: HashMap<i64, &Sub2AvailableGroup> = available
        .map(|list| {
            list.iter()
                .filter(|g| g.id > 0)
                .map(|g| (g.id, g))
                .collect()
        })
        .unwrap_or_default();
    let avail_by_name: HashMap<&str, &Sub2AvailableGroup> = available
        .map(|list| list.iter().map(|g| (g.name.as_str(), g)).collect())
        .unwrap_or_default();
    let has_avail_filter = available.is_some_and(|list| !list.is_empty());
    let fallback_model_map: HashMap<&str, &ZhudongModelInfo> =
        fallback_m.iter().map(|m| (m.id.as_str(), m)).collect();

    let find_meta = |id: i64, name: &str| -> Option<&Sub2GroupMetaItem> {
        meta_by_id
            .get(&id)
            .copied()
            .or_else(|| meta_by_name.get(name).copied())
    };
    let find_avail = |id: i64, name: &str| -> Option<&Sub2AvailableGroup> {
        avail_by_id
            .get(&id)
            .copied()
            .or_else(|| avail_by_name.get(name).copied())
    };

    if let Some(plaza) = plaza.filter(|p| !p.groups.is_empty()) {
        let mut groups = Vec::with_capacity(plaza.groups.len());
        let mut model_map: HashMap<String, ZhudongModelInfo> = HashMap::new();
        let mut model_order: Vec<String> = Vec::new();
        let mut live_modalities_seen: HashSet<String> = HashSet::new();
        let mut seen_group_ids: HashSet<i64> = HashSet::new();
        let mut seen_group_names: HashSet<String> = HashSet::new();

        for g in &plaza.groups {
            let m_meta = find_meta(g.id, g.name.as_str());
            let avail = find_avail(g.id, g.name.as_str());
            if g.id > 0 {
                seen_group_ids.insert(g.id);
            }
            seen_group_names.insert(g.name.trim().to_string());
            if let Some(mm) = m_meta {
                if mm.group_id > 0 {
                    seen_group_ids.insert(mm.group_id);
                }
                seen_group_names.insert(mm.name.trim().to_string());
            }

            let is_subscription = g.subscription_type.eq_ignore_ascii_case("subscription")
                || avail.is_some_and(|a| a.subscription_type.eq_ignore_ascii_case("subscription"))
                || m_meta.is_some_and(|m| {
                    m.is_subscription
                        || m.billing_type.eq_ignore_ascii_case("subscription")
                        || m.subscription_type.eq_ignore_ascii_case("subscription")
                });
            let billing_type = if is_subscription {
                "subscription".to_string()
            } else if let Some(bt) = m_meta
                .map(|m| m.billing_type.as_str())
                .filter(|s| !s.is_empty())
            {
                bt.to_string()
            } else if g.peak_rate_enabled {
                "peak_valley".to_string()
            } else {
                "token".to_string()
            };
            let subscription_type = if is_subscription {
                "subscription".to_string()
            } else if !g.subscription_type.is_empty() {
                g.subscription_type.clone()
            } else {
                "standard".to_string()
            };
            let is_peak_valley =
                g.peak_rate_enabled || billing_type.eq_ignore_ascii_case("peak_valley");
            let user_mult = avail
                .and_then(|a| a.user_rate_multiplier)
                .or(g.user_rate_multiplier);
            let pv = peak_valley_state.as_ref().filter(|_| is_peak_valley);
            let live_eff_mult = m_meta
                .and_then(|m| m.effective_multiplier)
                .or_else(|| pv.map(|p| p.current_ratio).filter(|&v| v > 0.0));
            let (ratio, effective_multiplier) = if is_subscription {
                (0.0, None)
            } else if billing_type.eq_ignore_ascii_case("per_call") {
                (
                    user_mult.unwrap_or(g.rate_multiplier),
                    m_meta.and_then(|m| m.effective_multiplier),
                )
            } else {
                let r = user_mult.or(live_eff_mult).unwrap_or(g.rate_multiplier);
                (r, user_mult.or(live_eff_mult).or(Some(g.rate_multiplier)))
            };
            let billing_label = m_meta
                .map(|m| m.billing_label.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if is_subscription {
                        "套餐不限量".to_string()
                    } else {
                        String::new()
                    }
                });
            let ratio_label = m_meta
                .map(|m| m.ratio_label.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| (!billing_label.is_empty()).then(|| billing_label.clone()))
                .unwrap_or_else(|| {
                    if is_subscription {
                        "套餐专属".to_string()
                    } else if billing_type.eq_ignore_ascii_case("per_call") {
                        "按次计费".to_string()
                    } else {
                        format!("{ratio:.2}x")
                    }
                });
            let description = if !g.description.trim().is_empty() {
                g.description.clone()
            } else if let Some(d) = m_meta
                .map(|m| m.description.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                d.to_string()
            } else {
                avail.map(|a| a.description.clone()).unwrap_or_default()
            };
            let platform = if !g.platform.trim().is_empty() {
                g.platform.clone()
            } else if let Some(p) = m_meta
                .map(|m| m.platform.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                p.to_string()
            } else {
                avail.map(|a| a.platform.clone()).unwrap_or_default()
            };
            let peak_rate_multiplier = g
                .peak_rate_multiplier
                .or_else(|| pv.map(|p| p.peak_ratio).filter(|&v| v > 0.0));
            let valley_rate_multiplier = pv.map(|p| p.valley_ratio).filter(|&v| v > 0.0);
            let is_valley = m_meta
                .and_then(|m| m.is_valley)
                .or_else(|| pv.map(|p| p.is_valley));
            let is_peak = m_meta
                .and_then(|m| m.is_peak)
                .or_else(|| pv.map(|p| p.is_peak));

            groups.push(ZhudongGroupInfo {
                id: (g.id > 0).then_some(g.id),
                name: g.name.clone(),
                ratio,
                user_rate_multiplier: user_mult,
                effective_multiplier,
                ratio_label,
                billing_label,
                billing_type: billing_type.clone(),
                subscription_type,
                is_subscription,
                platform,
                description,
                highlight: fallback_g
                    .iter()
                    .find(|fg| fg.name == g.name)
                    .is_some_and(|fg| fg.highlight),
                usable: !has_avail_filter || avail.is_some(),
                is_exclusive: g.is_exclusive || avail.is_some_and(|a| a.is_exclusive),
                peak_rate_enabled: is_peak_valley,
                peak_start: g.peak_start.clone(),
                peak_end: g.peak_end.clone(),
                peak_rate_multiplier,
                valley_rate_multiplier,
                is_valley,
                is_peak,
                online_channels: m_meta.map(|m| m.online_channels),
                total_channels: m_meta.map(|m| m.total_channels),
            });

            for m in &g.models {
                let live_pricing = m.official_pricing.as_ref().or(m.pricing.as_ref());
                let normalized_model_billing =
                    normalize_model_billing_type(&m.billing_type, &billing_type);
                let has_live_mods =
                    !m.input_modalities.is_empty() || !m.output_modalities.is_empty();

                if let Some(existing) = model_map.get_mut(&m.name) {
                    if !existing.groups.contains(&g.name) {
                        existing.groups.push(g.name.clone());
                    }
                    if let Some(p) = live_pricing {
                        if existing.input_price_cny <= 0.0 && p.input_price > 0.0 {
                            existing.input_price_cny = p.input_price;
                            existing.output_price_cny = p.output_price;
                            existing.model_ratio = if existing.billing_type == "token" {
                                round_cny(p.input_price / 2.0)
                            } else {
                                0.0
                            };
                            existing.completion_ratio = if p.output_price > 0.0 {
                                (p.output_price / p.input_price * 100.0).round() / 100.0
                            } else {
                                1.0
                            };
                        }
                        if existing.cache_read_price_cny.is_none() && p.cache_read_price.is_some() {
                            existing.cache_read_price_cny = p.cache_read_price;
                        }
                    }
                    if existing.long_context_basis.is_none() && m.long_context_basis.is_some() {
                        existing.long_context_basis = m.long_context_basis.clone();
                    }
                    if existing.context_window.is_none() && m.context_window.is_some() {
                        existing.context_window = m.context_window;
                    }
                    if existing.max_output_tokens.is_none() && m.max_output_tokens.is_some() {
                        existing.max_output_tokens = m.max_output_tokens;
                    }
                    existing.reasoning = existing.reasoning || m.reasoning;
                    existing.tool_call = existing.tool_call || m.tool_call;
                    if existing.family.is_empty() && !m.family.is_empty() {
                        existing.family = m.family.clone();
                    }
                    if has_live_mods && !live_modalities_seen.contains(&m.name) {
                        let (in_mods, out_mods, category, is_chat) =
                            resolve_model_modalities_and_category(
                                &m.name,
                                &m.input_modalities,
                                &m.output_modalities,
                            );
                        existing.input_modalities = in_mods;
                        existing.output_modalities = out_mods;
                        existing.model_category = category;
                        existing.is_chat_model = is_chat;
                        live_modalities_seen.insert(m.name.clone());
                    }
                } else {
                    let fb = fallback_model_map.get(m.name.as_str()).copied();
                    // 仅当服务端未返回定价对象时才回退静态价目提示；服务端明确返回 0.0（免费模型）绝不覆盖！
                    let (eff_in, eff_out, eff_cache_read) = match live_pricing {
                        Some(p) => (p.input_price, p.output_price, p.cache_read_price),
                        None => (
                            fb.map(|f| f.input_price_cny).unwrap_or(0.0),
                            fb.map(|f| f.output_price_cny).unwrap_or(0.0),
                            fb.and_then(|f| f.cache_read_price_cny),
                        ),
                    };
                    let model_ratio = if normalized_model_billing == "token" && eff_in > 0.0 {
                        round_cny(eff_in / 2.0)
                    } else {
                        0.0
                    };
                    let completion_ratio = if eff_in > 0.0 && eff_out > 0.0 {
                        (eff_out / eff_in * 100.0).round() / 100.0
                    } else {
                        1.0
                    };
                    let (input_modalities, output_modalities, model_category, is_chat_model) =
                        resolve_model_modalities_and_category(
                            &m.name,
                            &m.input_modalities,
                            &m.output_modalities,
                        );
                    if has_live_mods {
                        live_modalities_seen.insert(m.name.clone());
                    }
                    model_order.push(m.name.clone());
                    model_map.insert(
                        m.name.clone(),
                        ZhudongModelInfo {
                            id: m.name.clone(),
                            vendor: fb
                                .map(|f| f.vendor.clone())
                                .unwrap_or_else(|| infer_vendor(&m.name)),
                            protocol: fb.map(|f| f.protocol.clone()).unwrap_or_else(|| {
                                if m.platform.eq_ignore_ascii_case("anthropic") {
                                    "Anthropic / OpenAI".to_string()
                                } else if model_category == "image" {
                                    "OpenAI Images".to_string()
                                } else {
                                    "OpenAI Chat".to_string()
                                }
                            }),
                            groups: vec![g.name.clone()],
                            billing_type: normalized_model_billing,
                            input_price_cny: eff_in,
                            output_price_cny: eff_out,
                            model_ratio,
                            completion_ratio,
                            tag: fb.map(|f| f.tag.clone()).unwrap_or_default(),
                            description: String::new(),
                            cache_read_price_cny: eff_cache_read,
                            long_context_basis: m.long_context_basis.clone(),
                            context_window: m.context_window,
                            max_output_tokens: m.max_output_tokens,
                            input_modalities,
                            output_modalities,
                            model_category,
                            is_chat_model,
                            reasoning: m.reasoning,
                            tool_call: m.tool_call,
                            family: m.family.clone(),
                        },
                    );
                }
            }
        }

        // 补充仅出现在实时 `status-meta` 而未出现在 `model-plaza` 的在线分组（如套餐/新增分组）
        if let Some(m) = meta {
            for gm in &m.groups_meta {
                let already_seen = (gm.group_id > 0 && seen_group_ids.contains(&gm.group_id))
                    || seen_group_names.contains(gm.name.trim());
                if already_seen {
                    continue;
                }
                if gm.group_id > 0 {
                    seen_group_ids.insert(gm.group_id);
                }
                seen_group_names.insert(gm.name.trim().to_string());
                let avail = find_avail(gm.group_id, gm.name.as_str());
                groups.push(build_group_info_from_meta(
                    gm,
                    avail,
                    has_avail_filter,
                    peak_valley_state.as_ref(),
                    &fallback_g,
                ));
                push_meta_configured_models(
                    gm,
                    &fallback_model_map,
                    &mut model_order,
                    &mut model_map,
                );
            }
        }

        // 补充仅出现在当前用户 `/api/v1/groups/available` 中的全新/专属分组
        if let Some(avail_list) = available {
            for a in avail_list {
                let already_seen = (a.id > 0 && seen_group_ids.contains(&a.id))
                    || seen_group_names.contains(a.name.trim());
                if already_seen {
                    continue;
                }
                if a.id > 0 {
                    seen_group_ids.insert(a.id);
                }
                seen_group_names.insert(a.name.trim().to_string());
                groups.push(build_group_info_from_available(a, &fallback_g));
            }
        }

        let models = model_order
            .into_iter()
            .filter_map(|id| model_map.remove(&id))
            .collect();

        return ZhudongPricingSnapshot {
            source: "live".to_string(),
            groups,
            models,
            peak_valley_state,
        };
    }

    if let Some(meta) = meta.filter(|m| !m.groups_meta.is_empty()) {
        let mut groups = Vec::with_capacity(meta.groups_meta.len());
        let mut model_map: HashMap<String, ZhudongModelInfo> = HashMap::new();
        let mut model_order: Vec<String> = Vec::new();
        let mut seen_group_ids: HashSet<i64> = HashSet::new();
        let mut seen_group_names: HashSet<String> = HashSet::new();

        for g in &meta.groups_meta {
            if g.group_id > 0 {
                seen_group_ids.insert(g.group_id);
            }
            seen_group_names.insert(g.name.trim().to_string());
            let avail = find_avail(g.group_id, g.name.as_str());
            groups.push(build_group_info_from_meta(
                g,
                avail,
                has_avail_filter,
                peak_valley_state.as_ref(),
                &fallback_g,
            ));
            push_meta_configured_models(g, &fallback_model_map, &mut model_order, &mut model_map);
        }

        if let Some(avail_list) = available {
            for a in avail_list {
                let already_seen = (a.id > 0 && seen_group_ids.contains(&a.id))
                    || seen_group_names.contains(a.name.trim());
                if already_seen {
                    continue;
                }
                if a.id > 0 {
                    seen_group_ids.insert(a.id);
                }
                seen_group_names.insert(a.name.trim().to_string());
                groups.push(build_group_info_from_available(a, &fallback_g));
            }
        }

        let models = model_order
            .into_iter()
            .filter_map(|id| model_map.remove(&id))
            .collect();

        return ZhudongPricingSnapshot {
            source: "public_meta".to_string(),
            groups,
            models,
            peak_valley_state,
        };
    }

    ZhudongPricingSnapshot {
        source: "fallback".to_string(),
        groups: fallback_g,
        models: fallback_m,
        peak_valley_state,
    }
}

fn parse_subscription_window(
    used: f64,
    limit: Option<f64>,
    resets_at: Option<String>,
) -> Option<Sub2SubscriptionWindowProgress> {
    let lim = limit.filter(|&v| v > 0.0);
    if lim.is_none() && used <= 0.0 && resets_at.is_none() {
        return None;
    }
    let used_cny = round_cny(used.max(0.0));
    let remaining_cny = lim.map(|l| round_cny((l - used_cny).max(0.0)));
    let percent = lim
        .map(|l| ((used_cny / l) * 100.0).clamp(0.0, 100.0))
        .unwrap_or(0.0);
    Some(Sub2SubscriptionWindowProgress {
        used_cny,
        limit_cny: lim.map(round_cny),
        remaining_cny,
        percent: (percent * 100.0).round() / 100.0,
        resets_at,
    })
}

fn parse_subscription_item(v: &Value) -> Sub2SubscriptionItem {
    let id = i64_field(v, &["id", "subscription_id"]);
    let group_id = i64_field(v, &["group_id", "groupId"]);
    let group_name = v
        .pointer("/group/name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| str_field(v, &["group_name", "groupName"]));
    let plan_name = {
        let p = str_field(v, &["plan_name", "planName", "name"]);
        if p.is_empty() {
            group_name.clone()
        } else {
            p
        }
    };
    let daily = parse_subscription_window(
        f64_field(v, &["daily_usage_usd", "daily_used", "dailyUsed"]),
        opt_f64_field(v, &["daily_limit_usd", "daily_limit", "dailyLimit"]).or_else(|| {
            opt_f64_field(v.get("group").unwrap_or(&Value::Null), &["daily_limit_usd"])
        }),
        opt_str_field(v, &["daily_window_start", "daily_resets_at"]),
    );
    let weekly = parse_subscription_window(
        f64_field(v, &["weekly_usage_usd", "weekly_used", "weeklyUsed"]),
        opt_f64_field(v, &["weekly_limit_usd", "weekly_limit", "weeklyLimit"]).or_else(|| {
            opt_f64_field(
                v.get("group").unwrap_or(&Value::Null),
                &["weekly_limit_usd"],
            )
        }),
        opt_str_field(v, &["weekly_window_start", "weekly_resets_at"]),
    );
    let monthly = parse_subscription_window(
        f64_field(v, &["monthly_usage_usd", "monthly_used", "monthlyUsed"]),
        opt_f64_field(v, &["monthly_limit_usd", "monthly_limit", "monthlyLimit"]).or_else(|| {
            opt_f64_field(
                v.get("group").unwrap_or(&Value::Null),
                &["monthly_limit_usd"],
            )
        }),
        opt_str_field(v, &["monthly_window_start", "monthly_resets_at"]),
    );
    Sub2SubscriptionItem {
        id,
        group_id,
        group_name,
        plan_name,
        status: {
            let s = str_field(v, &["status"]);
            if s.is_empty() {
                "active".to_string()
            } else {
                s
            }
        },
        starts_at: opt_str_field(v, &["starts_at", "startsAt", "assigned_at"]),
        expires_at: opt_str_field(v, &["expires_at", "expiresAt"]),
        days_remaining: opt_i64_field(v, &["days_remaining", "daysRemaining"]),
        concurrency: opt_i64_field(v, &["concurrency", "subscription_concurrency"])
            .filter(|&c| c > 0),
        daily,
        weekly,
        monthly,
    }
}

fn sanitize_payment_url(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        log::warn!("[ZhudongClient] 忽略无效的支付跳转链接格式");
        return None;
    };
    if parsed.scheme() != "https"
        || parsed.host().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        log::warn!(
            "[ZhudongClient] 拒绝非 HTTPS 或包含凭据的支付跳转链接 (scheme={})",
            parsed.scheme()
        );
        return None;
    }
    Some(parsed.to_string())
}

fn parse_payment_order_item(v: &Value) -> Sub2PaymentOrderResult {
    Sub2PaymentOrderResult {
        order_id: i64_field(v, &["order_id", "orderId", "id"]),
        amount: round_cny(f64_field(v, &["amount"])),
        pay_amount: round_cny(f64_field(v, &["pay_amount", "payAmount", "amount"])),
        fee_rate: f64_field(v, &["fee_rate", "feeRate"]),
        status: str_field(v, &["status"]),
        result_type: str_field(v, &["result_type", "resultType"]),
        payment_type: str_field(v, &["payment_type", "paymentType"]),
        out_trade_no: str_field(v, &["out_trade_no", "outTradeNo"]),
        pay_url: sanitize_payment_url(opt_str_field(v, &["pay_url", "payUrl"])),
        qr_code: opt_str_field(v, &["qr_code", "qrCode"]),
        currency: {
            let c = str_field(v, &["currency"]);
            if c.is_empty() {
                "CNY".to_string()
            } else {
                c
            }
        },
        expires_at: opt_str_field(v, &["expires_at", "expiresAt"]),
    }
}

/// 解析 Sub2API 用量日志的计费类型：
/// - 优先识别 `billing_type` / `billingType`（Sub2API 原生为整数：`0` = 钱包余额，`1` = 订阅套餐；兼容字符串 `"balance"` / `"subscription"`）
/// - 仅当 `billing_type` 缺失或为空时，才回退检查 `billing_mode == "subscription"`、`subscription_id > 0` 或嵌套分组的订阅标记，
///   绝不覆盖显式的 `billing_type: 0`（套餐超额转钱包余额实扣）。
pub(crate) fn parse_sub2_usage_billing_type(item: &Value) -> String {
    for key in ["billing_type", "billingType"] {
        if let Some(v) = item.get(key) {
            if let Some(n) = v
                .as_i64()
                .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
            {
                if n == 1 {
                    return "subscription".to_string();
                }
                if n == 0 {
                    return "balance".to_string();
                }
            }
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                if trimmed == "1"
                    || trimmed.eq_ignore_ascii_case("subscription")
                    || trimmed.eq_ignore_ascii_case("sub")
                    || trimmed.eq_ignore_ascii_case("plan")
                {
                    return "subscription".to_string();
                }
                if trimmed == "0"
                    || trimmed.eq_ignore_ascii_case("balance")
                    || trimmed.eq_ignore_ascii_case("wallet")
                    || trimmed.eq_ignore_ascii_case("payg")
                {
                    return "balance".to_string();
                }
            }
        }
    }

    let billing_mode = str_field(item, &["billing_mode", "billingMode"]);
    if billing_mode.trim().eq_ignore_ascii_case("subscription") {
        return "subscription".to_string();
    }

    if opt_i64_field(item, &["subscription_id", "subscriptionId"]).is_some_and(|id| id > 0) {
        return "subscription".to_string();
    }

    if item
        .pointer("/group/is_subscription")
        .and_then(Value::as_bool)
        == Some(true)
        || item
            .pointer("/group/subscription_type")
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("subscription"))
        || item
            .pointer("/group/billing_type")
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("subscription"))
    {
        return "subscription".to_string();
    }

    String::new()
}

/// 将前端传入的 `billing_type` 筛选值规范化为 Sub2API 查询参数（`"0"` = 钱包余额，`"1"` = 订阅套餐）
pub(crate) fn normalize_usage_billing_type_query(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw?.trim();
    if trimmed == "0" || trimmed.eq_ignore_ascii_case("balance") {
        Some("0")
    } else if trimmed == "1" || trimmed.eq_ignore_ascii_case("subscription") {
        Some("1")
    } else {
        None
    }
}

/// 解析 Sub2API 原生用量日志条目（`GET /api/v1/usage` 或 `GET /v1/account/usage`；1:1 人民币元 `actual_cost`）
pub(crate) fn parse_sub2_usage_log_item(item: &Value) -> ZhudongLogItem {
    let id = i64_field(item, &["id"]);
    let created_at =
        parse_timestamp_secs(item.get("created_at").or_else(|| item.get("createdAt"))).unwrap_or(0);
    let input_tokens = i64_field(item, &["input_tokens", "prompt_tokens", "inputTokens"]).max(0);
    let output_tokens = i64_field(
        item,
        &["output_tokens", "completion_tokens", "outputTokens"],
    )
    .max(0);
    let cache_read_tokens = i64_field(item, &["cache_read_tokens", "cacheReadTokens"]).max(0);
    let cache_creation_tokens =
        i64_field(item, &["cache_creation_tokens", "cacheCreationTokens"]).max(0);

    // Sub2API 用量模型中 input_tokens 为未命中输入，总输入为 input + cache_read + cache_creation
    let total_input_tokens = input_tokens
        .saturating_add(cache_read_tokens)
        .saturating_add(cache_creation_tokens);
    let cache_hit_rate = if total_input_tokens > 0 {
        Some(
            (cache_read_tokens.min(total_input_tokens) as f64 / total_input_tokens as f64)
                .clamp(0.0, 1.0),
        )
    } else {
        None
    };

    // 1:1 人民币元，绝不除 500,000！
    let actual_cost_cny = round_cny(f64_field(
        item,
        &[
            "actual_cost",
            "actualCost",
            "cost",
            "total_cost",
            "totalCost",
        ],
    ));
    let total_cost_cny = round_cny(f64_field(
        item,
        &["total_cost", "totalCost", "actual_cost", "actualCost"],
    ));
    let billing_type = parse_sub2_usage_billing_type(item);
    let billing_mode = str_field(item, &["billing_mode", "billingMode"]);
    let subscription_id =
        opt_i64_field(item, &["subscription_id", "subscriptionId"]).filter(|&id| id > 0);
    // 订阅套餐抵扣调用不扣减钱包现金余额，实际钱包扣款记 0.0；折算参考值保留在 actual_cost_cny
    let cost_cny = if billing_type == "subscription" {
        0.0
    } else {
        actual_cost_cny
    };
    let duration_ms = i64_field(item, &["duration_ms", "durationMs"]).max(0);
    let first_token_ms = opt_i64_field(item, &["first_token_ms", "firstTokenMs"]);
    let use_time = if duration_ms > 0 {
        (duration_ms as f64 / 1000.0).round() as i64
    } else {
        i64_field(item, &["use_time", "useTime"])
    };

    let token_name = item
        .pointer("/api_key/name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| str_field(item, &["api_key_name", "token_name", "apiKeyName"]));
    let group = item
        .pointer("/group/name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| str_field(item, &["group_name", "group", "groupName"]));

    ZhudongLogItem {
        id,
        created_at,
        log_type: 2,
        model_name: str_field(item, &["model", "model_name", "modelName"]),
        token_name,
        group,
        prompt_tokens: input_tokens,
        completion_tokens: output_tokens,
        quota: 0,
        cost_cny,
        use_time,
        is_stream: opt_bool_field(item, &["stream", "is_stream", "isStream"]).unwrap_or(true),
        content: str_field(item, &["content", "error_message"]),
        cache_read_tokens,
        cache_creation_tokens,
        total_input_tokens,
        cache_hit_rate,
        actual_cost_cny,
        total_cost_cny,
        duration_ms,
        first_token_ms,
        billing_type,
        billing_mode,
        subscription_id,
        api_key_id: opt_i64_field(item, &["api_key_id", "apiKeyId"]),
        group_id: opt_i64_field(item, &["group_id", "groupId"]),
    }
}

/// 校验站点返回的外链字段（保留空串、同源相对路径、同主机 HTTPS 或自动将历史域名改写至现役域名）
pub(crate) fn sanitize_site_url(raw: &str, base_url: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(base) = url::Url::parse(base_url.trim()) else {
        return String::new();
    };
    let Some(base_host) = base
        .host_str()
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
    else {
        return String::new();
    };
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        if trimmed.contains('\\') || trimmed.chars().any(char::is_control) {
            return String::new();
        }
        let Ok(joined) = base.join(trimmed) else {
            return String::new();
        };
        if joined.scheme() != "https"
            || joined
                .host_str()
                .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
                .as_deref()
                != Some(base_host.as_str())
        {
            return String::new();
        }
        return joined.to_string();
    }
    let Ok(mut parsed) = url::Url::parse(trimmed) else {
        return String::new();
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return String::new();
    }
    let Some(parsed_host) = parsed
        .host_str()
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
    else {
        return String::new();
    };
    if parsed_host == base_host {
        return trimmed.to_string();
    }
    if is_legacy_zhudong_host(&parsed_host)
        && is_known_zhudong_host(&base_host)
        && parsed.set_host(Some(&base_host)).is_ok()
    {
        return parsed.to_string();
    }
    String::new()
}

// ============================================================================
// 弹性网络客户端（遵守全局代理、自动回退失效系统代理、禁止跨主机重定向）
// ============================================================================

static ZHUDONG_PREFER_DIRECT_GEN: AtomicU64 = AtomicU64::new(u64::MAX);

fn is_direct_preferred_for_current_gen() -> bool {
    if crate::proxy::http_client::get_current_proxy_url().is_some() {
        return false;
    }
    let current_gen = crate::proxy::http_client::generation();
    ZHUDONG_PREFER_DIRECT_GEN.load(Ordering::Relaxed) == current_gen
}

fn mark_direct_preferred_for_current_gen() {
    if crate::proxy::http_client::get_current_proxy_url().is_none() {
        let current_gen = crate::proxy::http_client::generation();
        ZHUDONG_PREFER_DIRECT_GEN.store(current_gen, Ordering::Relaxed);
    }
}

fn clear_direct_preference() {
    ZHUDONG_PREFER_DIRECT_GEN.store(u64::MAX, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RetryPolicy {
    /// 只读/幂等接口：建连失败、超时或请求中断均可切换代理/直连重试
    Idempotent,
    /// 写操作（但仅未建连时可切换代理/直连）
    ConnectOnly,
    /// 严禁任何重试（登录 6 req/min、刷新单飞、扣款/建 Key 等敏感写操作）
    None,
}

fn should_retry_transport(err: &reqwest::Error, policy: RetryPolicy) -> bool {
    match policy {
        RetryPolicy::Idempotent => err.is_connect() || err.is_timeout() || err.is_request(),
        RetryPolicy::ConnectOnly => err.is_connect(),
        RetryPolicy::None => false,
    }
}

#[derive(Debug)]
enum ZhudongSendError {
    Build(String),
    Transport(reqwest::Error),
}

pub(crate) fn format_zhudong_transport_error(
    action: &str,
    err: reqwest::Error,
    active_secrets: &[&str],
) -> String {
    use crate::proxy::error::{classify_reqwest_error, describe_reqwest_error, NetworkErrorKind};

    let kind = classify_reqwest_error(&err);
    let detail = sanitize_upstream_text(&describe_reqwest_error(err), active_secrets);
    let hint = match kind {
        NetworkErrorKind::Refused => {
            "连接被拒绝（常见于已关闭但仍残留的系统代理端口，请关闭系统代理或检查代理软件后重试）"
        }
        NetworkErrorKind::Dns => {
            "域名解析失败（请检查网络连接，或尝试更换 DNS 为 223.5.5.5 / 114.114.114.114）"
        }
        NetworkErrorKind::Tls => {
            "HTTPS 安全握手失败（请检查本机系统时间是否准确，或暂时关闭安全软件/代理的 HTTPS 扫描）"
        }
        NetworkErrorKind::Blocked => {
            "连接被本机防火墙或安全软件拦截（请在防火墙或安全软件中放行诛冬AI管家联网权限）"
        }
        NetworkErrorKind::Timeout => "连接网关超时（请检查网络连接，或切换/关闭代理节点后重试）",
        NetworkErrorKind::Other => "网络传输异常（请检查网络连接，或切换/关闭代理软件后重试）",
    };
    if detail.is_empty() {
        format!("[NETWORK_ERROR] {action}: {hint}")
    } else {
        format!("[NETWORK_ERROR] {action}: {hint} ({detail})")
    }
}

async fn send_with_resilient_client<F>(
    url: &str,
    policy: RetryPolicy,
    build: F,
) -> Result<(reqwest::Response, reqwest::Client), ZhudongSendError>
where
    F: Fn(&reqwest::Client) -> Result<reqwest::RequestBuilder, String>,
{
    let allow_fallback = !crate::proxy::http_client::is_loopback_url(url)
        && crate::proxy::http_client::get_current_proxy_url().is_none();
    let primary_is_direct = allow_fallback && is_direct_preferred_for_current_gen();
    let primary_client = if primary_is_direct {
        crate::proxy::http_client::direct_no_redirect().map_err(ZhudongSendError::Build)?
    } else if allow_fallback {
        crate::proxy::http_client::no_redirect().map_err(ZhudongSendError::Build)?
    } else {
        crate::proxy::http_client::no_redirect_for_url(url).map_err(ZhudongSendError::Build)?
    };

    let req = build(&primary_client).map_err(ZhudongSendError::Build)?;
    let primary_err = match req.send().await {
        Ok(resp) => return Ok((resp, primary_client)),
        Err(err) => err,
    };

    if !allow_fallback || !should_retry_transport(&primary_err, policy) {
        return Err(ZhudongSendError::Transport(primary_err));
    }

    if !primary_is_direct {
        if let Ok(direct_client) = crate::proxy::http_client::direct_no_redirect() {
            if let Ok(direct_req) = build(&direct_client) {
                if let Ok(resp) = direct_req.timeout(Duration::from_secs(10)).send().await {
                    mark_direct_preferred_for_current_gen();
                    log::info!("[ZhudongClient] 系统代理请求失败，已自动切换直连并恢复连通");
                    return Ok((resp, direct_client));
                }
            }
        }
        if let Some((candidate, seen_gen)) =
            crate::proxy::http_client::no_redirect_system_proxy_candidate()
        {
            if let Ok(fresh_req) = build(&candidate) {
                match fresh_req.timeout(Duration::from_secs(10)).send().await {
                    Ok(resp) => {
                        clear_direct_preference();
                        crate::proxy::http_client::adopt_no_redirect_system_proxy_candidate(
                            candidate.clone(),
                            seen_gen,
                        );
                        log::info!(
                            "[ZhudongClient] 检测到系统代理变更，已刷新代理客户端并恢复连通"
                        );
                        return Ok((resp, candidate));
                    }
                    Err(fresh_err) => return Err(ZhudongSendError::Transport(fresh_err)),
                }
            }
        }
    } else if let Some((candidate, seen_gen)) =
        crate::proxy::http_client::no_redirect_system_proxy_candidate()
    {
        if let Ok(fresh_req) = build(&candidate) {
            if let Ok(resp) = fresh_req.timeout(Duration::from_secs(10)).send().await {
                clear_direct_preference();
                crate::proxy::http_client::adopt_no_redirect_system_proxy_candidate(
                    candidate.clone(),
                    seen_gen,
                );
                log::info!("[ZhudongClient] 直连不可达，已自动恢复跟随最新系统代理并连通");
                return Ok((resp, candidate));
            }
        }
    }

    Err(ZhudongSendError::Transport(primary_err))
}

async fn send_zhudong_request<F>(
    url: &str,
    action: &str,
    policy: RetryPolicy,
    active_secrets: &[&str],
    build: F,
) -> Result<(reqwest::Response, reqwest::Client), String>
where
    F: Fn(&reqwest::Client) -> Result<reqwest::RequestBuilder, String>,
{
    send_with_resilient_client(url, policy, build)
        .await
        .map_err(|err| match err {
            ZhudongSendError::Build(msg) => msg,
            ZhudongSendError::Transport(e) => {
                format_zhudong_transport_error(action, e, active_secrets)
            }
        })
}

fn build_verification_json(ver: &Sub2KeyVerificationInput) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("method".to_string(), Value::String(ver.method.clone()));
    if let Some(ref pwd) = ver.password {
        if !pwd.is_empty() {
            map.insert("password".to_string(), Value::String(pwd.clone()));
        }
    }
    if let Some(ref code) = ver.totp_code {
        if !code.trim().is_empty() {
            map.insert(
                "totp_code".to_string(),
                Value::String(code.trim().to_string()),
            );
        }
    }
    Value::Object(map)
}

// ============================================================================
// ZhudongClient — Sub2API v2.4.63-zhudong 原生端点实现
// ============================================================================

pub struct ZhudongClient;

impl ZhudongClient {
    // ------------------------------------------------------------------------
    // 一、公共配置、站点状态、峰谷状态与渠道监控
    // ------------------------------------------------------------------------

    /// 获取 Sub2API 公共站点配置（`GET /api/v1/settings/public`）
    pub async fn get_public_settings(base_url: &str) -> Result<Sub2PublicSettings, String> {
        let url = format!("{}/api/v1/settings/public", base_url.trim_end_matches('/'));
        let (resp, _) = send_zhudong_request(
            &url,
            "获取站点公开配置失败",
            RetryPolicy::Idempotent,
            &[],
            |client| {
                Ok(apply_base_headers(
                    client.get(&url).timeout(REQUEST_TIMEOUT),
                ))
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json =
            parse_sub2_json_and_check(status, &headers, &body, "/api/v1/settings/public", &[])?;
        let data = json.get("data").unwrap_or(&json);
        Ok(parse_public_settings(data, base_url))
    }

    /// 获取站点运行状态：优先调用原生 `GET /api/v1/settings/public`，不可用时回退兼容 `GET /api/status`
    pub async fn get_site_status(base_url: &str) -> Result<ZhudongSiteStatus, String> {
        let root = base_url.trim_end_matches('/');
        if let Ok(settings) = Self::get_public_settings(root).await {
            let server_address = if settings.api_base_url.is_empty() {
                root.to_string()
            } else {
                settings.api_base_url.clone()
            };
            return Ok(ZhudongSiteStatus {
                system_name: settings.site_name.clone(),
                version: settings.version.clone(),
                email_verification: settings.email_verify_enabled,
                turnstile_check: settings.turnstile_enabled,
                quota_per_unit: 1,
                display_in_currency: true,
                enable_online_topup: settings.payment_enabled,
                top_up_link: format!("{server_address}{DEFAULT_PURCHASE_PATH}"),
                server_address: server_address.clone(),
                docs_link: settings.doc_url.clone(),
                qq_group: DEFAULT_QQ_GROUP.to_string(),
                public_settings: Some(settings),
            });
        }

        // 回退兼容层 GET /api/status
        let url = format!("{root}/api/status");
        let (resp, _) = send_zhudong_request(
            &url,
            "连接诛冬站点失败",
            RetryPolicy::Idempotent,
            &[],
            |client| {
                Ok(apply_base_headers(
                    client.get(&url).timeout(REQUEST_TIMEOUT),
                ))
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(status, &headers, &body, "/api/status", &[])?;
        let data = json.get("data").unwrap_or(&json);
        let server_address = {
            let sanitized =
                sanitize_site_url(&str_field(data, &["server_address", "serverAddress"]), root);
            if sanitized.is_empty() {
                root.to_string()
            } else {
                sanitized.trim_end_matches('/').to_string()
            }
        };
        let top_up_link = {
            let sanitized =
                sanitize_site_url(&str_field(data, &["top_up_link", "topUpLink"]), root);
            if sanitized.is_empty() {
                format!("{server_address}{DEFAULT_PURCHASE_PATH}")
            } else {
                sanitized
            }
        };
        Ok(ZhudongSiteStatus {
            system_name: {
                let s = str_field(data, &["system_name", "systemName"]);
                if s.is_empty() {
                    "诛冬API".to_string()
                } else {
                    s
                }
            },
            version: str_field(data, &["version"]),
            email_verification: bool_field(data, &["email_verification", "emailVerification"]),
            turnstile_check: bool_field(data, &["turnstile_check", "turnstileCheck"]),
            quota_per_unit: {
                let v = i64_field(data, &["quota_per_unit", "quotaPerUnit"]);
                if v > 0 {
                    v.clamp(1, 1_000_000_000)
                } else {
                    DEFAULT_QUOTA_PER_UNIT
                }
            },
            display_in_currency: true,
            enable_online_topup: opt_bool_field(
                data,
                &["enable_online_topup", "enableOnlineTopup"],
            )
            .unwrap_or(true),
            top_up_link,
            server_address: server_address.clone(),
            docs_link: format!("{server_address}/docs?page=quick-start"),
            qq_group: DEFAULT_QQ_GROUP.to_string(),
            public_settings: None,
        })
    }

    /// 获取公开峰谷状态与分组元数据（`GET /api/v1/public/status-meta`）
    pub async fn get_status_meta(
        base_url: &str,
        auth: Option<&ZhudongAuth>,
    ) -> Result<Sub2StatusMeta, String> {
        let url = format!(
            "{}/api/v1/public/status-meta",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.map(ZhudongAuth::active_secrets).unwrap_or_default();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取公开分组与峰谷状态失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| {
                let req = client.get(&url).timeout(REQUEST_TIMEOUT);
                match auth {
                    Some(a) => a.apply_headers(req),
                    None => Ok(apply_base_headers(req)),
                }
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/public/status-meta",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok(parse_status_meta(data))
    }

    /// 获取渠道监控快照（`GET /api/v1/public/channel-monitor-v2/snapshot`）
    pub async fn get_channel_monitor_snapshot(
        base_url: &str,
        auth: Option<&ZhudongAuth>,
    ) -> Result<Sub2ChannelMonitorSnapshot, String> {
        let url = format!(
            "{}/api/v1/public/channel-monitor-v2/snapshot",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.map(ZhudongAuth::active_secrets).unwrap_or_default();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取渠道监控快照失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| {
                let req = client.get(&url).timeout(REQUEST_TIMEOUT);
                match auth {
                    Some(a) => a.apply_headers(req),
                    None => Ok(apply_base_headers(req)),
                }
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/public/channel-monitor-v2/snapshot",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok(parse_channel_monitor_snapshot(data))
    }

    // ------------------------------------------------------------------------
    // 二、原生认证（账密登录 / 2FA TOTP / JWT Refresh 单飞 / Logout / Me / Profile）
    // ------------------------------------------------------------------------

    /// 原生账密登录（`POST /api/v1/auth/login`；严禁自动重试，遵守 6 req/min burst=3 限流）
    pub async fn login_with_password(
        base_url: &str,
        identifier: &str,
        password: &str,
    ) -> Result<NativeLoginOutcome, String> {
        let url = format!("{}/api/v1/auth/login", base_url.trim_end_matches('/'));
        let active_secrets = [password];
        let payload = json!({
            "identifier": identifier.trim(),
            "password": password,
        });
        let (resp, _) = send_zhudong_request(
            &url,
            "账号密码登录失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                Ok(apply_base_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .header(CACHE_CONTROL, "no-store")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                ))
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/auth/login",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);

        if bool_field(data, &["requires_2fa", "requires2fa"]) {
            let temp_token = str_field(data, &["temp_token", "tempToken"]);
            if temp_token.trim().is_empty() {
                return Err(
                    "[AUTH_2FA_MISSING_TOKEN] 服务端要求二步验证但未返回临时令牌".to_string(),
                );
            }
            return Ok(NativeLoginOutcome::Requires2fa {
                temp_token,
                user_email_masked: opt_str_field(data, &["user_email_masked", "userEmailMasked"]),
                required_factors: str_vec_field(data, &["required_factors", "requiredFactors"]),
                passed_factors: str_vec_field(data, &["passed_factors", "passedFactors"]),
                next_factor: opt_str_field(data, &["next_factor", "nextFactor"]),
            });
        }

        Ok(NativeLoginOutcome::Authenticated(Box::new(
            parse_auth_session_bundle(data)?,
        )))
    }

    /// 2FA TOTP 二步登录（`POST /api/v1/auth/login/2fa`；严禁自动重试）
    pub async fn login_with_2fa(
        base_url: &str,
        temp_token: &str,
        totp_code: &str,
        identifier: &str,
        password: &str,
    ) -> Result<NativeAuthSessionBundle, String> {
        let url = format!("{}/api/v1/auth/login/2fa", base_url.trim_end_matches('/'));
        let active_secrets = [temp_token, totp_code, password];
        let payload = json!({
            "temp_token": temp_token.trim(),
            "totp_code": totp_code.trim(),
            "identifier": identifier.trim(),
            "password": password,
        });
        let (resp, _) = send_zhudong_request(
            &url,
            "二步验证登录失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                Ok(apply_base_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .header(CACHE_CONTROL, "no-store")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                ))
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/auth/login/2fa",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        parse_auth_session_bundle(data)
    }

    /// 刷新 JWT 会话（`POST /api/v1/auth/refresh`；必须由 `auth.rs` 单飞锁串行调用，严禁重试）
    pub async fn refresh_jwt_session(base_url: &str, refresh_token: &str) -> JwtRefreshResult {
        let trimmed = refresh_token.trim();
        if trimmed.is_empty() {
            return JwtRefreshResult::Unauthorized {
                reason: Some("REFRESH_TOKEN_MISSING".to_string()),
                message: "刷新令牌缺失，请重新登录".to_string(),
            };
        }
        let url = format!("{}/api/v1/auth/refresh", base_url.trim_end_matches('/'));
        let active_secrets = [trimmed];
        let payload = json!({ "refresh_token": trimmed });
        let resp = match send_zhudong_request(
            &url,
            "刷新登录会话失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                Ok(apply_base_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .header(CACHE_CONTROL, "no-cache, no-store")
                        .json(&payload)
                        .timeout(Duration::from_secs(15)),
                ))
            },
        )
        .await
        {
            Ok((r, _)) => r,
            Err(err) => return JwtRefreshResult::TransientError(err),
        };

        let (status, headers, body) = match read_response_text(resp).await {
            Ok(t) => t,
            Err(err) => {
                return JwtRefreshResult::TransientError(sanitize_upstream_text(
                    &err,
                    &active_secrets,
                ));
            }
        };

        Self::parse_jwt_refresh_response(status, &headers, &body, &active_secrets)
    }

    pub(crate) fn parse_jwt_refresh_response(
        status: u16,
        headers: &HeaderMap,
        body: &str,
        active_secrets: &[&str],
    ) -> JwtRefreshResult {
        if status == 429 || status >= 500 {
            let retry_after = parse_retry_after_seconds(headers);
            return JwtRefreshResult::TransientError(format_sub2_api_error(
                status,
                None,
                "",
                retry_after,
                "POST /api/v1/auth/refresh",
            ));
        }

        let json = match serde_json::from_str::<Value>(body) {
            Ok(v) => v,
            Err(_) => {
                if status == 401 || status == 403 {
                    return JwtRefreshResult::Unauthorized {
                        reason: Some("UNAUTHORIZED".to_string()),
                        message: "登录会话已失效，请重新登录".to_string(),
                    };
                }
                return JwtRefreshResult::TransientError(format!(
                    "刷新会话接口返回非 JSON 响应 (HTTP {status})"
                ));
            }
        };

        if status == 401 || status == 403 || is_sub2_envelope_error(status, &json) {
            let reason = extract_sub2_error_reason(&json);
            let msg = extract_sub2_error_message(&json, active_secrets);
            let formatted = format_sub2_api_error(
                if status == 200 { 401 } else { status },
                reason.as_deref(),
                &msg,
                parse_retry_after_seconds(headers),
                "POST /api/v1/auth/refresh",
            );
            if status == 401
                || status == 403
                || matches!(
                    reason.as_deref(),
                    Some(
                        "SESSION_BINDING_MISMATCH"
                            | "TOKEN_REVOKED"
                            | "UNAUTHORIZED"
                            | "INVALID_TOKEN"
                    )
                )
            {
                return JwtRefreshResult::Unauthorized {
                    reason,
                    message: formatted,
                };
            }
            return JwtRefreshResult::TransientError(formatted);
        }

        let data = json.get("data").unwrap_or(&json);
        match parse_auth_session_bundle(data) {
            Ok(bundle) => JwtRefreshResult::Refreshed {
                access_token: bundle.access_token,
                refresh_token: bundle.refresh_token,
                access_expires_at: bundle.access_expires_at,
            },
            Err(err) => JwtRefreshResult::Unauthorized {
                reason: Some("INVALID_REFRESH_RESPONSE".to_string()),
                message: err,
            },
        }
    }

    /// 登出远端会话（`POST /api/v1/auth/logout`，尽力而为不阻断本地清理）
    pub async fn logout_jwt_session(
        base_url: &str,
        access_token: Option<&str>,
        refresh_token: Option<&str>,
    ) -> Result<(), String> {
        let url = format!("{}/api/v1/auth/logout", base_url.trim_end_matches('/'));
        let mut active_secrets = Vec::new();
        if let Some(a) = access_token.map(str::trim).filter(|s| !s.is_empty()) {
            active_secrets.push(a);
        }
        if let Some(r) = refresh_token.map(str::trim).filter(|s| !s.is_empty()) {
            active_secrets.push(r);
        }
        let body_val = match refresh_token.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rt) => json!({ "refresh_token": rt }),
            None => json!({}),
        };
        let auth_hdr = access_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|t| HeaderValue::from_str(&format!("Bearer {t}")).ok());

        let _ = send_zhudong_request(
            &url,
            "登出远端会话失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                let mut req = apply_base_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&body_val)
                        .timeout(Duration::from_secs(6)),
                );
                if let Some(ref hdr) = auth_hdr {
                    req = req.header(AUTHORIZATION, hdr.clone());
                }
                Ok(req)
            },
        )
        .await;
        Ok(())
    }

    /// 快速校验当前会话身份（`GET /api/v1/auth/me`），同时返回 `(user, allow_api_key_write_hint, legacy_pat_deprecated)`
    pub async fn get_auth_me(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(ZhudongUserProfile, Option<bool>, bool), String> {
        let url = format!("{}/api/v1/auth/me", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "校验会话身份失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json =
            parse_sub2_json_and_check(status, &headers, &body, "/api/v1/auth/me", &active_secrets)?;
        let data = json.get("data").unwrap_or(&json);
        let allow_write = opt_bool_field(data, &["allow_api_key_write", "allowApiKeyWrite"])
            .or_else(|| {
                data.get("user")
                    .and_then(|u| opt_bool_field(u, &["allow_api_key_write", "allowApiKeyWrite"]))
            });
        let profile = parse_sub2_user_profile(data)?;
        Ok((profile, allow_write, deprecated))
    }

    /// 获取当前登录用户完整画像与人民币余额（`GET /api/v1/user/profile`）
    pub async fn get_user_profile(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(ZhudongUserProfile, Option<bool>, bool), String> {
        let url = format!("{}/api/v1/user/profile", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取用户资料失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/user/profile",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let allow_write = opt_bool_field(data, &["allow_api_key_write", "allowApiKeyWrite"]);
        let profile = parse_sub2_user_profile(data)?;
        Ok((profile, allow_write, deprecated))
    }

    /// 兼容层：校验升级过渡期旧非 `uak_` PAT（`GET /api/user/self`），并检测废弃头 `X-Zhudong-Legacy-PAT-Deprecated`
    pub async fn get_legacy_self(
        base_url: &str,
        auth: &ZhudongAuth,
        quota_per_unit: i64,
    ) -> Result<(ZhudongUserProfile, bool), String> {
        let url = format!("{}/api/user/self", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "校验历史 Access Token 失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers) || auth.is_legacy_pat();
        let json =
            parse_sub2_json_and_check(status, &headers, &body, "/api/user/self", &active_secrets)?;
        let data = json.get("data").unwrap_or(&json);
        let profile = parse_legacy_user_profile(data, quota_per_unit)?;
        Ok((profile, deprecated))
    }

    // ------------------------------------------------------------------------
    // 三、分组与模型广场
    // ------------------------------------------------------------------------

    /// 获取当前用户可用分组（`GET /api/v1/groups/available` + 可选合并 `GET /api/v1/groups/rates`）
    pub async fn list_available_groups(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Vec<Sub2AvailableGroup>, bool), String> {
        let root = base_url.trim_end_matches('/');
        let groups_url = format!("{root}/api/v1/groups/available");
        let rates_url = format!("{root}/api/v1/groups/rates");
        let active_secrets = auth.active_secrets();

        let groups_fut = async {
            let (resp, _) = send_zhudong_request(
                &groups_url,
                "获取可用分组列表失败",
                RetryPolicy::Idempotent,
                &active_secrets,
                |client| auth.apply_headers(client.get(&groups_url).timeout(REQUEST_TIMEOUT)),
            )
            .await?;
            let (status, headers, body) = read_response_text(resp).await?;
            let deprecated = has_legacy_pat_deprecated_header(&headers);
            let json = parse_sub2_json_and_check(
                status,
                &headers,
                &body,
                "/api/v1/groups/available",
                &active_secrets,
            )?;
            Ok::<(Value, bool), String>((json, deprecated))
        };

        let rates_fut = async {
            let Ok((resp, _)) =
                send_with_resilient_client(&rates_url, RetryPolicy::Idempotent, |client| {
                    auth.apply_headers(client.get(&rates_url).timeout(Duration::from_secs(10)))
                })
                .await
            else {
                return HashMap::new();
            };
            let Ok((status, _headers, body)) = read_response_text(resp).await else {
                return HashMap::new();
            };
            if !(200..300).contains(&status) {
                return HashMap::new();
            }
            let Ok(json) = serde_json::from_str::<Value>(&body) else {
                return HashMap::new();
            };
            let mut map = HashMap::new();
            if let Some(obj) = json.get("data").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let (Ok(id), Some(rate)) = (k.parse::<i64>(), coerce_f64(v)) {
                        map.insert(id, rate);
                    }
                }
            }
            map
        };

        let (groups_res, rates_map) = tokio::join!(groups_fut, rates_fut);
        let (json, deprecated) = groups_res?;
        let arr = json
            .get("data")
            .and_then(|d| {
                d.as_array()
                    .or_else(|| d.get("items").and_then(Value::as_array))
            })
            .cloned()
            .unwrap_or_default();

        let groups = arr
            .iter()
            .filter(|g| g.is_object())
            .map(|g| {
                let id = i64_field(g, &["id", "group_id"]);
                Sub2AvailableGroup {
                    id,
                    name: str_field(g, &["name"]),
                    description: str_field(g, &["description"]),
                    platform: str_field(g, &["platform"]),
                    rate_multiplier: f64_field(g, &["rate_multiplier", "rateMultiplier"]),
                    user_rate_multiplier: rates_map.get(&id).copied().or_else(|| {
                        opt_f64_field(g, &["user_rate_multiplier", "userRateMultiplier"])
                    }),
                    subscription_type: {
                        let s = str_field(g, &["subscription_type", "subscriptionType"]);
                        if !s.is_empty() {
                            s
                        } else if bool_field(g, &["is_subscription", "isSubscription"])
                            || str_field(g, &["billing_type", "billingType"])
                                .eq_ignore_ascii_case("subscription")
                        {
                            "subscription".to_string()
                        } else {
                            "standard".to_string()
                        }
                    },
                    daily_limit_cny: opt_f64_field(g, &["daily_limit_usd", "daily_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    weekly_limit_cny: opt_f64_field(g, &["weekly_limit_usd", "weekly_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    monthly_limit_cny: opt_f64_field(g, &["monthly_limit_usd", "monthly_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    is_exclusive: bool_field(g, &["is_exclusive", "isExclusive"]),
                    status: {
                        let s = str_field(g, &["status"]);
                        if s.is_empty() {
                            "active".to_string()
                        } else {
                            s
                        }
                    },
                }
            })
            .filter(|g| !g.name.is_empty())
            .collect();

        Ok((groups, deprecated))
    }

    /// 获取在线模型广场（`GET /api/v1/model-plaza`，仅 JWT / `uak_` 登录态调用；匿名 401 绝不清空会话）
    pub async fn fetch_model_plaza(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Sub2ModelPlazaResponse, bool), String> {
        let url = format!("{}/api/v1/model-plaza", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取模型广场失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/model-plaza",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_model_plaza(data), deprecated))
    }

    // ------------------------------------------------------------------------
    // 四、API Keys 管理（彻底移除 POST /api/token/batch/keys）
    // ------------------------------------------------------------------------

    /// 并发拉取分组 ID -> 名称映射（以公开 `status-meta` 为底表，叠加用户可用分组 `/groups/available`），
    /// 确保已过期订阅、受限或更名分组下的 Key 仍显示真实分组名而非误回退为 `"default"`。
    pub async fn fetch_group_name_map(base_url: &str, auth: &ZhudongAuth) -> HashMap<i64, String> {
        let (avail_res, meta_res) = tokio::join!(
            Self::list_available_groups(base_url, auth),
            Self::get_status_meta(base_url, None),
        );
        let mut map = HashMap::new();
        if let Ok(meta) = meta_res {
            for g in meta.groups_meta {
                if g.group_id > 0 && !g.name.trim().is_empty() {
                    map.insert(g.group_id, g.name);
                }
            }
        }
        if let Ok((avail, _)) = avail_res {
            for g in avail {
                if g.id > 0 && !g.name.trim().is_empty() {
                    map.insert(g.id, g.name);
                }
            }
        }
        map
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_keys_page(
        base_url: &str,
        auth: &ZhudongAuth,
        page: u32,
        size: u32,
        search: Option<&str>,
        status_filter: Option<&str>,
        group_id: Option<i64>,
    ) -> Result<(Vec<Value>, usize, u32, u32, bool), String> {
        let mut parsed_url =
            url::Url::parse(&format!("{}/api/v1/keys", base_url.trim_end_matches('/')))
                .map_err(|e| format!("构造密钥列表地址失败: {e}"))?;
        {
            let mut pairs = parsed_url.query_pairs_mut();
            pairs.append_pair("page", &page.to_string());
            pairs.append_pair("page_size", &size.to_string());
            if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("search", s);
            }
            if let Some(st) = status_filter.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("status", st);
            }
            if let Some(gid) = group_id.filter(|&id| id > 0) {
                pairs.append_pair("group_id", &gid.to_string());
            }
        }
        let url_str = parsed_url.to_string();
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url_str,
            "获取 API 密钥列表失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url_str).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json =
            parse_sub2_json_and_check(status, &headers, &body, "/api/v1/keys", &active_secrets)?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let (raw_items, total, resp_page, resp_size) = parse_paginated_array(data, page, size);
        Ok((raw_items, total, resp_page, resp_size, deprecated))
    }

    /// 分页获取 API Keys（`GET /api/v1/keys`，绝不回查远端明文，仅由上层叠加本地加密明文库）。
    /// 当调用方以 `page = 1, size >= 100` 请求全量列表且账号密钥总数超过单页上限时，自动翻页聚合（最多 10 页），
    /// 避免超过 100 个密钥的账号静默丢弃后续密钥。
    #[allow(clippy::too_many_arguments)]
    pub async fn list_keys(
        base_url: &str,
        auth: &ZhudongAuth,
        page: u32,
        size: u32,
        search: Option<&str>,
        status_filter: Option<&str>,
        group_id: Option<i64>,
    ) -> Result<(ZhudongTokenListResponse, bool), String> {
        const MAX_AUTO_KEY_PAGES: u32 = 10;
        let safe_page = page.max(1);
        let safe_size = size.clamp(1, 200);

        let (first_page_res, group_name_map) = tokio::join!(
            Self::fetch_keys_page(
                base_url,
                auth,
                safe_page,
                safe_size,
                search,
                status_filter,
                group_id,
            ),
            Self::fetch_group_name_map(base_url, auth),
        );

        let (raw_items, mut total, resp_page, mut resp_size, mut deprecated) = first_page_res?;
        let mut items: Vec<ZhudongToken> = raw_items
            .iter()
            .map(|item| parse_sub2_key_item(item, &group_name_map))
            .collect();

        if safe_page == 1 && safe_size >= 100 && total > items.len() && !items.is_empty() {
            let mut seen_ids: HashSet<i64> =
                items.iter().map(|t| t.id).filter(|&id| id > 0).collect();
            let page_fetch_size = resp_size.max(safe_size).clamp(1, 200);
            for next_page in 2..=MAX_AUTO_KEY_PAGES {
                if items.len() >= total {
                    break;
                }
                match Self::fetch_keys_page(
                    base_url,
                    auth,
                    next_page,
                    page_fetch_size,
                    search,
                    status_filter,
                    group_id,
                )
                .await
                {
                    Ok((next_raw, next_total, _, _, next_dep)) => {
                        deprecated = deprecated || next_dep;
                        total = total.max(next_total);
                        if next_raw.is_empty() {
                            break;
                        }
                        let mut added_any = false;
                        for raw in &next_raw {
                            let parsed = parse_sub2_key_item(raw, &group_name_map);
                            if parsed.id > 0 && !seen_ids.insert(parsed.id) {
                                continue;
                            }
                            items.push(parsed);
                            added_any = true;
                        }
                        if !added_any {
                            break;
                        }
                    }
                    Err(err) => {
                        log::warn!(
                            "[ZhudongClient] 自动拉取第 {next_page} 页密钥列表失败，返回已获取部分: {err}"
                        );
                        break;
                    }
                }
            }
            total = total.max(items.len());
            resp_size = u32::try_from(items.len())
                .unwrap_or(resp_size)
                .max(resp_size);
        }

        Ok((
            ZhudongTokenListResponse {
                items,
                total,
                page: resp_page,
                size: resp_size,
            },
            deprecated,
        ))
    }

    /// 获取单个 API Key 的服务端最新元数据（`GET /api/v1/keys/:id`，仅用于核验 `key_prefix` 与状态，绝不回查远端明文）
    pub async fn get_key(
        base_url: &str,
        auth: &ZhudongAuth,
        id: i64,
    ) -> Result<(ZhudongToken, bool), String> {
        if id <= 0 {
            return Err("无效的密钥 ID".to_string());
        }
        let url = format!("{}/api/v1/keys/{id}", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取 API 密钥详情失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "GET /api/v1/keys/:id",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_sub2_key_item(data, &HashMap::new()), deprecated))
    }

    /// 获取建/轮换 Key 所需的二次验证因子（`GET /api/v1/user/security/verification-factors`）
    pub async fn get_verification_factors(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Sub2VerificationFactors, bool), String> {
        if auth.is_personal_api_key() {
            // 授权写权限的 `uak_` 服务端免三选一二次密码弹窗
            return Ok((
                Sub2VerificationFactors {
                    required: false,
                    bypassed_by_api_key: true,
                    password_enabled: false,
                    totp_enabled: false,
                    passkey_enabled: false,
                    methods: Vec::new(),
                },
                false,
            ));
        }
        let url = format!(
            "{}/api/v1/user/security/verification-factors",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取安全验证方式失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/user/security/verification-factors",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let mut methods = str_vec_field(data, &["methods", "available_methods", "factors"]);
        let password_enabled = opt_bool_field(
            data,
            &["password_enabled", "passwordEnabled", "has_password"],
        )
        .unwrap_or_else(|| methods.iter().any(|m| m.eq_ignore_ascii_case("password")));
        let totp_enabled = opt_bool_field(data, &["totp_enabled", "totpEnabled", "has_totp"])
            .unwrap_or_else(|| methods.iter().any(|m| m.eq_ignore_ascii_case("totp")));
        let passkey_enabled =
            opt_bool_field(data, &["passkey_enabled", "passkeyEnabled", "has_passkey"])
                .unwrap_or_else(|| methods.iter().any(|m| m.eq_ignore_ascii_case("passkey")));
        if methods.is_empty() {
            if password_enabled {
                methods.push("password".to_string());
            }
            if totp_enabled {
                methods.push("totp".to_string());
            }
            if passkey_enabled {
                methods.push("passkey".to_string());
            }
        }
        let required = opt_bool_field(
            data,
            &[
                "required",
                "verification_required",
                "api_key_create_verification_enabled",
            ],
        )
        .unwrap_or(!methods.is_empty());

        Ok((
            Sub2VerificationFactors {
                required,
                bypassed_by_api_key: false,
                password_enabled,
                totp_enabled,
                passkey_enabled,
                methods,
            },
            deprecated,
        ))
    }

    /// 创建新的推理 API Key（`POST /api/v1/keys`，唯一一次返回明文 `key`，限流 10 req/min 严禁重试）
    pub async fn create_key(
        base_url: &str,
        auth: &ZhudongAuth,
        input: &ZhudongCreateTokenInput,
        resolved_group_id: Option<i64>,
        group_name_map: &HashMap<i64, String>,
    ) -> Result<(ZhudongToken, bool), String> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err("密钥名称不能为空".to_string());
        }

        let quota = if input.unlimited_quota {
            0.0
        } else if let Some(q) = input.quota_cny.filter(|&v| v.is_finite() && v >= 0.0) {
            round_cny(q)
        } else if let Some(legacy_q) = input.remain_quota.filter(|&v| v > 0) {
            quota_to_cny(legacy_q, DEFAULT_QUOTA_PER_UNIT)
        } else {
            0.0
        };

        let mut payload = serde_json::Map::new();
        payload.insert("name".to_string(), Value::String(name.to_string()));
        if let Some(gid) = input.group_id.or(resolved_group_id).filter(|&id| id > 0) {
            payload.insert("group_id".to_string(), json!(gid));
        }
        if let Some(ref gids) = input.group_ids {
            let valid: Vec<i64> = gids.iter().copied().filter(|&id| id > 0).collect();
            if !valid.is_empty() {
                payload.insert("group_ids".to_string(), json!(valid));
            }
        }
        payload.insert("quota".to_string(), json!(quota));

        let expires_in_days = input.expires_in_days.or_else(|| {
            input.expired_time.and_then(|ts| {
                let now = chrono::Utc::now().timestamp();
                if ts > now {
                    Some(((ts - now) as f64 / 86400.0).ceil().max(1.0) as i64)
                } else {
                    None
                }
            })
        });
        if let Some(days) = expires_in_days.filter(|&d| d > 0) {
            payload.insert("expires_in_days".to_string(), json!(days));
        }
        if let Some(limit) = input.concurrency_limit.filter(|&v| v > 0) {
            payload.insert("concurrency_limit".to_string(), json!(limit));
        }
        if let Some(v) = input.rate_limit_5h.filter(|&v| v > 0.0) {
            payload.insert("rate_limit_5h".to_string(), json!(round_cny(v)));
        }
        if let Some(v) = input.rate_limit_1d.filter(|&v| v > 0.0) {
            payload.insert("rate_limit_1d".to_string(), json!(round_cny(v)));
        }
        if let Some(v) = input.rate_limit_7d.filter(|&v| v > 0.0) {
            payload.insert("rate_limit_7d".to_string(), json!(round_cny(v)));
        }
        if let Some(ref ver) = input.verification {
            payload.insert("verification".to_string(), build_verification_json(ver));
        }

        let url = format!("{}/api/v1/keys", base_url.trim_end_matches('/'));
        let mut active_secrets = auth.active_secrets();
        if let Some(ref ver) = input.verification {
            if let Some(ref pwd) = ver.password {
                if !pwd.is_empty() {
                    active_secrets.push(pwd.as_str());
                }
            }
            if let Some(ref code) = ver.totp_code {
                if !code.is_empty() {
                    active_secrets.push(code.as_str());
                }
            }
        }

        let body_val = Value::Object(payload);
        let (resp, _) = send_zhudong_request(
            &url,
            "创建 API 密钥失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&body_val)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/keys",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let mut token = parse_sub2_key_item(data, group_name_map);

        // 若前端指定了模型白名单，创建后紧接调用 PUT /api/v1/keys/:id/model-limits
        let models_to_apply: Vec<String> = input.model_limits_list.clone().unwrap_or_else(|| {
            input
                .model_limits
                .as_deref()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        });
        if token.id > 0 && input.model_limits_enabled == Some(true) && !models_to_apply.is_empty() {
            match Self::update_key_model_limits(base_url, auth, token.id, true, &models_to_apply)
                .await
            {
                Ok((limits, _)) => {
                    token.model_limits_enabled = limits.model_limits_enabled;
                    token.model_limits = limits.model_limits.join(",");
                    token.model_limits_list = limits.model_limits;
                }
                Err(err) => {
                    // 绝不丢弃新建密钥唯一一次返回的明文 sk-，但必须明确重置白名单状态并记告警日志，
                    // 防止 DS7982 服务端模型白名单复检拒绝时客户端误以为限制已生效。
                    log::warn!(
                        "[ZhudongClient] 新建密钥 id={} 成功，但应用单 Key 模型白名单失败（当前未启用模型白名单限制）: {}",
                        token.id,
                        sanitize_upstream_text(&err, &active_secrets)
                    );
                    token.model_limits_enabled = false;
                    token.model_limits.clear();
                    token.model_limits_list.clear();
                }
            }
        }

        Ok((token, deprecated))
    }

    /// 更新或轮换单个 API Key（`PUT /api/v1/keys/:id`，`regenerate_key: true` 时返回新明文 `key`）
    pub async fn update_key(
        base_url: &str,
        auth: &ZhudongAuth,
        input: &ZhudongUpdateTokenInput,
        group_name_map: &HashMap<i64, String>,
    ) -> Result<(ZhudongToken, bool), String> {
        if input.id <= 0 {
            return Err("无效的密钥 ID".to_string());
        }
        let mut payload = serde_json::Map::new();
        if let Some(ref name) = input.name {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                payload.insert("name".to_string(), Value::String(trimmed.to_string()));
            }
        }
        if let Some(gid) = input.group_id {
            payload.insert("group_id".to_string(), json!(gid));
        }
        if let Some(ref gids) = input.group_ids {
            payload.insert("group_ids".to_string(), json!(gids));
        }
        if let Some(ref status) = input.status {
            if !status.trim().is_empty() {
                payload.insert(
                    "status".to_string(),
                    Value::String(status.trim().to_string()),
                );
            }
        }
        if let Some(q) = input.quota_cny.filter(|&v| v.is_finite() && v >= 0.0) {
            payload.insert("quota".to_string(), json!(round_cny(q)));
        }
        if let Some(days) = input.expires_in_days {
            payload.insert("expires_in_days".to_string(), json!(days));
        }
        if let Some(limit) = input.concurrency_limit {
            payload.insert("concurrency_limit".to_string(), json!(limit));
        }
        if let Some(v) = input.rate_limit_5h {
            payload.insert("rate_limit_5h".to_string(), json!(round_cny(v)));
        }
        if let Some(v) = input.rate_limit_1d {
            payload.insert("rate_limit_1d".to_string(), json!(round_cny(v)));
        }
        if let Some(v) = input.rate_limit_7d {
            payload.insert("rate_limit_7d".to_string(), json!(round_cny(v)));
        }
        if input.regenerate_key == Some(true) {
            payload.insert("regenerate_key".to_string(), Value::Bool(true));
        }
        if let Some(ref ver) = input.verification {
            payload.insert("verification".to_string(), build_verification_json(ver));
        }

        let url = format!(
            "{}/api/v1/keys/{}",
            base_url.trim_end_matches('/'),
            input.id
        );
        let mut active_secrets = auth.active_secrets();
        if let Some(ref ver) = input.verification {
            if let Some(ref pwd) = ver.password {
                if !pwd.is_empty() {
                    active_secrets.push(pwd.as_str());
                }
            }
            if let Some(ref code) = ver.totp_code {
                if !code.is_empty() {
                    active_secrets.push(code.as_str());
                }
            }
        }
        let retry_policy = if input.regenerate_key == Some(true) {
            RetryPolicy::None
        } else {
            RetryPolicy::ConnectOnly
        };
        let body_val = Value::Object(payload);
        let (resp, _) = send_zhudong_request(
            &url,
            "更新 API 密钥失败",
            retry_policy,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .put(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&body_val)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "PUT /api/v1/keys/:id",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_sub2_key_item(data, group_name_map), deprecated))
    }

    /// 删除 API Key（`DELETE /api/v1/keys/:id`）
    pub async fn delete_key(
        base_url: &str,
        auth: &ZhudongAuth,
        id: i64,
    ) -> Result<(bool, bool), String> {
        if id <= 0 {
            return Err("无效的密钥 ID".to_string());
        }
        let url = format!("{}/api/v1/keys/{id}", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "删除 API 密钥失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| auth.apply_headers(client.delete(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let _ = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "DELETE /api/v1/keys/:id",
            &active_secrets,
        )?;
        Ok((true, deprecated))
    }

    /// 更新或清除单 Key 模型白名单（`PUT /api/v1/keys/:id/model-limits`）
    pub async fn update_key_model_limits(
        base_url: &str,
        auth: &ZhudongAuth,
        id: i64,
        enabled: bool,
        models: &[String],
    ) -> Result<(Sub2KeyModelLimits, bool), String> {
        if id <= 0 {
            return Err("无效的密钥 ID".to_string());
        }
        let cleaned: Vec<String> = models
            .iter()
            .map(|m| m.trim())
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        let payload = json!({
            "model_limits_enabled": enabled,
            "model_limits": cleaned,
        });
        let url = format!(
            "{}/api/v1/keys/{id}/model-limits",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "更新密钥模型白名单失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .put(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "PUT /api/v1/keys/:id/model-limits",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((
            Sub2KeyModelLimits {
                model_limits_enabled: opt_bool_field(
                    data,
                    &["model_limits_enabled", "modelLimitsEnabled"],
                )
                .unwrap_or(enabled),
                model_limits: {
                    let list = str_vec_field(data, &["model_limits", "modelLimits"]);
                    if list.is_empty() && !cleaned.is_empty() && enabled {
                        cleaned
                    } else {
                        list
                    }
                },
            },
            deprecated,
        ))
    }

    // ------------------------------------------------------------------------
    // 五、双通道并发、订阅套餐、余额直购、易支付与卡密兑换
    // ------------------------------------------------------------------------

    /// 获取双通道并发总览与生效中的 24h 并发卡（`GET /api/v1/zhudong/boosts`）
    pub async fn get_boosts(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Sub2BoostSummary, bool), String> {
        let url = format!("{}/api/v1/zhudong/boosts", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取并发通道与并发卡信息失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/zhudong/boosts",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let base_concurrency = {
            let b = i64_field(data, &["base_concurrency", "baseConcurrency"]);
            if b > 0 {
                b
            } else {
                100
            }
        };
        let subscription_concurrency = opt_i64_field(
            data,
            &["subscription_concurrency", "subscriptionConcurrency"],
        )
        .filter(|&v| v > 0);
        let boost_delta = i64_field(data, &["boost_delta", "boostDelta"]).max(0);
        let effective_concurrency = {
            let e = i64_field(data, &["effective_concurrency", "effectiveConcurrency"]);
            if e > 0 {
                e
            } else {
                base_concurrency.saturating_add(boost_delta)
            }
        };
        let effective_subscription_concurrency =
            subscription_concurrency.map(|sub| sub.saturating_add(boost_delta));
        let boosts = data
            .get("boosts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|b| b.is_object())
                    .map(|b| Sub2BoostItem {
                        id: i64_field(b, &["id"]),
                        user_id: i64_field(b, &["user_id", "userId"]),
                        amount: i64_field(b, &["amount"]),
                        starts_at: opt_str_field(b, &["starts_at", "startsAt"]),
                        expires_at: opt_str_field(b, &["expires_at", "expiresAt"]),
                        status: str_field(b, &["status"]),
                        source_ref: str_field(b, &["source_ref", "sourceRef"]),
                        created_at: opt_str_field(b, &["created_at", "createdAt"]),
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok((
            Sub2BoostSummary {
                base_concurrency,
                subscription_concurrency,
                boost_delta,
                effective_concurrency,
                effective_subscription_concurrency,
                boosts,
            },
            deprecated,
        ))
    }

    /// 获取在售订阅套餐与 24h 并发卡列表（`GET /api/v1/zhudong/plans`）
    pub async fn list_plans(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Vec<Sub2PlanItem>, bool), String> {
        let url = format!("{}/api/v1/zhudong/plans", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取套餐与并发卡列表失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/zhudong/plans",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let arr = data
            .as_array()
            .or_else(|| data.get("items").and_then(Value::as_array))
            .or_else(|| data.get("plans").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default();

        let plans = arr
            .iter()
            .filter(|p| p.is_object())
            .map(|p| {
                let is_boost = bool_field(p, &["is_boost", "isBoost"])
                    || opt_i64_field(p, &["boost_amount", "boostAmount"]).is_some_and(|v| v > 0)
                    || str_field(p, &["plan_type", "type"]).eq_ignore_ascii_case("boost");
                Sub2PlanItem {
                    id: i64_field(p, &["id", "plan_id"]),
                    name: str_field(p, &["name", "title"]),
                    description: str_field(p, &["description"]),
                    price: round_cny(f64_field(p, &["price", "amount"])),
                    original_price: opt_f64_field(p, &["original_price", "originalPrice"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    group_id: opt_i64_field(p, &["group_id", "groupId"]).filter(|&v| v > 0),
                    group_name: p
                        .pointer("/group/name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| str_field(p, &["group_name", "groupName"])),
                    validity_days: i64_field(p, &["validity_days", "validityDays", "days"]),
                    validity_hours: opt_i64_field(p, &["validity_hours", "validityHours", "hours"])
                        .filter(|&v| v > 0),
                    is_boost,
                    boost_amount: opt_i64_field(p, &["boost_amount", "boostAmount"])
                        .filter(|&v| v > 0),
                    daily_limit_cny: opt_f64_field(p, &["daily_limit_usd", "daily_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    weekly_limit_cny: opt_f64_field(p, &["weekly_limit_usd", "weekly_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    monthly_limit_cny: opt_f64_field(p, &["monthly_limit_usd", "monthly_limit"])
                        .filter(|&v| v > 0.0)
                        .map(round_cny),
                    concurrency: opt_i64_field(p, &["concurrency", "subscription_concurrency"])
                        .filter(|&v| v > 0),
                    balance_pay_enabled: opt_bool_field(
                        p,
                        &[
                            "balance_pay_enabled",
                            "balancePayEnabled",
                            "allow_balance_pay",
                        ],
                    )
                    .unwrap_or(true),
                    status: {
                        let s = str_field(p, &["status"]);
                        if s.is_empty() {
                            "active".to_string()
                        } else {
                            s
                        }
                    },
                    tags: str_vec_field(p, &["tags"]),
                }
            })
            .filter(|p| p.id > 0)
            .collect();

        Ok((plans, deprecated))
    }

    /// 获取有效订阅及日/周/月额度进度（聚合 `/api/v1/subscriptions/active` 与 `/progress`）
    pub async fn list_subscriptions(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Sub2SubscriptionOverview, bool), String> {
        let root = base_url.trim_end_matches('/');
        let active_url = format!("{root}/api/v1/subscriptions/active");
        let progress_url = format!("{root}/api/v1/subscriptions/progress");
        let active_secrets = auth.active_secrets();

        let active_fut = async {
            let (resp, _) = send_zhudong_request(
                &active_url,
                "获取当前订阅套餐失败",
                RetryPolicy::Idempotent,
                &active_secrets,
                |client| auth.apply_headers(client.get(&active_url).timeout(REQUEST_TIMEOUT)),
            )
            .await?;
            let (status, headers, body) = read_response_text(resp).await?;
            let deprecated = has_legacy_pat_deprecated_header(&headers);
            let json = parse_sub2_json_and_check(
                status,
                &headers,
                &body,
                "/api/v1/subscriptions/active",
                &active_secrets,
            )?;
            Ok::<(Value, bool), String>((json, deprecated))
        };

        let progress_fut = async {
            let Ok((resp, _)) =
                send_with_resilient_client(&progress_url, RetryPolicy::Idempotent, |client| {
                    auth.apply_headers(client.get(&progress_url).timeout(Duration::from_secs(12)))
                })
                .await
            else {
                return Vec::new();
            };
            let Ok((status, _headers, body)) = read_response_text(resp).await else {
                return Vec::new();
            };
            if !(200..300).contains(&status) {
                return Vec::new();
            }
            let Ok(json) = serde_json::from_str::<Value>(&body) else {
                return Vec::new();
            };
            json.get("data")
                .and_then(|d| {
                    d.as_array()
                        .or_else(|| d.get("items").and_then(Value::as_array))
                        .or_else(|| d.get("subscriptions").and_then(Value::as_array))
                })
                .cloned()
                .unwrap_or_default()
        };

        let (active_res, progress_items) = tokio::join!(active_fut, progress_fut);
        let (json, deprecated) = active_res?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let active_arr = data
            .as_array()
            .or_else(|| data.get("items").and_then(Value::as_array))
            .or_else(|| data.get("subscriptions").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default();

        let progress_by_id: HashMap<i64, Sub2SubscriptionItem> = progress_items
            .iter()
            .map(parse_subscription_item)
            .filter(|s| s.id > 0)
            .map(|s| (s.id, s))
            .collect();
        let progress_by_group: HashMap<i64, Sub2SubscriptionItem> = progress_items
            .iter()
            .map(parse_subscription_item)
            .filter(|s| s.group_id > 0)
            .map(|s| (s.group_id, s))
            .collect();

        let mut items: Vec<Sub2SubscriptionItem> = active_arr
            .iter()
            .map(|raw| {
                let mut item = parse_subscription_item(raw);
                let prog = progress_by_id
                    .get(&item.id)
                    .or_else(|| progress_by_group.get(&item.group_id));
                if let Some(p) = prog {
                    if item.daily.is_none() {
                        item.daily = p.daily.clone();
                    }
                    if item.weekly.is_none() {
                        item.weekly = p.weekly.clone();
                    }
                    if item.monthly.is_none() {
                        item.monthly = p.monthly.clone();
                    }
                    if item.days_remaining.is_none() {
                        item.days_remaining = p.days_remaining;
                    }
                    if item.concurrency.is_none() {
                        item.concurrency = p.concurrency;
                    }
                }
                item
            })
            .collect();

        if items.is_empty() && !progress_items.is_empty() {
            items = progress_items.iter().map(parse_subscription_item).collect();
        }

        let active_count = items
            .iter()
            .filter(|s| s.status.eq_ignore_ascii_case("active"))
            .count();

        Ok((
            Sub2SubscriptionOverview {
                active_count,
                items,
            },
            deprecated,
        ))
    }

    /// 余额直购订阅套餐或 24h 并发卡（`POST /api/v1/zhudong/subscriptions/balance-pay`，仅 JWT，严禁重试）
    pub async fn balance_pay_subscription(
        base_url: &str,
        auth: &ZhudongAuth,
        plan_id: i64,
    ) -> Result<(Sub2BalancePurchaseResult, bool), String> {
        if plan_id <= 0 {
            return Err("无效的套餐 ID".to_string());
        }
        let url = format!(
            "{}/api/v1/zhudong/subscriptions/balance-pay",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let payload = json!({ "plan_id": plan_id });
        let (resp, _) = send_zhudong_request(
            &url,
            "余额购买套餐失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/zhudong/subscriptions/balance-pay",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((
            Sub2BalancePurchaseResult {
                order_id: i64_field(data, &["order_id", "orderId", "id"]),
                out_trade_no: str_field(data, &["out_trade_no", "outTradeNo"]),
                plan_id: {
                    let pid = i64_field(data, &["plan_id", "planId"]);
                    if pid > 0 {
                        pid
                    } else {
                        plan_id
                    }
                },
                group_id: opt_i64_field(data, &["group_id", "groupId"]).filter(|&v| v > 0),
                plan_name: str_field(data, &["plan_name", "planName"]),
                price: round_cny(f64_field(data, &["price", "amount"])),
                new_balance: round_cny(f64_field(data, &["new_balance", "newBalance", "balance"])),
                is_boost: bool_field(data, &["is_boost", "isBoost"]),
                expires_at: opt_str_field(data, &["expires_at", "expiresAt"]),
            },
            deprecated,
        ))
    }

    /// 获取支付配置（`GET /api/v1/payment/config`）
    pub async fn get_payment_config(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(Sub2PaymentConfig, bool), String> {
        let url = format!("{}/api/v1/payment/config", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取支付配置失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/payment/config",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);

        let methods_arr = data
            .get("methods")
            .or_else(|| data.get("payment_types"))
            .or_else(|| data.get("channels"))
            .or_else(|| data.get("providers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut methods: Vec<Sub2PaymentMethod> = methods_arr
            .iter()
            .filter_map(|m| {
                if let Some(s) = m.as_str() {
                    let t = s.trim();
                    if t.is_empty() {
                        return None;
                    }
                    let name = match t {
                        "alipay" => "支付宝",
                        "wxpay" | "wechat" => "微信支付",
                        other => other,
                    };
                    return Some(Sub2PaymentMethod {
                        payment_type: t.to_string(),
                        name: name.to_string(),
                        enabled: true,
                        fee_rate: 0.0,
                        min_amount: None,
                        max_amount: None,
                    });
                }
                if !m.is_object() {
                    return None;
                }
                let ptype = str_field(m, &["type", "payment_type", "code", "id"]);
                if ptype.is_empty() {
                    return None;
                }
                let name = {
                    let n = str_field(m, &["name", "label"]);
                    if n.is_empty() {
                        match ptype.as_str() {
                            "alipay" => "支付宝".to_string(),
                            "wxpay" | "wechat" => "微信支付".to_string(),
                            _ => ptype.clone(),
                        }
                    } else {
                        n
                    }
                };
                Some(Sub2PaymentMethod {
                    payment_type: ptype,
                    name,
                    enabled: opt_bool_field(m, &["enabled", "active"]).unwrap_or(true),
                    fee_rate: f64_field(m, &["fee_rate", "feeRate"]),
                    min_amount: opt_f64_field(m, &["min_amount", "minAmount"]),
                    max_amount: opt_f64_field(m, &["max_amount", "maxAmount"]),
                })
            })
            .collect();

        if methods.is_empty() {
            if opt_bool_field(data, &["alipay_enabled"]).unwrap_or(false) {
                methods.push(Sub2PaymentMethod {
                    payment_type: "alipay".into(),
                    name: "支付宝".into(),
                    enabled: true,
                    fee_rate: 0.0,
                    min_amount: None,
                    max_amount: None,
                });
            }
            if opt_bool_field(data, &["wxpay_enabled", "wechat_enabled"]).unwrap_or(false) {
                methods.push(Sub2PaymentMethod {
                    payment_type: "wxpay".into(),
                    name: "微信支付".into(),
                    enabled: true,
                    fee_rate: 0.0,
                    min_amount: None,
                    max_amount: None,
                });
            }
        }

        let preset_amounts = data
            .get("preset_amounts")
            .or_else(|| data.get("presetAmounts"))
            .or_else(|| data.get("amounts"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(coerce_f64).collect())
            .unwrap_or_else(|| vec![10.0, 20.0, 50.0, 100.0, 200.0, 500.0]);

        Ok((
            Sub2PaymentConfig {
                enabled: opt_bool_field(data, &["enabled", "payment_enabled"]).unwrap_or(true),
                currency: {
                    let c = str_field(data, &["currency"]);
                    if c.is_empty() {
                        "CNY".to_string()
                    } else {
                        c
                    }
                },
                min_amount: {
                    let v = f64_field(data, &["min_amount", "minAmount"]);
                    if v > 0.0 {
                        v
                    } else {
                        1.0
                    }
                },
                max_amount: {
                    let v = f64_field(data, &["max_amount", "maxAmount"]);
                    if v > 0.0 {
                        v
                    } else {
                        10_000.0
                    }
                },
                preset_amounts,
                methods,
                balance_pay_enabled: opt_bool_field(
                    data,
                    &["balance_pay_enabled", "balancePayEnabled"],
                )
                .unwrap_or(true),
            },
            deprecated,
        ))
    }

    /// 创建在线支付订单（`POST /api/v1/payment/orders`，仅 JWT，严禁重试）
    pub async fn create_payment_order(
        base_url: &str,
        auth: &ZhudongAuth,
        input: &Sub2CreatePaymentOrderInput,
    ) -> Result<(Sub2PaymentOrderResult, bool), String> {
        let mut payload = serde_json::Map::new();
        payload.insert(
            "order_type".to_string(),
            Value::String(input.order_type.trim().to_string()),
        );
        payload.insert(
            "payment_type".to_string(),
            Value::String(input.payment_type.trim().to_string()),
        );
        payload.insert(
            "is_mobile".to_string(),
            Value::Bool(input.is_mobile.unwrap_or(false)),
        );
        if let Some(amount) = input.amount.filter(|&a| a.is_finite() && a > 0.0) {
            payload.insert("amount".to_string(), json!(round_cny(amount)));
        }
        if let Some(plan_id) = input.plan_id.filter(|&id| id > 0) {
            payload.insert("plan_id".to_string(), json!(plan_id));
        }

        let url = format!("{}/api/v1/payment/orders", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let body_val = Value::Object(payload);
        let (resp, _) = send_zhudong_request(
            &url,
            "创建在线支付订单失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&body_val)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/payment/orders",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_payment_order_item(data), deprecated))
    }

    /// 轮询查询单个支付订单状态（`GET /api/v1/payment/orders/:id`）
    pub async fn get_payment_order(
        base_url: &str,
        auth: &ZhudongAuth,
        order_id: i64,
    ) -> Result<(Sub2PaymentOrderResult, bool), String> {
        if order_id <= 0 {
            return Err("无效的订单 ID".to_string());
        }
        let url = format!(
            "{}/api/v1/payment/orders/{order_id}",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "查询支付订单状态失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "GET /api/v1/payment/orders/:id",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_payment_order_item(data), deprecated))
    }

    /// 手动核验支付结果（`POST /api/v1/payment/orders/verify`，用户点击「我已支付」）
    pub async fn verify_payment_order(
        base_url: &str,
        auth: &ZhudongAuth,
        out_trade_no: &str,
    ) -> Result<(Sub2PaymentOrderResult, bool), String> {
        let trade_no = out_trade_no.trim();
        if trade_no.is_empty() {
            return Err("订单号不能为空".to_string());
        }
        let url = format!(
            "{}/api/v1/payment/orders/verify",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let payload = json!({ "out_trade_no": trade_no });
        let (resp, _) = send_zhudong_request(
            &url,
            "核验支付结果失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/payment/orders/verify",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        Ok((parse_payment_order_item(data), deprecated))
    }

    /// 取消未支付订单（`POST /api/v1/payment/orders/:id/cancel`）
    pub async fn cancel_payment_order(
        base_url: &str,
        auth: &ZhudongAuth,
        order_id: i64,
    ) -> Result<(bool, bool), String> {
        if order_id <= 0 {
            return Err("无效的订单 ID".to_string());
        }
        let url = format!(
            "{}/api/v1/payment/orders/{order_id}/cancel",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "取消支付订单失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&json!({}))
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let _ = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/payment/orders/:id/cancel",
            &active_secrets,
        )?;
        Ok((true, deprecated))
    }

    /// 兑换码核销（`POST /api/v1/redeem`，仅 JWT，1:1 人民币元）
    pub async fn redeem_code(
        base_url: &str,
        auth: &ZhudongAuth,
        code: &str,
    ) -> Result<(ZhudongTopupResult, bool), String> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return Err("请输入兑换码".to_string());
        }
        let url = format!("{}/api/v1/redeem", base_url.trim_end_matches('/'));
        let mut active_secrets = auth.active_secrets();
        active_secrets.push(trimmed);
        let payload = json!({ "code": trimmed });
        let (resp, _) = send_zhudong_request(
            &url,
            "兑换码核销失败",
            RetryPolicy::None,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "POST /api/v1/redeem",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let value = round_cny(f64_field(data, &["value", "amount"]));
        let new_balance =
            opt_f64_field(data, &["new_balance", "newBalance", "balance"]).map(round_cny);
        let redeem_type = {
            let t = str_field(data, &["type", "redeem_type"]);
            if t.is_empty() {
                "balance".to_string()
            } else {
                t
            }
        };
        let message = {
            let m = str_field(data, &["message"]);
            if !m.is_empty() {
                sanitize_upstream_text(&m, &active_secrets)
            } else {
                "兑换成功".to_string()
            }
        };
        Ok((
            ZhudongTopupResult {
                success: true,
                quota_added: 0,
                amount_cny: value,
                new_balance,
                redeem_type,
                message,
            },
            deprecated,
        ))
    }

    /// 兑换码使用历史（`GET /api/v1/redeem/history`）
    pub async fn get_redeem_history(
        base_url: &str,
        auth: &ZhudongAuth,
        page: u32,
        page_size: u32,
        redeem_type: Option<&str>,
    ) -> Result<(Sub2RedeemHistoryPage, bool), String> {
        let safe_page = page.max(1);
        let safe_size = page_size.clamp(1, 100);
        let mut parsed_url = url::Url::parse(&format!(
            "{}/api/v1/redeem/history",
            base_url.trim_end_matches('/')
        ))
        .map_err(|e| format!("构造兑换记录地址失败: {e}"))?;
        {
            let mut pairs = parsed_url.query_pairs_mut();
            pairs.append_pair("page", &safe_page.to_string());
            pairs.append_pair("page_size", &safe_size.to_string());
            if let Some(t) = redeem_type.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("type", t);
            }
        }
        let url_str = parsed_url.to_string();
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url_str,
            "获取兑换历史失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url_str).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/redeem/history",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let (raw_items, total, resp_page, resp_size) =
            parse_paginated_array(data, safe_page, safe_size);
        let items = raw_items
            .iter()
            .filter(|v| v.is_object())
            .map(|v| Sub2RedeemHistoryItem {
                id: i64_field(v, &["id"]),
                code: str_field(v, &["code"]),
                redeem_type: str_field(v, &["type", "redeem_type"]),
                value: round_cny(f64_field(v, &["value", "amount"])),
                used_at: opt_str_field(v, &["used_at", "usedAt", "created_at"]),
                notes: str_field(v, &["notes", "description"]),
            })
            .collect();
        Ok((
            Sub2RedeemHistoryPage {
                items,
                total,
                page: resp_page,
                page_size: resp_size,
            },
            deprecated,
        ))
    }

    // ------------------------------------------------------------------------
    // 六、用量中心聚合快照与明细日志（1:1 人民币元）
    // ------------------------------------------------------------------------

    /// 获取用量中心聚合快照（`GET /api/v1/usage/dashboard/snapshot-v2`，45s 服务端缓存，首选数据源）
    pub async fn fetch_usage_snapshot(
        base_url: &str,
        auth: &ZhudongAuth,
        start_date: Option<&str>,
        end_date: Option<&str>,
        timezone: Option<&str>,
    ) -> Result<(Sub2UsageSnapshot, bool), String> {
        let tz = timezone
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Asia/Shanghai");
        let resolved_end = end_date
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(shanghai_today_date);
        let resolved_start = start_date
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| shanghai_days_ago_date(6));

        let mut parsed_url = url::Url::parse(&format!(
            "{}/api/v1/usage/dashboard/snapshot-v2",
            base_url.trim_end_matches('/')
        ))
        .map_err(|e| format!("构造用量快照地址失败: {e}"))?;
        {
            let mut pairs = parsed_url.query_pairs_mut();
            pairs.append_pair("start_date", &resolved_start);
            pairs.append_pair("end_date", &resolved_end);
            pairs.append_pair("timezone", tz);
        }
        let url_str = parsed_url.to_string();
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url_str,
            "获取用量汇总快照失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url_str).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let deprecated = has_legacy_pat_deprecated_header(&headers);
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/api/v1/usage/dashboard/snapshot-v2",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let snapshot = parse_usage_snapshot_data(data, &resolved_start, &resolved_end, tz);
        Ok((snapshot, deprecated))
    }

    async fn fetch_usage_logs_single(
        base_url: &str,
        auth: &ZhudongAuth,
        query: &ZhudongLogsQuery,
        page: u32,
        page_size: u32,
        api_key_id: Option<i64>,
    ) -> Result<(ZhudongLogsPage, bool), String> {
        let tz = query
            .timezone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Asia/Shanghai");
        let start_date = query
            .start_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                query
                    .start_timestamp
                    .filter(|&ts| ts > 0)
                    .and_then(unix_ts_to_shanghai_date)
            });
        let end_date = query
            .end_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                query
                    .end_timestamp
                    .filter(|&ts| ts > 0)
                    .and_then(unix_ts_to_shanghai_date)
            });

        let billing_type_param = normalize_usage_billing_type_query(query.billing_type.as_deref());

        let mut logs_url =
            url::Url::parse(&format!("{}/api/v1/usage", base_url.trim_end_matches('/')))
                .map_err(|e| format!("构造用量日志地址失败: {e}"))?;
        {
            let mut pairs = logs_url.query_pairs_mut();
            pairs.append_pair("page", &page.to_string());
            pairs.append_pair("page_size", &page_size.to_string());
            pairs.append_pair("timezone", tz);
            if let Some(kid) = api_key_id.filter(|&id| id > 0) {
                pairs.append_pair("api_key_id", &kid.to_string());
            }
            if let Some(gid) = query.group_id.filter(|&id| id > 0) {
                pairs.append_pair("group_id", &gid.to_string());
            }
            if let Some(m) = query
                .model_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("model", m);
            }
            if let Some(bt) = billing_type_param {
                pairs.append_pair("billing_type", bt);
            }
            if let Some(ref sd) = start_date {
                pairs.append_pair("start_date", sd);
            }
            if let Some(ref ed) = end_date {
                pairs.append_pair("end_date", ed);
            }
        }
        let logs_url_str = logs_url.to_string();

        let mut stats_url = url::Url::parse(&format!(
            "{}/api/v1/usage/stats",
            base_url.trim_end_matches('/')
        ))
        .ok();
        if let Some(ref mut u) = stats_url {
            let mut pairs = u.query_pairs_mut();
            pairs.append_pair("timezone", tz);
            if let Some(kid) = api_key_id.filter(|&id| id > 0) {
                pairs.append_pair("api_key_id", &kid.to_string());
            }
            if let Some(gid) = query.group_id.filter(|&id| id > 0) {
                pairs.append_pair("group_id", &gid.to_string());
            }
            if let Some(m) = query
                .model_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("model", m);
            }
            if let Some(bt) = billing_type_param {
                pairs.append_pair("billing_type", bt);
            }
            if let Some(ref sd) = start_date {
                pairs.append_pair("start_date", sd);
            }
            if let Some(ref ed) = end_date {
                pairs.append_pair("end_date", ed);
            }
        }
        let stats_url_str = stats_url.map(|u| u.to_string());

        let active_secrets = auth.active_secrets();
        let logs_fut = async {
            let (resp, _) = send_zhudong_request(
                &logs_url_str,
                "获取调用账单日志失败",
                RetryPolicy::Idempotent,
                &active_secrets,
                |client| auth.apply_headers(client.get(&logs_url_str).timeout(REQUEST_TIMEOUT)),
            )
            .await?;
            let (status, headers, body) = read_response_text(resp).await?;
            let deprecated = has_legacy_pat_deprecated_header(&headers);
            let json = parse_sub2_json_and_check(
                status,
                &headers,
                &body,
                "/api/v1/usage",
                &active_secrets,
            )?;
            Ok::<(Value, bool), String>((json, deprecated))
        };

        let stats_fut = async {
            let u = stats_url_str.as_ref()?;
            let Ok((resp, _)) = send_with_resilient_client(u, RetryPolicy::Idempotent, |client| {
                auth.apply_headers(client.get(u).timeout(Duration::from_secs(12)))
            })
            .await
            else {
                return None;
            };
            let Ok((status, _headers, body)) = read_response_text(resp).await else {
                return None;
            };
            if !(200..300).contains(&status) {
                return None;
            }
            let json = serde_json::from_str::<Value>(&body).ok()?;
            let data = json.get("data").unwrap_or(&json);
            let cost = round_cny(f64_field(
                data,
                &["actual_cost", "total_actual_cost", "total_cost", "cost"],
            ));
            let tokens = i64_field(data, &["total_tokens", "tokens"]);
            Some((cost, tokens))
        };

        let (logs_res, period_stats) = tokio::join!(logs_fut, stats_fut);
        let (json, deprecated) = logs_res?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let (raw_items, total, resp_page, resp_size) = parse_paginated_array(data, page, page_size);
        let items: Vec<ZhudongLogItem> = raw_items.iter().map(parse_sub2_usage_log_item).collect();

        let page_cny: f64 = round_cny(items.iter().map(|i| i.cost_cny).sum());
        let total_prompt: i64 = items.iter().map(|i| i.prompt_tokens).sum();
        let total_completion: i64 = items.iter().map(|i| i.completion_tokens).sum();
        let page_tokens = total_prompt.saturating_add(total_completion);

        let (period_cny, period_tokens, is_period_aggregate) = match period_stats {
            Some((cost, tokens)) => (Some(cost), Some(tokens.max(page_tokens)), true),
            None if (resp_page <= 1 && total <= items.len()) || total == 0 => {
                (Some(page_cny), Some(page_tokens), true)
            }
            None => (None, None, false),
        };

        let summary = ZhudongLogsSummary {
            total_cny: period_cny.unwrap_or(page_cny),
            total_prompt_tokens: total_prompt,
            total_completion_tokens: total_completion,
            total_requests: items.len(),
            period_cny,
            period_tokens,
            is_period_aggregate,
        };

        Ok((
            ZhudongLogsPage {
                items,
                total,
                page: resp_page,
                page_size: resp_size,
                summary,
            },
            deprecated,
        ))
    }

    /// 获取分页调用账单日志（`GET /api/v1/usage` + 并发汇总 `GET /api/v1/usage/stats`，1:1 人民币元）。
    /// 支持按 `token_name` 自动解析为匹配的 `api_key_id`（单键直查 / 2-5 键并发聚合 / 兜底按日志 `token_name` 精确过滤）。
    pub async fn fetch_usage_logs(
        base_url: &str,
        auth: &ZhudongAuth,
        query: &ZhudongLogsQuery,
    ) -> Result<(ZhudongLogsPage, bool), String> {
        let page = normalize_page_number(query.page);
        let page_size = query.page_size.unwrap_or(50).clamp(1, 200);
        let explicit_api_key_id = query.api_key_id.filter(|&id| id > 0);
        let token_name_filter = query
            .token_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(name_filter) = token_name_filter.filter(|_| explicit_api_key_id.is_none()) else {
            return Self::fetch_usage_logs_single(
                base_url,
                auth,
                query,
                page,
                page_size,
                explicit_api_key_id,
            )
            .await;
        };
        let (matched_ids, keys_dep) =
            match Self::list_keys(base_url, auth, 1, 100, Some(name_filter), None, None).await {
                Ok((key_page, dep)) => (
                    select_key_ids_by_token_name(&key_page.items, name_filter),
                    dep,
                ),
                Err(err) => {
                    log::warn!(
                    "[ZhudongClient] 按密钥名称筛选日志时反查密钥 ID 失败，退化为本地过滤: {err}"
                );
                    (Vec::new(), false)
                }
            };

        if matched_ids.len() == 1 {
            let (result_page, dep) = Self::fetch_usage_logs_single(
                base_url,
                auth,
                query,
                page,
                page_size,
                Some(matched_ids[0]),
            )
            .await?;
            return Ok((result_page, dep || keys_dep));
        }

        if (2..=5).contains(&matched_ids.len()) {
            let merge_fetch_size = page.saturating_mul(page_size).clamp(page_size, 200);
            let futs = matched_ids.iter().copied().map(|kid| {
                Self::fetch_usage_logs_single(base_url, auth, query, 1, merge_fetch_size, Some(kid))
            });
            let results = futures::future::join_all(futs).await;

            let mut merged_items: Vec<ZhudongLogItem> = Vec::new();
            let mut seen_log_ids: HashSet<i64> = HashSet::new();
            let mut total_sum: usize = 0;
            let mut deprecated = keys_dep;
            let mut agg_cost = 0.0_f64;
            let mut agg_tokens = 0_i64;
            let mut all_agg = true;

            for res in results {
                let (sub_page, sub_dep) = res?;
                deprecated = deprecated || sub_dep;
                total_sum = total_sum.saturating_add(sub_page.total);
                if sub_page.summary.is_period_aggregate {
                    if let Some(c) = sub_page.summary.period_cny {
                        agg_cost += c;
                    } else {
                        all_agg = false;
                    }
                    if let Some(t) = sub_page.summary.period_tokens {
                        agg_tokens = agg_tokens.saturating_add(t);
                    } else {
                        all_agg = false;
                    }
                } else {
                    all_agg = false;
                }
                for item in sub_page.items {
                    if item.id > 0 && !seen_log_ids.insert(item.id) {
                        continue;
                    }
                    merged_items.push(item);
                }
            }

            merged_items.sort_by(|a, b| {
                b.created_at
                    .cmp(&a.created_at)
                    .then_with(|| b.id.cmp(&a.id))
            });
            let total = total_sum.max(merged_items.len());
            let start = (page.saturating_sub(1) as usize).saturating_mul(page_size as usize);
            let paged_items: Vec<ZhudongLogItem> = merged_items
                .into_iter()
                .skip(start)
                .take(page_size as usize)
                .collect();

            let page_cny = round_cny(paged_items.iter().map(|i| i.cost_cny).sum());
            let total_prompt: i64 = paged_items.iter().map(|i| i.prompt_tokens).sum();
            let total_completion: i64 = paged_items.iter().map(|i| i.completion_tokens).sum();
            let page_tokens = total_prompt.saturating_add(total_completion);
            let (period_cny, period_tokens, is_period_aggregate) = if all_agg {
                (
                    Some(round_cny(agg_cost)),
                    Some(agg_tokens.max(page_tokens)),
                    true,
                )
            } else {
                (None, None, false)
            };

            return Ok((
                ZhudongLogsPage {
                    summary: ZhudongLogsSummary {
                        total_cny: period_cny.unwrap_or(page_cny),
                        total_prompt_tokens: total_prompt,
                        total_completion_tokens: total_completion,
                        total_requests: paged_items.len(),
                        period_cny,
                        period_tokens,
                        is_period_aggregate,
                    },
                    items: paged_items,
                    total,
                    page,
                    page_size,
                },
                deprecated,
            ));
        }

        // 0 个活跃密钥命中（如已删除的历史密钥名）或命中过多（>5 个）：回退到日志条目按 token_name 子串过滤
        let (mut raw_page, dep) =
            Self::fetch_usage_logs_single(base_url, auth, query, page, page_size, None).await?;
        let needle_lower = name_filter.to_ascii_lowercase();
        raw_page
            .items
            .retain(|item| item.token_name.to_ascii_lowercase().contains(&needle_lower));
        let page_cny = round_cny(raw_page.items.iter().map(|i| i.cost_cny).sum());
        let total_prompt: i64 = raw_page.items.iter().map(|i| i.prompt_tokens).sum();
        let total_completion: i64 = raw_page.items.iter().map(|i| i.completion_tokens).sum();
        let page_tokens = total_prompt.saturating_add(total_completion);
        let empty_and_no_keys = raw_page.items.is_empty() && matched_ids.is_empty();
        raw_page.total = raw_page.items.len();
        raw_page.summary = ZhudongLogsSummary {
            total_cny: page_cny,
            total_prompt_tokens: total_prompt,
            total_completion_tokens: total_completion,
            total_requests: raw_page.items.len(),
            period_cny: empty_and_no_keys.then_some(0.0),
            period_tokens: empty_and_no_keys.then_some(page_tokens),
            is_period_aggregate: empty_and_no_keys,
        };
        Ok((raw_page, dep || keys_dep))
    }

    /// `sk-` 免登录模式用量明细查询（`GET /v1/account/usage`）
    pub async fn fetch_sk_account_usage(
        base_url: &str,
        raw_key: &str,
        query: &ZhudongLogsQuery,
    ) -> Result<ZhudongLogsPage, String> {
        let key = normalize_api_key(raw_key);
        if key.is_empty() {
            return Err("缺少有效的 API Key".to_string());
        }
        let mut bearer = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| "API Key 包含非法请求头字符".to_string())?;
        bearer.set_sensitive(true);
        let page = normalize_page_number(query.page);
        let page_size = query.page_size.unwrap_or(50).clamp(1, 200);
        let mut url = url::Url::parse(&format!(
            "{}/v1/account/usage",
            base_url.trim_end_matches('/')
        ))
        .map_err(|e| format!("构造密钥用量地址失败: {e}"))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("page", &page.to_string());
            pairs.append_pair("page_size", &page_size.to_string());
            if let Some(m) = query
                .model_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("model", m);
            }
            if let Some(sd) = query
                .start_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("start_date", sd);
            } else if let Some(ts) = query.start_timestamp.filter(|&t| t > 0) {
                if let Some(sd) = unix_ts_to_shanghai_date(ts) {
                    pairs.append_pair("start_date", &sd);
                }
            }
            if let Some(ed) = query
                .end_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("end_date", ed);
            } else if let Some(ts) = query.end_timestamp.filter(|&t| t > 0) {
                if let Some(ed) = unix_ts_to_shanghai_date(ts) {
                    pairs.append_pair("end_date", &ed);
                }
            }
        }
        let url_str = url.to_string();
        let active_secrets = [key.as_str()];
        let (resp, _) = send_zhudong_request(
            &url_str,
            "获取密钥用量明细失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| {
                Ok(apply_base_headers(
                    client
                        .get(&url_str)
                        .header(AUTHORIZATION, bearer.clone())
                        .timeout(REQUEST_TIMEOUT),
                ))
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let json = parse_sub2_json_and_check(
            status,
            &headers,
            &body,
            "/v1/account/usage",
            &active_secrets,
        )?;
        let data = json.get("data").unwrap_or(&json);
        let (raw_items, mut total, resp_page, resp_size) =
            parse_paginated_array(data, page, page_size);
        let mut items: Vec<ZhudongLogItem> =
            raw_items.iter().map(parse_sub2_usage_log_item).collect();
        let filtered_by_token = query
            .token_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(needle) = filtered_by_token {
            let needle_lower = needle.to_ascii_lowercase();
            items.retain(|i| i.token_name.to_ascii_lowercase().contains(&needle_lower));
            total = items.len();
        }
        let billing_filter = normalize_usage_billing_type_query(query.billing_type.as_deref());
        if let Some(bt) = billing_filter {
            items.retain(|i| match bt {
                "1" => i.billing_type == "subscription",
                "0" => i.billing_type != "subscription",
                _ => true,
            });
            total = items.len();
        }
        let has_local_filter = filtered_by_token.is_some() || billing_filter.is_some();
        let page_cny = round_cny(items.iter().map(|i| i.cost_cny).sum());
        let total_prompt: i64 = items.iter().map(|i| i.prompt_tokens).sum();
        let total_completion: i64 = items.iter().map(|i| i.completion_tokens).sum();
        let summary_cost = if has_local_filter {
            None
        } else {
            opt_f64_field(data, &["total_actual_cost", "actual_cost", "total_cost"]).map(round_cny)
        };
        let summary_tokens = if has_local_filter {
            None
        } else {
            opt_i64_field(data, &["total_tokens"])
        };
        let is_agg = !has_local_filter
            && (summary_cost.is_some() || (resp_page <= 1 && total <= items.len()));

        Ok(ZhudongLogsPage {
            items,
            total,
            page: resp_page,
            page_size: resp_size,
            summary: ZhudongLogsSummary {
                total_cny: summary_cost.unwrap_or(page_cny),
                total_prompt_tokens: total_prompt,
                total_completion_tokens: total_completion,
                total_requests: total.min(100_000),
                period_cny: if is_agg {
                    Some(summary_cost.unwrap_or(page_cny))
                } else {
                    None
                },
                period_tokens: summary_tokens
                    .or(Some(total_prompt.saturating_add(total_completion))),
                is_period_aggregate: is_agg,
            },
        })
    }

    // ------------------------------------------------------------------------
    // 七、`sk-` 推理密钥探测与免登自查询（优先 `/v1/account/*`，兜底 `/api/usage/token`）
    // ------------------------------------------------------------------------

    /// `sk-` 免登录模式查询账号可见分组（`GET /v1/account/groups`）
    pub async fn fetch_sk_account_groups(
        base_url: &str,
        raw_key: &str,
    ) -> Vec<Sub2AccountGroupInfo> {
        let key = normalize_api_key(raw_key);
        if key.is_empty() || is_masked_api_key(&key) {
            return Vec::new();
        }
        let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {key}")) else {
            return Vec::new();
        };
        let url = format!("{}/v1/account/groups", base_url.trim_end_matches('/'));
        let Ok((resp, _)) = send_with_resilient_client(&url, RetryPolicy::Idempotent, |client| {
            Ok(apply_base_headers(
                client
                    .get(&url)
                    .header(AUTHORIZATION, bearer.clone())
                    .timeout(Duration::from_secs(10)),
            ))
        })
        .await
        else {
            return Vec::new();
        };
        let Ok((status, _headers, body)) = read_response_text(resp).await else {
            return Vec::new();
        };
        if !(200..300).contains(&status) {
            return Vec::new();
        }
        let Ok(json) = serde_json::from_str::<Value>(&body) else {
            return Vec::new();
        };
        let arr = json
            .get("data")
            .and_then(|d| {
                d.as_array()
                    .or_else(|| d.get("groups").and_then(Value::as_array))
            })
            .or_else(|| json.get("groups").and_then(Value::as_array));
        arr.map(|a| parse_account_groups_array(a))
            .unwrap_or_default()
    }

    /// 探测 `sk-` API Key：
    /// 1. 优先并行调用 Sub2API 原生 `GET /v1/account/key`（即使过期/耗尽仍可查询自身状态）+ `GET /v1/models`；
    /// 2. 若 `/v1/account/key` 成功，补充查询 `GET /v1/account/groups` 与 `GET /v1/account`（1:1 人民币元）；
    /// 3. 若站点不支持 `/v1/account/key`（404），兼容回退 `GET /api/usage/token`（局部 `/ 500000.0`）与
    ///    `/v1/dashboard/billing/usage`（局部 `/ 100.0`）；
    /// 4. 精准区分 `401`/`402`/`403`/`429`/`502`（`502` 上游故障绝不误判密钥失效）。
    pub async fn probe_api_key(base_url: &str, raw_key: &str) -> Result<ZhudongKeyBilling, String> {
        let key = normalize_api_key(raw_key);
        if key.is_empty() {
            return Err("请输入有效的 API Key（sk- 开头）".to_string());
        }
        if is_masked_api_key(&key) {
            return Err("检测到脱敏密钥（含 * 号），请粘贴完整的 sk- API Key".to_string());
        }
        let mut bearer = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| "API Key 包含非法请求头字符".to_string())?;
        bearer.set_sensitive(true);
        let base = base_url.trim_end_matches('/');

        let mut active_secrets = vec![key.as_str()];
        let trimmed_raw = raw_key.trim();
        if !trimmed_raw.is_empty() && trimmed_raw != key {
            active_secrets.push(trimmed_raw);
        }

        let account_key_url = format!("{base}/v1/account/key");
        let started = Instant::now();
        let account_key_outcome =
            send_with_resilient_client(&account_key_url, RetryPolicy::Idempotent, |client| {
                Ok(apply_base_headers(
                    client
                        .get(&account_key_url)
                        .header(AUTHORIZATION, bearer.clone())
                        .timeout(REQUEST_TIMEOUT),
                ))
            })
            .await;

        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

        let working_client = match account_key_outcome {
            Ok((resp, client)) => {
                let (ak_status, ak_headers, ak_body) = match read_response_text(resp).await {
                    Ok(t) => t,
                    Err(err) => {
                        return Ok(ZhudongKeyBilling {
                            valid: false,
                            hard_limit_usd: 0.0,
                            used_usd: 0.0,
                            remaining_usd: 0.0,
                            models: Vec::new(),
                            latency_ms,
                            message: format!(
                                "读取密钥信息响应失败: {}",
                                sanitize_upstream_text(&err, &active_secrets)
                            ),
                            network_error: true,
                            billing_available: false,
                            http_status: None,
                            error_kind: Some("network".to_string()),
                            error_reason: None,
                            retry_after_seconds: None,
                            account_key: None,
                            account_balance_cny: None,
                            unlimited_quota: false,
                        });
                    }
                };

                // 路径 A：原生 `/v1/account/key` 可用（200 OK）
                if (200..300).contains(&ak_status) {
                    if let Some(mut key_info) = parse_account_key_response(&ak_body) {
                        let models_url = format!("{base}/v1/models");
                        let groups_url = format!("{base}/v1/account/groups");
                        let account_url = format!("{base}/v1/account");

                        let (models_res, extra_groups, account_bal) = tokio::join!(
                            fetch_models_with_client(
                                &client,
                                &models_url,
                                &bearer,
                                &active_secrets
                            ),
                            fetch_account_groups(&client, &groups_url, &bearer),
                            fetch_account_balance(&client, &account_url, &bearer),
                        );

                        if key_info.groups.is_empty() && !extra_groups.is_empty() {
                            key_info.groups = extra_groups;
                        } else if !extra_groups.is_empty() {
                            let extra_by_id: HashMap<i64, &Sub2AccountGroupInfo> = extra_groups
                                .iter()
                                .filter(|g| g.id > 0)
                                .map(|g| (g.id, g))
                                .collect();
                            for g in &mut key_info.groups {
                                if let Some(extra) = extra_by_id.get(&g.id) {
                                    if g.description.trim().is_empty()
                                        && !extra.description.trim().is_empty()
                                    {
                                        g.description = extra.description.clone();
                                    }
                                    if g.platform.trim().is_empty()
                                        && !extra.platform.trim().is_empty()
                                    {
                                        g.platform = extra.platform.clone();
                                    }
                                }
                            }
                        }

                        let (
                            models,
                            models_http_status,
                            models_err_kind,
                            models_err_reason,
                            models_retry_after,
                        ) = match models_res {
                            Ok(list) => (list, Some(200), None, None, None),
                            Err(probe_err) => (
                                Vec::new(),
                                probe_err.http_status,
                                probe_err.error_kind,
                                probe_err.error_reason,
                                probe_err.retry_after_seconds,
                            ),
                        };

                        let unlimited = !key_info.quota_limited;
                        let (hard_limit, used, remaining) = if key_info.quota_limited {
                            (
                                key_info.quota_limit_cny,
                                key_info.quota_used_cny,
                                key_info.quota_remaining_cny,
                            )
                        } else if let Some(bal) = account_bal {
                            (bal, key_info.quota_used_cny, bal)
                        } else {
                            (0.0, key_info.quota_used_cny, 0.0)
                        };

                        let is_usable = key_info.is_usable;
                        let message = if !is_usable {
                            match key_info.unusable_cause.as_deref() {
                                Some(cause) if !cause.is_empty() => {
                                    format!("密钥当前不可用（{}）：{cause}", key_info.status)
                                }
                                _ => format!("密钥当前状态为 {}", key_info.status),
                            }
                        } else if models_http_status == Some(502) {
                            "密钥本身正常，但上游通道临时异常 (HTTP 502)，请稍后重试或切换分组/模型"
                                .to_string()
                        } else {
                            format!("密钥有效，可用模型 {} 个", models.len())
                        };

                        let error_kind = if !is_usable {
                            match key_info.status.as_str() {
                                "exhausted" => Some("insufficient_quota".to_string()),
                                "expired" | "inactive" => Some("forbidden".to_string()),
                                _ => models_err_kind,
                            }
                        } else {
                            models_err_kind
                        };

                        return Ok(ZhudongKeyBilling {
                            valid: is_usable,
                            hard_limit_usd: round_cny(hard_limit),
                            used_usd: round_cny(used),
                            remaining_usd: round_cny(remaining),
                            models,
                            latency_ms,
                            message,
                            network_error: models_http_status == Some(502),
                            billing_available: key_info.quota_limited || account_bal.is_some(),
                            http_status: if is_usable {
                                models_http_status.or(Some(200))
                            } else {
                                Some(200)
                            },
                            error_kind,
                            error_reason: key_info.unusable_cause.clone().or(models_err_reason),
                            retry_after_seconds: models_retry_after,
                            account_key: Some(key_info),
                            account_balance_cny: account_bal,
                            unlimited_quota: unlimited,
                        });
                    }
                }

                // 若 `/v1/account/key` 明确返回 401/402/403/429/502（非 404/405），精准分类返回
                if ak_status != 404 && ak_status != 405 && !(200..300).contains(&ak_status) {
                    let parsed = serde_json::from_str::<Value>(&ak_body).ok();
                    let reason = parsed.as_ref().and_then(extract_sub2_error_reason);
                    let raw_msg = parsed
                        .as_ref()
                        .map(|j| extract_sub2_error_message(j, &active_secrets))
                        .unwrap_or_default();
                    let retry_after = parse_retry_after_seconds(&ak_headers);
                    let kind = classify_probe_http_error(ak_status);
                    let message = format_sub2_api_error(
                        ak_status,
                        reason.as_deref(),
                        &raw_msg,
                        retry_after,
                        "/v1/account/key",
                    );
                    return Ok(ZhudongKeyBilling {
                        valid: false,
                        hard_limit_usd: 0.0,
                        used_usd: 0.0,
                        remaining_usd: 0.0,
                        models: Vec::new(),
                        latency_ms,
                        message,
                        // 502 / 5xx 上游故障不误判密钥失效
                        network_error: ak_status >= 500,
                        billing_available: false,
                        http_status: Some(ak_status),
                        error_kind: Some(kind.to_string()),
                        error_reason: reason,
                        retry_after_seconds: retry_after,
                        account_key: None,
                        account_balance_cny: None,
                        unlimited_quota: false,
                    });
                }

                client
            }
            Err(ZhudongSendError::Build(err)) => return Err(err),
            Err(ZhudongSendError::Transport(err)) => {
                let message = format_zhudong_transport_error("连接网关失败", err, &active_secrets);
                return Ok(ZhudongKeyBilling {
                    valid: false,
                    hard_limit_usd: 0.0,
                    used_usd: 0.0,
                    remaining_usd: 0.0,
                    models: Vec::new(),
                    latency_ms,
                    message,
                    network_error: true,
                    billing_available: false,
                    http_status: None,
                    error_kind: Some("network".to_string()),
                    error_reason: None,
                    retry_after_seconds: None,
                    account_key: None,
                    account_balance_cny: None,
                    unlimited_quota: false,
                });
            }
        };

        // 路径 B：兼容兜底（`/v1/models` + `/api/usage/token` 500000 换算 + `/v1/dashboard/billing/usage` /100）
        let models_url = format!("{base}/v1/models");
        let compat_usage_url = format!("{base}/api/usage/token");
        let billing_usage_url = format!("{base}/v1/dashboard/billing/usage");

        let (models_res, compat_usage, billing_used) = tokio::join!(
            fetch_models_with_client(&working_client, &models_url, &bearer, &active_secrets),
            fetch_compat_usage_token(&working_client, &compat_usage_url, &bearer),
            fetch_dashboard_billing_usage(&working_client, &billing_usage_url, &bearer),
        );

        match models_res {
            Ok(models) => {
                let (hard_limit, used, remaining, unlimited, billing_avail) =
                    if let Some((limit_cny, used_cny, unlim)) = compat_usage {
                        let rem = if unlim {
                            0.0
                        } else {
                            round_cny((limit_cny - used_cny).max(0.0))
                        };
                        (limit_cny, used_cny, rem, unlim, true)
                    } else if let Some(used_cny) = billing_used {
                        (0.0, used_cny, 0.0, false, false)
                    } else {
                        (0.0, 0.0, 0.0, false, false)
                    };
                Ok(ZhudongKeyBilling {
                    valid: true,
                    hard_limit_usd: hard_limit,
                    used_usd: used,
                    remaining_usd: remaining,
                    message: format!("密钥有效，可用模型 {} 个", models.len()),
                    models,
                    latency_ms,
                    network_error: false,
                    billing_available: billing_avail,
                    http_status: Some(200),
                    error_kind: None,
                    error_reason: None,
                    retry_after_seconds: None,
                    account_key: None,
                    account_balance_cny: None,
                    unlimited_quota: unlimited,
                })
            }
            Err(probe_err) => Ok(ZhudongKeyBilling {
                valid: false,
                hard_limit_usd: 0.0,
                used_usd: 0.0,
                remaining_usd: 0.0,
                models: Vec::new(),
                latency_ms,
                message: probe_err.message,
                network_error: probe_err.network_error,
                billing_available: false,
                http_status: probe_err.http_status,
                error_kind: probe_err.error_kind,
                error_reason: probe_err.error_reason,
                retry_after_seconds: probe_err.retry_after_seconds,
                account_key: None,
                account_balance_cny: None,
                unlimited_quota: false,
            }),
        }
    }
}

// ============================================================================
// 内部解析辅助函数
// ============================================================================

fn parse_auth_session_bundle(data: &Value) -> Result<NativeAuthSessionBundle, String> {
    let access_token = str_field(data, &["access_token", "accessToken", "token"]);
    if access_token.trim().is_empty() {
        return Err("[AUTH_MISSING_TOKEN] 登录响应缺少 access_token".to_string());
    }
    let refresh_token = str_field(data, &["refresh_token", "refreshToken"]);
    let now = chrono::Utc::now().timestamp();
    let access_expires_at = opt_i64_field(data, &["expires_in", "expiresIn"])
        .filter(|&secs| secs > 0)
        .map(|secs| now.saturating_add(secs))
        .or_else(|| {
            parse_timestamp_secs(
                data.get("expires_at")
                    .or_else(|| data.get("access_expires_at")),
            )
        });
    let user = data
        .get("user")
        .filter(|u| u.is_object())
        .and_then(|u| parse_sub2_user_profile(u).ok());

    Ok(NativeAuthSessionBundle {
        access_token: access_token.trim().to_string(),
        refresh_token: refresh_token.trim().to_string(),
        access_expires_at,
        user,
    })
}

fn parse_paginated_array(
    data: &Value,
    default_page: u32,
    default_size: u32,
) -> (Vec<Value>, usize, u32, u32) {
    if let Some(arr) = data.as_array() {
        (arr.clone(), arr.len(), default_page, default_size)
    } else if let Some(obj) = data.as_object() {
        let items = obj
            .get("items")
            .or_else(|| obj.get("records"))
            .or_else(|| obj.get("logs"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = obj
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(items.len());
        let p = obj
            .get("page")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
            .unwrap_or(default_page);
        let s = obj
            .get("page_size")
            .or_else(|| obj.get("pageSize"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
            .unwrap_or(default_size);
        (items, total, p, s)
    } else {
        (Vec::new(), 0, default_page, default_size)
    }
}

pub(crate) fn parse_usage_snapshot_data(
    data: &Value,
    start_date: &str,
    end_date: &str,
    timezone: &str,
) -> Sub2UsageSnapshot {
    let stats_obj = data
        .get("stats")
        .or_else(|| data.get("summary"))
        .filter(|v| v.is_object())
        .unwrap_or(data);
    let stats = Sub2UsageStats {
        total_requests: i64_field(stats_obj, &["total_requests", "requests", "totalRequests"]),
        total_tokens: i64_field(stats_obj, &["total_tokens", "tokens", "totalTokens"]),
        input_tokens: i64_field(
            stats_obj,
            &["total_input_tokens", "input_tokens", "inputTokens"],
        ),
        output_tokens: i64_field(
            stats_obj,
            &["total_output_tokens", "output_tokens", "outputTokens"],
        ),
        cache_read_tokens: i64_field(
            stats_obj,
            &[
                "total_cache_read_tokens",
                "cache_read_tokens",
                "cacheReadTokens",
            ],
        ),
        cache_creation_tokens: i64_field(
            stats_obj,
            &[
                "total_cache_creation_tokens",
                "cache_creation_tokens",
                "cacheCreationTokens",
            ],
        ),
        total_cost_cny: round_cny(f64_field(stats_obj, &["total_cost", "totalCost", "cost"])),
        actual_cost_cny: round_cny(f64_field(
            stats_obj,
            &[
                "total_actual_cost",
                "actual_cost",
                "actualCost",
                "total_cost",
                "totalCost",
            ],
        )),
        avg_duration_ms: f64_field(
            stats_obj,
            &["average_duration_ms", "avg_duration_ms", "avgDurationMs"],
        ),
    };

    let trend_arr = data
        .get("trend")
        .and_then(|t| {
            t.as_array()
                .or_else(|| t.get("trend").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default();
    let trend = trend_arr
        .iter()
        .filter(|p| p.is_object())
        .map(|p| Sub2UsageTrendPoint {
            date: str_field(p, &["date", "bucket", "day", "timestamp"]),
            requests: i64_field(p, &["requests", "total_requests", "count"]),
            tokens: i64_field(p, &["total_tokens", "tokens"]),
            input_tokens: i64_field(p, &["input_tokens", "inputTokens"]),
            output_tokens: i64_field(p, &["output_tokens", "outputTokens"]),
            cache_read_tokens: i64_field(p, &["cache_read_tokens", "cacheReadTokens"]),
            cache_creation_tokens: i64_field(p, &["cache_creation_tokens", "cacheCreationTokens"]),
            cost_cny: round_cny(f64_field(p, &["cost", "total_cost", "totalCost"])),
            actual_cost_cny: round_cny(f64_field(
                p,
                &["actual_cost", "actualCost", "cost", "total_cost"],
            )),
        })
        .collect();

    let models_arr = data
        .get("models")
        .and_then(|m| {
            m.as_array()
                .or_else(|| m.get("models").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default();
    let models = models_arr
        .iter()
        .filter(|m| m.is_object())
        .map(|m| Sub2UsageModelStat {
            model: str_field(m, &["model", "model_name", "name"]),
            requests: i64_field(m, &["requests", "total_requests", "count"]),
            tokens: i64_field(m, &["total_tokens", "tokens"]),
            input_tokens: i64_field(m, &["input_tokens", "inputTokens"]),
            output_tokens: i64_field(m, &["output_tokens", "outputTokens"]),
            cache_read_tokens: i64_field(m, &["cache_read_tokens", "cacheReadTokens"]),
            cache_creation_tokens: i64_field(m, &["cache_creation_tokens", "cacheCreationTokens"]),
            cost_cny: round_cny(f64_field(m, &["cost", "total_cost", "totalCost"])),
            actual_cost_cny: round_cny(f64_field(
                m,
                &["actual_cost", "actualCost", "cost", "total_cost"],
            )),
        })
        .filter(|m| !m.model.is_empty())
        .collect();

    Sub2UsageSnapshot {
        stats,
        trend,
        models,
        start_date: start_date.to_string(),
        end_date: end_date.to_string(),
        timezone: timezone.to_string(),
    }
}

fn classify_probe_http_error(status: u16) -> &'static str {
    match status {
        401 => "auth_invalid",
        402 => "insufficient_quota",
        403 => "forbidden",
        429 => "rate_limited",
        // 含 502 上游故障，绝不误判用户密钥失效
        500..=599 => "upstream_error",
        _ => "api_error",
    }
}

struct ModelsProbeError {
    http_status: Option<u16>,
    error_kind: Option<String>,
    error_reason: Option<String>,
    retry_after_seconds: Option<u64>,
    network_error: bool,
    message: String,
}

async fn fetch_models_with_client(
    client: &reqwest::Client,
    url: &str,
    bearer: &HeaderValue,
    active_secrets: &[&str],
) -> Result<Vec<String>, ModelsProbeError> {
    let resp = apply_base_headers(
        client
            .get(url)
            .header(AUTHORIZATION, bearer.clone())
            .timeout(Duration::from_secs(15)),
    )
    .send()
    .await
    .map_err(|e| ModelsProbeError {
        http_status: None,
        error_kind: Some("network".to_string()),
        error_reason: None,
        retry_after_seconds: None,
        network_error: true,
        message: format_zhudong_transport_error("探测可用模型失败", e, active_secrets),
    })?;

    let (status, headers, body) = read_response_text(resp)
        .await
        .map_err(|e| ModelsProbeError {
            http_status: None,
            error_kind: Some("network".to_string()),
            error_reason: None,
            retry_after_seconds: None,
            network_error: true,
            message: sanitize_upstream_text(&e, active_secrets),
        })?;

    if !(200..300).contains(&status) {
        let parsed = serde_json::from_str::<Value>(&body).ok();
        let reason = parsed.as_ref().and_then(extract_sub2_error_reason);
        let raw_msg = parsed
            .as_ref()
            .map(|j| extract_sub2_error_message(j, active_secrets))
            .unwrap_or_default();
        let retry_after = parse_retry_after_seconds(&headers);
        let message = format_sub2_api_error(
            status,
            reason.as_deref(),
            &raw_msg,
            retry_after,
            "/v1/models",
        );
        return Err(ModelsProbeError {
            http_status: Some(status),
            error_kind: Some(classify_probe_http_error(status).to_string()),
            error_reason: reason,
            retry_after_seconds: retry_after,
            // 含 502 上游故障，绝不误判用户密钥失效
            network_error: status >= 500,
            message,
        });
    }

    let json = serde_json::from_str::<Value>(&body).map_err(|_| ModelsProbeError {
        http_status: Some(status),
        error_kind: Some("api_error".to_string()),
        error_reason: None,
        retry_after_seconds: None,
        network_error: false,
        message: "模型列表响应非有效 JSON".to_string(),
    })?;

    let arr = json
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| ModelsProbeError {
            http_status: Some(status),
            error_kind: Some("api_error".to_string()),
            error_reason: None,
            retry_after_seconds: None,
            network_error: false,
            message: "模型列表响应缺少 data 数组".to_string(),
        })?;

    let mut models: Vec<String> = arr
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    models.sort();
    models.dedup();
    Ok(models)
}

pub(crate) fn parse_account_key_response(body: &str) -> Option<Sub2AccountKeyInfo> {
    let json = serde_json::from_str::<Value>(body).ok()?;
    let data = json.get("data").filter(|d| d.is_object()).unwrap_or(&json);
    if !data.is_object() {
        return None;
    }
    let has_marker = data
        .get("object")
        .and_then(Value::as_str)
        .is_some_and(|o| o.contains("account.key"))
        || data.get("key_prefix").is_some()
        || data.get("is_usable").is_some();
    if !has_marker {
        return None;
    }
    let quota_obj = data.get("quota").filter(|q| q.is_object());
    let quota_limited = quota_obj
        .and_then(|q| opt_bool_field(q, &["limited"]))
        .unwrap_or(false);
    let quota_limit_cny = quota_obj
        .map(|q| round_cny(f64_field(q, &["limit"])))
        .unwrap_or(0.0);
    let quota_used_cny = quota_obj
        .map(|q| round_cny(f64_field(q, &["used"])))
        .unwrap_or(0.0);
    let quota_remaining_cny = quota_obj
        .map(|q| {
            opt_f64_field(q, &["remaining"])
                .map(round_cny)
                .unwrap_or_else(|| round_cny((quota_limit_cny - quota_used_cny).max(0.0)))
        })
        .unwrap_or(0.0);

    let groups = data
        .get("groups")
        .and_then(Value::as_array)
        .map(|arr| parse_account_groups_array(arr))
        .unwrap_or_default();

    Some(Sub2AccountKeyInfo {
        id: i64_field(data, &["id"]),
        name: str_field(data, &["name"]),
        key_prefix: str_field(data, &["key_prefix", "keyPrefix"]),
        status: {
            let s = str_field(data, &["status"]);
            if s.is_empty() {
                "active".to_string()
            } else {
                s
            }
        },
        is_usable: opt_bool_field(data, &["is_usable", "isUsable"]).unwrap_or(true),
        unusable_cause: opt_str_field(data, &["unusable_cause", "unusableCause"]),
        expires_at: opt_str_field(data, &["expires_at", "expiresAt"]),
        days_until_expiry: opt_i64_field(data, &["days_until_expiry", "daysUntilExpiry"]),
        quota_limited,
        quota_limit_cny,
        quota_used_cny,
        quota_remaining_cny,
        concurrency_limit: opt_i64_field(data, &["concurrency_limit", "concurrencyLimit"])
            .filter(|&v| v > 0),
        route_mode: opt_str_field(data, &["route_mode", "routeMode"]),
        groups,
    })
}

fn parse_account_groups_array(arr: &[Value]) -> Vec<Sub2AccountGroupInfo> {
    arr.iter()
        .filter(|g| g.is_object())
        .map(|g| Sub2AccountGroupInfo {
            id: i64_field(g, &["id", "group_id"]),
            name: str_field(g, &["name"]),
            platform: str_field(g, &["platform"]),
            rate_multiplier: f64_field(g, &["rate_multiplier", "rateMultiplier"]),
            subscription_type: {
                let s = str_field(g, &["subscription_type", "subscriptionType"]);
                if !s.is_empty() {
                    s
                } else if bool_field(g, &["is_subscription", "isSubscription"])
                    || str_field(g, &["billing_type", "billingType"])
                        .eq_ignore_ascii_case("subscription")
                {
                    "subscription".to_string()
                } else {
                    "standard".to_string()
                }
            },
            description: str_field(g, &["description"]),
        })
        .filter(|g| !g.name.is_empty())
        .collect()
}

async fn fetch_account_groups(
    client: &reqwest::Client,
    url: &str,
    bearer: &HeaderValue,
) -> Vec<Sub2AccountGroupInfo> {
    let Ok(resp) = apply_base_headers(
        client
            .get(url)
            .header(AUTHORIZATION, bearer.clone())
            .timeout(Duration::from_secs(10)),
    )
    .send()
    .await
    else {
        return Vec::new();
    };
    let Ok((status, _headers, body)) = read_response_text(resp).await else {
        return Vec::new();
    };
    if !(200..300).contains(&status) {
        return Vec::new();
    }
    let Ok(json) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let arr = json
        .get("data")
        .and_then(|d| {
            d.as_array()
                .or_else(|| d.get("groups").and_then(Value::as_array))
        })
        .or_else(|| json.get("groups").and_then(Value::as_array));
    arr.map(|a| parse_account_groups_array(a))
        .unwrap_or_default()
}

async fn fetch_account_balance(
    client: &reqwest::Client,
    url: &str,
    bearer: &HeaderValue,
) -> Option<f64> {
    let resp = apply_base_headers(
        client
            .get(url)
            .header(AUTHORIZATION, bearer.clone())
            .timeout(Duration::from_secs(10)),
    )
    .send()
    .await
    .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(&body).ok()?;
    let data = json.get("data").filter(|d| d.is_object()).unwrap_or(&json);
    opt_f64_field(data, &["balance", "balance_cny"]).map(round_cny)
}

/// 兼容兜底：`GET /api/usage/token`（局部显式 `/ 500000.0` 换算，`code: true`）
pub(crate) fn parse_compat_usage_token_response(
    status: u16,
    body: &str,
) -> Option<(f64, f64, bool)> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("code") == Some(&Value::Bool(false))
        || json.get("success") == Some(&Value::Bool(false))
    {
        return None;
    }
    let data = json.get("data").filter(|d| d.is_object())?;
    let unlimited = bool_field(data, &["unlimited_quota", "unlimitedQuota"]);
    let total_granted = f64_field(data, &["total_granted", "total_available"]);
    let total_used = f64_field(data, &["total_used"]);
    // 兼容层 /api/usage/token 使用 500,000 配额单位（局部显式换算）
    let limit_cny = round_cny(total_granted / DEFAULT_QUOTA_PER_UNIT as f64);
    let used_cny = round_cny(total_used / DEFAULT_QUOTA_PER_UNIT as f64);
    Some((limit_cny, used_cny, unlimited))
}

async fn fetch_compat_usage_token(
    client: &reqwest::Client,
    url: &str,
    bearer: &HeaderValue,
) -> Option<(f64, f64, bool)> {
    let resp = apply_base_headers(
        client
            .get(url)
            .header(AUTHORIZATION, bearer.clone())
            .timeout(Duration::from_secs(10)),
    )
    .send()
    .await
    .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_compat_usage_token_response(status, &body)
}

/// 兼容兜底：`GET /v1/dashboard/billing/usage`（局部显式 `/ 100.0` 换算）
pub(crate) fn parse_dashboard_billing_usage_response(status: u16, body: &str) -> Option<f64> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("error").is_some() {
        return None;
    }
    let total_cents = json.get("total_usage").and_then(coerce_f64)?;
    if !total_cents.is_finite() || total_cents < 0.0 {
        return None;
    }
    Some(round_cny(total_cents / 100.0))
}

async fn fetch_dashboard_billing_usage(
    client: &reqwest::Client,
    url: &str,
    bearer: &HeaderValue,
) -> Option<f64> {
    let resp = apply_base_headers(
        client
            .get(url)
            .header(AUTHORIZATION, bearer.clone())
            .timeout(Duration::from_secs(10)),
    )
    .send()
    .await
    .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_dashboard_billing_usage_response(status, &body)
}

/// 按用户输入的 `token_name` 在密钥列表中解析匹配的 `api_key_id`：
/// 优先精确匹配（忽略大小写），否则返回所有包含子串的密钥 ID（去重、保序）。
pub(crate) fn select_key_ids_by_token_name(keys: &[ZhudongToken], token_name: &str) -> Vec<i64> {
    let needle = token_name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut exact = Vec::new();
    for k in keys {
        if k.id > 0 && k.name.trim().to_ascii_lowercase() == needle && !exact.contains(&k.id) {
            exact.push(k.id);
        }
    }
    if !exact.is_empty() {
        return exact;
    }
    let mut partial = Vec::new();
    for k in keys {
        if k.id > 0 && k.name.to_ascii_lowercase().contains(&needle) && !partial.contains(&k.id) {
            partial.push(k.id);
        }
    }
    partial
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polymorphic_error_envelope_handles_int_and_string_codes() {
        let h = HeaderMap::new();
        // Int code 401 from /api/v1/model-plaza
        let err1 = parse_sub2_json_and_check(
            401,
            &h,
            r#"{"code":401,"message":"Authentication required"}"#,
            "/api/v1/model-plaza",
            &[],
        )
        .unwrap_err();
        assert!(err1.contains("[UNAUTHORIZED]"));
        assert!(err1.contains("(HTTP 401)"));

        // String code UNAUTHORIZED from /api/v1/payment/config
        let err2 = parse_sub2_json_and_check(
            401,
            &h,
            r#"{"code":"UNAUTHORIZED","message":"Authorization header is required"}"#,
            "/api/v1/payment/config",
            &[],
        )
        .unwrap_err();
        assert!(err2.contains("[UNAUTHORIZED]"));

        // 403 PERSONAL_API_KEY_FORBIDDEN
        let err3 = parse_sub2_json_and_check(
            403,
            &h,
            r#"{"code":403,"reason":"PERSONAL_API_KEY_FORBIDDEN","message":"write disabled"}"#,
            "POST /api/v1/keys",
            &[],
        )
        .unwrap_err();
        assert!(err3.starts_with("[PERSONAL_API_KEY_FORBIDDEN]"));
        assert!(err3.contains("(HTTP 403)"));

        // 409 SUBSCRIPTION_GROUP_CONFLICT
        let err4 = parse_sub2_json_and_check(
            409,
            &h,
            r#"{"code":409,"reason":"SUBSCRIPTION_GROUP_CONFLICT","message":"conflict"}"#,
            "POST /api/v1/zhudong/subscriptions/balance-pay",
            &[],
        )
        .unwrap_err();
        assert!(err4.starts_with("[SUBSCRIPTION_GROUP_CONFLICT]"));

        // 429 with Retry-After header
        let mut h429 = HeaderMap::new();
        h429.insert(RETRY_AFTER, HeaderValue::from_static("45"));
        let err5 = parse_sub2_json_and_check(
            429,
            &h429,
            r#"{"code":429,"reason":"GATEWAY_CONCURRENCY_LIMIT","message":"too many"}"#,
            "/api/v1/auth/login",
            &[],
        )
        .unwrap_err();
        assert!(err5.contains("[RATE_LIMITED]"));
        assert!(err5.contains("Retry-After: 45s"));

        // 502 upstream error mask
        let err6 = parse_sub2_json_and_check(
            502,
            &h,
            r#"{"code":502,"reason":"upstream_error","message":"bad gateway"}"#,
            "/v1/models",
            &[],
        )
        .unwrap_err();
        assert!(err6.starts_with("[UPSTREAM_ERROR]"));
        assert!(err6.contains("与您的密钥无关"));
    }

    #[test]
    fn native_user_profile_and_keys_use_direct_1_to_1_cny_without_500k_scaling() {
        let user_json = json!({
            "id": 42,
            "email": "alice@zdai.xyz",
            "username": "alice",
            "role": "user",
            "balance": 128.56,
            "total_recharged": 300.0,
            "concurrency": 100,
            "status": "active",
            "allowed_groups": [1, 2, 7]
        });
        let profile = parse_sub2_user_profile(&user_json).unwrap();
        assert!((profile.balance - 128.56).abs() < 1e-6);
        assert!((profile.quota_cny - 128.56).abs() < 1e-6);
        assert!((profile.total_recharged - 300.0).abs() < 1e-6);
        assert_eq!(profile.concurrency, 100);
        assert_eq!(profile.allowed_groups, vec![1, 2, 7]);

        let mut gmap = HashMap::new();
        gmap.insert(7, "Claude Code官方纯血max-可外接".to_string());

        // Remote hashed key (no plaintext `key` returned)
        let hashed_key_json = json!({
            "id": 99,
            "name": "web-created",
            "key_prefix": "sk-abcd1234",
            "group_id": 7,
            "status": "active",
            "quota": 50.0,
            "quota_used": 12.34,
            "expires_at": "2027-01-01T00:00:00Z",
            "needs_rotation": false,
            "has_sealed_secret": false
        });
        let tok = parse_sub2_key_item(&hashed_key_json, &gmap);
        assert!(!tok.has_plaintext);
        assert!(tok.key.is_empty());
        assert_eq!(tok.key_prefix, "sk-abcd1234");
        assert!((tok.quota_cny - 50.0).abs() < 1e-6);
        assert!((tok.used_cny - 12.34).abs() < 1e-6);
        assert!((tok.remain_cny - 37.66).abs() < 1e-6);
        assert!(!tok.unlimited_quota);
        assert_eq!(tok.group, "Claude Code官方纯血max-可外接");

        // Unlimited quota key (`quota: 0`) with one-time plaintext returned on create
        let created_json = json!({
            "id": 100,
            "name": "desktop-managed",
            "key": "sk-fresh-plaintext-key-1234567890",
            "group_id": 7,
            "status": "active",
            "quota": 0,
            "quota_used": 3.5
        });
        let created = parse_sub2_key_item(&created_json, &gmap);
        assert!(created.has_plaintext);
        assert_eq!(created.key, "sk-fresh-plaintext-key-1234567890");
        assert!(created.unlimited_quota);
        assert!((created.used_cny - 3.5).abs() < 1e-6);
    }

    #[test]
    fn status_meta_handles_omitted_effective_multiplier_and_optional_peak_valley() {
        let raw = json!({
            "peak_valley_state": {
                "timezone": "Asia/Shanghai",
                "now": "20:07",
                "is_workday": true,
                "is_peak": false,
                "is_valley": true,
                "period": "valley",
                "current_ratio": 0.35,
                "ratio": 0.35,
                "multiplier": 0.35,
                "peak_ratio": 0.7,
                "valley_ratio": 0.35,
                "label": "当前低谷 0.35x",
                "next_transition_hint": "明日 09:00 转高峰",
                "next_change": "明日 09:00 转高峰",
                "next_transition_at": "2026-12-17T09:00:00+08:00"
            },
            "groups_meta": [
                {
                    "group_id": 15,
                    "name": "诛冬重型科研",
                    "group_name": "诛冬重型科研",
                    "description": "按次",
                    "platform": "openai",
                    "rate_multiplier": 1,
                    "subscription_type": "standard",
                    "billing_type": "per_call",
                    "billing_label": "单次 ¥0.005",
                    "ratio_label": "单次 ¥0.005",
                    "tags": [],
                    "cache_applicable": false,
                    "online_accounts": 1,
                    "total_accounts": 1,
                    "online_channels": 1,
                    "total_channels": 1,
                    "configured_models": ["诛冬"],
                    "vendor_cluster": "Zhudong",
                    "vendor": "openai",
                    "sort_order": 15
                }
            ]
        });
        let meta = parse_status_meta(&raw);
        assert!(meta.peak_valley_state.as_ref().unwrap().is_valley);
        assert_eq!(meta.groups_meta.len(), 1);
        assert_eq!(meta.groups_meta[0].group_id, 15);
        assert_eq!(meta.groups_meta[0].effective_multiplier, None);
        assert_eq!(meta.groups_meta[0].is_valley, None);
    }

    #[test]
    fn channel_monitor_handles_null_arrays_and_hidden_throughput() {
        let raw = json!({
            "config": {
                "enabled": true,
                "refresh_interval_seconds": 60,
                "platforms": [{"platform": "anthropic", "enabled": true, "models": null}],
                "group_ids": null,
                "ignored_error_categories": null
            },
            "coverage": {
                "computed_at": "2026-12-16T12:07:22Z",
                "data_through": "2026-12-16T12:07:00Z",
                "aggregation_lag_seconds": 45
            },
            "metrics": {
                "request_count": 0,
                "has_traffic": true,
                "success_rate": 0.996,
                "error_rate": 0.004,
                "cache_rate": 0.67,
                "ttft": {"sample_count": 0, "p50_ms": 5000, "p90_ms": 15000, "p95_ms": 30000, "avg_ms": 6271.4}
            },
            "health": {
                "overall": "warning",
                "score": 75.0,
                "error_rate_score": 98.5,
                "ttft_score": 50.0,
                "cache_score": 67.4,
                "minimum_sample": 50
            },
            "trend": []
        });
        let snap = parse_channel_monitor_snapshot(&raw);
        assert!(snap.enabled);
        assert_eq!(snap.platforms, vec!["anthropic"]);
        assert!(snap.metrics.as_ref().unwrap().has_traffic);
        assert!((snap.health.as_ref().unwrap().score - 75.0).abs() < 1e-6);
    }

    #[test]
    fn legacy_pat_deprecated_header_and_compat_conversions_work() {
        let mut h = HeaderMap::new();
        h.insert(
            LEGACY_PAT_DEPRECATED_HEADER,
            HeaderValue::from_static("true"),
        );
        assert!(has_legacy_pat_deprecated_header(&h));

        // Only compat /api/usage/token divides by 500,000
        let (limit, used, unlim) = parse_compat_usage_token_response(
            200,
            r#"{"code":true,"data":{"total_granted":1000000,"total_used":250000,"unlimited_quota":false}}"#,
        )
        .unwrap();
        assert!((limit - 2.0).abs() < 1e-6);
        assert!((used - 0.5).abs() < 1e-6);
        assert!(!unlim);

        // Only /v1/dashboard/billing/usage divides by 100
        let billing_used =
            parse_dashboard_billing_usage_response(200, r#"{"total_usage":1234.5}"#).unwrap();
        assert!((billing_used - 12.345).abs() < 1e-6);
    }

    #[test]
    fn sanitize_upstream_text_redacts_sk_uak_and_bearer() {
        let raw =
            "auth failed for Bearer eyJhbGciOi.secret and sk-1234567890abcd and uak_abcdefgh1234";
        let clean = sanitize_upstream_text(raw, &["my-password-123"]);
        assert!(!clean.contains("eyJhbGciOi"));
        assert!(!clean.contains("sk-1234567890abcd"));
        assert!(!clean.contains("uak_abcdefgh1234"));
    }

    #[test]
    fn usage_log_uses_direct_actual_cost_cny_without_500k_division() {
        let item = json!({
            "id": 501,
            "created_at": "2026-12-16T12:00:00Z",
            "model": "claude-sonnet-5-5",
            "api_key_id": 9,
            "api_key": {"name": "main-key"},
            "group_id": 7,
            "group": {"name": "Claude Code官方纯血max-可外接"},
            "input_tokens": 1000,
            "output_tokens": 200,
            "cache_read_tokens": 9000,
            "cache_creation_tokens": 0,
            "actual_cost": 0.1234,
            "total_cost": 0.2,
            "duration_ms": 2400,
            "first_token_ms": 450,
            "stream": true
        });
        let parsed = parse_sub2_usage_log_item(&item);
        assert!((parsed.cost_cny - 0.1234).abs() < 1e-6);
        assert!((parsed.actual_cost_cny - 0.1234).abs() < 1e-6);
        assert!((parsed.total_cost_cny - 0.2).abs() < 1e-6);
        assert_eq!(parsed.total_input_tokens, 10_000);
        assert!((parsed.cache_hit_rate.unwrap() - 0.9).abs() < 1e-6);
        assert_eq!(parsed.token_name, "main-key");
    }

    #[test]
    fn parse_sub2_usage_log_item_distinguishes_integer_subscription_and_wallet_overflow() {
        let subscription_row = serde_json::json!({
            "id": 9001,
            "created_at": "2026-12-23T05:53:36+08:00",
            "model": "deepseek-v4.1-flash",
            "api_key_id": 18,
            "api_key": {"name": "deepseek不限量科研卡专属"},
            "group_id": 28,
            "group": {"name": "deepseek不限量科研卡专属", "is_subscription": true},
            "billing_type": 1,
            "billing_mode": "token",
            "subscription_id": 42,
            "input_tokens": 667,
            "output_tokens": 497,
            "cache_read_tokens": 527_360,
            "cache_creation_tokens": 0,
            "actual_cost": 0.0264,
            "total_cost": 0.0264,
            "duration_ms": 13_800
        });
        let sub_parsed = parse_sub2_usage_log_item(&subscription_row);
        assert_eq!(sub_parsed.billing_type, "subscription");
        assert_eq!(sub_parsed.billing_mode, "token");
        assert_eq!(sub_parsed.subscription_id, Some(42));
        assert!((sub_parsed.cost_cny - 0.0).abs() < 1e-9);
        assert!((sub_parsed.actual_cost_cny - 0.0264).abs() < 1e-6);
        assert!((sub_parsed.total_cost_cny - 0.0264).abs() < 1e-6);

        // Explicit billing_type: 0 on a subscription group represents wallet overflow — must stay balance!
        let overflow_row = serde_json::json!({
            "id": 9002,
            "created_at": "2026-12-23T05:54:00+08:00",
            "model": "deepseek-v4.1-flash",
            "group": {"name": "deepseek不限量科研卡专属", "is_subscription": true},
            "billing_type": 0,
            "subscription_id": 42,
            "actual_cost": 0.0264,
            "total_cost": 0.0264
        });
        let overflow_parsed = parse_sub2_usage_log_item(&overflow_row);
        assert_eq!(overflow_parsed.billing_type, "balance");
        assert!((overflow_parsed.cost_cny - 0.0264).abs() < 1e-6);
        assert!((overflow_parsed.actual_cost_cny - 0.0264).abs() < 1e-6);

        // Fallback when billing_type is omitted but subscription_id > 0
        let fallback_sub_row = serde_json::json!({
            "id": 9003,
            "model": "deepseek-v4.1-flash",
            "subscription_id": 99,
            "actual_cost": 0.05
        });
        let fallback_parsed = parse_sub2_usage_log_item(&fallback_sub_row);
        assert_eq!(fallback_parsed.billing_type, "subscription");
        assert!((fallback_parsed.cost_cny - 0.0).abs() < 1e-9);
        assert!((fallback_parsed.actual_cost_cny - 0.05).abs() < 1e-6);

        assert_eq!(
            normalize_usage_billing_type_query(Some("balance")),
            Some("0")
        );
        assert_eq!(normalize_usage_billing_type_query(Some("0")), Some("0"));
        assert_eq!(
            normalize_usage_billing_type_query(Some("subscription")),
            Some("1")
        );
        assert_eq!(normalize_usage_billing_type_query(Some("1")), Some("1"));
        assert_eq!(normalize_usage_billing_type_query(Some("all")), None);
        assert_eq!(normalize_usage_billing_type_query(None), None);
    }

    #[test]
    fn parse_account_key_supports_expired_or_exhausted_self_query() {
        let body = r#"{
            "object": "account.key",
            "id": 77,
            "name": "expired-key",
            "key_prefix": "sk-exp123",
            "status": "expired",
            "is_usable": false,
            "unusable_cause": "API_KEY_EXPIRED",
            "expires_at": "2026-01-01T00:00:00Z",
            "days_until_expiry": -5,
            "quota": {"limited": true, "limit": 50.0, "used": 49.5, "remaining": 0.5, "unit": "USD"},
            "groups": [{"id": 2, "name": "deepseek", "platform": "deepseek", "rate_multiplier": 0.12, "subscription_type": "standard", "description": ""}]
        }"#;
        let info = parse_account_key_response(body).unwrap();
        assert_eq!(info.id, 77);
        assert!(!info.is_usable);
        assert_eq!(info.unusable_cause.as_deref(), Some("API_KEY_EXPIRED"));
        assert!(info.quota_limited);
        assert!((info.quota_limit_cny - 50.0).abs() < 1e-6);
        assert!((info.quota_used_cny - 49.5).abs() < 1e-6);
        assert!((info.quota_remaining_cny - 0.5).abs() < 1e-6);
        assert_eq!(info.groups.len(), 1);
    }

    #[test]
    fn build_pricing_live_plaza_preserves_modalities_group_id_join_subscription_and_zero_prices() {
        let meta = parse_status_meta(&json!({
            "peak_valley_state": {
                "timezone": "Asia/Shanghai",
                "now": "12:51",
                "is_workday": true,
                "is_peak": false,
                "is_valley": true,
                "period": "valley",
                "current_ratio": 0.35,
                "ratio": 0.35,
                "multiplier": 0.35,
                "peak_ratio": 0.7,
                "valley_ratio": 0.35,
                "label": "当前低谷 0.35x",
                "next_transition_hint": "今日 14:00 转高峰"
            },
            "groups_meta": [
                {
                    "group_id": 12,
                    "name": "deepseek官key",
                    "platform": "deepseek",
                    "rate_multiplier": 0.7,
                    "effective_multiplier": 0.35,
                    "subscription_type": "standard",
                    "billing_type": "peak_valley",
                    "billing_label": "0.35x 低谷",
                    "ratio_label": "0.35x 低谷",
                    "is_valley": true,
                    "is_peak": false,
                    "online_channels": 3,
                    "total_channels": 3,
                    "configured_models": ["deepseek-v4-pro", "deepseek-v4.1-flash"]
                },
                {
                    "group_id": 28,
                    "name": "deepseek不限量卡专属",
                    "platform": "deepseek",
                    "rate_multiplier": 1,
                    "subscription_type": "subscription",
                    "is_subscription": true,
                    "billing_type": "subscription",
                    "billing_label": "套餐不限量",
                    "ratio_label": "套餐专属",
                    "online_channels": 2,
                    "total_channels": 2,
                    "configured_models": ["deepseek-v4.1-flash"]
                }
            ]
        }));

        let plaza = parse_model_plaza(&json!({
            "description": "live",
            "groups": [
                {
                    "id": 12,
                    "name": "deepseek官key-新版",
                    "platform": "deepseek",
                    "rate_multiplier": 0.7,
                    "peak_rate_enabled": true,
                    "models": [
                        {
                            "name": "deepseek-tools-asr",
                            "platform": "deepseek",
                            "input_modalities": ["audio"],
                            "output_modalities": ["text"],
                            "billing_type": "token"
                        },
                        {
                            "name": "deepseek-tools-ocr",
                            "platform": "deepseek",
                            "input_modalities": ["image"],
                            "output_modalities": ["text"],
                            "billing_type": "token"
                        },
                        {
                            "name": "deepseek-v4-pro",
                            "platform": "deepseek",
                            "input_modalities": ["text"],
                            "output_modalities": ["text"],
                            "official_pricing": { "input_price": 9.0, "output_price": 27.0, "cache_read_price": 0.3 },
                            "reasoning": true,
                            "tool_call": true,
                            "billing_type": "token"
                        },
                        {
                            "name": "claude-haiku-5-5",
                            "platform": "anthropic",
                            "official_pricing": { "input_price": 0.0, "output_price": 0.0 },
                            "billing_type": "token"
                        }
                    ]
                },
                {
                    "id": 99,
                    "name": "仅限白名单专属组",
                    "platform": "openai",
                    "rate_multiplier": 0.5,
                    "is_exclusive": true,
                    "models": [
                        { "name": "gpt-6.4-astra", "platform": "openai", "billing_type": "token" }
                    ]
                }
            ]
        }));

        let available = vec![
            Sub2AvailableGroup {
                id: 12,
                name: "deepseek官key-新版".into(),
                description: "个人优惠".into(),
                platform: "deepseek".into(),
                rate_multiplier: 0.7,
                user_rate_multiplier: Some(0.30),
                subscription_type: "standard".into(),
                daily_limit_cny: None,
                weekly_limit_cny: None,
                monthly_limit_cny: None,
                is_exclusive: false,
                status: "active".into(),
            },
            Sub2AvailableGroup {
                id: 77,
                name: "全新上架分组".into(),
                description: "刚上架".into(),
                platform: "openai".into(),
                rate_multiplier: 0.25,
                user_rate_multiplier: None,
                subscription_type: "standard".into(),
                daily_limit_cny: None,
                weekly_limit_cny: None,
                monthly_limit_cny: None,
                is_exclusive: false,
                status: "active".into(),
            },
        ];

        let snap = build_pricing_from_plaza_and_meta(Some(&plaza), Some(&meta), Some(&available));
        assert_eq!(snap.source, "live");

        // Renamed group joined by group_id=12 inherits status-meta + available user_rate_multiplier override
        let ds_group = snap.groups.iter().find(|g| g.id == Some(12)).unwrap();
        assert!(ds_group.usable);
        assert_eq!(ds_group.user_rate_multiplier, Some(0.30));
        assert!((ds_group.ratio - 0.30).abs() < 1e-6);
        assert_eq!(ds_group.is_valley, Some(true));
        assert_eq!(ds_group.valley_rate_multiplier, Some(0.35));
        assert_eq!(ds_group.peak_rate_multiplier, Some(0.7));
        assert!(ds_group.peak_start.is_none());
        assert!(ds_group.peak_end.is_none());

        // Exclusive group absent from available is marked usable=false
        let excl = snap.groups.iter().find(|g| g.id == Some(99)).unwrap();
        assert!(!excl.usable);

        // Subscription group from status-meta (missing from plaza) is included with ratio=0.0
        let sub_group = snap.groups.iter().find(|g| g.id == Some(28)).unwrap();
        assert!(sub_group.is_subscription);
        assert!((sub_group.ratio - 0.0).abs() < 1e-6);
        assert_eq!(sub_group.effective_multiplier, None);
        assert_eq!(sub_group.billing_label, "套餐不限量");

        // Newly added group present only in available is included
        assert!(snap.groups.iter().any(|g| g.id == Some(77) && g.usable));

        // Delisted fallback group/model is NEVER resurrected
        assert!(!snap.groups.iter().any(|g| g.name == "MiniMax科研分组"));
        assert!(!snap.models.iter().any(|m| m.id == "MiniMax-M4"));

        // Modalities and categories preserved accurately
        let asr = snap
            .models
            .iter()
            .find(|m| m.id == "deepseek-tools-asr")
            .unwrap();
        assert_eq!(asr.model_category, "audio");
        assert!(!asr.is_chat_model);
        assert_eq!(asr.input_modalities, vec!["audio"]);

        let ocr = snap
            .models
            .iter()
            .find(|m| m.id == "deepseek-tools-ocr")
            .unwrap();
        assert_eq!(ocr.model_category, "tool");
        assert!(!ocr.is_chat_model);

        let pro = snap
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4-pro")
            .unwrap();
        assert_eq!(pro.model_category, "chat");
        assert!(pro.is_chat_model);
        assert_eq!(pro.input_modalities, vec!["text"]);
        assert_eq!(pro.output_modalities, vec!["text"]);

        // Explicit live 0.0 price is NOT overwritten by fallback price (fallback has 0.1 / 0.5)
        let free_haiku = snap
            .models
            .iter()
            .find(|m| m.id == "claude-haiku-5-5")
            .unwrap();
        assert!((free_haiku.input_price_cny - 0.0).abs() < 1e-6);
        assert!((free_haiku.output_price_cny - 0.0).abs() < 1e-6);
    }

    #[test]
    fn build_pricing_public_meta_normalizes_model_billing_and_never_resurrects_delisted() {
        let meta = parse_status_meta(&json!({
            "peak_valley_state": {
                "is_valley": true,
                "is_peak": false,
                "current_ratio": 0.35,
                "peak_ratio": 0.7,
                "valley_ratio": 0.35
            },
            "groups_meta": [
                {
                    "group_id": 12,
                    "name": "deepseek官key",
                    "platform": "deepseek",
                    "rate_multiplier": 0.7,
                    "effective_multiplier": 0.35,
                    "billing_type": "peak_valley",
                    "billing_label": "0.35x 低谷",
                    "ratio_label": "0.35x 低谷",
                    "is_valley": true,
                    "is_peak": false,
                    "configured_models": ["deepseek-v5-new"]
                },
                {
                    "group_id": 28,
                    "name": "deepseek不限量卡专属",
                    "platform": "deepseek",
                    "rate_multiplier": 1,
                    "is_subscription": true,
                    "billing_type": "subscription",
                    "billing_label": "套餐不限量",
                    "ratio_label": "套餐专属",
                    "configured_models": ["deepseek-v5-new"]
                }
            ]
        }));
        let snap = build_pricing_from_plaza_and_meta(None, Some(&meta), None);
        assert_eq!(snap.source, "public_meta");
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.models.len(), 1);

        let pv = snap.groups.iter().find(|g| g.id == Some(12)).unwrap();
        assert!((pv.ratio - 0.35).abs() < 1e-6);
        assert!(pv.peak_start.is_none());
        assert!(pv.peak_end.is_none());
        assert_eq!(pv.peak_rate_multiplier, Some(0.7));
        assert_eq!(pv.valley_rate_multiplier, Some(0.35));

        let sub = snap.groups.iter().find(|g| g.id == Some(28)).unwrap();
        assert!(sub.is_subscription);
        assert!((sub.ratio - 0.0).abs() < 1e-6);

        let model = &snap.models[0];
        assert_eq!(model.id, "deepseek-v5-new");
        assert_eq!(model.billing_type, "token");
        assert_eq!(model.model_category, "chat");
        assert!(model.is_chat_model);
    }

    #[test]
    fn parse_sub2_key_item_falls_back_to_group_ids_and_status_meta_group_name() {
        let mut gmap = HashMap::new();
        gmap.insert(28, "deepseek不限量卡专属".to_string());
        let raw = json!({
            "id": 301,
            "name": "sub-key",
            "key_prefix": "sk-sub123",
            "group_ids": [28],
            "status": "active",
            "quota": 0
        });
        let tok = parse_sub2_key_item(&raw, &gmap);
        assert_eq!(tok.group_id, Some(28));
        assert_eq!(tok.group_ids, vec![28]);
        assert_eq!(tok.group, "deepseek不限量卡专属");
    }

    #[test]
    fn select_key_ids_by_token_name_prefers_exact_then_substring_matches() {
        let mk_tok = |id: i64, name: &str| ZhudongToken {
            id,
            name: name.into(),
            key: String::new(),
            key_prefix: "sk-".into(),
            masked_key: "sk-****".into(),
            has_plaintext: false,
            status: 1,
            status_text: "active".into(),
            remain_quota: 0,
            used_quota: 0,
            quota_cny: 0.0,
            remain_cny: 0.0,
            used_cny: 0.0,
            unlimited_quota: true,
            group_id: None,
            group_ids: Vec::new(),
            group: "default".into(),
            expired_time: -1,
            expires_at: None,
            created_time: 0,
            accessed_time: 0,
            model_limits_enabled: false,
            model_limits: String::new(),
            model_limits_list: Vec::new(),
            concurrency_limit: None,
            rate_limit_5h: None,
            rate_limit_1d: None,
            rate_limit_7d: None,
            needs_rotation: false,
            has_sealed_secret: false,
        };
        let keys = vec![
            mk_tok(1, "WorkBuddy"),
            mk_tok(2, "WorkBuddy-Pro"),
            mk_tok(3, "Codex-Main"),
        ];
        assert_eq!(select_key_ids_by_token_name(&keys, "workbuddy"), vec![1]);
        assert_eq!(select_key_ids_by_token_name(&keys, "buddy"), vec![1, 2]);
        assert!(select_key_ids_by_token_name(&keys, "missing").is_empty());
    }

    #[test]
    fn sanitize_upstream_text_redacts_jwt_and_sanitize_payment_url_enforces_https() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3OCJ9.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let scrubbed = sanitize_upstream_text(&format!("upstream rejected token {jwt}"), &[]);
        assert!(!scrubbed.contains(jwt));
        assert!(scrubbed.contains("[REDACTED_JWT]"));

        assert_eq!(
            sanitize_payment_url(Some("https://pay.zdai.xyz/order/123".to_string())).as_deref(),
            Some("https://pay.zdai.xyz/order/123")
        );
        for bad in [
            "http://pay.zdai.xyz/order/123",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://user:pass@pay.zdai.xyz/order/123",
            "https://pay.zdai.xyz/order\n123",
            "   ",
        ] {
            assert_eq!(
                sanitize_payment_url(Some(bad.to_string())),
                None,
                "must reject unsafe payment url: {bad:?}"
            );
        }
    }
}
