//! 诛冬AI管家（Zhudong）独立后端模块。
//!
//! 零侵入 CC Switch 上游核心与 `cc-switch.db` Schema：
//! - 设备级会话与 OS 凭据管理（`store`）
//! - 诛冬 new-api 站内客户端（`client`）
//! - 安全网页登录接力 / Access Token / 免登 API Key（`auth`）
//! - CC Switch 18 应用配置桥接与官方还原（`bridge`）
//! - 桌面端/CLI 应用重启启动、官方安装包下载与 Windows 快捷方式（`app_launcher`）
//! - 25 个 Tauri IPC 命令（`commands`）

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

pub use types::LOGIN_WINDOW_LABEL;

/// 网页登录态的内存短期 Bearer JWT 缓存（仅驻留进程内存，重启后由持久化刷新 Cookie 自动换取）
#[derive(Default, Clone)]
pub struct WebAccessTokenCache {
    pub session_generation: u64,
    pub access_token: Option<String>,
    pub expires_at: Option<i64>,
    pub session_sid: Option<String>,
    /// 服务端不支持 `/api/user/auth/refresh`（如返回 404/405）时置为 `true`，回退旧版纯 Cookie 鉴权
    pub bearer_refresh_unsupported: bool,
}

impl std::fmt::Debug for WebAccessTokenCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebAccessTokenCache")
            .field("session_generation", &self.session_generation)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .field("has_session_sid", &self.session_sid.is_some())
            .field(
                "bearer_refresh_unsupported",
                &self.bearer_refresh_unsupported,
            )
            .finish()
    }
}

/// 注册到 Tauri 全局状态（`app.manage(...)`）的诛冬状态容器
pub struct ZhudongState {
    pub store: Arc<store::ZhudongStore>,
    /// 网页登录轮询代际号，避免重复打开登录窗时出现多个并发轮询器
    pub login_poll_generation: Arc<AtomicU64>,
    /// 会话代际号：每次登录或登出递增，防止并发请求回写已失效会话的刷新 Cookie
    pub session_generation: Arc<AtomicU64>,
    /// 网页登录态的内存短期 Bearer JWT 缓存
    pub web_token_cache: Arc<Mutex<WebAccessTokenCache>>,
    /// 网页登录态 `/api/user/auth/refresh` 单飞串行锁，防止并发请求同时轮换 Refresh Cookie 触发 409/吊销
    pub web_refresh_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ZhudongState {
    pub fn new(app_config_dir: PathBuf) -> Self {
        Self {
            store: Arc::new(store::ZhudongStore::new(app_config_dir)),
            login_poll_generation: Arc::new(AtomicU64::new(0)),
            session_generation: Arc::new(AtomicU64::new(0)),
            web_token_cache: Arc::new(Mutex::new(WebAccessTokenCache::default())),
            web_refresh_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn bump_session_generation(&self) -> u64 {
        let next = self
            .session_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        self.clear_web_token_cache();
        next
    }

    pub fn current_session_generation(&self) -> u64 {
        self.session_generation.load(Ordering::SeqCst)
    }

    pub fn clear_web_token_cache(&self) {
        let mut guard = self.web_token_cache.lock_recover();
        *guard = WebAccessTokenCache::default();
    }

    pub fn get_web_token_cache(&self, expected_generation: u64) -> Option<WebAccessTokenCache> {
        let guard = self.web_token_cache.lock_recover();
        if guard.session_generation == expected_generation
            && (guard.access_token.is_some() || guard.bearer_refresh_unsupported)
        {
            Some(guard.clone())
        } else {
            None
        }
    }

    pub fn set_web_token_cache(
        &self,
        expected_generation: u64,
        access_token: Option<String>,
        expires_at: Option<i64>,
        session_sid: Option<String>,
        bearer_refresh_unsupported: bool,
    ) {
        let mut guard = self.web_token_cache.lock_recover();
        if self.session_generation.load(Ordering::SeqCst) != expected_generation {
            return;
        }
        *guard = WebAccessTokenCache {
            session_generation: expected_generation,
            access_token: access_token
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            expires_at,
            session_sid: session_sid
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            bearer_refresh_unsupported,
        };
    }
}
