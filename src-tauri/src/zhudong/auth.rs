//! 诛冬AI管家三模式认证服务（安全网页登录接力 / Access Token / 免登 API Key）。
//!
//! - 严禁绕过 Turnstile 或任何反机器人验证；网页登录通过独立隔离的常规 Tauri WebView 窗口由用户自然完成
//! - 登录成功后自动清理 WebView 站点浏览数据，兼顾 Cloudflare Turnstile 兼容性与多账号切换隔离
//! - 严禁在日志中输出明文 Cookie、Access Token 或 API Key

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::net::IpAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use super::client::{
    apply_cookie_deltas, compact_cookie_header, is_unauthorized_error, CookieDeltas,
    WebAuthRefreshResult, ZhudongAuth, ZhudongClient, MAX_STORED_COOKIE_BYTES,
};
use super::store::ZhudongStore;
use super::types::{
    normalize_api_key, normalize_base_url, resolve_quick_key_group_and_models,
    validate_same_origin_path, AccessTokenLoginInput, ApiKeyLoginInput, ZhudongLoginWindowResult,
    ZhudongSessionSnapshot, AUTH_CHANGED_EVENT, AUTH_MODE_ACCESS_TOKEN, AUTH_MODE_API_KEY,
    AUTH_MODE_WEB_SESSION, LOGIN_WINDOW_LABEL, WEB_LOGIN_COMPLETED_EVENT,
};
use super::ZhudongState;

const LOGIN_WINDOW_TITLE: &str = "登录诛冬API — 安全网页认证";
const LOGIN_POLL_INTERVAL: Duration = Duration::from_millis(1200);
/// 15 分钟 = 900 秒 = 750 次 1200ms 轮询（充分覆盖注册邮箱验证码等待 + 登录）
const MAX_LOGIN_POLL_TICKS: usize = 750;
/// 网页短期 Bearer JWT 提前续期窗口（到期前 60 秒主动刷新，与官网前端一致）
const WEB_TOKEN_REFRESH_LEEWAY_SECS: i64 = 60;
const REFRESH_COOKIE_NAME: &str = "new_api_refresh";
const LEGACY_SESSION_COOKIE_NAME: &str = "session";

/// 校验安全登录 WebView 允许跳转的 URL 白名单：
/// - 放行 Turnstile / 浏览器内部框架所需的 `about:blank`、`about:srcdoc` 及受信任源的 `blob:https://...`
/// - 其余仅允许 `https://` 且目标主机在受信任登录/人机校验域内
pub(crate) fn is_allowed_login_nav_url(url: &url::Url, allowed_host: &str) -> bool {
    match url.scheme() {
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        "blob" => url::Url::parse(url.path()).is_ok_and(|inner| {
            inner.scheme() == "https" && is_allowed_login_https_url(&inner, allowed_host)
        }),
        "https" => is_allowed_login_https_url(url, allowed_host),
        _ => false,
    }
}

fn is_allowed_login_https_url(url: &url::Url, allowed_host: &str) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(raw_host) = url.host_str() else {
        return false;
    };
    let host = raw_host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    let allowed = allowed_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if !allowed.is_empty() && host == allowed {
        return true;
    }
    if host == "zdai.xyz" || host.ends_with(".zdai.xyz") {
        return true;
    }
    if host == "cloudflare.com"
        || host.ends_with(".cloudflare.com")
        || host == "cloudflareinsights.com"
        || host.ends_with(".cloudflareinsights.com")
        || host == "cloudflare.net"
        || host.ends_with(".cloudflare.net")
        || host == "turnstile.com"
        || host.ends_with(".turnstile.com")
    {
        return true;
    }
    matches!(
        host.as_str(),
        "github.com"
            | "api.github.com"
            | "linux.do"
            | "connect.linux.do"
            | "accounts.google.com"
            | "open.weixin.qq.com"
            | "graph.qq.com"
    )
}

/// RFC 6265 域名后缀匹配（剥离 Cookie 域名前导 `.`，兼容 macOS WKWebView 返回 `.zdai.xyz` / `.sub.zdai.xyz`）
pub(crate) fn cookie_domain_matches(cookie_domain: Option<&str>, target_host: &str) -> bool {
    let Some(raw_domain) = cookie_domain else {
        return false;
    };
    let host = target_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let dom = raw_domain
        .trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() || dom.is_empty() {
        return false;
    }
    if host == dom {
        return true;
    }
    // RFC 6265 §5.1.3：IP 主机仅允许精确匹配，禁止后缀匹配
    let host_unwrapped = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host.as_str());
    if host_unwrapped.parse::<IpAddr>().is_ok() {
        return false;
    }
    if !dom.contains('.') {
        return false;
    }
    host.ends_with(&format!(".{dom}"))
}

#[cfg(test)]
pub(crate) fn extract_cookie_value<'a>(
    pairs: &'a [(String, String)],
    name: &str,
) -> Option<&'a str> {
    pairs.iter().find_map(|(k, v)| {
        if k.trim().eq_ignore_ascii_case(name) {
            let val = v.trim();
            (!val.is_empty()).then_some(val)
        } else {
            None
        }
    })
}

pub(crate) fn extract_cookie_from_header(cookie_header: &str, name: &str) -> Option<String> {
    cookie_header.split(';').find_map(|part| {
        let (k, v) = part.split_once('=')?;
        if k.trim().eq_ignore_ascii_case(name) {
            let val = v.trim();
            (!val.is_empty()).then(|| val.to_string())
        } else {
            None
        }
    })
}

#[cfg(test)]
pub(crate) fn has_legacy_session_cookie(pairs: &[(String, String)]) -> bool {
    extract_cookie_value(pairs, LEGACY_SESSION_COOKIE_NAME).is_some()
}

fn clone_zhudong_state(state: &ZhudongState) -> ZhudongState {
    ZhudongState {
        store: state.store.clone(),
        login_poll_generation: state.login_poll_generation.clone(),
        session_generation: state.session_generation.clone(),
        web_token_cache: state.web_token_cache.clone(),
        web_refresh_lock: state.web_refresh_lock.clone(),
    }
}

fn fetch_webview_cookies_blocking(
    webview: WebviewWindow,
    origin_url: url::Url,
) -> Result<Vec<(String, String)>, String> {
    let target_host = origin_url
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .unwrap_or_default();
    if target_host.is_empty() {
        return Ok(Vec::new());
    }
    let refresh_url = origin_url.join("/api/user/auth/refresh").ok();

    let collected = catch_unwind(AssertUnwindSafe(|| {
        let mut merged: BTreeMap<String, String> = BTreeMap::new();
        let mut any_ok = false;
        let mut last_err: Option<tauri::Error> = None;

        let insert_filtered = |merged: &mut BTreeMap<String, String>,
                               list: Vec<tauri::webview::Cookie<'static>>,
                               allow_missing_domain: bool| {
            for c in list {
                let domain_ok = match c.domain() {
                    Some(d) => cookie_domain_matches(Some(d), &target_host),
                    None => allow_missing_domain,
                };
                if domain_ok {
                    let k = c.name().trim();
                    let v = c.value().trim();
                    if !k.is_empty() && !v.is_empty() {
                        merged.insert(k.to_string(), v.to_string());
                    }
                }
            }
        };

        // 1. 全量 Cookie（低优先级，兼容跨路径 Cookie）
        match webview.cookies() {
            Ok(list) => {
                any_ok = true;
                insert_filtered(&mut merged, list, false);
            }
            Err(err) => {
                last_err = Some(err);
            }
        }

        // 2. 站点根 URL 定向读取（兼容 WebView2 InPrivate 下 GetCookies(NULL) 返回空的情况）
        match webview.cookies_for_url(origin_url.clone()) {
            Ok(list) => {
                any_ok = true;
                insert_filtered(&mut merged, list, true);
            }
            Err(err) => {
                last_err = Some(err);
            }
        }

        // 3. `/api/user/auth/refresh` 路径定向读取（最高优先级，确保拿到 `Path=/api/user/auth; HttpOnly` 的 `new_api_refresh`）
        if let Some(ref_url) = refresh_url {
            match webview.cookies_for_url(ref_url) {
                Ok(list) => {
                    any_ok = true;
                    insert_filtered(&mut merged, list, true);
                }
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }

        if any_ok {
            Ok(merged.into_iter().collect())
        } else {
            Err(last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "无法读取登录窗口 Cookie".to_string()))
        }
    }));

    match collected {
        Ok(Ok(pairs)) => Ok(pairs),
        Ok(Err(err)) => Err(err),
        Err(_) => Err("登录窗口已并发关闭（已捕获 WebView Cookie 读取异常）".to_string()),
    }
}

/// 同步版本：在单次持锁下原子读取 `(session_generation, snapshot, secrets)` 并构造站内控制面鉴权上下文
pub fn resolve_account_auth_blocking(
    store: &ZhudongStore,
    session_generation: &AtomicU64,
) -> Result<(String, i64, ZhudongAuth, u64), String> {
    let (generation, snapshot, secrets) = store
        .snapshot_and_secrets_with_generation(session_generation)
        .map_err(|e| format!("读取本地安全凭据失败: {e}"))?;
    let user_id = snapshot.user.as_ref().map(|u| u.id);

    match snapshot.auth_mode.as_deref() {
        Some(AUTH_MODE_WEB_SESSION) => {
            if let Some(cookie) = secrets.web_cookie {
                return Ok((
                    snapshot.base_url,
                    snapshot.quota_per_unit,
                    ZhudongAuth::WebSession {
                        cookie,
                        access_token: None,
                        user_id,
                    },
                    generation,
                ));
            }
            if let Some(token) = secrets.access_token {
                return Ok((
                    snapshot.base_url,
                    snapshot.quota_per_unit,
                    ZhudongAuth::AccessToken { token, user_id },
                    generation,
                ));
            }
            Err("登录会话凭据缺失，请重新登录诛冬API".to_string())
        }
        Some(AUTH_MODE_ACCESS_TOKEN) => {
            let token = secrets
                .access_token
                .ok_or_else(|| "Access Token 凭据缺失，请重新登录".to_string())?;
            Ok((
                snapshot.base_url,
                snapshot.quota_per_unit,
                ZhudongAuth::AccessToken { token, user_id },
                generation,
            ))
        }
        Some(AUTH_MODE_API_KEY) => Err(
            "当前为免登 API Key 极速模式，该操作需要登录诛冬账号（网页登录或 Access Token）"
                .to_string(),
        ),
        _ => Err("尚未登录诛冬API，请先完成登录".to_string()),
    }
}

/// 调用 `POST /api/user/auth/refresh` 并在 409 并发竞态/SID 不匹配时按官网策略退避重试。
async fn exchange_web_refresh_with_retry(
    base_url: &str,
    cookie: &str,
    expected_sid: Option<&str>,
    quota_per_unit: i64,
) -> WebAuthRefreshResult {
    let mut current_sid = expected_sid;
    let race_delays_ms = [100_u64, 250, 500];
    let mut race_attempt = 0usize;
    let mut retried_without_sid = false;

    loop {
        match ZhudongClient::refresh_web_session(base_url, cookie, current_sid, quota_per_unit)
            .await
        {
            WebAuthRefreshResult::Race if race_attempt < race_delays_ms.len() => {
                let delay = race_delays_ms[race_attempt];
                race_attempt += 1;
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            WebAuthRefreshResult::SessionMismatch
                if current_sid.is_some() && !retried_without_sid =>
            {
                retried_without_sid = true;
                current_sid = None;
            }
            other => return other,
        }
    }
}

/// 为网页登录态确保可用的短期 Bearer JWT（带内存缓存与单飞串行锁，防止并发请求触发 Refresh Cookie 竞态吊销）。
#[allow(clippy::too_many_arguments)]
async fn ensure_web_session_auth(
    state: &ZhudongState,
    base_url: &str,
    quota_per_unit: i64,
    user_id: Option<i64>,
    cookie: String,
    expected_generation: u64,
    force_refresh: bool,
    failed_access_token: Option<&str>,
) -> Result<ZhudongAuth, String> {
    if let Some(cache) = state.get_web_token_cache(expected_generation) {
        if cache.bearer_refresh_unsupported {
            return if force_refresh {
                Err("网页登录会话已失效，请重新登录诛冬API".to_string())
            } else {
                Ok(ZhudongAuth::WebSession {
                    cookie,
                    access_token: None,
                    user_id,
                })
            };
        }
        if !force_refresh {
            if let Some(token) = cache.access_token {
                let now = chrono::Utc::now().timestamp();
                if cache
                    .expires_at
                    .is_none_or(|exp| now + WEB_TOKEN_REFRESH_LEEWAY_SECS < exp)
                {
                    return Ok(ZhudongAuth::WebSession {
                        cookie,
                        access_token: Some(token),
                        user_id,
                    });
                }
            }
        }
    }

    let _refresh_guard = state.web_refresh_lock.lock().await;
    if state.current_session_generation() != expected_generation {
        return Err("登录状态已变更，请重试".to_string());
    }

    // 持锁二次检查：若并发请求中已有同伴刚完成刷新，直接复用新鲜 Bearer Token，绝不重复消费 Refresh Cookie
    let cached_before = state.get_web_token_cache(expected_generation);
    if let Some(ref cache) = cached_before {
        if cache.bearer_refresh_unsupported {
            return if force_refresh {
                Err("网页登录会话已失效，请重新登录诛冬API".to_string())
            } else {
                Ok(ZhudongAuth::WebSession {
                    cookie,
                    access_token: None,
                    user_id,
                })
            };
        }
        if let Some(ref token) = cache.access_token {
            let now = chrono::Utc::now().timestamp();
            let fresh = cache
                .expires_at
                .is_none_or(|exp| now + WEB_TOKEN_REFRESH_LEEWAY_SECS < exp);
            let rotated_by_peer = failed_access_token.is_none_or(|failed| failed != token.as_str());
            if fresh && (!force_refresh || rotated_by_peer) {
                return Ok(ZhudongAuth::WebSession {
                    cookie,
                    access_token: Some(token.clone()),
                    user_id,
                });
            }
        }
    }

    // 重新原子读取持久化层最新轮换的 Cookie 与代际号，避免发送过期旧 Cookie 或登出后误用残留 Cookie
    let store_sec = state.store.clone();
    let session_gen_sec = state.session_generation.clone();
    let latest_cookie = tauri::async_runtime::spawn_blocking(move || {
        let (cur_gen, snap, secrets) =
            store_sec.snapshot_and_secrets_with_generation(&session_gen_sec)?;
        if cur_gen != expected_generation
            || snap.auth_mode.as_deref() != Some(AUTH_MODE_WEB_SESSION)
        {
            return Ok::<Option<String>, anyhow::Error>(None);
        }
        Ok(secrets.web_cookie)
    })
    .await
    .map_err(|e| format!("读取本地安全凭据任务失败: {e}"))?
    .map_err(|e| format!("读取本地安全凭据失败: {e}"))?
    .ok_or_else(|| "登录状态已变更，请重试".to_string())?;

    let expected_sid = cached_before.as_ref().and_then(|c| c.session_sid.clone());
    match exchange_web_refresh_with_retry(
        base_url,
        &latest_cookie,
        expected_sid.as_deref(),
        quota_per_unit,
    )
    .await
    {
        WebAuthRefreshResult::Refreshed(bundle) => {
            let bundle = *bundle;
            let persisted_cookie = persist_refreshed_cookie_deltas(
                state,
                expected_generation,
                bundle.cookie_deltas,
                true,
            )
            .await;
            let effective_cookie = persisted_cookie
                .or(bundle.refreshed_cookie)
                .unwrap_or(latest_cookie);
            state.set_web_token_cache(
                expected_generation,
                bundle.access_token.clone(),
                bundle.access_expires_at,
                bundle.session_sid,
                false,
            );
            Ok(ZhudongAuth::WebSession {
                cookie: effective_cookie,
                access_token: bundle.access_token,
                user_id,
            })
        }
        WebAuthRefreshResult::Unsupported => {
            state.set_web_token_cache(expected_generation, None, None, None, true);
            if force_refresh {
                Err("网页登录会话已失效，请重新登录诛冬API".to_string())
            } else {
                Ok(ZhudongAuth::WebSession {
                    cookie: latest_cookie,
                    access_token: None,
                    user_id,
                })
            }
        }
        WebAuthRefreshResult::Unauthorized => {
            state.clear_web_token_cache();
            Err("网页登录会话已失效，请重新登录诛冬API".to_string())
        }
        other @ (WebAuthRefreshResult::Race
        | WebAuthRefreshResult::SessionMismatch
        | WebAuthRefreshResult::TransientError(_)) => {
            if let WebAuthRefreshResult::TransientError(err) = other {
                log::debug!("[ZhudongAuth] 刷新网页会话瞬时失败: {err}");
            }
            if !force_refresh {
                if let Some(cache) = cached_before {
                    let now = chrono::Utc::now().timestamp();
                    if let Some(token) = cache.access_token {
                        if cache.expires_at.is_none_or(|exp| now < exp) {
                            return Ok(ZhudongAuth::WebSession {
                                cookie: latest_cookie,
                                access_token: Some(token),
                                user_id,
                            });
                        }
                    }
                }
            }
            Err("刷新网页登录会话失败，请稍后重试或重新登录".to_string())
        }
    }
}

/// 异步版本：在 `spawn_blocking` 中单次持锁原子读取 `(session_generation, snapshot, secrets)`，
/// 对网页登录态自动换取/续期短期 Bearer JWT，供后续 Cookie 增量写回校验。
pub async fn resolve_account_auth(
    state: &ZhudongState,
) -> Result<(String, i64, ZhudongAuth, u64), String> {
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    let (base_url, quota_per_unit, auth, generation) =
        tauri::async_runtime::spawn_blocking(move || {
            resolve_account_auth_blocking(&store, &session_gen)
        })
        .await
        .map_err(|e| format!("读取认证凭据任务失败: {e}"))??;

    let effective_auth = match auth {
        ZhudongAuth::WebSession {
            cookie, user_id, ..
        } => {
            ensure_web_session_auth(
                state,
                &base_url,
                quota_per_unit,
                user_id,
                cookie,
                generation,
                false,
                None,
            )
            .await?
        }
        other => other,
    };

    Ok((base_url, quota_per_unit, effective_auth, generation))
}

/// 统一执行需要账号鉴权的站内接口调用：自动处理网页会话 Bearer JWT 预续期、响应 `Set-Cookie` 增量持久化
/// （绝不覆盖已轮换的 `new_api_refresh`），以及 401 失效时单飞刷新一次并无感重试。
pub async fn with_account_auth<T, F, Fut>(state: &ZhudongState, mut op: F) -> Result<T, String>
where
    F: FnMut(String, i64, ZhudongAuth) -> Fut,
    Fut: Future<Output = Result<(T, CookieDeltas), String>>,
{
    let (base_url, quota_per_unit, auth, session_gen) = resolve_account_auth(state).await?;
    match op(base_url.clone(), quota_per_unit, auth.clone()).await {
        Ok((val, deltas)) => {
            persist_refreshed_cookie_deltas(state, session_gen, deltas, false).await;
            Ok(val)
        }
        Err(err) if auth.is_web_session() && is_unauthorized_error(&err) => {
            let (cookie, user_id) = match &auth {
                ZhudongAuth::WebSession {
                    cookie, user_id, ..
                } => (cookie.clone(), *user_id),
                ZhudongAuth::AccessToken { .. } => return Err(err),
            };
            let refreshed_auth = ensure_web_session_auth(
                state,
                &base_url,
                quota_per_unit,
                user_id,
                cookie,
                session_gen,
                true,
                auth.web_access_token(),
            )
            .await?;
            let (val, deltas) = op(base_url, quota_per_unit, refreshed_auth).await?;
            persist_refreshed_cookie_deltas(state, session_gen, deltas, false).await;
            Ok(val)
        }
        Err(err) => Err(err),
    }
}

/// 若收到服务端返回的 `Set-Cookie` 增量，在 blocking 线程池内持锁校验会话代际号与登录模式，
/// 基于最新持久化 Cookie 原子合并写回；仅 `allow_refresh_rotation == true` 时允许轮换 `new_api_refresh`。
async fn persist_refreshed_cookie_deltas(
    state: &ZhudongState,
    expected_generation: u64,
    deltas: CookieDeltas,
    allow_refresh_rotation: bool,
) -> Option<String> {
    if deltas.is_empty() || state.current_session_generation() != expected_generation {
        return None;
    }
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        store.merge_web_cookie_deltas(
            &session_gen,
            expected_generation,
            &deltas,
            allow_refresh_rotation,
        )
    })
    .await
    {
        Ok(Ok(merged)) => merged,
        Ok(Err(err)) => {
            log::warn!("[ZhudongAuth] 轮换保存会话 Cookie 失败: {err}");
            None
        }
        Err(err) => {
            log::warn!("[ZhudongAuth] 轮换保存会话 Cookie 任务异常: {err}");
            None
        }
    }
}

/// 向前端广播认证快照变更
pub fn emit_auth_changed(app: &AppHandle, snapshot: &ZhudongSessionSnapshot) {
    if let Err(err) = app.emit(AUTH_CHANGED_EVENT, snapshot) {
        log::warn!("[ZhudongAuth] 广播 {AUTH_CHANGED_EVENT} 事件失败: {err}");
    }
}

fn cancel_login_poll_and_close_window(app: &AppHandle, state: &ZhudongState) -> u64 {
    let cancel_gen = state.login_poll_generation.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(webview) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let _ = webview.hide();
        #[cfg(target_os = "macos")]
        {
            // macOS 登录窗使用 incognito nonPersistentDataStore，直接关闭即自动销毁且绝不触碰主窗口存储
            let _ = webview.close();
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = webview.clear_all_browsing_data();
            let poll_gen = state.login_poll_generation.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if poll_gen.load(Ordering::SeqCst) == cancel_gen {
                    let _ = webview.close();
                }
            });
        }
    }
    cancel_gen
}

#[cfg(not(target_os = "macos"))]
async fn cleanup_login_profile_best_effort(
    app: &AppHandle,
    poll_gen: std::sync::Arc<AtomicU64>,
    expected_gen: u64,
) {
    let Ok(profile_dir) = app
        .path()
        .app_local_data_dir()
        .map(|dir| dir.join("zhudong-login-profile"))
    else {
        return;
    };
    if app.get_webview_window(LOGIN_WINDOW_LABEL).is_none() {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if poll_gen.load(Ordering::SeqCst) == expected_gen && profile_dir.exists() {
                let _ = std::fs::remove_dir_all(&profile_dir);
            }
        })
        .await;
        return;
    }

    // 登录窗口正在异步关闭：等待窗口退出后再尽力删除独立目录，避免下次重登自动复用旧账号 Cookie
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        for delay_ms in [350_u64, 300, 500] {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            if poll_gen.load(Ordering::SeqCst) != expected_gen {
                return;
            }
            if app_clone.get_webview_window(LOGIN_WINDOW_LABEL).is_some() {
                continue;
            }
            let dir = profile_dir.clone();
            let gen_ref = poll_gen.clone();
            let done = tauri::async_runtime::spawn_blocking(move || {
                if gen_ref.load(Ordering::SeqCst) != expected_gen || !dir.exists() {
                    return true;
                }
                std::fs::remove_dir_all(&dir).is_ok()
            })
            .await
            .unwrap_or(true);
            if done {
                return;
            }
        }
    });
}

/// 打开或聚焦独立网页安全登录弹窗，并启动 1200ms 后台会话接力监听（最长 15 分钟）。
///
/// 使用独立隔离的非无痕浏览器数据目录，避免 Windows WebView2 InPrivate 严格跟踪防护拦截
/// Cloudflare Turnstile 第三方存储与 `cf_clearance` 校验。
pub async fn open_login_window(
    app: AppHandle,
    state: &ZhudongState,
    path: Option<String>,
) -> Result<ZhudongLoginWindowResult, String> {
    let store = state.store.clone();
    #[cfg(not(target_os = "macos"))]
    let raw_profile_dir = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join("zhudong-login-profile"));

    let (stored_base, previous_refresh_cookie, _login_profile_dir) =
        tauri::async_runtime::spawn_blocking(move || {
            let (base, _) = store.base_url_and_unit();
            let prev_refresh = if store.snapshot().authenticated {
                store
                    .load_secrets()
                    .ok()
                    .and_then(|s| s.web_cookie)
                    .and_then(|hdr| extract_cookie_from_header(&hdr, REFRESH_COOKIE_NAME))
            } else {
                None
            };
            #[cfg(not(target_os = "macos"))]
            let profile_dir = raw_profile_dir.filter(|dir| std::fs::create_dir_all(dir).is_ok());
            #[cfg(target_os = "macos")]
            let profile_dir: Option<std::path::PathBuf> = None;
            (base, prev_refresh, profile_dir)
        })
        .await
        .map_err(|e| format!("读取站点配置失败: {e}"))?;

    let base_url = normalize_base_url(Some(&stored_base))?;
    let target_url = validate_same_origin_path(&base_url, path.as_deref())?;
    let target_url_str = target_url.to_string();
    let target_host = target_url
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .unwrap_or_default();

    if let Some(existing) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let host_matches = existing
            .url()
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .is_some_and(|h| !target_host.is_empty() && h == target_host);
        if path.is_some() || !host_matches {
            let _ = existing.navigate(target_url);
        }
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
    } else {
        let allowed_host = target_host;
        let builder =
            WebviewWindowBuilder::new(&app, LOGIN_WINDOW_LABEL, WebviewUrl::External(target_url))
                .title(LOGIN_WINDOW_TITLE)
                .inner_size(980.0, 720.0)
                .min_inner_size(640.0, 520.0)
                .center()
                .resizable(true)
                .disable_drag_drop_handler()
                .on_navigation(move |url| is_allowed_login_nav_url(url, &allowed_host))
                .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);

        #[cfg(target_os = "macos")]
        let builder = builder.incognito(true);

        #[cfg(not(target_os = "macos"))]
        let builder = if let Some(profile_dir) = _login_profile_dir {
            builder.data_directory(profile_dir)
        } else {
            builder
        };

        builder
            .build()
            .map_err(|e| format!("创建安全登录窗口失败: {e}"))?;
    }

    log::info!(
        "[ZhudongAuth] 已打开网页安全登录窗口: {}",
        crate::url_for_log(&target_url_str)
    );

    // 递增代际号，确保重开窗口不会留下重复轮询任务
    let generation = state.login_poll_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let poll_app = app.clone();
    let poll_base_url = base_url.clone();

    tauri::async_runtime::spawn(async move {
        poll_login_window(poll_app, poll_base_url, generation, previous_refresh_cookie).await;
    });

    Ok(ZhudongLoginWindowResult {
        opened: true,
        url: target_url_str,
    })
}

struct PollAuthSuccess {
    user: super::types::ZhudongUserProfile,
    final_cookie: String,
    bearer_token: Option<String>,
    bearer_expires_at: Option<i64>,
    session_sid: Option<String>,
    bearer_unsupported: bool,
}

async fn poll_login_window(
    app: AppHandle,
    base_url: String,
    generation: u64,
    previous_refresh_cookie: Option<String>,
) {
    let Ok(origin_url) = url::Url::parse(&base_url) else {
        return;
    };
    // 记录已明确被服务端拒绝（401）、已消费或属于旧账号的 new_api_refresh 值，防止切换账号时误复用旧会话
    let mut rejected_refresh_values: HashSet<String> = HashSet::new();
    if let Some(prev) = previous_refresh_cookie {
        rejected_refresh_values.insert(prev);
    }
    let mut last_probed_legacy_cookie = String::new();
    let mut refresh_endpoint_unsupported = false;

    for tick in 0..MAX_LOGIN_POLL_TICKS {
        tokio::time::sleep(LOGIN_POLL_INTERVAL).await;

        let Some(state) = app.try_state::<ZhudongState>() else {
            return;
        };
        if state.login_poll_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let Some(webview) = app.get_webview_window(LOGIN_WINDOW_LABEL) else {
            log::debug!("[ZhudongAuth] 登录窗口已关闭，结束后台监听");
            return;
        };

        let webview_for_cookies = webview.clone();
        let origin_for_cookies = origin_url.clone();
        let pairs = match tauri::async_runtime::spawn_blocking(move || {
            fetch_webview_cookies_blocking(webview_for_cookies, origin_for_cookies)
        })
        .await
        {
            Ok(Ok(list)) => list,
            Ok(Err(err)) => {
                if tick == 0 {
                    log::debug!("[ZhudongAuth] 读取登录窗口 Cookie 暂不可用: {err}");
                }
                continue;
            }
            Err(err) => {
                log::debug!("[ZhudongAuth] 读取登录窗口 Cookie 后台任务异常: {err}");
                continue;
            }
        };

        let cookie_header = compact_cookie_header(&pairs, MAX_STORED_COOKIE_BYTES);
        if cookie_header.is_empty() {
            continue;
        }

        let store_for_unit = state.store.clone();
        let (_, cached_unit) =
            match tauri::async_runtime::spawn_blocking(move || store_for_unit.base_url_and_unit())
                .await
            {
                Ok(pair) => pair,
                Err(_) => continue,
            };

        // 从裁剪后实际发送的 cookie_header 提取刷新 Cookie，确保检查值与实际发送值完全一致
        let refresh_cookie_val = extract_cookie_from_header(&cookie_header, REFRESH_COOKIE_NAME);

        // 优先走新版 new-api（new_api_refresh -> POST /api/user/auth/refresh 换取 Bearer JWT + 轮换 Refresh Cookie）
        let mut authenticated_bundle: Option<PollAuthSuccess> = None;

        if !refresh_endpoint_unsupported {
            if let Some(ref refresh_val) = refresh_cookie_val {
                if rejected_refresh_values.contains(refresh_val) {
                    continue;
                }
                log::info!("[ZhudongAuth] 检测到登录态刷新 Cookie，正在换取网页会话 Bearer 令牌");
                match exchange_web_refresh_with_retry(&base_url, &cookie_header, None, cached_unit)
                    .await
                {
                    WebAuthRefreshResult::Refreshed(bundle) => {
                        let bundle = *bundle;
                        let rotated_cookie = bundle
                            .refreshed_cookie
                            .clone()
                            .unwrap_or_else(|| cookie_header.clone());
                        let bearer_token = bundle.access_token.clone();
                        let auth = ZhudongAuth::WebSession {
                            cookie: rotated_cookie.clone(),
                            access_token: bearer_token.clone(),
                            user_id: bundle.user.as_ref().map(|u| u.id),
                        };

                        // 携带 Bearer 令牌调用 GET /api/user/self 获取完整用户余额画像；网络瞬时抖动时重试一次
                        let self_res =
                            match ZhudongClient::get_self(&base_url, &auth, cached_unit).await {
                                Ok(ok) => Ok(ok),
                                Err(first_err) if !is_unauthorized_error(&first_err) => {
                                    tokio::time::sleep(Duration::from_millis(350)).await;
                                    ZhudongClient::get_self(&base_url, &auth, cached_unit).await
                                }
                                Err(err) => Err(err),
                            };

                        match self_res {
                            Ok((user, deltas2)) => {
                                let final_cookie =
                                    apply_cookie_deltas(&rotated_cookie, &deltas2, false)
                                        .unwrap_or(rotated_cookie);
                                authenticated_bundle = Some(PollAuthSuccess {
                                    user,
                                    final_cookie,
                                    bearer_token,
                                    bearer_expires_at: bundle.access_expires_at,
                                    session_sid: bundle.session_sid,
                                    bearer_unsupported: false,
                                });
                            }
                            Err(err) => {
                                // refresh 已成功并轮换了 Refresh Cookie：若已拿到 bundle.user 仍落盘（绝不丢弃已轮换的新 Cookie）
                                if let Some(fallback_user) = bundle.user {
                                    log::warn!(
                                        "[ZhudongAuth] /api/user/self 首次回查异常，使用刷新接口用户信息完成接力: {err}"
                                    );
                                    authenticated_bundle = Some(PollAuthSuccess {
                                        user: fallback_user,
                                        final_cookie: rotated_cookie,
                                        bearer_token,
                                        bearer_expires_at: bundle.access_expires_at,
                                        session_sid: bundle.session_sid,
                                        bearer_unsupported: false,
                                    });
                                } else {
                                    log::warn!(
                                        "[ZhudongAuth] 网页会话校验 /api/user/self 未通过: {err}"
                                    );
                                    rejected_refresh_values.insert(refresh_val.clone());
                                    continue;
                                }
                            }
                        }
                    }
                    WebAuthRefreshResult::Unauthorized => {
                        rejected_refresh_values.insert(refresh_val.clone());
                        continue;
                    }
                    WebAuthRefreshResult::Unsupported => {
                        refresh_endpoint_unsupported = true;
                    }
                    WebAuthRefreshResult::TransientError(err) => {
                        log::debug!("[ZhudongAuth] 网页会话刷新暂未就绪: {err}");
                        continue;
                    }
                    WebAuthRefreshResult::Race | WebAuthRefreshResult::SessionMismatch => {
                        log::debug!("[ZhudongAuth] 网页会话刷新存在短暂竞态，稍后重试");
                        continue;
                    }
                }
            }
        }

        // 兜底兼容旧版纯 Cookie new-api（无 new_api_refresh 或 /api/user/auth/refresh 返回 404/405）
        if authenticated_bundle.is_none()
            && (refresh_endpoint_unsupported || refresh_cookie_val.is_none())
        {
            let has_legacy =
                extract_cookie_from_header(&cookie_header, LEGACY_SESSION_COOKIE_NAME).is_some();
            if !has_legacy && !refresh_endpoint_unsupported {
                // 尚未出现登录态 Cookie（仅 Cloudflare 校验 Cookie 等），静默等待用户完成登录
                continue;
            }
            if cookie_header == last_probed_legacy_cookie && tick % 3 != 0 {
                continue;
            }
            last_probed_legacy_cookie = cookie_header.clone();

            let auth = ZhudongAuth::WebSession {
                cookie: cookie_header.clone(),
                access_token: None,
                user_id: None,
            };
            let Ok((user, deltas)) = ZhudongClient::get_self(&base_url, &auth, cached_unit).await
            else {
                continue;
            };
            let final_cookie =
                apply_cookie_deltas(&cookie_header, &deltas, false).unwrap_or(cookie_header);
            authenticated_bundle = Some(PollAuthSuccess {
                user,
                final_cookie,
                bearer_token: None,
                bearer_expires_at: None,
                session_sid: None,
                bearer_unsupported: true,
            });
        }

        let Some(PollAuthSuccess {
            mut user,
            final_cookie,
            bearer_token,
            bearer_expires_at,
            session_sid,
            bearer_unsupported,
        }) = authenticated_bundle
        else {
            continue;
        };

        // 3. 获取站点最新 quota_per_unit 并重算 CNY（非阻塞容错）
        let quota_per_unit = ZhudongClient::get_site_status(&base_url)
            .await
            .map(|s| s.quota_per_unit)
            .unwrap_or(cached_unit);
        if quota_per_unit > 0 && quota_per_unit != cached_unit {
            user.quota_cny = super::types::quota_to_cny(user.quota, quota_per_unit);
            user.used_quota_cny = super::types::quota_to_cny(user.used_quota, quota_per_unit);
        }

        // 注意：绝不在被动网页登录中自动调用 GET /api/user/token，防止静默重置并作废用户原有 Access Token！

        // 4. 落盘前再次校验代际号，消除与 Access Token / API Key 登录或登出的 TOCTOU 竞态
        if state.login_poll_generation.load(Ordering::SeqCst) != generation {
            return;
        }

        let store_for_save = state.store.clone();
        let gen_counter = state.login_poll_generation.clone();
        let session_gen = state.session_generation.clone();
        let save_base_url = base_url.clone();
        let save_cookie = final_cookie.clone();
        let save_result = tauri::async_runtime::spawn_blocking(move || {
            store_for_save.save_web_session_if_current(
                &gen_counter,
                generation,
                &session_gen,
                &save_base_url,
                quota_per_unit,
                &save_cookie,
                None,
                user,
            )
        })
        .await;

        match save_result {
            Ok(Ok(Some((snapshot, committed_session_gen)))) => {
                // 广播事件与关闭窗口前再次确认代际号未被切换
                if state.login_poll_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                // 先预热内存 Bearer JWT 缓存，再广播登录事件，确保前端紧随其后的并发请求零额外 refresh 竞态
                state.set_web_token_cache(
                    committed_session_gen,
                    bearer_token,
                    bearer_expires_at,
                    session_sid,
                    bearer_unsupported,
                );
                log::info!(
                    "[ZhudongAuth] 网页安全登录成功 (user_id={:?})",
                    snapshot.user.as_ref().map(|u| u.id),
                );
                emit_auth_changed(&app, &snapshot);
                let _ = app.emit(WEB_LOGIN_COMPLETED_EVENT, &snapshot);
                // 先瞬间隐藏窗口提升体验；非 macOS 清理独立数据目录残留 Cookie，避免下次切换账号自动回登旧号
                // （macOS 使用 incognito nonPersistentDataStore，关闭窗口即自动销毁且绝不触碰主窗口存储）
                let _ = webview.hide();
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = webview.clear_all_browsing_data();
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                if state.login_poll_generation.load(Ordering::SeqCst) == generation {
                    let _ = webview.close();
                }
                return;
            }
            Ok(Ok(None)) => {
                log::debug!("[ZhudongAuth] 登录轮询代际已过期，放弃写入网页会话");
                return;
            }
            Ok(Err(err)) => {
                log::error!("[ZhudongAuth] 保存登录凭据失败: {err}");
                return;
            }
            Err(err) => {
                log::error!("[ZhudongAuth] 保存登录凭据后台任务异常: {err}");
                return;
            }
        }
    }

    log::info!("[ZhudongAuth] 登录窗口监听已达 15 分钟上限，停止轮询");
}

/// Access Token 登录（进阶/运维模式）
pub async fn login_with_access_token(
    app: &AppHandle,
    state: &ZhudongState,
    input: AccessTokenLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    let token = input.access_token.trim().to_string();
    if token.is_empty() {
        return Err("请输入有效的 Access Token".to_string());
    }
    let store_read = state.store.clone();
    let (current_base, current_unit) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    let quota_per_unit = ZhudongClient::get_site_status(&base_url)
        .await
        .map(|s| s.quota_per_unit)
        .unwrap_or(current_unit);

    let auth = ZhudongAuth::AccessToken {
        token: token.clone(),
        user_id: input.user_id,
    };
    let (user, _) = ZhudongClient::get_self(&base_url, &auth, quota_per_unit).await?;

    // 取消任何正在进行的网页登录轮询并关闭登录窗；会话代际号仅在落盘成功后于 store.lock 内原子递增
    cancel_login_poll_and_close_window(app, state);

    let state_for_commit = clone_zhudong_state(state);
    let store_save = state.store.clone();
    let save_base_url = base_url.clone();
    let save_token = token.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_access_token_session_with_commit(
            &save_base_url,
            quota_per_unit,
            &save_token,
            user,
            || {
                state_for_commit.bump_session_generation();
            },
        )
    })
    .await
    .map_err(|e| format!("保存登录凭据任务失败: {e}"))?
    .map_err(|e| format!("保存登录凭据失败: {e}"))?;

    log::info!(
        "[ZhudongAuth] Access Token 登录成功 (user_id={:?})",
        snapshot.user.as_ref().map(|u| u.id)
    );
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

/// 免登 API Key 极速接入（校验 `/v1/models` 或 billing 后安全入库）
pub async fn login_with_api_key(
    app: &AppHandle,
    state: &ZhudongState,
    input: ApiKeyLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    let normalized_key = normalize_api_key(&input.api_key);
    if normalized_key.is_empty() {
        return Err("请输入有效的 API Key（sk- 开头）".to_string());
    }
    let store_read = state.store.clone();
    let (current_base, current_unit) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    let probe = ZhudongClient::probe_api_key(&base_url, &normalized_key).await?;
    if !probe.valid {
        return Err(format!("API Key 校验未通过：{}", probe.message));
    }

    let quota_per_unit = ZhudongClient::get_site_status(&base_url)
        .await
        .map(|s| s.quota_per_unit)
        .unwrap_or(current_unit);

    // 取消任何正在进行的网页登录轮询并关闭登录窗；会话代际号仅在落盘成功后于 store.lock 内原子递增
    cancel_login_poll_and_close_window(app, state);

    let state_for_commit = clone_zhudong_state(state);
    let store_save = state.store.clone();
    let save_base_url = base_url.clone();
    let save_key = normalized_key.clone();
    let (resolved_group, _, _) =
        resolve_quick_key_group_and_models(input.group.as_deref(), &probe.models);
    let group = if resolved_group.is_empty() {
        input.group
    } else {
        Some(resolved_group)
    };
    let label = input.label;
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_api_key_session_with_commit(
            &save_base_url,
            quota_per_unit,
            &save_key,
            group,
            label,
            || {
                state_for_commit.bump_session_generation();
            },
        )
    })
    .await
    .map_err(|e| format!("保存 API Key 任务失败: {e}"))?
    .map_err(|e| format!("保存 API Key 失败: {e}"))?;

    log::info!(
        "[ZhudongAuth] API Key 极速接入成功 (key={}, models={})",
        snapshot.quick_api_key_masked.as_deref().unwrap_or("***"),
        probe.models.len()
    );
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

/// 刷新当前登录态与余额画像
pub async fn refresh_profile(
    app: &AppHandle,
    state: &ZhudongState,
) -> Result<ZhudongSessionSnapshot, String> {
    let store_read = state.store.clone();
    let session_gen_read = state.session_generation.clone();
    let (session_gen, current, secrets) = tauri::async_runtime::spawn_blocking(move || {
        store_read.snapshot_and_secrets_with_generation(&session_gen_read)
    })
    .await
    .map_err(|e| format!("读取本地会话任务失败: {e}"))?
    .map_err(|e| format!("读取本地会话失败: {e}"))?;
    if !current.authenticated {
        return Ok(current);
    }

    let quota_per_unit = ZhudongClient::get_site_status(&current.base_url)
        .await
        .map(|s| s.quota_per_unit)
        .unwrap_or(current.quota_per_unit);

    match current.auth_mode.as_deref() {
        Some(AUTH_MODE_API_KEY) => {
            let api_key = secrets
                .quick_api_key
                .ok_or_else(|| "本地快速 API Key 已失效，请重新接入".to_string())?;
            let probe = ZhudongClient::probe_api_key(&current.base_url, &api_key).await?;
            if !probe.valid {
                return Err(format!("API Key 状态异常：{}", probe.message));
            }
            let (resolved_group, _, _) = resolve_quick_key_group_and_models(
                current.quick_key_group.as_deref(),
                &probe.models,
            );
            let updated_quick_group = if !resolved_group.is_empty()
                && current.quick_key_group.as_deref() != Some(resolved_group.as_str())
            {
                Some(resolved_group)
            } else {
                None
            };
            let store_touch = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_touch.touch_last_synced_if_current(
                    &session_gen_arc,
                    session_gen,
                    Some(quota_per_unit),
                    updated_quick_group,
                )
            })
            .await
            .map_err(|e| format!("更新同步时间任务失败: {e}"))?
            .map_err(|e| format!("更新同步时间失败: {e}"))?;
            match maybe_updated {
                Some(updated) => {
                    emit_auth_changed(app, &updated);
                    Ok(updated)
                }
                None => {
                    let store_latest = state.store.clone();
                    tauri::async_runtime::spawn_blocking(move || store_latest.snapshot())
                        .await
                        .map_err(|e| format!("读取本地会话失败: {e}"))
                }
            }
        }
        Some(AUTH_MODE_WEB_SESSION) => {
            let user_id = current.user.as_ref().map(|u| u.id);

            // 优先使用网页 Refresh Cookie 换取/复用短期 Bearer JWT；若 401 自动强制刷新重试一次；
            // 彻底失效且存在持久 access_token 时清理死 Cookie 并提升为 Access Token 模式
            if let Some(cookie) = secrets.web_cookie {
                let web_res = match ensure_web_session_auth(
                    state,
                    &current.base_url,
                    quota_per_unit,
                    user_id,
                    cookie.clone(),
                    session_gen,
                    false,
                    None,
                )
                .await
                {
                    Ok(auth) => {
                        match ZhudongClient::get_self(&current.base_url, &auth, quota_per_unit)
                            .await
                        {
                            Ok(ok) => Ok(ok),
                            Err(err) if is_unauthorized_error(&err) => {
                                match ensure_web_session_auth(
                                    state,
                                    &current.base_url,
                                    quota_per_unit,
                                    user_id,
                                    cookie,
                                    session_gen,
                                    true,
                                    auth.web_access_token(),
                                )
                                .await
                                {
                                    Ok(auth2) => {
                                        ZhudongClient::get_self(
                                            &current.base_url,
                                            &auth2,
                                            quota_per_unit,
                                        )
                                        .await
                                    }
                                    Err(refresh_err) => Err(refresh_err),
                                }
                            }
                            Err(err) => Err(err),
                        }
                    }
                    Err(err) => Err(err),
                };

                match web_res {
                    Ok((user, deltas2)) => {
                        persist_refreshed_cookie_deltas(state, session_gen, deltas2, false).await;
                        let store_upd = state.store.clone();
                        let session_gen_arc = state.session_generation.clone();
                        let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                            store_upd.update_user_profile_if_current(
                                &session_gen_arc,
                                session_gen,
                                AUTH_MODE_WEB_SESSION,
                                user,
                                Some(quota_per_unit),
                            )
                        })
                        .await
                        .map_err(|e| format!("更新用户画像任务失败: {e}"))?
                        .map_err(|e| format!("更新用户画像失败: {e}"))?;
                        return match maybe_updated {
                            Some(updated) => {
                                emit_auth_changed(app, &updated);
                                Ok(updated)
                            }
                            None => {
                                let store_latest = state.store.clone();
                                tauri::async_runtime::spawn_blocking(move || {
                                    store_latest.snapshot()
                                })
                                .await
                                .map_err(|e| format!("读取本地会话失败: {e}"))
                            }
                        };
                    }
                    Err(web_err) => {
                        if let Some(token) = secrets.access_token {
                            let fallback_auth = ZhudongAuth::AccessToken {
                                token: token.clone(),
                                user_id,
                            };
                            if let Ok((user, _)) = ZhudongClient::get_self(
                                &current.base_url,
                                &fallback_auth,
                                quota_per_unit,
                            )
                            .await
                            {
                                let store_promote = state.store.clone();
                                let session_gen_arc = state.session_generation.clone();
                                let promote_base = current.base_url.clone();
                                let maybe_updated =
                                    tauri::async_runtime::spawn_blocking(move || {
                                        store_promote.promote_access_token_session_if_current(
                                            &session_gen_arc,
                                            session_gen,
                                            &promote_base,
                                            quota_per_unit,
                                            &token,
                                            user,
                                        )
                                    })
                                    .await
                                    .map_err(|e| format!("提升为 Access Token 模式任务失败: {e}"))?
                                    .map_err(|e| format!("提升为 Access Token 模式失败: {e}"))?;
                                return match maybe_updated {
                                    Some(updated) => {
                                        state.clear_web_token_cache();
                                        log::info!("[ZhudongAuth] 网页 Cookie 已失效，已清理死 Cookie 并切换为 Access Token 模式");
                                        emit_auth_changed(app, &updated);
                                        Ok(updated)
                                    }
                                    None => {
                                        let store_latest = state.store.clone();
                                        tauri::async_runtime::spawn_blocking(move || {
                                            store_latest.snapshot()
                                        })
                                        .await
                                        .map_err(|e| format!("读取本地会话失败: {e}"))
                                    }
                                };
                            }
                        }
                        return Err(web_err);
                    }
                }
            }

            if let Some(token) = secrets.access_token {
                let auth = ZhudongAuth::AccessToken {
                    token: token.clone(),
                    user_id,
                };
                let (user, _) =
                    ZhudongClient::get_self(&current.base_url, &auth, quota_per_unit).await?;
                let store_promote = state.store.clone();
                let session_gen_arc = state.session_generation.clone();
                let promote_base = current.base_url.clone();
                let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                    store_promote.promote_access_token_session_if_current(
                        &session_gen_arc,
                        session_gen,
                        &promote_base,
                        quota_per_unit,
                        &token,
                        user,
                    )
                })
                .await
                .map_err(|e| format!("提升为 Access Token 模式任务失败: {e}"))?
                .map_err(|e| format!("提升为 Access Token 模式失败: {e}"))?;
                return match maybe_updated {
                    Some(updated) => {
                        state.clear_web_token_cache();
                        emit_auth_changed(app, &updated);
                        Ok(updated)
                    }
                    None => {
                        let store_latest = state.store.clone();
                        tauri::async_runtime::spawn_blocking(move || store_latest.snapshot())
                            .await
                            .map_err(|e| format!("读取本地会话失败: {e}"))
                    }
                };
            }

            Err("会话凭据已失效，请重新登录".to_string())
        }
        Some(AUTH_MODE_ACCESS_TOKEN) => {
            let token = secrets
                .access_token
                .ok_or_else(|| "Access Token 凭据缺失，请重新登录".to_string())?;
            let auth = ZhudongAuth::AccessToken {
                token,
                user_id: current.user.as_ref().map(|u| u.id),
            };
            let (user, _) =
                ZhudongClient::get_self(&current.base_url, &auth, quota_per_unit).await?;
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_user_profile_if_current(
                    &session_gen_arc,
                    session_gen,
                    AUTH_MODE_ACCESS_TOKEN,
                    user,
                    Some(quota_per_unit),
                )
            })
            .await
            .map_err(|e| format!("更新用户画像任务失败: {e}"))?
            .map_err(|e| format!("更新用户画像失败: {e}"))?;
            match maybe_updated {
                Some(updated) => {
                    emit_auth_changed(app, &updated);
                    Ok(updated)
                }
                None => {
                    let store_latest = state.store.clone();
                    tauri::async_runtime::spawn_blocking(move || store_latest.snapshot())
                        .await
                        .map_err(|e| format!("读取本地会话失败: {e}"))
                }
            }
        }
        _ => Ok(current),
    }
}

/// 登出并清空全部本地安全凭据
pub async fn logout(
    app: &AppHandle,
    state: &ZhudongState,
) -> Result<ZhudongSessionSnapshot, String> {
    // 先终止登录轮询并关闭登录窗；会话代际号仅在清库成功后于 store.lock 内原子递增
    #[cfg_attr(target_os = "macos", allow(unused_variables))]
    let cancel_gen = cancel_login_poll_and_close_window(app, state);
    let state_for_commit = clone_zhudong_state(state);
    let store = state.store.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store.clear_session_with_commit(|| {
            state_for_commit.bump_session_generation();
        })
    })
    .await
    .map_err(|e| format!("清除本地凭据任务失败: {e}"))?
    .map_err(|e| format!("清除本地凭据失败: {e}"))?;
    #[cfg(not(target_os = "macos"))]
    cleanup_login_profile_best_effort(app, state.login_poll_generation.clone(), cancel_gen).await;
    log::info!("[ZhudongAuth] 已登出并清除本地安全凭据");
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_nav_allowlist_permits_trusted_https_hosts_and_blocks_others() {
        for ok in [
            "about:blank",
            "about:srcdoc",
            "blob:https://challenges.cloudflare.com/abc-123",
            "blob:https://zdai.xyz/frame-1",
            "https://zdai.xyz/sign-in",
            "https://sub.zdai.xyz/oauth",
            "https://zdai.xyz/",
            "https://custom.example.com/login",
            "https://challenges.cloudflare.com/turnstile/v0",
            "https://cdn.cloudflare.com/script.js",
            "https://static.cloudflareinsights.com/beacon.min.js",
            "https://edge.cloudflare.net/challenge",
            "https://verify.turnstile.com/widget",
            "https://github.com/login/oauth/authorize",
            "https://api.github.com/user",
            "https://linux.do/session",
            "https://connect.linux.do/oauth2/authorize",
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://open.weixin.qq.com/connect/qrconnect",
            "https://graph.qq.com/oauth2.0/authorize",
        ] {
            let parsed = url::Url::parse(ok).unwrap();
            assert!(
                is_allowed_login_nav_url(&parsed, "custom.example.com"),
                "should allow {ok}"
            );
        }

        for bad in [
            "about:settings",
            "blob:https://evil.example.com/phish",
            "blob:http://zdai.xyz/frame",
            "http://zdai.xyz/sign-in",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>hi</h1>",
            "https://evil.example.com/phish",
            "https://evilzdai.xyz/sign-in",
            "https://evilcloudflare.com/turnstile",
            "https://evil.github.com/login",
            "https://127.0.0.1/admin",
        ] {
            let parsed = url::Url::parse(bad).unwrap();
            assert!(
                !is_allowed_login_nav_url(&parsed, "zdai.xyz"),
                "must block {bad}"
            );
        }
    }

    #[test]
    fn cookie_domain_matches_rfc6265_suffixes_and_rejects_spoofs() {
        assert!(cookie_domain_matches(Some("zdai.xyz"), "zdai.xyz"));
        assert!(cookie_domain_matches(Some(".zdai.xyz"), "zdai.xyz"));
        assert!(cookie_domain_matches(Some(".zdai.xyz"), "sub.zdai.xyz"));
        assert!(cookie_domain_matches(Some("zdai.xyz"), "SUB.ZDAI.XYZ"));
        assert!(!cookie_domain_matches(Some("zdai.xyz"), "evilzdai.xyz"));
        assert!(!cookie_domain_matches(Some(".xyz"), "zdai.xyz"));
        assert!(!cookie_domain_matches(Some("xyz"), "zdai.xyz"));
        assert!(!cookie_domain_matches(Some("sub.zdai.xyz"), "zdai.xyz"));
        assert!(!cookie_domain_matches(
            Some("other.example.com"),
            "zdai.xyz"
        ));
        assert!(!cookie_domain_matches(Some("."), "zdai.xyz"));
        assert!(!cookie_domain_matches(None, "zdai.xyz"));
        assert!(cookie_domain_matches(Some("127.0.0.1"), "127.0.0.1"));
        assert!(!cookie_domain_matches(Some(".0.0.1"), "127.0.0.1"));
    }

    #[tokio::test]
    async fn ensure_web_session_auth_short_circuits_force_refresh_when_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let state = ZhudongState::new(dir.path().to_path_buf());
        let session_gen = state.current_session_generation();
        state.set_web_token_cache(session_gen, None, None, None, true);

        let auth = ensure_web_session_auth(
            &state,
            "https://zdai.xyz",
            500_000,
            Some(1),
            "session=abc".into(),
            session_gen,
            false,
            None,
        )
        .await
        .expect("non-forced call should fall back to legacy cookie session");
        assert!(auth.is_web_session());
        assert_eq!(auth.web_access_token(), None);

        let err = ensure_web_session_auth(
            &state,
            "https://zdai.xyz",
            500_000,
            Some(1),
            "session=abc".into(),
            session_gen,
            true,
            None,
        )
        .await
        .expect_err("forced refresh when unsupported must return session-expired immediately");
        assert!(err.contains("失效"));
    }

    #[test]
    fn extract_cookie_value_and_legacy_session_detection() {
        let pairs = vec![
            ("cf_clearance".to_string(), "cf123".to_string()),
            ("New_Api_Refresh".to_string(), "  rt_abc_999  ".to_string()),
        ];
        assert_eq!(
            extract_cookie_value(&pairs, REFRESH_COOKIE_NAME),
            Some("rt_abc_999")
        );
        assert!(!has_legacy_session_cookie(&pairs));

        let legacy = vec![("session".to_string(), "sess_old".to_string())];
        assert_eq!(extract_cookie_value(&legacy, REFRESH_COOKIE_NAME), None);
        assert!(has_legacy_session_cookie(&legacy));

        let empty_val = vec![("new_api_refresh".to_string(), "   ".to_string())];
        assert_eq!(extract_cookie_value(&empty_val, REFRESH_COOKIE_NAME), None);

        assert_eq!(
            extract_cookie_from_header(
                "cf_clearance=abc; new_api_refresh=tok_123; foo=bar",
                REFRESH_COOKIE_NAME
            )
            .as_deref(),
            Some("tok_123")
        );
        assert_eq!(
            extract_cookie_from_header("cf_clearance=abc", REFRESH_COOKIE_NAME),
            None
        );
    }
}
