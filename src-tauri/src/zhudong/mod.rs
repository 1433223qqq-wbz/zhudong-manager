//! 诛冬AI管家（Zhudong）独立后端模块。
//!
//! 零侵入 CC Switch 上游核心与 `cc-switch.db` Schema：
//! - 设备级会话与 OS 凭据管理（`store`）
//! - 诛冬 new-api 站内客户端（`client`）
//! - 安全网页登录接力 / Access Token / 免登 API Key（`auth`）
//! - CC Switch 18 应用配置桥接与官方还原（`bridge`）
//! - 桌面端/CLI 应用重启启动、官方安装包下载与 Windows 快捷方式（`app_launcher`）
//! - 21 个 Tauri IPC 命令（`commands`）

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
use std::sync::Arc;

pub use types::LOGIN_WINDOW_LABEL;

/// 注册到 Tauri 全局状态（`app.manage(...)`）的诛冬状态容器
pub struct ZhudongState {
    pub store: Arc<store::ZhudongStore>,
    /// 网页登录轮询代际号，避免重复打开登录窗时出现多个并发轮询器
    pub login_poll_generation: Arc<AtomicU64>,
    /// 会话代际号：每次登录或登出递增，防止并发请求回写已失效会话的刷新 Cookie
    pub session_generation: Arc<AtomicU64>,
}

impl ZhudongState {
    pub fn new(app_config_dir: PathBuf) -> Self {
        Self {
            store: Arc::new(store::ZhudongStore::new(app_config_dir)),
            login_poll_generation: Arc::new(AtomicU64::new(0)),
            session_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn bump_session_generation(&self) -> u64 {
        self.session_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
    }

    pub fn current_session_generation(&self) -> u64 {
        self.session_generation.load(Ordering::SeqCst)
    }
}
