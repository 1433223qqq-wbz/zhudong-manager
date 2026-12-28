//! 零前提内置 Node.js / npm 运行时引导器与高速 npm 镜像探测。
//!
//! 当目标机器未安装 Node.js/npm，或系统 Node 版本低于最低要求时，
//! 自动下载经过官方 SHA-256 校验的 Node.js LTS 便携版到
//! `<app_config_dir>/runtimes/node/current`，并把隔离的全局安装目录
//! `<app_config_dir>/runtimes/npm-global` 与内置 Node 目录持久化到用户 PATH，
//! 让所有 npm 型 AI CLI 工具在无前置环境依赖的设备上开箱即用。

use futures::StreamExt;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// 内置免安装 Node.js 固定 LTS 版本号。
pub const MANAGED_NODE_VERSION: &str = "24.23.0";

/// 判定系统已有 Node.js 可用的默认最低主版本号。
pub const MIN_SYSTEM_NODE_MAJOR: u64 = 20;

/// Node.js 分发包下载镜像（国内高速镜像优先，官方源兜底）。
const NODE_MIRROR_BASES: [&str; 3] = [
    "https://npmmirror.com/mirrors/node",
    "https://mirrors.cloud.tencent.com/nodejs-release",
    "https://nodejs.org/dist",
];

const NPM_MIRROR_REGISTRY: &str = "https://registry.npmmirror.com";
const NPM_OFFICIAL_REGISTRY: &str = "https://registry.npmjs.org";

const NODE_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);
const NODE_STREAM_READ_TIMEOUT: Duration = Duration::from_secs(30);
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_NODE_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(target_os = "windows")]
const MAX_EXTRACTED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PROBE_OUTPUT_BYTES: u64 = 256 * 1024;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_EXPANDED_ENV_BYTES: usize = 64 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const REGISTRY_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const REGISTRY_CACHE_TTL: Duration = Duration::from_secs(600);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 解析 Windows `System32` 下的系统可执行文件路径（避免依赖 `PATH` 查找裸命令名）。
#[cfg(target_os = "windows")]
pub(crate) fn system32_exe(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
const SHELL_RC_START_MARKER: &str = "# >>> zhudong-ai-manager runtime >>>";
#[cfg_attr(target_os = "windows", allow(dead_code))]
const SHELL_RC_END_MARKER: &str = "# <<< zhudong-ai-manager runtime <<<";

/// 防止并发安装工具时重复下载/覆盖内置 Node.js 的进程级互斥锁。
static BOOTSTRAP_LOCK: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

/// 高速 npm registry 探测结果的进程级缓存（10 分钟有效期）。
static REGISTRY_CACHE: LazyLock<tokio::sync::Mutex<Option<(Instant, String)>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArchiveSpec {
    filename: &'static str,
    sha256: &'static str,
}

/// 跨平台官方校验表（已交叉核验 nodejs.org、npmmirror.com 与 mirrors.cloud.tencent.com 的 SHASUMS256.txt）。
fn archive_spec_for_target(os: &str, arch: &str) -> Option<ArchiveSpec> {
    match (os, arch) {
        ("windows", "x86_64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-win-x64.zip",
            sha256: "7f8cb5585b380e593928948c25f94dedea987f5f5a8d51fbbf3b2a1511cc8772",
        }),
        ("windows", "aarch64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-win-arm64.zip",
            sha256: "aae1d7736df4a9ba8d29aa4e15690b067f3444d19c1988ffddc9edfa7e9fc348",
        }),
        ("macos", "aarch64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-darwin-arm64.tar.gz",
            sha256: "fceeebf57c1f4f18aa6aa92114e60e3a55fa8a31210fffac52a2886b24a957c6",
        }),
        ("macos", "x86_64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-darwin-x64.tar.gz",
            sha256: "fea7684ed898b204119a840a8283e7062eb61c5a185c1965996d2ebfc36ef666",
        }),
        ("linux", "x86_64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-linux-x64.tar.gz",
            sha256: "87245483164e626bcc267117435d5642609c53df37a26cc51d9545cc9956b49a",
        }),
        ("linux", "aarch64") => Some(ArchiveSpec {
            filename: "node-v24.23.0-linux-arm64.tar.gz",
            sha256: "bf65da170e4379961830989f2ae8e56cc537797ff836568da955ea66a267a7fd",
        }),
        _ => None,
    }
}

fn managed_runtimes_dir() -> PathBuf {
    crate::config::get_app_config_dir().join("runtimes")
}

/// 内置 Node.js 根目录：`<app_config_dir>/runtimes/node/current`。
pub fn managed_node_root() -> PathBuf {
    managed_runtimes_dir().join("node").join("current")
}

/// 内置 Node.js 可执行文件所在目录（Windows 为根目录，Unix 为 `bin` 子目录）。
pub fn managed_node_bin_dir() -> PathBuf {
    if cfg!(target_os = "windows") {
        managed_node_root()
    } else {
        managed_node_root().join("bin")
    }
}

/// 内置 `node` 可执行文件路径。
pub fn managed_node_exe() -> PathBuf {
    managed_node_bin_dir().join(if cfg!(target_os = "windows") {
        "node.exe"
    } else {
        "node"
    })
}

/// 内置 `npm` 可执行文件路径。
pub fn managed_npm_exe() -> PathBuf {
    managed_node_bin_dir().join(if cfg!(target_os = "windows") {
        "npm.cmd"
    } else {
        "npm"
    })
}

/// 内置隔离 npm 全局安装前缀：`<app_config_dir>/runtimes/npm-global`。
pub fn managed_npm_prefix() -> PathBuf {
    managed_runtimes_dir().join("npm-global")
}

/// 内置隔离 npm 全局可执行文件目录（Windows 为前缀目录，Unix 为 `bin` 子目录）。
pub fn managed_npm_global_bin_dir() -> PathBuf {
    if cfg!(target_os = "windows") {
        managed_npm_prefix()
    } else {
        managed_npm_prefix().join("bin")
    }
}

/// 返回磁盘上已存在的内置运行时 bin 目录列表（先新独立目录，再兼容旧 `.cc-switch/runtimes`）。
pub fn existing_managed_bin_dirs() -> Vec<PathBuf> {
    let legacy_runtimes = crate::config::get_legacy_app_config_dir().join("runtimes");
    let legacy_npm_bin = if cfg!(target_os = "windows") {
        legacy_runtimes.join("npm-global")
    } else {
        legacy_runtimes.join("npm-global").join("bin")
    };
    let legacy_node_bin = if cfg!(target_os = "windows") {
        legacy_runtimes.join("node").join("current")
    } else {
        legacy_runtimes.join("node").join("current").join("bin")
    };

    let mut dirs = Vec::new();
    for dir in [
        managed_npm_global_bin_dir(),
        managed_node_bin_dir(),
        legacy_npm_bin,
        legacy_node_bin,
    ] {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let raw = path.to_string_lossy();
        if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(local) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(local);
        }
    }
    path.to_path_buf()
}

/// 判断给定路径是否位于内置隔离 npm 全局前缀目录之下（Windows 忽略大小写）。
pub fn is_under_managed_npm_prefix(path: &Path) -> bool {
    let prefix = strip_windows_verbatim_prefix(&managed_npm_prefix());
    let candidate = strip_windows_verbatim_prefix(path);
    if crate::config::path_is_within(&prefix, &candidate) {
        return true;
    }
    if let (Ok(canon_prefix), Ok(canon_candidate)) = (
        std::fs::canonicalize(&prefix),
        std::fs::canonicalize(&candidate),
    ) {
        let canon_prefix = strip_windows_verbatim_prefix(&canon_prefix);
        let canon_candidate = strip_windows_verbatim_prefix(&canon_candidate);
        return crate::config::path_is_within(&canon_prefix, &canon_candidate);
    }
    false
}

/// 当可执行文件位于内置隔离 npm 全局前缀之下且内置 Node bin 目录存在时，
/// 将内置 Node bin 目录前置到 `base_path` 首位（避免被系统旧版 Node 截胡）；
/// 否则原样返回 `base_path`。
#[cfg(any(target_os = "windows", test))]
pub fn path_env_for_tool_binary(tool_path: &Path, base_path: &str) -> String {
    if !is_under_managed_npm_prefix(tool_path) {
        return base_path.to_string();
    }
    let node_bin = managed_node_bin_dir();
    if !node_bin.is_dir() {
        return base_path.to_string();
    }
    let sep = if cfg!(target_os = "windows") {
        ';'
    } else {
        ':'
    };
    let node_bin_str = node_bin.to_string_lossy();
    if base_path.is_empty() {
        node_bin_str.into_owned()
    } else {
        format!("{node_bin_str}{sep}{base_path}")
    }
}

/// `path_env_for_tool_binary` 的 `OsStr` 版本，保留 Unix PATH 中可能存在的非 UTF-8 字节。
#[cfg(any(not(target_os = "windows"), test))]
pub fn path_os_for_tool_binary(
    tool_path: &Path,
    base_path: &std::ffi::OsStr,
) -> std::ffi::OsString {
    if !is_under_managed_npm_prefix(tool_path) {
        return base_path.to_os_string();
    }
    let node_bin = managed_node_bin_dir();
    if !node_bin.is_dir() {
        return base_path.to_os_string();
    }
    let mut out = node_bin.into_os_string();
    if !base_path.is_empty() {
        out.push(if cfg!(target_os = "windows") {
            ";"
        } else {
            ":"
        });
        out.push(base_path);
    }
    out
}

fn managed_builtin_npmrc_path() -> PathBuf {
    if cfg!(target_os = "windows") {
        managed_node_root()
            .join("node_modules")
            .join("npm")
            .join("npmrc")
    } else {
        managed_node_root()
            .join("lib")
            .join("node_modules")
            .join("npm")
            .join("npmrc")
    }
}

fn format_npmrc_prefix_line(prefix: &Path) -> String {
    let raw = prefix.to_string_lossy();
    if raw.contains([';', '#', '"']) || raw != raw.trim() {
        let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"");
        format!("prefix=\"{escaped}\"\n")
    } else {
        format!("prefix={raw}\n")
    }
}

fn write_managed_builtin_npmrc() -> Result<(), String> {
    let npmrc_path = managed_builtin_npmrc_path();
    let Some(npm_dir) = npmrc_path.parent() else {
        return Ok(());
    };
    if !npm_dir.is_dir() {
        return Ok(());
    }
    let content = format_npmrc_prefix_line(&managed_npm_prefix());
    if std::fs::read_to_string(&npmrc_path)
        .ok()
        .is_some_and(|existing| existing == content)
    {
        return Ok(());
    }
    std::fs::write(&npmrc_path, content)
        .map_err(|e| format!("写入内置 npm 配置文件 {} 失败: {e}", npmrc_path.display()))
}

/// 工具安装/升级子进程所需的运行时环境覆盖项。
#[derive(Debug, Clone, Default)]
pub struct LifecycleRuntimeEnv {
    /// Prepended to subprocess PATH when managed Node.js is actively selected (missing/outdated system Node).
    pub prepend_path_dirs: Vec<PathBuf>,
    /// Set as `npm_config_prefix` when managed Node.js is actively selected so global installs land in managed prefix.
    pub npm_prefix: Option<PathBuf>,
    /// Set as `npm_config_registry` when resolved fast mirror is preferred and user has no custom registry.
    pub npm_registry: Option<String>,
}

/// 确保内置 Node.js 至少满足 `(min_major, min_minor)`（不足或缺失时自动下载/升级）。
pub async fn ensure_managed_node_min_version<F>(
    min_major: u64,
    min_minor: u64,
    progress: F,
) -> Result<(), String>
where
    F: Fn(&str) + Send + Sync,
{
    let (req_major, req_minor) = (min_major, min_minor).max((MIN_SYSTEM_NODE_MAJOR, 0));
    let _guard = BOOTSTRAP_LOCK.lock().await;
    let already_ready =
        tokio::task::spawn_blocking(move || is_managed_runtime_ready_for(req_major, req_minor))
            .await
            .unwrap_or(false);

    if already_ready {
        progress(&format!(
            "内置 Node.js v{MANAGED_NODE_VERSION} LTS 已就绪 (100%)"
        ));
    } else {
        install_managed_node(req_major, req_minor, &progress).await?;
    }

    ensure_managed_npm_dirs_and_npmrc().await
}

async fn ensure_managed_npm_dirs_and_npmrc() -> Result<(), String> {
    let prefix = managed_npm_prefix();
    let bin_dir = managed_npm_global_bin_dir();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&prefix).map_err(|e| format!("创建内置 npm 全局目录失败: {e}"))?;
        std::fs::create_dir_all(&bin_dir).map_err(|e| format!("创建内置 npm bin 目录失败: {e}"))?;
        if let Err(err) = write_managed_builtin_npmrc() {
            log::warn!("[node_runtime] 写入内置 npmrc 失败（已忽略）: {err}");
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("初始化内置 npm 目录任务失败: {e}"))?
}

/// 为工具安装 / 升级准备满足 `(min_major, min_minor)` 要求的 Node.js/npm 运行时环境与高速 npm registry。
///
/// - 当 `needs_npm` 为 `false` 时立即返回空环境。
/// - 系统已存在 Node `>= (min_major, min_minor)` 且 `npm` 可用（且未强制使用内置运行时）时，仅探测高速 npm 源，不下载 Node。
/// - 否则在进程级互斥锁保护下自动复用或下载/校验/解压内置 Node.js v24 LTS，并持久化到用户 PATH。
pub async fn prepare_tool_runtime_env_for_min_version<F>(
    needs_npm: bool,
    force_managed_node: bool,
    min_major: u64,
    min_minor: u64,
    progress: F,
) -> Result<LifecycleRuntimeEnv, String>
where
    F: Fn(&str) + Send + Sync,
{
    if !needs_npm {
        return Ok(LifecycleRuntimeEnv::default());
    }

    let (req_major, req_minor) = (min_major, min_minor).max((MIN_SYSTEM_NODE_MAJOR, 0));

    if !force_managed_node {
        let (system_node_ok, system_npm_ok) = tokio::task::spawn_blocking(move || {
            detect_system_node_and_npm_for_min_version(req_major, req_minor)
        })
        .await
        .unwrap_or((false, false));
        if system_node_ok && system_npm_ok {
            let npm_registry = resolve_fast_npm_registry().await;
            return Ok(LifecycleRuntimeEnv {
                prepend_path_dirs: Vec::new(),
                npm_prefix: None,
                npm_registry,
            });
        }
    }

    {
        let _guard = BOOTSTRAP_LOCK.lock().await;
        let already_ready =
            tokio::task::spawn_blocking(move || is_managed_runtime_ready_for(req_major, req_minor))
                .await
                .unwrap_or(false);

        if already_ready {
            progress(&format!(
                "内置 Node.js v{MANAGED_NODE_VERSION} LTS 已就绪 (100%)"
            ));
        } else {
            install_managed_node(req_major, req_minor, &progress).await?;
        }

        ensure_managed_npm_dirs_and_npmrc().await?;
    }

    let npm_registry = resolve_fast_npm_registry().await;
    Ok(LifecycleRuntimeEnv {
        prepend_path_dirs: vec![managed_npm_global_bin_dir(), managed_node_bin_dir()],
        npm_prefix: Some(managed_npm_prefix()),
        npm_registry,
    })
}

async fn install_managed_node<F>(min_major: u64, min_minor: u64, progress: &F) -> Result<(), String>
where
    F: Fn(&str) + Send + Sync,
{
    let spec =
        archive_spec_for_target(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
            format!(
                "当前平台 ({}/{}) 暂不支持自动准备内置 Node.js，请先手动安装 Node.js v{min_major}.{min_minor}+",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;

    progress(&format!(
        "未检测到满足要求的 Node.js/npm，正在自动准备内置免安装运行环境 (Node.js v{MANAGED_NODE_VERSION} LTS)..."
    ));

    let runtimes_dir = managed_runtimes_dir();
    let runtimes_dir_for_create = runtimes_dir.clone();
    tokio::task::spawn_blocking(move || std::fs::create_dir_all(&runtimes_dir_for_create))
        .await
        .map_err(|e| format!("创建运行时目录任务失败: {e}"))?
        .map_err(|e| format!("创建运行时目录失败: {e}"))?;

    progress("正在检测最快内置 Node.js 下载镜像 (2%)...");
    let archive_path = download_verified_node_archive(&runtimes_dir, spec, progress).await?;

    progress(&format!(
        "正在校验并解压内置 Node.js v{MANAGED_NODE_VERSION} LTS (92%)..."
    ));
    let extract_result = tokio::task::spawn_blocking(move || {
        let res = extract_and_install_managed_node(&archive_path);
        let _ = std::fs::remove_file(&archive_path);
        res
    })
    .await
    .map_err(|e| format!("解压内置 Node.js 任务失败: {e}"))?;
    extract_result?;

    let verified =
        tokio::task::spawn_blocking(move || is_managed_runtime_ready_for(min_major, min_minor))
            .await
            .unwrap_or(false);
    if !verified {
        return Err(
            "内置 Node.js 解压完成但无法正常执行，请检查磁盘空间或安全软件拦截".to_string(),
        );
    }

    progress("正在将内置运行环境写入用户 PATH（便于系统终端直接使用）...");
    let dirs_to_persist = vec![managed_npm_global_bin_dir(), managed_node_bin_dir()];
    match tokio::task::spawn_blocking(move || persist_dirs_to_user_path(&dirs_to_persist)).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            log::warn!("[node_runtime] 写入用户 PATH 失败（已忽略，不影响工具安装）: {err}");
        }
        Err(err) => {
            log::warn!("[node_runtime] 写入用户 PATH 任务异常（已忽略）: {err}");
        }
    }

    progress(&format!(
        "内置 Node.js v{MANAGED_NODE_VERSION} LTS 已就绪 (100%)"
    ));
    Ok(())
}

async fn download_verified_node_archive<F>(
    runtimes_dir: &Path,
    spec: ArchiveSpec,
    progress: &F,
) -> Result<PathBuf, String>
where
    F: Fn(&str) + Send + Sync,
{
    let client = crate::proxy::http_client::https_only()?;
    let mut last_error = String::new();

    for base in NODE_MIRROR_BASES {
        let url = format!("{base}/v{MANAGED_NODE_VERSION}/{}", spec.filename);
        let temp_path = runtimes_dir.join(format!(
            ".download-{}-{}.tmp",
            uuid::Uuid::new_v4(),
            spec.filename
        ));

        match download_single_mirror(&client, &url, &temp_path, spec.sha256, progress).await {
            Ok(()) => return Ok(temp_path),
            Err(err) => {
                let _ = std::fs::remove_file(&temp_path);
                log::warn!("[node_runtime] 从镜像 {url} 下载内置 Node.js 失败: {err}");
                last_error = err;
            }
        }
    }

    Err(format!(
        "自动下载内置 Node.js v{MANAGED_NODE_VERSION} 失败（已尝试全部镜像源）: {last_error}"
    ))
}

async fn download_single_mirror<F>(
    client: &reqwest::Client,
    url: &str,
    dest_path: &Path,
    expected_sha256: &str,
    progress: &F,
) -> Result<(), String>
where
    F: Fn(&str) + Send + Sync,
{
    if !url.starts_with("https://") {
        return Err(format!("拒绝从非 HTTPS 地址下载内置 Node.js: {url}"));
    }

    let response = client
        .get(url)
        .timeout(NODE_DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("HTTP 状态异常: {e}"))?;

    if response.url().scheme() != "https" {
        return Err(format!(
            "下载链接被重定向到非 HTTPS 协议: {}",
            response.url().scheme()
        ));
    }

    let total_bytes = response.content_length();
    if let Some(total) = total_bytes.filter(|&total| total > MAX_NODE_ARCHIVE_BYTES) {
        return Err(format!(
            "Node.js 安装包体积异常（{total} 字节，超过上限 {MAX_NODE_ARCHIVE_BYTES} 字节）"
        ));
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(16);
    let dest_owned = dest_path.to_path_buf();
    let writer_task = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let file =
            std::fs::File::create(&dest_owned).map_err(|e| format!("创建临时文件失败: {e}"))?;
        let mut writer = std::io::BufWriter::new(file);
        let mut hasher = Sha256::new();
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| format!("写入临时文件失败: {e}"))?;
            hasher.update(&chunk);
        }
        writer
            .flush()
            .map_err(|e| format!("刷新临时文件缓冲区失败: {e}"))?;
        drop(writer);

        const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digest = hasher.finalize();
        let mut actual_sha256 = String::with_capacity(digest.len() * 2);
        for byte in digest {
            actual_sha256.push(HEX_DIGITS[(byte >> 4) as usize] as char);
            actual_sha256.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
        }
        Ok(actual_sha256)
    });

    let mut downloaded: u64 = 0;
    let mut last_pct: Option<u64> = None;
    let started = Instant::now();
    let mut last_emit = started;
    let mut stream_err: Option<String> = None;

    let mut stream = response.bytes_stream();
    loop {
        let chunk = match tokio::time::timeout(NODE_STREAM_READ_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(e))) => {
                stream_err = Some(format!("读取下载流失败: {e}"));
                break;
            }
            Ok(None) => break,
            Err(_) => {
                stream_err = Some(format!(
                    "下载流超时（超过 {} 秒无数据返回）",
                    NODE_STREAM_READ_TIMEOUT.as_secs()
                ));
                break;
            }
        };
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_NODE_ARCHIVE_BYTES {
            stream_err = Some(format!(
                "Node.js 安装包下载超过体积上限（{MAX_NODE_ARCHIVE_BYTES} 字节），已中止"
            ));
            break;
        }
        if tx.send(chunk).await.is_err() {
            break;
        }

        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
        let speed = dl_mb / started.elapsed().as_secs_f64().max(0.1);
        if let Some(total) = total_bytes.filter(|&total| total > 0) {
            let pct = downloaded
                .saturating_mul(100)
                .min(total.saturating_mul(100))
                / total;
            let pct_jumped = last_pct.is_none_or(|prev| pct >= prev.saturating_add(2));
            let interval_due = last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL;
            if pct_jumped || interval_due {
                let total_mb = total as f64 / (1024.0 * 1024.0);
                progress(&format!(
                    "正在下载内置 Node.js v{MANAGED_NODE_VERSION} LTS: {dl_mb:.1} / {total_mb:.1} MB ({pct}%, {speed:.1} MB/s)"
                ));
                last_pct = Some(pct);
                last_emit = Instant::now();
            }
        } else if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL || last_pct.is_none() {
            progress(&format!(
                "正在下载内置 Node.js v{MANAGED_NODE_VERSION} LTS: {dl_mb:.1} MB ({speed:.1} MB/s)"
            ));
            last_pct = Some(0);
            last_emit = Instant::now();
        }
    }

    // 务必先关闭通道并等待写盘线程退出，确保临时文件句柄已释放后再由调用方清理。
    drop(tx);
    let write_res = writer_task
        .await
        .map_err(|e| format!("写入临时文件任务异常: {e}"))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    let actual_sha256 = write_res?;

    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "SHA-256 校验不匹配（期望 {expected_sha256}，实际 {actual_sha256}）"
        ));
    }

    Ok(())
}

fn extract_and_install_managed_node(archive_path: &Path) -> Result<(), String> {
    let node_root = managed_node_root();
    let node_parent = node_root
        .parent()
        .ok_or_else(|| "无法解析内置 Node.js 父目录".to_string())?;
    std::fs::create_dir_all(node_parent).map_err(|e| format!("创建内置 Node.js 目录失败: {e}"))?;

    let staging_dir = node_parent.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging_dir).map_err(|e| format!("创建解压临时目录失败: {e}"))?;

    let install_result = (|| -> Result<(), String> {
        extract_archive(archive_path, &staging_dir)?;

        let mut top_dirs = Vec::new();
        for entry in
            std::fs::read_dir(&staging_dir).map_err(|e| format!("读取解压目录失败: {e}"))?
        {
            let entry = entry.map_err(|e| format!("遍历解压目录失败: {e}"))?;
            let path = entry.path();
            if path.is_dir() {
                top_dirs.push(path);
            }
        }
        let extracted_root = top_dirs
            .iter()
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("node-v"))
            })
            .cloned()
            .or_else(|| (top_dirs.len() == 1).then(|| top_dirs[0].clone()))
            .ok_or_else(|| "解压后的 Node.js 目录结构异常".to_string())?;

        let backup_dir = if node_root.exists() {
            let backup = node_parent.join(format!(".backup-{}", uuid::Uuid::new_v4()));
            std::fs::rename(&node_root, &backup)
                .map_err(|e| format!("备份旧版内置 Node.js 目录失败: {e}"))?;
            Some(backup)
        } else {
            None
        };

        if let Err(err) = std::fs::rename(&extracted_root, &node_root) {
            if let Some(backup) = backup_dir {
                let _ = std::fs::rename(&backup, &node_root);
            }
            return Err(format!("写入内置 Node.js 目录失败: {err}"));
        }

        if let Some(backup) = backup_dir {
            let _ = std::fs::remove_dir_all(&backup);
        }

        std::fs::create_dir_all(managed_npm_prefix())
            .map_err(|e| format!("创建内置 npm 前缀目录失败: {e}"))?;
        std::fs::create_dir_all(managed_npm_global_bin_dir())
            .map_err(|e| format!("创建内置 npm bin 目录失败: {e}"))?;
        write_managed_builtin_npmrc()?;

        Ok(())
    })();

    let _ = std::fs::remove_dir_all(&staging_dir);
    install_result
}

#[cfg(target_os = "windows")]
fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    use std::io::Read;

    let file =
        std::fs::File::open(archive_path).map_err(|e| format!("打开 Node.js 压缩包失败: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("解析 Node.js ZIP 压缩包失败: {e}"))?;
    let mut total_extracted: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("读取压缩包条目失败: {e}"))?;
        if entry.is_symlink() {
            return Err("压缩包包含符号链接条目，已拒绝解压".to_string());
        }
        let Some(rel_path) = entry.enclosed_name() else {
            return Err("压缩包包含非法路径，已拒绝解压".to_string());
        };
        let out_path = dest_dir.join(rel_path);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| format!("创建解压子目录失败: {e}"))?;
        } else {
            let remaining = MAX_EXTRACTED_BYTES.saturating_sub(total_extracted);
            if entry.size() > remaining {
                return Err(format!(
                    "压缩包解压后体积超过上限（{MAX_EXTRACTED_BYTES} 字节），已拒绝解压"
                ));
            }
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("创建解压父目录失败: {e}"))?;
            }
            let mut out_file =
                std::fs::File::create(&out_path).map_err(|e| format!("创建解压文件失败: {e}"))?;
            let mut limited = entry.take(remaining.saturating_add(1));
            let copied = std::io::copy(&mut limited, &mut out_file)
                .map_err(|e| format!("写入解压文件失败: {e}"))?;
            if copied > remaining {
                return Err(format!(
                    "压缩包解压后体积超过上限（{MAX_EXTRACTED_BYTES} 字节），已拒绝解压"
                ));
            }
            total_extracted = total_extracted.saturating_add(copied);
        }
    }

    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let tar_bin = if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "tar"
    };
    let output = Command::new(tar_bin)
        .arg("--no-same-owner")
        .arg("-xzf")
        .arg(archive_path)
        .arg("-C")
        .arg(dest_dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("调用 tar 解压失败: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("tar 解压 Node.js 失败: {}", stderr.trim()));
    }
    Ok(())
}

fn is_managed_runtime_ready_for(min_major: u64, min_minor: u64) -> bool {
    let node_exe = managed_node_exe();
    let npm_exe = managed_npm_exe();
    if !node_exe.is_file() || !npm_exe.is_file() {
        return false;
    }
    let required = (min_major, min_minor).max((MIN_SYSTEM_NODE_MAJOR, 0));
    probe_node_version_at(&node_exe).is_some_and(|version| version >= required)
}

/// 从 `node -v` 输出（如 `v24.23.0\n`）解析 `(major, minor)`。
pub(crate) fn parse_node_major_minor(version_output: &str) -> Option<(u64, u64)> {
    let trimmed = version_output.trim();
    let rest = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (major_str, after_major) = rest.split_once('.')?;
    if major_str.is_empty() || !major_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let minor_str = after_major
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .filter(|s| !s.is_empty())?;
    Some((
        major_str.parse::<u64>().ok()?,
        minor_str.parse::<u64>().ok()?,
    ))
}

/// 从 `node -v` 输出（如 `v24.23.0\n`）解析主版本号。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parse_node_major(version_output: &str) -> Option<u64> {
    parse_node_major_minor(version_output).map(|(major, _)| major)
}

fn probe_node_version_at(node_exe: &Path) -> Option<(u64, u64)> {
    let mut cmd = Command::new(node_exe);
    cmd.arg("-v");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = run_command_with_timeout(cmd, PROBE_TIMEOUT)?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_node_major_minor(&stdout)
}

fn detect_system_node_and_npm_for_min_version(min_major: u64, min_minor: u64) -> (bool, bool) {
    let required = (min_major, min_minor).max((MIN_SYSTEM_NODE_MAJOR, 0));
    #[cfg(target_os = "windows")]
    {
        detect_system_node_and_npm_windows(required)
    }
    #[cfg(not(target_os = "windows"))]
    {
        detect_system_node_and_npm_unix(required)
    }
}

fn is_managed_runtime_dir(dir: &Path) -> bool {
    let candidate = strip_windows_verbatim_prefix(dir);
    for managed in [managed_node_bin_dir(), managed_npm_global_bin_dir()] {
        let managed = strip_windows_verbatim_prefix(&managed);
        if crate::config::path_is_within(&managed, &candidate)
            && crate::config::path_is_within(&candidate, &managed)
        {
            return true;
        }
        if let (Ok(canon_managed), Ok(canon_candidate)) = (
            std::fs::canonicalize(&managed),
            std::fs::canonicalize(&candidate),
        ) {
            let canon_managed = strip_windows_verbatim_prefix(&canon_managed);
            let canon_candidate = strip_windows_verbatim_prefix(&canon_candidate);
            if crate::config::path_is_within(&canon_managed, &canon_candidate)
                && crate::config::path_is_within(&canon_candidate, &canon_managed)
            {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn detect_system_node_and_npm_windows(min_version: (u64, u64)) -> (bool, bool) {
    use std::os::windows::process::CommandExt;

    let dirs = collect_external_system_path_dirs_windows();
    let effective_path = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(";");

    let node_exe = dirs
        .iter()
        .map(|dir| dir.join("node.exe"))
        .find(|candidate| candidate.is_file());
    let Some(node_exe) = node_exe else {
        return (false, false);
    };
    let node_ok = probe_node_version_at(&node_exe).is_some_and(|ver| ver >= min_version);
    if !node_ok {
        return (false, false);
    }

    let npm_exe = dirs.iter().find_map(|dir| {
        ["npm.cmd", "npm.exe"]
            .into_iter()
            .map(|name| dir.join(name))
            .find(|candidate| candidate.is_file())
    });
    let Some(npm_exe) = npm_exe else {
        return (true, false);
    };

    let npm_path = if let Some(parent) = node_exe.parent() {
        format!("{};{}", parent.display(), effective_path)
    } else {
        effective_path
    };
    let is_cmd = npm_exe
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let cmd = if is_cmd {
        let mut c = Command::new(system32_exe("cmd.exe"));
        c.args(["/D", "/V:OFF", "/S", "/C"])
            .raw_arg("\"\"%ZHUDONG_PROBE_NPM%\" --version\"")
            .env("ZHUDONG_PROBE_NPM", &npm_exe)
            .env("PATH", &npm_path)
            .creation_flags(CREATE_NO_WINDOW);
        c
    } else {
        let mut c = Command::new(&npm_exe);
        c.arg("--version")
            .env("PATH", &npm_path)
            .creation_flags(CREATE_NO_WINDOW);
        c
    };
    let npm_ok =
        run_command_with_timeout(cmd, PROBE_TIMEOUT).is_some_and(|output| output.status.success());
    (true, npm_ok)
}

#[cfg(target_os = "windows")]
fn collect_external_system_path_dirs_windows() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let user_key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Environment")
        .ok();
    let machine_key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
        .ok();

    let expand = |raw: &str| -> String {
        expand_windows_env_vars(raw, user_key.as_ref(), machine_key.as_ref())
    };

    let process = std::env::var_os("PATH")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let user = user_key
        .as_ref()
        .and_then(|k| k.get_value::<String, _>("Path").ok())
        .map(|raw| expand(&raw))
        .unwrap_or_default();
    let machine = machine_key
        .as_ref()
        .and_then(|k| k.get_value::<String, _>("Path").ok())
        .map(|raw| expand(&raw))
        .unwrap_or_default();

    let mut fnm_parts = Vec::new();
    if let Some(fnm_dir) = std::env::var_os("FNM_DIR").filter(|v| !v.is_empty()) {
        fnm_parts.push(PathBuf::from(fnm_dir).join("aliases").join("default"));
    }
    let home = crate::config::get_home_dir();
    if !home.as_os_str().is_empty() {
        fnm_parts.push(home.join(".fnm").join("aliases").join("default"));
    }
    if let Some(data_dir) = dirs::data_dir() {
        fnm_parts.push(data_dir.join("fnm").join("aliases").join("default"));
    }
    let fnm = fnm_parts
        .into_iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| dir.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(";");

    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::new();
    for part in [&process, &user, &machine, &fnm] {
        for seg in part.split(';') {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                continue;
            }
            let normalized = normalize_windows_path_entry(trimmed);
            if normalized.ends_with(r"\microsoft\windowsapps") || !seen.insert(normalized) {
                continue;
            }
            let dir = PathBuf::from(trimmed);
            if is_managed_runtime_dir(&dir) {
                continue;
            }
            dirs.push(dir);
        }
    }
    dirs
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum WindowsEnvLookup {
    Literal(String),
    Expand(String),
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn expand_windows_env_vars_with<F>(raw: &str, lookup: &F) -> String
where
    F: Fn(&str) -> Option<WindowsEnvLookup>,
{
    fn push_capped(out: &mut String, text: &str) -> bool {
        let remaining = MAX_EXPANDED_ENV_BYTES.saturating_sub(out.len());
        if remaining == 0 {
            return false;
        }
        if text.len() <= remaining {
            out.push_str(text);
            true
        } else {
            let mut end = remaining;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&text[..end]);
            false
        }
    }

    fn expand_inner<F>(
        raw: &str,
        lookup: &F,
        depth: usize,
        expanding: &mut Vec<String>,
        out: &mut String,
    ) where
        F: Fn(&str) -> Option<WindowsEnvLookup>,
    {
        if out.len() >= MAX_EXPANDED_ENV_BYTES {
            return;
        }
        if depth >= 16 {
            let _ = push_capped(out, raw);
            return;
        }
        let mut rest = raw;
        while let Some(open) = rest.find('%') {
            if !push_capped(out, &rest[..open]) {
                return;
            }
            let after = &rest[open + 1..];
            let Some(close) = after.find('%') else {
                let _ = push_capped(out, "%");
                let _ = push_capped(out, after);
                return;
            };
            let name = &after[..close];
            let is_ident =
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let upper = name.to_ascii_uppercase();
            let already_expanding = is_ident && expanding.contains(&upper);
            let resolved = if is_ident && !already_expanding {
                lookup(name)
            } else {
                None
            };
            match resolved {
                Some(WindowsEnvLookup::Literal(val)) => {
                    if !push_capped(out, &val) {
                        return;
                    }
                }
                Some(WindowsEnvLookup::Expand(val)) => {
                    expanding.push(upper);
                    expand_inner(&val, lookup, depth + 1, expanding, out);
                    expanding.pop();
                    if out.len() >= MAX_EXPANDED_ENV_BYTES {
                        return;
                    }
                }
                None => {
                    if !push_capped(out, "%") || !push_capped(out, name) || !push_capped(out, "%") {
                        return;
                    }
                }
            }
            rest = &after[close + 1..];
        }
        let _ = push_capped(out, rest);
    }

    let mut out = String::with_capacity(raw.len().min(MAX_EXPANDED_ENV_BYTES));
    let mut expanding = Vec::new();
    expand_inner(raw, lookup, 0, &mut expanding, &mut out);
    out
}

#[cfg(target_os = "windows")]
fn expand_windows_env_vars(
    raw: &str,
    user_key: Option<&winreg::RegKey>,
    machine_key: Option<&winreg::RegKey>,
) -> String {
    expand_windows_env_vars_with(raw, &|name| {
        if let Ok(val) = std::env::var(name) {
            return Some(WindowsEnvLookup::Literal(val));
        }
        user_key
            .and_then(|k| k.get_value::<String, _>(name).ok())
            .or_else(|| machine_key.and_then(|k| k.get_value::<String, _>(name).ok()))
            .map(WindowsEnvLookup::Expand)
    })
}

#[cfg(not(target_os = "windows"))]
fn detect_system_node_and_npm_unix(min_version: (u64, u64)) -> (bool, bool) {
    use std::os::unix::fs::PermissionsExt;

    let is_exec = |path: &Path| -> bool {
        path.metadata()
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    };

    let dirs = collect_external_system_path_dirs_unix();
    let effective_path = std::env::join_paths(&dirs).unwrap_or_default();

    let node_exe = dirs
        .iter()
        .map(|dir| dir.join("node"))
        .find(|candidate| is_exec(candidate));
    let Some(node_exe) = node_exe else {
        return (false, false);
    };
    let node_ok = probe_node_version_at(&node_exe).is_some_and(|ver| ver >= min_version);
    if !node_ok {
        return (false, false);
    }

    let npm_exe = dirs
        .iter()
        .map(|dir| dir.join("npm"))
        .find(|candidate| is_exec(candidate));
    let Some(npm_exe) = npm_exe else {
        return (true, false);
    };

    let mut npm_path = std::ffi::OsString::new();
    if let Some(parent) = node_exe.parent() {
        npm_path.push(parent.as_os_str());
        if !effective_path.is_empty() {
            npm_path.push(":");
        }
    }
    npm_path.push(&effective_path);

    let mut cmd = Command::new(&npm_exe);
    cmd.arg("--version").env("PATH", &npm_path);
    let npm_ok =
        run_command_with_timeout(cmd, PROBE_TIMEOUT).is_some_and(|output| output.status.success());
    (true, npm_ok)
}

#[cfg(not(target_os = "windows"))]
fn collect_external_system_path_dirs_unix() -> Vec<PathBuf> {
    let login_path = query_login_shell_path_unix();
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::new();

    let mut push_dir = |dir: PathBuf| {
        if dir.as_os_str().is_empty() || is_managed_runtime_dir(&dir) || !seen.insert(dir.clone()) {
            return;
        }
        dirs.push(dir);
    };

    if let Some(login) = login_path {
        for dir in std::env::split_paths(&login) {
            push_dir(dir);
        }
    }
    for dir in std::env::split_paths(&inherited) {
        push_dir(dir);
    }
    for fallback in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        push_dir(PathBuf::from(fallback));
    }
    dirs
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn login_shell_path_query_script(shell_name: &str, marker: &str) -> String {
    if shell_name == "fish" {
        format!("printf '\\n{marker}\\n%s\\n' (string join : -- $PATH)")
    } else {
        format!("printf '\\n{marker}\\n%s\\n' \"$PATH\"")
    }
}

#[cfg(not(target_os = "windows"))]
fn query_login_shell_path_unix() -> Option<String> {
    const MARKER: &str = "__ZHUDONG_LOGIN_PATH__";
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| {
            matches!(
                s.rsplit('/').next().unwrap_or(s),
                "sh" | "bash" | "zsh" | "fish" | "dash"
            )
        })
        .unwrap_or_else(|| "sh".to_string());
    let shell_name = shell.rsplit('/').next().unwrap_or(&shell);
    let flag = match shell_name {
        "dash" | "sh" => "-c",
        "fish" => "-lc",
        _ => "-lic",
    };
    let mut cmd = Command::new(&shell);
    cmd.arg(flag)
        .arg(login_shell_path_query_script(shell_name, MARKER));
    let output = run_command_with_timeout(cmd, PROBE_TIMEOUT)?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    let marker_idx = lines.iter().rposition(|line| line.trim() == MARKER)?;
    lines
        .get(marker_idx + 1)
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
}

fn run_command_with_timeout(mut cmd: Command, timeout: Duration) -> Option<Output> {
    use std::io::Read;

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe; detaches child from controlling TTY so
        // interactive login shells cannot stall on SIGTTIN and can be killed by group.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = stdout_pipe.map(|pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_PROBE_OUTPUT_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = stderr_pipe.map(|pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_PROBE_OUTPUT_BYTES).read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let Some(remaining) = deadline
                    .checked_duration_since(Instant::now())
                    .filter(|r| !r.is_zero())
                else {
                    terminate_probe_child(&mut child);
                    drop(stdout_handle);
                    drop(stderr_handle);
                    return None;
                };
                std::thread::sleep(remaining.min(Duration::from_millis(50)));
            }
            Err(_) => {
                terminate_probe_child(&mut child);
                drop(stdout_handle);
                drop(stderr_handle);
                return None;
            }
        }
    };

    let drain_deadline = Instant::now() + PIPE_DRAIN_TIMEOUT;
    while stdout_handle
        .as_ref()
        .is_some_and(|handle| !handle.is_finished())
        || stderr_handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    {
        let Some(remaining) = drain_deadline
            .checked_duration_since(Instant::now())
            .filter(|r| !r.is_zero())
        else {
            break;
        };
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }

    let stdout = match stdout_handle {
        Some(handle) if handle.is_finished() => handle.join().ok().unwrap_or_default(),
        other => {
            drop(other);
            Vec::new()
        }
    };
    let stderr = match stderr_handle {
        Some(handle) if handle.is_finished() => handle.join().ok().unwrap_or_default(),
        other => {
            drop(other);
            Vec::new()
        }
    };
    Some(Output {
        status,
        stdout,
        stderr,
    })
}

fn terminate_probe_child(child: &mut std::process::Child) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new(system32_exe("taskkill.exe"))
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let group = -(child.id() as libc::pid_t);
        // SAFETY: child runs in its own session/process group via setsid().
        unsafe {
            let _ = libc::kill(group, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn persist_dirs_to_user_path(dirs: &[PathBuf]) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        persist_dirs_to_user_path_windows(dirs)
    }
    #[cfg(not(target_os = "windows"))]
    {
        persist_dirs_to_user_path_unix(dirs)
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn normalize_windows_path_entry(entry: &str) -> String {
    let mut normalized = entry.trim().replace('/', "\\");
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_ascii_lowercase()
}

/// 幂等合并 Windows 用户 `Path`（大小写不敏感、忽略末尾重复反斜杠）。
/// 返回 `(合并后的 Path, 是否发生变更)`。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn merge_windows_user_path(existing: &str, dirs: &[&str]) -> (String, bool) {
    let mut seen = std::collections::HashSet::new();
    let mut entries: Vec<String> = Vec::new();

    for seg in existing.split(';') {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = normalize_windows_path_entry(trimmed);
        if seen.insert(key) {
            entries.push(trimmed.to_string());
        }
    }

    let mut changed = false;
    for dir in dirs {
        let mut cleaned = dir.trim().to_string();
        while cleaned.len() > 3 && cleaned.ends_with('\\') {
            cleaned.pop();
        }
        if cleaned.is_empty() {
            continue;
        }
        let key = normalize_windows_path_entry(&cleaned);
        if seen.insert(key) {
            entries.push(cleaned);
            changed = true;
        }
    }

    (entries.join(";"), changed)
}

/// 严格按 UTF-16LE 解码 Windows 注册表字符串值（剥离末尾 NUL）。
/// 字节长度为奇数或包含非法 UTF-16 代理项时返回错误，绝不静默清空既有值。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn decode_windows_reg_utf16(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() % 2 != 0 {
        return Err(format!(
            "HKCU\\Environment\\Path 字节长度异常（{} 不是偶数），已放弃修改以防破坏现有 PATH",
            bytes.len()
        ));
    }
    let mut units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16(&units)
        .map_err(|e| format!("HKCU\\Environment\\Path 包含非法 UTF-16 数据，已放弃修改: {e}"))
}

#[cfg(target_os = "windows")]
fn persist_dirs_to_user_path_windows(dirs: &[PathBuf]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::{RegKey, RegValue};

    // 测试隔离模式下不污染宿主机真实注册表。
    if crate::config::test_home_override().is_some() {
        return Ok(());
    }

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let env_key = match hkcu.open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE) {
        Ok(key) => key,
        Err(_) => hkcu
            .create_subkey("Environment")
            .map(|(key, _)| key)
            .map_err(|e| format!("打开 HKCU\\Environment 注册表失败: {e}"))?,
    };

    let (existing, orig_type) = match env_key.get_raw_value("Path") {
        Ok(raw) => {
            if !matches!(raw.vtype, RegType::REG_SZ | RegType::REG_EXPAND_SZ) {
                return Err(format!(
                    "HKCU\\Environment\\Path 类型异常（{:?}），已放弃修改以防破坏现有 PATH",
                    raw.vtype
                ));
            }
            let existing = decode_windows_reg_utf16(&raw.bytes)?;
            (existing, raw.vtype)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            (String::new(), RegType::REG_EXPAND_SZ)
        }
        Err(err) => {
            return Err(format!(
                "读取 HKCU\\Environment\\Path 失败，已放弃修改以防覆盖现有 PATH: {err}"
            ));
        }
    };

    let dir_strings: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let dir_refs: Vec<&str> = dir_strings.iter().map(String::as_str).collect();
    let (merged, changed) = merge_windows_user_path(&existing, &dir_refs);
    if !changed {
        return Ok(());
    }

    let mut wide: Vec<u16> = merged.encode_utf16().collect();
    wide.push(0);
    let bytes: Vec<u8> = wide.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    env_key
        .set_raw_value(
            "Path",
            &RegValue {
                bytes,
                vtype: orig_type,
            },
        )
        .map_err(|e| format!("写入 HKCU\\Environment\\Path 失败: {e}"))?;

    let env_name: Vec<u16> = "Environment\0".encode_utf16().collect();
    let mut result: usize = 0;
    // SAFETY: Broadcasts standard WM_SETTINGCHANGE with NUL-terminated UTF-16 "Environment".
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_name.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }

    Ok(())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

/// 幂等向 shell 启动文件写入或更新内置运行时 PATH 块。
/// 若标记块已存在且内容一致则不修改，返回 `(原内容, false)`；
/// 若标记块存在但路径已变更，则就地替换该块；若缺少结束标记则保守跳过不改文件。
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn upsert_shell_rc_block(existing: &str, dirs: &[&str]) -> (String, bool) {
    let joined = dirs
        .iter()
        .map(|dir| dir.trim())
        .filter(|dir| !dir.is_empty())
        .collect::<Vec<_>>()
        .join(":");
    if joined.is_empty() {
        return (existing.to_string(), false);
    }

    let block = format!(
        "{SHELL_RC_START_MARKER}\nexport PATH={}:\"$PATH\"\n{SHELL_RC_END_MARKER}",
        shell_single_quote(&joined)
    );

    if let Some(start_idx) = existing.find(SHELL_RC_START_MARKER) {
        let after_start = start_idx + SHELL_RC_START_MARKER.len();
        let Some(end_rel) = existing[after_start..].find(SHELL_RC_END_MARKER) else {
            return (existing.to_string(), false);
        };
        let end_idx = after_start + end_rel + SHELL_RC_END_MARKER.len();
        if existing.get(start_idx..end_idx) == Some(block.as_str()) {
            return (existing.to_string(), false);
        }
        let mut updated = String::with_capacity(existing.len() + block.len());
        updated.push_str(&existing[..start_idx]);
        updated.push_str(&block);
        updated.push_str(&existing[end_idx..]);
        return (updated, true);
    }

    let updated = if existing.is_empty() {
        format!("{block}\n")
    } else if existing.ends_with('\n') {
        format!("{existing}\n{block}\n")
    } else {
        format!("{existing}\n\n{block}\n")
    };
    (updated, true)
}

#[cfg(not(target_os = "windows"))]
fn atomic_write_shell_rc_unix(
    rc_path: &Path,
    content: &str,
    existing_mode: Option<u32>,
) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let parent = rc_path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "RC 路径缺少父目录")
    })?;
    let file_name = rc_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("rc");
    let tmp_path = parent.join(format!(".{file_name}.zhudong-{}.tmp", uuid::Uuid::new_v4()));

    let mut options = std::fs::OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .mode(existing_mode.map_or(0o644, |mode| mode & 0o777));
    let mut file = options.open(&tmp_path)?;

    let write_res = file
        .write_all(content.as_bytes())
        .and_then(|()| file.flush());
    drop(file);
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Some(Err(err)) = existing_mode.map(|mode| {
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(mode & 0o7777))
    }) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, rc_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn persist_dirs_to_user_path_unix(dirs: &[PathBuf]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let home = crate::config::get_home_dir();
    if home.as_os_str().is_empty() {
        return Ok(());
    }
    let dir_strings: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let dir_refs: Vec<&str> = dir_strings.iter().map(String::as_str).collect();

    let active_shell_rc = std::env::var("SHELL").ok().and_then(|shell| {
        match shell.rsplit('/').next().unwrap_or(&shell) {
            "zsh" => Some(home.join(".zshrc")),
            "bash" => Some(home.join(".bashrc")),
            "sh" | "dash" => Some(home.join(".profile")),
            _ => None,
        }
    });

    let mut targets = Vec::new();
    for candidate in [
        home.join(".zshrc"),
        home.join(".bashrc"),
        home.join(".profile"),
    ] {
        let is_active = active_shell_rc.as_ref() == Some(&candidate);
        let exists = std::fs::symlink_metadata(&candidate).is_ok();
        if exists || is_active {
            targets.push(candidate);
        }
    }

    for rc_path in targets {
        let existing_mode = match std::fs::symlink_metadata(&rc_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    log::warn!(
                        "[node_runtime] 跳过符号链接 RC 文件，拒绝修改: {}",
                        rc_path.display()
                    );
                    continue;
                }
                if !meta.is_file() {
                    log::warn!(
                        "[node_runtime] 跳过非普通文件 RC 路径: {}",
                        rc_path.display()
                    );
                    continue;
                }
                Some(meta.permissions().mode())
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                log::warn!(
                    "[node_runtime] 读取 {} 元数据失败: {err}",
                    rc_path.display()
                );
                continue;
            }
        };

        let existing = match std::fs::read_to_string(&rc_path) {
            Ok(content) => content,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => {
                log::warn!("[node_runtime] 读取 {} 失败: {err}", rc_path.display());
                continue;
            }
        };
        let (updated, changed) = upsert_shell_rc_block(&existing, &dir_refs);
        if !changed {
            continue;
        }
        if let Err(err) = atomic_write_shell_rc_unix(&rc_path, &updated, existing_mode) {
            log::warn!("[node_runtime] 写入 {} 失败: {err}", rc_path.display());
        }
    }
    Ok(())
}

/// 判断 `.npmrc` 文本中是否配置了有效的非注释全局 `registry=...` 项。
pub(crate) fn user_npmrc_has_custom_registry(content: &str) -> bool {
    content.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            return false;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return false;
        };
        key.trim().eq_ignore_ascii_case("registry") && !value.trim().is_empty()
    })
}

fn has_user_custom_npm_registry() -> bool {
    for key in ["NPM_CONFIG_REGISTRY", "npm_config_registry"] {
        if std::env::var(key).is_ok_and(|val| !val.trim().is_empty()) {
            return true;
        }
    }
    let npmrc = crate::config::get_home_dir().join(".npmrc");
    std::fs::read_to_string(npmrc)
        .map(|content| user_npmrc_has_custom_registry(&content))
        .unwrap_or(false)
}

async fn probe_registry(client: &reqwest::Client, registry: &'static str) -> Option<&'static str> {
    let resp = client
        .get(registry)
        .timeout(REGISTRY_PROBE_TIMEOUT)
        .send()
        .await
        .ok()?;
    resp.status().is_success().then_some(registry)
}

/// 并发竞速探测 `registry.npmmirror.com` 与 `registry.npmjs.org`，返回响应更快的源。
/// 若用户已通过环境变量或 `~/.npmrc` 配置自定义 registry，则返回 `None` 予以尊重。
pub async fn resolve_fast_npm_registry() -> Option<String> {
    if has_user_custom_npm_registry() {
        return None;
    }

    {
        let cache = REGISTRY_CACHE.lock().await;
        if let Some((_, url)) = cache
            .as_ref()
            .filter(|(cached_at, _)| cached_at.elapsed() < REGISTRY_CACHE_TTL)
        {
            return Some(url.clone());
        }
    }

    let client = crate::proxy::http_client::get();
    let mirror = Box::pin(probe_registry(&client, NPM_MIRROR_REGISTRY));
    let official = Box::pin(probe_registry(&client, NPM_OFFICIAL_REGISTRY));
    let winner = match futures::future::select(mirror, official).await {
        futures::future::Either::Left((Some(url), _)) => Some(url),
        futures::future::Either::Left((None, other)) => other.await,
        futures::future::Either::Right((Some(url), _)) => Some(url),
        futures::future::Either::Right((None, other)) => other.await,
    };

    if let Some(url) = winner {
        let mut cache = REGISTRY_CACHE.lock().await;
        *cache = Some((Instant::now(), url.to_string()));
        return Some(url.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_node_major_handles_standard_and_prerelease() {
        assert_eq!(parse_node_major("v24.23.0\n"), Some(24));
        assert_eq!(parse_node_major("v18.20.4"), Some(18));
        assert_eq!(parse_node_major("v24.0.0-nightly20250101\r\n"), Some(24));
        assert_eq!(parse_node_major("20.11.1"), Some(20));
        assert_eq!(parse_node_major(""), None);
        assert_eq!(parse_node_major("v"), None);
        assert_eq!(parse_node_major("not-a-version"), None);
        assert_eq!(parse_node_major("v22."), None);

        assert_eq!(parse_node_major_minor("v24.23.0\n"), Some((24, 23)));
        assert_eq!(parse_node_major_minor("v24.16.0-rc.1\r\n"), Some((24, 16)));
        assert_eq!(parse_node_major_minor("22.19"), Some((22, 19)));
        assert_eq!(parse_node_major_minor("v22.a"), None);
    }

    #[test]
    fn archive_spec_for_supported_targets_has_valid_sha256() {
        let targets = [
            ("windows", "x86_64", "node-v24.23.0-win-x64.zip"),
            ("windows", "aarch64", "node-v24.23.0-win-arm64.zip"),
            ("macos", "aarch64", "node-v24.23.0-darwin-arm64.tar.gz"),
            ("macos", "x86_64", "node-v24.23.0-darwin-x64.tar.gz"),
            ("linux", "x86_64", "node-v24.23.0-linux-x64.tar.gz"),
            ("linux", "aarch64", "node-v24.23.0-linux-arm64.tar.gz"),
        ];
        for (os, arch, expected_filename) in targets {
            let spec = archive_spec_for_target(os, arch)
                .unwrap_or_else(|| panic!("missing spec for {os}/{arch}"));
            assert_eq!(spec.filename, expected_filename);
            assert_eq!(spec.sha256.len(), 64, "{os}/{arch}");
            assert!(
                spec.sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "sha256 must be lowercase hex for {os}/{arch}: {}",
                spec.sha256
            );
        }
        assert!(archive_spec_for_target("freebsd", "x86_64").is_none());
    }

    #[test]
    fn login_shell_path_query_script_handles_fish_and_posix() {
        assert_eq!(
            login_shell_path_query_script("fish", "__M__"),
            "printf '\\n__M__\\n%s\\n' (string join : -- $PATH)"
        );
        assert_eq!(
            login_shell_path_query_script("zsh", "__M__"),
            "printf '\\n__M__\\n%s\\n' \"$PATH\""
        );
        assert_eq!(
            login_shell_path_query_script("bash", "__M__"),
            "printf '\\n__M__\\n%s\\n' \"$PATH\""
        );
    }

    #[test]
    fn format_npmrc_prefix_line_quotes_only_when_needed() {
        assert_eq!(
            format_npmrc_prefix_line(Path::new(r"C:\Users\Alice\.cc-switch\npm-global")),
            "prefix=C:\\Users\\Alice\\.cc-switch\\npm-global\n"
        );
        assert_eq!(
            format_npmrc_prefix_line(Path::new(r"C:\Users\My Name\.cc-switch\npm-global")),
            "prefix=C:\\Users\\My Name\\.cc-switch\\npm-global\n"
        );
        assert_eq!(
            format_npmrc_prefix_line(Path::new(r"C:\Users\a;b#c\.cc-switch\npm-global")),
            "prefix=\"C:\\\\Users\\\\a;b#c\\\\.cc-switch\\\\npm-global\"\n"
        );
    }

    #[test]
    #[serial_test::serial]
    fn path_env_for_tool_binary_prepends_managed_node_only_for_managed_prefix() {
        let _home = crate::test_support::TempUserHome::new();
        let node_bin = managed_node_bin_dir();
        let npm_bin = managed_npm_global_bin_dir();
        std::fs::create_dir_all(&node_bin).unwrap();
        std::fs::create_dir_all(&npm_bin).unwrap();

        let managed_tool = npm_bin.join(if cfg!(target_os = "windows") {
            "codex.cmd"
        } else {
            "codex"
        });
        let external_tool = PathBuf::from(if cfg!(target_os = "windows") {
            r"C:\Tools\codex.cmd"
        } else {
            "/usr/local/bin/codex"
        });
        let base = if cfg!(target_os = "windows") {
            r"C:\Program Files\nodejs;C:\Windows\System32"
        } else {
            "/usr/local/bin:/usr/bin:/bin"
        };
        let sep = if cfg!(target_os = "windows") {
            ';'
        } else {
            ':'
        };

        assert_eq!(
            path_env_for_tool_binary(&managed_tool, base),
            format!("{}{sep}{base}", node_bin.display())
        );
        assert_eq!(path_env_for_tool_binary(&external_tool, base), base);
        assert_eq!(
            path_os_for_tool_binary(&managed_tool, std::ffi::OsStr::new(base)),
            std::ffi::OsString::from(format!("{}{sep}{base}", node_bin.display()))
        );
        assert_eq!(
            path_os_for_tool_binary(&external_tool, std::ffi::OsStr::new(base)),
            std::ffi::OsString::from(base)
        );
    }

    #[test]
    fn merge_windows_user_path_is_idempotent_and_case_insensitive() {
        let existing =
            r"C:\Windows\System32;%USERPROFILE%\AppData\Local\Programs\Git\cmd\;D:\Tools";
        let managed = [
            r"C:\Users\Alice\.cc-switch\runtimes\npm-global\",
            r"C:\Users\Alice\.cc-switch\runtimes\node\current",
        ];

        let (merged, changed) = merge_windows_user_path(existing, &managed);
        assert!(changed);
        assert_eq!(
            merged,
            r"C:\Windows\System32;%USERPROFILE%\AppData\Local\Programs\Git\cmd\;D:\Tools;C:\Users\Alice\.cc-switch\runtimes\npm-global;C:\Users\Alice\.cc-switch\runtimes\node\current"
        );

        // Re-applying with different casing and trailing backslashes is a no-op.
        let again = [
            r"c:\users\alice\.cc-switch\runtimes\npm-global",
            r"C:\USERS\ALICE\.CC-SWITCH\RUNTIMES\NODE\CURRENT\",
        ];
        let (merged_again, changed_again) = merge_windows_user_path(&merged, &again);
        assert!(!changed_again);
        assert_eq!(merged_again, merged);
    }

    #[test]
    fn upsert_shell_rc_block_is_idempotent() {
        let dirs = [
            "/Users/my name/.cc-switch/runtimes/npm-global/bin",
            "/Users/my name/.cc-switch/runtimes/node/current/bin",
        ];

        let (first, changed) = upsert_shell_rc_block("export LANG=en_US.UTF-8\n", &dirs);
        assert!(changed);
        assert!(first.contains(SHELL_RC_START_MARKER));
        assert!(first.contains(SHELL_RC_END_MARKER));
        assert!(first.contains(
            "export PATH='/Users/my name/.cc-switch/runtimes/npm-global/bin:/Users/my name/.cc-switch/runtimes/node/current/bin':\"$PATH\""
        ));

        let (second, changed_again) = upsert_shell_rc_block(&first, &dirs);
        assert!(!changed_again);
        assert_eq!(second, first);

        // Empty existing file also produces a clean block ending with newline.
        let (from_empty, changed_empty) = upsert_shell_rc_block("", &dirs);
        assert!(changed_empty);
        assert!(from_empty.starts_with(SHELL_RC_START_MARKER));
        assert!(from_empty.ends_with('\n'));
    }

    #[test]
    fn user_npmrc_has_custom_registry_detects_active_lines_only() {
        assert!(!user_npmrc_has_custom_registry(""));
        assert!(!user_npmrc_has_custom_registry(
            "# registry=https://registry.npmmirror.com\n; registry=https://example.com\n"
        ));
        assert!(!user_npmrc_has_custom_registry(
            "@corp:registry=https://npm.corp.internal/\nsave-exact=true\n"
        ));
        assert!(!user_npmrc_has_custom_registry(
            "registry=\nregistry =   \n"
        ));
        assert!(user_npmrc_has_custom_registry(
            "# comment\nregistry=https://registry.npmmirror.com/\n"
        ));
        assert!(user_npmrc_has_custom_registry(
            "  REGISTRY = https://npm.example.org  "
        ));
    }

    #[test]
    fn decode_windows_reg_utf16_handles_trailing_nuls_and_rejects_invalid_data() {
        let valid: Vec<u8> = "C:\\Tools;D:\\Bin\0\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            decode_windows_reg_utf16(&valid).unwrap(),
            r"C:\Tools;D:\Bin"
        );

        let no_nul: Vec<u8> = "C:\\Tools"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode_windows_reg_utf16(&no_nul).unwrap(), r"C:\Tools");

        assert_eq!(decode_windows_reg_utf16(&[]).unwrap(), "");

        // Odd byte length must error rather than wiping existing PATH.
        assert!(decode_windows_reg_utf16(&[0x41, 0x00, 0x42]).is_err());

        // Unpaired UTF-16 surrogate must error rather than wiping existing PATH.
        let bad_surrogate: Vec<u8> = [0x0041u16, 0xD800u16, 0x0000u16]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(decode_windows_reg_utf16(&bad_surrogate).is_err());
    }

    #[test]
    fn expand_windows_env_vars_breaks_cycles_and_caps_output() {
        // Direct and case-insensitive cycles terminate immediately.
        let self_cycle = expand_windows_env_vars_with("%FOO%", &|name| {
            name.eq_ignore_ascii_case("FOO")
                .then(|| WindowsEnvLookup::Expand("%foo%;%FOO%".to_string()))
        });
        assert_eq!(self_cycle, "%foo%;%FOO%");

        // Mutual cycle A -> B -> A terminates cleanly.
        let mutual = expand_windows_env_vars_with("%A%", &|name| match name {
            "A" => Some(WindowsEnvLookup::Expand("%B%;endA".to_string())),
            "B" => Some(WindowsEnvLookup::Expand("%A%;endB".to_string())),
            _ => None,
        });
        assert_eq!(mutual, "%A%;endB;endA");

        // Exponential DAG without cycles is capped at MAX_EXPANDED_ENV_BYTES.
        let dag = expand_windows_env_vars_with("%L0%", &|name| match name {
            "L0" => Some(WindowsEnvLookup::Expand("%L1%;%L1%".to_string())),
            "L1" => Some(WindowsEnvLookup::Expand("%L2%;%L2%".to_string())),
            "L2" => Some(WindowsEnvLookup::Expand("%L3%;%L3%".to_string())),
            "L3" => Some(WindowsEnvLookup::Expand("%L4%;%L4%".to_string())),
            "L4" => Some(WindowsEnvLookup::Expand("%L5%;%L5%".to_string())),
            "L5" => Some(WindowsEnvLookup::Expand("%L6%;%L6%".to_string())),
            "L6" => Some(WindowsEnvLookup::Expand("%L7%;%L7%".to_string())),
            "L7" => Some(WindowsEnvLookup::Expand("%L8%;%L8%".to_string())),
            "L8" => Some(WindowsEnvLookup::Expand("%L9%;%L9%".to_string())),
            "L9" => Some(WindowsEnvLookup::Expand("%L10%;%L10%".to_string())),
            "L10" => Some(WindowsEnvLookup::Expand("X".repeat(256))),
            _ => None,
        });
        assert_eq!(dag.len(), MAX_EXPANDED_ENV_BYTES);

        // Normal multi-level expansion still works.
        let normal = expand_windows_env_vars_with(r"%ROOT%\bin;%LITERAL%", &|name| match name {
            "ROOT" => Some(WindowsEnvLookup::Expand(r"%BASE%\tools".to_string())),
            "BASE" => Some(WindowsEnvLookup::Literal(r"C:\Users\Alice".to_string())),
            "LITERAL" => Some(WindowsEnvLookup::Literal(r"D:\100%".to_string())),
            _ => None,
        });
        assert_eq!(normal, r"C:\Users\Alice\tools\bin;D:\100%");
    }

    #[test]
    fn upsert_shell_rc_block_replaces_outdated_block_and_skips_unclosed() {
        let old_dirs = ["/old/npm/bin", "/old/node/bin"];
        let new_dirs = ["/new/npm/bin", "/new/node/bin"];
        let existing = format!(
            "export LANG=en_US.UTF-8\n\n{SHELL_RC_START_MARKER}\nexport PATH='/old/npm/bin:/old/node/bin':\"$PATH\"\n{SHELL_RC_END_MARKER}\n# trailing\n"
        );

        let (unchanged, did_change) = upsert_shell_rc_block(&existing, &old_dirs);
        assert!(!did_change);
        assert_eq!(unchanged, existing);

        let (replaced, did_replace) = upsert_shell_rc_block(&existing, &new_dirs);
        assert!(did_replace);
        assert!(replaced.starts_with("export LANG=en_US.UTF-8\n\n"));
        assert!(replaced.ends_with("\n# trailing\n"));
        assert!(replaced.contains("export PATH='/new/npm/bin:/new/node/bin':\"$PATH\""));
        assert!(!replaced.contains("/old/npm/bin"));

        let (idempotent, changed_again) = upsert_shell_rc_block(&replaced, &new_dirs);
        assert!(!changed_again);
        assert_eq!(idempotent, replaced);

        // Unclosed start marker is left untouched instead of corrupting the RC file.
        let malformed = format!("export FOO=1\n{SHELL_RC_START_MARKER}\nexport BAR=2\n");
        let (kept, changed_malformed) = upsert_shell_rc_block(&malformed, &new_dirs);
        assert!(!changed_malformed);
        assert_eq!(kept, malformed);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn extract_archive_rejects_zip_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("evil.zip");
        let dest = temp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();

        let file = std::fs::File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .add_symlink(
                "node-v24.23.0-win-x64/link",
                "../../outside.txt",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.finish().unwrap();

        let err = extract_archive(&zip_path, &dest).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
    }
}
