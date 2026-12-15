//! 诛冬API（new-api 后端）HTTP 客户端。
//!
//! - 复用上游 `crate::proxy::http_client::no_redirect_for_url`（禁止跨主机重定向泄密与协议降级，同时遵守全局代理规则）
//! - 通过 `reqwest::header::{COOKIE, SET_COOKIE}` 手动维护会话 Cookie，零新增 Crate 依赖
//! - 严禁在日志中输出明文 `apiKey`、`accessToken` 或 `Cookie`

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use futures::StreamExt;
use regex::Regex;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CACHE_CONTROL,
    CONTENT_ENCODING, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, SET_COOKIE,
};
use serde_json::{json, Value};

use super::types::{
    fallback_groups, fallback_models, fallback_pricing_snapshot, infer_vendor,
    is_known_zhudong_host, is_legacy_zhudong_host, is_masked_api_key, mask_secret,
    normalize_api_key, quota_to_cny, ZhudongCreateTokenInput, ZhudongGroupInfo, ZhudongKeyBilling,
    ZhudongLogItem, ZhudongLogsPage, ZhudongLogsQuery, ZhudongLogsSummary, ZhudongModelInfo,
    ZhudongPricingSnapshot, ZhudongSiteStatus, ZhudongToken, ZhudongTokenListResponse,
    ZhudongTopupResult, ZhudongUserProfile, DEFAULT_QQ_GROUP, DEFAULT_QUOTA_PER_UNIT,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const NEW_API_USER_HEADER: &str = "New-Api-User";
const AUTH_SESSION_HEADER: &str = "X-Auth-Session";
/// 单次 HTTP 响应体最大原始字节数（16 MiB）
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
/// 单次 HTTP 响应解压后的最大字节数（32 MiB，防压缩炸弹 OOM）
const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
/// 保存在 OS 凭据管理器中的会话 Cookie 上限（避开 Windows Credential Manager 2560B 限制）
pub const MAX_STORED_COOKIE_BYTES: usize = 2400;

/// 站内控制面鉴权上下文（仅内存短生命周期使用）
#[derive(Clone)]
pub enum ZhudongAuth {
    WebSession {
        cookie: String,
        /// 新版 new-api 经 `POST /api/user/auth/refresh` 签发的短期 Bearer JWT
        access_token: Option<String>,
        user_id: Option<i64>,
    },
    AccessToken {
        token: String,
        user_id: Option<i64>,
    },
}

/// 响应头解析出的 `Set-Cookie` 增量列表：`Some(val)` 表示设置/更新，`None` 表示删除。
pub type CookieDeltas = Vec<(String, Option<String>)>;

/// `POST /api/user/auth/refresh` 成功换取的会话包
#[derive(Clone)]
pub struct WebAuthRefreshBundle {
    pub access_token: Option<String>,
    pub access_expires_at: Option<i64>,
    pub session_sid: Option<String>,
    pub refreshed_cookie: Option<String>,
    pub cookie_deltas: CookieDeltas,
    pub user: Option<ZhudongUserProfile>,
}

impl std::fmt::Debug for WebAuthRefreshBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebAuthRefreshBundle")
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("access_expires_at", &self.access_expires_at)
            .field("has_session_sid", &self.session_sid.is_some())
            .field(
                "refreshed_cookie",
                &self.refreshed_cookie.as_ref().map(|_| "[REDACTED]"),
            )
            .field("cookie_deltas_count", &self.cookie_deltas.len())
            .field("user_id", &self.user.as_ref().map(|u| u.id))
            .finish()
    }
}

/// `POST /api/user/auth/refresh` 响应语义分类
#[derive(Debug)]
pub enum WebAuthRefreshResult {
    Refreshed(Box<WebAuthRefreshBundle>),
    /// 409 `AUTH_REFRESH_RACE`：并发刷新竞争，应短退避重试
    Race,
    /// 409 `AUTH_SESSION_MISMATCH`：会话 SID 不匹配，去掉 `X-Auth-Session` 重试一次
    SessionMismatch,
    /// 401 或拒绝：Refresh Cookie 无效或已过期
    Unauthorized,
    /// 404/405：旧版纯 Cookie 服务端无此接口，应回退纯 Cookie 调用 `/api/user/self`
    Unsupported,
    /// 网络/5xx/429 瞬时故障
    TransientError(String),
}

impl std::fmt::Debug for ZhudongAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZhudongAuth::WebSession {
                access_token,
                user_id,
                ..
            } => f
                .debug_struct("WebSession")
                .field("cookie", &"[REDACTED]")
                .field("access_token", &access_token.as_ref().map(|_| "[REDACTED]"))
                .field("user_id", user_id)
                .finish(),
            ZhudongAuth::AccessToken { user_id, .. } => f
                .debug_struct("AccessToken")
                .field("token", &"[REDACTED]")
                .field("user_id", user_id)
                .finish(),
        }
    }
}

impl ZhudongAuth {
    pub fn is_web_session(&self) -> bool {
        matches!(self, ZhudongAuth::WebSession { .. })
    }

    pub fn web_access_token(&self) -> Option<&str> {
        match self {
            ZhudongAuth::WebSession { access_token, .. } => access_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            ZhudongAuth::AccessToken { .. } => None,
        }
    }

    fn apply_headers(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, String> {
        let mut req = builder
            .header(ACCEPT, "application/json")
            .header(ACCEPT_ENCODING, "identity");
        match self {
            ZhudongAuth::WebSession {
                cookie,
                access_token,
                user_id,
            } => {
                let trimmed_cookie = cookie.trim();
                if !trimmed_cookie.is_empty() {
                    let val = HeaderValue::from_str(trimmed_cookie)
                        .map_err(|_| "会话 Cookie 包含非法请求头字符".to_string())?;
                    req = req.header(COOKIE, val);
                }
                if let Some(token) = access_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let bearer = format!("Bearer {token}");
                    let val = HeaderValue::from_str(&bearer)
                        .map_err(|_| "网页会话 Access Token 包含非法请求头字符".to_string())?;
                    req = req.header(AUTHORIZATION, val);
                } else if let Some(uid) = user_id.filter(|&id| id > 0) {
                    // 旧版纯 Cookie 服务端沿用 New-Api-User；新版 Bearer JWT 与官网前端保持一致不附带额外头
                    req = req.header(NEW_API_USER_HEADER, uid.to_string());
                }
            }
            ZhudongAuth::AccessToken { token, user_id } => {
                let bearer = format!("Bearer {}", token.trim());
                let val = HeaderValue::from_str(&bearer)
                    .map_err(|_| "Access Token 包含非法请求头字符".to_string())?;
                req = req.header(AUTHORIZATION, val);
                if let Some(uid) = user_id.filter(|&id| id > 0) {
                    req = req.header(NEW_API_USER_HEADER, uid.to_string());
                }
            }
        }
        Ok(req)
    }

    #[cfg(test)]
    fn current_cookie(&self) -> Option<&str> {
        match self {
            ZhudongAuth::WebSession { cookie, .. } => Some(cookie.as_str()),
            ZhudongAuth::AccessToken { .. } => None,
        }
    }

    fn active_secrets(&self) -> Vec<&str> {
        match self {
            ZhudongAuth::WebSession {
                cookie,
                access_token,
                ..
            } => {
                let mut secrets = Vec::new();
                push_cookie_secrets(cookie, &mut secrets);
                if let Some(token) = access_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    secrets.push(token);
                }
                secrets
            }
            ZhudongAuth::AccessToken { token, .. } => {
                let trimmed = token.trim();
                if trimmed.is_empty() {
                    Vec::new()
                } else {
                    vec![trimmed]
                }
            }
        }
    }
}

/// 将完整 Cookie 串及其中的各个独立 Cookie 值（长度 >= 8）收集进待脱敏列表。
fn push_cookie_secrets<'a>(cookie: &'a str, secrets: &mut Vec<&'a str>) {
    let trimmed = cookie.trim();
    if !trimmed.is_empty() {
        secrets.push(trimmed);
        for part in trimmed.split(';') {
            if let Some((_, val)) = part.trim().split_once('=') {
                let v = val.trim();
                if v.len() >= 8 {
                    secrets.push(v);
                }
            }
        }
    }
}

/// 判断站内接口错误是否属于 401 鉴权失效（可用于触发网页会话单飞刷新与自动重试一次）
pub fn is_unauthorized_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("http 401")
        || lower.contains("auth_unauthorized")
        || lower.contains("unauthorized")
        || lower.contains("invalid access token")
        || err.contains("登录凭据无效或已过期")
}

fn is_valid_cookie_pair(key: &str, val: &str) -> bool {
    if key.is_empty()
        || val.is_empty()
        || !key.is_ascii()
        || !val.is_ascii()
        || key
            .bytes()
            .any(|b| !(0x21..0x7f).contains(&b) || b == b';' || b == b'=')
        || val.bytes().any(|b| !(0x20..0x7f).contains(&b) || b == b';')
    {
        return false;
    }
    HeaderValue::from_str(&format!("{key}={val}")).is_ok()
}

/// 将 `name=val; name2=val2` 解析为有序映射（自动过滤含非法请求头字符的非 ASCII 条目）
pub fn parse_cookie_header(header: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if is_valid_cookie_pair(key, val) {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

/// 将有序 Cookie 映射序列化为 `Cookie` 请求头值
pub fn serialize_cookie_map(map: &BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 从响应头提取所有合法的 `Set-Cookie` 增量：`Some(val)` 表示设置/更新，`None` 表示删除。
pub fn extract_set_cookie_deltas(headers: &HeaderMap) -> CookieDeltas {
    let mut deltas = Vec::new();
    for raw in headers.get_all(SET_COOKIE) {
        let Ok(text) = raw.to_str() else { continue };
        let Some(first_pair) = text.split(';').next() else {
            continue;
        };
        let Some((k, v)) = first_pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() {
            continue;
        }
        if val.is_empty() || val.eq_ignore_ascii_case("deleted") {
            deltas.push((key.to_string(), None));
        } else if is_valid_cookie_pair(key, val) {
            deltas.push((key.to_string(), Some(val.to_string())));
        }
    }
    deltas
}

/// 将 `Set-Cookie` 增量应用到已有 Cookie 字符串；若发生变更且结果非空则返回裁剪后的 `Some(new_cookie)`。
///
/// 当 `allow_refresh_rotation == false` 时，严格忽略所有针对 `new_api_refresh` 的修改或删除，
/// 防止普通业务接口的并发响应覆盖已轮换的一次性刷新令牌。
pub fn apply_cookie_deltas(
    existing: &str,
    deltas: &[(String, Option<String>)],
    allow_refresh_rotation: bool,
) -> Option<String> {
    if deltas.is_empty() {
        return None;
    }
    let mut map = parse_cookie_header(existing);
    let mut changed = false;
    for (key, maybe_val) in deltas {
        let is_refresh = key.eq_ignore_ascii_case("new_api_refresh");
        if !allow_refresh_rotation && is_refresh {
            continue;
        }
        match maybe_val {
            None => {
                if is_refresh {
                    let to_remove: Vec<String> = map
                        .keys()
                        .filter(|k| k.eq_ignore_ascii_case("new_api_refresh"))
                        .cloned()
                        .collect();
                    for k in to_remove {
                        if map.remove(&k).is_some() {
                            changed = true;
                        }
                    }
                } else if map.remove(key).is_some() {
                    changed = true;
                }
            }
            Some(val) => {
                if !is_valid_cookie_pair(key, val) {
                    continue;
                }
                if is_refresh {
                    let stale_keys: Vec<String> = map
                        .keys()
                        .filter(|k| {
                            k.eq_ignore_ascii_case("new_api_refresh") && k.as_str() != key.as_str()
                        })
                        .cloned()
                        .collect();
                    for k in stale_keys {
                        if map.remove(&k).is_some() {
                            changed = true;
                        }
                    }
                }
                if map.get(key).map(String::as_str) != Some(val.as_str()) {
                    map.insert(key.clone(), val.clone());
                    changed = true;
                }
            }
        }
    }
    if changed && !map.is_empty() {
        let pairs: Vec<(String, String)> = map.into_iter().collect();
        let compacted = compact_cookie_header(&pairs, MAX_STORED_COOKIE_BYTES);
        if compacted.is_empty() {
            None
        } else {
            Some(compacted)
        }
    } else {
        None
    }
}

/// 合并响应头中的所有 `Set-Cookie` 到已有 Cookie 字符串；若发生变更则返回经 2400B 裁剪后的 `Some(new_cookie)`
pub fn merge_set_cookies(existing: &str, headers: &HeaderMap) -> Option<String> {
    let deltas = extract_set_cookie_deltas(headers);
    apply_cookie_deltas(existing, &deltas, true)
}

fn extract_deltas_for_auth(auth: &ZhudongAuth, headers: &HeaderMap) -> CookieDeltas {
    if auth.is_web_session() {
        extract_set_cookie_deltas(headers)
    } else {
        Vec::new()
    }
}

/// Cookie 压缩保留优先级分层（数值越小优先级越高）：
/// - Tier 0: 核心一次性刷新/会话凭据 `new_api_refresh`、`session`
/// - Tier 1: `cf_clearance`、`new_api_has_session`
/// - Tier 2: 其余认证/会话/Cloudflare/站点相关 Cookie
/// - Tier 3: 其余普通 Cookie
fn cookie_priority_tier(name: &str) -> u8 {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "new_api_refresh" | "session" => 0,
        "cf_clearance" | "new_api_has_session" => 1,
        _ if lower.contains("session")
            || lower.contains("refresh")
            || lower.contains("token")
            || lower.contains("auth")
            || lower.contains("user")
            || lower.contains("cf_")
            || lower.contains("new_api")
            || lower.contains("zhudong") =>
        {
            2
        }
        _ => 3,
    }
}

/// 裁剪过长的浏览器 Cookie 串（防止 Windows 凭据管理器超 2560 字节），严格按优先级分层装填，
/// 确保 `new_api_refresh` / `session` 绝不被超大 `cf_clearance` / `__cf_bm` / `auth_*` 挤出，
/// 同时过滤任何无法通过 `HeaderValue::from_str` 的非 ASCII / 控制字符条目。
pub fn compact_cookie_header(cookies: &[(String, String)], max_bytes: usize) -> String {
    let mut map = BTreeMap::new();
    for (k, v) in cookies {
        let key = k.trim();
        let val = v.trim();
        if is_valid_cookie_pair(key, val) {
            map.insert(key.to_string(), val.to_string());
        }
    }
    let full = serialize_cookie_map(&map);
    if full.len() <= max_bytes {
        return full;
    }

    let mut result = BTreeMap::new();
    let mut current_len = 0usize;
    for tier in 0u8..=3u8 {
        for (k, v) in &map {
            if cookie_priority_tier(k) != tier {
                continue;
            }
            let piece_len = k.len() + 1 + v.len() + if current_len == 0 { 0 } else { 2 };
            if current_len + piece_len <= max_bytes {
                result.insert(k.clone(), v.clone());
                current_len += piece_len;
            }
        }
    }
    serialize_cookie_map(&result)
}

/// 将 Cookie 请求头字符串过滤非法字符并裁剪至 `max_bytes` 以内
pub fn compact_cookie_str(header: &str, max_bytes: usize) -> String {
    let pairs: Vec<(String, String)> = parse_cookie_header(header).into_iter().collect();
    compact_cookie_header(&pairs, max_bytes)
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

/// 解压响应字节并转为 UTF-8 文本（支持空体短路与 gzip / deflate(zlib+raw) / br / zstd，严格限制解压体积）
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

/// 读取响应体并兼容上游可能强制返回的 gzip / deflate / br / zstd 压缩（严格限制原始体与解压体积）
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
/// 2. 兜底抹除 `sk-...`、`Bearer <token>` 与 `session=<val>` 形态的凭据回显。
pub(crate) fn sanitize_upstream_text(raw: &str, active_secrets: &[&str]) -> String {
    static RE_SK_KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?-u:\b)sk-[A-Za-z0-9_-]{8,}").expect("valid sk- redaction regex")
    });
    static RE_BEARER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?-u:\b)Bearer\s+[^\s"',;()\[\]{}<>]+"#)
            .expect("valid Bearer redaction regex")
    });
    static RE_SESSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?-u:\b)(?:session|new_api_refresh)\s*=\s*[^\s"',;()\[\]{}<>]+"#)
            .expect("valid session redaction regex")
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
    let after_session = RE_SESSION.replace_all(&after_bearer, "session=[REDACTED]");
    RE_SK_KEY
        .replace_all(&after_session, "[REDACTED]")
        .into_owned()
}

fn describe_non_json_http_status(status: u16) -> &'static str {
    match status {
        300..=399 => "请求被站点重定向（可能登录态失效或站点地址已变更）",
        401 => "登录凭据无效或已过期，请重新登录",
        403 => "无权访问该接口或触发站点安全校验",
        404 => "接口不存在，请检查站点地址是否正确",
        429 => "请求过于频繁，请稍后重试",
        500..=599 => "服务端暂时不可用，请稍后重试",
        _ => "服务端返回错误响应",
    }
}

fn parse_json_body(
    status: u16,
    body: &str,
    endpoint: &str,
    active_secrets: &[&str],
) -> Result<Value, String> {
    serde_json::from_str::<Value>(body).map_err(|e| {
        if !(200..300).contains(&status) {
            let reason = describe_non_json_http_status(status);
            return format!("{endpoint} 请求失败 (HTTP {status}): {reason}");
        }
        let prefix: String = body.chars().take(2048).collect();
        let sanitized = sanitize_upstream_text(&prefix, active_secrets);
        let snippet: String = sanitized.chars().take(160).collect();
        let safe_err = sanitize_upstream_text(&e.to_string(), active_secrets);
        format!(
            "接口 {endpoint} 返回非 JSON 响应 (HTTP {status}): {safe_err}{}",
            if snippet.is_empty() {
                String::new()
            } else {
                format!(" — {snippet}")
            }
        )
    })
}

fn attach_self_access_token_hint(auth: &ZhudongAuth, status: u16, err: String) -> String {
    if matches!(auth, ZhudongAuth::AccessToken { user_id: None, .. })
        && (status == 401 || err.contains("New-Api-User") || err.contains("用户"))
    {
        format!("{err}（使用 Access Token 登录时通常需要同时填写用户 ID）")
    } else {
        err
    }
}

fn parse_redeem_response_with_deltas(
    status: u16,
    headers: &HeaderMap,
    body: &str,
    auth: &ZhudongAuth,
    key: &str,
    quota_per_unit: i64,
) -> Result<(ZhudongTopupResult, CookieDeltas), String> {
    let mut active_secrets = auth.active_secrets();
    active_secrets.push(key);
    let json = parse_json_body(status, body, "/api/user/topup", &active_secrets)?;
    let success = json
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or((200..300).contains(&status));
    let cookie_deltas = if (200..300).contains(&status) && success {
        extract_deltas_for_auth(auth, headers)
    } else {
        Vec::new()
    };
    let message = json
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| sanitize_upstream_text(raw, &active_secrets))
        .unwrap_or_else(|| {
            if success {
                "兑换成功".to_string()
            } else {
                format!("兑换失败 (HTTP {status})")
            }
        });
    let quota_added = extract_quota_value(json.get("data"), &["quota", "amount"]);
    Ok((
        ZhudongTopupResult {
            success,
            quota_added,
            amount_cny: quota_to_cny(quota_added, quota_per_unit),
            message,
        },
        cookie_deltas,
    ))
}

#[cfg(test)]
fn parse_redeem_response(
    status: u16,
    headers: &HeaderMap,
    body: &str,
    auth: &ZhudongAuth,
    key: &str,
    quota_per_unit: i64,
) -> Result<(ZhudongTopupResult, Option<String>), String> {
    let (res, deltas) =
        parse_redeem_response_with_deltas(status, headers, body, auth, key, quota_per_unit)?;
    let refreshed_cookie = auth
        .current_cookie()
        .and_then(|c| apply_cookie_deltas(c, &deltas, false));
    Ok((res, refreshed_cookie))
}

fn check_new_api_envelope(
    status: u16,
    json: &Value,
    endpoint: &str,
    active_secrets: &[&str],
) -> Result<(), String> {
    if let Some(false) = json.get("success").and_then(Value::as_bool) {
        let msg = json
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| sanitize_upstream_text(raw, active_secrets))
            .unwrap_or_else(|| "服务端拒绝请求".to_string());
        return Err(format!("{msg} (HTTP {status})"));
    }
    if !(200..300).contains(&status) {
        let msg = json
            .get("message")
            .or_else(|| json.pointer("/error/message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| sanitize_upstream_text(raw, active_secrets))
            .unwrap_or_else(|| "请求失败".to_string());
        return Err(format!("{endpoint} 请求失败 (HTTP {status}): {msg}"));
    }
    Ok(())
}

fn str_field(obj: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    String::new()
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

/// 统一规范化 1-based 分页页码（与 QuantumNous/new-api 与前端 UsageCenterView 对齐）
pub(crate) fn normalize_page_number(page: Option<u32>) -> u32 {
    page.unwrap_or(1).max(1)
}

/// 从接口 `data` 字段提取配额数值（兼容 i64 / f64 / 数字字符串与嵌套字段）
pub(crate) fn extract_quota_value(data: Option<&Value>, keys: &[&str]) -> i64 {
    let Some(d) = data else {
        return 0;
    };
    if let Some(n) = coerce_i64(d) {
        return n;
    }
    for key in keys {
        if let Some(n) = d.get(key).and_then(coerce_i64) {
            return n;
        }
    }
    0
}

fn i64_field(obj: &Value, keys: &[&str]) -> i64 {
    for key in keys {
        if let Some(n) = obj.get(key).and_then(coerce_i64) {
            return n;
        }
    }
    0
}

fn coerce_f64(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
        return Some(n);
    }
    if let Some(n) = v.as_i64() {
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

fn bool_field(obj: &Value, keys: &[&str]) -> bool {
    for key in keys {
        if let Some(v) = obj.get(key) {
            if let Some(b) = v.as_bool() {
                return b;
            }
            if let Some(n) = v.as_i64() {
                return n != 0;
            }
        }
    }
    false
}

fn parse_user_profile(data: &Value, quota_per_unit: i64) -> Result<ZhudongUserProfile, String> {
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
    Ok(ZhudongUserProfile {
        id,
        username,
        display_name,
        email: str_field(data, &["email"]),
        group: {
            let g = str_field(data, &["group"]);
            if g.is_empty() {
                "default".to_string()
            } else {
                g
            }
        },
        quota,
        used_quota,
        quota_cny: quota_to_cny(quota, quota_per_unit),
        used_quota_cny: quota_to_cny(used_quota, quota_per_unit),
        request_count: i64_field(data, &["request_count", "requestCount"]),
        aff_code: str_field(data, &["aff_code", "affCode"]),
        status: i32::try_from(i64_field(data, &["status"])).unwrap_or(0),
    })
}

fn parse_token_item(item: &Value, quota_per_unit: i64) -> ZhudongToken {
    let raw_key = str_field(item, &["key"]);
    let key = normalize_api_key(&raw_key);
    let remain_quota = i64_field(item, &["remain_quota", "remainQuota"]);
    let used_quota = i64_field(item, &["used_quota", "usedQuota"]);
    let group = {
        let g = str_field(item, &["group"]);
        if g.is_empty() {
            "default".to_string()
        } else {
            g
        }
    };
    ZhudongToken {
        id: i64_field(item, &["id"]),
        name: str_field(item, &["name"]),
        masked_key: mask_secret(&key),
        key,
        status: i32::try_from(i64_field(item, &["status"])).unwrap_or(0),
        remain_quota,
        used_quota,
        remain_cny: quota_to_cny(remain_quota, quota_per_unit),
        used_cny: quota_to_cny(used_quota, quota_per_unit),
        unlimited_quota: bool_field(item, &["unlimited_quota", "unlimitedQuota"]),
        group,
        expired_time: i64_field(item, &["expired_time", "expiredTime"]),
        created_time: i64_field(item, &["created_time", "createdTime"]),
        accessed_time: i64_field(item, &["accessed_time", "accessedTime"]),
        model_limits_enabled: bool_field(item, &["model_limits_enabled", "modelLimitsEnabled"]),
        model_limits: str_field(item, &["model_limits", "modelLimits"]),
    }
}

fn parse_log_other(raw: Option<&Value>) -> Option<Value> {
    let val = raw?;
    if val.is_object() {
        return Some(val.clone());
    }
    let s = val.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    serde_json::from_str::<Value>(s)
        .ok()
        .filter(|parsed| parsed.is_object())
}

/// 从 `new-api` 单条日志（含 `other` 扩展 JSON）计算单次调用的缓存明细与命中率（0.0–1.0）。
///
/// 口径与 `QuantumNous/new-api` `service/tiered_settle.go` 完全对齐：
/// - 优先使用 `other.billing_tokens.len`（阶梯计费下后端已精确归一化的总输入长度）；
/// - 否则：Claude 原生语义（`other.claude == true`、`cr > p`、`cr + cc > p` 或 `/messages` 且有缓存写入）
///   下 `prompt_tokens` 仅含未命中输入，`total_input = p + cr + cc`；
/// - OpenAI / DeepSeek / Gemini / Codex 等语义下 `prompt_tokens` 已包含缓存读写，`total_input = p`。
fn compute_log_cache_metrics(
    log_type: i32,
    prompt_tokens: i64,
    other: Option<&Value>,
) -> (i64, i64, i64, Option<f64>) {
    // 仅消费（2）与错误（5）属于 API 调用日志；充值/管理/系统/退款/登录不计算缓存率
    if !matches!(log_type, 2 | 5) {
        return (0, 0, 0, None);
    }

    let p = prompt_tokens.max(0);
    let cr_raw = other
        .map(|o| i64_field(o, &["cache_tokens", "cacheTokens"]).max(0))
        .unwrap_or(0);
    let cc_5m = other
        .map(|o| i64_field(o, &["cache_creation_tokens_5m", "cacheCreationTokens5m"]).max(0))
        .unwrap_or(0);
    let cc_1h = other
        .map(|o| i64_field(o, &["cache_creation_tokens_1h", "cacheCreationTokens1h"]).max(0))
        .unwrap_or(0);
    let cc_raw = other
        .map(|o| i64_field(o, &["cache_creation_tokens", "cacheCreationTokens"]).max(0))
        .unwrap_or(0);
    let cc = if cc_5m > 0 || cc_1h > 0 {
        cc_5m.saturating_add(cc_1h).max(cc_raw)
    } else {
        cc_raw
    };

    let is_image_only = other
        .map(|o| {
            (bool_field(o, &["image"]) || i64_field(o, &["image_count", "imageCount"]) > 0)
                && cr_raw == 0
                && cc == 0
        })
        .unwrap_or(false);
    if is_image_only {
        return (0, 0, 0, None);
    }

    // 1) 优先使用 new-api tiered_expr 写入的精确总输入长度 billing_tokens.len
    if let Some(bt) = other
        .and_then(|o| o.get("billing_tokens"))
        .filter(|v| v.is_object())
    {
        let bt_len_f = f64_field(bt, &["len"]);
        if bt_len_f > 0.0 && bt_len_f.is_finite() {
            let bt_len = bt_len_f.round().max(0.0) as i64;
            let bt_cr = (f64_field(bt, &["cr"]).max(0.0) + f64_field(bt, &["img_cr"]).max(0.0))
                .round()
                .max(0.0) as i64;
            let bt_cc = (f64_field(bt, &["cc"]).max(0.0)
                + f64_field(bt, &["cc1h"]).max(0.0)
                + f64_field(bt, &["cc12h"]).max(0.0))
            .round()
            .max(0.0) as i64;
            let effective_cr = if cr_raw > 0 { cr_raw } else { bt_cr };
            let effective_cc = if cc > 0 { cc } else { bt_cc };
            let total_input = bt_len.max(effective_cr);
            if total_input > 0 {
                let cached_input = effective_cr.min(total_input);
                let rate = (cached_input as f64 / total_input as f64).clamp(0.0, 1.0);
                return (cached_input, effective_cc, total_input, Some(rate));
            }
        }
    }

    // 2) 标准计费模式：按 Anthropic (exclusive) vs OpenAI (inclusive) 语义区分
    let is_claude = other.map(|o| bool_field(o, &["claude"])).unwrap_or(false);
    let req_path = other
        .map(|o| str_field(o, &["request_path", "requestPath"]))
        .unwrap_or_default();

    let (total_input, cached_input) = if is_claude
        || cr_raw > p
        || cr_raw.saturating_add(cc) > p
        || (cc > 0 && req_path.contains("/messages"))
    {
        (p.saturating_add(cr_raw).saturating_add(cc), cr_raw)
    } else {
        (p, cr_raw.min(p))
    };

    if total_input <= 0 {
        return (0, cc, 0, None);
    }

    let rate = (cached_input as f64 / total_input as f64).clamp(0.0, 1.0);
    (cached_input, cc, total_input, Some(rate))
}

fn parse_log_item(item: &Value, quota_per_unit: i64) -> ZhudongLogItem {
    let quota = i64_field(item, &["quota"]);
    let log_type = i32::try_from(i64_field(item, &["type", "log_type", "logType"])).unwrap_or(0);
    let prompt_tokens = i64_field(item, &["prompt_tokens", "promptTokens"]);
    let other = parse_log_other(item.get("other"));
    let (cache_read_tokens, cache_creation_tokens, total_input_tokens, cache_hit_rate) =
        compute_log_cache_metrics(log_type, prompt_tokens, other.as_ref());
    let group = {
        let g = str_field(item, &["group"]);
        if g.is_empty() {
            other
                .as_ref()
                .map(|o| str_field(o, &["group"]))
                .unwrap_or_default()
        } else {
            g
        }
    };
    ZhudongLogItem {
        id: i64_field(item, &["id"]),
        created_at: i64_field(item, &["created_at", "createdAt"]),
        log_type,
        model_name: str_field(item, &["model_name", "modelName"]),
        token_name: str_field(item, &["token_name", "tokenName"]),
        group,
        prompt_tokens,
        completion_tokens: i64_field(item, &["completion_tokens", "completionTokens"]),
        quota,
        cost_cny: quota_to_cny(quota, quota_per_unit),
        use_time: i64_field(item, &["use_time", "useTime"]),
        is_stream: bool_field(item, &["is_stream", "isStream"]),
        content: str_field(item, &["content"]),
        cache_read_tokens,
        cache_creation_tokens,
        total_input_tokens,
        cache_hit_rate,
    }
}

/// 校验站点返回的外链字段（`top_up_link` / `server_address`）：
/// - 保留空字符串、同源相对路径（如 `/console/topup`）、与 `base_url` 同主机的合法 `https://` 地址；
/// - 当站点后端仍返回已迁移旧域名（如 `https://zzz.wbzai.cn/wallet`）且当前站点为已知诛冬主机时，自动改写至现役主机。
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

/// 当系统代理不可达、拒连或拦截 `zdai.xyz`（且未在设置中配置显式代理）时，
/// 记住在当前全局代理代际内优先直连，避免后续每次请求重复等待坏代理超时。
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
    /// 只读/幂等接口：建连失败、超时或请求中断均可切换链路重试
    Idempotent,
    /// 有副作用的写接口（创建/删除令牌、兑换码核销）：仅在未成功建立连接（`is_connect()`）时重试，避免重复提交
    ConnectOnly,
}

fn should_retry_transport(err: &reqwest::Error, policy: RetryPolicy) -> bool {
    match policy {
        RetryPolicy::Idempotent => err.is_connect() || err.is_timeout() || err.is_request(),
        RetryPolicy::ConnectOnly => err.is_connect(),
    }
}

#[derive(Debug)]
enum ZhudongSendError {
    Build(String),
    Transport(reqwest::Error),
}

/// 将 reqwest 网络传输错误展开为中文排查提示 + 脱敏底层原因链（替代无信息的 `error sending request for url`）。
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
        format!("{action}: {hint}")
    } else {
        format!("{action}: {hint} ({detail})")
    }
}

async fn send_with_resilient_client_inner<F>(
    url: &str,
    allow_fallback: bool,
    policy: RetryPolicy,
    build: F,
) -> Result<(reqwest::Response, reqwest::Client), ZhudongSendError>
where
    F: Fn(&reqwest::Client) -> Result<reqwest::RequestBuilder, String>,
{
    let primary_is_direct = allow_fallback && is_direct_preferred_for_current_gen();
    let primary_client = if primary_is_direct {
        crate::proxy::http_client::direct_no_redirect().map_err(ZhudongSendError::Build)?
    } else if allow_fallback {
        // 测试或远端非回环 URL 统一走跟随系统代理的 no_redirect 槽位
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
        // 回退 1：绕过失效/残留/拦截 `zdai.xyz` 的系统代理，尝试直连（限制 10s 超时避免离线场景长阻塞）
        if let Ok(direct_client) = crate::proxy::http_client::direct_no_redirect() {
            if let Ok(direct_req) = build(&direct_client) {
                if let Ok(resp) = direct_req.timeout(Duration::from_secs(10)).send().await {
                    mark_direct_preferred_for_current_gen();
                    log::info!("[ZhudongClient] 系统代理请求失败，已自动切换直连并恢复连通");
                    return Ok((resp, direct_client));
                }
            }
        }
        // 回退 2：重新读取实时系统代理（处理启动后新开代理或切换端口的场景）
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
        // 此前直连优先，但当前网络变为必须走系统代理：按最新系统代理重试并恢复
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
    send_with_resilient_client_inner(url, allow_fallback, policy, build).await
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

/// 诛冬API 异步客户端入口
pub struct ZhudongClient;

impl ZhudongClient {
    /// 获取站点状态（公开接口 `GET /api/status`）
    pub async fn get_site_status(base_url: &str) -> Result<ZhudongSiteStatus, String> {
        let url = format!("{}/api/status", base_url.trim_end_matches('/'));
        let (resp, _) = send_zhudong_request(
            &url,
            "连接诛冬站点失败",
            RetryPolicy::Idempotent,
            &[],
            |client| {
                Ok(client
                    .get(&url)
                    .header(ACCEPT, "application/json")
                    .header(ACCEPT_ENCODING, "identity")
                    .timeout(REQUEST_TIMEOUT))
            },
        )
        .await?;

        let (status, _headers, body) = read_response_text(resp).await?;
        let json = parse_json_body(status, &body, "/api/status", &[])?;
        check_new_api_envelope(status, &json, "/api/status", &[])?;

        let data = json.get("data").unwrap_or(&json);
        let quota_per_unit = {
            let v = i64_field(data, &["quota_per_unit", "quotaPerUnit"]);
            if v > 0 {
                v.clamp(1, 1_000_000_000)
            } else {
                DEFAULT_QUOTA_PER_UNIT
            }
        };
        let server_address = {
            let sanitized = sanitize_site_url(
                &str_field(data, &["server_address", "serverAddress"]),
                base_url,
            );
            if sanitized.is_empty() {
                base_url.trim_end_matches('/').to_string()
            } else {
                sanitized.trim_end_matches('/').to_string()
            }
        };
        let top_up_link =
            sanitize_site_url(&str_field(data, &["top_up_link", "topUpLink"]), base_url);
        let docs_link = {
            let sanitized =
                sanitize_site_url(&str_field(data, &["docs_link", "docsLink"]), base_url);
            if sanitized.is_empty() {
                format!("{server_address}/docs?page=quick-start")
            } else {
                sanitized
            }
        };
        let qq_group = extract_qq_group_from_status(data);
        let enable_online_topup = resolve_enable_online_topup(data);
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
            quota_per_unit,
            display_in_currency: if data.get("display_in_currency").is_some()
                || data.get("displayInCurrency").is_some()
            {
                bool_field(data, &["display_in_currency", "displayInCurrency"])
            } else {
                true
            },
            enable_online_topup,
            top_up_link,
            server_address,
            docs_link,
            qq_group,
        })
    }

    /// 解析 `POST /api/user/auth/refresh` 响应：同时提取短期 Bearer JWT、`access_expires_at`、
    /// `session.sid`、轮换后的 `Set-Cookie`（如 `new_api_refresh`）与用户信息。
    pub(crate) fn parse_web_refresh_response(
        status: u16,
        headers: &HeaderMap,
        body: &str,
        existing_cookie: &str,
        quota_per_unit: i64,
    ) -> WebAuthRefreshResult {
        if status == 401 {
            return WebAuthRefreshResult::Unauthorized;
        }
        if status == 404 || status == 405 {
            return WebAuthRefreshResult::Unsupported;
        }
        if status == 409 {
            if let Ok(json) = serde_json::from_str::<Value>(body) {
                match json.get("code").and_then(Value::as_str) {
                    Some("AUTH_REFRESH_RACE") => return WebAuthRefreshResult::Race,
                    Some("AUTH_SESSION_MISMATCH") => return WebAuthRefreshResult::SessionMismatch,
                    _ => {}
                }
            }
            return WebAuthRefreshResult::Unauthorized;
        }
        if status == 429 || status >= 500 {
            return WebAuthRefreshResult::TransientError(format!("HTTP {status}"));
        }
        if !(200..300).contains(&status) {
            return WebAuthRefreshResult::Unauthorized;
        }

        let cookie_deltas = extract_set_cookie_deltas(headers);
        let refreshed_cookie = merge_set_cookies(existing_cookie, headers);
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return match refreshed_cookie {
                Some(_) => WebAuthRefreshResult::Refreshed(Box::new(WebAuthRefreshBundle {
                    access_token: None,
                    access_expires_at: None,
                    session_sid: None,
                    refreshed_cookie,
                    cookie_deltas,
                    user: None,
                })),
                None => WebAuthRefreshResult::Unauthorized,
            };
        }

        let Ok(json) = serde_json::from_str::<Value>(trimmed) else {
            return WebAuthRefreshResult::TransientError(format!(
                "刷新会话接口返回非 JSON 响应 (HTTP {status})"
            ));
        };

        if json.get("success") == Some(&Value::Bool(false)) {
            return match json.get("code").and_then(Value::as_str) {
                Some("AUTH_REFRESH_RACE") => WebAuthRefreshResult::Race,
                Some("AUTH_SESSION_MISMATCH") => WebAuthRefreshResult::SessionMismatch,
                _ => WebAuthRefreshResult::Unauthorized,
            };
        }

        let data = json.get("data").unwrap_or(&Value::Null);
        let access_token = data
            .get("access_token")
            .or_else(|| data.get("accessToken"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let access_expires_at = data
            .get("access_expires_at")
            .or_else(|| data.get("accessExpiresAt"))
            .and_then(coerce_i64)
            .filter(|&ts| ts > 0);
        let session_sid = data
            .pointer("/session/sid")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let user = data
            .get("user")
            .and_then(|u| parse_user_profile(u, quota_per_unit).ok());

        if access_token.is_none() && refreshed_cookie.is_none() && user.is_none() {
            return WebAuthRefreshResult::Unauthorized;
        }

        WebAuthRefreshResult::Refreshed(Box::new(WebAuthRefreshBundle {
            access_token,
            access_expires_at,
            session_sid,
            refreshed_cookie,
            cookie_deltas,
            user,
        }))
    }

    /// 刷新网页会话（`POST /api/user/auth/refresh`）：使用 `HttpOnly` 刷新 Cookie 换取新版 new-api
    /// 所需的短期 Bearer JWT 与轮换后的新 `Set-Cookie`，仅 2xx 成功时吸收新 Cookie。
    pub async fn refresh_web_session(
        base_url: &str,
        cookie: &str,
        expected_sid: Option<&str>,
        quota_per_unit: i64,
    ) -> WebAuthRefreshResult {
        let url = format!("{}/api/user/auth/refresh", base_url.trim_end_matches('/'));
        let Ok(cookie_val) = HeaderValue::from_str(cookie.trim()) else {
            return WebAuthRefreshResult::Unauthorized;
        };
        let origin_header = url::Url::parse(base_url.trim())
            .ok()
            .map(|parsed| parsed.origin().ascii_serialization())
            .filter(|origin| origin != "null");
        let origin_val = origin_header
            .as_deref()
            .and_then(|o| HeaderValue::from_str(o).ok());
        let referer_val = origin_header
            .as_deref()
            .and_then(|o| HeaderValue::from_str(&format!("{o}/")).ok());
        let sid_val = expected_sid
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| HeaderValue::from_str(s).ok());

        let mut active_secrets = Vec::new();
        push_cookie_secrets(cookie, &mut active_secrets);

        let resp = match send_zhudong_request(
            &url,
            "刷新网页会话请求失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| {
                let mut req = client
                    .post(&url)
                    .header(ACCEPT, "application/json")
                    .header(ACCEPT_ENCODING, "identity")
                    .header(CACHE_CONTROL, "no-cache, no-store")
                    .header(COOKIE, cookie_val.clone())
                    .timeout(Duration::from_secs(12));
                if let Some(ref val) = origin_val {
                    req = req.header(ORIGIN, val.clone());
                }
                if let Some(ref val) = referer_val {
                    req = req.header(REFERER, val.clone());
                }
                if let Some(ref val) = sid_val {
                    req = req.header(AUTH_SESSION_HEADER, val.clone());
                }
                Ok(req)
            },
        )
        .await
        {
            Ok((r, _)) => r,
            Err(err) => return WebAuthRefreshResult::TransientError(err),
        };
        let (status, headers, body) = match read_response_text(resp).await {
            Ok(triple) => triple,
            Err(err) => {
                return WebAuthRefreshResult::TransientError(sanitize_upstream_text(
                    &err,
                    &active_secrets,
                ));
            }
        };
        Self::parse_web_refresh_response(status, &headers, &body, cookie, quota_per_unit)
    }

    /// 获取当前登录用户详情（`GET /api/user/self`）
    pub async fn get_self(
        base_url: &str,
        auth: &ZhudongAuth,
        quota_per_unit: i64,
    ) -> Result<(ZhudongUserProfile, CookieDeltas), String> {
        let url = format!("{}/api/user/self", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取用户信息失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let cookie_deltas = extract_deltas_for_auth(auth, &headers);
        let json = parse_json_body(status, &body, "/api/user/self", &active_secrets)
            .map_err(|err| attach_self_access_token_hint(auth, status, err))?;
        check_new_api_envelope(status, &json, "/api/user/self", &active_secrets)
            .map_err(|err| attach_self_access_token_hint(auth, status, err))?;
        let data = json.get("data").unwrap_or(&Value::Null);
        let profile = parse_user_profile(data, quota_per_unit)?;
        Ok((profile, cookie_deltas))
    }

    /// 分页获取站内令牌列表（`GET /api/token/?p={page}&size={size}`，1-based）
    pub async fn list_tokens(
        base_url: &str,
        auth: &ZhudongAuth,
        page: u32,
        size: u32,
        quota_per_unit: i64,
    ) -> Result<(ZhudongTokenListResponse, CookieDeltas), String> {
        let safe_page = page.max(1);
        let safe_size = size.clamp(1, 200);
        let url = format!(
            "{}/api/token/?p={safe_page}&size={safe_size}",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "拉取令牌列表失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let mut cookie_deltas = extract_deltas_for_auth(auth, &headers);
        let json = parse_json_body(status, &body, "/api/token/", &active_secrets)?;
        check_new_api_envelope(status, &json, "/api/token/", &active_secrets)?;

        let data = json.get("data").unwrap_or(&Value::Null);
        let (raw_items, mut total, resp_page, resp_size) =
            parse_tokens_page_data(data, safe_page, safe_size);

        let mut items: Vec<ZhudongToken> = raw_items
            .iter()
            .map(|item| parse_token_item(item, quota_per_unit))
            .collect();

        // 当首屏全量拉取（page == 1 && size >= 100）且服务端总令牌数超过单页上限时，
        // 自动续拉第 2..=5 页（上限 500 条），避免 >100 条令牌截断丢失。
        if safe_page == 1 && safe_size >= 100 && total > items.len() && !raw_items.is_empty() {
            let mut seen_ids: std::collections::HashSet<i64> =
                items.iter().filter(|t| t.id > 0).map(|t| t.id).collect();
            for next_page in 2u32..=5u32 {
                if items.len() >= total {
                    break;
                }
                let next_url = format!(
                    "{}/api/token/?p={next_page}&size={safe_size}",
                    base_url.trim_end_matches('/')
                );
                let step_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
                let step_secrets = step_auth.active_secrets();
                let Ok((next_resp, _)) = send_zhudong_request(
                    &next_url,
                    "拉取令牌列表分页失败",
                    RetryPolicy::Idempotent,
                    &step_secrets,
                    |client| {
                        step_auth.apply_headers(client.get(&next_url).timeout(REQUEST_TIMEOUT))
                    },
                )
                .await
                else {
                    break;
                };
                let Ok((next_status, next_headers, next_body)) =
                    read_response_text(next_resp).await
                else {
                    break;
                };
                let Ok(next_json) =
                    parse_json_body(next_status, &next_body, "/api/token/", &step_secrets)
                else {
                    break;
                };
                if check_new_api_envelope(next_status, &next_json, "/api/token/", &step_secrets)
                    .is_err()
                {
                    break;
                }
                cookie_deltas.extend(extract_deltas_for_auth(&step_auth, &next_headers));
                let next_data = next_json.get("data").unwrap_or(&Value::Null);
                let (next_raw_items, next_total, _, _) =
                    parse_tokens_page_data(next_data, next_page, safe_size);
                if next_raw_items.is_empty() {
                    break;
                }
                total = total.max(next_total);
                let mut added_any = false;
                for raw_item in &next_raw_items {
                    let parsed = parse_token_item(raw_item, quota_per_unit);
                    if parsed.id <= 0 || seen_ids.insert(parsed.id) {
                        items.push(parsed);
                        added_any = true;
                    }
                }
                if !added_any {
                    break;
                }
            }
        }

        // 新版 new-api 的 GET /api/token/ 默认返回打码密钥（如 abcd**********gjTb）；
        // 检测到脱敏占位串时，批量调用 POST /api/token/batch/keys 还原真实明文密钥（内部自动按 100 分块）。
        let masked_ids: Vec<i64> = items
            .iter()
            .filter(|t| t.id > 0 && is_masked_api_key(&t.key))
            .map(|t| t.id)
            .collect();
        if !masked_ids.is_empty() {
            let next_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
            match Self::get_token_keys_batch(base_url, &next_auth, &masked_ids).await {
                Ok((key_map, deltas2)) => {
                    cookie_deltas.extend(deltas2);
                    for item in &mut items {
                        if let Some(full_key) = key_map.get(&item.id) {
                            item.masked_key = mask_secret(full_key);
                            item.key = full_key.clone();
                        }
                    }
                }
                Err(err) => {
                    log::warn!(
                        "[ZhudongClient] 批量获取明文密钥失败，将在配置写入或复制时按单条接口补拉: {err}"
                    );
                }
            }
        }

        Ok((
            ZhudongTokenListResponse {
                items,
                total,
                page: resp_page,
                size: resp_size,
            },
            cookie_deltas,
        ))
    }

    /// 获取单条令牌的完整明文 API Key（新版 new-api：`POST /api/token/{id}/key`）
    pub async fn get_token_key(
        base_url: &str,
        auth: &ZhudongAuth,
        token_id: i64,
    ) -> Result<(String, CookieDeltas), String> {
        if token_id <= 0 {
            return Err("无效的令牌 ID".to_string());
        }
        let url = format!(
            "{}/api/token/{token_id}/key",
            base_url.trim_end_matches('/')
        );
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "获取令牌明文密钥失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.post(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let cookie_deltas = extract_deltas_for_auth(auth, &headers);
        let full_key = parse_token_key_response(status, &body, &active_secrets)?;
        Ok((full_key, cookie_deltas))
    }

    /// 批量获取多条令牌的完整明文 API Key（新版 new-api：`POST /api/token/batch/keys`，每批最多 100 条）
    pub async fn get_token_keys_batch(
        base_url: &str,
        auth: &ZhudongAuth,
        ids: &[i64],
    ) -> Result<(HashMap<i64, String>, CookieDeltas), String> {
        let mut unique_ids: Vec<i64> = Vec::new();
        for &id in ids {
            if id > 0 && !unique_ids.contains(&id) {
                unique_ids.push(id);
            }
        }
        if unique_ids.is_empty() {
            return Ok((HashMap::new(), Vec::new()));
        }

        let url = format!("{}/api/token/batch/keys", base_url.trim_end_matches('/'));
        let mut merged: HashMap<i64, String> = HashMap::new();
        let mut cookie_deltas: CookieDeltas = Vec::new();

        for chunk in unique_ids.chunks(100) {
            let step_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
            let active_secrets = step_auth.active_secrets();
            let (resp, _) = send_zhudong_request(
                &url,
                "批量获取令牌明文密钥失败",
                RetryPolicy::Idempotent,
                &active_secrets,
                |client| {
                    step_auth.apply_headers(
                        client
                            .post(&url)
                            .header(CONTENT_TYPE, "application/json")
                            .json(&json!({ "ids": chunk }))
                            .timeout(REQUEST_TIMEOUT),
                    )
                },
            )
            .await?;
            let (status, headers, body) = read_response_text(resp).await?;
            cookie_deltas.extend(extract_deltas_for_auth(&step_auth, &headers));
            let chunk_map = parse_token_keys_batch_response(status, &body, &active_secrets)?;
            merged.extend(chunk_map);
        }

        Ok((merged, cookie_deltas))
    }

    /// 新建站内 API 令牌（`POST /api/token/`），若接口未直接返回令牌对象则回查列表补全
    pub async fn create_token(
        base_url: &str,
        auth: &ZhudongAuth,
        input: &ZhudongCreateTokenInput,
        quota_per_unit: i64,
    ) -> Result<(ZhudongToken, CookieDeltas), String> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err("令牌名称不能为空".to_string());
        }
        let group = if input.group.trim().is_empty() {
            "default"
        } else {
            input.group.trim()
        };
        let default_remain = if input.unlimited_quota {
            0
        } else {
            quota_per_unit.saturating_mul(10)
        };
        let payload = json!({
            "name": name,
            "group": group,
            "remain_quota": input.remain_quota.unwrap_or(default_remain),
            "unlimited_quota": input.unlimited_quota,
            "expired_time": input.expired_time.unwrap_or(-1),
            "model_limits_enabled": input.model_limits_enabled.unwrap_or(false),
            "model_limits": input.model_limits.clone().unwrap_or_default(),
        });

        let url = format!("{}/api/token/", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "创建令牌失败",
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
        let mut cookie_deltas = extract_deltas_for_auth(auth, &headers);
        let json = parse_json_body(status, &body, "POST /api/token/", &active_secrets)?;
        check_new_api_envelope(status, &json, "POST /api/token/", &active_secrets)?;

        if let Some(data) = json.get("data").filter(|d| d.is_object()) {
            let token = parse_token_item(data, quota_per_unit);
            if !token.key.is_empty() && !is_masked_api_key(&token.key) {
                return Ok((token, cookie_deltas));
            }
        }

        // new-api 标准实现 POST /api/token/ 成功时常返回 data: null，立即回查首屏列表取回最新创建项
        let next_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
        let (list, deltas2) =
            Self::list_tokens(base_url, &next_auth, 1, 50, quota_per_unit).await?;
        cookie_deltas.extend(deltas2);
        let mut matched = list
            .items
            .into_iter()
            .filter(|t| t.name == name)
            .max_by_key(|t| (t.created_time, t.id))
            .ok_or_else(|| "令牌已创建，但回查令牌列表未找到新建条目，请刷新重试".to_string())?;
        if matched.id > 0 && is_masked_api_key(&matched.key) {
            let key_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
            let (full_key, deltas3) = Self::get_token_key(base_url, &key_auth, matched.id).await?;
            cookie_deltas.extend(deltas3);
            matched.masked_key = mask_secret(&full_key);
            matched.key = full_key;
        }
        Ok((matched, cookie_deltas))
    }

    /// 清除指定站内令牌的模型白名单限制（先 `GET /api/token/{id}` 读取完整字段，再 `PUT /api/token/` 仅将 `model_limits_enabled` 置为 `false`、`model_limits` 置空，完整保留额度、过期时间、IP 白名单与分组）。
    pub async fn clear_token_model_limits(
        base_url: &str,
        auth: &ZhudongAuth,
        id: i64,
        quota_per_unit: i64,
    ) -> Result<(Option<ZhudongToken>, CookieDeltas), String> {
        if id <= 0 {
            return Err("无效的令牌 ID".to_string());
        }
        let get_url = format!("{}/api/token/{id}", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (get_resp, _) = send_zhudong_request(
            &get_url,
            "读取令牌详情失败",
            RetryPolicy::Idempotent,
            &active_secrets,
            |client| auth.apply_headers(client.get(&get_url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (get_status, get_headers, get_body) = read_response_text(get_resp).await?;
        let mut cookie_deltas = extract_deltas_for_auth(auth, &get_headers);
        let get_json = parse_json_body(
            get_status,
            &get_body,
            "GET /api/token/{id}",
            &active_secrets,
        )?;
        check_new_api_envelope(
            get_status,
            &get_json,
            "GET /api/token/{id}",
            &active_secrets,
        )?;

        let existing = get_json
            .get("data")
            .ok_or_else(|| "站点未返回令牌详情，无法解除模型限制".to_string())?;
        let payload = build_clear_model_limits_payload(existing, id)?;

        let put_url = format!("{}/api/token/", base_url.trim_end_matches('/'));
        let next_auth = with_applied_cookie_deltas(auth, &cookie_deltas);
        let next_secrets = next_auth.active_secrets();
        let (put_resp, _) = send_zhudong_request(
            &put_url,
            "解除令牌模型限制失败",
            RetryPolicy::ConnectOnly,
            &next_secrets,
            |client| {
                next_auth.apply_headers(
                    client
                        .put(&put_url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&payload)
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (put_status, put_headers, put_body) = read_response_text(put_resp).await?;
        cookie_deltas.extend(extract_deltas_for_auth(&next_auth, &put_headers));
        let put_json = parse_json_body(put_status, &put_body, "PUT /api/token/", &next_secrets)?;
        check_new_api_envelope(put_status, &put_json, "PUT /api/token/", &next_secrets)?;

        let updated = put_json
            .get("data")
            .filter(|d| d.is_object())
            .map(|d| parse_token_item(d, quota_per_unit));
        Ok((updated, cookie_deltas))
    }

    /// 删除站内令牌（`DELETE /api/token/{id}`）
    pub async fn delete_token(
        base_url: &str,
        auth: &ZhudongAuth,
        id: i64,
    ) -> Result<(bool, CookieDeltas), String> {
        if id <= 0 {
            return Err("无效的令牌 ID".to_string());
        }
        let url = format!("{}/api/token/{id}", base_url.trim_end_matches('/'));
        let active_secrets = auth.active_secrets();
        let (resp, _) = send_zhudong_request(
            &url,
            "删除令牌失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| auth.apply_headers(client.delete(&url).timeout(REQUEST_TIMEOUT)),
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        let cookie_deltas = extract_deltas_for_auth(auth, &headers);
        let json = parse_json_body(status, &body, "DELETE /api/token", &active_secrets)?;
        check_new_api_envelope(status, &json, "DELETE /api/token", &active_secrets)?;
        Ok((true, cookie_deltas))
    }

    /// 拉取站内调用账单日志（`GET /api/log/self`，1-based 分页），并发拉取所选区间汇总统计
    pub async fn fetch_logs(
        base_url: &str,
        auth: &ZhudongAuth,
        query: &ZhudongLogsQuery,
        quota_per_unit: i64,
    ) -> Result<(ZhudongLogsPage, CookieDeltas), String> {
        let page = normalize_page_number(query.page);
        let page_size = query.page_size.unwrap_or(50).clamp(1, 200);
        let url_str = build_logs_url(base_url, query, page, page_size)?;

        let logs_fut = async {
            let active_secrets = auth.active_secrets();
            let (resp, _) = send_zhudong_request(
                &url_str,
                "获取站内日志失败",
                RetryPolicy::Idempotent,
                &active_secrets,
                |client| auth.apply_headers(client.get(&url_str).timeout(REQUEST_TIMEOUT)),
            )
            .await?;
            let (status, headers, body) = read_response_text(resp).await?;
            let cookie_deltas = extract_deltas_for_auth(auth, &headers);
            let json = parse_json_body(status, &body, "/api/log/self", &active_secrets)?;
            check_new_api_envelope(status, &json, "/api/log/self", &active_secrets)?;
            Ok::<(Value, CookieDeltas), String>((json, cookie_deltas))
        };

        let (logs_res, stat_cny, data_tokens) = tokio::join!(
            logs_fut,
            fetch_logs_stat(base_url, auth, query, quota_per_unit),
            fetch_data_self_tokens(base_url, auth, query),
        );
        let (json, cookie_deltas) = logs_res?;

        let data = json.get("data").unwrap_or(&Value::Null);
        let (raw_items, total, resp_page, resp_size) = if let Some(arr) = data.as_array() {
            (arr.clone(), arr.len(), page, page_size)
        } else if let Some(obj) = data.as_object() {
            let items = obj
                .get("items")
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
                .unwrap_or(page);
            let s = obj
                .get("page_size")
                .or_else(|| obj.get("pageSize"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0)
                .unwrap_or(page_size);
            (items, total, p, s)
        } else {
            (Vec::new(), 0, page, page_size)
        };

        let items: Vec<ZhudongLogItem> = raw_items
            .iter()
            .map(|item| parse_log_item(item, quota_per_unit))
            .collect();

        let summary = build_logs_summary(
            &items,
            total,
            resp_page,
            quota_per_unit,
            stat_cny,
            data_tokens,
        );

        Ok((
            ZhudongLogsPage {
                items,
                total,
                page: resp_page,
                page_size: resp_size,
                summary,
            },
            cookie_deltas,
        ))
    }

    /// 兑换码充值（`POST /api/user/topup`）
    pub async fn redeem_code(
        base_url: &str,
        auth: &ZhudongAuth,
        key: &str,
        quota_per_unit: i64,
    ) -> Result<(ZhudongTopupResult, CookieDeltas), String> {
        let key = key.trim();
        if key.is_empty() {
            return Err("请输入兑换码".to_string());
        }
        let url = format!("{}/api/user/topup", base_url.trim_end_matches('/'));
        let mut active_secrets = auth.active_secrets();
        active_secrets.push(key);
        let (resp, _) = send_zhudong_request(
            &url,
            "兑换码核销请求失败",
            RetryPolicy::ConnectOnly,
            &active_secrets,
            |client| {
                auth.apply_headers(
                    client
                        .post(&url)
                        .header(CONTENT_TYPE, "application/json")
                        .json(&json!({ "key": key }))
                        .timeout(REQUEST_TIMEOUT),
                )
            },
        )
        .await?;
        let (status, headers, body) = read_response_text(resp).await?;
        parse_redeem_response_with_deltas(status, &headers, &body, auth, key, quota_per_unit)
    }

    /// 探测 API Key 有效性、可用模型列表、延迟及额度（`/v1/models` + `/v1/dashboard/billing/*`）
    pub async fn probe_api_key(base_url: &str, raw_key: &str) -> Result<ZhudongKeyBilling, String> {
        let key = normalize_api_key(raw_key);
        if key.is_empty() {
            return Err("请输入有效的 API Key（sk- 开头）".to_string());
        }
        if is_masked_api_key(&key) {
            return Err("检测到脱敏密钥（含 * 号），请粘贴完整的 sk- API Key".to_string());
        }
        let bearer = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| "API Key 包含非法请求头字符".to_string())?;
        let base = base_url.trim_end_matches('/');

        let mut active_secrets = vec![key.as_str()];
        let trimmed_raw = raw_key.trim();
        if !trimmed_raw.is_empty() && trimmed_raw != key {
            active_secrets.push(trimmed_raw);
        }

        // 1. 测速并拉取 /v1/models（支持系统代理故障自动直连回退与代理变更自愈）
        let models_url = format!("{base}/v1/models");
        let started = Instant::now();
        let models_outcome =
            send_with_resilient_client(&models_url, RetryPolicy::Idempotent, |client| {
                Ok(client
                    .get(&models_url)
                    .header(ACCEPT, "application/json")
                    .header(ACCEPT_ENCODING, "identity")
                    .header(AUTHORIZATION, bearer.clone())
                    .timeout(REQUEST_TIMEOUT))
            })
            .await;

        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut valid = false;
        let mut models = Vec::new();
        let mut status_msg;

        let working_client = match models_outcome {
            Ok((resp, client)) => {
                match read_response_text(resp).await {
                    Ok((status, _headers, body)) => {
                        match parse_probe_models_response(status, &body, &active_secrets) {
                            Ok(parsed_models) => {
                                valid = true;
                                models = parsed_models;
                                status_msg = format!("密钥有效，可用模型 {} 个", models.len());
                            }
                            Err(detail) => {
                                status_msg = format!("模型探测未通过: {detail}");
                            }
                        }
                    }
                    Err(err) => {
                        let safe_err = sanitize_upstream_text(&err, &active_secrets);
                        return Ok(ZhudongKeyBilling {
                            valid: false,
                            hard_limit_usd: 0.0,
                            used_usd: 0.0,
                            remaining_usd: 0.0,
                            models: Vec::new(),
                            latency_ms,
                            message: format!("读取模型探测响应失败: {safe_err}"),
                            network_error: true,
                            billing_available: false,
                        });
                    }
                }
                client
            }
            Err(ZhudongSendError::Build(err)) => {
                return Err(err);
            }
            Err(ZhudongSendError::Transport(err)) => {
                // 传输/超时错误立即短路，避免再串联等待两个 12s billing 请求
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
                });
            }
        };

        // 2. 查询 /v1/dashboard/billing/subscription 与 usage（复用已连通的 working_client）
        //    - /v1/models 已通过时并发拉取 subscription 与 usage
        //    - /v1/models 未通过时先查 subscription（部分场景下 models 被限但 billing 仍可验证），
        //      若两者均失败则跳过 usage。
        let sub_url = format!("{base}/v1/dashboard/billing/subscription");
        let usage_url = format!("{base}/v1/dashboard/billing/usage");
        let (hard_limit_usd, used_usd, billing_available) = if valid {
            let (sub_limit, usage) = tokio::join!(
                fetch_probe_subscription(&working_client, &sub_url, &bearer),
                fetch_probe_usage(&working_client, &usage_url, &bearer)
            );
            resolve_probe_billing(sub_limit, usage)
        } else if let Some(limit) =
            fetch_probe_subscription(&working_client, &sub_url, &bearer).await
        {
            valid = true;
            status_msg = "密钥已通过额度接口验证".to_string();
            let usage = fetch_probe_usage(&working_client, &usage_url, &bearer).await;
            resolve_probe_billing(Some(limit), usage)
        } else {
            (0.0, 0.0, false)
        };

        let remaining_usd = if billing_available {
            ((hard_limit_usd - used_usd).max(0.0) * 10_000.0).round() / 10_000.0
        } else {
            0.0
        };
        let hard_limit_usd = (hard_limit_usd * 10_000.0).round() / 10_000.0;

        Ok(ZhudongKeyBilling {
            valid,
            hard_limit_usd,
            used_usd,
            remaining_usd,
            models,
            latency_ms,
            message: status_msg,
            network_error: false,
            billing_available,
        })
    }

    /// 获取定价与商业分组目录：并发拉取在线 `/api/pricing` + `/api/user/self/groups` + `/api/user/models`
    /// 并与内置 19 分组 / 40 模型权威兜底平滑合并；若在线接口 401 或网络异常则无缝降级为 `fallback`。
    pub async fn fetch_pricing(
        base_url: &str,
        auth: Option<&ZhudongAuth>,
    ) -> ZhudongPricingSnapshot {
        let base = base_url.trim_end_matches('/');
        let pricing_url = format!("{base}/api/pricing");
        let groups_url = format!("{base}/api/user/self/groups");
        let models_url = format!("{base}/api/user/models");

        let (live_pricing, usable_groups, user_models) = tokio::join!(
            fetch_pricing_payload(&pricing_url, auth),
            fetch_usable_groups(&groups_url, auth),
            fetch_user_models(&models_url, auth),
        );

        merge_pricing_snapshot(
            live_pricing.data.as_ref(),
            usable_groups.data.as_ref(),
            &user_models.data,
        )
    }

    /// 鉴权版定价拉取：若核心接口（`/api/pricing` 或 `/api/user/self/groups`）返回鉴权失效，
    /// 返回错误供 `with_account_auth` 自动刷新 Bearer JWT 并重试一次；
    /// 单独 `/api/user/models` 返回 401/403 时不丢弃已成功拉取的定价与分组数据。
    pub async fn fetch_pricing_authenticated(
        base_url: &str,
        auth: &ZhudongAuth,
    ) -> Result<(ZhudongPricingSnapshot, CookieDeltas), String> {
        let base = base_url.trim_end_matches('/');
        let pricing_url = format!("{base}/api/pricing");
        let groups_url = format!("{base}/api/user/self/groups");
        let models_url = format!("{base}/api/user/models");

        let (live_pricing, usable_groups, user_models) = tokio::join!(
            fetch_pricing_payload(&pricing_url, Some(auth)),
            fetch_usable_groups(&groups_url, Some(auth)),
            fetch_user_models(&models_url, Some(auth)),
        );

        if live_pricing.unauthorized || usable_groups.unauthorized {
            return Err("获取定价与分组信息鉴权失败 (HTTP 401)".to_string());
        }

        let mut cookie_deltas = live_pricing.cookie_deltas;
        cookie_deltas.extend(usable_groups.cookie_deltas);
        cookie_deltas.extend(user_models.cookie_deltas);
        let snapshot = merge_pricing_snapshot(
            live_pricing.data.as_ref(),
            usable_groups.data.as_ref(),
            &user_models.data,
        );
        Ok((snapshot, cookie_deltas))
    }
}

fn parse_tokens_page_data(
    data: &Value,
    default_page: u32,
    default_size: u32,
) -> (Vec<Value>, usize, u32, u32) {
    if let Some(arr) = data.as_array() {
        (arr.clone(), arr.len(), default_page, default_size)
    } else if let Some(obj) = data.as_object() {
        let items = obj
            .get("items")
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

/// 从 `/api/status` 返回的 `announcements` 数组按序（最新优先）提取官方 QQ 交流群号；
/// 未匹配到时回退 `DEFAULT_QQ_GROUP` (`685293105`)。
pub(crate) fn extract_qq_group_from_status(data: &Value) -> String {
    static RE_QQ_GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)QQ\s*(?:交流)?群\s*[：:]?\s*(\d{6,12})").expect("valid qq group regex")
    });

    if let Some(announcements) = data.get("announcements").and_then(Value::as_array) {
        for ann in announcements {
            if let Some(text) = ann.as_str() {
                if let Some(caps) = RE_QQ_GROUP.captures(text) {
                    if let Some(m) = caps.get(1) {
                        return m.as_str().to_string();
                    }
                }
                continue;
            }
            for key in ["content", "extra"] {
                if let Some(text) = ann.get(key).and_then(Value::as_str) {
                    if let Some(caps) = RE_QQ_GROUP.captures(text) {
                        if let Some(m) = caps.get(1) {
                            return m.as_str().to_string();
                        }
                    }
                }
            }
        }
    }
    DEFAULT_QQ_GROUP.to_string()
}

/// 解析 `/api/status` 是否开放站内在线充值：
/// 优先使用顶层 `enable_online_topup` / `enableOnlineTopup`；缺失时解析 `SidebarModulesAdmin` 的 `/personal/topup`。
pub(crate) fn resolve_enable_online_topup(data: &Value) -> bool {
    if data.get("enable_online_topup").is_some() || data.get("enableOnlineTopup").is_some() {
        return bool_field(data, &["enable_online_topup", "enableOnlineTopup"]);
    }
    let sidebar_raw = data
        .get("SidebarModulesAdmin")
        .or_else(|| data.get("sidebar_modules_admin"))
        .or_else(|| data.get("sidebarModulesAdmin"));
    let sidebar_val = match sidebar_raw {
        Some(v) if v.is_object() => Some(v.clone()),
        Some(Value::String(s)) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).ok(),
        _ => None,
    };
    if let Some(sidebar) = sidebar_val {
        let personal_enabled = sidebar
            .pointer("/personal/enabled")
            .and_then(Value::as_bool);
        if personal_enabled == Some(false) {
            return false;
        }
        if let Some(topup) = sidebar.pointer("/personal/topup") {
            if let Some(b) = topup.as_bool() {
                return b;
            }
            if let Some(n) = topup.as_i64() {
                return n != 0;
            }
            if let Some(enabled) = topup.get("enabled").and_then(Value::as_bool) {
                return enabled;
            }
        }
        if personal_enabled == Some(true) {
            return true;
        }
    }
    false
}

/// 基于 `GET /api/token/{id}` 返回的完整对象构造「解除模型限制」`PUT /api/token/` 请求体：
/// 保留原有分组、额度、过期时间、IP 白名单与状态，仅移除 `key` 并将 `model_limits_enabled` 置为 `false`、`model_limits` 置空。
pub(crate) fn build_clear_model_limits_payload(
    existing: &Value,
    expected_id: i64,
) -> Result<Value, String> {
    let Some(obj) = existing.as_object() else {
        return Err("令牌详情格式异常，无法解除模型限制".to_string());
    };
    let actual_id = i64_field(existing, &["id"]);
    if actual_id != expected_id {
        return Err(format!(
            "令牌详情 ID 不匹配（期望 {expected_id}，实际 {actual_id}），已中止更新"
        ));
    }
    let mut next = obj.clone();
    next.remove("key");
    next.remove("Key");
    next.insert("model_limits_enabled".to_string(), Value::Bool(false));
    next.insert("model_limits".to_string(), Value::String(String::new()));
    Ok(Value::Object(next))
}

fn with_applied_cookie_deltas(
    auth: &ZhudongAuth,
    deltas: &[(String, Option<String>)],
) -> ZhudongAuth {
    match auth {
        ZhudongAuth::WebSession {
            cookie,
            access_token,
            user_id,
        } => {
            let next_cookie =
                apply_cookie_deltas(cookie, deltas, false).unwrap_or_else(|| cookie.clone());
            ZhudongAuth::WebSession {
                cookie: next_cookie,
                access_token: access_token.clone(),
                user_id: *user_id,
            }
        }
        ZhudongAuth::AccessToken { .. } => auth.clone(),
    }
}

fn parse_token_key_response(
    status: u16,
    body: &str,
    active_secrets: &[&str],
) -> Result<String, String> {
    let json = parse_json_body(status, body, "POST /api/token/{id}/key", active_secrets)?;
    check_new_api_envelope(status, &json, "POST /api/token/{id}/key", active_secrets)?;
    let raw_key = json
        .pointer("/data/key")
        .or_else(|| json.get("data"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let full_key = normalize_api_key(raw_key);
    if full_key.is_empty() || is_masked_api_key(&full_key) {
        return Err("站点未返回有效的明文 API 密钥，请刷新后重试".to_string());
    }
    Ok(full_key)
}

fn parse_token_keys_batch_response(
    status: u16,
    body: &str,
    active_secrets: &[&str],
) -> Result<HashMap<i64, String>, String> {
    let json = parse_json_body(status, body, "POST /api/token/batch/keys", active_secrets)?;
    check_new_api_envelope(status, &json, "POST /api/token/batch/keys", active_secrets)?;
    let keys_obj = json
        .pointer("/data/keys")
        .and_then(Value::as_object)
        .ok_or_else(|| "批量明文密钥响应缺少 data.keys 字段".to_string())?;
    let mut map = HashMap::with_capacity(keys_obj.len());
    for (id_str, val) in keys_obj {
        let Ok(id) = id_str.trim().parse::<i64>() else {
            continue;
        };
        if id <= 0 {
            continue;
        }
        if let Some(raw_key) = val.as_str() {
            let full_key = normalize_api_key(raw_key);
            if !full_key.is_empty() && !is_masked_api_key(&full_key) {
                map.insert(id, full_key);
            }
        }
    }
    Ok(map)
}

fn build_logs_url(
    base_url: &str,
    query: &ZhudongLogsQuery,
    page: u32,
    page_size: u32,
) -> Result<String, String> {
    let mut url = url::Url::parse(&format!("{}/api/log/self", base_url.trim_end_matches('/')))
        .map_err(|e| format!("构造日志地址失败: {e}"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("p", &page.to_string());
        pairs.append_pair("page_size", &page_size.to_string());
        if let Some(model) = query
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("model_name", model);
        }
        if let Some(token) = query
            .token_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("token_name", token);
        }
        if let Some(start_ts) = query.start_timestamp.filter(|&ts| ts > 0) {
            pairs.append_pair("start_timestamp", &start_ts.to_string());
        }
        if let Some(end_ts) = query.end_timestamp.filter(|&ts| ts > 0) {
            pairs.append_pair("end_timestamp", &end_ts.to_string());
        }
    }
    Ok(url.to_string())
}

fn build_logs_stat_url(base_url: &str, query: &ZhudongLogsQuery) -> Option<String> {
    let mut url = url::Url::parse(&format!(
        "{}/api/log/self/stat",
        base_url.trim_end_matches('/')
    ))
    .ok()?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("type", "2");
        if let Some(start_ts) = query.start_timestamp.filter(|&ts| ts > 0) {
            pairs.append_pair("start_timestamp", &start_ts.to_string());
        }
        if let Some(end_ts) = query.end_timestamp.filter(|&ts| ts > 0) {
            pairs.append_pair("end_timestamp", &end_ts.to_string());
        }
        if let Some(model) = query
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("model_name", model);
        }
        if let Some(token) = query
            .token_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("token_name", token);
        }
    }
    Some(url.to_string())
}

fn build_data_self_url(base_url: &str, query: &ZhudongLogsQuery) -> Option<String> {
    if query
        .token_name
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    let start_ts = query.start_timestamp.filter(|&ts| ts > 0)?;
    let end_ts = query.end_timestamp.filter(|&ts| ts > 0)?;
    let mut url =
        url::Url::parse(&format!("{}/api/data/self", base_url.trim_end_matches('/'))).ok()?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("start_timestamp", &start_ts.to_string());
        pairs.append_pair("end_timestamp", &end_ts.to_string());
    }
    Some(url.to_string())
}

pub(crate) fn parse_logs_stat_response(
    status: u16,
    body: &str,
    quota_per_unit: i64,
) -> Option<f64> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("success") == Some(&Value::Bool(false)) || json.get("error").is_some() {
        return None;
    }
    let data = json.get("data")?;
    let quota = coerce_i64(data).or_else(|| data.get("quota").and_then(coerce_i64))?;
    Some(quota_to_cny(quota, quota_per_unit))
}

pub(crate) fn parse_data_self_tokens_response(
    status: u16,
    body: &str,
    model_filter: Option<&str>,
) -> Option<i64> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("success") == Some(&Value::Bool(false)) || json.get("error").is_some() {
        return None;
    }
    let data = json.get("data")?;
    let arr = data
        .as_array()
        .or_else(|| data.get("items").and_then(Value::as_array))?;

    if arr.is_empty() {
        return Some(0);
    }

    let needle = model_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let mut total_tokens = 0i64;
    let mut saw_token_field = false;
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let token_val = obj
            .get("token_used")
            .or_else(|| obj.get("tokenUsed"))
            .and_then(coerce_i64);
        if token_val.is_some() {
            saw_token_field = true;
        }
        if let Some(filter) = needle.as_deref() {
            let entry_model = str_field(entry, &["model_name", "modelName"]).to_lowercase();
            if !entry_model.contains(filter) {
                continue;
            }
        }
        if let Some(tokens) = token_val {
            total_tokens = total_tokens.saturating_add(tokens.max(0));
        }
    }
    if !saw_token_field {
        return None;
    }
    Some(total_tokens)
}

async fn fetch_logs_stat(
    base_url: &str,
    auth: &ZhudongAuth,
    query: &ZhudongLogsQuery,
    quota_per_unit: i64,
) -> Option<f64> {
    let url_str = build_logs_stat_url(base_url, query)?;
    let (resp, _) = send_with_resilient_client(&url_str, RetryPolicy::Idempotent, |client| {
        auth.apply_headers(client.get(&url_str).timeout(Duration::from_secs(12)))
    })
    .await
    .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_logs_stat_response(status, &body, quota_per_unit)
}

async fn fetch_data_self_tokens(
    base_url: &str,
    auth: &ZhudongAuth,
    query: &ZhudongLogsQuery,
) -> Option<i64> {
    let url_str = build_data_self_url(base_url, query)?;
    let (resp, _) = send_with_resilient_client(&url_str, RetryPolicy::Idempotent, |client| {
        auth.apply_headers(client.get(&url_str).timeout(Duration::from_secs(12)))
    })
    .await
    .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_data_self_tokens_response(status, &body, query.model_name.as_deref())
}

fn build_logs_summary(
    items: &[ZhudongLogItem],
    total: usize,
    resp_page: u32,
    quota_per_unit: i64,
    stat_cny: Option<f64>,
    data_tokens: Option<i64>,
) -> ZhudongLogsSummary {
    let mut total_quota = 0i64;
    let mut total_prompt = 0i64;
    let mut total_completion = 0i64;
    for item in items {
        // 仅累加消费日志（log_type == 2 或历史缺省 0），严禁将充值（1）/ 管理（3）/ 系统（4）计入消耗金额
        if matches!(item.log_type, 0 | 2) {
            total_quota = total_quota.saturating_add(item.quota);
        }
        total_prompt = total_prompt.saturating_add(item.prompt_tokens);
        total_completion = total_completion.saturating_add(item.completion_tokens);
    }
    let page_cny = quota_to_cny(total_quota, quota_per_unit);
    let page_tokens = total_prompt.saturating_add(total_completion);
    let is_single_page_full = (resp_page <= 1 && total <= items.len()) || total == 0;

    let (period_cny, period_tokens, is_period_aggregate) = if is_single_page_full {
        (Some(stat_cny.unwrap_or(page_cny)), Some(page_tokens), true)
    } else {
        let resolved_tokens = data_tokens
            .filter(|&dt| dt > 0 || page_tokens == 0)
            .map(|dt| dt.max(page_tokens));
        (stat_cny, resolved_tokens, stat_cny.is_some())
    };

    ZhudongLogsSummary {
        total_cny: period_cny.unwrap_or(page_cny),
        total_prompt_tokens: total_prompt,
        total_completion_tokens: total_completion,
        total_requests: items.len(),
        period_cny,
        period_tokens,
        is_period_aggregate,
    }
}

async fn fetch_probe_subscription(
    client: &reqwest::Client,
    sub_url: &str,
    bearer: &HeaderValue,
) -> Option<f64> {
    let resp = client
        .get(sub_url)
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "identity")
        .header(AUTHORIZATION, bearer.clone())
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_probe_subscription_response(status, &body)
}

fn resolve_probe_billing(sub_limit: Option<f64>, usage: Option<f64>) -> (f64, f64, bool) {
    match sub_limit {
        Some(limit) if limit >= 100_000_000.0 => (limit, usage.unwrap_or(0.0), true),
        Some(limit) => match usage {
            Some(u) => (limit, u, true),
            None => (limit, 0.0, false),
        },
        None => (0.0, 0.0, false),
    }
}

pub(crate) fn parse_probe_usage_response(status: u16, body: &str) -> Option<f64> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("success") == Some(&Value::Bool(false)) || json.get("error").is_some() {
        return None;
    }
    // OpenAI / new-api billing usage 单位为美分（cents）
    let total_cents = json.get("total_usage").and_then(coerce_f64)?;
    if !total_cents.is_finite() || total_cents < 0.0 {
        return None;
    }
    Some((total_cents / 100.0 * 10_000.0).round() / 10_000.0)
}

async fn fetch_probe_usage(
    client: &reqwest::Client,
    usage_url: &str,
    bearer: &HeaderValue,
) -> Option<f64> {
    let resp = client
        .get(usage_url)
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "identity")
        .header(AUTHORIZATION, bearer.clone())
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .ok()?;
    let (status, _headers, body) = read_response_text(resp).await.ok()?;
    parse_probe_usage_response(status, &body)
}

/// 校验 `/v1/models` 响应体：必须为 2xx 合法 JSON、`success != false`、无 `error` 且包含 `data` 数组。
pub(crate) fn parse_probe_models_response(
    status: u16,
    body: &str,
    active_secrets: &[&str],
) -> Result<Vec<String>, String> {
    if !(200..300).contains(&status) {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|j| {
                j.pointer("/error/message")
                    .or_else(|| j.get("message"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|raw| sanitize_upstream_text(raw, active_secrets))
            })
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(detail);
    }
    let json = serde_json::from_str::<Value>(body)
        .map_err(|_| "响应非有效 JSON（可能为网关错误页或登录页）".to_string())?;
    if json.get("success") == Some(&Value::Bool(false)) {
        let detail = json
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| sanitize_upstream_text(raw, active_secrets))
            .unwrap_or_else(|| "服务端返回 success=false".to_string());
        return Err(detail);
    }
    if let Some(err_val) = json.get("error") {
        let detail = err_val
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| err_val.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| sanitize_upstream_text(raw, active_secrets))
            .unwrap_or_else(|| "服务端返回 error 字段".to_string());
        return Err(detail);
    }
    let Some(arr) = json.get("data").and_then(Value::as_array) else {
        return Err("响应缺少 data 模型数组".to_string());
    };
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

/// 校验 `/v1/dashboard/billing/subscription` 响应体：必须为 2xx 合法 JSON、`success != false`、
/// 无 `error` 且包含数值型 `hard_limit_usd`/`system_hard_limit_usd` 或布尔型 `has_payment_method`。
pub(crate) fn parse_probe_subscription_response(status: u16, body: &str) -> Option<f64> {
    if !(200..300).contains(&status) {
        return None;
    }
    let json = serde_json::from_str::<Value>(body).ok()?;
    if json.get("success") == Some(&Value::Bool(false)) || json.get("error").is_some() {
        return None;
    }
    let has_numeric_limit = json
        .get("hard_limit_usd")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .is_some()
        || json
            .get("system_hard_limit_usd")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .is_some();
    let has_payment_method = json
        .get("has_payment_method")
        .and_then(Value::as_bool)
        .is_some();
    if !has_numeric_limit && !has_payment_method {
        return None;
    }
    Some(f64_field(
        &json,
        &["hard_limit_usd", "system_hard_limit_usd"],
    ))
}

struct SubFetchOutcome<T> {
    data: T,
    unauthorized: bool,
    cookie_deltas: CookieDeltas,
}

/// 判断 200 OK JSON 业务响应体（`success == false`）是否表示鉴权失效（如未登录 / Token 过期）。
pub(crate) fn is_json_auth_error(json: &Value) -> bool {
    if json.get("success") != Some(&Value::Bool(false)) {
        return false;
    }
    let msg = json
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let code = json.get("code").and_then(Value::as_str).unwrap_or_default();
    let combined_lower = format!("{msg} {code}").to_ascii_lowercase();
    msg.contains("未登录")
        || msg.contains("无权")
        || msg.contains("过期")
        || msg.contains("重新登录")
        || combined_lower.contains("unauthorized")
        || combined_lower.contains("token")
        || combined_lower.contains("invalid access")
        || combined_lower.contains("expired")
}

async fn fetch_pricing_payload(
    url: &str,
    auth: Option<&ZhudongAuth>,
) -> SubFetchOutcome<Option<Value>> {
    let Ok((resp, _)) = send_with_resilient_client(url, RetryPolicy::Idempotent, |client| {
        Ok(auth
            .and_then(|a| {
                a.apply_headers(client.get(url).timeout(Duration::from_secs(12)))
                    .ok()
            })
            .unwrap_or_else(|| {
                client
                    .get(url)
                    .header(ACCEPT, "application/json")
                    .header(ACCEPT_ENCODING, "identity")
                    .timeout(Duration::from_secs(12))
            }))
    })
    .await
    else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    let Ok((status, headers, body)) = read_response_text(resp).await else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if status == 401 {
        return SubFetchOutcome {
            data: None,
            unauthorized: true,
            cookie_deltas: Vec::new(),
        };
    }
    if !(200..300).contains(&status) {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    }
    let Ok(json) = serde_json::from_str::<Value>(&body) else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if json.get("success") == Some(&Value::Bool(false)) {
        return SubFetchOutcome {
            data: None,
            unauthorized: is_json_auth_error(&json),
            cookie_deltas: Vec::new(),
        };
    }
    let cookie_deltas = auth
        .map(|a| extract_deltas_for_auth(a, &headers))
        .unwrap_or_default();
    SubFetchOutcome {
        data: Some(json),
        unauthorized: false,
        cookie_deltas,
    }
}

async fn fetch_usable_groups(
    url: &str,
    auth: Option<&ZhudongAuth>,
) -> SubFetchOutcome<Option<HashMap<String, (Option<f64>, String)>>> {
    let Some(a) = auth else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    let Ok((resp, _)) = send_with_resilient_client(url, RetryPolicy::Idempotent, |client| {
        a.apply_headers(client.get(url).timeout(Duration::from_secs(8)))
    })
    .await
    else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    let Ok((status, headers, body)) = read_response_text(resp).await else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if status == 401 {
        return SubFetchOutcome {
            data: None,
            unauthorized: true,
            cookie_deltas: Vec::new(),
        };
    }
    if !(200..300).contains(&status) {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    }
    let Ok(json) = serde_json::from_str::<Value>(&body) else {
        return SubFetchOutcome {
            data: None,
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if json.get("success") == Some(&Value::Bool(false)) {
        return SubFetchOutcome {
            data: None,
            unauthorized: is_json_auth_error(&json),
            cookie_deltas: Vec::new(),
        };
    }
    let cookie_deltas = extract_deltas_for_auth(a, &headers);
    SubFetchOutcome {
        data: json
            .get("data")
            .and_then(Value::as_object)
            .and_then(parse_usable_groups_map),
        unauthorized: false,
        cookie_deltas,
    }
}

async fn fetch_user_models(url: &str, auth: Option<&ZhudongAuth>) -> SubFetchOutcome<Vec<String>> {
    let Some(a) = auth else {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    let Ok((resp, _)) = send_with_resilient_client(url, RetryPolicy::Idempotent, |client| {
        a.apply_headers(client.get(url).timeout(Duration::from_secs(8)))
    })
    .await
    else {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    let Ok((status, headers, body)) = read_response_text(resp).await else {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if status == 401 {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: true,
            cookie_deltas: Vec::new(),
        };
    }
    if !(200..300).contains(&status) {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    }
    let Ok(json) = serde_json::from_str::<Value>(&body) else {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: false,
            cookie_deltas: Vec::new(),
        };
    };
    if json.get("success") == Some(&Value::Bool(false)) {
        return SubFetchOutcome {
            data: Vec::new(),
            unauthorized: is_json_auth_error(&json),
            cookie_deltas: Vec::new(),
        };
    }
    let cookie_deltas = extract_deltas_for_auth(a, &headers);
    SubFetchOutcome {
        data: json
            .get("data")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        unauthorized: false,
        cookie_deltas,
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn extract_first_tier_body(expr: &str) -> Option<&str> {
    static RE_TIER_OPEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?-u:\b)tier\s*\(").expect("valid tier open regex"));

    let mat = RE_TIER_OPEN.find(expr)?;
    let rest = &expr[mat.end()..];
    let mut depth: usize = 1;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut args_end: Option<usize> = None;

    for (idx, ch) in rest.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    args_end = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }

    let inner = &rest[..args_end?];
    let trimmed = inner.trim_start();
    let mut chars = trimmed.char_indices();
    if let Some((_, first_ch)) = chars.next() {
        if first_ch == '"' || first_ch == '\'' {
            let mut esc = false;
            let mut after_quote_idx: Option<usize> = None;
            for (idx, ch) in chars {
                if esc {
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == first_ch {
                    after_quote_idx = Some(idx + ch.len_utf8());
                    break;
                }
            }
            if let Some(after) = after_quote_idx {
                let tail = trimmed[after..].trim_start();
                return Some(tail.strip_prefix(',').unwrap_or(tail).trim());
            }
        }
    }
    if let Some((_, rhs)) = trimmed.split_once(',') {
        Some(rhs.trim())
    } else {
        Some(trimmed)
    }
}

/// 从 new-api `tiered_expr` 阶梯计费表达式提取首个 `tier("...", <body>)` 标准档的
/// 1.0x 基准输入价、输出价及可选缓存读取价（单位：¥ / 1M tokens）。
pub(crate) fn parse_tiered_expr_prices(expr: &str) -> Option<(f64, f64, Option<f64>)> {
    static RE_P: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)p\s*\*\s*(\d+(?:\.\d+)?|\.\d+)").expect("valid p coeff regex")
    });
    static RE_P_REV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(\d+(?:\.\d+)?|\.\d+)\s*\*\s*p(?-u:\b)").expect("valid rev p coeff regex")
    });
    static RE_C: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)c\s*\*\s*(\d+(?:\.\d+)?|\.\d+)").expect("valid c coeff regex")
    });
    static RE_C_REV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(\d+(?:\.\d+)?|\.\d+)\s*\*\s*c(?-u:\b)").expect("valid rev c coeff regex")
    });
    static RE_CR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)cr\s*\*\s*(\d+(?:\.\d+)?|\.\d+)").expect("valid cr coeff regex")
    });
    static RE_CR_REV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(\d+(?:\.\d+)?|\.\d+)\s*\*\s*cr(?-u:\b)").expect("valid rev cr coeff regex")
    });

    let body = extract_first_tier_body(expr)?;
    let extract = |primary: &Regex, fallback: &Regex| -> Option<f64> {
        primary
            .captures(body)
            .or_else(|| fallback.captures(body))
            .and_then(|caps| caps.get(1))
            .and_then(|m| m.as_str().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
    };

    let inp = extract(&RE_P, &RE_P_REV)?;
    let out = extract(&RE_C, &RE_C_REV).unwrap_or(inp);
    let cr = extract(&RE_CR, &RE_CR_REV);
    Some((inp, out, cr))
}

fn parse_usable_groups_map(
    obj: &serde_json::Map<String, Value>,
) -> Option<HashMap<String, (Option<f64>, String)>> {
    let mut map = HashMap::new();
    for (name, val) in obj {
        if name.trim().is_empty() {
            continue;
        }
        let entry = if let Some(desc) = val.as_str() {
            (None, desc.trim().to_string())
        } else if val.is_object() {
            let ratio = val
                .get("ratio")
                .and_then(coerce_f64)
                .filter(|r| r.is_finite() && *r >= 0.0);
            let desc = str_field(val, &["desc", "description"]).trim().to_string();
            (ratio, desc)
        } else if let Some(ratio) = coerce_f64(val).filter(|r| r.is_finite() && *r >= 0.0) {
            (Some(ratio), String::new())
        } else if val.as_bool() == Some(false) {
            continue;
        } else {
            (None, String::new())
        };
        map.insert(name.clone(), entry);
    }
    if map.is_empty() {
        None
    } else {
        Some(map)
    }
}

fn resolve_group_ratio_and_label(
    name: &str,
    live_ratio: Option<f64>,
    fb: Option<&ZhudongGroupInfo>,
) -> (f64, String) {
    match live_ratio.filter(|r| r.is_finite() && *r >= 0.0) {
        Some(r) => {
            if r == 0.0 {
                return (0.0, "套餐计费".to_string());
            }
            let label = if name == "deepseek官key" {
                if (r - 0.35).abs() < 1e-6 {
                    "0.35x 低谷 / 0.7x 高峰".to_string()
                } else if (r - 0.70).abs() < 1e-6 {
                    "0.70x 高峰 / 0.35x 低谷".to_string()
                } else {
                    format!("{r:.2}x")
                }
            } else {
                fb.filter(|g| {
                    g.ratio > 0.0 && (g.ratio - r).abs() < 1e-6 && !g.ratio_label.is_empty()
                })
                .map(|g| g.ratio_label.clone())
                .unwrap_or_else(|| format!("{r:.2}x"))
            };
            (r, label)
        }
        None => {
            let effective_ratio = fb.map(|g| g.ratio).unwrap_or(1.0);
            let label = fb
                .map(|g| g.ratio_label.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if effective_ratio == 0.0 {
                        "套餐计费".to_string()
                    } else {
                        format!("{effective_ratio:.2}x")
                    }
                });
            (effective_ratio, label)
        }
    }
}

fn normalize_live_vendor_name(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "moonshot" | "moonshot ai" | "moonshot kimi" => "Moonshot Kimi".to_string(),
        "zhipu" | "zhipuai" | "zhipu ai" | "glm" => "智谱 GLM".to_string(),
        "anthropic" => "Anthropic".to_string(),
        "openai" => "OpenAI".to_string(),
        "deepseek" => "DeepSeek".to_string(),
        "minimax" => "MiniMax".to_string(),
        "google" => "Google".to_string(),
        "xai" => "xAI".to_string(),
        _ if trimmed == "智谱" || trimmed == "智谱AI" || trimmed == "智谱 GLM" => {
            "智谱 GLM".to_string()
        }
        _ => trimmed.to_string(),
    }
}

fn parse_vendors_map(pricing_json: &Value) -> HashMap<i64, String> {
    let mut map = HashMap::new();
    let Some(arr) = pricing_json
        .get("vendors")
        .or_else(|| pricing_json.pointer("/data/vendors"))
        .and_then(Value::as_array)
    else {
        return map;
    };
    for v in arr {
        let id = i64_field(v, &["id"]);
        let name = str_field(v, &["name"]);
        if id != 0 && !name.trim().is_empty() {
            map.insert(id, normalize_live_vendor_name(&name));
        }
    }
    map
}

fn infer_protocol_from_endpoints(item: &Value, model_id: &str) -> String {
    if let Some(arr) = item
        .get("supported_endpoint_types")
        .or_else(|| item.get("supportedEndpointTypes"))
        .and_then(Value::as_array)
    {
        let types: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if !types.is_empty() {
            let has = |needle: &str| types.iter().any(|t| t == needle);
            if has("image-generation")
                || has("openai-image")
                || has("dalle")
                || types.iter().any(|t| t.contains("image"))
            {
                return "OpenAI Images".to_string();
            }
            let has_anthropic = has("anthropic");
            let has_openai_chat = has("openai");
            let has_openai_resp = has("openai-response") || has("openai-responses");
            let has_gemini = has("gemini");
            if has_anthropic && (has_openai_chat || has_openai_resp) {
                return "Anthropic / OpenAI".to_string();
            }
            if has_anthropic {
                return "Anthropic".to_string();
            }
            if has_openai_resp {
                return "OpenAI Chat / Responses".to_string();
            }
            if has_gemini && !has_openai_chat {
                return "Gemini Native".to_string();
            }
            if has_openai_chat {
                return "OpenAI Chat".to_string();
            }
        }
    }

    let lower = model_id.to_ascii_lowercase();
    if lower.starts_with("claude") {
        "Anthropic / OpenAI".to_string()
    } else if lower.starts_with("gpt-image") {
        "OpenAI Images".to_string()
    } else {
        "OpenAI Chat".to_string()
    }
}

fn fallback_with_usable_groups(
    usable_groups: Option<&HashMap<String, (Option<f64>, String)>>,
) -> ZhudongPricingSnapshot {
    let mut snap = fallback_pricing_snapshot();
    if let Some(ug) = usable_groups {
        let mut seen = std::collections::HashSet::new();
        for g in &mut snap.groups {
            seen.insert(g.name.clone());
            if let Some((ratio, desc)) = ug.get(&g.name) {
                let (effective_ratio, ratio_label) =
                    resolve_group_ratio_and_label(&g.name, *ratio, Some(g));
                g.ratio = effective_ratio;
                g.ratio_label = ratio_label;
                if !desc.is_empty() {
                    g.description = desc.clone();
                }
                g.usable = true;
            } else {
                g.usable = false;
            }
        }
        let mut extra_names: Vec<&String> = ug
            .keys()
            .filter(|name| !name.trim().is_empty() && !seen.contains(*name))
            .collect();
        extra_names.sort();
        for name in extra_names {
            let (ratio, desc) = &ug[name];
            let (effective_ratio, ratio_label) = resolve_group_ratio_and_label(name, *ratio, None);
            snap.groups.push(ZhudongGroupInfo {
                name: name.clone(),
                ratio: effective_ratio,
                ratio_label,
                description: desc.clone(),
                highlight: false,
                usable: true,
            });
        }
    }
    snap
}

/// 将在线 `/api/pricing` 数据与 19 分组 / 40 模型兜底合并（纯函数，便于单测）
pub fn merge_pricing_snapshot(
    live_pricing: Option<&Value>,
    usable_groups: Option<&HashMap<String, (Option<f64>, String)>>,
    user_models: &[String],
) -> ZhudongPricingSnapshot {
    let fallback_group_list = fallback_groups();
    let fallback_model_list = fallback_models();

    let Some(pricing_json) = live_pricing else {
        // 即使 /api/pricing 返回 401，若用户已登录拿到了 self/groups，仍同步可用态并追加新分组
        return fallback_with_usable_groups(usable_groups);
    };

    if pricing_json.get("success").and_then(Value::as_bool) == Some(false) {
        return fallback_with_usable_groups(usable_groups);
    }

    let fallback_group_map: HashMap<String, ZhudongGroupInfo> = fallback_group_list
        .iter()
        .cloned()
        .map(|g| (g.name.clone(), g))
        .collect();
    let fallback_model_map: HashMap<String, ZhudongModelInfo> = fallback_model_list
        .iter()
        .cloned()
        .map(|m| (m.id.clone(), m))
        .collect();
    let vendor_map = parse_vendors_map(pricing_json);

    // 提取 /api/pricing 返回的 usable_group（当 /api/user/self/groups 存在时以用户专属分组优先）
    let pricing_usable_groups = pricing_json
        .get("usable_group")
        .or_else(|| pricing_json.pointer("/data/usable_group"))
        .and_then(Value::as_object)
        .and_then(parse_usable_groups_map);
    let effective_usable = usable_groups.or(pricing_usable_groups.as_ref());

    // 解析 group_ratio
    let mut groups: Vec<ZhudongGroupInfo> = Vec::new();
    let mut seen_groups = std::collections::HashSet::new();

    if let Some(group_ratio_obj) = pricing_json
        .get("group_ratio")
        .or_else(|| pricing_json.pointer("/data/group_ratio"))
        .and_then(Value::as_object)
    {
        for (name, val) in group_ratio_obj {
            if name.trim().is_empty() {
                continue;
            }
            let raw_group_ratio = coerce_f64(val).filter(|r| r.is_finite() && *r >= 0.0);
            let fb = fallback_group_map.get(name);
            let ug_entry = effective_usable.and_then(|ug| ug.get(name));
            let ug_ratio = ug_entry
                .and_then(|(r, _)| *r)
                .filter(|r| r.is_finite() && *r >= 0.0);
            let live_ratio = ug_ratio.or(raw_group_ratio);
            let (effective_ratio, ratio_label) =
                resolve_group_ratio_and_label(name, live_ratio, fb);
            let description = ug_entry
                .map(|(_, d)| d.clone())
                .filter(|d| !d.is_empty())
                .or_else(|| fb.map(|g| g.description.clone()))
                .unwrap_or_default();
            groups.push(ZhudongGroupInfo {
                name: name.clone(),
                ratio: effective_ratio,
                ratio_label,
                description,
                highlight: fb.map(|g| g.highlight).unwrap_or(false),
                usable: effective_usable
                    .map(|ug| ug.contains_key(name))
                    .unwrap_or(true),
            });
            seen_groups.insert(name.clone());
        }
    }

    // 补充 effective_usable 中存在但 group_ratio 未列出的分组
    if let Some(ug) = effective_usable {
        let mut extra_names: Vec<&String> = ug.keys().collect();
        extra_names.sort();
        for name in extra_names {
            if name.trim().is_empty() {
                continue;
            }
            let (ratio, desc) = &ug[name];
            if seen_groups.insert(name.clone()) {
                let fb = fallback_group_map.get(name);
                let (effective_ratio, ratio_label) =
                    resolve_group_ratio_and_label(name, *ratio, fb);
                groups.push(ZhudongGroupInfo {
                    name: name.clone(),
                    ratio: effective_ratio,
                    ratio_label,
                    description: if !desc.is_empty() {
                        desc.clone()
                    } else {
                        fb.map(|g| g.description.clone()).unwrap_or_default()
                    },
                    highlight: fb.map(|g| g.highlight).unwrap_or(false),
                    usable: true,
                });
            }
        }
    }

    // 若在线未返回任何分组，则回填权威 19 分组
    if groups.is_empty() {
        groups = fallback_group_list;
    }

    // 解析 data 模型数组（new-api `/api/pricing` 返回 `{ data: [ { model_name, quota_type, model_ratio, model_price, completion_ratio, billing_expr, enable_groups, ... } ], group_ratio: {...}, vendors: [...] }`）
    let mut models: Vec<ZhudongModelInfo> = Vec::new();
    let mut seen_models = std::collections::HashSet::new();
    let live_data_arr = pricing_json.get("data").and_then(Value::as_array);
    let has_live_data = live_data_arr.is_some_and(|arr| !arr.is_empty());

    if let Some(arr) = live_data_arr {
        for item in arr {
            let id = str_field(item, &["model_name", "modelName", "id"]);
            if id.is_empty() || !seen_models.insert(id.clone()) {
                continue;
            }
            let fb = fallback_model_map.get(&id);
            let enable_groups: Vec<String> = match item
                .get("enable_groups")
                .or_else(|| item.get("enableGroups"))
                .and_then(Value::as_array)
            {
                Some(g_arr) => {
                    let mut live_groups: Vec<String> = g_arr
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string)
                        .collect();
                    if let Some(ug) = effective_usable {
                        live_groups.retain(|g| ug.contains_key(g));
                    }
                    if live_groups.is_empty() {
                        continue;
                    }
                    live_groups
                }
                None => {
                    let mut fallback_g = fb
                        .map(|m| m.groups.clone())
                        .unwrap_or_else(|| vec!["default".to_string()]);
                    if let Some(ug) = effective_usable {
                        fallback_g.retain(|g| ug.contains_key(g));
                        if fallback_g.is_empty() {
                            continue;
                        }
                    }
                    fallback_g
                }
            };

            let quota_type = i64_field(item, &["quota_type", "quotaType"]);
            let raw_model_ratio = item
                .get("model_ratio")
                .or_else(|| item.get("modelRatio"))
                .and_then(coerce_f64)
                .filter(|v| v.is_finite() && *v >= 0.0);
            let raw_model_price = item
                .get("model_price")
                .or_else(|| item.get("modelPrice"))
                .and_then(coerce_f64)
                .filter(|v| v.is_finite() && *v >= 0.0);
            let base_completion_ratio = {
                let r = f64_field(item, &["completion_ratio", "completionRatio"]);
                if r > 0.0 {
                    r
                } else {
                    fb.map(|m| m.completion_ratio).unwrap_or(1.0)
                }
            };
            let billing_expr = str_field(item, &["billing_expr", "billingExpr"]);
            let parsed_expr = if !billing_expr.trim().is_empty() {
                parse_tiered_expr_prices(&billing_expr)
            } else {
                None
            };

            let (
                billing_type,
                input_price_cny,
                output_price_cny,
                cache_read_price_cny,
                model_ratio,
                completion_ratio,
            ) = if quota_type == 1
                || (parsed_expr.is_none()
                    && raw_model_ratio.unwrap_or(0.0) <= 0.0
                    && raw_model_price.unwrap_or(0.0) > 0.0)
            {
                let price =
                    raw_model_price.unwrap_or_else(|| fb.map(|m| m.input_price_cny).unwrap_or(0.0));
                (
                    "per_call".to_string(),
                    price,
                    0.0,
                    None,
                    raw_model_ratio.unwrap_or(0.0),
                    base_completion_ratio,
                )
            } else if let Some((p, c, cr)) = parsed_expr {
                let inp = round4(p);
                let out = round4(c);
                let norm_mr = round4(inp / 2.0);
                let norm_cr = if inp > 0.0 { round2(out / inp) } else { 1.0 };
                (
                    "token".to_string(),
                    inp,
                    out,
                    cr.map(round4),
                    norm_mr,
                    norm_cr,
                )
            } else {
                // new-api 标准公式：基准 ¥2 / 1M tokens * model_ratio（保留显式 0.0 免费模型）
                let (inp, out, mr) = if let Some(mr) = raw_model_ratio {
                    let inp = round4(mr * 2.0);
                    let out = round4(inp * base_completion_ratio);
                    (inp, out, mr)
                } else {
                    let inp = fb.map(|m| m.input_price_cny).unwrap_or(0.0);
                    let out = fb.map(|m| m.output_price_cny).unwrap_or(0.0);
                    (inp, out, fb.map(|m| m.model_ratio).unwrap_or(0.0))
                };
                let cache_ratio = f64_field(item, &["cache_ratio", "cacheRatio"]);
                let cache_read = if cache_ratio > 0.0 {
                    Some(round4(inp * cache_ratio))
                } else {
                    None
                };
                (
                    "token".to_string(),
                    inp,
                    out,
                    cache_read,
                    mr,
                    base_completion_ratio,
                )
            };

            let live_vendor = item
                .get("vendor_id")
                .or_else(|| item.get("vendorId"))
                .and_then(coerce_i64)
                .and_then(|vid| vendor_map.get(&vid))
                .cloned();
            let vendor = live_vendor
                .or_else(|| fb.map(|m| m.vendor.clone()))
                .unwrap_or_else(|| infer_vendor(&id));
            let protocol = fb
                .map(|m| m.protocol.clone())
                .unwrap_or_else(|| infer_protocol_from_endpoints(item, &id));
            let tag = fb.map(|m| m.tag.clone()).unwrap_or_default();
            let description = {
                let live_desc = str_field(item, &["description"]).trim().to_string();
                if !live_desc.is_empty() {
                    live_desc
                } else {
                    fb.map(|m| m.description.clone()).unwrap_or_default()
                }
            };

            models.push(ZhudongModelInfo {
                id,
                vendor,
                protocol,
                groups: enable_groups,
                billing_type,
                input_price_cny,
                output_price_cny,
                model_ratio,
                completion_ratio,
                tag,
                description,
                cache_read_price_cny,
            });
        }
    }

    // 补充 /api/user/models 返回但 /api/pricing 未涵盖的模型
    for model_id in user_models {
        if !model_id.is_empty() && seen_models.insert(model_id.clone()) {
            if let Some(fb) = fallback_model_map.get(model_id) {
                let mut model = fb.clone();
                if let Some(ug) = effective_usable {
                    model.groups.retain(|g| ug.contains_key(g));
                    if model.groups.is_empty() {
                        if ug.contains_key("default") {
                            model.groups.push("default".to_string());
                        } else {
                            continue;
                        }
                    }
                }
                models.push(model);
            } else {
                let default_groups = if let Some(ug) = effective_usable {
                    if ug.contains_key("default") {
                        vec!["default".to_string()]
                    } else {
                        continue;
                    }
                } else {
                    vec!["default".to_string()]
                };
                models.push(ZhudongModelInfo {
                    id: model_id.clone(),
                    vendor: infer_vendor(model_id),
                    protocol: "OpenAI Chat".to_string(),
                    groups: default_groups,
                    billing_type: "token".to_string(),
                    input_price_cny: 0.0,
                    output_price_cny: 0.0,
                    model_ratio: 0.0,
                    completion_ratio: 1.0,
                    tag: String::new(),
                    description: String::new(),
                    cache_read_price_cny: None,
                });
            }
        }
    }

    if models.is_empty() {
        return fallback_with_usable_groups(effective_usable);
    }

    // 在线 data 非空时，隐藏无描述、无模型且不在权威兜底目录中的空占位分组（如 "测试": ""）
    if has_live_data {
        groups.retain(|g| {
            let has_any_model = models
                .iter()
                .any(|m| m.groups.iter().any(|mg| mg == &g.name));
            !(g.description.trim().is_empty()
                && !has_any_model
                && !fallback_group_map.contains_key(&g.name))
        });
    }

    // 对 ratio == 1.0 且标签仍为默认 "1.00x"、且旗下全部在线模型均为按次计费的新分组动态补齐按次标签
    for g in &mut groups {
        if (g.ratio - 1.0).abs() < 1e-6 && g.ratio_label == "1.00x" {
            let group_models: Vec<&ZhudongModelInfo> = models
                .iter()
                .filter(|m| m.groups.iter().any(|mg| mg == &g.name))
                .collect();
            if !group_models.is_empty() && group_models.iter().all(|m| m.billing_type == "per_call")
            {
                if group_models.len() == 1 && group_models[0].input_price_cny > 0.0 {
                    g.ratio_label = format!("按次 ¥{}", group_models[0].input_price_cny);
                } else {
                    g.ratio_label = "按次计费".to_string();
                }
            }
        }
    }

    ZhudongPricingSnapshot {
        source: "live".to_string(),
        groups,
        models,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_set_cookies_updates_and_preserves_existing_cookies() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("session=new_sess_456; Path=/; HttpOnly; Secure"),
        );
        headers.append(SET_COOKIE, HeaderValue::from_static("theme=ivory; Path=/"));

        let merged = merge_set_cookies("session=old_123; lang=zh", &headers).unwrap();
        let parsed = parse_cookie_header(&merged);
        assert_eq!(
            parsed.get("session").map(String::as_str),
            Some("new_sess_456")
        );
        assert_eq!(parsed.get("lang").map(String::as_str), Some("zh"));
        assert_eq!(parsed.get("theme").map(String::as_str), Some("ivory"));
    }

    #[test]
    fn compact_cookie_header_prioritizes_session_cookies_under_budget() {
        let mut cookies = vec![
            ("session".to_string(), "sess_abc123".to_string()),
            ("cf_clearance".to_string(), "cf_xyz".to_string()),
        ];
        for i in 0..40 {
            cookies.push((format!("analytics_{i}"), "x".repeat(80)));
        }
        let compact = compact_cookie_header(&cookies, 512);
        assert!(compact.len() <= 512);
        assert!(compact.contains("session=sess_abc123"));
        assert!(compact.contains("cf_clearance=cf_xyz"));
    }

    #[test]
    fn merge_pricing_snapshot_falls_back_when_live_absent_or_unauth() {
        let snap = merge_pricing_snapshot(None, None, &[]);
        assert_eq!(snap.source, "fallback");
        assert_eq!(snap.groups.len(), 19);
        assert_eq!(snap.models.len(), 40);

        let unauth = json!({ "success": false, "message": "无权进行此操作，未登录" });
        let snap2 = merge_pricing_snapshot(Some(&unauth), None, &[]);
        assert_eq!(snap2.source, "fallback");
        assert_eq!(snap2.groups.len(), 19);
    }

    #[test]
    fn build_clear_model_limits_payload_preserves_fields_and_strips_key() {
        let existing = json!({
            "id": 42,
            "name": "重型科研测试密钥",
            "key": "sk-test**********9999",
            "status": 1,
            "expired_time": -1,
            "remain_quota": 0,
            "unlimited_quota": true,
            "model_limits_enabled": true,
            "model_limits": "deepseek-v4.1-flash,deepseek-v4-pro",
            "allow_ips": "1.2.3.4",
            "group": "诛冬重型科研",
            "cross_group_retry": false
        });
        let payload = build_clear_model_limits_payload(&existing, 42).unwrap();
        assert_eq!(payload["id"], 42);
        assert_eq!(payload["name"], "重型科研测试密钥");
        assert_eq!(payload["group"], "诛冬重型科研");
        assert_eq!(payload["unlimited_quota"], true);
        assert_eq!(payload["allow_ips"], "1.2.3.4");
        assert_eq!(payload["model_limits_enabled"], false);
        assert_eq!(payload["model_limits"], "");
        assert!(payload.get("key").is_none());

        assert!(build_clear_model_limits_payload(&existing, 99999).is_err());
        assert!(build_clear_model_limits_payload(&json!(null), 42).is_err());
    }

    #[test]
    fn merge_pricing_snapshot_merges_live_payload_with_fallback_metadata() {
        let live = json!({
            "success": true,
            "group_ratio": {
                "deepseek": 0.12,
                "Claude Code官方纯血max-可外接": 1.38
            },
            "data": [
                {
                    "model_name": "claude-sonnet-5-5",
                    "quota_type": 0,
                    "model_ratio": 0.32,
                    "completion_ratio": 5.0,
                    "enable_groups": ["Claude Code官方纯血max-可外接"]
                },
                {
                    "model_name": "gpt-image-2.6-sunburst",
                    "quota_type": 1,
                    "model_price": 0.0635,
                    "enable_groups": ["GPT生图"]
                }
            ]
        });
        let snap = merge_pricing_snapshot(Some(&live), None, &[]);
        assert_eq!(snap.source, "live");
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.models.len(), 2);
        let sonnet = snap
            .models
            .iter()
            .find(|m| m.id == "claude-sonnet-5-5")
            .unwrap();
        assert_eq!(sonnet.vendor, "Anthropic");
        assert_eq!(sonnet.tag, "热门");
        assert!((sonnet.input_price_cny - 0.64).abs() < 1e-6);
        assert!((sonnet.output_price_cny - 3.2).abs() < 1e-6);
    }

    #[test]
    fn cookie_helpers_filter_non_ascii_and_enforce_2400b_budget() {
        let pairs = vec![
            ("session".to_string(), "ok_ascii_123".to_string()),
            ("bad_utf8".to_string(), "中文值".to_string()),
            ("bad_crlf".to_string(), "val\r\nX-Inject: 1".to_string()),
        ];
        let compact = compact_cookie_header(&pairs, MAX_STORED_COOKIE_BYTES);
        assert_eq!(compact, "session=ok_ascii_123");
        assert!(HeaderValue::from_str(&compact).is_ok());

        let parsed = parse_cookie_header("session=abc; nick=用户; valid=1");
        assert_eq!(parsed.get("session").map(String::as_str), Some("abc"));
        assert_eq!(parsed.get("valid").map(String::as_str), Some("1"));
        assert!(!parsed.contains_key("nick"));

        // merge_set_cookies enforces <= 2400B compaction
        let mut headers = HeaderMap::new();
        for i in 0..45 {
            let header = format!("noise_{i}={}; Path=/", "a".repeat(80));
            headers.append(SET_COOKIE, HeaderValue::from_str(&header).unwrap());
        }
        let merged = merge_set_cookies("session=keep_me", &headers).unwrap();
        assert!(merged.len() <= MAX_STORED_COOKIE_BYTES);
        assert!(merged.contains("session=keep_me"));
        assert!(HeaderValue::from_str(&merged).is_ok());
    }

    #[test]
    fn probe_api_key_parsers_reject_html_and_error_envelopes() {
        assert!(parse_probe_models_response(200, "<html><body>Login</body></html>", &[]).is_err());
        assert!(
            parse_probe_models_response(200, r#"{"success":false,"message":"bad key"}"#, &[])
                .is_err()
        );
        assert!(
            parse_probe_models_response(200, r#"{"error":{"message":"invalid"}}"#, &[]).is_err()
        );
        assert!(parse_probe_models_response(200, r#"{"object":"list"}"#, &[]).is_err());
        let ok = parse_probe_models_response(
            200,
            r#"{"object":"list","data":[{"id":"gpt-6.2-sol"},{"id":"claude-sonnet-5-5"}]}"#,
            &[],
        )
        .unwrap();
        assert_eq!(ok, vec!["claude-sonnet-5-5", "gpt-6.2-sol"]);

        assert!(parse_probe_subscription_response(200, "<html>error</html>").is_none());
        assert!(parse_probe_subscription_response(200, r#"{"success":false}"#).is_none());
        assert!(parse_probe_subscription_response(200, r#"{"error":"denied"}"#).is_none());
        assert!(parse_probe_subscription_response(200, r#"{}"#).is_none());
        assert_eq!(
            parse_probe_subscription_response(200, r#"{"hard_limit_usd":42.5}"#),
            Some(42.5)
        );
        assert_eq!(
            parse_probe_subscription_response(200, r#"{"has_payment_method":true}"#),
            Some(0.0)
        );
    }

    #[test]
    fn decode_response_bytes_handles_empty_body_and_deflate_variants() {
        use std::io::Write;
        for enc in ["", "gzip", "deflate", "br", "zstd"] {
            assert_eq!(decode_response_bytes(b"", enc).unwrap(), "");
        }

        let payload = br#"{"success":true,"data":[]}"#;

        let mut zlib_enc =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        zlib_enc.write_all(payload).unwrap();
        let zlib_bytes = zlib_enc.finish().unwrap();
        assert_eq!(
            decode_response_bytes(&zlib_bytes, "deflate").unwrap(),
            std::str::from_utf8(payload).unwrap()
        );

        let mut raw_enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        raw_enc.write_all(payload).unwrap();
        let raw_bytes = raw_enc.finish().unwrap();
        assert_eq!(
            decode_response_bytes(&raw_bytes, "deflate").unwrap(),
            std::str::from_utf8(payload).unwrap()
        );
    }

    #[test]
    fn pagination_and_quota_coercion_helpers_handle_edge_cases() {
        assert_eq!(normalize_page_number(None), 1);
        assert_eq!(normalize_page_number(Some(0)), 1);
        assert_eq!(normalize_page_number(Some(1)), 1);
        assert_eq!(normalize_page_number(Some(4)), 4);

        assert_eq!(
            extract_quota_value(Some(&json!(500_000)), &["quota"]),
            500_000
        );
        assert_eq!(
            extract_quota_value(Some(&json!(500_000.0)), &["quota"]),
            500_000
        );
        assert_eq!(
            extract_quota_value(Some(&json!("250000")), &["quota"]),
            250_000
        );
        assert_eq!(
            extract_quota_value(
                Some(&json!({"quota_awarded": "125000.4"})),
                &["quota_awarded", "quota"]
            ),
            125_000
        );
    }

    #[test]
    fn merge_pricing_snapshot_normalizes_ratio_label_and_syncs_fallback_groups() {
        let mut usable = HashMap::new();
        usable.insert(
            "deepseek".to_string(),
            (Some(0.12), "live desc".to_string()),
        );
        usable.insert("vip-new-group".to_string(), (None, "新分组".to_string()));

        // Fallback branch: syncs usable=false for missing groups, overrides description, and appends unknown live group
        let fb_snap = merge_pricing_snapshot(None, Some(&usable), &[]);
        assert_eq!(fb_snap.source, "fallback");
        let ds = fb_snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek")
            .unwrap();
        assert!(ds.usable);
        assert_eq!(ds.description, "live desc");
        let glm = fb_snap.groups.iter().find(|g| g.name == "GLM").unwrap();
        assert!(!glm.usable);
        let vip = fb_snap
            .groups
            .iter()
            .find(|g| g.name == "vip-new-group")
            .unwrap();
        assert!(vip.usable);
        assert!((vip.ratio - 1.0).abs() < 1e-6);
        assert_eq!(vip.ratio_label, "1.00x");

        // Live branch: usable_groups entry with missing ratio (None) normalizes both ratio and ratio_label to 1.00x
        let live = json!({
            "success": true,
            "group_ratio": { "deepseek": 0.12 },
            "data": [
                {
                    "model_name": "deepseek-v4-pro",
                    "quota_type": 0,
                    "model_ratio": 0.54,
                    "completion_ratio": 3.0,
                    "enable_groups": ["deepseek"]
                }
            ]
        });
        let live_snap = merge_pricing_snapshot(Some(&live), Some(&usable), &[]);
        let live_vip = live_snap
            .groups
            .iter()
            .find(|g| g.name == "vip-new-group")
            .unwrap();
        assert!((live_vip.ratio - 1.0).abs() < 1e-6);
        assert_eq!(live_vip.ratio_label, "1.00x");
    }

    #[test]
    fn merge_pricing_snapshot_updates_ratio_label_on_live_change_and_keeps_matching_custom_label() {
        let live = json!({
            "success": true,
            "group_ratio": {
                "deepseek": 0.25,
                "deepseek官key": 0.35
            },
            "usable_group": {
                "deepseek": "DeepSeek 调价分组",
                "deepseek官key": "官方 Key",
                "GLM": { "ratio": 0.30, "desc": "智谱调价" }
            },
            "data": [
                {
                    "model_name": "deepseek-v4-pro",
                    "quota_type": 0,
                    "model_ratio": 0.54,
                    "completion_ratio": 3.0,
                    "enable_groups": ["deepseek", "deepseek官key"]
                }
            ]
        });

        let snap = merge_pricing_snapshot(Some(&live), None, &[]);
        assert_eq!(snap.source, "live");

        let ds = snap.groups.iter().find(|g| g.name == "deepseek").unwrap();
        assert!((ds.ratio - 0.25).abs() < 1e-6);
        assert_eq!(ds.ratio_label, "0.25x");

        let ds_official = snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek官key")
            .unwrap();
        assert!((ds_official.ratio - 0.35).abs() < 1e-6);
        assert_eq!(ds_official.ratio_label, "0.35x 低谷 / 0.7x 高峰");

        let glm = snap.groups.iter().find(|g| g.name == "GLM").unwrap();
        assert!((glm.ratio - 0.30).abs() < 1e-6);
        assert_eq!(glm.ratio_label, "0.30x");
        assert_eq!(glm.description, "智谱调价");

        // Fallback branch via /api/user/self/groups also refreshes ratio_label on ratio change
        let mut usable = HashMap::new();
        usable.insert("deepseek".to_string(), (Some(0.25), String::new()));
        usable.insert("deepseek官key".to_string(), (Some(0.35), String::new()));
        let fb_snap = merge_pricing_snapshot(None, Some(&usable), &[]);
        assert_eq!(fb_snap.source, "fallback");

        let fb_ds = fb_snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek")
            .unwrap();
        assert!(fb_ds.usable);
        assert!((fb_ds.ratio - 0.25).abs() < 1e-6);
        assert_eq!(fb_ds.ratio_label, "0.25x");

        let fb_ds_official = fb_snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek官key")
            .unwrap();
        assert!(fb_ds_official.usable);
        assert!((fb_ds_official.ratio - 0.35).abs() < 1e-6);
        assert_eq!(fb_ds_official.ratio_label, "0.35x 低谷 / 0.7x 高峰");
    }

    #[test]
    fn merge_pricing_snapshot_filters_delisted_groups_from_pricing_and_user_usable_groups() {
        let live = json!({
            "success": true,
            "group_ratio": {
                "deepseek": 0.12,
                "GLM": 0.12,
                "Claude Code官方纯血max-可外接": 1.38
            },
            "usable_group": {
                "": "自动选择",
                "deepseek": "DeepSeek 专线",
                "extra-str-group": "字符串新分组",
                "extra-obj-group": { "ratio": 0.45, "desc": "对象新分组" }
            },
            "data": [
                {
                    "model_name": "glm-5.3",
                    "quota_type": 0,
                    "model_ratio": 0.30,
                    "completion_ratio": 2.0,
                    "enable_groups": ["GLM"]
                },
                {
                    "model_name": "deepseek-v4-pro",
                    "quota_type": 0,
                    "model_ratio": 0.54,
                    "completion_ratio": 3.0,
                    "enable_groups": ["deepseek", "GLM"]
                },
                {
                    "model_name": "claude-sonnet-5-5",
                    "quota_type": 0,
                    "model_ratio": 0.32,
                    "completion_ratio": 5.0,
                    "enable_groups": ["Claude Code官方纯血max-可外接"]
                }
            ]
        });

        // 1. Delisting via pricing_json.usable_group when /api/user/self/groups is absent
        let snap = merge_pricing_snapshot(Some(&live), None, &[]);
        assert_eq!(snap.source, "live");
        assert!(snap.groups.iter().all(|g| !g.name.is_empty()));

        let ds = snap.groups.iter().find(|g| g.name == "deepseek").unwrap();
        assert!(ds.usable);
        assert_eq!(ds.description, "DeepSeek 专线");

        let glm = snap.groups.iter().find(|g| g.name == "GLM").unwrap();
        assert!(!glm.usable);

        let claude_grp = snap
            .groups
            .iter()
            .find(|g| g.name == "Claude Code官方纯血max-可外接")
            .unwrap();
        assert!(!claude_grp.usable);

        let extra_str = snap
            .groups
            .iter()
            .find(|g| g.name == "extra-str-group")
            .unwrap();
        assert!(extra_str.usable);
        assert!((extra_str.ratio - 1.0).abs() < 1e-6);
        assert_eq!(extra_str.ratio_label, "1.00x");
        assert_eq!(extra_str.description, "字符串新分组");

        let extra_obj = snap
            .groups
            .iter()
            .find(|g| g.name == "extra-obj-group")
            .unwrap();
        assert!(extra_obj.usable);
        assert!((extra_obj.ratio - 0.45).abs() < 1e-6);
        assert_eq!(extra_obj.ratio_label, "0.45x");
        assert_eq!(extra_obj.description, "对象新分组");

        assert_eq!(snap.models.len(), 1);
        assert_eq!(snap.models[0].id, "deepseek-v4-pro");
        assert_eq!(snap.models[0].groups, ["deepseek"]);

        // 2. Per-user /api/user/self/groups takes priority over pricing_json.usable_group
        let mut user_usable = HashMap::new();
        user_usable.insert("GLM".to_string(), (Some(0.15), "用户独享智谱".to_string()));
        let user_snap = merge_pricing_snapshot(Some(&live), Some(&user_usable), &[]);
        assert_eq!(user_snap.source, "live");

        let user_ds = user_snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek")
            .unwrap();
        assert!(!user_ds.usable);

        let user_glm = user_snap.groups.iter().find(|g| g.name == "GLM").unwrap();
        assert!(user_glm.usable);
        assert_eq!(user_glm.description, "用户独享智谱");

        let model_ids: Vec<&str> = user_snap.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(model_ids, ["glm-5.3", "deepseek-v4-pro"]);
        assert_eq!(user_snap.models[0].groups, ["GLM"]);
        assert_eq!(user_snap.models[1].groups, ["GLM"]);
    }

    #[test]
    fn merge_pricing_snapshot_skips_empty_enable_groups_without_resurrecting_fallback() {
        let live = json!({
            "success": true,
            "group_ratio": {
                "deepseek": 0.12,
                "Claude Code官方纯血max-可外接": 1.38
            },
            "data": [
                {
                    "model_name": "deepseek-v4-pro",
                    "quota_type": 0,
                    "model_ratio": 0.54,
                    "completion_ratio": 3.0,
                    "enable_groups": ["deepseek"]
                },
                {
                    "model_name": "claude-sonnet-5-5",
                    "quota_type": 0,
                    "model_ratio": 0.32,
                    "completion_ratio": 5.0,
                    "enable_groups": []
                },
                {
                    "model_name": "claude-opus-5-5",
                    "quota_type": 0,
                    "model_ratio": 0.64,
                    "completion_ratio": 5.0
                },
                {
                    "model_name": "custom-null-groups-model",
                    "quota_type": 0,
                    "model_ratio": 0.20,
                    "completion_ratio": 2.0,
                    "enable_groups": null
                }
            ]
        });

        let snap = merge_pricing_snapshot(Some(&live), None, &[]);
        assert_eq!(snap.source, "live");
        assert!(
            !snap.models.iter().any(|m| m.id == "claude-sonnet-5-5"),
            "explicit empty enable_groups must skip disabled model rather than resurrect fallback groups"
        );

        let ds = snap
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4-pro")
            .unwrap();
        assert_eq!(ds.groups, ["deepseek"]);

        let opus = snap
            .models
            .iter()
            .find(|m| m.id == "claude-opus-5-5")
            .unwrap();
        assert_eq!(
            opus.groups,
            [
                "Claude Code官方纯血max-可外接",
                "Claude Kiro 正价满智商",
                "Claude Kiro 科研",
                "default"
            ]
        );

        let custom = snap
            .models
            .iter()
            .find(|m| m.id == "custom-null-groups-model")
            .unwrap();
        assert_eq!(custom.groups, ["default"]);
    }

    #[test]
    fn sanitize_site_url_keeps_only_empty_or_same_host_https() {
        let base = "https://zdai.xyz";
        assert_eq!(sanitize_site_url("", base), "");
        assert_eq!(sanitize_site_url("   ", base), "");
        assert_eq!(
            sanitize_site_url("https://zdai.xyz/wallet", base),
            "https://zdai.xyz/wallet"
        );
        assert_eq!(
            sanitize_site_url("https://ZDAI.XYZ/topup", base),
            "https://ZDAI.XYZ/topup"
        );
        assert_eq!(
            sanitize_site_url("https://zzz.wbzai.cn/wallet", base),
            "https://zdai.xyz/wallet"
        );
        assert_eq!(
            sanitize_site_url("/console/topup", base),
            "https://zdai.xyz/console/topup"
        );
        // Legacy domain must NOT be rewritten onto unrelated custom hosts
        assert_eq!(
            sanitize_site_url("https://zzz.wbzai.cn/wallet", "https://custom.example.com"),
            ""
        );
        for bad in [
            "http://zdai.xyz/wallet",
            "https://evil.example.com/wallet",
            "https://user:pass@zdai.xyz/wallet",
            "//evil.example.com/topup",
            "javascript:alert(1)",
            "file:///etc/passwd",
        ] {
            assert_eq!(sanitize_site_url(bad, base), "", "must clear {bad:?}");
        }
    }

    #[test]
    fn decode_response_bytes_rejects_decompression_bombs_and_f64_rejects_non_finite() {
        use std::io::Write;
        let chunk = vec![b'A'; 1024 * 1024];
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        for _ in 0..33 {
            gz.write_all(&chunk).unwrap();
        }
        let bomb = gz.finish().unwrap();
        let err = decode_response_bytes(&bomb, "gzip").unwrap_err();
        assert!(err.contains("安全体积上限"), "unexpected error: {err}");

        let bad_floats = json!({
            "nan": "NaN",
            "inf": "inf",
            "neg_inf": "-Infinity",
            "ok": "12.5"
        });
        assert!(f64_field(&bad_floats, &["nan"]).abs() < 1e-9);
        assert!(f64_field(&bad_floats, &["inf"]).abs() < 1e-9);
        assert!(f64_field(&bad_floats, &["neg_inf"]).abs() < 1e-9);
        assert!((f64_field(&bad_floats, &["ok"]) - 12.5).abs() < 1e-6);
    }

    #[test]
    fn zhudong_auth_debug_redacts_secrets() {
        let web = ZhudongAuth::WebSession {
            cookie: "new_api_refresh=super-secret-cookie-123".into(),
            access_token: Some("jwt-super-secret-bearer-789".into()),
            user_id: Some(7),
        };
        let web_dbg = format!("{web:?}");
        assert!(!web_dbg.contains("super-secret-cookie-123"));
        assert!(!web_dbg.contains("jwt-super-secret-bearer-789"));
        assert!(web_dbg.contains("[REDACTED]"));
        assert!(web_dbg.contains("7"));
        assert!(web
            .active_secrets()
            .contains(&"jwt-super-secret-bearer-789"));

        let at = ZhudongAuth::AccessToken {
            token: "at-super-secret-token-456".into(),
            user_id: Some(9),
        };
        let at_dbg = format!("{at:?}");
        assert!(!at_dbg.contains("at-super-secret-token-456"));
        assert!(at_dbg.contains("[REDACTED]"));
        assert!(at_dbg.contains("9"));
    }

    #[test]
    fn parse_web_refresh_response_extracts_bearer_bundle_and_handles_rotation_errors() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static(
                "new_api_refresh=rot_refresh_v2_abcdef; Path=/api/user/auth; HttpOnly; SameSite=Strict",
            ),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("new_api_has_session=1; Path=/; SameSite=Strict"),
        );

        let body = r#"{
            "success": true,
            "data": {
                "access_token": "eyJhbGciOiJIUzI1NiJ9.payload.sig",
                "token_type": "Bearer",
                "access_expires_at": 1800000000,
                "user": { "id": 42, "username": "alice", "role": 1, "quota": 500000 },
                "session": { "sid": "sid_abc_123", "current": true }
            }
        }"#;
        let res = ZhudongClient::parse_web_refresh_response(
            200,
            &headers,
            body,
            "new_api_refresh=rot_refresh_v1_old; new_api_has_session=1",
            500_000,
        );
        match res {
            WebAuthRefreshResult::Refreshed(bundle) => {
                assert_eq!(
                    bundle.access_token.as_deref(),
                    Some("eyJhbGciOiJIUzI1NiJ9.payload.sig")
                );
                assert_eq!(bundle.access_expires_at, Some(1_800_000_000));
                assert_eq!(bundle.session_sid.as_deref(), Some("sid_abc_123"));
                let rotated = bundle.refreshed_cookie.as_deref().unwrap_or("");
                assert!(rotated.contains("new_api_refresh=rot_refresh_v2_abcdef"));
                assert!(!rotated.contains("rot_refresh_v1_old"));
                assert_eq!(bundle.user.as_ref().map(|u| u.id), Some(42));
                let dbg = format!("{bundle:?}");
                assert!(!dbg.contains("eyJhbGciOiJIUzI1NiJ9"));
                assert!(!dbg.contains("rot_refresh_v2_abcdef"));
            }
            other => panic!("expected Refreshed, got {other:?}"),
        }

        // 401 with clearing Set-Cookie must return Unauthorized without leaking/rotating cookie
        let mut clear_headers = HeaderMap::new();
        clear_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("new_api_refresh=; Path=/api/user/auth; Max-Age=0"),
        );
        assert!(matches!(
            ZhudongClient::parse_web_refresh_response(
                401,
                &clear_headers,
                r#"{"code":"AUTH_UNAUTHORIZED","message":"Unauthorized","success":false}"#,
                "new_api_refresh=rot_refresh_v1_old",
                500_000,
            ),
            WebAuthRefreshResult::Unauthorized
        ));

        // 409 race and session mismatch
        assert!(matches!(
            ZhudongClient::parse_web_refresh_response(
                409,
                &HeaderMap::new(),
                r#"{"code":"AUTH_REFRESH_RACE","success":false}"#,
                "new_api_refresh=v1",
                500_000,
            ),
            WebAuthRefreshResult::Race
        ));
        assert!(matches!(
            ZhudongClient::parse_web_refresh_response(
                409,
                &HeaderMap::new(),
                r#"{"code":"AUTH_SESSION_MISMATCH","success":false}"#,
                "new_api_refresh=v1",
                500_000,
            ),
            WebAuthRefreshResult::SessionMismatch
        ));

        // 404 legacy cookie-only server -> Unsupported
        assert!(matches!(
            ZhudongClient::parse_web_refresh_response(
                404,
                &HeaderMap::new(),
                "404 page not found",
                "session=legacy_cookie",
                500_000,
            ),
            WebAuthRefreshResult::Unsupported
        ));

        // 502 transient -> TransientError
        assert!(matches!(
            ZhudongClient::parse_web_refresh_response(
                502,
                &HeaderMap::new(),
                "Bad Gateway",
                "new_api_refresh=v1",
                500_000,
            ),
            WebAuthRefreshResult::TransientError(_)
        ));
    }

    #[test]
    fn sanitize_and_compact_handle_new_api_refresh_cookie() {
        let raw = "Upstream echoed new_api_refresh=super_secret_refresh_999 in error";
        let sanitized = sanitize_upstream_text(raw, &[]);
        assert!(
            !sanitized.contains("super_secret_refresh_999"),
            "{sanitized}"
        );

        let mut cookies = vec![("new_api_refresh".to_string(), "tok_keep_me".to_string())];
        for idx in 0..80 {
            cookies.push((format!("noise_{idx}"), "x".repeat(40)));
        }
        let compacted = compact_cookie_header(&cookies, 200);
        assert!(
            compacted.contains("new_api_refresh=tok_keep_me"),
            "{compacted}"
        );
        assert!(is_unauthorized_error(
            "Unauthorized, invalid access token (HTTP 401)"
        ));
        assert!(!is_unauthorized_error("连接诛冬站点失败: timed out"));
    }

    #[test]
    fn sanitize_upstream_text_redacts_active_secrets_and_credential_patterns() {
        let raw = "Invalid request: Bearer tok_live_abc123; key=sk-secretKey987654; cookie session=sess_xyz_999; code=REDEEM-42; job=task-scheduler-01";
        let sanitized = sanitize_upstream_text(raw, &["REDEEM-42"]);
        assert!(!sanitized.contains("tok_live_abc123"), "{sanitized}");
        assert!(!sanitized.contains("sk-secretKey987654"), "{sanitized}");
        assert!(!sanitized.contains("sess_xyz_999"), "{sanitized}");
        assert!(!sanitized.contains("REDEEM-42"), "{sanitized}");
        assert!(sanitized.contains("Bearer [REDACTED]"), "{sanitized}");
        assert!(sanitized.contains("session=[REDACTED]"), "{sanitized}");
        assert!(sanitized.contains("task-scheduler-01"), "{sanitized}");

        // Envelope & probe parsers redact echoed secrets
        let env_err = check_new_api_envelope(
            401,
            &json!({ "success": false, "message": "Token Bearer my_access_tok_123 invalid" }),
            "/api/user/self",
            &["my_access_tok_123"],
        )
        .unwrap_err();
        assert!(!env_err.contains("my_access_tok_123"), "{env_err}");
        assert!(env_err.contains("[REDACTED]"), "{env_err}");

        let probe_err = parse_probe_models_response(
            401,
            r#"{"error":{"message":"Incorrect API key provided: sk-abcdef1234567890"}}"#,
            &["sk-abcdef1234567890"],
        )
        .unwrap_err();
        assert!(!probe_err.contains("sk-abcdef1234567890"), "{probe_err}");
        assert!(probe_err.contains("[REDACTED]"), "{probe_err}");
    }

    #[test]
    fn parse_json_body_maps_non_2xx_status_and_get_self_attaches_401_hint() {
        for (status, expected_phrase) in [
            (302, "重定向"),
            (401, "登录凭据无效或已过期"),
            (403, "无权访问"),
            (429, "频繁"),
            (502, "暂时不可用"),
        ] {
            let err = parse_json_body(
                status,
                "<html><body>Error</body></html>",
                "/api/user/self",
                &[],
            )
            .unwrap_err();
            assert!(
                err.contains(expected_phrase),
                "status {status} got unexpected msg: {err}"
            );
            assert!(!err.contains("<html>"), "must not leak raw HTML: {err}");
        }

        // Non-JSON 401 with AccessToken { user_id: None } still gets the user_id hint
        let auth = ZhudongAuth::AccessToken {
            token: "at-secret-123".into(),
            user_id: None,
        };
        let raw_err = parse_json_body(
            401,
            "Unauthorized",
            "/api/user/self",
            &auth.active_secrets(),
        )
        .unwrap_err();
        let hinted = attach_self_access_token_hint(&auth, 401, raw_err);
        assert!(hinted.contains("用户 ID"), "missing hint: {hinted}");

        // 2xx non-JSON snippet redacts active secrets & patterns
        let err_200 = parse_json_body(
            200,
            "<html>echo sk-leakySecret99999 and session=raw_sess_abc</html>",
            "/api/user/self",
            &["raw_sess_abc"],
        )
        .unwrap_err();
        assert!(!err_200.contains("sk-leakySecret99999"), "{err_200}");
        assert!(!err_200.contains("raw_sess_abc"), "{err_200}");
    }

    #[test]
    fn parse_redeem_response_only_refreshes_cookie_on_2xx_success_and_redacts_key() {
        let auth = ZhudongAuth::WebSession {
            cookie: "session=orig_sess_123456".into(),
            access_token: None,
            user_id: Some(1),
        };
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("session=rotated_sess_999999; Path=/; HttpOnly"),
        );

        // 200 + success=false -> NO cookie refresh, redeem key redacted from message
        let (fail_res, fail_cookie) = parse_redeem_response(
            200,
            &headers,
            r#"{"success":false,"message":"兑换码 TOPUP-SECRET-999 无效"}"#,
            &auth,
            "TOPUP-SECRET-999",
            500_000,
        )
        .unwrap();
        assert!(!fail_res.success);
        assert!(fail_cookie.is_none());
        assert!(!fail_res.message.contains("TOPUP-SECRET-999"));
        assert!(fail_res.message.contains("[REDACTED]"));

        // Non-2xx even with success=true -> NO cookie refresh
        let (_bad_status_res, bad_status_cookie) = parse_redeem_response(
            401,
            &headers,
            r#"{"success":true,"message":"weird"}"#,
            &auth,
            "TOPUP-SECRET-999",
            500_000,
        )
        .unwrap();
        assert!(bad_status_cookie.is_none());

        // 200 + success=true -> cookie refreshed
        let (ok_res, ok_cookie) = parse_redeem_response(
            200,
            &headers,
            r#"{"success":true,"data":500000,"message":"ok"}"#,
            &auth,
            "TOPUP-SECRET-999",
            500_000,
        )
        .unwrap();
        assert!(ok_res.success);
        assert_eq!(ok_res.quota_added, 500_000);
        assert_eq!(ok_cookie.as_deref(), Some("session=rotated_sess_999999"));
    }

    #[test]
    fn logs_url_builders_attach_timestamps_and_gate_data_self() {
        let base = "https://zdai.xyz/";
        let query = ZhudongLogsQuery {
            page: Some(2),
            page_size: Some(20),
            model_name: Some(" claude-sonnet ".into()),
            token_name: None,
            start_timestamp: Some(1_733_270_400),
            end_timestamp: Some(1_733_356_799),
        };

        let logs_url = build_logs_url(base, &query, 2, 20).unwrap();
        assert!(logs_url.starts_with("https://zdai.xyz/api/log/self?"));
        assert!(logs_url.contains("p=2"));
        assert!(logs_url.contains("page_size=20"));
        assert!(logs_url.contains("model_name=claude-sonnet"));
        assert!(logs_url.contains("start_timestamp=1733270400"));
        assert!(logs_url.contains("end_timestamp=1733356799"));
        assert!(!logs_url.contains("type=2"));

        let stat_url = build_logs_stat_url(base, &query).unwrap();
        assert!(stat_url.starts_with("https://zdai.xyz/api/log/self/stat?"));
        assert!(stat_url.contains("type=2"));
        assert!(stat_url.contains("start_timestamp=1733270400"));
        assert!(stat_url.contains("end_timestamp=1733356799"));
        assert!(stat_url.contains("model_name=claude-sonnet"));

        let data_url = build_data_self_url(base, &query).unwrap();
        assert_eq!(
            data_url,
            "https://zdai.xyz/api/data/self?start_timestamp=1733270400&end_timestamp=1733356799"
        );

        // Non-empty token_name skips /api/data/self
        let with_token = ZhudongLogsQuery {
            token_name: Some("my-key".into()),
            ..query.clone()
        };
        assert!(build_data_self_url(base, &with_token).is_none());
        assert!(build_logs_stat_url(base, &with_token)
            .unwrap()
            .contains("token_name=my-key"));

        // Missing or non-positive timestamps skip /api/data/self and omit params on /api/log/self
        let no_ts = ZhudongLogsQuery {
            start_timestamp: Some(0),
            end_timestamp: None,
            ..Default::default()
        };
        let logs_no_ts = build_logs_url(base, &no_ts, 1, 20).unwrap();
        assert!(!logs_no_ts.contains("start_timestamp"));
        assert!(!logs_no_ts.contains("end_timestamp"));
        assert!(build_data_self_url(base, &no_ts).is_none());
    }

    #[test]
    fn logs_stat_and_data_self_parsers_handle_valid_and_fallback_cases() {
        assert_eq!(
            parse_logs_stat_response(200, r#"{"success":true,"data":{"quota":1250000}}"#, 500_000),
            Some(2.5)
        );
        assert_eq!(
            parse_logs_stat_response(200, r#"{"success":true,"data":{"quota":0}}"#, 500_000),
            Some(0.0)
        );
        assert_eq!(
            parse_logs_stat_response(200, r#"{"success":true,"data":500000}"#, 500_000),
            Some(1.0)
        );
        assert!(parse_logs_stat_response(200, r#"{"success":true,"data":{}}"#, 500_000).is_none());
        assert!(parse_logs_stat_response(
            200,
            r#"{"success":false,"message":"disabled"}"#,
            500_000
        )
        .is_none());
        assert!(parse_logs_stat_response(404, "not found", 500_000).is_none());

        let data_body = r#"{
            "success": true,
            "data": [
                {"model_name": "claude-sonnet-5-5", "token_used": 120000},
                {"model_name": "Claude-Opus-5-5", "token_used": 80000},
                {"model_name": "deepseek-v4-pro", "token_used": 50000}
            ]
        }"#;
        assert_eq!(
            parse_data_self_tokens_response(200, data_body, None),
            Some(250_000)
        );
        assert_eq!(
            parse_data_self_tokens_response(200, data_body, Some("claude")),
            Some(200_000)
        );
        assert_eq!(
            parse_data_self_tokens_response(200, data_body, Some("DEEPSEEK-V4-PRO")),
            Some(50_000)
        );
        assert_eq!(
            parse_data_self_tokens_response(200, r#"{"success":true,"data":[]}"#, None),
            Some(0)
        );
        assert!(
            parse_data_self_tokens_response(200, r#"{"success":true,"data":null}"#, None).is_none()
        );
        assert!(parse_data_self_tokens_response(
            200,
            r#"{"success":true,"data":[{"unexpected":1}]}"#,
            None
        )
        .is_none());
        assert!(parse_data_self_tokens_response(500, "err", None).is_none());
    }

    #[test]
    fn build_logs_summary_distinguishes_single_page_and_multi_page_aggregates() {
        let mk_item = |quota: i64, prompt: i64, completion: i64| ZhudongLogItem {
            id: 1,
            created_at: 1_733_300_000,
            log_type: 2,
            model_name: "claude-sonnet-5-5".into(),
            token_name: "main".into(),
            group: "default".into(),
            prompt_tokens: prompt,
            completion_tokens: completion,
            quota,
            cost_cny: quota_to_cny(quota, 500_000),
            use_time: 2,
            is_stream: true,
            content: String::new(),
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_input_tokens: prompt,
            cache_hit_rate: if prompt > 0 { Some(0.0) } else { None },
        };
        let items = vec![mk_item(250_000, 1_000, 500), mk_item(500_000, 2_000, 1_500)];

        // Single page: total <= items.len(), uses stat_cny if available and exact page tokens
        let single = build_logs_summary(&items, 2, 1, 500_000, Some(1.75), Some(999_999));
        assert_eq!(single.period_cny, Some(1.75));
        assert!((single.total_cny - 1.75).abs() < 1e-6);
        assert_eq!(single.period_tokens, Some(5_000));
        assert!(single.is_period_aggregate);

        // Single page without stat_cny falls back to exact page_cny
        let single_fallback = build_logs_summary(&items, 2, 1, 500_000, None, None);
        assert_eq!(single_fallback.period_cny, Some(1.5));
        assert!((single_fallback.total_cny - 1.5).abs() < 1e-6);
        assert_eq!(single_fallback.period_tokens, Some(5_000));
        assert!(single_fallback.is_period_aggregate);

        // Multi-page with stat + data/self
        let multi = build_logs_summary(&items, 120, 1, 500_000, Some(42.5), Some(800_000));
        assert_eq!(multi.period_cny, Some(42.5));
        assert!((multi.total_cny - 42.5).abs() < 1e-6);
        assert_eq!(multi.period_tokens, Some(800_000));
        assert!(multi.is_period_aggregate);

        // Multi-page with stat only (e.g. token_name filter active)
        let multi_stat_only = build_logs_summary(&items, 120, 1, 500_000, Some(18.0), None);
        assert_eq!(multi_stat_only.period_cny, Some(18.0));
        assert_eq!(multi_stat_only.period_tokens, None);
        assert!(multi_stat_only.is_period_aggregate);

        // Multi-page where data/self returned empty array (0) while page has tokens -> None
        let multi_empty_data = build_logs_summary(&items, 120, 1, 500_000, Some(18.0), Some(0));
        assert_eq!(multi_empty_data.period_tokens, None);

        // Multi-page where upstream disabled both /stat and /data/self -> fallback to page_cny
        let multi_none = build_logs_summary(&items, 120, 1, 500_000, None, None);
        assert_eq!(multi_none.period_cny, None);
        assert_eq!(multi_none.period_tokens, None);
        assert!(!multi_none.is_period_aggregate);
        assert!((multi_none.total_cny - 1.5).abs() < 1e-6);
    }

    #[test]
    fn parse_log_item_computes_per_call_cache_hit_rate_across_provider_formats() {
        // 1) OpenAI / DeepSeek inclusive prompt_tokens
        let openai = parse_log_item(
            &serde_json::json!({
                "id": 101,
                "created_at": 1_733_300_100,
                "type": 2,
                "model_name": "gpt-5.4",
                "token_name": "codex",
                "group": "ChatGPTpro",
                "prompt_tokens": 20_000,
                "completion_tokens": 500,
                "quota": 50_000,
                "use_time": 4,
                "is_stream": true,
                "other": r#"{"cache_tokens":18500,"request_path":"/v1/responses"}"#
            }),
            500_000,
        );
        assert_eq!(openai.cache_read_tokens, 18_500);
        assert_eq!(openai.cache_creation_tokens, 0);
        assert_eq!(openai.total_input_tokens, 20_000);
        assert!((openai.cache_hit_rate.unwrap() - 0.925).abs() < 1e-6);

        // 2) OpenAI 12h cache write where prompt_tokens already includes cr + cc
        let openai_write = parse_log_item(
            &serde_json::json!({
                "id": 102,
                "type": 2,
                "prompt_tokens": 20_000,
                "completion_tokens": 300,
                "other": r#"{"cache_tokens":15000,"cache_creation_tokens":2000,"request_path":"/v1/responses"}"#
            }),
            500_000,
        );
        assert_eq!(openai_write.cache_read_tokens, 15_000);
        assert_eq!(openai_write.cache_creation_tokens, 2_000);
        assert_eq!(openai_write.total_input_tokens, 20_000);
        assert!((openai_write.cache_hit_rate.unwrap() - 0.75).abs() < 1e-6);

        // 3) Claude Anthropic exclusive prompt_tokens with 5m/1h split
        let claude = parse_log_item(
            &serde_json::json!({
                "id": 103,
                "type": 2,
                "model_name": "claude-sonnet-4-6",
                "prompt_tokens": 100,
                "completion_tokens": 800,
                "other": r#"{"claude":true,"cache_tokens":9000,"cache_creation_tokens":0,"cache_creation_tokens_5m":400,"cache_creation_tokens_1h":500,"request_path":"/v1/messages"}"#
            }),
            500_000,
        );
        assert_eq!(claude.cache_read_tokens, 9_000);
        assert_eq!(claude.cache_creation_tokens, 900);
        assert_eq!(claude.total_input_tokens, 10_000);
        assert!((claude.cache_hit_rate.unwrap() - 0.9).abs() < 1e-6);

        // 4) Tiered billing uses exact billing_tokens.len
        let tiered = parse_log_item(
            &serde_json::json!({
                "id": 104,
                "type": 2,
                "prompt_tokens": 250,
                "completion_tokens": 600,
                "other": {
                    "claude": true,
                    "billing_mode": "tiered_expr",
                    "cache_tokens": 12_000,
                    "cache_creation_tokens": 750,
                    "billing_tokens": { "p": 250.0, "cr": 12_000.0, "cc": 750.0, "len": 13_000.0 }
                }
            }),
            500_000,
        );
        assert_eq!(tiered.cache_read_tokens, 12_000);
        assert_eq!(tiered.cache_creation_tokens, 750);
        assert_eq!(tiered.total_input_tokens, 13_000);
        assert!((tiered.cache_hit_rate.unwrap() - (12_000.0 / 13_000.0)).abs() < 1e-6);

        // 5) Cold start (no cache hit yet) -> 0.0%
        let cold = parse_log_item(
            &serde_json::json!({
                "id": 105,
                "type": 2,
                "prompt_tokens": 5_000,
                "completion_tokens": 200,
                "other": "{invalid json"
            }),
            500_000,
        );
        assert_eq!(cold.cache_read_tokens, 0);
        assert_eq!(cold.total_input_tokens, 5_000);
        assert_eq!(cold.cache_hit_rate, Some(0.0));

        // 6) Non-call log (type = 1 topup) -> None
        let topup = parse_log_item(
            &serde_json::json!({
                "id": 106,
                "type": 1,
                "prompt_tokens": 0,
                "completion_tokens": 0,
                "quota": 500_000,
                "other": ""
            }),
            500_000,
        );
        assert_eq!(topup.cache_hit_rate, None);

        // 7) Image-only call without prompt caching -> None
        let img = parse_log_item(
            &serde_json::json!({
                "id": 107,
                "type": 2,
                "prompt_tokens": 50,
                "other": r#"{"image":true,"image_count":1}"#
            }),
            500_000,
        );
        assert_eq!(img.cache_hit_rate, None);
    }

    #[test]
    fn token_key_unmask_parsers_normalize_and_reject_masked_values() {
        let single_body = r#"{"success":true,"message":"","data":{"key":"RealPlainKey123456"}}"#;
        assert_eq!(
            parse_token_key_response(200, single_body, &[]).unwrap(),
            "sk-RealPlainKey123456"
        );
        let single_prefixed =
            r#"{"success":true,"message":"","data":{"key":"sk-AlreadyPrefixed999"}}"#;
        assert_eq!(
            parse_token_key_response(200, single_prefixed, &[]).unwrap(),
            "sk-AlreadyPrefixed999"
        );
        let single_masked = r#"{"success":true,"message":"","data":{"key":"abcd**********gjTb"}}"#;
        assert!(parse_token_key_response(200, single_masked, &[]).is_err());

        let batch_body = r#"{"success":true,"data":{"keys":{"18448":"RealKeyA111","18449":"sk-RealKeyB222","18450":"bad**********mask"}}}"#;
        let map = parse_token_keys_batch_response(200, batch_body, &[]).unwrap();
        assert_eq!(map.get(&18448).map(String::as_str), Some("sk-RealKeyA111"));
        assert_eq!(map.get(&18449).map(String::as_str), Some("sk-RealKeyB222"));
        assert!(!map.contains_key(&18450));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn resilient_zhudong_request_falls_back_to_direct_when_system_proxy_refuses() {
        use crate::proxy::http_client::{
            apply_proxy,
            test_support::{spawn_ok_server, SystemProxyEnv},
        };

        let env = SystemProxyEnv::enter();
        let url = spawn_ok_server();
        clear_direct_preference();

        // 模拟客户 Windows 残留已关闭的 Clash/VPN 系统代理端口
        env.set(Some("http://127.0.0.1:1"));
        apply_proxy(None).expect("build global client while dead system proxy is active");

        let (resp, _) =
            send_with_resilient_client_inner(&url, true, RetryPolicy::Idempotent, |client| {
                Ok(client.get(&url).timeout(Duration::from_secs(5)))
            })
            .await
            .expect("resilient client should rescue dead system proxy via direct fallback");
        assert_eq!(resp.status().as_u16(), 200);
        assert!(is_direct_preferred_for_current_gen());

        // 显式配置了全局代理时不应被标记为直连优先
        apply_proxy(Some("http://127.0.0.1:1")).expect("apply explicit proxy");
        assert!(!is_direct_preferred_for_current_gen());
        clear_direct_preference();
    }

    #[tokio::test]
    async fn format_zhudong_transport_error_includes_actionable_cause_and_redacts_secrets() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let err = reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{port}/v1/models?key=sk-SecretLeak999"
            ))
            .send()
            .await
            .expect_err("closed local port should refuse connection");
        let msg = format_zhudong_transport_error("连接网关失败", err, &["sk-SecretLeak999"]);
        assert!(msg.contains("连接网关失败"), "{msg}");
        assert!(msg.contains("连接被拒绝"), "{msg}");
        assert!(!msg.contains("sk-SecretLeak999"), "{msg}");
    }

    #[test]
    fn compact_cookie_header_preserves_refresh_and_session_when_cf_cookies_exceed_budget() {
        let cookies = vec![
            ("__cf_bm".to_string(), "b".repeat(1200)),
            ("auth_tracking_blob".to_string(), "a".repeat(900)),
            ("cf_clearance".to_string(), "c".repeat(1800)),
            ("new_api_has_session".to_string(), "1".to_string()),
            (
                "new_api_refresh".to_string(),
                "rt_must_never_evict_123456".to_string(),
            ),
            ("session".to_string(), "sess_must_never_evict".to_string()),
            ("theme".to_string(), "dark".to_string()),
        ];

        let compacted = compact_cookie_header(&cookies, MAX_STORED_COOKIE_BYTES);
        assert!(compacted.len() <= MAX_STORED_COOKIE_BYTES);
        assert!(
            compacted.contains("new_api_refresh=rt_must_never_evict_123456"),
            "{compacted}"
        );
        assert!(
            compacted.contains("session=sess_must_never_evict"),
            "{compacted}"
        );
        assert!(compacted.contains("cf_clearance="), "{compacted}");
        assert!(compacted.contains("new_api_has_session=1"), "{compacted}");
        assert!(HeaderValue::from_str(&compacted).is_ok());

        // Even when cf_clearance + __cf_bm alone exceed 2400B, Tier 0 still wins
        let oversized_cf = vec![
            ("__cf_bm".to_string(), "b".repeat(1500)),
            ("cf_clearance".to_string(), "c".repeat(2350)),
            ("new_api_has_session".to_string(), "1".to_string()),
            ("new_api_refresh".to_string(), "rt_tier0_token".to_string()),
            ("session".to_string(), "sess_tier0_token".to_string()),
        ];
        let compacted2 = compact_cookie_header(&oversized_cf, MAX_STORED_COOKIE_BYTES);
        assert!(compacted2.len() <= MAX_STORED_COOKIE_BYTES);
        assert!(
            compacted2.contains("new_api_refresh=rt_tier0_token"),
            "{compacted2}"
        );
        assert!(
            compacted2.contains("session=sess_tier0_token"),
            "{compacted2}"
        );
        assert!(compacted2.contains("new_api_has_session=1"), "{compacted2}");
    }

    #[test]
    fn extract_and_apply_cookie_deltas_protects_new_api_refresh_for_non_refresh_endpoints() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("new_api_refresh=stale_v1; Path=/api/user/auth; HttpOnly"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("New_Api_Refresh=; Path=/api/user/auth; Max-Age=0"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("__cf_bm=fresh_bm_val; Path=/"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("session=rotated_legacy_sess; Path=/"),
        );

        let deltas = extract_set_cookie_deltas(&headers);
        let merged = apply_cookie_deltas(
            "new_api_refresh=rotated_v2; cf_clearance=cf_ok; session=old_sess",
            &deltas,
            false,
        )
        .expect("non-refresh deltas should still merge non-refresh cookies");
        let parsed = parse_cookie_header(&merged);
        assert_eq!(
            parsed.get("new_api_refresh").map(String::as_str),
            Some("rotated_v2")
        );
        assert_eq!(
            parsed.get("__cf_bm").map(String::as_str),
            Some("fresh_bm_val")
        );
        assert_eq!(
            parsed.get("session").map(String::as_str),
            Some("rotated_legacy_sess")
        );
        assert_eq!(
            parsed.get("cf_clearance").map(String::as_str),
            Some("cf_ok")
        );

        // Refresh endpoint (allow_refresh_rotation = true) can rotate new_api_refresh
        let mut rot_headers = HeaderMap::new();
        rot_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("new_api_refresh=rotated_v3; Path=/api/user/auth; HttpOnly"),
        );
        let rot_deltas = extract_set_cookie_deltas(&rot_headers);
        let rotated = apply_cookie_deltas("new_api_refresh=rotated_v2", &rot_deltas, true)
            .expect("refresh rotation should update new_api_refresh");
        assert_eq!(rotated, "new_api_refresh=rotated_v3");
    }

    #[test]
    fn push_cookie_secrets_extracts_individual_cookie_values_for_redaction() {
        let cookie = "new_api_refresh=secret_refresh_value_999; short=abc; cf_clearance=secret_cf_clearance_888";
        let mut secrets = Vec::new();
        push_cookie_secrets(cookie, &mut secrets);
        assert!(secrets.contains(&cookie));
        assert!(secrets.contains(&"secret_refresh_value_999"));
        assert!(secrets.contains(&"secret_cf_clearance_888"));
        assert!(!secrets.contains(&"abc"));

        let sanitized = sanitize_upstream_text(
            "proxy failed echoing secret_refresh_value_999 and secret_cf_clearance_888",
            &secrets,
        );
        assert!(
            !sanitized.contains("secret_refresh_value_999"),
            "{sanitized}"
        );
        assert!(
            !sanitized.contains("secret_cf_clearance_888"),
            "{sanitized}"
        );
    }

    #[test]
    fn parse_tiered_expr_prices_handles_all_live_patterns() {
        // 1. Standard tier("standard", p * ... + c * ... + cr * ... + cc * ...)
        assert_eq!(
            parse_tiered_expr_prices(r#"tier("standard", p * 2 + c * 10 + cr * 0.10 + cc * 2.5)"#),
            Some((2.0, 10.0, Some(0.10)))
        );

        // 2. Ternary length threshold: extracts standard (first) tier only
        assert_eq!(
            parse_tiered_expr_prices(
                r#"len <= 272000 ? tier("standard", p * 2.0 + c * 10.0 + cr * 0.10) : tier("long_context", p * 4.0 + c * 20.0 + cr * 0.20)"#
            ),
            Some((2.0, 10.0, Some(0.10)))
        );

        // 3. Leading parens + speed multiplier suffix
        assert_eq!(
            parse_tiered_expr_prices(
                r#"(tier("standard", p * 4 + c * 20 + cr * 0.20 + cc * 5 + cc1h * 8)) * (param("speed") == "fast" ? 4 : 1)"#
            ),
            Some((4.0, 20.0, Some(0.20)))
        );

        // 4. `c *` appearing AFTER `cr *`, `cc *`, `cc1h *` (must not confuse cr/cc with c)
        assert_eq!(
            parse_tiered_expr_prices(
                r#"tier("standard", p * 2.0 + cr * 0.04 + cc * 2.5 + cc1h * 4 + c * 8.0)"#
            ),
            Some((2.0, 8.0, Some(0.04)))
        );

        // 5. Only `p *` present -> output defaults to input, cache_read is None
        assert_eq!(
            parse_tiered_expr_prices(r#"tier("standard", p * 5.0)"#),
            Some((5.0, 5.0, None))
        );

        // 6. Standard tier without cr must NOT leak cr from second tier
        assert_eq!(
            parse_tiered_expr_prices(
                r#"len <= 128000 ? tier("standard", p * 5 + c * 20) : tier("long", p * 10 + c * 40 + cr * 0.5)"#
            ),
            Some((5.0, 20.0, None))
        );

        // 7. Invalid / empty expressions return None
        assert_eq!(parse_tiered_expr_prices(""), None);
        assert_eq!(parse_tiered_expr_prices("invalid expr"), None);
        assert_eq!(parse_tiered_expr_prices(r#"tier("unclosed", p * 2"#), None);
    }

    #[test]
    fn merge_pricing_snapshot_parses_live_tiered_expr_zero_ratio_cards_and_filters_empty_placeholder(
    ) {
        let live = json!({
            "success": true,
            "vendors": [
                { "id": 1, "name": "Anthropic" },
                { "id": 2, "name": "DeepSeek" },
                { "id": 3, "name": "Moonshot" }
            ],
            "group_ratio": {
                "Claude Code官方纯血max-可外接": 1.38,
                "deepseek": 0.12,
                "deepseek官key": 0.70,
                "deepseek不限量卡专属": 0,
                "测试": 1.0,
                "新按次分组": 1.0
            },
            "usable_group": {
                "Claude Code官方纯血max-可外接": "最新官网纯血描述",
                "deepseek": "最新DeepSeek描述",
                "deepseek官key": "官方原生key高峰描述",
                "deepseek不限量卡专属": { "ratio": 0, "desc": "不限量订阅卡专属" },
                "测试": "",
                "新按次分组": "按次新分组"
            },
            "data": [
                {
                    "model_name": "claude-sonnet-5-5",
                    "vendor_id": 1,
                    "description": "Claude Sonnet 5.5 官网实况描述",
                    "quota_type": 0,
                    "model_ratio": 0,
                    "completion_ratio": 1,
                    "billing_expr": r#"len <= 272000 ? tier("standard", p * 2 + c * 10 + cr * 0.10 + cc * 2.5) : tier("long", p * 4 + c * 15)"#,
                    "supported_endpoint_types": ["anthropic", "openai"],
                    "enable_groups": ["Claude Code官方纯血max-可外接"]
                },
                {
                    "model_name": "deepseek-v4.1-flash",
                    "vendor_id": 2,
                    "description": "DeepSeek V4.1 Flash",
                    "quota_type": 0,
                    "model_ratio": 0,
                    "billing_expr": r#"tier("standard", p * 2.0 + cr * 0.04 + c * 8.0)"#,
                    "supported_endpoint_types": ["openai"],
                    "enable_groups": ["deepseek", "deepseek不限量卡专属"]
                },
                {
                    "model_name": "kimi-live-only",
                    "vendor_id": 3,
                    "quota_type": 1,
                    "model_price": 0.02,
                    "supported_endpoint_types": ["openai"],
                    "enable_groups": ["新按次分组"]
                }
            ]
        });

        let snap = merge_pricing_snapshot(Some(&live), None, &[]);
        assert_eq!(snap.source, "live");

        // Empty placeholder group "测试" with empty description and 0 models is filtered out
        assert!(
            !snap.groups.iter().any(|g| g.name == "测试"),
            "empty placeholder group without models/description must be filtered"
        );

        // Live description overrides fallback description
        let claude_grp = snap
            .groups
            .iter()
            .find(|g| g.name == "Claude Code官方纯血max-可外接")
            .unwrap();
        assert_eq!(claude_grp.description, "最新官网纯血描述");

        // deepseek官key at 0.70 gets peak/off-peak label
        let ds_official = snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek官key")
            .unwrap();
        assert!((ds_official.ratio - 0.70).abs() < 1e-6);
        assert_eq!(ds_official.ratio_label, "0.70x 高峰 / 0.35x 低谷");

        // Explicit ratio=0 subscription card group preserves 0.0 and "套餐计费"
        let card_grp = snap
            .groups
            .iter()
            .find(|g| g.name == "deepseek不限量卡专属")
            .unwrap();
        assert!((card_grp.ratio - 0.0).abs() < 1e-6);
        assert_eq!(card_grp.ratio_label, "套餐计费");
        assert_eq!(card_grp.description, "不限量订阅卡专属");

        // Dynamic per_call group label
        let per_call_grp = snap.groups.iter().find(|g| g.name == "新按次分组").unwrap();
        assert_eq!(per_call_grp.ratio_label, "按次 ¥0.02");

        // claude-sonnet-5-5 parsed from tiered_expr = 2/10, cache_read = 0.10, live description
        let sonnet = snap
            .models
            .iter()
            .find(|m| m.id == "claude-sonnet-5-5")
            .unwrap();
        assert_eq!(sonnet.billing_type, "token");
        assert!((sonnet.input_price_cny - 2.0).abs() < 1e-6);
        assert!((sonnet.output_price_cny - 10.0).abs() < 1e-6);
        assert_eq!(sonnet.cache_read_price_cny, Some(0.10));
        assert_eq!(sonnet.description, "Claude Sonnet 5.5 官网实况描述");

        // deepseek-v4.1-flash parsed from tiered_expr = "token" & 2/8 (NOT "group")
        let ds_flash = snap
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4.1-flash")
            .unwrap();
        assert_eq!(ds_flash.billing_type, "token");
        assert!((ds_flash.input_price_cny - 2.0).abs() < 1e-6);
        assert!((ds_flash.output_price_cny - 8.0).abs() < 1e-6);
        assert_eq!(ds_flash.cache_read_price_cny, Some(0.04));

        // Live vendor_id=3 ("Moonshot") normalized to "Moonshot Kimi"
        let kimi = snap
            .models
            .iter()
            .find(|m| m.id == "kimi-live-only")
            .unwrap();
        assert_eq!(kimi.vendor, "Moonshot Kimi");
        assert_eq!(kimi.billing_type, "per_call");
        assert!((kimi.input_price_cny - 0.02).abs() < 1e-6);
    }

    #[test]
    fn extract_qq_group_and_online_topup_from_site_status() {
        let status_data = json!({
            "announcements": [
                {
                    "content": "最新通知：请加入官方QQ交流群：685293105 获取最新活动",
                    "extra": ""
                },
                {
                    "content": "历史公告：旧QQ群：255320340 已满",
                    "extra": ""
                }
            ],
            "SidebarModulesAdmin": r#"{"personal":{"enabled":true,"topup":true}}"#
        });
        assert_eq!(extract_qq_group_from_status(&status_data), "685293105");
        assert!(resolve_enable_online_topup(&status_data));

        // Empty announcements fall back to DEFAULT_QQ_GROUP
        assert_eq!(extract_qq_group_from_status(&json!({})), DEFAULT_QQ_GROUP);

        // Explicit top-level flag takes precedence over SidebarModulesAdmin
        let top_level_false = json!({
            "enable_online_topup": false,
            "SidebarModulesAdmin": r#"{"personal":{"enabled":true,"topup":true}}"#
        });
        assert!(!resolve_enable_online_topup(&top_level_false));

        // SidebarModulesAdmin topup explicitly false
        let sidebar_false = json!({
            "SidebarModulesAdmin": { "personal": { "enabled": true, "topup": false } }
        });
        assert!(!resolve_enable_online_topup(&sidebar_false));

        // SidebarModulesAdmin personal enabled with topup omitted defaults true
        let sidebar_implicit = json!({
            "SidebarModulesAdmin": r#"{"personal":{"enabled":true}}"#
        });
        assert!(resolve_enable_online_topup(&sidebar_implicit));
    }

    #[test]
    fn build_logs_summary_ignores_non_consumption_log_types() {
        let mk = |log_type: i32, quota: i64| ZhudongLogItem {
            id: 1,
            created_at: 1_733_300_000,
            log_type,
            model_name: if log_type == 2 {
                "claude-sonnet-5-5".into()
            } else {
                String::new()
            },
            token_name: "main".into(),
            group: "default".into(),
            prompt_tokens: if log_type == 2 { 1_000 } else { 0 },
            completion_tokens: if log_type == 2 { 500 } else { 0 },
            quota,
            cost_cny: quota_to_cny(quota, 500_000),
            use_time: 1,
            is_stream: false,
            content: String::new(),
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_input_tokens: if log_type == 2 { 1_000 } else { 0 },
            cache_hit_rate: None,
        };

        let items = vec![
            mk(1, 50_000_000), // top-up ¥100 — MUST NOT inflate spend
            mk(3, 10_000_000), // manage — MUST NOT inflate spend
            mk(4, 5_000_000),  // system — MUST NOT inflate spend
            mk(2, 500_000),    // consumption ¥1.0
            mk(0, 250_000),    // legacy consumption ¥0.5
        ];
        let summary = build_logs_summary(&items, 5, 1, 500_000, None, None);
        assert!((summary.total_cny - 1.5).abs() < 1e-6);
        assert_eq!(summary.period_cny, Some(1.5));
    }

    #[test]
    fn probe_usage_and_billing_resolution_avoid_fabricating_remaining_balance() {
        assert_eq!(
            parse_probe_usage_response(200, r#"{"total_usage":1234.5}"#),
            Some(12.345)
        );
        assert_eq!(parse_probe_usage_response(200, r#"{}"#), None);
        assert_eq!(
            parse_probe_usage_response(200, r#"{"success":false,"message":"denied"}"#),
            None
        );
        assert_eq!(parse_probe_usage_response(500, "err"), None);

        // Limited key where usage fetch failed -> billing_available = false, used = 0.0
        assert_eq!(resolve_probe_billing(Some(50.0), None), (50.0, 0.0, false));
        // Limited key where usage fetch succeeded -> billing_available = true
        assert_eq!(
            resolve_probe_billing(Some(50.0), Some(12.5)),
            (50.0, 12.5, true)
        );
        // Unlimited key where usage fetch failed -> billing_available = true, used = 0.0
        assert_eq!(
            resolve_probe_billing(Some(100_000_000.0), None),
            (100_000_000.0, 0.0, true)
        );

        // JSON auth error detection
        assert!(is_json_auth_error(
            &json!({ "success": false, "message": "无权进行此操作，未登录" })
        ));
        assert!(is_json_auth_error(
            &json!({ "success": false, "message": "Invalid access token" })
        ));
        assert!(!is_json_auth_error(
            &json!({ "success": false, "message": "参数错误" })
        ));
        assert!(!is_json_auth_error(
            &json!({ "success": true, "message": "未登录" })
        ));
    }
}
