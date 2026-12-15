//! 诛冬AI管家独立设备级持久化存储。
//!
//! - 非敏感会话与偏好存于 `<app_config_dir>/zhudong.json`（`0600` 原子写入，绝不修改 `cc-switch.db` Schema）
//! - 敏感凭据（网页 Cookie、Access Token、快速 API Key）在 Windows 存于 Credential Manager、
//!   macOS 存于 Keychain；Linux / 无系统凭据管理器环境下退化为仅本机 `0600` 私有存储。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::sync_utils::MutexExt;

use super::client::{
    apply_cookie_deltas, compact_cookie_str, parse_cookie_header, serialize_cookie_map,
    MAX_STORED_COOKIE_BYTES,
};
use super::types::{
    canonicalize_zhudong_base_url, is_legacy_zhudong_host, mask_secret, quota_to_cny,
    ZhudongSessionSnapshot, ZhudongUserProfile, AUTH_MODE_ACCESS_TOKEN, AUTH_MODE_API_KEY,
    AUTH_MODE_WEB_SESSION, DEFAULT_BASE_URL, DEFAULT_QUOTA_PER_UNIT,
};

const SESSION_FILE: &str = "zhudong.json";

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
const KEYCHAIN_SERVICE: &str = "zhudong-ai-manager";

pub const SECRET_WEB_COOKIE: &str = "web_cookie";
pub const SECRET_ACCESS_TOKEN: &str = "access_token";
pub const SECRET_QUICK_API_KEY: &str = "quick_api_key";

/// 切换至诛冬线路前记录的本地原有配置还原目标（仅存 ID / 模型名 / 部署模式，绝不存明文密钥）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PreZhudongRestoreTarget {
    Provider {
        provider_id: String,
    },
    DesktopExternal {
        applied_id: String,
        normal_mode: Option<String>,
        threep_mode: Option<String>,
    },
    KimiDefaultModel {
        default_model: String,
    },
    HermesModel {
        provider: Option<String>,
        default: Option<String>,
        base_url: Option<String>,
    },
}

/// 落盘到 `<app_config_dir>/zhudong.json` 的非敏感数据结构（无钥匙串平台才写入 fallback_secrets）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedSession {
    #[serde(default = "default_base_url")]
    base_url: String,
    #[serde(default = "default_quota_per_unit")]
    quota_per_unit: i64,
    #[serde(default)]
    auth_mode: Option<String>,
    #[serde(default)]
    user: Option<ZhudongUserProfile>,
    #[serde(default)]
    quick_api_key_masked: Option<String>,
    #[serde(default)]
    quick_key_group: Option<String>,
    #[serde(default)]
    quick_key_label: Option<String>,
    #[serde(default)]
    last_synced_at: Option<i64>,
    #[serde(default = "default_true")]
    auto_sync_enabled: bool,
    /// 各应用接入诛冬前的原有本地配置还原目标（不含任何密钥；登出时有意保留）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pre_zhudong_restore: BTreeMap<String, PreZhudongRestoreTarget>,
    /// 仅在无系统钥匙串（如 Linux）或显式无后端测试环境下保存密文
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    fallback_secrets: BTreeMap<String, String>,
}

impl std::fmt::Debug for PersistedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistedSession")
            .field("base_url", &self.base_url)
            .field("quota_per_unit", &self.quota_per_unit)
            .field("auth_mode", &self.auth_mode)
            .field("user", &self.user)
            .field("quick_api_key_masked", &self.quick_api_key_masked)
            .field("quick_key_group", &self.quick_key_group)
            .field("quick_key_label", &self.quick_key_label)
            .field("last_synced_at", &self.last_synced_at)
            .field("auto_sync_enabled", &self.auto_sync_enabled)
            .field("pre_zhudong_restore", &self.pre_zhudong_restore)
            .field("fallback_secrets_count", &self.fallback_secrets.len())
            .finish()
    }
}

fn default_base_url() -> String {
    DEFAULT_BASE_URL.to_string()
}

fn default_quota_per_unit() -> i64 {
    DEFAULT_QUOTA_PER_UNIT
}

fn default_true() -> bool {
    true
}

impl Default for PersistedSession {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            quota_per_unit: default_quota_per_unit(),
            auth_mode: None,
            user: None,
            quick_api_key_masked: None,
            quick_key_group: None,
            quick_key_label: None,
            last_synced_at: None,
            auto_sync_enabled: true,
            pre_zhudong_restore: BTreeMap::new(),
            fallback_secrets: BTreeMap::new(),
        }
    }
}

/// 内存中组装好的认证凭据（仅在后端内部短生命周期传递，绝不序列化到前端）
#[derive(Default, Clone)]
pub struct StoredSecrets {
    pub web_cookie: Option<String>,
    pub access_token: Option<String>,
    pub quick_api_key: Option<String>,
}

impl std::fmt::Debug for StoredSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSecrets")
            .field(
                "web_cookie",
                &self.web_cookie.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "quick_api_key",
                &self.quick_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// 系统凭据后端抽象（与 `skill_repo_tokens.rs` 相同模式，便于纯内存单测）
pub(crate) trait SecretBackend: Send + Sync {
    fn read(&self, account: &str) -> Result<Option<String>>;
    fn write(&self, account: &str, value: &str) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
}

pub struct ZhudongStore {
    session_path: PathBuf,
    secrets: Option<Box<dyn SecretBackend>>,
    lock: Mutex<()>,
}

impl ZhudongStore {
    pub fn new(app_config_dir: PathBuf) -> Self {
        Self::with_backend(app_config_dir.join(SESSION_FILE), system_backend())
    }

    pub(crate) fn with_backend(
        session_path: PathBuf,
        secrets: Option<Box<dyn SecretBackend>>,
    ) -> Self {
        Self {
            session_path,
            secrets,
            lock: Mutex::new(()),
        }
    }

    /// 读取当前会话快照（脱敏，可直接返回给前端）
    pub fn snapshot(&self) -> ZhudongSessionSnapshot {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        self.to_snapshot(&data)
    }

    /// 在单次持锁下原子读取 `(session_generation, snapshot, secrets)`，
    /// 彻底消除并发登录/登出/切号时的跨代际读取撕裂（TOCTOU）。
    pub fn snapshot_and_secrets_with_generation(
        &self,
        session_generation: &AtomicU64,
    ) -> Result<(u64, ZhudongSessionSnapshot, StoredSecrets)> {
        let _guard = self.lock.lock_recover();
        let generation = session_generation.load(Ordering::SeqCst);
        let data = self.read_persisted().unwrap_or_default();
        let secrets = StoredSecrets {
            web_cookie: self.read_secret_locked(&data, SECRET_WEB_COOKIE)?,
            access_token: self.read_secret_locked(&data, SECRET_ACCESS_TOKEN)?,
            quick_api_key: self.read_secret_locked(&data, SECRET_QUICK_API_KEY)?,
        };
        let snapshot = Self::to_snapshot_with_secrets(&data, &secrets);
        Ok((generation, snapshot, secrets))
    }

    /// 读取当前 base_url 和 quota_per_unit
    pub fn base_url_and_unit(&self) -> (String, i64) {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let unit = if data.quota_per_unit > 0 {
            data.quota_per_unit
        } else {
            DEFAULT_QUOTA_PER_UNIT
        };
        (data.base_url, unit)
    }

    /// 若本地 `zhudong.json` 仍持久化着已退役的历史域名（如 `https://zzz.wbzai.cn`），
    /// 原子迁移至现役 `DEFAULT_BASE_URL` 并剔除旧域名的 `cf_clearance` Cookie（保留 `new_api_refresh` / `session` 等）。
    pub fn migrate_legacy_base_url_if_needed(&self) -> bool {
        let _guard = self.lock.lock_recover();
        let Ok(Some(mut data)) = self.read_persisted_raw() else {
            return false;
        };
        let is_legacy = url::Url::parse(data.base_url.trim())
            .ok()
            .and_then(|u| u.host_str().map(is_legacy_zhudong_host))
            .unwrap_or(false);
        if !is_legacy {
            return false;
        }
        data.base_url = DEFAULT_BASE_URL.to_string();
        if let Ok(Some(cookie)) = self.read_secret_locked(&data, SECRET_WEB_COOKIE) {
            let (cleaned, changed) = strip_cf_clearance_cookie(&cookie);
            if changed {
                let res = if cleaned.trim().is_empty() {
                    self.delete_secret_locked(&mut data, SECRET_WEB_COOKIE)
                } else {
                    self.write_secret_locked(&mut data, SECRET_WEB_COOKIE, &cleaned)
                };
                if let Err(err) = res {
                    log::warn!("[ZhudongStore] 域名迁移时清理旧 cf_clearance Cookie 失败: {err}");
                }
            }
        }
        if let Err(err) = self.write_persisted(&data) {
            log::warn!("[ZhudongStore] 域名迁移写回 zhudong.json 失败: {err}");
            return false;
        }
        true
    }

    /// 更新缓存的站点 `quota_per_unit`（可选更新 `base_url`）；
    /// 若 `quota_per_unit` 变更且已缓存用户画像，同步重算 `quota_cny` / `used_quota_cny`。
    /// 当 `base_url` 或 `quota_per_unit` 实际发生变更且当前会话处于已登录状态时，返回最新快照供广播。
    pub fn update_site_meta(
        &self,
        base_url: Option<&str>,
        quota_per_unit: i64,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let mut changed = false;
        if let Some(url) = base_url {
            let canonical = canonicalize_zhudong_base_url(url);
            if !canonical.is_empty() && canonical != data.base_url {
                data.base_url = canonical;
                changed = true;
            }
        }
        if quota_per_unit > 0 && quota_per_unit != data.quota_per_unit {
            data.quota_per_unit = quota_per_unit;
            if let Some(ref mut u) = data.user {
                u.quota_cny = quota_to_cny(u.quota, quota_per_unit);
                u.used_quota_cny = quota_to_cny(u.used_quota, quota_per_unit);
            }
            changed = true;
        }
        if !changed {
            return Ok(None);
        }
        self.write_persisted(&data)?;
        let snapshot = self.to_snapshot(&data);
        if snapshot.authenticated {
            Ok(Some(snapshot))
        } else {
            Ok(None)
        }
    }

    /// 保存网页 Cookie 会话（自动裁剪 Cookie 至 2400B、清理跨模式遗留凭据与快速 Key 元数据）
    #[cfg(test)]
    pub fn save_web_session(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        cookie: &str,
        access_token: Option<&str>,
        user: ZhudongUserProfile,
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        self.save_web_session_locked(base_url, quota_per_unit, cookie, access_token, user)
    }

    /// 在持锁状态下校验轮询代际号后再保存网页会话，彻底消除与显式登录/登出的 TOCTOU 竞态。
    /// 若代际号已变更则不写盘直接返回 `Ok(None)`；仅在写盘成功后原子递增会话代际号并返回新代际号。
    #[allow(clippy::too_many_arguments)]
    pub fn save_web_session_if_current(
        &self,
        generation_counter: &AtomicU64,
        expected_generation: u64,
        session_generation: &AtomicU64,
        base_url: &str,
        quota_per_unit: i64,
        cookie: &str,
        access_token: Option<&str>,
        user: ZhudongUserProfile,
    ) -> Result<Option<(ZhudongSessionSnapshot, u64)>> {
        let _guard = self.lock.lock_recover();
        if generation_counter.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let snapshot =
            self.save_web_session_locked(base_url, quota_per_unit, cookie, access_token, user)?;
        let committed_generation = session_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        Ok(Some((snapshot, committed_generation)))
    }

    fn save_web_session_locked(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        cookie: &str,
        access_token: Option<&str>,
        user: ZhudongUserProfile,
    ) -> Result<ZhudongSessionSnapshot> {
        let compacted = compact_cookie_str(cookie, MAX_STORED_COOKIE_BYTES);
        let mut data = self.read_persisted().unwrap_or_default();
        self.write_secret_locked(&mut data, SECRET_WEB_COOKIE, &compacted)?;
        self.delete_secret_locked(&mut data, SECRET_QUICK_API_KEY)?;
        if let Some(token) = access_token.map(str::trim).filter(|t| !t.is_empty()) {
            self.write_secret_locked(&mut data, SECRET_ACCESS_TOKEN, token)?;
        } else {
            self.delete_secret_locked(&mut data, SECRET_ACCESS_TOKEN)?;
        }
        data.base_url = canonicalize_zhudong_base_url(base_url);
        if quota_per_unit > 0 {
            data.quota_per_unit = quota_per_unit;
        }
        data.auth_mode = Some(AUTH_MODE_WEB_SESSION.to_string());
        data.user = Some(user);
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        Ok(self.to_snapshot(&data))
    }

    /// 在持锁状态下基于 Keychain 当前最新 `SECRET_WEB_COOKIE` 原子合并 `Set-Cookie` 增量：
    /// - 校验会话代际号与当前模式仍为 `web_session`，防止登出后旧请求回写复活 Cookie；
    /// - 仅当 `allow_refresh_rotation == true`（经 `web_refresh_lock` 串行化的刷新接口）时允许修改/删除 `new_api_refresh`，
    ///   普通接口绝不会用陈旧请求前的 `new_api_refresh` 覆盖已轮换的新刷新令牌。
    pub fn merge_web_cookie_deltas(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        deltas: &[(String, Option<String>)],
        allow_refresh_rotation: bool,
    ) -> Result<Option<String>> {
        if deltas.is_empty() {
            return Ok(None);
        }
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(AUTH_MODE_WEB_SESSION) {
            return Ok(None);
        }
        let current = self
            .read_secret_locked(&data, SECRET_WEB_COOKIE)?
            .unwrap_or_default();
        let Some(merged) = apply_cookie_deltas(&current, deltas, allow_refresh_rotation) else {
            return Ok(None);
        };
        self.write_secret_locked(&mut data, SECRET_WEB_COOKIE, &merged)?;
        self.write_persisted(&data)?;
        Ok(Some(merged))
    }

    /// 仅刷新保存的网页 Cookie（当服务端返回新的 Set-Cookie 时经 2400B 裁剪后原地轮换）。
    /// 在持锁状态下同时校验会话代际号与当前模式仍为 `web_session`，防止登出后旧请求回写复活 Cookie。
    #[cfg(test)]
    pub fn update_web_cookie(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        cookie: &str,
    ) -> Result<bool> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(false);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(AUTH_MODE_WEB_SESSION) {
            return Ok(false);
        }
        let compacted = compact_cookie_str(cookie, MAX_STORED_COOKIE_BYTES);
        self.write_secret_locked(&mut data, SECRET_WEB_COOKIE, &compacted)?;
        self.write_persisted(&data)?;
        Ok(true)
    }

    /// 保存 Access Token 登录会话（同步清理网页 Cookie 与快速 API Key 遗留），
    /// 仅在落盘成功后于持锁状态下执行 `on_commit`（用于原子递增会话代际号并清空短期令牌缓存）。
    pub fn save_access_token_session_with_commit(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        access_token: &str,
        user: ZhudongUserProfile,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let snapshot =
            self.save_access_token_session_locked(base_url, quota_per_unit, access_token, user)?;
        on_commit();
        Ok(snapshot)
    }

    /// 保存 Access Token 登录会话（测试辅助入口）
    #[cfg(test)]
    pub fn save_access_token_session(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        access_token: &str,
        user: ZhudongUserProfile,
    ) -> Result<ZhudongSessionSnapshot> {
        self.save_access_token_session_with_commit(
            base_url,
            quota_per_unit,
            access_token,
            user,
            || {},
        )
    }

    /// 在持锁状态下校验会话代际号与当前模式仍为 `web_session` 后再提升为 Access Token 模式，
    /// 仅在落盘成功后原子递增会话代际号，彻底消除并发刷新与登出/切号之间的 TOCTOU 竞态。
    pub fn promote_access_token_session_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        base_url: &str,
        quota_per_unit: i64,
        access_token: &str,
        user: ZhudongUserProfile,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(AUTH_MODE_WEB_SESSION) {
            return Ok(None);
        }
        let snapshot =
            self.save_access_token_session_locked(base_url, quota_per_unit, access_token, user)?;
        session_generation.fetch_add(1, Ordering::SeqCst);
        Ok(Some(snapshot))
    }

    fn save_access_token_session_locked(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        access_token: &str,
        user: ZhudongUserProfile,
    ) -> Result<ZhudongSessionSnapshot> {
        let mut data = self.read_persisted().unwrap_or_default();
        self.delete_secret_locked(&mut data, SECRET_WEB_COOKIE)?;
        self.delete_secret_locked(&mut data, SECRET_QUICK_API_KEY)?;
        self.write_secret_locked(&mut data, SECRET_ACCESS_TOKEN, access_token)?;
        data.base_url = canonicalize_zhudong_base_url(base_url);
        if quota_per_unit > 0 {
            data.quota_per_unit = quota_per_unit;
        }
        data.auth_mode = Some(AUTH_MODE_ACCESS_TOKEN.to_string());
        data.user = Some(user);
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        Ok(self.to_snapshot(&data))
    }

    /// 保存免登极速 API Key 会话，仅在落盘成功后于持锁状态下执行 `on_commit`。
    pub fn save_api_key_session_with_commit(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        api_key: &str,
        group: Option<String>,
        label: Option<String>,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        self.delete_secret_locked(&mut data, SECRET_WEB_COOKIE)?;
        self.delete_secret_locked(&mut data, SECRET_ACCESS_TOKEN)?;
        self.write_secret_locked(&mut data, SECRET_QUICK_API_KEY, api_key)?;
        data.base_url = canonicalize_zhudong_base_url(base_url);
        if quota_per_unit > 0 {
            data.quota_per_unit = quota_per_unit;
        }
        data.auth_mode = Some(AUTH_MODE_API_KEY.to_string());
        data.user = None;
        data.quick_api_key_masked = Some(mask_secret(api_key));
        data.quick_key_group = group.filter(|s| !s.trim().is_empty());
        data.quick_key_label = label.filter(|s| !s.trim().is_empty());
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        on_commit();
        Ok(self.to_snapshot(&data))
    }

    /// 保存免登极速 API Key 会话（测试辅助入口）
    #[cfg(test)]
    pub fn save_api_key_session(
        &self,
        base_url: &str,
        quota_per_unit: i64,
        api_key: &str,
        group: Option<String>,
        label: Option<String>,
    ) -> Result<ZhudongSessionSnapshot> {
        self.save_api_key_session_with_commit(
            base_url,
            quota_per_unit,
            api_key,
            group,
            label,
            || {},
        )
    }

    /// 在持锁状态下校验会话代际号与当前模式匹配后再更新缓存的用户画像与同步时间戳，
    /// 防止过期刷新覆盖登出、API Key 模式或其他认证模式。
    pub fn update_user_profile_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        expected_auth_mode: &str,
        user: ZhudongUserProfile,
        quota_per_unit: Option<i64>,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        if expected_auth_mode != AUTH_MODE_WEB_SESSION
            && expected_auth_mode != AUTH_MODE_ACCESS_TOKEN
        {
            return Ok(None);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(expected_auth_mode) {
            return Ok(None);
        }
        if let Some(unit) = quota_per_unit.filter(|&u| u > 0) {
            data.quota_per_unit = unit;
        }
        data.user = Some(user);
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        Ok(Some(self.to_snapshot(&data)))
    }

    /// 在持锁状态下校验会话代际号与当前为 `api_key` 模式后再更新同步时间戳及可选的校正分组（免登 API Key 探测后）。
    /// 若代际号已变更或当前不处于 API Key 模式，则不写盘直接返回 `Ok(None)`。
    pub fn touch_last_synced_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        quota_per_unit: Option<i64>,
        updated_quick_group: Option<String>,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(AUTH_MODE_API_KEY) {
            return Ok(None);
        }
        if let Some(unit) = quota_per_unit.filter(|&u| u > 0) {
            data.quota_per_unit = unit;
        }
        if let Some(group) = updated_quick_group
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
        {
            data.quick_key_group = Some(group);
        }
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        Ok(Some(self.to_snapshot(&data)))
    }

    /// 读取全部可用凭据（供后端 HTTP 客户端鉴权使用）
    pub fn load_secrets(&self) -> Result<StoredSecrets> {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        Ok(StoredSecrets {
            web_cookie: self.read_secret_locked(&data, SECRET_WEB_COOKIE)?,
            access_token: self.read_secret_locked(&data, SECRET_ACCESS_TOKEN)?,
            quick_api_key: self.read_secret_locked(&data, SECRET_QUICK_API_KEY)?,
        })
    }

    /// 登出：彻底清空 OS 凭据管理器中的全部诛冬凭据与本地会话状态，并将站点地址重置为默认值；
    /// 仅在落盘成功后于持锁状态下执行 `on_commit`。
    /// 有意保留 `pre_zhudong_restore`，确保用户登出后仍能安全还原接入诛冬前的原有本地配置。
    pub fn clear_session_with_commit(
        &self,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let mut first_err: Option<anyhow::Error> = None;
        for key in [SECRET_WEB_COOKIE, SECRET_ACCESS_TOKEN, SECRET_QUICK_API_KEY] {
            if let Err(err) = self.delete_secret_locked(&mut data, key) {
                log::warn!("[ZhudongStore] 清除凭据 {key} 失败: {err}");
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        data.base_url = DEFAULT_BASE_URL.to_string();
        data.auth_mode = None;
        data.user = None;
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = None;
        data.fallback_secrets.clear();
        // 注意：绝不清空 data.pre_zhudong_restore
        self.write_persisted(&data)?;
        on_commit();
        if let Some(err) = first_err {
            log::warn!("[ZhudongStore] 登出时存在非致命凭据清理告警: {err}");
        }
        Ok(self.to_snapshot(&data))
    }

    /// 登出（测试辅助入口）
    #[cfg(test)]
    pub fn clear_session(&self) -> Result<ZhudongSessionSnapshot> {
        self.clear_session_with_commit(|| {})
    }

    /// 读取指定应用在接入诛冬前记录的还原目标
    pub fn get_pre_zhudong_restore(&self, app: &str) -> Option<PreZhudongRestoreTarget> {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        data.pre_zhudong_restore.get(app).cloned()
    }

    /// 仅在该应用尚未记录还原目标时写入，确保从诛冬 Key A 切换到 Key B 时绝不覆盖用户原有配置目标
    pub fn set_pre_zhudong_restore_if_absent(
        &self,
        app: &str,
        target: PreZhudongRestoreTarget,
    ) -> Result<bool> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        if data.pre_zhudong_restore.contains_key(app) {
            return Ok(false);
        }
        data.pre_zhudong_restore.insert(app.to_string(), target);
        self.write_persisted(&data)?;
        Ok(true)
    }

    /// 清除指定应用已消费或已重置的还原目标
    pub fn clear_pre_zhudong_restore(&self, app: &str) -> Result<()> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        if data.pre_zhudong_restore.remove(app).is_some() {
            self.write_persisted(&data)?;
        }
        Ok(())
    }

    fn to_snapshot(&self, data: &PersistedSession) -> ZhudongSessionSnapshot {
        let has_secret = |key: &str| {
            self.read_secret_locked(data, key)
                .ok()
                .flatten()
                .is_some_and(|v| !v.trim().is_empty())
        };
        let authenticated = match data.auth_mode.as_deref() {
            Some(AUTH_MODE_WEB_SESSION) => {
                has_secret(SECRET_WEB_COOKIE) || has_secret(SECRET_ACCESS_TOKEN)
            }
            Some(AUTH_MODE_ACCESS_TOKEN) => has_secret(SECRET_ACCESS_TOKEN),
            Some(AUTH_MODE_API_KEY) => has_secret(SECRET_QUICK_API_KEY),
            _ => false,
        };
        Self::build_snapshot(data, authenticated)
    }

    fn to_snapshot_with_secrets(
        data: &PersistedSession,
        secrets: &StoredSecrets,
    ) -> ZhudongSessionSnapshot {
        let non_empty = |opt: &Option<String>| opt.as_deref().is_some_and(|v| !v.trim().is_empty());
        let authenticated = match data.auth_mode.as_deref() {
            Some(AUTH_MODE_WEB_SESSION) => {
                non_empty(&secrets.web_cookie) || non_empty(&secrets.access_token)
            }
            Some(AUTH_MODE_ACCESS_TOKEN) => non_empty(&secrets.access_token),
            Some(AUTH_MODE_API_KEY) => non_empty(&secrets.quick_api_key),
            _ => false,
        };
        Self::build_snapshot(data, authenticated)
    }

    fn build_snapshot(data: &PersistedSession, authenticated: bool) -> ZhudongSessionSnapshot {
        ZhudongSessionSnapshot {
            authenticated,
            auth_mode: if authenticated {
                data.auth_mode.clone()
            } else {
                None
            },
            base_url: data.base_url.clone(),
            quota_per_unit: if data.quota_per_unit > 0 {
                data.quota_per_unit
            } else {
                DEFAULT_QUOTA_PER_UNIT
            },
            user: if authenticated {
                data.user.clone()
            } else {
                None
            },
            quick_api_key_masked: if authenticated {
                data.quick_api_key_masked.clone()
            } else {
                None
            },
            quick_key_group: if authenticated {
                data.quick_key_group.clone()
            } else {
                None
            },
            quick_key_label: if authenticated {
                data.quick_key_label.clone()
            } else {
                None
            },
            last_synced_at: data.last_synced_at,
            auto_sync_enabled: data.auto_sync_enabled,
        }
    }

    fn read_secret_locked(&self, data: &PersistedSession, key: &str) -> Result<Option<String>> {
        if let Some(backend) = &self.secrets {
            return backend.read(key);
        }
        Ok(data
            .fallback_secrets
            .get(key)
            .filter(|value| !value.is_empty())
            .cloned())
    }

    fn write_secret_locked(
        &self,
        data: &mut PersistedSession,
        key: &str,
        value: &str,
    ) -> Result<()> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(anyhow!("凭据 {key} 不能为空"));
        }
        match &self.secrets {
            Some(backend) => {
                backend.write(key, trimmed)?;
                data.fallback_secrets.remove(key);
            }
            None => {
                data.fallback_secrets
                    .insert(key.to_string(), trimmed.to_string());
            }
        }
        Ok(())
    }

    fn delete_secret_locked(&self, data: &mut PersistedSession, key: &str) -> Result<()> {
        data.fallback_secrets.remove(key);
        if let Some(backend) = &self.secrets {
            backend.delete(key)?;
        }
        Ok(())
    }

    fn read_persisted_raw(&self) -> Result<Option<PersistedSession>> {
        match std::fs::read_to_string(&self.session_path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| anyhow!("解析 zhudong.json 失败: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(anyhow!("读取 zhudong.json 失败: {e}")),
        }
    }

    fn read_persisted(&self) -> Result<PersistedSession> {
        let mut data = self.read_persisted_raw()?.unwrap_or_default();
        let canonical = canonicalize_zhudong_base_url(&data.base_url);
        data.base_url = if canonical.is_empty() {
            DEFAULT_BASE_URL.to_string()
        } else {
            canonical
        };
        Ok(data)
    }

    fn write_persisted(&self, data: &PersistedSession) -> Result<()> {
        if let Some(dir) = self.session_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(data)?;
        crate::config::atomic_write_private(&self.session_path, text.as_bytes())
            .map_err(|e| anyhow!("写入 zhudong.json 失败: {e}"))?;
        Ok(())
    }
}

fn strip_cf_clearance_cookie(cookie: &str) -> (String, bool) {
    let mut map = parse_cookie_header(cookie);
    let keys_to_remove: Vec<String> = map
        .keys()
        .filter(|k| k.eq_ignore_ascii_case("cf_clearance"))
        .cloned()
        .collect();
    if keys_to_remove.is_empty() {
        return (cookie.to_string(), false);
    }
    for key in keys_to_remove {
        map.remove(&key);
    }
    (serialize_cookie_map(&map), true)
}

#[cfg(any(target_os = "macos", windows))]
fn system_backend() -> Option<Box<dyn SecretBackend>> {
    Some(Box::new(SystemKeychain))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_backend() -> Option<Box<dyn SecretBackend>> {
    None
}

#[cfg(any(target_os = "macos", windows))]
struct SystemKeychain;

#[cfg(target_os = "macos")]
impl SecretBackend for SystemKeychain {
    fn read(&self, account: &str) -> Result<Option<String>> {
        macos::read(KEYCHAIN_SERVICE, account)
    }
    fn write(&self, account: &str, value: &str) -> Result<()> {
        macos::write(KEYCHAIN_SERVICE, account, value)
    }
    fn delete(&self, account: &str) -> Result<()> {
        macos::delete(KEYCHAIN_SERVICE, account)
    }
}

#[cfg(windows)]
impl SecretBackend for SystemKeychain {
    fn read(&self, account: &str) -> Result<Option<String>> {
        wincred::read(&wincred::target(account))
    }
    fn write(&self, account: &str, value: &str) -> Result<()> {
        wincred::write(&wincred::target(account), account, value)
    }
    fn delete(&self, account: &str) -> Result<()> {
        wincred::delete(&wincred::target(account))
    }
}

/// macOS Keychain：经 `/usr/bin/security` 存取，Cookie/Token 经 Base64 编码避开引号与分号转义问题。
#[cfg(target_os = "macos")]
mod macos {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use anyhow::{anyhow, Result};
    use base64::Engine;

    const SECURITY: &str = "/usr/bin/security";
    const NOT_FOUND_EXIT: i32 = 44;
    const B64_PREFIX: &str = "b64:";
    const MAX_MACOS_SECRET_BYTES: usize = 2400;

    pub fn read(service: &str, account: &str) -> Result<Option<String>> {
        let output = Command::new(SECURITY)
            .args(["find-generic-password", "-s", service, "-a", account, "-w"])
            .stdin(Stdio::null())
            .output()?;
        if output.status.code() == Some(NOT_FOUND_EXIT) {
            return Ok(None);
        }
        if !output.status.success() {
            return Err(anyhow!("security 退出码 {:?}", output.status.code()));
        }
        let raw = String::from_utf8(output.stdout)?;
        let raw = raw.trim_end_matches(['\r', '\n']);
        if raw.is_empty() {
            return Ok(None);
        }
        if let Some(encoded) = raw.strip_prefix(B64_PREFIX) {
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
            let decoded = String::from_utf8(bytes)?;
            Ok((!decoded.is_empty()).then_some(decoded))
        } else {
            Ok(Some(raw.to_string()))
        }
    }

    pub fn write(service: &str, account: &str, value: &str) -> Result<()> {
        if value.len() > MAX_MACOS_SECRET_BYTES {
            return Err(anyhow!("凭据长度超出 macOS 钥匙串安全上限"));
        }
        let encoded = format!(
            "{B64_PREFIX}{}",
            base64::engine::general_purpose::STANDARD.encode(value.as_bytes())
        );
        let line =
            format!("add-generic-password -U -s \"{service}\" -a \"{account}\" -w \"{encoded}\"\n");
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(line.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        let has_stderr_error = !String::from_utf8_lossy(&output.stderr).trim().is_empty();
        if !output.status.success() || has_stderr_error {
            return Err(anyhow!(
                "写入 macOS 钥匙串失败（security 退出码 {:?}）",
                output.status.code()
            ));
        }
        Ok(())
    }

    pub fn delete(service: &str, account: &str) -> Result<()> {
        let output = Command::new(SECURITY)
            .args(["delete-generic-password", "-s", service, "-a", account])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        if output.status.success() || output.status.code() == Some(NOT_FOUND_EXIT) {
            Ok(())
        } else {
            Err(anyhow!("security 退出码 {:?}", output.status.code()))
        }
    }
}

/// Windows Credential Manager：普通凭据，目标名 `zhudong-ai-manager:<account>`。
#[cfg(windows)]
mod wincred {
    use std::ptr;

    use anyhow::{anyhow, Result};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    /// Windows Generic Credential blob 最大 2560 字节
    const MAX_WINCRED_BLOB_BYTES: usize = 2560;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn target(account: &str) -> String {
        format!("{}:{account}", super::KEYCHAIN_SERVICE)
    }

    pub fn read(target: &str) -> Result<Option<String>> {
        let target = wide(target);
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: target 以 0 结尾、在调用期间存活；成功时 credential 由系统分配，下面即 CredFree。
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
        if ok == 0 {
            // SAFETY: 紧跟失败的系统调用读取错误码。
            let code = unsafe { GetLastError() };
            if code == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(anyhow!("CredReadW 失败（Windows 错误码 {code}）"));
        }
        // SAFETY: CredReadW 成功，credential 非空；读取完立即释放。
        let bytes = unsafe {
            let blob = &*credential;
            let bytes = if blob.CredentialBlob.is_null() || blob.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(blob.CredentialBlob, blob.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(credential as *const core::ffi::c_void);
            bytes
        };
        let value = String::from_utf8(bytes)?;
        Ok((!value.is_empty()).then_some(value))
    }

    pub fn write(target: &str, user: &str, value: &str) -> Result<()> {
        let blob = value.as_bytes();
        if blob.len() > MAX_WINCRED_BLOB_BYTES {
            return Err(anyhow!(
                "凭据长度超过 Windows 凭据管理器上限（{} > {MAX_WINCRED_BLOB_BYTES} 字节）",
                blob.len()
            ));
        }
        let mut target = wide(target);
        let mut user = wide(user);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: 缓冲区在 CredWriteW 调用期间保持存活且只读。
        let ok = unsafe { CredWriteW(&credential, 0) };
        if ok == 0 {
            // SAFETY: 紧跟失败的系统调用读取错误码。
            let code = unsafe { GetLastError() };
            return Err(anyhow!("CredWriteW 失败（Windows 错误码 {code}）"));
        }
        Ok(())
    }

    pub fn delete(target: &str) -> Result<()> {
        let target = wide(target);
        // SAFETY: target 以 0 结尾并在调用期间存活。
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            // SAFETY: 紧跟失败的系统调用读取错误码。
            let code = unsafe { GetLastError() };
            if code != ERROR_NOT_FOUND {
                return Err(anyhow!("CredDeleteW 失败（Windows 错误码 {code}）"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[derive(Default, Clone)]
    struct MemorySecrets {
        entries: Arc<Mutex<HashMap<String, String>>>,
    }

    impl SecretBackend for MemorySecrets {
        fn read(&self, account: &str) -> Result<Option<String>> {
            Ok(self.entries.lock_recover().get(account).cloned())
        }
        fn write(&self, account: &str, value: &str) -> Result<()> {
            self.entries
                .lock_recover()
                .insert(account.to_string(), value.to_string());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<()> {
            self.entries.lock_recover().remove(account);
            Ok(())
        }
    }

    fn sample_user() -> ZhudongUserProfile {
        ZhudongUserProfile {
            id: 7,
            username: "tester".into(),
            display_name: "测试用户".into(),
            email: "tester@example.com".into(),
            group: "default".into(),
            quota: 1_500_000,
            used_quota: 500_000,
            quota_cny: 3.0,
            used_quota_cny: 1.0,
            request_count: 12,
            aff_code: "ABCD".into(),
            status: 1,
        }
    }

    #[test]
    fn keychain_store_never_writes_plaintext_secrets_to_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem.clone())));

        let snap = store
            .save_web_session(
                DEFAULT_BASE_URL,
                500_000,
                "session=super-secret-cookie-value",
                Some("at-secret-token-value"),
                sample_user(),
            )
            .unwrap();
        assert!(snap.authenticated);
        assert_eq!(snap.auth_mode.as_deref(), Some(AUTH_MODE_WEB_SESSION));

        let raw_json = std::fs::read_to_string(&path).unwrap();
        assert!(!raw_json.contains("super-secret-cookie-value"));
        assert!(!raw_json.contains("at-secret-token-value"));

        let secrets = store.load_secrets().unwrap();
        assert_eq!(
            secrets.web_cookie.as_deref(),
            Some("session=super-secret-cookie-value")
        );
        assert_eq!(
            secrets.access_token.as_deref(),
            Some("at-secret-token-value")
        );

        let cleared = store.clear_session().unwrap();
        assert!(!cleared.authenticated);
        assert!(cleared.user.is_none());
        assert!(mem.entries.lock_recover().is_empty());
    }

    #[test]
    fn api_key_session_masks_key_in_snapshot_and_clears_on_logout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));

        let snap = store
            .save_api_key_session(
                DEFAULT_BASE_URL,
                500_000,
                "sk-zhudong-secret-1234567890",
                Some("deepseek".into()),
                Some("主力密钥".into()),
            )
            .unwrap();
        assert!(snap.authenticated);
        assert_eq!(snap.auth_mode.as_deref(), Some(AUTH_MODE_API_KEY));
        assert!(snap
            .quick_api_key_masked
            .as_deref()
            .unwrap()
            .contains("****"));
        assert!(!snap
            .quick_api_key_masked
            .as_deref()
            .unwrap()
            .contains("secret"));

        let secrets = store.load_secrets().unwrap();
        assert_eq!(
            secrets.quick_api_key.as_deref(),
            Some("sk-zhudong-secret-1234567890")
        );

        store.clear_session().unwrap();
        assert!(store.load_secrets().unwrap().quick_api_key.is_none());
    }

    #[test]
    fn cross_mode_saves_clean_stale_secrets_and_detect_keychain_wipe() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem.clone())));

        // 1. Start in API Key mode
        store
            .save_api_key_session(
                DEFAULT_BASE_URL,
                500_000,
                "sk-quick-old-123456",
                Some("deepseek".into()),
                Some("旧密钥".into()),
            )
            .unwrap();
        // 2. Switch to Access Token mode -> clears quick key & metadata
        let at_snap = store
            .save_access_token_session(DEFAULT_BASE_URL, 500_000, "at-token-1", sample_user())
            .unwrap();
        assert!(at_snap.authenticated);
        assert!(at_snap.quick_api_key_masked.is_none());
        assert!(at_snap.quick_key_group.is_none());
        assert!(at_snap.quick_key_label.is_none());
        let secrets = store.load_secrets().unwrap();
        assert!(secrets.quick_api_key.is_none());
        assert!(secrets.web_cookie.is_none());
        assert_eq!(secrets.access_token.as_deref(), Some("at-token-1"));

        // 3. Switch to Web Session with access_token=None -> deletes stale access_token & quick key, compacts cookie
        let mut huge_cookie = "session=valid_sess; bad=中文".to_string();
        for i in 0..45 {
            huge_cookie.push_str(&format!("; filler_{i}={}", "x".repeat(80)));
        }
        let web_snap = store
            .save_web_session(DEFAULT_BASE_URL, 500_000, &huge_cookie, None, sample_user())
            .unwrap();
        assert!(web_snap.authenticated);
        assert!(web_snap.quick_api_key_masked.is_none());
        let secrets = store.load_secrets().unwrap();
        assert!(secrets.access_token.is_none());
        assert!(secrets.quick_api_key.is_none());
        let saved_cookie = secrets.web_cookie.unwrap();
        assert!(saved_cookie.len() <= MAX_STORED_COOKIE_BYTES);
        assert!(saved_cookie.contains("session=valid_sess"));
        assert!(!saved_cookie.contains("中文"));

        // 4. Stale generation guard aborts without modifying store
        let gen_counter = AtomicU64::new(5);
        let session_gen = AtomicU64::new(1);
        let skipped = store
            .save_web_session_if_current(
                &gen_counter,
                4,
                &session_gen,
                DEFAULT_BASE_URL,
                500_000,
                "session=should_not_write",
                None,
                sample_user(),
            )
            .unwrap();
        assert!(skipped.is_none());
        assert_eq!(session_gen.load(Ordering::SeqCst), 1);
        assert_eq!(
            store.load_secrets().unwrap().web_cookie.as_deref(),
            Some(saved_cookie.as_str())
        );

        // 4b. update_web_cookie respects session generation and web_session auth_mode
        assert!(!store
            .update_web_cookie(&session_gen, 999, "session=stale_gen")
            .unwrap());
        assert!(store
            .update_web_cookie(&session_gen, 1, "session=rotated_cookie")
            .unwrap());
        assert_eq!(
            store.load_secrets().unwrap().web_cookie.as_deref(),
            Some("session=rotated_cookie")
        );

        // 5. External OS keychain wipe makes snapshot report unauthenticated
        mem.entries.lock_recover().clear();
        let wiped = store.snapshot();
        assert!(!wiped.authenticated);
        assert!(wiped.auth_mode.is_none());
        assert!(wiped.user.is_none());
    }

    #[test]
    fn keychain_backend_never_overridden_by_fallback_secrets_and_logout_resets_base_url() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem.clone())));

        store
            .save_web_session(
                "https://custom.example.com",
                500_000,
                "session=real_keychain_cookie",
                None,
                sample_user(),
            )
            .unwrap();

        // Tamper zhudong.json to inject malicious fallbackSecrets
        let mut raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        raw["fallbackSecrets"] = serde_json::json!({
            "web_cookie": "session=injected_fallback_cookie",
            "access_token": "at-injected"
        });
        std::fs::write(&path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

        let secrets = store.load_secrets().unwrap();
        assert_eq!(
            secrets.web_cookie.as_deref(),
            Some("session=real_keychain_cookie")
        );
        assert!(secrets.access_token.is_none());

        // Writing a new secret cleans legacy fallbackSecrets entry for that key
        let session_gen = AtomicU64::new(2);
        assert!(store
            .update_web_cookie(&session_gen, 2, "session=updated_cookie")
            .unwrap());
        let after_update = std::fs::read_to_string(&path).unwrap();
        assert!(!after_update.contains("injected_fallback_cookie"));

        // Logout clears session, resets base_url to DEFAULT_BASE_URL, and blocks stale cookie refresh
        let cleared = store.clear_session().unwrap();
        assert_eq!(cleared.base_url, DEFAULT_BASE_URL);
        assert!(!store
            .update_web_cookie(&session_gen, 2, "session=resurrected")
            .unwrap());
        assert!(store.load_secrets().unwrap().web_cookie.is_none());
    }

    #[test]
    fn stored_secrets_and_persisted_session_redact_debug() {
        let secrets = StoredSecrets {
            web_cookie: Some("session=secret-cookie-123".into()),
            access_token: Some("at-secret-token-456".into()),
            quick_api_key: Some("sk-secret-quick-789".into()),
        };
        let dbg = format!("{secrets:?}");
        assert!(!dbg.contains("secret-cookie-123"));
        assert!(!dbg.contains("at-secret-token-456"));
        assert!(!dbg.contains("sk-secret-quick-789"));
        assert!(dbg.contains("[REDACTED]"));

        let mut persisted = PersistedSession::default();
        persisted.fallback_secrets.insert(
            SECRET_WEB_COOKIE.into(),
            "session=fallback-secret-999".into(),
        );
        let p_dbg = format!("{persisted:?}");
        assert!(!p_dbg.contains("fallback-secret-999"));
    }

    #[test]
    fn generation_checked_refresh_methods_block_stale_writes_and_logout_races() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));
        let session_gen = AtomicU64::new(3);

        // 1. Web session profile refresh: stale generation rejected, current succeeds
        store
            .save_web_session(
                DEFAULT_BASE_URL,
                500_000,
                "session=web_cookie_1",
                Some("at-backup-token-1"),
                sample_user(),
            )
            .unwrap();

        let mut updated_user = sample_user();
        updated_user.quota = 2_500_000;
        updated_user.quota_cny = 5.0;
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                2,
                AUTH_MODE_WEB_SESSION,
                updated_user.clone(),
                Some(500_000),
            )
            .unwrap()
            .is_none());
        assert_eq!(store.snapshot().user.unwrap().quota, 1_500_000);

        let snap = store
            .update_user_profile_if_current(
                &session_gen,
                3,
                AUTH_MODE_WEB_SESSION,
                updated_user.clone(),
                Some(500_000),
            )
            .unwrap()
            .expect("matching generation updates profile");
        assert_eq!(snap.user.unwrap().quota, 2_500_000);

        // 2. Promote web session -> access token atomically bumps generation and deletes web cookie
        assert!(store
            .promote_access_token_session_if_current(
                &session_gen,
                2,
                DEFAULT_BASE_URL,
                500_000,
                "at-stale",
                sample_user(),
            )
            .unwrap()
            .is_none());
        assert_eq!(session_gen.load(Ordering::SeqCst), 3);

        let promoted = store
            .promote_access_token_session_if_current(
                &session_gen,
                3,
                DEFAULT_BASE_URL,
                500_000,
                "at-backup-token-1",
                updated_user.clone(),
            )
            .unwrap()
            .expect("matching generation promotes session");
        assert_eq!(promoted.auth_mode.as_deref(), Some(AUTH_MODE_ACCESS_TOKEN));
        assert_eq!(session_gen.load(Ordering::SeqCst), 4);
        assert!(store.load_secrets().unwrap().web_cookie.is_none());

        // 3. API key touch_last_synced_if_current respects generation, persists group self-heal, and blocks after logout
        store
            .save_api_key_session(
                DEFAULT_BASE_URL,
                500_000,
                "sk-quick-key-1234567890",
                Some("deepseek".into()),
                None,
            )
            .unwrap();
        assert!(store
            .touch_last_synced_if_current(&session_gen, 3, Some(500_000), None)
            .unwrap()
            .is_none());
        let healed = store
            .touch_last_synced_if_current(
                &session_gen,
                4,
                Some(500_000),
                Some("诛冬重型科研".into()),
            )
            .unwrap()
            .expect("matching generation updates sync timestamp and quick_key_group");
        assert_eq!(healed.quick_key_group.as_deref(), Some("诛冬重型科研"));

        // 4. Logout clears session; stale refresh with old generation cannot resurrect anything
        store
            .clear_session_with_commit(|| {
                session_gen.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                4,
                AUTH_MODE_WEB_SESSION,
                updated_user.clone(),
                Some(500_000),
            )
            .unwrap()
            .is_none());
        assert!(store
            .touch_last_synced_if_current(&session_gen, 4, Some(500_000), None)
            .unwrap()
            .is_none());
        assert!(store
            .promote_access_token_session_if_current(
                &session_gen,
                4,
                DEFAULT_BASE_URL,
                500_000,
                "at-resurrected",
                updated_user,
            )
            .unwrap()
            .is_none());
        assert!(!store.snapshot().authenticated);
        assert!(store.load_secrets().unwrap().access_token.is_none());
    }

    #[test]
    fn pre_zhudong_restore_is_write_once_clearable_and_survives_logout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem)));

        store
            .save_api_key_session(
                DEFAULT_BASE_URL,
                500_000,
                "sk-zhudong-secret-1234567890",
                Some("deepseek".into()),
                Some("测试密钥".into()),
            )
            .unwrap();

        let provider_target = PreZhudongRestoreTarget::Provider {
            provider_id: "user-backup-claude-deadbeef".into(),
        };
        let overwritten_target = PreZhudongRestoreTarget::Provider {
            provider_id: "user-backup-claude-99999999".into(),
        };
        assert!(store
            .set_pre_zhudong_restore_if_absent("claude", provider_target.clone())
            .unwrap());
        // Second call must NOT overwrite existing restore target (Key A -> Key B switch)
        assert!(!store
            .set_pre_zhudong_restore_if_absent("claude", overwritten_target)
            .unwrap());
        assert_eq!(
            store.get_pre_zhudong_restore("claude"),
            Some(provider_target.clone())
        );

        let desktop_target = PreZhudongRestoreTarget::DesktopExternal {
            applied_id: "ext-profile-uuid".into(),
            normal_mode: Some("3p".into()),
            threep_mode: Some("3p".into()),
        };
        let kimi_target = PreZhudongRestoreTarget::KimiDefaultModel {
            default_model: "my-provider/kimi-k2".into(),
        };
        let hermes_target = PreZhudongRestoreTarget::HermesModel {
            provider: Some("openrouter".into()),
            default: Some("anthropic/claude-opus-4-8".into()),
            base_url: Some("https://openrouter.ai/api/v1".into()),
        };
        assert!(store
            .set_pre_zhudong_restore_if_absent("claude-desktop", desktop_target.clone())
            .unwrap());
        assert!(store
            .set_pre_zhudong_restore_if_absent("kimi", kimi_target.clone())
            .unwrap());
        assert!(store
            .set_pre_zhudong_restore_if_absent("hermes", hermes_target.clone())
            .unwrap());

        // Logout must clear auth/secrets while preserving all pre_zhudong_restore targets
        let cleared = store.clear_session().unwrap();
        assert!(!cleared.authenticated);
        assert!(store.load_secrets().unwrap().quick_api_key.is_none());
        assert_eq!(
            store.get_pre_zhudong_restore("claude"),
            Some(provider_target)
        );
        assert_eq!(
            store.get_pre_zhudong_restore("claude-desktop"),
            Some(desktop_target)
        );
        assert_eq!(store.get_pre_zhudong_restore("kimi"), Some(kimi_target));
        assert_eq!(store.get_pre_zhudong_restore("hermes"), Some(hermes_target));

        // Verify persisted JSON contains no secrets
        let raw_json = std::fs::read_to_string(&path).unwrap();
        assert!(!raw_json.contains("sk-zhudong-secret-1234567890"));
        assert!(raw_json.contains("user-backup-claude-deadbeef"));
        assert!(raw_json.contains("desktop_external"));
        assert!(raw_json.contains("kimi_default_model"));
        assert!(raw_json.contains("hermes_model"));

        // Clear removes only the requested app entry
        store.clear_pre_zhudong_restore("claude").unwrap();
        assert!(store.get_pre_zhudong_restore("claude").is_none());
        assert!(store.get_pre_zhudong_restore("kimi").is_some());
        // Clearing an already-absent app is a clean no-op
        store.clear_pre_zhudong_restore("claude").unwrap();
    }

    #[test]
    fn legacy_base_url_migrates_in_memory_and_on_disk_while_stripping_cf_clearance() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        mem.write(
            SECRET_WEB_COOKIE,
            "cf_clearance=old_cf_value; new_api_refresh=tok_keep; new_api_has_session=1",
        )
        .unwrap();

        std::fs::write(
            &path,
            serde_json::to_string_pretty(&serde_json::json!({
                "baseUrl": "https://zzz.wbzai.cn",
                "quotaPerUnit": 500000,
                "authMode": AUTH_MODE_WEB_SESSION,
                "user": sample_user(),
            }))
            .unwrap(),
        )
        .unwrap();

        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem)));

        // Even before explicit migration, read_persisted canonicalizes in-memory so callers never see legacy host
        assert_eq!(store.snapshot().base_url, DEFAULT_BASE_URL);
        assert_eq!(store.base_url_and_unit().0, DEFAULT_BASE_URL);

        // Explicit migration rewrites zhudong.json and drops cf_clearance while preserving new_api_refresh
        assert!(store.migrate_legacy_base_url_if_needed());
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains(DEFAULT_BASE_URL), "{on_disk}");
        assert!(!on_disk.contains("zzz.wbzai.cn"), "{on_disk}");

        let cookie = store.load_secrets().unwrap().web_cookie.unwrap();
        assert!(!cookie.contains("cf_clearance"), "{cookie}");
        assert!(cookie.contains("new_api_refresh=tok_keep"), "{cookie}");
        assert!(cookie.contains("new_api_has_session=1"), "{cookie}");

        // Second migration call is an idempotent no-op
        assert!(!store.migrate_legacy_base_url_if_needed());

        // Saving with a legacy URL canonicalizes to DEFAULT_BASE_URL
        let saved = store
            .save_api_key_session(
                "https://zzz.wbzai.cn/v1/",
                500_000,
                "sk-test-key-1234",
                None,
                None,
            )
            .unwrap();
        assert_eq!(saved.base_url, DEFAULT_BASE_URL);
        store
            .update_site_meta(Some("https://zzz.wbzai.cn"), 500_000)
            .unwrap();
        assert_eq!(store.base_url_and_unit().0, DEFAULT_BASE_URL);
    }

    #[test]
    fn non_refresh_cookie_deltas_merge_against_latest_and_never_overwrite_rotated_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));
        let session_gen = AtomicU64::new(10);

        store
            .save_web_session(
                DEFAULT_BASE_URL,
                500_000,
                "new_api_refresh=tok_v1; cf_clearance=cf_1",
                None,
                sample_user(),
            )
            .unwrap();

        // Refresh endpoint rotates new_api_refresh under allow_refresh_rotation = true
        let rotated = store
            .merge_web_cookie_deltas(
                &session_gen,
                10,
                &[("new_api_refresh".into(), Some("tok_v2_fresh".into()))],
                true,
            )
            .unwrap()
            .expect("refresh rotation must persist");
        assert!(
            rotated.contains("new_api_refresh=tok_v2_fresh"),
            "{rotated}"
        );

        // Concurrent non-refresh endpoint returns __cf_bm and attempts stale refresh write/delete
        let merged = store
            .merge_web_cookie_deltas(
                &session_gen,
                10,
                &[
                    ("__cf_bm".into(), Some("bm_new".into())),
                    ("new_api_refresh".into(), Some("tok_v1_stale".into())),
                    ("New_Api_Refresh".into(), None),
                ],
                false,
            )
            .unwrap()
            .expect("non-refresh delta should still persist __cf_bm");
        let parsed = parse_cookie_header(&merged);
        assert_eq!(
            parsed.get("new_api_refresh").map(String::as_str),
            Some("tok_v2_fresh")
        );
        assert_eq!(parsed.get("cf_clearance").map(String::as_str), Some("cf_1"));
        assert_eq!(parsed.get("__cf_bm").map(String::as_str), Some("bm_new"));

        // Non-refresh delta carrying ONLY new_api_refresh is a clean no-op
        assert!(store
            .merge_web_cookie_deltas(
                &session_gen,
                10,
                &[("new_api_refresh".into(), Some("tok_v1_stale".into()))],
                false,
            )
            .unwrap()
            .is_none());
        assert_eq!(
            parse_cookie_header(&store.load_secrets().unwrap().web_cookie.unwrap())
                .get("new_api_refresh")
                .map(String::as_str),
            Some("tok_v2_fresh")
        );
    }

    #[test]
    fn promote_and_profile_updates_refuse_logged_out_or_mismatched_auth_modes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));
        let session_gen = AtomicU64::new(7);

        // Logged-out store: even if expected_generation matches session_gen, promote MUST NOT resurrect session
        assert!(store
            .promote_access_token_session_if_current(
                &session_gen,
                7,
                DEFAULT_BASE_URL,
                500_000,
                "at-resurrect",
                sample_user(),
            )
            .unwrap()
            .is_none());
        assert_eq!(session_gen.load(Ordering::SeqCst), 7);
        assert!(!store.snapshot().authenticated);
        assert!(store.load_secrets().unwrap().access_token.is_none());

        // API Key mode: promote and update_user_profile MUST both be refused even with matching generation
        store
            .save_api_key_session_with_commit(
                DEFAULT_BASE_URL,
                500_000,
                "sk-quick-only-123456",
                None,
                None,
                || {
                    session_gen.fetch_add(1, Ordering::SeqCst);
                },
            )
            .unwrap();
        assert_eq!(session_gen.load(Ordering::SeqCst), 8);
        assert!(store
            .promote_access_token_session_if_current(
                &session_gen,
                8,
                DEFAULT_BASE_URL,
                500_000,
                "at-hijack",
                sample_user(),
            )
            .unwrap()
            .is_none());
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                8,
                AUTH_MODE_API_KEY,
                sample_user(),
                Some(500_000),
            )
            .unwrap()
            .is_none());
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                8,
                AUTH_MODE_WEB_SESSION,
                sample_user(),
                Some(500_000),
            )
            .unwrap()
            .is_none());
        assert_eq!(session_gen.load(Ordering::SeqCst), 8);

        // Atomic snapshot + secrets + generation reader matches committed state
        let (read_gen, snap, secrets) = store
            .snapshot_and_secrets_with_generation(&session_gen)
            .unwrap();
        assert_eq!(read_gen, 8);
        assert!(snap.authenticated);
        assert_eq!(snap.auth_mode.as_deref(), Some(AUTH_MODE_API_KEY));
        assert_eq!(
            secrets.quick_api_key.as_deref(),
            Some("sk-quick-only-123456")
        );

        // Access Token mode rejects web_session profile update and accepts access_token profile update
        store
            .save_access_token_session_with_commit(
                DEFAULT_BASE_URL,
                500_000,
                "at-live-token",
                sample_user(),
                || {
                    session_gen.fetch_add(1, Ordering::SeqCst);
                },
            )
            .unwrap();
        assert_eq!(session_gen.load(Ordering::SeqCst), 9);
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                9,
                AUTH_MODE_WEB_SESSION,
                sample_user(),
                Some(500_000),
            )
            .unwrap()
            .is_none());
        assert!(store
            .update_user_profile_if_current(
                &session_gen,
                9,
                AUTH_MODE_ACCESS_TOKEN,
                sample_user(),
                Some(500_000),
            )
            .unwrap()
            .is_some());
    }

    #[test]
    fn failing_secret_write_does_not_bump_session_generation() {
        struct FailingBackend;
        impl SecretBackend for FailingBackend {
            fn read(&self, _account: &str) -> Result<Option<String>> {
                Ok(None)
            }
            fn write(&self, _account: &str, _value: &str) -> Result<()> {
                Err(anyhow!("simulated keychain write error"))
            }
            fn delete(&self, _account: &str) -> Result<()> {
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let store = ZhudongStore::with_backend(path, Some(Box::new(FailingBackend)));
        let poll_gen = AtomicU64::new(1);
        let session_gen = AtomicU64::new(5);

        assert!(store
            .save_web_session_if_current(
                &poll_gen,
                1,
                &session_gen,
                DEFAULT_BASE_URL,
                500_000,
                "session=abc",
                None,
                sample_user(),
            )
            .is_err());
        assert_eq!(session_gen.load(Ordering::SeqCst), 5);

        assert!(store
            .save_access_token_session_with_commit(
                DEFAULT_BASE_URL,
                500_000,
                "at-fail",
                sample_user(),
                || {
                    session_gen.fetch_add(1, Ordering::SeqCst);
                },
            )
            .is_err());
        assert_eq!(session_gen.load(Ordering::SeqCst), 5);

        assert!(store
            .save_api_key_session_with_commit(
                DEFAULT_BASE_URL,
                500_000,
                "sk-fail-1234",
                None,
                None,
                || {
                    session_gen.fetch_add(1, Ordering::SeqCst);
                },
            )
            .is_err());
        assert_eq!(session_gen.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn update_site_meta_recomputes_cached_user_cny_and_returns_snapshot_only_when_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));

        // Unauthenticated change writes meta but returns None
        assert!(store.update_site_meta(None, 1_000_000).unwrap().is_none());
        assert_eq!(store.base_url_and_unit().1, 1_000_000);

        // Save authenticated user at 500_000 (quota=1_500_000 -> ¥3.0, used=500_000 -> ¥1.0)
        store
            .save_web_session(
                DEFAULT_BASE_URL,
                500_000,
                "session=test_cookie",
                None,
                sample_user(),
            )
            .unwrap();

        // Same unit -> no change -> Ok(None)
        assert!(store.update_site_meta(None, 500_000).unwrap().is_none());

        // Unit changes to 1_000_000 -> recomputes quota_cny=1.5, used_quota_cny=0.5 and returns Some(snapshot)
        let updated = store
            .update_site_meta(None, 1_000_000)
            .unwrap()
            .expect("authenticated quota_per_unit change must return updated snapshot");
        assert_eq!(updated.quota_per_unit, 1_000_000);
        let user = updated.user.unwrap();
        assert!((user.quota_cny - 1.5).abs() < 1e-6);
        assert!((user.used_quota_cny - 0.5).abs() < 1e-6);
    }
}
