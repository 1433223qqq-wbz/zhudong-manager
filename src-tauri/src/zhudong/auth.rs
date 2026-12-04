//! 诛冬AI管家三模式认证服务（安全网页登录接力 / Access Token / 免登 API Key）。
//!
//! - 严禁绕过 Turnstile 或任何反机器人验证；网页登录通过独立隐身 Tauri WebView 窗口由用户自然完成
//! - 严禁在日志中输出明文 Cookie、Access Token 或 API Key

use std::net::IpAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use super::client::{compact_cookie_header, ZhudongAuth, ZhudongClient, MAX_STORED_COOKIE_BYTES};
use super::store::ZhudongStore;
use super::types::{
    normalize_api_key, normalize_base_url, validate_same_origin_path, AccessTokenLoginInput,
    ApiKeyLoginInput, ZhudongLoginWindowResult, ZhudongSessionSnapshot, AUTH_CHANGED_EVENT,
    AUTH_MODE_ACCESS_TOKEN, AUTH_MODE_API_KEY, AUTH_MODE_WEB_SESSION, LOGIN_WINDOW_LABEL,
    WEB_LOGIN_COMPLETED_EVENT,
};
use super::ZhudongState;

const LOGIN_WINDOW_TITLE: &str = "登录诛冬API — 安全网页认证";
const LOGIN_POLL_INTERVAL: Duration = Duration::from_millis(1200);
/// 10 分钟 = 600 秒 ≈ 500 次 1200ms 轮询
const MAX_LOGIN_POLL_TICKS: usize = 500;

/// 校验安全登录 WebView 允许跳转的 URL 白名单：仅允许 `https://` 且目标主机在受信任登录/人机校验域内。
pub(crate) fn is_allowed_login_nav_url(url: &url::Url, allowed_host: &str) -> bool {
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
    if host == "wbzai.cn" || host.ends_with(".wbzai.cn") {
        return true;
    }
    if host == "challenges.cloudflare.com" || host.ends_with(".cloudflare.com") {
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

/// RFC 6265 域名后缀匹配（剥离 Cookie 域名前导 `.`，兼容 macOS WKWebView 返回 `.zzz.wbzai.cn` / `.wbzai.cn`）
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
    host.ends_with(&format!(".{dom}"))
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

    let collected = catch_unwind(AssertUnwindSafe(|| {
        let map_fallback = |list: Vec<tauri::webview::Cookie<'static>>| {
            list.into_iter()
                .filter(|c| {
                    c.domain()
                        .map(|d| cookie_domain_matches(Some(d), &target_host))
                        .unwrap_or(true)
                })
                .map(|c| (c.name().to_string(), c.value().to_string()))
                .collect::<Vec<_>>()
        };

        match webview.cookies() {
            Ok(list) => {
                let filtered: Vec<(String, String)> = list
                    .into_iter()
                    .filter(|c| cookie_domain_matches(c.domain(), &target_host))
                    .map(|c| (c.name().to_string(), c.value().to_string()))
                    .collect();
                if !filtered.is_empty() {
                    return Ok(filtered);
                }
                webview
                    .cookies_for_url(origin_url.clone())
                    .map(map_fallback)
            }
            Err(_) => webview
                .cookies_for_url(origin_url.clone())
                .map(map_fallback),
        }
    }));

    match collected {
        Ok(Ok(pairs)) => Ok(pairs),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("登录窗口已并发关闭（已捕获 WebView Cookie 读取异常）".to_string()),
    }
}

/// 同步版本：在 blocking 线程内构造当前会话可用的站内控制面鉴权上下文（`web_session` 或 `access_token`）
pub fn resolve_account_auth_blocking(
    store: &ZhudongStore,
) -> Result<(String, i64, ZhudongAuth), String> {
    let snapshot = store.snapshot();
    let secrets = store
        .load_secrets()
        .map_err(|e| format!("读取本地安全凭据失败: {e}"))?;
    let user_id = snapshot.user.as_ref().map(|u| u.id);

    match snapshot.auth_mode.as_deref() {
        Some(AUTH_MODE_WEB_SESSION) => {
            if let Some(cookie) = secrets.web_cookie {
                return Ok((
                    snapshot.base_url,
                    snapshot.quota_per_unit,
                    ZhudongAuth::WebSession { cookie, user_id },
                ));
            }
            if let Some(token) = secrets.access_token {
                return Ok((
                    snapshot.base_url,
                    snapshot.quota_per_unit,
                    ZhudongAuth::AccessToken { token, user_id },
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
            ))
        }
        Some(AUTH_MODE_API_KEY) => Err(
            "当前为免登 API Key 极速模式，该操作需要登录诛冬账号（网页登录或 Access Token）"
                .to_string(),
        ),
        _ => Err("尚未登录诛冬API，请先完成登录".to_string()),
    }
}

/// 异步版本：在 `spawn_blocking` 中读取 OS 凭据与本地会话文件，绝不阻塞 Tokio async worker；
/// 同时捕获读取前的 `session_generation` 供后续 Cookie 轮换写回校验。
pub async fn resolve_account_auth(
    state: &ZhudongState,
) -> Result<(String, i64, ZhudongAuth, u64), String> {
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let generation = session_gen.load(Ordering::SeqCst);
        let (base_url, quota_per_unit, auth) = resolve_account_auth_blocking(&store)?;
        Ok((base_url, quota_per_unit, auth, generation))
    })
    .await
    .map_err(|e| format!("读取认证凭据任务失败: {e}"))?
}

/// 若收到服务端轮换的新 `Set-Cookie`，在 blocking 线程池内校验会话代际号与登录模式后静默写回安全存储
pub async fn persist_refreshed_cookie(
    state: &ZhudongState,
    expected_generation: u64,
    refreshed: Option<String>,
) {
    let Some(cookie) = refreshed else {
        return;
    };
    if state.current_session_generation() != expected_generation {
        return;
    }
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        store.update_web_cookie(&session_gen, expected_generation, &cookie)
    })
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => log::warn!("[ZhudongAuth] 轮换保存会话 Cookie 失败: {err}"),
        Err(err) => log::warn!("[ZhudongAuth] 轮换保存会话 Cookie 任务异常: {err}"),
    }
}

/// 向前端广播认证快照变更
pub fn emit_auth_changed(app: &AppHandle, snapshot: &ZhudongSessionSnapshot) {
    if let Err(err) = app.emit(AUTH_CHANGED_EVENT, snapshot) {
        log::warn!("[ZhudongAuth] 广播 {AUTH_CHANGED_EVENT} 事件失败: {err}");
    }
}

fn cancel_login_poll_and_close_window(app: &AppHandle, state: &ZhudongState) {
    state.login_poll_generation.fetch_add(1, Ordering::SeqCst);
    if let Some(webview) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let _ = webview.close();
    }
}

/// 打开或聚焦独立隐身网页安全登录弹窗，并启动 1200ms 后台会话接力监听（最长 10 分钟）。
pub async fn open_login_window(
    app: AppHandle,
    state: &ZhudongState,
    path: Option<String>,
) -> Result<ZhudongLoginWindowResult, String> {
    let store = state.store.clone();
    let (stored_base, _) = tauri::async_runtime::spawn_blocking(move || store.base_url_and_unit())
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
                .incognito(true)
                .disable_drag_drop_handler()
                .on_navigation(move |url| is_allowed_login_nav_url(url, &allowed_host))
                .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);

        builder
            .build()
            .map_err(|e| format!("创建安全登录窗口失败: {e}"))?;
    }

    log::info!(
        "[ZhudongAuth] 已打开隐身网页登录窗口: {}",
        crate::url_for_log(&target_url_str)
    );

    // 递增代际号，确保重开窗口不会留下重复轮询任务
    let generation = state.login_poll_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let poll_app = app.clone();
    let poll_base_url = base_url.clone();

    tauri::async_runtime::spawn(async move {
        poll_login_window(poll_app, poll_base_url, generation).await;
    });

    Ok(ZhudongLoginWindowResult {
        opened: true,
        url: target_url_str,
    })
}

async fn poll_login_window(app: AppHandle, base_url: String, generation: u64) {
    let Ok(origin_url) = url::Url::parse(&base_url) else {
        return;
    };
    let mut last_probed_cookie = String::new();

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

        // Cookie 未变化时降频探测（每 3 轮一次），避免登录前高频请求
        if cookie_header == last_probed_cookie && tick % 3 != 0 {
            continue;
        }
        last_probed_cookie = cookie_header.clone();

        // 1. 尝试刷新会话 Cookie，吸收服务端可能签发的新 Cookie
        let effective_cookie = ZhudongClient::refresh_web_auth(&base_url, &cookie_header)
            .await
            .unwrap_or(cookie_header);

        let store_for_unit = state.store.clone();
        let (_, cached_unit) =
            match tauri::async_runtime::spawn_blocking(move || store_for_unit.base_url_and_unit())
                .await
            {
                Ok(pair) => pair,
                Err(_) => continue,
            };

        let auth = ZhudongAuth::WebSession {
            cookie: effective_cookie.clone(),
            user_id: None,
        };

        // 2. 校验 GET /api/user/self 是否已处于有效登录态
        let Ok((mut user, refreshed)) =
            ZhudongClient::get_self(&base_url, &auth, cached_unit).await
        else {
            continue;
        };
        let final_cookie = refreshed.unwrap_or(effective_cookie);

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
            Ok(Ok(Some(snapshot))) => {
                // 广播事件与关闭窗口前再次确认代际号未被切换
                if state.login_poll_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                log::info!(
                    "[ZhudongAuth] 网页安全登录成功 (user_id={:?})",
                    snapshot.user.as_ref().map(|u| u.id),
                );
                emit_auth_changed(&app, &snapshot);
                let _ = app.emit(WEB_LOGIN_COMPLETED_EVENT, &snapshot);
                let _ = webview.close();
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

    log::info!("[ZhudongAuth] 登录窗口监听已达 10 分钟上限，停止轮询");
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

    // 取消任何正在进行的网页登录轮询并关闭登录窗，递增会话代际号防止并发请求覆盖
    cancel_login_poll_and_close_window(app, state);
    state.bump_session_generation();

    let store_save = state.store.clone();
    let save_base_url = base_url.clone();
    let save_token = token.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_access_token_session(&save_base_url, quota_per_unit, &save_token, user)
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

    // 取消任何正在进行的网页登录轮询并关闭登录窗，递增会话代际号防止并发请求覆盖
    cancel_login_poll_and_close_window(app, state);
    state.bump_session_generation();

    let store_save = state.store.clone();
    let save_base_url = base_url.clone();
    let save_key = normalized_key.clone();
    let group = input.group;
    let label = input.label;
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_api_key_session(&save_base_url, quota_per_unit, &save_key, group, label)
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
    let session_gen = state.current_session_generation();
    let store_snap = state.store.clone();
    let current = tauri::async_runtime::spawn_blocking(move || store_snap.snapshot())
        .await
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
            let store_sec = state.store.clone();
            let secrets = tauri::async_runtime::spawn_blocking(move || store_sec.load_secrets())
                .await
                .map_err(|e| format!("读取安全凭据任务失败: {e}"))?
                .map_err(|e| format!("读取安全凭据失败: {e}"))?;
            let api_key = secrets
                .quick_api_key
                .ok_or_else(|| "本地快速 API Key 已失效，请重新接入".to_string())?;
            let probe = ZhudongClient::probe_api_key(&current.base_url, &api_key).await?;
            if !probe.valid {
                return Err(format!("API Key 状态异常：{}", probe.message));
            }
            let store_touch = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_touch.touch_last_synced_if_current(
                    &session_gen_arc,
                    session_gen,
                    Some(quota_per_unit),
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
            let store_sec = state.store.clone();
            let secrets = tauri::async_runtime::spawn_blocking(move || store_sec.load_secrets())
                .await
                .map_err(|e| format!("读取安全凭据任务失败: {e}"))?
                .map_err(|e| format!("读取安全凭据失败: {e}"))?;
            let user_id = current.user.as_ref().map(|u| u.id);

            // 优先使用网页 Cookie 刷新；失败且存在持久 access_token 时清理失效 Cookie 并提升为 Access Token 模式
            if let Some(cookie) = secrets.web_cookie {
                let refreshed_cookie =
                    ZhudongClient::refresh_web_auth(&current.base_url, &cookie).await;
                let effective_cookie = refreshed_cookie.clone().unwrap_or(cookie);
                let auth = ZhudongAuth::WebSession {
                    cookie: effective_cookie,
                    user_id,
                };
                match ZhudongClient::get_self(&current.base_url, &auth, quota_per_unit).await {
                    Ok((user, cookie2)) => {
                        persist_refreshed_cookie(state, session_gen, cookie2.or(refreshed_cookie))
                            .await;
                        let store_upd = state.store.clone();
                        let session_gen_arc = state.session_generation.clone();
                        let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                            store_upd.update_user_profile_if_current(
                                &session_gen_arc,
                                session_gen,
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
            let (base_url, _, auth, resolved_gen) = resolve_account_auth(state).await?;
            let (user, _) = ZhudongClient::get_self(&base_url, &auth, quota_per_unit).await?;
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_user_profile_if_current(
                    &session_gen_arc,
                    resolved_gen,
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
    // 递增会话代际号，立即阻断在途请求回写刷新 Cookie，再终止登录轮询并清库
    state.bump_session_generation();
    cancel_login_poll_and_close_window(app, state);
    let store = state.store.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || store.clear_session())
        .await
        .map_err(|e| format!("清除本地凭据任务失败: {e}"))?
        .map_err(|e| format!("清除本地凭据失败: {e}"))?;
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
            "https://zzz.wbzai.cn/sign-in",
            "https://sub.wbzai.cn/oauth",
            "https://wbzai.cn/",
            "https://custom.example.com/login",
            "https://challenges.cloudflare.com/turnstile/v0",
            "https://cdn.cloudflare.com/script.js",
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
            "http://zzz.wbzai.cn/sign-in",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>hi</h1>",
            "https://evil.example.com/phish",
            "https://evilwbzai.cn/sign-in",
            "https://evilcloudflare.com/turnstile",
            "https://evil.github.com/login",
            "https://127.0.0.1/admin",
        ] {
            let parsed = url::Url::parse(bad).unwrap();
            assert!(
                !is_allowed_login_nav_url(&parsed, "zzz.wbzai.cn"),
                "must block {bad}"
            );
        }
    }

    #[test]
    fn cookie_domain_matches_rfc6265_suffixes_and_rejects_spoofs() {
        assert!(cookie_domain_matches(Some("zzz.wbzai.cn"), "zzz.wbzai.cn"));
        assert!(cookie_domain_matches(Some(".zzz.wbzai.cn"), "zzz.wbzai.cn"));
        assert!(cookie_domain_matches(Some(".wbzai.cn"), "zzz.wbzai.cn"));
        assert!(cookie_domain_matches(Some("wbzai.cn"), "ZZZ.WBZAI.CN"));
        assert!(!cookie_domain_matches(Some("wbzai.cn"), "evilwbzai.cn"));
        assert!(!cookie_domain_matches(
            Some("sub.zzz.wbzai.cn"),
            "zzz.wbzai.cn"
        ));
        assert!(!cookie_domain_matches(
            Some("other.example.com"),
            "zzz.wbzai.cn"
        ));
        assert!(!cookie_domain_matches(Some("."), "zzz.wbzai.cn"));
        assert!(!cookie_domain_matches(None, "zzz.wbzai.cn"));
        assert!(cookie_domain_matches(Some("127.0.0.1"), "127.0.0.1"));
        assert!(!cookie_domain_matches(Some(".0.0.1"), "127.0.0.1"));
    }
}
