//! 诛冬AI管家 25 个 Tauri IPC 命令入口。

use tauri::{AppHandle, Emitter, State};

use crate::store::AppState;

use super::auth::{
    login_with_access_token, login_with_api_key, logout, open_login_window, refresh_profile,
    with_account_auth,
};
use super::bridge::{
    deactivate_provider, get_apps_sync_status, inject_provider, migrate_legacy_domain_providers,
    switch_official,
};
use super::client::{normalize_page_number, ZhudongClient};
use super::types::{
    is_masked_api_key, mask_secret, normalize_api_key, normalize_base_url,
    resolve_quick_key_group_and_models, AccessTokenLoginInput, ApiKeyLoginInput,
    ZhudongAppLaunchResult, ZhudongAppSyncStatus, ZhudongCreateTokenInput,
    ZhudongDesktopClientsStatus, ZhudongInjectRequest, ZhudongInjectResult, ZhudongInstallerResult,
    ZhudongKeyBilling, ZhudongLegacyMigrationReport, ZhudongLoginWindowResult, ZhudongLogsPage,
    ZhudongLogsQuery, ZhudongPricingSnapshot, ZhudongSessionSnapshot, ZhudongSiteStatus,
    ZhudongToken, ZhudongTokenListResponse, ZhudongTopupResult, AUTH_CHANGED_EVENT,
    AUTH_MODE_API_KEY,
};
use super::ZhudongState;

/// 1. 获取当前本地会话快照（脱敏）
#[tauri::command]
pub async fn zhudong_get_session(
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    let store = zhudong.store.clone();
    tauri::async_runtime::spawn_blocking(move || store.snapshot())
        .await
        .map_err(|e| format!("读取本地会话失败: {e}"))
}

/// 2. 获取站点状态（`/api/status`）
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

/// 3. 打开或聚焦安全网页登录弹窗并启动会话接力监听
#[tauri::command]
pub async fn zhudong_open_login_window(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    path: Option<String>,
) -> Result<ZhudongLoginWindowResult, String> {
    open_login_window(app, zhudong.inner(), path).await
}

/// 4. 使用 Access Token 登录
#[tauri::command]
pub async fn zhudong_login_with_access_token(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: AccessTokenLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    login_with_access_token(&app, zhudong.inner(), input).await
}

/// 5. 使用已有 `sk-` API Key 免登极速接入
#[tauri::command]
pub async fn zhudong_login_with_api_key(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    input: ApiKeyLoginInput,
) -> Result<ZhudongSessionSnapshot, String> {
    login_with_api_key(&app, zhudong.inner(), input).await
}

/// 6. 刷新当前用户画像与余额
#[tauri::command]
pub async fn zhudong_refresh_profile(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    refresh_profile(&app, zhudong.inner()).await
}

/// 7. 登出并清空 OS 凭据管理器与本地会话文件
#[tauri::command]
pub async fn zhudong_logout(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongSessionSnapshot, String> {
    logout(&app, zhudong.inner()).await
}

/// 8. 获取令牌列表（自动补齐 `sk-` 前缀；免登 API Key 模式返回单条合成条目并附带实时额度）
#[tauri::command]
pub async fn zhudong_list_tokens(
    zhudong: State<'_, ZhudongState>,
    page: Option<u32>,
    size: Option<u32>,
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
        let (status, remain_cny, used_cny, unlimited_quota) =
            resolve_quick_key_billing_fields(billing.as_ref());
        let probed_models: &[String] = billing
            .as_ref()
            .filter(|b| b.valid)
            .map(|b| b.models.as_slice())
            .unwrap_or(&[]);
        let (resolved_group, model_limits_enabled, model_limits) =
            resolve_quick_key_group_and_models(snapshot.quick_key_group.as_deref(), probed_models);
        let unit = snapshot.quota_per_unit.max(1) as f64;
        let synthetic = ZhudongToken {
            id: 0,
            name: snapshot
                .quick_key_label
                .unwrap_or_else(|| "极速接入密钥".to_string()),
            masked_key: mask_secret(&key),
            key,
            status,
            remain_quota: (remain_cny * unit).round() as i64,
            used_quota: (used_cny * unit).round() as i64,
            remain_cny,
            used_cny,
            unlimited_quota,
            group: resolved_group,
            expired_time: -1,
            created_time: snapshot.last_synced_at.unwrap_or(0),
            accessed_time: snapshot.last_synced_at.unwrap_or(0),
            model_limits_enabled,
            model_limits,
        };
        return Ok(ZhudongTokenListResponse {
            items: vec![synthetic],
            total: 1,
            page: req_page,
            size: req_size,
        });
    }

    with_account_auth(
        zhudong.inner(),
        move |base_url, quota_per_unit, auth| async move {
            ZhudongClient::list_tokens(&base_url, &auth, req_page, req_size, quota_per_unit).await
        },
    )
    .await
}

/// 9. 创建新的站内令牌
#[tauri::command]
pub async fn zhudong_create_token(
    zhudong: State<'_, ZhudongState>,
    input: ZhudongCreateTokenInput,
) -> Result<ZhudongToken, String> {
    with_account_auth(zhudong.inner(), move |base_url, quota_per_unit, auth| {
        let input = input.clone();
        async move { ZhudongClient::create_token(&base_url, &auth, &input, quota_per_unit).await }
    })
    .await
}

/// 10. 删除站内令牌
#[tauri::command]
pub async fn zhudong_delete_token(
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<bool, String> {
    with_account_auth(zhudong.inner(), move |base_url, _, auth| async move {
        ZhudongClient::delete_token(&base_url, &auth, id).await
    })
    .await
}

/// 11. 拉取站内账单日志（`/api/log/self`）
#[tauri::command]
pub async fn zhudong_fetch_logs(
    zhudong: State<'_, ZhudongState>,
    input: Option<ZhudongLogsQuery>,
) -> Result<ZhudongLogsPage, String> {
    let query = input.unwrap_or_default();
    with_account_auth(zhudong.inner(), move |base_url, quota_per_unit, auth| {
        let query = query.clone();
        async move { ZhudongClient::fetch_logs(&base_url, &auth, &query, quota_per_unit).await }
    })
    .await
}

/// 12. 获取在线定价与分组目录（自动刷新过期 Bearer JWT 并与 19 分组 / 40 模型兜底合并，永不因 401 报错）
#[tauri::command]
pub async fn zhudong_fetch_pricing(
    zhudong: State<'_, ZhudongState>,
) -> Result<ZhudongPricingSnapshot, String> {
    if let Ok(snapshot) = with_account_auth(zhudong.inner(), |base_url, _, auth| async move {
        ZhudongClient::fetch_pricing_authenticated(&base_url, &auth).await
    })
    .await
    {
        return Ok(snapshot);
    }

    let store = zhudong.store.clone();
    let (base_url, _) = tauri::async_runtime::spawn_blocking(move || store.base_url_and_unit())
        .await
        .map_err(|e| format!("读取本地站点配置失败: {e}"))?;
    Ok(ZhudongClient::fetch_pricing(&base_url, None).await)
}

/// 13. 核销充值兑换码（成功后自动刷新账户余额；`refresh_profile` 内部已广播事件）
#[tauri::command]
pub async fn zhudong_redeem_code(
    app: AppHandle,
    zhudong: State<'_, ZhudongState>,
    key: String,
) -> Result<ZhudongTopupResult, String> {
    let result = with_account_auth(zhudong.inner(), move |base_url, quota_per_unit, auth| {
        let key = key.clone();
        async move { ZhudongClient::redeem_code(&base_url, &auth, &key, quota_per_unit).await }
    })
    .await?;
    if result.success {
        let _ = refresh_profile(&app, zhudong.inner()).await;
    }
    Ok(result)
}

/// 14. 探测指定 API Key（或当前保存的快速 Key）的连通性、可用模型与剩余额度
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

/// 15. 批量巡检各 AI 应用的诛冬同步状态与激活状态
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

/// 16. 向单个 AI 应用一键注入/原地更新诛冬供应商（若前端传入脱敏密钥则自动按令牌 ID 拉取明文密钥）
#[tauri::command]
pub async fn zhudong_inject_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    mut request: ZhudongInjectRequest,
) -> Result<ZhudongInjectResult, String> {
    let masked_token_id = if is_masked_api_key(&request.api_key) {
        request.token_id.filter(|&id| id > 0)
    } else {
        None
    };
    if let Some(token_id) = masked_token_id {
        let full_key = with_account_auth(zhudong.inner(), move |base_url, _, auth| async move {
            ZhudongClient::get_token_key(&base_url, &auth, token_id).await
        })
        .await?;
        request.api_key = full_key;
    }
    let store = zhudong.store.clone();
    let (base_url, _) = tauri::async_runtime::spawn_blocking(move || store.base_url_and_unit())
        .await
        .map_err(|e| format!("读取站点配置失败: {e}"))?;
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

/// 17. 批量向多个 AI 应用一键注入/更新诛冬供应商（自动批量还原脱敏密钥；即使后续某项失败，已成功激活项仍刷新托盘）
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

    let mut masked_ids: Vec<i64> = Vec::new();
    for req in &requests {
        if !is_masked_api_key(&req.api_key) {
            continue;
        }
        if let Some(id) = req
            .token_id
            .filter(|&id| id > 0 && !masked_ids.contains(&id))
        {
            masked_ids.push(id);
        }
    }
    if !masked_ids.is_empty() {
        let ids_for_batch = masked_ids.clone();
        let resolved_map = match with_account_auth(zhudong.inner(), move |base_url, _, auth| {
            let ids = ids_for_batch.clone();
            async move { ZhudongClient::get_token_keys_batch(&base_url, &auth, &ids).await }
        })
        .await
        {
            Ok(map) => map,
            Err(_) => {
                let mut fallback_map = std::collections::HashMap::new();
                for token_id in &masked_ids {
                    let tid = *token_id;
                    let key =
                        with_account_auth(zhudong.inner(), move |base_url, _, auth| async move {
                            ZhudongClient::get_token_key(&base_url, &auth, tid).await
                        })
                        .await?;
                    fallback_map.insert(tid, key);
                }
                fallback_map
            }
        };
        for req in &mut requests {
            if !is_masked_api_key(&req.api_key) {
                continue;
            }
            if let Some(full_key) = req
                .token_id
                .filter(|&id| id > 0)
                .and_then(|id| resolved_map.get(&id))
            {
                req.api_key = full_key.clone();
            }
        }
    }

    let store = zhudong.store.clone();
    let (base_url, _) = tauri::async_runtime::spawn_blocking(move || store.base_url_and_unit())
        .await
        .map_err(|e| format!("读取站点配置失败: {e}"))?;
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

/// 18. 一键切回指定应用的官方账号
#[tauri::command]
pub async fn zhudong_switch_official(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    zhudong: State<'_, ZhudongState>,
    app: String,
) -> Result<ZhudongInjectResult, String> {
    switch_official(&app_handle, state.inner(), &zhudong.store, app).await
}

/// 19. 一键关闭/停用指定应用中正在启用的诛冬配置（累加式应用从 live 配置移除，切换式应用优先还原接入前配置，无则还原官方）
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

/// 20. 一键重启并打开指定 AI 客户端（桌面端自动平滑关闭并重启，CLI 在首选终端中启动并加载最新配置）
#[tauri::command]
pub async fn zhudong_restart_and_open_app(app: String) -> Result<ZhudongAppLaunchResult, String> {
    tauri::async_runtime::spawn_blocking(move || super::app_launcher::restart_and_open_app(&app))
        .await
        .map_err(|e| format!("启动应用任务执行失败: {e}"))?
}

/// 21. 自动下载官方桌面端安装包（实时推送下载进度）并启动交互式安装向导
#[tauri::command]
pub async fn zhudong_download_and_launch_installer(
    app_handle: AppHandle,
    app: String,
) -> Result<ZhudongInstallerResult, String> {
    super::app_launcher::download_and_launch_installer(app_handle, &app).await
}

/// 22. 只读检测本机已安装的官方桌面客户端（WorkBuddy / DeepSeek / Codex / Kimi Code / OpenCode / Claude Desktop）
#[tauri::command]
pub async fn zhudong_detect_desktop_clients() -> Result<ZhudongDesktopClientsStatus, String> {
    tauri::async_runtime::spawn_blocking(super::app_launcher::detect_desktop_clients)
        .await
        .map_err(|e| format!("检测桌面客户端安装状态失败: {e}"))
}

/// 23. 按令牌 ID 获取单条站内令牌的完整明文 API Key（用于复制与写入前还原）
#[tauri::command]
pub async fn zhudong_reveal_token_key(
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<String, String> {
    with_account_auth(zhudong.inner(), move |base_url, _, auth| async move {
        ZhudongClient::get_token_key(&base_url, &auth, id).await
    })
    .await
}

/// 24. 一键将历史旧域名（`zzz.wbzai.cn`）诛冬供应商迁移至现役域名（`zdai.xyz`）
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

/// 25. 一键解除指定站内令牌的模型白名单限制（解决模型限制与所属分组不匹配问题）
#[tauri::command]
pub async fn zhudong_clear_token_model_limits(
    zhudong: State<'_, ZhudongState>,
    id: i64,
) -> Result<bool, String> {
    with_account_auth(
        zhudong.inner(),
        move |base_url, quota_per_unit, auth| async move {
            let (_, deltas) =
                ZhudongClient::clear_token_model_limits(&base_url, &auth, id, quota_per_unit)
                    .await?;
            Ok((true, deltas))
        },
    )
    .await
}

fn resolve_quick_key_billing_fields(billing: Option<&ZhudongKeyBilling>) -> (i32, f64, f64, bool) {
    let (remain_cny, used_cny, unlimited_quota) = match billing {
        Some(b) if b.valid => {
            // new-api 无限额度以超大上限（如 100,000,000）表示；billing 接口不可用或真实 $0 余额绝不误判为无限
            let unlimited = b.billing_available && b.hard_limit_usd >= 100_000_000.0;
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
        }
    }

    #[test]
    fn quick_key_billing_distinguishes_offline_disabled_zero_and_unlimited() {
        // Offline / transport error must NOT mark key disabled (status=0)
        let offline = ZhudongKeyBilling {
            valid: false,
            network_error: true,
            billing_available: false,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&offline)),
            (1, 0.0, 0.0, false)
        );
        assert_eq!(resolve_quick_key_billing_fields(None), (1, 0.0, 0.0, false));

        // Explicit server rejection (HTTP 401/403) marks key disabled (status=0)
        let rejected = ZhudongKeyBilling {
            valid: false,
            network_error: false,
            billing_available: false,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&rejected)),
            (0, 0.0, 0.0, false)
        );

        // Valid key with unavailable billing or $0 hard limit must NOT be treated as unlimited
        let no_billing = ZhudongKeyBilling {
            valid: true,
            hard_limit_usd: 0.0,
            used_usd: 0.0,
            remaining_usd: 0.0,
            network_error: false,
            billing_available: false,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&no_billing)),
            (1, 0.0, 0.0, false)
        );

        let zero_quota = ZhudongKeyBilling {
            valid: true,
            hard_limit_usd: 0.0,
            used_usd: 5.0,
            remaining_usd: 0.0,
            network_error: false,
            billing_available: true,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&zero_quota)),
            (1, 0.0, 5.0, false)
        );

        // Valid key with huge hard limit and available billing is unlimited
        let unlimited = ZhudongKeyBilling {
            valid: true,
            hard_limit_usd: 100_000_000.0,
            used_usd: 12.5,
            remaining_usd: 99_999_987.5,
            network_error: false,
            billing_available: true,
            ..sample_billing()
        };
        assert_eq!(
            resolve_quick_key_billing_fields(Some(&unlimited)),
            (1, 99_999_987.5, 12.5, true)
        );
    }
}
