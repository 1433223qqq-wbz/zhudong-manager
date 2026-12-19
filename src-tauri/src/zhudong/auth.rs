//! 诛冬AI管家三轨原生认证服务（Sub2API v2.4.63-zhudong）：
//!
//! 1. `password_jwt`：原生账密直连 `POST /api/v1/auth/login` + 可选 2FA `POST /api/v1/auth/login/2fa`，
//!    `tokio::sync::Mutex` 单飞锁串行调用 `POST /api/v1/auth/refresh` 并原子持久化新 `refresh_token`，
//!    登出调 `POST /api/v1/auth/logout`。
//! 2. `personal_api_key`（`uak_...`）：使用 `X-API-Key`（绝不附带 `New-Api-User`），免疫 IP/UA 漂移，
//!    经 `GET /api/v1/auth/me` + `GET /api/v1/user/profile` 校验并读取 `allow_api_key_write`。
//! 3. `api_key`（`sk-...`）：免登轻量模式，优先经 `/v1/account/*` 与 `/v1/models` 探测状态与分组。
//! 4. 升级过渡兼容：平滑识别 v0.1.x 残留非 `uak_` PAT 并打标 `legacyPatDeprecated: true` 引导升级。
//!
//! 严禁在日志中输出明文密码、TOTP 码、JWT、`refresh_token`、`uak_` 或 `sk-`。

use std::future::Future;
use std::sync::atomic::AtomicU64;

use tauri::{AppHandle, Emitter};

use super::client::{
    is_unauthorized_error, JwtRefreshResult, NativeAuthSessionBundle, NativeLoginOutcome,
    ZhudongAuth, ZhudongClient,
};
use super::store::{StoredSecrets, ZhudongStore};
use super::types::{
    is_personal_api_key, normalize_api_key, normalize_base_url, resolve_quick_key_group_and_models,
    ApiKeyLoginInput, PasswordLoginInput, PasswordLoginResult, PersonalApiKeyLoginInput,
    TwoFactorLoginInput, ZhudongSessionSnapshot, ZhudongUserProfile, AUTH_CHANGED_EVENT,
    AUTH_MODE_API_KEY, AUTH_MODE_LEGACY_PAT, AUTH_MODE_PASSWORD_JWT, AUTH_MODE_PERSONAL_API_KEY,
    DEFAULT_QUOTA_PER_UNIT,
};
use super::ZhudongState;

/// JWT 提前续期窗口（到期前 60 秒主动单飞刷新）
const JWT_REFRESH_LEEWAY_SECS: i64 = 60;

/// 向前端广播认证快照变更
pub fn emit_auth_changed(app: &AppHandle, snapshot: &ZhudongSessionSnapshot) {
    if let Err(err) = app.emit(AUTH_CHANGED_EVENT, snapshot) {
        log::warn!("[ZhudongAuth] 广播 {AUTH_CHANGED_EVENT} 事件失败: {err}");
    }
}

/// 在单次持锁下原子读取 `(base_url, auth, session_generation, secrets)`
fn resolve_account_auth_blocking(
    store: &ZhudongStore,
    session_generation: &AtomicU64,
) -> Result<(String, ZhudongAuth, u64, StoredSecrets), String> {
    let (generation, snapshot, secrets) = store
        .snapshot_and_secrets_with_generation(session_generation)
        .map_err(|e| format!("读取本地安全凭据失败: {e}"))?;
    let user_id = snapshot.user.as_ref().map(|u| u.id);

    match snapshot.auth_mode.as_deref() {
        Some(AUTH_MODE_PASSWORD_JWT) => {
            let access_token = secrets.jwt_access_token.clone().unwrap_or_default();
            if access_token.trim().is_empty()
                && secrets
                    .jwt_refresh_token
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
            {
                return Err("[UNAUTHORIZED] 登录会话凭据缺失，请重新登录诛冬API (HTTP 401)".to_string());
            }
            Ok((
                snapshot.base_url,
                ZhudongAuth::Jwt { access_token },
                generation,
                secrets,
            ))
        }
        Some(AUTH_MODE_PERSONAL_API_KEY) => {
            let api_key = secrets.personal_api_key.clone().ok_or_else(|| {
                "[UNAUTHORIZED] 个人接口密钥凭据缺失，请重新登录 (HTTP 401)".to_string()
            })?;
            Ok((
                snapshot.base_url,
                ZhudongAuth::PersonalApiKey { api_key },
                generation,
                secrets,
            ))
        }
        Some(AUTH_MODE_LEGACY_PAT) => {
            let token = secrets.legacy_access_token.clone().ok_or_else(|| {
                "[UNAUTHORIZED] 历史 Access Token 凭据缺失，请升级改用账密或个人接口密钥登录 (HTTP 401)"
                    .to_string()
            })?;
            Ok((
                snapshot.base_url,
                ZhudongAuth::LegacyPat { token, user_id },
                generation,
                secrets,
            ))
        }
        Some(AUTH_MODE_API_KEY) => Err(
            "[API_KEY_MODE_UNSUPPORTED] 当前为免登 API Key 极速模式，该操作需要登录诛冬账号（账密或个人接口密钥）"
                .to_string(),
        ),
        _ => Err("[UNAUTHORIZED] 尚未登录诛冬API，请先完成登录 (HTTP 401)".to_string()),
    }
}

/// 为 `password_jwt` 模式确保可用且未过期的短期 Bearer JWT（带单飞串行锁与旋转 Refresh Token 原子持久化）。
async fn ensure_jwt_auth(
    app: Option<&AppHandle>,
    state: &ZhudongState,
    base_url: &str,
    expected_generation: u64,
    force_refresh: bool,
    failed_access_token: Option<&str>,
    initial_secrets: Option<&StoredSecrets>,
) -> Result<ZhudongAuth, String> {
    let now = chrono::Utc::now().timestamp();

    // 1. 无锁快路径：内存缓存命中且未临期
    if !force_refresh {
        if let Some(cache) = state.get_jwt_token_cache(expected_generation) {
            if let Some(token) = cache.access_token {
                if cache
                    .expires_at
                    .is_none_or(|exp| now + JWT_REFRESH_LEEWAY_SECS < exp)
                {
                    return Ok(ZhudongAuth::Jwt {
                        access_token: token,
                    });
                }
            }
        }
        if let Some(sec) = initial_secrets {
            if let Some(ref token) = sec.jwt_access_token {
                let trimmed = token.trim();
                if !trimmed.is_empty()
                    && sec
                        .access_expires_at
                        .is_none_or(|exp| now + JWT_REFRESH_LEEWAY_SECS < exp)
                {
                    state.set_jwt_token_cache(
                        expected_generation,
                        Some(trimmed.to_string()),
                        sec.access_expires_at,
                    );
                    return Ok(ZhudongAuth::Jwt {
                        access_token: trimmed.to_string(),
                    });
                }
            }
        }
    }

    // 2. 串行单飞锁：同一时刻只允许一个协程消费当前 refresh_token
    let _refresh_guard = state.jwt_refresh_lock.lock().await;
    if state.current_session_generation() != expected_generation {
        return Err("登录状态已变更，请重试".to_string());
    }

    let now_locked = chrono::Utc::now().timestamp();
    let cached_before = state.get_jwt_token_cache(expected_generation);
    if let Some(ref cache) = cached_before {
        if let Some(ref token) = cache.access_token {
            let fresh = cache
                .expires_at
                .is_none_or(|exp| now_locked + JWT_REFRESH_LEEWAY_SECS < exp);
            let rotated_by_peer = failed_access_token.is_none_or(|failed| failed != token.as_str());
            if fresh && (!force_refresh || rotated_by_peer) {
                return Ok(ZhudongAuth::Jwt {
                    access_token: token.clone(),
                });
            }
        }
    }

    // 3. 在单飞锁内原子读取最新持久化的 refresh_token
    let store_sec = state.store.clone();
    let session_gen_sec = state.session_generation.clone();
    let latest_secrets = tauri::async_runtime::spawn_blocking(move || {
        let (cur_gen, snap, secrets) =
            store_sec.snapshot_and_secrets_with_generation(&session_gen_sec)?;
        if cur_gen != expected_generation
            || snap.auth_mode.as_deref() != Some(AUTH_MODE_PASSWORD_JWT)
        {
            return Ok::<Option<StoredSecrets>, anyhow::Error>(None);
        }
        Ok(Some(secrets))
    })
    .await
    .map_err(|e| format!("读取本地安全凭据任务失败: {e}"))?
    .map_err(|e| format!("读取本地安全凭据失败: {e}"))?
    .ok_or_else(|| "登录状态已变更，请重试".to_string())?;

    let refresh_token = latest_secrets
        .jwt_refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            "[UNAUTHORIZED] 登录会话已过期且缺少刷新令牌，请重新登录 (HTTP 401)".to_string()
        })?;

    match ZhudongClient::refresh_jwt_session(base_url, &refresh_token).await {
        JwtRefreshResult::Refreshed {
            access_token,
            refresh_token: rotated_refresh,
            access_expires_at,
        } => {
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let acc_save = access_token.clone();
            let ref_save = rotated_refresh.clone();
            let saved = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_jwt_tokens_if_current(
                    &session_gen_arc,
                    expected_generation,
                    &acc_save,
                    &ref_save,
                    access_expires_at,
                )
            })
            .await
            .map_err(|e| format!("持久化刷新令牌任务失败: {e}"))?
            .map_err(|e| format!("持久化刷新令牌失败: {e}"))?;

            if !saved {
                return Err("登录状态已变更，请重试".to_string());
            }

            state.set_jwt_token_cache(
                expected_generation,
                Some(access_token.clone()),
                access_expires_at,
            );
            log::debug!("[ZhudongAuth] JWT 单飞刷新成功并原子落盘新 refresh_token");
            Ok(ZhudongAuth::Jwt { access_token })
        }
        JwtRefreshResult::Unauthorized { reason, message } => {
            log::warn!(
                "[ZhudongAuth] JWT 刷新被拒绝 (reason={:?})，自动清空失效会话提示重登",
                reason
            );
            state.clear_jwt_token_cache();
            if let Some(app_handle) = app {
                let store_clear = state.store.clone();
                let state_commit = state.clone();
                let session_gen_arc = state.session_generation.clone();
                if let Ok(Ok(Some(cleared_snap))) =
                    tauri::async_runtime::spawn_blocking(move || {
                        store_clear.clear_session_if_generation(
                            &session_gen_arc,
                            expected_generation,
                            || {
                                state_commit.bump_session_generation();
                            },
                        )
                    })
                    .await
                {
                    emit_auth_changed(app_handle, &cleared_snap);
                }
            }
            Err(message)
        }
        JwtRefreshResult::TransientError(err) => {
            log::debug!("[ZhudongAuth] JWT 刷新遇瞬时异常，保留当前会话: {err}");
            if !force_refresh {
                if let Some(cache) = cached_before {
                    if let Some(token) = cache.access_token {
                        if cache.expires_at.is_none_or(|exp| now_locked < exp) {
                            return Ok(ZhudongAuth::Jwt {
                                access_token: token,
                            });
                        }
                    }
                }
            }
            Err(err)
        }
    }
}

/// 解析当前管理面鉴权上下文（`password_jwt` / `personal_api_key` / `legacy_pat`），
/// 对 `password_jwt` 自动预续期临期短期 JWT。
pub async fn resolve_account_auth(
    app: Option<&AppHandle>,
    state: &ZhudongState,
) -> Result<(String, ZhudongAuth, u64), String> {
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    let (base_url, auth, generation, secrets) = tauri::async_runtime::spawn_blocking(move || {
        resolve_account_auth_blocking(&store, &session_gen)
    })
    .await
    .map_err(|e| format!("读取认证凭据任务失败: {e}"))??;

    let effective_auth = match auth {
        ZhudongAuth::Jwt { .. } => {
            ensure_jwt_auth(
                app,
                state,
                &base_url,
                generation,
                false,
                None,
                Some(&secrets),
            )
            .await?
        }
        other => other,
    };

    Ok((base_url, effective_auth, generation))
}

async fn maybe_mark_legacy_pat_deprecated(
    app: &AppHandle,
    state: &ZhudongState,
    expected_generation: u64,
    deprecated: bool,
) {
    if !deprecated {
        return;
    }
    let store = state.store.clone();
    let session_gen = state.session_generation.clone();
    if let Ok(Ok(Some(updated))) = tauri::async_runtime::spawn_blocking(move || {
        store.mark_legacy_pat_deprecated_if_current(&session_gen, expected_generation)
    })
    .await
    {
        emit_auth_changed(app, &updated);
    }
}

/// 与 [`with_account_auth`] 相同，但额外返回本次请求对应的 `(base_url, session_generation)`，
/// 供调用方在请求返回后执行本地加密密钥库读写前核验会话代际，防止跨账号竞态串库。
pub async fn with_account_auth_ctx<T, F, Fut>(
    app: &AppHandle,
    state: &ZhudongState,
    mut op: F,
) -> Result<(T, String, u64), String>
where
    F: FnMut(String, ZhudongAuth) -> Fut,
    Fut: Future<Output = Result<(T, bool), String>>,
{
    let (base_url, auth, session_gen) = resolve_account_auth(Some(app), state).await?;
    match op(base_url.clone(), auth.clone()).await {
        Ok((val, deprecated)) => {
            maybe_mark_legacy_pat_deprecated(app, state, session_gen, deprecated).await;
            Ok((val, base_url, session_gen))
        }
        Err(err) if auth.is_jwt() && is_unauthorized_error(&err) => {
            let refreshed_auth = ensure_jwt_auth(
                Some(app),
                state,
                &base_url,
                session_gen,
                true,
                auth.jwt_access_token(),
                None,
            )
            .await?;
            let (val, deprecated) = op(base_url.clone(), refreshed_auth).await?;
            maybe_mark_legacy_pat_deprecated(app, state, session_gen, deprecated).await;
            Ok((val, base_url, session_gen))
        }
        Err(err) => Err(err),
    }
}

/// 统一执行需要管理面账号鉴权的 Sub2API 接口调用：
/// - `password_jwt` 临期自动预续期，遇管理面 401 触发一次单飞强制刷新并无感重试；
/// - 响应头携带 `X-Zhudong-Legacy-PAT-Deprecated: true` 时自动打标并广播前端升级横幅；
/// - `personal_api_key` (`uak_`) 与 `legacy_pat` 透传执行，不走刷新流程。
pub async fn with_account_auth<T, F, Fut>(
    app: &AppHandle,
    state: &ZhudongState,
    op: F,
) -> Result<T, String>
where
    F: FnMut(String, ZhudongAuth) -> Fut,
    Fut: Future<Output = Result<(T, bool), String>>,
{
    with_account_auth_ctx(app, state, op)
        .await
        .map(|(val, _, _)| val)
}

/// 仅允许 `password_jwt` 账密登录态调用的敏感接口（卡密兑换、余额直购、易支付下单、管理个人接口密钥）。
/// 若当前处于 `personal_api_key` (`uak_`) 模式，直接返回 `[PERSONAL_API_KEY_FORBIDDEN]` 引导改用账密登录。
pub async fn with_jwt_auth<T, F, Fut>(
    app: &AppHandle,
    state: &ZhudongState,
    mut op: F,
) -> Result<T, String>
where
    F: FnMut(String, ZhudongAuth) -> Fut,
    Fut: Future<Output = Result<(T, bool), String>>,
{
    let (base_url, auth, session_gen) = resolve_account_auth(Some(app), state).await?;
    if !auth.is_jwt() {
        return Err(
            "[PERSONAL_API_KEY_FORBIDDEN] 该操作（充值/购买套餐/卡密兑换/安全设置）仅支持账号密码登录，请改用账密登录后重试 (HTTP 403)"
                .to_string(),
        );
    }
    match op(base_url.clone(), auth.clone()).await {
        Ok((val, deprecated)) => {
            maybe_mark_legacy_pat_deprecated(app, state, session_gen, deprecated).await;
            Ok(val)
        }
        Err(err) if is_unauthorized_error(&err) => {
            let refreshed_auth = ensure_jwt_auth(
                Some(app),
                state,
                &base_url,
                session_gen,
                true,
                auth.jwt_access_token(),
                None,
            )
            .await?;
            let (val, deprecated) = op(base_url, refreshed_auth).await?;
            maybe_mark_legacy_pat_deprecated(app, state, session_gen, deprecated).await;
            Ok(val)
        }
        Err(err) => Err(err),
    }
}

/// 获取完整用户画像并原子落盘 `password_jwt` 会话
async fn commit_password_jwt_bundle(
    app: &AppHandle,
    state: &ZhudongState,
    base_url: &str,
    bundle: NativeAuthSessionBundle,
) -> Result<ZhudongSessionSnapshot, String> {
    let auth = ZhudongAuth::Jwt {
        access_token: bundle.access_token.clone(),
    };
    let user: ZhudongUserProfile = match ZhudongClient::get_user_profile(base_url, &auth).await {
        Ok((profile, _, _)) => profile,
        Err(err) => {
            if let Some(fallback_user) = bundle.user {
                log::warn!(
                    "[ZhudongAuth] 登录后拉取 /api/v1/user/profile 失败，回退使用登录响应用户对象: {err}"
                );
                fallback_user
            } else {
                return Err(err);
            }
        }
    };

    let state_for_commit = state.clone();
    let store_save = state.store.clone();
    let save_base = base_url.to_string();
    let save_access = bundle.access_token.clone();
    let save_refresh = bundle.refresh_token.clone();
    let expires_at = bundle.access_expires_at;
    let cache_access = bundle.access_token;

    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_password_jwt_session_with_commit(
            &save_base,
            &save_access,
            &save_refresh,
            expires_at,
            user,
            || {
                let next_gen = state_for_commit.bump_session_generation();
                state_for_commit.set_jwt_token_cache(next_gen, Some(cache_access), expires_at);
            },
        )
    })
    .await
    .map_err(|e| format!("保存登录凭据任务失败: {e}"))?
    .map_err(|e| format!("保存登录凭据失败: {e}"))?;

    log::info!(
        "[ZhudongAuth] 原生账密 JWT 登录成功 (user_id={:?})",
        snapshot.user.as_ref().map(|u| u.id)
    );
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

/// 1. 原生账密登录（支持直登或返回 2FA 挑战，绝不自动重试防止触发 6 req/min 限流）
pub async fn login_with_password(
    app: &AppHandle,
    state: &ZhudongState,
    input: PasswordLoginInput,
) -> Result<PasswordLoginResult, String> {
    let identifier = input.identifier.trim().to_string();
    if identifier.is_empty() {
        return Err("请输入邮箱或用户名".to_string());
    }
    if input.password.is_empty() {
        return Err("请输入登录密码".to_string());
    }
    let store_read = state.store.clone();
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    match ZhudongClient::login_with_password(&base_url, &identifier, &input.password).await? {
        NativeLoginOutcome::Requires2fa {
            temp_token,
            user_email_masked,
            required_factors,
            passed_factors,
            next_factor,
        } => Ok(PasswordLoginResult {
            requires_2fa: true,
            session: None,
            temp_token: Some(temp_token),
            user_email_masked,
            required_factors,
            passed_factors,
            next_factor,
        }),
        NativeLoginOutcome::Authenticated(bundle) => {
            let snapshot = commit_password_jwt_bundle(app, state, &base_url, *bundle).await?;
            Ok(PasswordLoginResult {
                requires_2fa: false,
                session: Some(snapshot),
                temp_token: None,
                user_email_masked: None,
                required_factors: Vec::new(),
                passed_factors: Vec::new(),
                next_factor: None,
            })
        }
    }
}

/// 2. 2FA TOTP 二步登录确认（`POST /api/v1/auth/login/2fa`）
pub async fn login_with_2fa(
    app: &AppHandle,
    state: &ZhudongState,
    input: TwoFactorLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    let temp_token = input.temp_token.trim().to_string();
    let totp_code = input.totp_code.trim().to_string();
    let identifier = input.identifier.trim().to_string();
    if temp_token.is_empty() {
        return Err("二步验证临时令牌已失效，请重新输入账号密码".to_string());
    }
    if totp_code.is_empty() {
        return Err("请输入 6 位动态验证码（TOTP）".to_string());
    }
    let store_read = state.store.clone();
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    let bundle = ZhudongClient::login_with_2fa(
        &base_url,
        &temp_token,
        &totp_code,
        &identifier,
        &input.password,
    )
    .await?;
    commit_password_jwt_bundle(app, state, &base_url, bundle).await
}

/// 3. 个人接口密钥登录（`uak_...`，通过 `X-API-Key` 发送，免 `New-Api-User` 与会话漂移）
pub async fn login_with_personal_api_key(
    app: &AppHandle,
    state: &ZhudongState,
    input: PersonalApiKeyLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    let api_key = input.personal_api_key.trim().to_string();
    if api_key.is_empty() {
        return Err("请输入个人接口密钥（uak_ 开头）".to_string());
    }
    if !is_personal_api_key(&api_key) {
        return Err(
            "个人接口密钥应以 uak_ 开头，请前往控制台个人安全设置（/profile）生成个人接口密钥"
                .to_string(),
        );
    }

    let store_read = state.store.clone();
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    let auth = ZhudongAuth::PersonalApiKey {
        api_key: api_key.clone(),
    };
    let (me_user, me_allow_write, _) = ZhudongClient::get_auth_me(&base_url, &auth).await?;
    let (user, profile_allow_write) = match ZhudongClient::get_user_profile(&base_url, &auth).await
    {
        Ok((profile, allow_write, _)) => (profile, allow_write),
        Err(_) => (me_user, None),
    };
    let allow_api_key_write = profile_allow_write.or(me_allow_write).unwrap_or(false);

    let state_for_commit = state.clone();
    let store_save = state.store.clone();
    let save_base = base_url.clone();
    let save_key = api_key.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_personal_api_key_session_with_commit(
            &save_base,
            &save_key,
            allow_api_key_write,
            user,
            || {
                state_for_commit.bump_session_generation();
            },
        )
    })
    .await
    .map_err(|e| format!("保存个人接口密钥任务失败: {e}"))?
    .map_err(|e| format!("保存个人接口密钥失败: {e}"))?;

    log::info!(
        "[ZhudongAuth] 个人接口密钥登录成功 (user_id={:?}, allow_write={})",
        snapshot.user.as_ref().map(|u| u.id),
        snapshot.allow_api_key_write
    );
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

/// 4. 免登 `sk-` 推理密钥极速接入（优先走 `/v1/account/key` + `/v1/account/groups` + `/v1/models`）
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
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    let base_url = normalize_base_url(input.base_url.as_deref().or(Some(&current_base)))?;

    let probe = ZhudongClient::probe_api_key(&base_url, &normalized_key).await?;
    // 若 `/v1/account/key` 识别到了该密钥（即使已过期或额度耗尽），允许进入免登态展示精准状态；
    // 否则（如 401 无效密钥或网络不可达）拒绝接入。
    if !probe.valid && probe.account_key.is_none() {
        return Err(format!("API Key 校验未通过：{}", probe.message));
    }

    let account_group = probe
        .account_key
        .as_ref()
        .and_then(|ak| ak.groups.first())
        .map(|g| g.name.clone())
        .filter(|s| !s.trim().is_empty());

    let group = match account_group {
        Some(g) => Some(g),
        None => {
            let live_meta = ZhudongClient::get_status_meta(&base_url, None).await.ok();
            let (resolved_group, _, _) = resolve_quick_key_group_and_models(
                input.group.as_deref(),
                &probe.models,
                live_meta.as_ref(),
            );
            if resolved_group.is_empty() {
                input.group
            } else {
                Some(resolved_group)
            }
        }
    };
    let label = input.label.or_else(|| {
        probe
            .account_key
            .as_ref()
            .map(|ak| ak.name.clone())
            .filter(|s| !s.trim().is_empty())
    });

    let state_for_commit = state.clone();
    let store_save = state.store.clone();
    let save_base = base_url.clone();
    let save_key = normalized_key.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store_save.save_api_key_session_with_commit(&save_base, &save_key, group, label, || {
            state_for_commit.bump_session_generation();
        })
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

/// 6. 刷新当前登录态与余额画像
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

    match current.auth_mode.as_deref() {
        Some(AUTH_MODE_API_KEY) => {
            let api_key = secrets
                .quick_api_key
                .ok_or_else(|| "本地快速 API Key 已失效，请重新接入".to_string())?;
            let probe = ZhudongClient::probe_api_key(&current.base_url, &api_key).await?;
            if !probe.valid && probe.account_key.is_none() {
                return Err(format!("API Key 状态异常：{}", probe.message));
            }
            let account_group = probe
                .account_key
                .as_ref()
                .and_then(|ak| ak.groups.first())
                .map(|g| g.name.clone())
                .filter(|s| !s.trim().is_empty());
            let updated_quick_group = match account_group {
                Some(g) => Some(g),
                None => {
                    let live_meta = ZhudongClient::get_status_meta(&current.base_url, None)
                        .await
                        .ok();
                    let (resolved, _, _) = resolve_quick_key_group_and_models(
                        current.quick_key_group.as_deref(),
                        &probe.models,
                        live_meta.as_ref(),
                    );
                    (!resolved.is_empty()
                        && current.quick_key_group.as_deref() != Some(resolved.as_str()))
                    .then_some(resolved)
                }
            };
            let store_touch = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_touch.touch_last_synced_if_current(
                    &session_gen_arc,
                    session_gen,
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
                None => read_latest_snapshot(state).await,
            }
        }
        Some(AUTH_MODE_PASSWORD_JWT) => {
            let (user, _, _) = with_account_auth(app, state, |base_url, auth| async move {
                let (profile, allow_write, deprecated) =
                    ZhudongClient::get_user_profile(&base_url, &auth).await?;
                Ok(((profile, allow_write, deprecated), deprecated))
            })
            .await?;
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_user_profile_if_current(
                    &session_gen_arc,
                    session_gen,
                    AUTH_MODE_PASSWORD_JWT,
                    user,
                    Some(true),
                    Some(false),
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
                None => read_latest_snapshot(state).await,
            }
        }
        Some(AUTH_MODE_PERSONAL_API_KEY) => {
            let api_key = secrets
                .personal_api_key
                .ok_or_else(|| "个人接口密钥凭据缺失，请重新登录".to_string())?;
            let auth = ZhudongAuth::PersonalApiKey { api_key };
            let (me_user, me_allow_write, me_dep) =
                ZhudongClient::get_auth_me(&current.base_url, &auth).await?;
            let (user, profile_allow_write, prof_dep) =
                match ZhudongClient::get_user_profile(&current.base_url, &auth).await {
                    Ok(triple) => triple,
                    Err(_) => (me_user, None, false),
                };
            let allow_write = profile_allow_write.or(me_allow_write);
            let deprecated = me_dep || prof_dep;
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_user_profile_if_current(
                    &session_gen_arc,
                    session_gen,
                    AUTH_MODE_PERSONAL_API_KEY,
                    user,
                    allow_write,
                    Some(deprecated),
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
                None => read_latest_snapshot(state).await,
            }
        }
        Some(AUTH_MODE_LEGACY_PAT) => {
            let token = secrets
                .legacy_access_token
                .ok_or_else(|| "历史 Access Token 凭据缺失，请重新登录".to_string())?;
            let auth = ZhudongAuth::LegacyPat {
                token,
                user_id: current.user.as_ref().map(|u| u.id),
            };
            let (user, _deprecated) =
                ZhudongClient::get_legacy_self(&current.base_url, &auth, DEFAULT_QUOTA_PER_UNIT)
                    .await?;
            let store_upd = state.store.clone();
            let session_gen_arc = state.session_generation.clone();
            let maybe_updated = tauri::async_runtime::spawn_blocking(move || {
                store_upd.update_user_profile_if_current(
                    &session_gen_arc,
                    session_gen,
                    AUTH_MODE_LEGACY_PAT,
                    user,
                    Some(false),
                    Some(true),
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
                None => read_latest_snapshot(state).await,
            }
        }
        _ => Ok(current),
    }
}

async fn read_latest_snapshot(state: &ZhudongState) -> Result<ZhudongSessionSnapshot, String> {
    let store_latest = state.store.clone();
    tauri::async_runtime::spawn_blocking(move || store_latest.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))
}

/// 7. 登出：若为 JWT 模式先尽力通知服务端 `POST /api/v1/auth/logout`，再彻底清空本地安全凭据与加密密钥库
pub async fn logout(
    app: &AppHandle,
    state: &ZhudongState,
) -> Result<ZhudongSessionSnapshot, String> {
    let store_read = state.store.clone();
    let session_gen_read = state.session_generation.clone();
    if let Ok(Ok((_, snap, secrets))) = tauri::async_runtime::spawn_blocking(move || {
        store_read.snapshot_and_secrets_with_generation(&session_gen_read)
    })
    .await
    {
        if snap.auth_mode.as_deref() == Some(AUTH_MODE_PASSWORD_JWT) {
            let _ = ZhudongClient::logout_jwt_session(
                &snap.base_url,
                secrets.jwt_access_token.as_deref(),
                secrets.jwt_refresh_token.as_deref(),
            )
            .await;
        }
    }

    let state_for_commit = state.clone();
    let store = state.store.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        store.clear_session_with_commit(|| {
            state_for_commit.bump_session_generation();
        })
    })
    .await
    .map_err(|e| format!("清除本地凭据任务失败: {e}"))?
    .map_err(|e| format!("清除本地凭据失败: {e}"))?;

    log::info!("[ZhudongAuth] 已登出并清除本地安全凭据与加密密钥库");
    emit_auth_changed(app, &snapshot);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zhudong::types::DEFAULT_BASE_URL;

    fn sample_user() -> ZhudongUserProfile {
        ZhudongUserProfile {
            id: 11,
            username: "alice".into(),
            display_name: "Alice".into(),
            email: "alice@example.com".into(),
            role: "user".into(),
            group: "default".into(),
            allowed_groups: vec![1, 2],
            balance: 42.0,
            total_recharged: 100.0,
            concurrency: 100,
            quota: 0,
            used_quota: 0,
            quota_cny: 42.0,
            used_quota_cny: 58.0,
            request_count: 5,
            aff_code: String::new(),
            status: 1,
            status_text: "active".into(),
            created_at: None,
            updated_at: None,
        }
    }

    #[test]
    fn resolve_account_auth_supports_jwt_personal_key_and_legacy_pat() {
        let dir = tempfile::tempdir().unwrap();
        let store = ZhudongStore::with_backend(dir.path().join("zhudong.json"), None);
        let session_gen = AtomicU64::new(1);

        // 1. password_jwt
        store
            .save_password_jwt_session_with_commit(
                DEFAULT_BASE_URL,
                "jwt-access-1",
                "jwt-refresh-1",
                Some(2_000_000_000),
                sample_user(),
                || {},
            )
            .unwrap();
        let (base, auth, g, _) = resolve_account_auth_blocking(&store, &session_gen).unwrap();
        assert_eq!(base, DEFAULT_BASE_URL);
        assert_eq!(g, 1);
        assert!(auth.is_jwt());

        // 2. personal_api_key
        store
            .save_personal_api_key_session_with_commit(
                DEFAULT_BASE_URL,
                "uak_test_secret_key",
                true,
                sample_user(),
                || {},
            )
            .unwrap();
        let (_, auth2, _, _) = resolve_account_auth_blocking(&store, &session_gen).unwrap();
        assert!(auth2.is_personal_api_key());

        // 3. legacy_pat
        store
            .save_legacy_pat_session_with_commit(
                DEFAULT_BASE_URL,
                "old-pat-token",
                DEFAULT_QUOTA_PER_UNIT,
                sample_user(),
                true,
                || {},
            )
            .unwrap();
        let (_, auth3, _, _) = resolve_account_auth_blocking(&store, &session_gen).unwrap();
        assert!(auth3.is_legacy_pat());

        // 4. api_key mode rejects management endpoints clearly
        store
            .save_api_key_session_with_commit(
                DEFAULT_BASE_URL,
                "sk-quick-key-12345678",
                Some("deepseek".into()),
                None,
                || {},
            )
            .unwrap();
        let err = resolve_account_auth_blocking(&store, &session_gen).unwrap_err();
        assert!(err.contains("API_KEY_MODE_UNSUPPORTED"));
    }
}
