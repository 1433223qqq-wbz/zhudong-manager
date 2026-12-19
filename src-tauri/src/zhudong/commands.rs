//! 诛冬AI管家 Sub2API v2.4.63-zhudong 全量 Tauri IPC 命令入口。

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, State};

use crate::store::AppState;

use super::auth::{
    login_with_2fa, login_with_api_key, login_with_password, login_with_personal_api_key, logout,
    refresh_profile, with_account_auth, with_account_auth_ctx, with_jwt_auth,
};
use super::bridge::{
    deactivate_provider, get_apps_sync_status, inject_provider, migrate_legacy_domain_providers,
    switch_official,
};
use super::client::{build_pricing_from_plaza_and_meta, normalize_page_number, ZhudongClient};
use super::types::{
    filter_chat_models_if_any, is_masked_api_key, mask_secret, normalize_api_key,
    normalize_base_url, resolve_quick_key_group_and_models, ApiKeyLoginInput, PasswordLoginInput,
    PasswordLoginResult, PersonalApiKeyLoginInput, Sub2AvailableGroup, Sub2BalancePurchaseResult,
    Sub2BoostSummary, Sub2ChannelMonitorSnapshot, Sub2CreatePaymentOrderInput, Sub2GroupMetaItem,
    Sub2KeyModelLimits, Sub2ModelPlazaResponse, Sub2PaymentConfig, Sub2PaymentOrderResult,
    Sub2PlanItem, Sub2RedeemHistoryPage, Sub2StatusMeta, Sub2SubscriptionOverview,
    Sub2UsageSnapshot, Sub2VerificationFactors, TwoFactorLoginInput, ZhudongAppLaunchResult,
    ZhudongAppSyncStatus, ZhudongCreateTokenInput, ZhudongDesktopClientsStatus,
    ZhudongInjectRequest, ZhudongInjectResult, ZhudongInstallerResult, ZhudongKeyBilling,
    ZhudongLegacyMigrationReport, ZhudongLocalSecretResult, ZhudongLogsPage, ZhudongLogsQuery,
    ZhudongPricingSnapshot, ZhudongSessionSnapshot, ZhudongSiteStatus, ZhudongToken,
    ZhudongTokenListResponse, ZhudongTopupResult, ZhudongUpdateTokenInput, AUTH_CHANGED_EVENT,
    AUTH_MODE_API_KEY, AUTH_MODE_PASSWORD_JWT, AUTH_MODE_PERSONAL_API_KEY,
};
use super::ZhudongState;

const LOCAL_SECRET_MISSING_ERR: &str = "[LOCAL_KEY_SECRET_MISSING] 该密钥仅在服务端以哈希存储，本地尚未保存明文。请先「补录本地明文」、点击「轮换生成新密钥」或「新建管家托管密钥」";

// ============================================================================
// 一、认证与会话命令
// ============================================================================

/// 获取当前本地会话快照（脱敏）
#[tauri::command]
pub async fn zhudong_get_session(
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    let store = zhudong.store.clone();
    tauri::async_runtime::spawn_blocking(move || store.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))
}

/// 原生账密登录（支持邮箱/用户名 + 密码，必要时返回 2FA TOTP 挑战）
#[tauri::command]
pub async fn zhudong_login_with_password(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: PasswordLoginInput,
) -> Result<PasswordLoginResult, String> {
    login_with_password(&app, zhudong.inner(), input).await
}

/// 2FA TOTP 二步登录确认
#[tauri::command]
pub async fn zhudong_login_with_2fa(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: TwoFactorLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    login_with_2fa(&app, zhudong.inner(), input).await
}

/// 使用个人接口密钥（`uak_...`）长期登录
#[tauri::command]
pub async fn zhudong_login_with_personal_api_key(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: PersonalApiKeyLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    login_with_personal_api_key(&app, zhudong.inner(), input).await
}

/// 使用已有 `sk-` API Key 免登极速接入
#[tauri::command]
pub async fn zhudong_login_with_api_key(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: ApiKeyLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    login_with_api_key(&app, zhudong.inner(), input).await
}

/// 刷新当前用户画像与余额
#[tauri::command]
pub async fn zhudong_refresh_profile(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    refresh_profile(&app, zhudong.inner()).await
}

/// 登出并清空远端会话、OS 凭据管理器、本地加密明文库与会话文件
#[tauri::command]
pub async fn zhudong_logout(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    logout(&app, zhudong.inner()).await
}

// ============================================================================
// 二、公共站点配置、峰谷状态、渠道监控、分组与模型广场
// ============================================================================

async fn resolve_target_base_url(
    zhudong: &ZhudongState,
    base_url: Option<String>,
) -> Result<String, String> {
    let store_read = zhudong.store.clone();
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取站点配置失败: {e}"))?;
    normalize_base_url(base_url.as_deref().or(Some(&current_base)))
}

/// 获取站点状态（优先 `/api/v1/settings/public`，兜底 `/api/status`）
#[tauri::command]
pub async fn zhudong_get_site_status(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    base_url: Option<String>,
) -> Result<ZhudongSiteStatus, String> {
    let store_read = zhudong.store.clone();
    let (current_base, _) =
        tauri::async_runtime::spawn_blocking(move || store_read.base_url_and_unit())
            .await
            .map_err(|e| format!("读取站点配置失败: {e}"))?;
    let target = normalize_base_url(base_url.as_deref().or(Some(&current_base)))?;
    let status = ZhudongClient::get_site_status(&target).await?;
    let current_normalized = normalize_base_url(Some(&current_base)).unwrap_or(current_base);
    if target == current_normalized {
        let store_write = zhudong.store.clone();
        let unit = status.quota_per_unit.clamp(1, 1_000_000_000);
        if let Ok(Ok(Some(updated_snap))) =
            tauri::async_runtime::spawn_blocking(move || store_write.update_site_meta(None, unit))
                .await
        {
            let _ = app.emit(AUTH_CHANGED_EVENT, &updated_snap);
        }
    }
    Ok(status)
}

/// 获取公开峰谷状态与分组元数据（`GET /api/v1/public/status-meta`）
#[tauri::command]
pub async fn zhudong_get_status_meta(
    zhudong: State<'_, ZhudongState>,
    base_url: Option<String>,
) -> Result<Sub2StatusMeta, String> {
    let target = resolve_target_base_url(zhudong.inner(), base_url).await?;
    ZhudongClient::get_status_meta(&target, None).await
}

/// 获取公开渠道监控快照（`GET /api/v1/public/channel-monitor-v2/snapshot`）
#[tauri::command]
pub async fn zhudong_get_channel_monitor_snapshot(
    zhudong: State<'_, ZhudongState>,
    base_url: Option<String>,
) -> Result<Sub2ChannelMonitorSnapshot, String> {
    let target = resolve_target_base_url(zhudong.inner(), base_url).await?;
    ZhudongClient::get_channel_monitor_snapshot(&target, None).await
}

/// 获取当前用户可用分组与个性化倍率（`GET /api/v1/groups/available` + `/groups/rates`）
#[tauri::command]
pub async fn zhudong_list_available_groups(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Vec<Sub2AvailableGroup>, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::list_available_groups(&base_url, &auth).await
    })
    .await
}

/// 获取在线模型广场（`GET /api/v1/model-plaza`；严格仅在 JWT / `uak_` 登录态调用，匿名 401 绝不清空会话）
#[tauri::command]
pub async fn zhudong_fetch_model_plaza(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Sub2ModelPlazaResponse, String> {
    let store = zhudong.store.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || store.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))?;
    let can_call_plaza = snap.authenticated
        && matches!(
            snap.auth_mode.as_deref(),
            Some(AUTH_MODE_PASSWORD_JWT | AUTH_MODE_PERSONAL_API_KEY)
        );
    if !can_call_plaza {
        return Err(
            "[MODEL_PLAZA_AUTH_REQUIRED] 模型广场需要账号密码或个人接口密钥登录后访问".to_string(),
        );
    }
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::fetch_model_plaza(&base_url, &auth).await
    })
    .await
}

/// 获取统一定价与分组目录（登录态自动融合模型广场 + status-meta + 可用分组；匿名/sk- 态仅走公开 status-meta + 兜底）
#[tauri::command]
pub async fn zhudong_fetch_pricing(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongPricingSnapshot, String> {
    let store = zhudong.store.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || store.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))?;
    let base_url = snap.base_url.clone();
    let can_call_plaza = snap.authenticated
        && matches!(
            snap.auth_mode.as_deref(),
            Some(AUTH_MODE_PASSWORD_JWT | AUTH_MODE_PERSONAL_API_KEY)
        );

    if can_call_plaza {
        let meta_fut = ZhudongClient::get_status_meta(&base_url, None);
        let plaza_fut = with_account_auth(&app, zhudong.inner(), |base, auth| async move {
            ZhudongClient::fetch_model_plaza(&base, &auth).await
        });
        let groups_fut = with_account_auth(&app, zhudong.inner(), |base, auth| async move {
            ZhudongClient::list_available_groups(&base, &auth).await
        });
        let (meta_res, plaza_res, groups_res) = tokio::join!(meta_fut, plaza_fut, groups_fut);
        return Ok(build_pricing_from_plaza_and_meta(
            plaza_res.ok().as_ref(),
            meta_res.ok().as_ref(),
            groups_res.ok().as_deref(),
        ));
    }

    if snap.authenticated && snap.auth_mode.as_deref() == Some(AUTH_MODE_API_KEY) {
        let store_sec = zhudong.store.clone();
        let quick_key = tauri::async_runtime::spawn_blocking(move || {
            store_sec.load_secrets().ok().and_then(|s| s.quick_api_key)
        })
        .await
        .ok()
        .flatten();
        let (meta_res, sk_groups) = match quick_key {
            Some(ref key) => {
                tokio::join!(
                    ZhudongClient::get_status_meta(&base_url, None),
                    ZhudongClient::fetch_sk_account_groups(&base_url, key),
                )
            }
            None => (
                ZhudongClient::get_status_meta(&base_url, None).await,
                Vec::new(),
            ),
        };
        let mut meta = meta_res.ok();
        if let Some(ref mut m) = meta {
            for sg in sk_groups {
                let exists = m.groups_meta.iter().any(|g| {
                    (sg.id > 0 && g.group_id == sg.id) || g.name.eq_ignore_ascii_case(&sg.name)
                });
                if !exists {
                    let is_sub = sg.subscription_type.eq_ignore_ascii_case("subscription");
                    m.groups_meta.push(Sub2GroupMetaItem {
                        group_id: sg.id,
                        name: sg.name.clone(),
                        group_name: sg.name,
                        description: sg.description,
                        platform: sg.platform,
                        rate_multiplier: sg.rate_multiplier,
                        effective_multiplier: (!is_sub).then_some(sg.rate_multiplier),
                        subscription_type: sg.subscription_type,
                        is_subscription: is_sub,
                        billing_type: if is_sub {
                            "subscription".to_string()
                        } else {
                            "token".to_string()
                        },
                        billing_label: if is_sub {
                            "套餐不限量".to_string()
                        } else {
                            String::new()
                        },
                        ratio_label: if is_sub {
                            "套餐专属".to_string()
                        } else {
                            format!("{:.2}x", sg.rate_multiplier)
                        },
                        is_valley: None,
                        is_peak: None,
                        tags: Vec::new(),
                        cache_applicable: false,
                        online_accounts: 0,
                        total_accounts: 0,
                        online_channels: 0,
                        total_channels: 0,
                        configured_models: Vec::new(),
                        vendor_cluster: String::new(),
                        vendor: String::new(),
                        sort_order: 0,
                    });
                }
            }
        }
        return Ok(build_pricing_from_plaza_and_meta(None, meta.as_ref(), None));
    }

    let meta = ZhudongClient::get_status_meta(&base_url, None).await.ok();
    Ok(build_pricing_from_plaza_and_meta(None, meta.as_ref(), None))
}

// ============================================================================
// 三、API Keys 管理、轮换、模型白名单与本地加密明文库
// ============================================================================

/// 获取令牌列表（登录态拉取 `/api/v1/keys` 并叠加本地加密明文库；`api_key` 模式返回 `/v1/account/key` 合成条目）
#[tauri::command]
pub async fn zhudong_list_tokens(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    page: Option<u32>,
    size: Option<u32>,
    search: Option<String>,
    status: Option<String>,
    group_id: Option<i64>,
) -> Result<ZhudongTokenListResponse, String> {
    let store_snap = zhudong.store.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || store_snap.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))?;
    let req_page = normalize_page_number(page);
    let req_size = size.unwrap_or(100);

    if snapshot.auth_mode.as_deref() == Some(AUTH_MODE_API_KEY) {
        let store_sec = zhudong.store.clone();
        let secrets = tauri::async_runtime::spawn_blocking(move || store_sec.load_secrets())
            .await
            .map_err(|e| format!("读取本地安全凭据任务失败: {e}"))?
            .map_err(|e| format!("读取本地安全凭据失败: {e}"))?;
        let raw_key = secrets
            .quick_api_key
            .ok_or_else(|| "免登 API Key 不存在，请重新接入".to_string())?;
        let key = normalize_api_key(&raw_key);
        let billing = ZhudongClient::probe_api_key(&snapshot.base_url, &key)
            .await
            .ok();
        let (tok_status, remain_cny, used_cny, unlimited_quota) =
            resolve_quick_key_billing_fields(billing.as_ref());
        let probed_models: &[String] = billing
            .as_ref()
            .filter(|b| b.valid)
            .map(|b| b.models.as_slice())
            .unwrap_or(&[]);
        let account_key = billing.as_ref().and_then(|b| b.account_key.as_ref());
        let (resolved_group, model_limits_enabled, model_limits) =
            if let Some(ak_group) = account_key.and_then(|ak| ak.groups.first()) {
                let effective_models = filter_chat_models_if_any(probed_models);
                (
                    ak_group.name.clone(),
                    !effective_models.is_empty(),
                    effective_models.join(","),
                )
            } else {
                let live_meta = ZhudongClient::get_status_meta(&snapshot.base_url, None)
                    .await
                    .ok();
                resolve_quick_key_group_and_models(
                    snapshot.quick_key_group.as_deref(),
                    probed_models,
                    live_meta.as_ref(),
                )
            };
        let model_limits_list: Vec<String> = model_limits
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let key_prefix = account_key
            .map(|ak| ak.key_prefix.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.chars().take(10).collect());
        let status_text = account_key.map(|ak| ak.status.clone()).unwrap_or_else(|| {
            if tok_status == 1 {
                "active".to_string()
            } else {
                "inactive".to_string()
            }
        });
        let quota_cny = account_key
            .filter(|ak| ak.quota_limited)
            .map(|ak| ak.quota_limit_cny)
            .unwrap_or(0.0);
        let group_id_val = account_key.and_then(|ak| ak.groups.first()).map(|g| g.id);
        let group_ids_val: Vec<i64> = account_key
            .map(|ak| ak.groups.iter().map(|g| g.id).collect())
            .unwrap_or_default();
        let expires_at = account_key.and_then(|ak| ak.expires_at.clone());
        let expired_time = expires_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp())
            .unwrap_or(-1);

        let synthetic = ZhudongToken {
            id: account_key.map(|ak| ak.id).unwrap_or(0),
            name: snapshot
                .quick_key_label
                .or_else(|| {
                    account_key
                        .map(|ak| ak.name.clone())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| "极速接入密钥".to_string()),
            masked_key: mask_secret(&key),
            key_prefix,
            has_plaintext: true,
            key,
            status: tok_status,
            status_text,
            remain_quota: 0,
            used_quota: 0,
            quota_cny,
            remain_cny,
            used_cny,
            unlimited_quota,
            group_id: group_id_val,
            group_ids: group_ids_val,
            group: resolved_group,
            expired_time,
            expires_at,
            created_time: snapshot.last_synced_at.unwrap_or(0),
            accessed_time: snapshot.last_synced_at.unwrap_or(0),
            model_limits_enabled,
            model_limits,
            model_limits_list,
            concurrency_limit: account_key.and_then(|ak| ak.concurrency_limit),
            rate_limit_5h: None,
            rate_limit_1d: None,
            rate_limit_7d: None,
            needs_rotation: false,
            has_sealed_secret: false,
        };
        return Ok(ZhudongTokenListResponse {
            items: vec![synthetic],
            total: 1,
            page: req_page,
            size: req_size,
        });
    }

    let (mut list, base_for_vault, expected_gen) =
        with_account_auth_ctx(&app, zhudong.inner(), move |base_url, auth| {
            let search = search.clone();
            let status = status.clone();
            async move {
                ZhudongClient::list_keys(
                    &base_url,
                    &auth,
                    req_page,
                    req_size,
                    search.as_deref(),
                    status.as_deref(),
                    group_id,
                )
                .await
            }
        })
        .await?;

    // 叠加本地加密明文库（绝不调用已废弃的 POST /api/token/batch/keys），
    // 并校验 session_generation 防止登出/切换账号竞态把旧账号列表与新账号本地密钥库混拼。
    let store_vault = zhudong.store.clone();
    let session_gen_arc = zhudong.session_generation.clone();
    let local_map = tauri::async_runtime::spawn_blocking(move || {
        if session_gen_arc.load(Ordering::SeqCst) != expected_gen {
            return None;
        }
        Some(
            store_vault
                .get_local_api_key_secrets_map(&base_for_vault)
                .unwrap_or_default(),
        )
    })
    .await
    .map_err(|e| format!("读取本地密钥库任务失败: {e}"))?
    .ok_or_else(|| "登录状态已变更，请重试".to_string())?;

    for item in &mut list.items {
        if let Some(plain) = local_map.get(&item.id) {
            item.key = plain.clone();
            item.masked_key = mask_secret(plain);
            item.has_plaintext = true;
        }
    }

    Ok(list)
}

/// 获取建/轮换 Key 所需的二次验证因子（授权写 `uak_` 自动返回免验证）
#[tauri::command]
pub async fn zhudong_get_verification_factors(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Sub2VerificationFactors, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::get_verification_factors(&base_url, &auth).await
    })
    .await
}

/// 创建新的推理 API Key（`POST /api/v1/keys`，拿到唯一一次明文后立即加密写入本地密钥库）
#[tauri::command]
pub async fn zhudong_create_token(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: ZhudongCreateTokenInput,
) -> Result<ZhudongToken, String> {
    let (token, base_url_for_vault, expected_gen) =
        with_account_auth_ctx(&app, zhudong.inner(), move |base_url, auth| {
            let input = input.clone();
            async move {
                let (avail_res, meta_res) = tokio::join!(
                    ZhudongClient::list_available_groups(&base_url, &auth),
                    ZhudongClient::get_status_meta(&base_url, None),
                );
                let groups = avail_res.map(|(g, _)| g).unwrap_or_default();
                let meta = meta_res.ok();
                let mut group_name_map: HashMap<i64, String> = HashMap::new();
                if let Some(ref m) = meta {
                    for gm in &m.groups_meta {
                        if gm.group_id > 0 && !gm.name.trim().is_empty() {
                            group_name_map.insert(gm.group_id, gm.name.clone());
                        }
                    }
                }
                for g in &groups {
                    if g.id > 0 && !g.name.trim().is_empty() {
                        group_name_map.insert(g.id, g.name.clone());
                    }
                }
                let resolved_group_id =
                    resolve_create_token_group_id(&input, &groups, meta.as_ref())?;
                ZhudongClient::create_key(
                    &base_url,
                    &auth,
                    &input,
                    resolved_group_id,
                    &group_name_map,
                )
                .await
            }
        })
        .await?;

    if token.id > 0 && token.has_plaintext && !token.key.trim().is_empty() {
        let store = zhudong.store.clone();
        let session_gen_arc = zhudong.session_generation.clone();
        let save_key = token.key.clone();
        let tid = token.id;
        if let Err(err) = tauri::async_runtime::spawn_blocking(move || {
            if session_gen_arc.load(Ordering::SeqCst) != expected_gen {
                log::warn!(
                    "[ZhudongCommands] 会话已切换，跳过将新建密钥 id={tid} 写入当前本地密钥库"
                );
                return Ok(());
            }
            store.save_local_api_key_secret(&base_url_for_vault, tid, &save_key)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
        {
            log::warn!("[ZhudongCommands] 新建密钥写入本地加密库失败 (id={tid}): {err}");
        }
    }

    Ok(token)
}

/// 更新或轮换单个 API Key（`PUT /api/v1/keys/:id`；`regenerateKey: true` 时立即缓存新明文）
#[tauri::command]
pub async fn zhudong_update_token(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: ZhudongUpdateTokenInput,
) -> Result<ZhudongToken, String> {
    let (mut token, base_url_for_vault, expected_gen) =
        with_account_auth_ctx(&app, zhudong.inner(), move |base_url, auth| {
            let input = input.clone();
            async move {
                let group_name_map = ZhudongClient::fetch_group_name_map(&base_url, &auth).await;
                ZhudongClient::update_key(&base_url, &auth, &input, &group_name_map).await
            }
        })
        .await?;

    if token.id > 0 && token.has_plaintext && !token.key.trim().is_empty() {
        let store = zhudong.store.clone();
        let session_gen_arc = zhudong.session_generation.clone();
        let save_key = token.key.clone();
        let tid = token.id;
        let base_save = base_url_for_vault.clone();
        if let Err(err) = tauri::async_runtime::spawn_blocking(move || {
            if session_gen_arc.load(Ordering::SeqCst) != expected_gen {
                log::warn!(
                    "[ZhudongCommands] 会话已切换，跳过将轮换密钥 id={tid} 写入当前本地密钥库"
                );
                return Ok(());
            }
            store.save_local_api_key_secret(&base_save, tid, &save_key)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
        {
            log::warn!("[ZhudongCommands] 轮换密钥写入本地加密库失败 (id={tid}): {err}");
        }
    } else if token.id > 0 {
        // 普通编辑（非轮换）时保留已有本地明文状态（需会话代际未变更）
        let store = zhudong.store.clone();
        let session_gen_arc = zhudong.session_generation.clone();
        let tid = token.id;
        if let Ok(Ok(Some(plain))) = tauri::async_runtime::spawn_blocking(move || {
            if session_gen_arc.load(Ordering::SeqCst) != expected_gen {
                return Ok(None);
            }
            store.get_local_api_key_secret(&base_url_for_vault, tid)
        })
        .await
        {
            token.key = plain.clone();
            token.masked_key = mask_secret(&plain);
            token.has_plaintext = true;
        }
    }

    Ok(token)
}

/// 删除站内令牌（同时清理本地加密明文库）
#[tauri::command]
pub async fn zhudong_delete_token(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<bool, String> {
    let (deleted, base_url_for_vault, expected_gen) =
        with_account_auth_ctx(&app, zhudong.inner(), move |base_url, auth| async move {
            ZhudongClient::delete_key(&base_url, &auth, id).await
        })
        .await?;
    if deleted {
        let store = zhudong.store.clone();
        let session_gen_arc = zhudong.session_generation.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if session_gen_arc.load(Ordering::SeqCst) == expected_gen {
                let _ = store.delete_local_api_key_secret(&base_url_for_vault, id);
            }
        })
        .await;
    }
    Ok(deleted)
}

/// 为远端哈希密钥手动补录本地明文（加密写入本地密钥库）
#[tauri::command]
pub async fn zhudong_save_local_token_secret(
    zhudong: State<'_, ZhudongState>,
    id: i64,
    api_key: String,
) -> Result<ZhudongLocalSecretResult, String> {
    let normalized = normalize_api_key(&api_key);
    if normalized.is_empty() {
        return Err("请输入完整的 sk- 推理 API Key".to_string());
    }
    if is_masked_api_key(&normalized) {
        return Err("检测到打码脱敏密钥，请粘贴完整的明文 sk- API Key".to_string());
    }
    let expected_gen = zhudong.current_session_generation();
    let base_url = resolve_target_base_url(zhudong.inner(), None).await?;
    let store = zhudong.store.clone();
    let session_gen_arc = zhudong.session_generation.clone();
    let save_key = normalized.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        if session_gen_arc.load(Ordering::SeqCst) != expected_gen {
            return Err("登录状态已变更，请重试".to_string());
        }
        store
            .save_local_api_key_secret(&base_url, id, &save_key)
            .map_err(|e| format!("保存本地密钥失败: {e}"))
    })
    .await
    .map_err(|e| format!("保存本地密钥任务失败: {e}"))??;

    Ok(ZhudongLocalSecretResult {
        id,
        masked_key: mask_secret(&normalized),
        has_plaintext: true,
    })
}

/// 从本地加密密钥库读取指定令牌的完整明文 API Key（绝不请求已移除的远端明文回查接口）
#[tauri::command]
pub async fn zhudong_reveal_token_key(
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<String, String> {
    let store = zhudong.store.clone();
    let (base_url, maybe_key) = tauri::async_runtime::spawn_blocking(
        move || -> Result<(String, Option<String>), String> {
            let snap = store.snapshot();
            if snap.auth_mode.as_deref() == Some(AUTH_MODE_API_KEY) {
                let quick = store
                    .load_secrets()
                    .map_err(|e| format!("读取本地安全凭据失败: {e}"))?
                    .quick_api_key
                    .map(|k| normalize_api_key(&k));
                return Ok((snap.base_url, quick));
            }
            let local = store
                .get_local_api_key_secret(&snap.base_url, id)
                .map_err(|e| format!("读取本地加密密钥库失败: {e}"))?;
            Ok((snap.base_url, local))
        },
    )
    .await
    .map_err(|e| format!("读取本地明文密钥任务失败: {e}"))??;
    let _ = base_url;
    maybe_key
        .filter(|k| !k.trim().is_empty() && !is_masked_api_key(k))
        .ok_or_else(|| LOCAL_SECRET_MISSING_ERR.to_string())
}

/// 更新单 Key 模型白名单（`PUT /api/v1/keys/:id/model-limits`）
#[tauri::command]
pub async fn zhudong_update_token_model_limits(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    id: i64,
    enabled: bool,
    models: Vec<String>,
) -> Result<Sub2KeyModelLimits, String> {
    with_account_auth(&app, zhudong.inner(), move |base_url, auth| {
        let models = models.clone();
        async move {
            ZhudongClient::update_key_model_limits(&base_url, &auth, id, enabled, &models).await
        }
    })
    .await
}

/// 一键解除单 Key 模型白名单限制
#[tauri::command]
pub async fn zhudong_clear_token_model_limits(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<bool, String> {
    with_account_auth(&app, zhudong.inner(), move |base_url, auth| async move {
        let (_, deprecated) =
            ZhudongClient::update_key_model_limits(&base_url, &auth, id, false, &[]).await?;
        Ok((true, deprecated))
    })
    .await
}

// ============================================================================
// 四、双通道并发、套餐订阅、余额直购、易支付与卡密兑换
// ============================================================================

/// 获取双通道并发总览与生效中的 24h 并发卡
#[tauri::command]
pub async fn zhudong_get_boosts(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Sub2BoostSummary, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::get_boosts(&base_url, &auth).await
    })
    .await
}

/// 获取在售订阅套餐与 24h 并发卡列表
#[tauri::command]
pub async fn zhudong_list_plans(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Vec<Sub2PlanItem>, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::list_plans(&base_url, &auth).await
    })
    .await
}

/// 获取当前有效订阅与日/周/月额度进度
#[tauri::command]
pub async fn zhudong_list_subscriptions(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Sub2SubscriptionOverview, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::list_subscriptions(&base_url, &auth).await
    })
    .await
}

/// 使用余额直购订阅套餐或 24h 并发卡（仅 JWT；成功后自动刷新余额画像）
#[tauri::command]
pub async fn zhudong_balance_pay_subscription(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    plan_id: i64,
) -> Result<Sub2BalancePurchaseResult, String> {
    let result = with_jwt_auth(&app, zhudong.inner(), move |base_url, auth| async move {
        ZhudongClient::balance_pay_subscription(&base_url, &auth, plan_id).await
    })
    .await?;
    let _ = refresh_profile(&app, zhudong.inner()).await;
    Ok(result)
}

/// 获取在线支付配置
#[tauri::command]
pub async fn zhudong_get_payment_config(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<Sub2PaymentConfig, String> {
    with_account_auth(&app, zhudong.inner(), |base_url, auth| async move {
        ZhudongClient::get_payment_config(&base_url, &auth).await
    })
    .await
}

/// 创建在线支付订单（仅 JWT）
#[tauri::command]
pub async fn zhudong_create_payment_order(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: Sub2CreatePaymentOrderInput,
) -> Result<Sub2PaymentOrderResult, String> {
    with_jwt_auth(&app, zhudong.inner(), move |base_url, auth| {
        let input = input.clone();
        async move { ZhudongClient::create_payment_order(&base_url, &auth, &input).await }
    })
    .await
}

/// 查询支付订单状态（支付完成时自动刷新余额）
#[tauri::command]
pub async fn zhudong_get_payment_order(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    order_id: i64,
) -> Result<Sub2PaymentOrderResult, String> {
    let res = with_account_auth(&app, zhudong.inner(), move |base_url, auth| async move {
        ZhudongClient::get_payment_order(&base_url, &auth, order_id).await
    })
    .await?;
    if is_payment_settled_status(&res.status) {
        let _ = refresh_profile(&app, zhudong.inner()).await;
    }
    Ok(res)
}

/// 手动核验支付结果（仅 JWT；支付完成时自动刷新余额）
#[tauri::command]
pub async fn zhudong_verify_payment_order(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    out_trade_no: String,
) -> Result<Sub2PaymentOrderResult, String> {
    let res = with_jwt_auth(&app, zhudong.inner(), move |base_url, auth| {
        let trade = out_trade_no.clone();
        async move { ZhudongClient::verify_payment_order(&base_url, &auth, &trade).await }
    })
    .await?;
    if is_payment_settled_status(&res.status) {
        let _ = refresh_profile(&app, zhudong.inner()).await;
    }
    Ok(res)
}

/// 取消未支付订单（仅 JWT）
#[tauri::command]
pub async fn zhudong_cancel_payment_order(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    order_id: i64,
) -> Result<bool, String> {
    with_jwt_auth(&app, zhudong.inner(), move |base_url, auth| async move {
        ZhudongClient::cancel_payment_order(&base_url, &auth, order_id).await
    })
    .await
}

/// 核销卡密兑换码（`POST /api/v1/redeem`，仅 JWT；成功后自动刷新余额）
#[tauri::command]
pub async fn zhudong_redeem_code(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    key: String,
) -> Result<ZhudongTopupResult, String> {
    let result = with_jwt_auth(&app, zhudong.inner(), move |base_url, auth| {
        let key = key.clone();
        async move { ZhudongClient::redeem_code(&base_url, &auth, &key).await }
    })
    .await?;
    if result.success {
        let _ = refresh_profile(&app, zhudong.inner()).await;
    }
    Ok(result)
}

/// 获取卡密兑换历史（`GET /api/v1/redeem/history`）
#[tauri::command]
pub async fn zhudong_get_redeem_history(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    page: Option<u32>,
    page_size: Option<u32>,
    redeem_type: Option<String>,
) -> Result<Sub2RedeemHistoryPage, String> {
    let p = normalize_page_number(page);
    let ps = page_size.unwrap_or(20);
    with_account_auth(&app, zhudong.inner(), move |base_url, auth| {
        let rt = redeem_type.clone();
        async move {
            ZhudongClient::get_redeem_history(&base_url, &auth, p, ps, rt.as_deref()).await
        }
    })
    .await
}

// ============================================================================
// 五、用量中心快照、调用明细与 `sk-` 实时探测
// ============================================================================

/// 获取用量中心单一聚合快照（`GET /api/v1/usage/dashboard/snapshot-v2`，45s 服务端缓存）
#[tauri::command]
pub async fn zhudong_fetch_usage_snapshot(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    start_date: Option<String>,
    end_date: Option<String>,
    timezone: Option<String>,
) -> Result<Sub2UsageSnapshot, String> {
    with_account_auth(&app, zhudong.inner(), move |base_url, auth| {
        let sd = start_date.clone();
        let ed = end_date.clone();
        let tz = timezone.clone();
        async move {
            ZhudongClient::fetch_usage_snapshot(
                &base_url,
                &auth,
                sd.as_deref(),
                ed.as_deref(),
                tz.as_deref(),
            )
            .await
        }
    })
    .await
}

/// 拉取调用账单日志（管理态走 `/api/v1/usage`；`sk-` 极速态走 `/v1/account/usage`）
#[tauri::command]
pub async fn zhudong_fetch_logs(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: Option<ZhudongLogsQuery>,
) -> Result<ZhudongLogsPage, String> {
    let query = input.unwrap_or_default();
    let store_snap = zhudong.store.clone();
    let snap = tauri::async_runtime::spawn_blocking(move || store_snap.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))?;

    if snap.auth_mode.as_deref() == Some(AUTH_MODE_API_KEY) {
        let store_sec = zhudong.store.clone();
        let key = tauri::async_runtime::spawn_blocking(move || {
            store_sec
                .load_secrets()
                .map_err(|e| format!("读取本地安全凭据失败: {e}"))?
                .quick_api_key
                .ok_or_else(|| "免登 API Key 不存在，请重新接入".to_string())
        })
        .await
        .map_err(|e| format!("读取本地安全凭据任务失败: {e}"))??;
        return ZhudongClient::fetch_sk_account_usage(&snap.base_url, &key, &query).await;
    }

    with_account_auth(&app, zhudong.inner(), move |base_url, auth| {
        let query = query.clone();
        async move { ZhudongClient::fetch_usage_logs(&base_url, &auth, &query).await }
    })
    .await
}

/// 探测指定 `sk-` API Key（或当前保存的快速 Key）的连通性、可用模型、分组与 1:1 人民币额度
#[tauri::command]
pub async fn zhudong_probe_api_key(
    zhudong: State<'_, ZhudongState>,
    api_key: Option<String>,
) -> Result<ZhudongKeyBilling, String> {
    let store = zhudong.store.clone();
    let (base_url, effective_key) =
        tauri::async_runtime::spawn_blocking(move || -> Result<(String, String), String> {
            let (base_url, _) = store.base_url_and_unit();
            let effective_key = match api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(k) => k.to_string(),
                None => store
                    .load_secrets()
                    .map_err(|e| format!("读取本地安全凭据失败: {e}"))?
                    .quick_api_key
                    .ok_or_else(|| "请提供要探测的 API Key".to_string())?,
            };
            Ok((base_url, effective_key))
        })
        .await
        .map_err(|e| format!("读取本地安全凭据任务失败: {e}"))??;
    ZhudongClient::probe_api_key(&base_url, &effective_key).await
}

// ============================================================================
// 六、CC Switch 应用桥接、桌面端重启与官方安装包（保持既有逻辑 100% 完整）
// ============================================================================

/// 批量巡检各 AI 应用的诛冬同步状态与激活状态
#[tauri::command]
pub async fn zhudong_get_apps_sync_status(
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    apps: Option<Vec<String>>,
) -> Result<Vec<ZhudongAppSyncStatus>, String> {
    let store = zhudong.store.clone();
    let app_state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (base_url, _) = store.base_url_and_unit();
        get_apps_sync_status(&app_state, &base_url, apps)
    })
    .await
    .map_err(|e| format!("读取应用同步状态失败: {e}"))?
}

/// 向单个 AI 应用一键注入/原地更新诛冬供应商（缺明文时仅从本地加密密钥库还原，绝不调用远端批量回查）
#[tauri::command]
pub async fn zhudong_inject_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    mut request: ZhudongInjectRequest,
) -> Result<ZhudongInjectResult, String> {
    let store = zhudong.store.clone();
    let (base_url, resolved_key) = {
        let needs_local_lookup =
            request.api_key.trim().is_empty() || is_masked_api_key(&request.api_key);
        let token_id = request.token_id.filter(|&id| id > 0);
        tauri::async_runtime::spawn_blocking(move || -> Result<(String, Option<String>), String> {
            let (base_url, _) = store.base_url_and_unit();
            if needs_local_lookup {
                let key = if let Some(tid) = token_id {
                    store
                        .get_local_api_key_secret(&base_url, tid)
                        .map_err(|e| format!("读取本地加密密钥库失败: {e}"))?
                } else {
                    None
                };
                return Ok((base_url, key));
            }
            Ok((base_url, None))
        })
        .await
        .map_err(|e| format!("读取本地站点配置与密钥库任务失败: {e}"))??
    };

    if request.api_key.trim().is_empty() || is_masked_api_key(&request.api_key) {
        request.api_key = resolved_key.ok_or_else(|| LOCAL_SECRET_MISSING_ERR.to_string())?;
    }

    inject_provider(
        &app,
        state.inner(),
        &zhudong.store,
        &base_url,
        request,
        true,
    )
    .await
}

/// 批量向多个 AI 应用一键注入/更新诛冬供应商（仅从本地加密密钥库补齐明文，彻底移除远端批量明文回查）
#[tauri::command]
pub async fn zhudong_batch_inject_providers(
    app: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    mut requests: Vec<ZhudongInjectRequest>,
) -> Result<Vec<ZhudongInjectResult>, String> {
    if requests.len() > 64 {
        return Err("单次批量注入最多支持 64 个应用".to_string());
    }

    let store = zhudong.store.clone();
    let (base_url, local_map) = tauri::async_runtime::spawn_blocking(move || {
        let (base_url, _) = store.base_url_and_unit();
        let map = store
            .get_local_api_key_secrets_map(&base_url)
            .unwrap_or_default();
        (base_url, map)
    })
    .await
    .map_err(|e| format!("读取本地站点配置与密钥库失败: {e}"))?;

    for req in &mut requests {
        if req.api_key.trim().is_empty() || is_masked_api_key(&req.api_key) {
            let full_key = req
                .token_id
                .filter(|&id| id > 0)
                .and_then(|id| local_map.get(&id))
                .cloned()
                .ok_or_else(|| LOCAL_SECRET_MISSING_ERR.to_string())?;
            req.api_key = full_key;
        }
    }

    let mut results = Vec::with_capacity(requests.len());
    let mut any_activated = false;
    let mut batch_err: Option<String> = None;

    for req in requests {
        match inject_provider(&app, state.inner(), &zhudong.store, &base_url, req, false).await {
            Ok(res) => {
                if res.activated || res.proxy_routed {
                    any_activated = true;
                    if let Ok(app_type) = res.app.parse::<crate::app_config::AppType>() {
                        super::bridge::notify_provider_switched(
                            &app,
                            state.inner(),
                            &app_type,
                            &res.provider_id,
                            false,
                        )
                        .await;
                    }
                }
                results.push(res);
            }
            Err(err) => {
                batch_err = Some(err);
                break;
            }
        }
    }

    if any_activated {
        crate::tray::refresh_tray_menu(&app);
    }
    if let Some(err) = batch_err {
        return Err(err);
    }
    Ok(results)
}

/// 一键切回指定应用的官方账号
#[tauri::command]
pub async fn zhudong_switch_official(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    app: String,
) -> Result<ZhudongInjectResult, String> {
    switch_official(&app_handle, state.inner(), &zhudong.store, app).await
}

/// 一键关闭/停用指定应用中正在启用的诛冬配置
#[tauri::command]
pub async fn zhudong_deactivate_provider(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    app: String,
    provider_id: Option<String>,
) -> Result<ZhudongInjectResult, String> {
    let store = zhudong.store.clone();
    let (base_url, _) = tauri::async_runtime::spawn_blocking(move || store.base_url_and_unit())
        .await
        .map_err(|e| format!("读取站点配置失败: {e}"))?;
    deactivate_provider(
        &app_handle,
        state.inner(),
        &zhudong.store,
        &base_url,
        app,
        provider_id,
    )
    .await
}

/// 一键重启并打开指定 AI 客户端
#[tauri::command]
pub async fn zhudong_restart_and_open_app(app: String) -> Result<ZhudongAppLaunchResult, String> {
    tauri::async_runtime::spawn_blocking(move || super::app_launcher::restart_and_open_app(&app))
        .await
        .map_err(|e| format!("启动应用任务执行失败: {e}"))?
}

/// 自动下载官方桌面端安装包并启动交互式安装向导
#[tauri::command]
pub async fn zhudong_download_and_launch_installer(
    app_handle: AppHandle,
    app: String,
) -> Result<ZhudongInstallerResult, String> {
    super::app_launcher::download_and_launch_installer(app_handle, &app).await
}

/// 只读检测本机已安装的官方桌面客户端
#[tauri::command]
pub async fn zhudong_detect_desktop_clients() -> Result<ZhudongDesktopClientsStatus, String> {
    tauri::async_runtime::spawn_blocking(super::app_launcher::detect_desktop_clients)
        .await
        .map_err(|e| format!("检测桌面客户端安装状态失败: {e}"))
}

/// 一键将历史旧域名（`zzz.wbzai.cn`）诛冬供应商迁移至现役域名（`zdai.xyz`）
#[tauri::command]
pub async fn zhudong_migrate_legacy_providers(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ZhudongLegacyMigrationReport, String> {
    let app_state = state.inner().clone();
    let report =
        tauri::async_runtime::spawn_blocking(move || migrate_legacy_domain_providers(&app_state))
            .await
            .map_err(|e| format!("迁移旧域名供应商任务失败: {e}"))?;
    if report.migrated_count > 0 {
        crate::tray::refresh_tray_menu(&app);
        let _ = app.emit(
            "zhudong-synced",
            serde_json::json!({ "apps": &report.migrated_apps, "migrated": true }),
        );
    }
    Ok(report)
}

fn is_payment_settled_status(status: &str) -> bool {
    status.eq_ignore_ascii_case("COMPLETED")
        || status.eq_ignore_ascii_case("PAID")
        || status.eq_ignore_ascii_case("SUCCESS")
}

/// 按用户指定的 `group_id` / `group_ids` / `group` 名称，依次在 `/api/v1/groups/available` 与 `status-meta`
/// 中解析服务端真实分组 ID；若用户指定了具体非 `default` 分组却未匹配到任何在线分组，返回明确错误防止建错分组。
fn resolve_create_token_group_id(
    input: &ZhudongCreateTokenInput,
    available: &[Sub2AvailableGroup],
    meta: Option<&Sub2StatusMeta>,
) -> Result<Option<i64>, String> {
    if let Some(gid) = input.group_id.filter(|&id| id > 0) {
        return Ok(Some(gid));
    }
    if input
        .group_ids
        .as_ref()
        .is_some_and(|ids| ids.iter().any(|&id| id > 0))
    {
        return Ok(None);
    }
    let target_name = input.group.trim();
    if target_name.is_empty() {
        return Ok(None);
    }
    if let Some(gid) = available
        .iter()
        .find(|g| g.id > 0 && g.name.trim() == target_name)
        .or_else(|| {
            available
                .iter()
                .find(|g| g.id > 0 && g.name.trim().eq_ignore_ascii_case(target_name))
        })
        .map(|g| g.id)
    {
        return Ok(Some(gid));
    }
    if let Some(gid) = meta.and_then(|m| {
        m.groups_meta
            .iter()
            .find(|g| g.group_id > 0 && g.name.trim() == target_name)
            .or_else(|| {
                m.groups_meta
                    .iter()
                    .find(|g| g.group_id > 0 && g.name.trim().eq_ignore_ascii_case(target_name))
            })
            .map(|g| g.group_id)
    }) {
        return Ok(Some(gid));
    }
    if target_name.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    Err(format!(
        "[GROUP_NOT_FOUND] 未找到分组「{target_name}」（该分组可能已在服务端下架或更名），请刷新分组列表后重试"
    ))
}

fn resolve_quick_key_billing_fields(billing: Option<&ZhudongKeyBilling>) -> (i32, f64, f64, bool) {
    let (remain_cny, used_cny, unlimited_quota) = match billing {
        Some(b) if b.valid || b.account_key.is_some() => {
            let unlimited =
                b.unlimited_quota || (b.billing_available && b.hard_limit_usd >= 100_000_000.0);
            (b.remaining_usd, b.used_usd, unlimited)
        }
        _ => (0.0, 0.0, false),
    };
    let status = match billing {
        Some(b) if !b.valid && !b.network_error => 0,
        _ => 1,
    };
    (status, remain_cny, used_cny, unlimited_quota)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_billing() -> ZhudongKeyBilling {
        ZhudongKeyBilling {
            valid: false,
            hard_limit_usd: 0.0,
            used_usd: 0.0,
            remaining_usd: 0.0,
            models: Vec::new(),
            latency_ms: 10,
            message: String::new(),
            network_error: false,
            billing_available: false,
            http_status: None,
            error_kind: None,
            error_reason: None,
            retry_after_seconds: None,
            account_key: None,
            account_balance_cny: None,
            unlimited_quota: false,
        }
    }

    #[test]
    fn quick_key_billing_distinguishes_offline_upstream_502_disabled_and_unlimited() {
        // Offline / 502 upstream error must NOT mark key disabled (status=0)
        let offline = ZhudongKeyBilling {
            valid: false,
            network_error: true,
            http_status: Some(502),
            error_kind: Some("upstream_error".into()),
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&offline)),
            (1, 0.0, 0.0, false)
        );
        assert_eq!(resolve_quick_key_billing_fields(None), (1, 0.0, 0.0, false));

        // Explicit 401 server rejection marks key disabled (status=0)
        let rejected = ZhudongKeyBilling {
            valid: false,
            network_error: false,
            http_status: Some(401),
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&rejected)),
            (0, 0.0, 0.0, false)
        );

        // Native Sub2API unlimited key (`unlimited_quota: true`)
        let unlimited = ZhudongKeyBilling {
            valid: true,
            used_usd: 12.5,
            remaining_usd: 87.5,
            unlimited_quota: true,
            billing_available: true,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&unlimited)),
            (1, 87.5, 12.5, true)
        );
    }

    #[test]
    fn resolve_create_token_group_id_uses_available_then_status_meta_and_errors_on_unknown() {
        let mk_input = |group: &str, group_id: Option<i64>| ZhudongCreateTokenInput {
            name: "test".into(),
            group: group.into(),
            group_id,
            group_ids: None,
            quota_cny: None,
            remain_quota: None,
            unlimited_quota: true,
            expires_in_days: None,
            expired_time: None,
            concurrency_limit: None,
            rate_limit_5h: None,
            rate_limit_1d: None,
            rate_limit_7d: None,
            model_limits_enabled: None,
            model_limits: None,
            model_limits_list: None,
            verification: None,
        };
        let avail = vec![Sub2AvailableGroup {
            id: 12,
            name: "deepseek官key".into(),
            ..Default::default()
        }];
        let meta = Sub2StatusMeta {
            peak_valley_state: None,
            groups_meta: vec![Sub2GroupMetaItem {
                group_id: 28,
                name: "deepseek不限量卡专属".into(),
                group_name: "deepseek不限量卡专属".into(),
                description: String::new(),
                platform: "deepseek".into(),
                rate_multiplier: 1.0,
                effective_multiplier: None,
                subscription_type: "subscription".into(),
                is_subscription: true,
                billing_type: "subscription".into(),
                billing_label: "套餐不限量".into(),
                ratio_label: "套餐专属".into(),
                is_valley: None,
                is_peak: None,
                tags: Vec::new(),
                cache_applicable: false,
                online_accounts: 1,
                total_accounts: 1,
                online_channels: 1,
                total_channels: 1,
                configured_models: Vec::new(),
                vendor_cluster: String::new(),
                vendor: String::new(),
                sort_order: 1,
            }],
            updated_at: None,
        };

        // Explicit group_id wins
        assert_eq!(
            resolve_create_token_group_id(&mk_input("anything", Some(99)), &avail, Some(&meta)),
            Ok(Some(99))
        );
        // Available group resolves case-insensitively
        assert_eq!(
            resolve_create_token_group_id(&mk_input("DeepSeek官KEY", None), &avail, Some(&meta)),
            Ok(Some(12))
        );
        // Status-meta fallback resolves when available misses
        assert_eq!(
            resolve_create_token_group_id(
                &mk_input("deepseek不限量卡专属", None),
                &avail,
                Some(&meta)
            ),
            Ok(Some(28))
        );
        // Default/empty stays None without error
        assert_eq!(
            resolve_create_token_group_id(&mk_input("default", None), &avail, Some(&meta)),
            Ok(None)
        );
        // Delisted/renamed unknown group returns explicit GROUP_NOT_FOUND error
        let err = resolve_create_token_group_id(&mk_input("已下架分组", None), &avail, Some(&meta))
            .unwrap_err();
        assert!(err.contains("[GROUP_NOT_FOUND]"));
    }

    #[test]
    fn payment_settled_status_accepts_completed_paid_and_success() {
        assert!(is_payment_settled_status("COMPLETED"));
        assert!(is_payment_settled_status("paid"));
        assert!(is_payment_settled_status("Success"));
        assert!(!is_payment_settled_status("PENDING"));
        assert!(!is_payment_settled_status("CANCELLED"));
    }
}
