//! 诛冬AI管家独立设备级持久化存储（Sub2API v2.4.63-zhudong）。
//!
//! - 非敏感会话与偏好存于 `<app_config_dir>/zhudong.json`（`0600` 原子写入，绝不修改 `cc-switch.db` Schema）
//! - 敏感凭据（JWT Access/Refresh Token、`uak_` 个人接口密钥、`sk-` 极速密钥、本地密钥库主密钥）在 Windows 存于
//!   Credential Manager、macOS 存于 Keychain；Linux / 无系统凭据管理器环境下退化为仅本机 `0600` 私有存储。
//! - 本地托管的明文推理 API Key 按 `(base_url, key_id)` 经 `AES-256-GCM` 加密后原子落盘至
//!   `<app_config_dir>/zhudong-keys.vault`，主密钥独立存放于 OS 钥匙串，磁盘永不落明文。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::sync_utils::MutexExt;

use super::types::{
    canonicalize_zhudong_base_url, extract_literal_key_prefix, is_legacy_zhudong_host,
    is_masked_api_key, is_personal_api_key, local_plaintext_matches_server_prefix, mask_secret,
    normalize_api_key, ZhudongSessionSnapshot, ZhudongUserProfile, AUTH_MODE_API_KEY,
    AUTH_MODE_LEGACY_PAT, AUTH_MODE_PASSWORD_JWT, AUTH_MODE_PERSONAL_API_KEY, DEFAULT_BASE_URL,
    LEGACY_AUTH_MODE_ACCESS_TOKEN, LEGACY_AUTH_MODE_WEB_SESSION,
};

const SESSION_FILE: &str = "zhudong.json";
const KEY_VAULT_FILE: &str = "zhudong-keys.vault";
const VAULT_MASTER_KEY_BYTES: usize = 32;

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
const KEYCHAIN_SERVICE: &str = "zhudong-ai-manager";

pub const SECRET_JWT_ACCESS_TOKEN: &str = "jwt_access_token";
pub const SECRET_JWT_REFRESH_TOKEN: &str = "jwt_refresh_token";
pub const SECRET_PERSONAL_API_KEY: &str = "personal_api_key";
pub const SECRET_QUICK_API_KEY: &str = "quick_api_key";
pub const SECRET_VAULT_MASTER_KEY: &str = "api_key_vault_master_key";

/// v0.1.x 历史凭据键名（仅用于升级迁移读取与登出彻底清理）
pub const LEGACY_SECRET_WEB_COOKIE: &str = "web_cookie";
pub const LEGACY_SECRET_ACCESS_TOKEN: &str = "access_token";

const ALL_AUTH_SECRET_KEYS: &[&str] = &[
    SECRET_JWT_ACCESS_TOKEN,
    SECRET_JWT_REFRESH_TOKEN,
    SECRET_PERSONAL_API_KEY,
    SECRET_QUICK_API_KEY,
    LEGACY_SECRET_WEB_COOKIE,
    LEGACY_SECRET_ACCESS_TOKEN,
];

/// 按服务端 `key_prefix` 校验读取本地加密明文库的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalSecretLookup {
    /// 命中本地明文且通过服务端 `key_prefix` 校验（或服务端未提供有效前缀）
    Matched(String),
    /// 本地明文库中无此 `key_id` 的有效明文
    Missing,
    /// 命中本地明文但与服务端最新 `key_prefix` 不一致，已原子清理该陈旧条目
    StaleEvicted,
}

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
    #[serde(default = "default_native_unit")]
    quota_per_unit: i64,
    #[serde(default)]
    auth_mode: Option<String>,
    #[serde(default)]
    user: Option<ZhudongUserProfile>,
    #[serde(default)]
    access_expires_at: Option<i64>,
    #[serde(default)]
    allow_api_key_write: bool,
    #[serde(default)]
    legacy_pat_deprecated: bool,
    #[serde(default)]
    personal_api_key_prefix: Option<String>,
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
            .field("access_expires_at", &self.access_expires_at)
            .field("allow_api_key_write", &self.allow_api_key_write)
            .field("legacy_pat_deprecated", &self.legacy_pat_deprecated)
            .field("personal_api_key_prefix", &self.personal_api_key_prefix)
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

/// 加密落盘的本地 API Key 明文库结构（每项值为 `base64(nonce_12B || ciphertext || gcm_tag_16B)`）
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EncryptedKeyVault {
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, String>,
}

fn default_base_url() -> String {
    DEFAULT_BASE_URL.to_string()
}

fn default_native_unit() -> i64 {
    1
}

fn default_true() -> bool {
    true
}

impl Default for PersistedSession {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            quota_per_unit: default_native_unit(),
            auth_mode: None,
            user: None,
            access_expires_at: None,
            allow_api_key_write: false,
            legacy_pat_deprecated: false,
            personal_api_key_prefix: None,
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
    pub jwt_access_token: Option<String>,
    pub jwt_refresh_token: Option<String>,
    pub access_expires_at: Option<i64>,
    pub personal_api_key: Option<String>,
    pub legacy_access_token: Option<String>,
    pub quick_api_key: Option<String>,
}

impl std::fmt::Debug for StoredSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSecrets")
            .field(
                "jwt_access_token",
                &self.jwt_access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "jwt_refresh_token",
                &self.jwt_refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("access_expires_at", &self.access_expires_at)
            .field(
                "personal_api_key",
                &self.personal_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "legacy_access_token",
                &self.legacy_access_token.as_ref().map(|_| "[REDACTED]"),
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
    vault_path: PathBuf,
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
        let vault_path = session_path.with_file_name(KEY_VAULT_FILE);
        Self {
            session_path,
            vault_path,
            secrets,
            lock: Mutex::new(()),
        }
    }

    /// 读取当前会话快照（脱敏，可直接返回给前端；自动兼容 v0.1.x 升级状态而不崩溃）
    pub fn snapshot(&self) -> ZhudongSessionSnapshot {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let secrets = self.read_all_secrets_locked(&data).unwrap_or_default();
        Self::to_snapshot_with_secrets(&data, &secrets)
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
        let secrets = self.read_all_secrets_locked(&data)?;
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
            1
        };
        (data.base_url, unit)
    }

    /// 若本地 `zhudong.json` 仍持久化着已退役的历史域名（如 `https://zzz.wbzai.cn`），
    /// 原子迁移至现役 `DEFAULT_BASE_URL` 并清理 v0.1.x 废弃的网页 Cookie 凭据。
    pub fn migrate_legacy_base_url_if_needed(&self) -> bool {
        let _guard = self.lock.lock_recover();
        let Ok(Some(mut data)) = self.read_persisted_raw() else {
            return false;
        };
        let is_legacy = url::Url::parse(data.base_url.trim())
            .ok()
            .and_then(|u| u.host_str().map(is_legacy_zhudong_host))
            .unwrap_or(false);
        let mut changed = false;
        if is_legacy {
            data.base_url = DEFAULT_BASE_URL.to_string();
            changed = true;
        }
        if data.auth_mode.as_deref() == Some(LEGACY_AUTH_MODE_WEB_SESSION) {
            let _ = self.delete_secret_locked(&mut data, LEGACY_SECRET_WEB_COOKIE);
            data.auth_mode = None;
            data.user = None;
            changed = true;
        }
        if !changed {
            return false;
        }
        if let Err(err) = self.write_persisted(&data) {
            log::warn!("[ZhudongStore] 启动迁移写回 zhudong.json 失败: {err}");
            return false;
        }
        is_legacy
    }

    /// 更新缓存的站点配置（仅更新 `base_url` / `quota_per_unit`，绝不对原生余额做 500,000 重算）。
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
            changed = true;
        }
        if !changed {
            return Ok(None);
        }
        self.write_persisted(&data)?;
        let secrets = self.read_all_secrets_locked(&data)?;
        let snapshot = Self::to_snapshot_with_secrets(&data, &secrets);
        if snapshot.authenticated {
            Ok(Some(snapshot))
        } else {
            Ok(None)
        }
    }

    /// 保存 Sub2API 原生账密 JWT 会话（原子落盘 `access_token` + `refresh_token` + `access_expires_at`），
    /// 清理其他模式凭据；若切换为不同账号则同步清空旧账号本地 API Key 明文库。
    #[allow(clippy::too_many_arguments)]
    pub fn save_password_jwt_session_with_commit(
        &self,
        base_url: &str,
        access_token: &str,
        refresh_token: &str,
        access_expires_at: Option<i64>,
        user: ZhudongUserProfile,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let canonical_base = canonicalize_zhudong_base_url(base_url);
        let switched_account = data
            .user
            .as_ref()
            .is_some_and(|prev| prev.id > 0 && prev.id != user.id)
            || (!data.base_url.is_empty() && data.base_url != canonical_base);
        if switched_account {
            self.clear_key_vault_locked(&mut data);
        }

        self.clear_all_auth_secrets_locked(&mut data)?;
        self.write_secret_locked(&mut data, SECRET_JWT_ACCESS_TOKEN, access_token)?;
        if !refresh_token.trim().is_empty() {
            self.write_secret_locked(&mut data, SECRET_JWT_REFRESH_TOKEN, refresh_token)?;
        }

        data.base_url = canonical_base;
        data.quota_per_unit = 1;
        data.auth_mode = Some(AUTH_MODE_PASSWORD_JWT.to_string());
        data.user = Some(user);
        data.access_expires_at = access_expires_at;
        data.allow_api_key_write = true;
        data.legacy_pat_deprecated = false;
        data.personal_api_key_prefix = None;
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        on_commit();

        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Self::to_snapshot_with_secrets(&data, &secrets))
    }

    /// 原子轮换持久化 JWT `access_token` 与 `refresh_token`（经单飞锁调用，严格校验会话代际号）。
    pub fn update_jwt_tokens_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        access_token: &str,
        refresh_token: &str,
        access_expires_at: Option<i64>,
    ) -> Result<bool> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(false);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.auth_mode.as_deref() != Some(AUTH_MODE_PASSWORD_JWT) {
            return Ok(false);
        }
        self.write_secret_locked(&mut data, SECRET_JWT_ACCESS_TOKEN, access_token)?;
        if !refresh_token.trim().is_empty() {
            self.write_secret_locked(&mut data, SECRET_JWT_REFRESH_TOKEN, refresh_token)?;
        }
        data.access_expires_at = access_expires_at;
        self.write_persisted(&data)?;
        Ok(true)
    }

    /// 保存个人接口密钥（`uak_...`）长期会话，免疫 IP/UA 漂移；同步记录 `allow_api_key_write`。
    pub fn save_personal_api_key_session_with_commit(
        &self,
        base_url: &str,
        personal_api_key: &str,
        allow_api_key_write: bool,
        user: ZhudongUserProfile,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let canonical_base = canonicalize_zhudong_base_url(base_url);
        let switched_account = data
            .user
            .as_ref()
            .is_some_and(|prev| prev.id > 0 && prev.id != user.id)
            || (!data.base_url.is_empty() && data.base_url != canonical_base);
        if switched_account {
            self.clear_key_vault_locked(&mut data);
        }

        self.clear_all_auth_secrets_locked(&mut data)?;
        self.write_secret_locked(&mut data, SECRET_PERSONAL_API_KEY, personal_api_key)?;

        data.base_url = canonical_base;
        data.quota_per_unit = 1;
        data.auth_mode = Some(AUTH_MODE_PERSONAL_API_KEY.to_string());
        data.user = Some(user);
        data.access_expires_at = None;
        data.allow_api_key_write = allow_api_key_write;
        data.legacy_pat_deprecated = false;
        data.personal_api_key_prefix = Some(mask_secret(personal_api_key));
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        on_commit();

        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Self::to_snapshot_with_secrets(&data, &secrets))
    }

    /// 兼容保存历史非 `uak_` PAT 会话（标记 `legacy_pat_deprecated = true`，仅用于测试升级兼容路径）
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn save_legacy_pat_session_with_commit(
        &self,
        base_url: &str,
        access_token: &str,
        quota_per_unit: i64,
        user: ZhudongUserProfile,
        deprecated: bool,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let canonical_base = canonicalize_zhudong_base_url(base_url);
        let switched_account = data
            .user
            .as_ref()
            .is_some_and(|prev| prev.id > 0 && prev.id != user.id)
            || (!data.base_url.is_empty() && data.base_url != canonical_base);
        if switched_account {
            self.clear_key_vault_locked(&mut data);
        }

        self.clear_all_auth_secrets_locked(&mut data)?;
        self.write_secret_locked(&mut data, LEGACY_SECRET_ACCESS_TOKEN, access_token)?;

        data.base_url = canonical_base;
        data.quota_per_unit = quota_per_unit.max(1);
        data.auth_mode = Some(AUTH_MODE_LEGACY_PAT.to_string());
        data.user = Some(user);
        data.access_expires_at = None;
        data.allow_api_key_write = false;
        data.legacy_pat_deprecated = deprecated;
        data.personal_api_key_prefix = None;
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        on_commit();

        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Self::to_snapshot_with_secrets(&data, &secrets))
    }

    /// 保存免登极速 `sk-` API Key 会话，仅在落盘成功后于持锁状态下执行 `on_commit`。
    pub fn save_api_key_session_with_commit(
        &self,
        base_url: &str,
        api_key: &str,
        group: Option<String>,
        label: Option<String>,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        self.clear_key_vault_locked(&mut data);
        self.clear_all_auth_secrets_locked(&mut data)?;
        self.write_secret_locked(&mut data, SECRET_QUICK_API_KEY, api_key)?;

        data.base_url = canonicalize_zhudong_base_url(base_url);
        data.quota_per_unit = 1;
        data.auth_mode = Some(AUTH_MODE_API_KEY.to_string());
        data.user = None;
        data.access_expires_at = None;
        data.allow_api_key_write = false;
        data.legacy_pat_deprecated = false;
        data.personal_api_key_prefix = None;
        data.quick_api_key_masked = Some(mask_secret(api_key));
        data.quick_key_group = group.filter(|s| !s.trim().is_empty());
        data.quick_key_label = label.filter(|s| !s.trim().is_empty());
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        on_commit();

        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Self::to_snapshot_with_secrets(&data, &secrets))
    }

    /// 在持锁状态下校验会话代际号与当前模式匹配后再更新缓存的用户画像与同步时间戳。
    #[allow(clippy::too_many_arguments)]
    pub fn update_user_profile_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        expected_auth_mode: &str,
        user: ZhudongUserProfile,
        allow_api_key_write: Option<bool>,
        legacy_pat_deprecated: Option<bool>,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        let secrets = self.read_all_secrets_locked(&data)?;
        let current_mode = Self::resolve_effective_auth_mode(&data, &secrets);
        if current_mode.as_deref() != Some(expected_auth_mode) {
            return Ok(None);
        }
        data.auth_mode = Some(expected_auth_mode.to_string());
        data.user = Some(user);
        if let Some(allow) = allow_api_key_write {
            data.allow_api_key_write = allow;
        }
        if let Some(deprecated) = legacy_pat_deprecated {
            data.legacy_pat_deprecated = deprecated;
        }
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        Ok(Some(Self::to_snapshot_with_secrets(&data, &secrets)))
    }

    /// 检测到响应头 `X-Zhudong-Legacy-PAT-Deprecated: true` 时在当前代际内打标并返回最新快照供前端展示升级横幅。
    pub fn mark_legacy_pat_deprecated_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let mut data = self.read_persisted().unwrap_or_default();
        if data.legacy_pat_deprecated {
            return Ok(None);
        }
        data.legacy_pat_deprecated = true;
        self.write_persisted(&data)?;
        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Some(Self::to_snapshot_with_secrets(&data, &secrets)))
    }

    /// 在持锁状态下校验会话代际号与当前为 `api_key` 模式后再更新同步时间戳及校正分组。
    pub fn touch_last_synced_if_current(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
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
        if let Some(group) = updated_quick_group
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
        {
            data.quick_key_group = Some(group);
        }
        data.last_synced_at = Some(chrono::Utc::now().timestamp());
        self.write_persisted(&data)?;
        let secrets = self.read_all_secrets_locked(&data)?;
        Ok(Some(Self::to_snapshot_with_secrets(&data, &secrets)))
    }

    /// 读取全部可用凭据（供后端 HTTP 客户端鉴权使用）
    pub fn load_secrets(&self) -> Result<StoredSecrets> {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        self.read_all_secrets_locked(&data)
    }

    /// 登出：彻底清空 OS 凭据管理器中的全部诛冬凭据、本地加密 API Key 明文库与本地会话状态，
    /// 并将站点地址重置为默认值；有意保留 `pre_zhudong_restore`。
    pub fn clear_session_with_commit(
        &self,
        on_commit: impl FnOnce(),
    ) -> Result<ZhudongSessionSnapshot> {
        let _guard = self.lock.lock_recover();
        let snapshot = self.clear_session_locked()?;
        on_commit();
        Ok(snapshot)
    }

    /// 仅在会话代际仍为 `expected_generation` 时清空失效会话（用于 401 刷新失败/吊销），
    /// 防止竞态清空用户刚重新登录的新会话。
    pub fn clear_session_if_generation(
        &self,
        session_generation: &AtomicU64,
        expected_generation: u64,
        on_commit: impl FnOnce(),
    ) -> Result<Option<ZhudongSessionSnapshot>> {
        let _guard = self.lock.lock_recover();
        if session_generation.load(Ordering::SeqCst) != expected_generation {
            return Ok(None);
        }
        let snapshot = self.clear_session_locked()?;
        on_commit();
        Ok(Some(snapshot))
    }

    fn clear_session_locked(&self) -> Result<ZhudongSessionSnapshot> {
        let mut data = self.read_persisted().unwrap_or_default();
        self.clear_key_vault_locked(&mut data);
        if let Err(err) = self.clear_all_auth_secrets_locked(&mut data) {
            log::warn!("[ZhudongStore] 登出时存在非致命凭据清理告警: {err}");
        }
        data.base_url = DEFAULT_BASE_URL.to_string();
        data.quota_per_unit = 1;
        data.auth_mode = None;
        data.user = None;
        data.access_expires_at = None;
        data.allow_api_key_write = false;
        data.legacy_pat_deprecated = false;
        data.personal_api_key_prefix = None;
        data.quick_api_key_masked = None;
        data.quick_key_group = None;
        data.quick_key_label = None;
        data.last_synced_at = None;
        data.fallback_secrets.clear();
        // 注意：绝不清空 data.pre_zhudong_restore
        self.write_persisted(&data)?;
        Ok(Self::build_snapshot(&data, None, false))
    }

    // ========================================================================
    // 本地加密明文 API Key 库（按 (base_url, key_id) 索引，AES-256-GCM 加密落盘）
    // ========================================================================

    /// 将创建、轮换或用户手动补录的明文 `sk-...` 加密写入本地密钥库。
    pub fn save_local_api_key_secret(
        &self,
        base_url: &str,
        key_id: i64,
        raw_api_key: &str,
    ) -> Result<()> {
        if key_id <= 0 {
            return Err(anyhow!("无效的密钥 ID"));
        }
        let normalized = normalize_api_key(raw_api_key);
        if normalized.is_empty() {
            return Err(anyhow!("API Key 不能为空"));
        }
        if is_masked_api_key(&normalized) {
            return Err(anyhow!("检测到脱敏打码密钥，拒绝写入本地明文库"));
        }

        let _guard = self.lock.lock_recover();
        let mut data = self.read_persisted().unwrap_or_default();
        let master_key = self.load_or_create_vault_master_key_locked(&mut data)?;
        let entry_key = vault_entry_key(base_url, key_id);
        let sealed = encrypt_vault_value(&master_key, &entry_key, &normalized)?;

        let mut vault = self
            .read_vault_file_locked()
            .unwrap_or_else(|_| EncryptedKeyVault {
                version: 1,
                entries: BTreeMap::new(),
            });
        vault.version = 1;
        vault.entries.insert(entry_key, sealed);
        self.write_vault_file_locked(&vault)?;
        Ok(())
    }

    /// 按 `(base_url, key_id)` 读取解密后的本地托管明文 `sk-...`；不存在或不可解密时返回 `Ok(None)`。
    #[cfg(test)]
    pub fn get_local_api_key_secret(&self, base_url: &str, key_id: i64) -> Result<Option<String>> {
        if key_id <= 0 {
            return Ok(None);
        }
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let Some(master_key) = self.read_vault_master_key_locked(&data)? else {
            return Ok(None);
        };
        let vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let entry_key = vault_entry_key(base_url, key_id);
        let Some(sealed) = vault.entries.get(&entry_key) else {
            return Ok(None);
        };
        match decrypt_vault_value(&master_key, &entry_key, sealed) {
            Ok(plain) if !plain.trim().is_empty() && !is_masked_api_key(&plain) => Ok(Some(plain)),
            Ok(_) => Ok(None),
            Err(err) => {
                log::warn!("[ZhudongStore] 解密本地 API Key 失败 (key_id={key_id}): {err}");
                Ok(None)
            }
        }
    }

    /// 单次持锁批量读取指定 `base_url` 下全部本地托管的明文 `sk-...` 映射（供列表接口高效回填）。
    #[cfg(test)]
    pub fn get_local_api_key_secrets_map(&self, base_url: &str) -> Result<BTreeMap<i64, String>> {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let Some(master_key) = self.read_vault_master_key_locked(&data)? else {
            return Ok(BTreeMap::new());
        };
        let vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok(BTreeMap::new()),
        };
        let prefix = vault_base_prefix(base_url);
        let mut out = BTreeMap::new();
        for (entry_key, sealed) in &vault.entries {
            let Some(id_str) = entry_key.strip_prefix(&prefix) else {
                continue;
            };
            let Ok(key_id) = id_str.parse::<i64>() else {
                continue;
            };
            if key_id <= 0 {
                continue;
            }
            if let Ok(plain) = decrypt_vault_value(&master_key, entry_key, sealed) {
                if !plain.trim().is_empty() && !is_masked_api_key(&plain) {
                    out.insert(key_id, plain);
                }
            }
        }
        Ok(out)
    }

    /// 删除指定 `(base_url, key_id)` 的本地缓存明文（不影响远端密钥）
    pub fn delete_local_api_key_secret(&self, base_url: &str, key_id: i64) -> Result<bool> {
        if key_id <= 0 {
            return Ok(false);
        }
        let _guard = self.lock.lock_recover();
        let mut vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok(false),
        };
        let entry_key = vault_entry_key(base_url, key_id);
        if vault.entries.remove(&entry_key).is_some() {
            self.write_vault_file_locked(&vault)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// 单次持锁按 `(base_url, key_id)` 读取解密后的本地明文并与服务端 `server_prefix` 核对；
    /// 若缓存明文与服务端最新前缀不匹配，则原子删除该陈旧条目并返回 [`LocalSecretLookup::StaleEvicted`]。
    pub fn get_local_api_key_secret_for_prefix(
        &self,
        base_url: &str,
        key_id: i64,
        server_prefix: &str,
    ) -> Result<LocalSecretLookup> {
        if key_id <= 0 {
            return Ok(LocalSecretLookup::Missing);
        }
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let Some(master_key) = self.read_vault_master_key_locked(&data)? else {
            return Ok(LocalSecretLookup::Missing);
        };
        let mut vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok(LocalSecretLookup::Missing),
        };
        let entry_key = vault_entry_key(base_url, key_id);
        let Some(sealed) = vault.entries.get(&entry_key) else {
            return Ok(LocalSecretLookup::Missing);
        };
        match decrypt_vault_value(&master_key, &entry_key, sealed) {
            Ok(plain) if !plain.trim().is_empty() && !is_masked_api_key(&plain) => {
                if local_plaintext_matches_server_prefix(&plain, server_prefix) {
                    Ok(LocalSecretLookup::Matched(plain))
                } else {
                    vault.entries.remove(&entry_key);
                    if let Err(err) = self.write_vault_file_locked(&vault) {
                        log::warn!(
                            "[ZhudongStore] 清理前缀不匹配的过期本地密钥失败 (key_id={key_id}): {err}"
                        );
                    } else {
                        log::warn!(
                            "[ZhudongStore] 检测到本地缓存密钥与服务端最新前缀不一致（疑似跨端轮换），已自动清理陈旧缓存 (key_id={key_id})"
                        );
                    }
                    Ok(LocalSecretLookup::StaleEvicted)
                }
            }
            Ok(_) => Ok(LocalSecretLookup::Missing),
            Err(err) => {
                log::warn!("[ZhudongStore] 解密本地 API Key 失败 (key_id={key_id}): {err}");
                Ok(LocalSecretLookup::Missing)
            }
        }
    }

    /// 单次持锁批量读取并按服务端 `key_prefix` 核对指定 `base_url` 下的本地托管明文映射：
    /// - 对 `server_prefixes` 中存在且前缀不匹配的陈旧缓存条目，原子从本地密钥库清理且不返回；
    /// - 不在 `server_prefixes` 中的条目保持原样不误删（兼容分页或搜索筛选列表）。
    ///
    /// 返回 `(有效明文映射, 已清理的过期 key_id 列表)`。
    pub fn reconcile_local_api_key_secrets_map(
        &self,
        base_url: &str,
        server_prefixes: &BTreeMap<i64, String>,
    ) -> Result<(BTreeMap<i64, String>, Vec<i64>)> {
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let Some(master_key) = self.read_vault_master_key_locked(&data)? else {
            return Ok((BTreeMap::new(), Vec::new()));
        };
        let mut vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok((BTreeMap::new(), Vec::new())),
        };
        let prefix = vault_base_prefix(base_url);
        let mut matched = BTreeMap::new();
        let mut stale_entry_keys: Vec<(i64, String)> = Vec::new();
        for (entry_key, sealed) in &vault.entries {
            let Some(id_str) = entry_key.strip_prefix(&prefix) else {
                continue;
            };
            let Ok(key_id) = id_str.parse::<i64>() else {
                continue;
            };
            if key_id <= 0 {
                continue;
            }
            if let Ok(plain) = decrypt_vault_value(&master_key, entry_key, sealed) {
                if plain.trim().is_empty() || is_masked_api_key(&plain) {
                    continue;
                }
                if let Some(server_prefix) = server_prefixes.get(&key_id) {
                    if !local_plaintext_matches_server_prefix(&plain, server_prefix) {
                        stale_entry_keys.push((key_id, entry_key.clone()));
                        continue;
                    }
                }
                matched.insert(key_id, plain);
            }
        }

        let mut evicted_ids = Vec::with_capacity(stale_entry_keys.len());
        if !stale_entry_keys.is_empty() {
            for (key_id, entry_key) in stale_entry_keys {
                if vault.entries.remove(&entry_key).is_some() {
                    evicted_ids.push(key_id);
                }
            }
            if !evicted_ids.is_empty() {
                if let Err(err) = self.write_vault_file_locked(&vault) {
                    log::warn!(
                        "[ZhudongStore] 批量清理过期本地密钥失败 (key_ids={evicted_ids:?}): {err}"
                    );
                } else {
                    log::warn!(
                        "[ZhudongStore] 检测到本地缓存密钥与服务端最新前缀不一致（疑似跨端轮换），已自动清理陈旧缓存 (key_ids={evicted_ids:?})"
                    );
                }
            }
        }
        Ok((matched, evicted_ids))
    }

    /// 单次持锁原子清理与服务端最新 `key_prefix` 不匹配的本地缓存明文条目：
    /// 仅当当前持锁重读解密的明文仍不匹配 `server_prefix` 时才删除，避免竞态误删并发刚写入的新明文。
    pub fn purge_mismatched_local_api_key_secrets(
        &self,
        base_url: &str,
        expected_prefixes: &[(i64, String)],
    ) -> Result<Vec<i64>> {
        if expected_prefixes.is_empty() {
            return Ok(Vec::new());
        }
        let _guard = self.lock.lock_recover();
        let data = self.read_persisted().unwrap_or_default();
        let Some(master_key) = self.read_vault_master_key_locked(&data)? else {
            return Ok(Vec::new());
        };
        let mut vault = match self.read_vault_file_locked() {
            Ok(v) => v,
            Err(_) => return Ok(Vec::new()),
        };

        let mut evicted_ids = Vec::new();
        for (key_id, server_prefix) in expected_prefixes {
            if *key_id <= 0 {
                continue;
            }
            let literal = extract_literal_key_prefix(server_prefix);
            if literal.is_empty() || literal.eq_ignore_ascii_case("sk-") {
                continue;
            }
            let entry_key = vault_entry_key(base_url, *key_id);
            let should_remove = match vault.entries.get(&entry_key) {
                Some(sealed) => match decrypt_vault_value(&master_key, &entry_key, sealed) {
                    Ok(plain) => !local_plaintext_matches_server_prefix(&plain, server_prefix),
                    Err(_) => false,
                },
                None => false,
            };
            if should_remove && vault.entries.remove(&entry_key).is_some() {
                evicted_ids.push(*key_id);
            }
        }

        if !evicted_ids.is_empty() {
            self.write_vault_file_locked(&vault)?;
            log::warn!(
                "[ZhudongStore] 已原子清理与服务端前缀不匹配的本地陈旧密钥缓存 (key_ids={evicted_ids:?})"
            );
        }
        Ok(evicted_ids)
    }

    // ========================================================================
    // 应用原有配置还原目标（与 bridge.rs 100% 兼容）
    // ========================================================================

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

    // ========================================================================
    // 内部实现细节
    // ========================================================================

    fn read_all_secrets_locked(&self, data: &PersistedSession) -> Result<StoredSecrets> {
        let jwt_access_token = self.read_secret_locked(data, SECRET_JWT_ACCESS_TOKEN)?;
        let jwt_refresh_token = self.read_secret_locked(data, SECRET_JWT_REFRESH_TOKEN)?;
        let mut personal_api_key = self.read_secret_locked(data, SECRET_PERSONAL_API_KEY)?;
        let legacy_access_token = self.read_secret_locked(data, LEGACY_SECRET_ACCESS_TOKEN)?;
        let quick_api_key = self.read_secret_locked(data, SECRET_QUICK_API_KEY)?;

        // 平滑升级：若历史 `access_token` 已是 `uak_` 格式，直接无缝识别为 `personal_api_key`
        if personal_api_key.is_none() {
            if let Some(ref legacy) = legacy_access_token {
                if is_personal_api_key(legacy) {
                    personal_api_key = Some(legacy.clone());
                }
            }
        }

        Ok(StoredSecrets {
            jwt_access_token,
            jwt_refresh_token,
            access_expires_at: data.access_expires_at,
            personal_api_key,
            legacy_access_token,
            quick_api_key,
        })
    }

    fn resolve_effective_auth_mode(
        data: &PersistedSession,
        secrets: &StoredSecrets,
    ) -> Option<String> {
        let non_empty = |opt: &Option<String>| opt.as_deref().is_some_and(|v| !v.trim().is_empty());
        match data.auth_mode.as_deref() {
            Some(AUTH_MODE_PASSWORD_JWT) => {
                if non_empty(&secrets.jwt_access_token) || non_empty(&secrets.jwt_refresh_token) {
                    Some(AUTH_MODE_PASSWORD_JWT.to_string())
                } else {
                    None
                }
            }
            Some(AUTH_MODE_PERSONAL_API_KEY) => {
                non_empty(&secrets.personal_api_key).then(|| AUTH_MODE_PERSONAL_API_KEY.to_string())
            }
            Some(AUTH_MODE_API_KEY) => {
                non_empty(&secrets.quick_api_key).then(|| AUTH_MODE_API_KEY.to_string())
            }
            Some(AUTH_MODE_LEGACY_PAT) | Some(LEGACY_AUTH_MODE_ACCESS_TOKEN) => {
                if non_empty(&secrets.personal_api_key) {
                    Some(AUTH_MODE_PERSONAL_API_KEY.to_string())
                } else if non_empty(&secrets.legacy_access_token) {
                    Some(AUTH_MODE_LEGACY_PAT.to_string())
                } else {
                    None
                }
            }
            // 旧版 new-api Cookie 登录态（`web_session`）无法复用至 Sub2API，平滑退回未登录态
            Some(LEGACY_AUTH_MODE_WEB_SESSION) | None => None,
            _ => None,
        }
    }

    fn to_snapshot_with_secrets(
        data: &PersistedSession,
        secrets: &StoredSecrets,
    ) -> ZhudongSessionSnapshot {
        let effective_mode = Self::resolve_effective_auth_mode(data, secrets);
        let authenticated = effective_mode.is_some();
        Self::build_snapshot(data, effective_mode, authenticated)
    }

    fn build_snapshot(
        data: &PersistedSession,
        effective_mode: Option<String>,
        authenticated: bool,
    ) -> ZhudongSessionSnapshot {
        let is_legacy_pat = effective_mode.as_deref() == Some(AUTH_MODE_LEGACY_PAT);
        let allow_write = if !authenticated {
            false
        } else if effective_mode.as_deref() == Some(AUTH_MODE_PASSWORD_JWT) {
            true
        } else if effective_mode.as_deref() == Some(AUTH_MODE_PERSONAL_API_KEY) {
            data.allow_api_key_write
        } else {
            false
        };
        ZhudongSessionSnapshot {
            authenticated,
            auth_mode: if authenticated { effective_mode } else { None },
            base_url: data.base_url.clone(),
            quota_per_unit: if data.quota_per_unit > 0 {
                data.quota_per_unit
            } else {
                1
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
            allow_api_key_write: allow_write,
            legacy_pat_deprecated: authenticated && (data.legacy_pat_deprecated || is_legacy_pat),
            personal_api_key_prefix: if authenticated {
                data.personal_api_key_prefix.clone()
            } else {
                None
            },
        }
    }

    fn clear_all_auth_secrets_locked(&self, data: &mut PersistedSession) -> Result<()> {
        let mut first_err: Option<anyhow::Error> = None;
        for key in ALL_AUTH_SECRET_KEYS {
            if let Err(err) = self.delete_secret_locked(data, key) {
                log::warn!("[ZhudongStore] 清除凭据 {key} 失败: {err}");
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        if let Some(err) = first_err {
            Err(err)
        } else {
            Ok(())
        }
    }

    fn clear_key_vault_locked(&self, data: &mut PersistedSession) {
        if self.vault_path.exists() {
            if let Err(err) = std::fs::remove_file(&self.vault_path) {
                log::warn!("[ZhudongStore] 清理本地加密 API Key vault 文件失败: {err}");
            }
        }
        if let Err(err) = self.delete_secret_locked(data, SECRET_VAULT_MASTER_KEY) {
            log::warn!("[ZhudongStore] 清理本地加密密钥库主密钥失败: {err}");
        }
    }

    fn read_vault_master_key_locked(&self, data: &PersistedSession) -> Result<Option<[u8; 32]>> {
        let Some(encoded) = self.read_secret_locked(data, SECRET_VAULT_MASTER_KEY)? else {
            return Ok(None);
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|e| anyhow!("解码本地密钥库主密钥失败: {e}"))?;
        if bytes.len() != VAULT_MASTER_KEY_BYTES {
            return Err(anyhow!("本地密钥库主密钥长度无效"));
        }
        let mut key = [0u8; VAULT_MASTER_KEY_BYTES];
        key.copy_from_slice(&bytes);
        Ok(Some(key))
    }

    fn load_or_create_vault_master_key_locked(
        &self,
        data: &mut PersistedSession,
    ) -> Result<[u8; 32]> {
        if let Ok(Some(existing)) = self.read_vault_master_key_locked(data) {
            return Ok(existing);
        }
        let mut key = [0u8; VAULT_MASTER_KEY_BYTES];
        SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| anyhow!("生成本地密钥库随机主密钥失败"))?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(key);
        self.write_secret_locked(data, SECRET_VAULT_MASTER_KEY, &encoded)?;
        // 若在无 OS 钥匙串环境下写入了 fallback_secrets，必须同步落盘 zhudong.json
        if self.secrets.is_none() {
            self.write_persisted(data)?;
        }
        Ok(key)
    }

    fn read_vault_file_locked(&self) -> Result<EncryptedKeyVault> {
        let text = std::fs::read_to_string(&self.vault_path)?;
        serde_json::from_str(&text).map_err(|e| anyhow!("解析本地密钥库失败: {e}"))
    }

    fn write_vault_file_locked(&self, vault: &EncryptedKeyVault) -> Result<()> {
        if let Some(dir) = self.vault_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(vault)?;
        crate::config::atomic_write_private(&self.vault_path, text.as_bytes())
            .map_err(|e| anyhow!("写入本地加密密钥库失败: {e}"))?;
        Ok(())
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

fn vault_base_prefix(base_url: &str) -> String {
    let canonical = canonicalize_zhudong_base_url(base_url).to_ascii_lowercase();
    let root = if canonical.is_empty() {
        DEFAULT_BASE_URL.to_ascii_lowercase()
    } else {
        canonical
    };
    format!("{root}#")
}

fn vault_entry_key(base_url: &str, key_id: i64) -> String {
    format!("{}{key_id}", vault_base_prefix(base_url))
}

fn encrypt_vault_value(master_key: &[u8; 32], aad: &str, plaintext: &str) -> Result<String> {
    let unbound = UnboundKey::new(&AES_256_GCM, master_key)
        .map_err(|_| anyhow!("初始化 AES-256-GCM 加密密钥失败"))?;
    let key = LessSafeKey::new(unbound);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| anyhow!("生成加密随机 Nonce 失败"))?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let mut in_out = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(aad.as_bytes()), &mut in_out)
        .map_err(|_| anyhow!("加密本地 API Key 失败"))?;
    let mut combined = Vec::with_capacity(NONCE_LEN + in_out.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&in_out);
    Ok(base64::engine::general_purpose::STANDARD.encode(combined))
}

fn decrypt_vault_value(master_key: &[u8; 32], aad: &str, encoded: &str) -> Result<String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|e| anyhow!("解码本地密钥密文失败: {e}"))?;
    if raw.len() <= NONCE_LEN {
        return Err(anyhow!("本地密钥密文长度异常"));
    }
    let (nonce_slice, cipher_slice) = raw.split_at(NONCE_LEN);
    let unbound = UnboundKey::new(&AES_256_GCM, master_key)
        .map_err(|_| anyhow!("初始化 AES-256-GCM 解密密钥失败"))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::try_assume_unique_for_key(nonce_slice)
        .map_err(|_| anyhow!("本地密钥 Nonce 长度无效"))?;
    let mut buf = cipher_slice.to_vec();
    let plain = key
        .open_in_place(nonce, Aad::from(aad.as_bytes()), &mut buf)
        .map_err(|_| anyhow!("解密本地 API Key 失败（密钥不匹配或密文被篡改）"))?;
    String::from_utf8(plain.to_vec()).map_err(|e| anyhow!("本地密钥 UTF-8 解码失败: {e}"))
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

/// macOS Keychain：经 `/usr/bin/security` 存取，Token 经 Base64 编码避开引号与分号转义问题。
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

    fn sample_user(id: i64) -> ZhudongUserProfile {
        ZhudongUserProfile {
            id,
            username: format!("user_{id}"),
            display_name: format!("测试用户{id}"),
            email: format!("user{id}@example.com"),
            role: "user".into(),
            group: "default".into(),
            allowed_groups: vec![1, 2, 7],
            balance: 88.5,
            total_recharged: 200.0,
            concurrency: 100,
            quota: 0,
            used_quota: 0,
            quota_cny: 88.5,
            used_quota_cny: 111.5,
            request_count: 12,
            aff_code: String::new(),
            status: 1,
            status_text: "active".into(),
            created_at: None,
            updated_at: None,
        }
    }

    #[test]
    fn password_jwt_session_and_refresh_rotation_never_leak_plaintext_to_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem.clone())));
        let session_gen = AtomicU64::new(1);

        let snap = store
            .save_password_jwt_session_with_commit(
                DEFAULT_BASE_URL,
                "jwt-access-secret-1",
                "jwt-refresh-secret-1",
                Some(1_800_000_000),
                sample_user(7),
                || {
                    session_gen.fetch_add(1, Ordering::SeqCst);
                },
            )
            .unwrap();
        assert!(snap.authenticated);
        assert_eq!(snap.auth_mode.as_deref(), Some(AUTH_MODE_PASSWORD_JWT));
        assert!(snap.allow_api_key_write);
        assert!(!snap.legacy_pat_deprecated);

        let raw_json = std::fs::read_to_string(&path).unwrap();
        assert!(!raw_json.contains("jwt-access-secret-1"));
        assert!(!raw_json.contains("jwt-refresh-secret-1"));

        // Stale generation cannot rotate tokens
        assert!(!store
            .update_jwt_tokens_if_current(
                &session_gen,
                1,
                "jwt-access-stale",
                "jwt-refresh-stale",
                Some(1_800_000_500),
            )
            .unwrap());

        // Matching generation atomically rotates access & refresh tokens
        assert!(store
            .update_jwt_tokens_if_current(
                &session_gen,
                2,
                "jwt-access-secret-2",
                "jwt-refresh-secret-2",
                Some(1_800_003_600),
            )
            .unwrap());
        let secrets = store.load_secrets().unwrap();
        assert_eq!(
            secrets.jwt_access_token.as_deref(),
            Some("jwt-access-secret-2")
        );
        assert_eq!(
            secrets.jwt_refresh_token.as_deref(),
            Some("jwt-refresh-secret-2")
        );
        assert_eq!(secrets.access_expires_at, Some(1_800_003_600));
    }

    #[test]
    fn encrypted_api_key_vault_stores_ciphertext_on_disk_and_clears_on_logout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem.clone())));

        store
            .save_password_jwt_session_with_commit(
                DEFAULT_BASE_URL,
                "jwt-a",
                "jwt-r",
                None,
                sample_user(10),
                || {},
            )
            .unwrap();

        // Save two plaintext keys
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 101, "sk-plain-key-alpha-1234567890")
            .unwrap();
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 102, "sk-plain-key-beta-9876543210")
            .unwrap();

        // Masked keys are rejected
        assert!(store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 103, "sk-abcd****efgh")
            .is_err());

        // Vault file on disk MUST NOT contain plaintext API keys
        let vault_raw = std::fs::read_to_string(dir.path().join(KEY_VAULT_FILE)).unwrap();
        assert!(!vault_raw.contains("sk-plain-key-alpha-1234567890"));
        assert!(!vault_raw.contains("sk-plain-key-beta-9876543210"));

        // Lookup by (base_url, key_id) returns exact plaintext
        assert_eq!(
            store
                .get_local_api_key_secret(DEFAULT_BASE_URL, 101)
                .unwrap()
                .as_deref(),
            Some("sk-plain-key-alpha-1234567890")
        );
        let map = store
            .get_local_api_key_secrets_map(DEFAULT_BASE_URL)
            .unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get(&102).map(String::as_str),
            Some("sk-plain-key-beta-9876543210")
        );

        // Delete single key
        assert!(store
            .delete_local_api_key_secret(DEFAULT_BASE_URL, 101)
            .unwrap());
        assert!(store
            .get_local_api_key_secret(DEFAULT_BASE_URL, 101)
            .unwrap()
            .is_none());

        // Logout erases vault file and master key completely
        store.clear_session_with_commit(|| {}).unwrap();
        assert!(!dir.path().join(KEY_VAULT_FILE).exists());
        assert!(store
            .get_local_api_key_secret(DEFAULT_BASE_URL, 102)
            .unwrap()
            .is_none());
        assert!(mem.entries.lock_recover().is_empty());
    }

    #[test]
    fn legacy_pat_and_web_session_upgrade_gracefully_without_crashing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path.clone(), Some(Box::new(mem.clone())));

        // 1. Persisted v0.1.x web_session becomes cleanly unauthenticated
        std::fs::write(
            &path,
            r#"{"baseUrl":"https://zdai.xyz","quotaPerUnit":500000,"authMode":"web_session"}"#,
        )
        .unwrap();
        mem.write(LEGACY_SECRET_WEB_COOKIE, "new_api_refresh=old")
            .unwrap();
        let snap = store.snapshot();
        assert!(!snap.authenticated);
        assert!(snap.auth_mode.is_none());

        // 2. Persisted v0.1.x non-uak_ access_token becomes legacy_pat with legacyPatDeprecated=true
        std::fs::write(
            &path,
            r#"{"baseUrl":"https://zdai.xyz","quotaPerUnit":500000,"authMode":"access_token"}"#,
        )
        .unwrap();
        mem.write(LEGACY_SECRET_ACCESS_TOKEN, "old-pat-secret-token")
            .unwrap();
        let pat_snap = store.snapshot();
        assert!(pat_snap.authenticated);
        assert_eq!(pat_snap.auth_mode.as_deref(), Some(AUTH_MODE_LEGACY_PAT));
        assert!(pat_snap.legacy_pat_deprecated);
        assert!(!pat_snap.allow_api_key_write);

        // 3. Persisted uak_ token under old access_token slot upgrades smoothly to personal_api_key
        mem.write(LEGACY_SECRET_ACCESS_TOKEN, "uak_upgraded_secret_123456")
            .unwrap();
        let uak_snap = store.snapshot();
        assert!(uak_snap.authenticated);
        assert_eq!(
            uak_snap.auth_mode.as_deref(),
            Some(AUTH_MODE_PERSONAL_API_KEY)
        );
        assert!(!uak_snap.legacy_pat_deprecated);
    }

    #[test]
    fn stored_secrets_debug_never_exposes_credentials() {
        let secrets = StoredSecrets {
            jwt_access_token: Some("jwt-acc-123".into()),
            jwt_refresh_token: Some("jwt-ref-456".into()),
            access_expires_at: Some(1_800_000_000),
            personal_api_key: Some("uak_secret_789".into()),
            legacy_access_token: Some("pat_secret_000".into()),
            quick_api_key: Some("sk-quick-111".into()),
        };
        let dbg = format!("{secrets:?}");
        for secret in [
            "jwt-acc-123",
            "jwt-ref-456",
            "uak_secret_789",
            "pat_secret_000",
            "sk-quick-111",
        ] {
            assert!(!dbg.contains(secret));
        }
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn pre_zhudong_restore_survives_logout_and_mode_switch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));

        let target = PreZhudongRestoreTarget::Provider {
            provider_id: "user-backup-claude-1".into(),
        };
        assert!(store
            .set_pre_zhudong_restore_if_absent("claude", target.clone())
            .unwrap());
        assert!(!store
            .set_pre_zhudong_restore_if_absent(
                "claude",
                PreZhudongRestoreTarget::Provider {
                    provider_id: "other".into()
                }
            )
            .unwrap());
        store.clear_session_with_commit(|| {}).unwrap();
        assert_eq!(store.get_pre_zhudong_restore("claude"), Some(target));
        store.clear_pre_zhudong_restore("claude").unwrap();
        assert!(store.get_pre_zhudong_restore("claude").is_none());
    }

    #[test]
    fn local_vault_prefix_reconciliation_evicts_stale_and_preserves_valid_and_out_of_page_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        let mem = MemorySecrets::default();
        let store = ZhudongStore::with_backend(path, Some(Box::new(mem)));

        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 22073, "sk-oldv3-pc-cached-key-1126")
            .unwrap();
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 22074, "sk-good1-active-key-123456")
            .unwrap();
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 22075, "sk-page2-untouched-999999")
            .unwrap();

        let mut server_prefixes = BTreeMap::new();
        server_prefixes.insert(22073, "sk-newv4".to_string()); // rotated on mobile
        server_prefixes.insert(22074, "sk-good1".to_string()); // still matches
                                                               // 22075 intentionally absent (e.g. another page / search filter)

        let (matched, evicted) = store
            .reconcile_local_api_key_secrets_map(DEFAULT_BASE_URL, &server_prefixes)
            .unwrap();
        assert_eq!(evicted, vec![22073]);
        assert!(!matched.contains_key(&22073));
        assert_eq!(
            matched.get(&22074).map(String::as_str),
            Some("sk-good1-active-key-123456")
        );
        assert_eq!(
            matched.get(&22075).map(String::as_str),
            Some("sk-page2-untouched-999999")
        );

        // Stale entry #22073 must be gone from disk vault
        assert_eq!(
            store
                .get_local_api_key_secret(DEFAULT_BASE_URL, 22073)
                .unwrap(),
            None
        );

        // Single-entry lookup evicts stale entry atomically and returns StaleEvicted -> then Missing
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 22090, "sk-stale-old-key-000001")
            .unwrap();
        assert_eq!(
            store
                .get_local_api_key_secret_for_prefix(DEFAULT_BASE_URL, 22090, "sk-fresh")
                .unwrap(),
            LocalSecretLookup::StaleEvicted
        );
        assert_eq!(
            store
                .get_local_api_key_secret_for_prefix(DEFAULT_BASE_URL, 22090, "sk-fresh")
                .unwrap(),
            LocalSecretLookup::Missing
        );

        // Race-safe purge must NOT remove a freshly saved key that already matches the new prefix
        store
            .save_local_api_key_secret(DEFAULT_BASE_URL, 22091, "sk-fresh-new-key-999999")
            .unwrap();
        let purged = store
            .purge_mismatched_local_api_key_secrets(
                DEFAULT_BASE_URL,
                &[(22091, "sk-fresh".to_string())],
            )
            .unwrap();
        assert!(purged.is_empty());
        assert_eq!(
            store
                .get_local_api_key_secret_for_prefix(DEFAULT_BASE_URL, 22091, "sk-fresh")
                .unwrap(),
            LocalSecretLookup::Matched("sk-fresh-new-key-999999".to_string())
        );
    }
}
