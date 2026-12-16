//! 诛冬AI管家（Zhudong）独立后端模块（适配 Sub2API v2.4.63-zhudong）。
//!
//! 零侵入 CC Switch 上游核心与 `cc-switch.db` Schema：
//! - 设备级会话、OS 凭据管理与本地 AES-256-GCM 明文 API Key 库（`store`）
//! - 诛冬 Sub2API 原生 `/api/v1/*` 与 `/v1/account/*` HTTP 客户端（`client`）
//! - 三轨认证体系：账密 JWT+2FA 单飞刷新 / `uak_` 个人接口密钥 / `sk-` 免登自查询（`auth`）
//! - CC Switch 18 应用配置桥接与官方还原（`bridge`）
//! - 桌面端/CLI 应用重启启动、官方安装包下载与 Windows 快捷方式（`app_launcher`）
//! - Tauri IPC 命令入口（`commands`）

pub mod app_launcher;
pub mod auth;
pub mod bridge;
pub mod client;
pub mod commands;
pub mod node_runtime;
pub mod store;
pub mod types;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::sync_utils::MutexExt;

/// 原生账密登录态的内存短期 Bearer JWT 缓存（与持久化 Refresh Token 协同，减少重复磁盘/钥匙串读取）
#[derive(Default, Clone)]
pub struct JwtTokenCache {
    pub session_generation: u64,
    pub access_token: Option<String>,
    pub expires_at: Option<i64>,
}

impl std::fmt::Debug for JwtTokenCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwtTokenCache")
            .field("session_generation", &self.session_generation)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// 注册到 Tauri 全局状态（`app.manage(...)`）的诛冬状态容器
#[derive(Clone)]
pub struct ZhudongState {
    pub store: Arc<store::ZhudongStore>,
    /// 会话代际号：每次登录或登出递增，防止并发刷新请求回写已失效会话
    pub session_generation: Arc<AtomicU64>,
    /// JWT 内存短期缓存
    pub jwt_token_cache: Arc<Mutex<JwtTokenCache>>,
    /// `POST /api/v1/auth/refresh` 单飞串行锁，防止并发刷新触发重放检测吊销整个会话家族
    pub jwt_refresh_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ZhudongState {
    pub fn new(app_config_dir: PathBuf) -> Self {
        Self {
            store: Arc::new(store::ZhudongStore::new(app_config_dir)),
            session_generation: Arc::new(AtomicU64::new(0)),
            jwt_token_cache: Arc::new(Mutex::new(JwtTokenCache::default())),
            jwt_refresh_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn bump_session_generation(&self) -> u64 {
        let next = self
            .session_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        self.clear_jwt_token_cache();
        next
    }

    pub fn current_session_generation(&self) -> u64 {
        self.session_generation.load(Ordering::SeqCst)
    }

    pub fn clear_jwt_token_cache(&self) {
        let mut guard = self.jwt_token_cache.lock_recover();
        *guard = JwtTokenCache::default();
    }

    pub fn get_jwt_token_cache(&self, expected_generation: u64) -> Option<JwtTokenCache> {
        let guard = self.jwt_token_cache.lock_recover();
        if guard.session_generation == expected_generation && guard.access_token.is_some() {
            Some(guard.clone())
        } else {
            None
        }
    }

    pub fn set_jwt_token_cache(
        &self,
        expected_generation: u64,
        access_token: Option<String>,
        expires_at: Option<i64>,
    ) {
        let mut guard = self.jwt_token_cache.lock_recover();
        if self.session_generation.load(Ordering::SeqCst) != expected_generation {
            return;
        }
        *guard = JwtTokenCache {
            session_generation: expected_generation,
            access_token: access_token
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            expires_at,
        };
    }
}
