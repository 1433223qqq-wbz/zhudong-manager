//! 诛冬AI管家应用重启启动器、官方桌面端安装包自动下载向导与 Windows CLI 桌面快捷方式。
//!
//! 职责划分：
//! 1. `restart_and_open_app`：一键重启并打开全部 12 款受支持 AI 客户端（桌面端平滑关闭后重启，
//!    CLI 工具在用户首选终端中启动并自动前置内置 Node.js / npm-global PATH）。
//! 2. `download_and_launch_installer`：流式下载官方桌面安装包（WorkBuddy / Claude Desktop /
//!    OpenCode Desktop），通过 `zhudong-installer-progress` 实时推送进度并启动交互式安装向导。
//! 3. `create_cli_desktop_shortcut` / `remove_cli_desktop_shortcut`：Windows 工具安装成功后自动创建
//!    干净的桌面 `.lnk` 快捷方式（指向 `%USERPROFILE%\.cc-switch\launchers\<tool>.cmd`），卸载时按标记安全清理。

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use super::types::{
    ZhudongAppLaunchResult, ZhudongDesktopClientsStatus, ZhudongInstallerProgressPayload,
    ZhudongInstallerResult, INSTALLER_PROGRESS_EVENT,
};

const WORKBUDDY_UPDATE_ENDPOINTS: [&str; 2] = [
    "https://www.workbuddy.cn/v2/update",
    "https://www.codebuddy.cn/v2/update",
];
const KIMI_UPDATE_BASE_URLS: [&str; 2] = [
    "https://code.kimi.com/kimi-code/desktop/",
    "https://github.com/MoonshotAI/kimi-code/releases/latest/download/",
];
const DSH_DESKTOP_WEB_DOWNLOAD_BASE: &str = "https://www.dshdesktop.cn/api/downloads/";
const DSH_DESKTOP_GITHUB_LATEST_API: &str =
    "https://api.github.com/repos/anywhere-labs/dsh-desktop/releases/latest";

const METADATA_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_INSTALLER_METADATA_BYTES: usize = 2 * 1024 * 1024;
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(45);
const DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(25 * 60);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
const MIN_INSTALLER_BYTES: u64 = 1_000_000;
const MAX_INSTALLER_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(any(target_os = "windows", target_os = "macos"))]
const HELPER_COMMAND_TIMEOUT: Duration = Duration::from_secs(8);

#[cfg(any(target_os = "windows", target_os = "macos"))]
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(any(target_os = "windows", target_os = "macos"))]
const MAX_HELPER_OUTPUT_BYTES: u64 = 256 * 1024;

/// 进程级并发下载保护集合，防止同一应用被双击触发重复下载与覆盖写盘。
static ACTIVE_INSTALLERS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct InstallerFlightGuard {
    key: String,
}

impl Drop for InstallerFlightGuard {
    fn drop(&mut self) {
        let mut set = ACTIVE_INSTALLERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.remove(&self.key);
    }
}

fn acquire_installer_flight(app_id: &str) -> Result<InstallerFlightGuard, String> {
    let mut set = ACTIVE_INSTALLERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !set.insert(app_id.to_string()) {
        return Err("该应用安装包正在下载中，请稍候...".to_string());
    }
    Ok(InstallerFlightGuard {
        key: app_id.to_string(),
    })
}

// ============================================================================
// 一、重启并打开 AI 客户端（桌面端 + 10 款 CLI）
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CliLaunchSpec {
    tool_id: &'static str,
    cli_cmd: &'static str,
    display_name: &'static str,
}

fn cli_launch_spec(app_id: &str) -> Option<CliLaunchSpec> {
    match app_id {
        "claude" => Some(CliLaunchSpec {
            tool_id: "claude",
            cli_cmd: "claude",
            display_name: "Claude Code",
        }),
        "codex" => Some(CliLaunchSpec {
            tool_id: "codex",
            cli_cmd: "codex",
            display_name: "Codex",
        }),
        "dsh" => Some(CliLaunchSpec {
            tool_id: "dsh",
            cli_cmd: "dsh web",
            display_name: "DeepSeek",
        }),
        "opencode" => Some(CliLaunchSpec {
            tool_id: "opencode",
            cli_cmd: "opencode",
            display_name: "OpenCode",
        }),
        "openclaw" => Some(CliLaunchSpec {
            tool_id: "openclaw",
            cli_cmd: "openclaw",
            display_name: "OpenClaw",
        }),
        "gemini" => Some(CliLaunchSpec {
            tool_id: "gemini",
            cli_cmd: "gemini",
            display_name: "Gemini",
        }),
        "kimi" => Some(CliLaunchSpec {
            tool_id: "kimi",
            cli_cmd: "kimi",
            display_name: "Kimi Code",
        }),
        "hermes" => Some(CliLaunchSpec {
            tool_id: "hermes",
            cli_cmd: "hermes",
            display_name: "Hermes",
        }),
        "pi" => Some(CliLaunchSpec {
            tool_id: "pi",
            cli_cmd: "pi",
            display_name: "Pi",
        }),
        "omp" => Some(CliLaunchSpec {
            tool_id: "omp",
            cli_cmd: "omp",
            display_name: "Oh My Pi",
        }),
        _ => None,
    }
}

/// 重启并打开受支持的 12 款 AI 客户端。
///
/// - 纯桌面端应用（`workbuddy`、`claude-desktop`）：若正在运行则先平滑关闭再启动；未安装时返回明确提示。
/// - 桌面端优先应用（`dsh`、`opencode`、`codex`、`kimi`）：优先检测并重启官方桌面客户端；若未安装桌面端但本机已安装对应组件，
///   则自动回退启动（其中 `dsh` 启动 `dsh web` 图形界面）；若均未安装则提示先下载官方安装包。
/// - 其余工具：检测本机安装后自动启动并前置内置运行时 PATH（绝不误杀 node.exe）。
pub fn restart_and_open_app(app_id: &str) -> Result<ZhudongAppLaunchResult, String> {
    let normalized = app_id.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "workbuddy" | "dsh-desktop" | "claude-desktop" => {
            restart_and_open_desktop_app(&normalized)?.ok_or_else(|| {
                let name = desktop_display_name(&normalized);
                format!("未检测到本机安装的 {name}，请先点击「下载官方安装包」安装后再打开")
            })
        }
        "dsh" | "opencode" | "codex" | "kimi" => {
            if let Some(desktop_result) = restart_and_open_desktop_app(&normalized)? {
                return Ok(desktop_result);
            }
            let spec =
                cli_launch_spec(&normalized).expect("desktop-first CLI fallback spec exists");
            let has_wsl =
                crate::commands::wsl_cli_launch_command_for_zhudong(spec.tool_id, spec.cli_cmd)?
                    .is_some();
            if !has_wsl && locate_cli_with_fallback(spec.tool_id).is_none() {
                let name = desktop_display_name(&normalized);
                return Err(format!(
                    "未检测到本机安装的 {name}，请先点击「下载官方安装包」安装后再打开"
                ));
            }
            open_cli_in_terminal(&normalized, spec)
        }
        _ => {
            let Some(spec) = cli_launch_spec(&normalized) else {
                return Err(format!("暂不支持启动该应用: {app_id}"));
            };
            open_cli_in_terminal(&normalized, spec)
        }
    }
}

fn desktop_display_name(app_id: &str) -> &'static str {
    match app_id {
        "workbuddy" => "WorkBuddy",
        "dsh" => "DeepSeek 桌面端",
        "dsh-desktop" => "DSH Desktop",
        "codex" => "Codex 桌面端",
        "kimi" => "Kimi Code 桌面端",
        "claude-desktop" => "Claude Desktop",
        "opencode" => "OpenCode 桌面端",
        _ => "桌面客户端",
    }
}

fn open_cli_in_terminal(
    app_id: &str,
    spec: CliLaunchSpec,
) -> Result<ZhudongAppLaunchResult, String> {
    if let Some((distro, wsl_command)) =
        crate::commands::wsl_cli_launch_command_for_zhudong(spec.tool_id, spec.cli_cmd)?
    {
        crate::commands::launch_terminal_command_for_zhudong(
            &wsl_command,
            &format!("zd_open_{}", spec.tool_id),
        )?;
        return Ok(ZhudongAppLaunchResult {
            app: app_id.to_string(),
            mode: "terminal".to_string(),
            restarted: false,
            target_path: Some(format!("wsl://{distro}/{}", spec.cli_cmd)),
            message: format!("已打开 {}（已加载最新诛冬配置）", spec.display_name),
        });
    }

    let bin_path = locate_cli_with_fallback(spec.tool_id).ok_or_else(|| {
        format!(
            "未检测到已安装的 {}，请先前往客户端安装中心安装",
            spec.display_name
        )
    })?;

    let prepend_dirs = collect_cli_launch_prepend_dirs(&bin_path);

    #[cfg(target_os = "windows")]
    let command_line = build_windows_cli_launch_command(spec.cli_cmd, &prepend_dirs);

    #[cfg(not(target_os = "windows"))]
    let command_line = build_unix_cli_launch_command(spec.cli_cmd, &prepend_dirs);

    crate::commands::launch_terminal_command_for_zhudong(
        &command_line,
        &format!("zd_open_{}", spec.tool_id),
    )?;

    Ok(ZhudongAppLaunchResult {
        app: app_id.to_string(),
        mode: "terminal".to_string(),
        restarted: false,
        target_path: Some(bin_path.to_string_lossy().into_owned()),
        message: format!("已打开 {}（已加载最新诛冬配置）", spec.display_name),
    })
}

fn locate_cli_with_fallback(tool_id: &str) -> Option<PathBuf> {
    if let Some(found) = crate::commands::locate_cli_binary_for_zhudong(tool_id) {
        return Some(found);
    }

    let managed_bin = super::node_runtime::managed_npm_global_bin_dir();
    if managed_bin.is_dir() {
        #[cfg(target_os = "windows")]
        let candidates = [
            managed_bin.join(format!("{tool_id}.cmd")),
            managed_bin.join(format!("{tool_id}.exe")),
            managed_bin.join(tool_id),
        ];
        #[cfg(not(target_os = "windows"))]
        let candidates = [managed_bin.join(tool_id)];

        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Some(found);
        }
    }

    None
}

fn collect_cli_launch_prepend_dirs(bin_path: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    let mut push_if_dir = |dir: PathBuf| {
        if !dir.is_dir() {
            return;
        }
        let key = {
            let raw = dir.to_string_lossy();
            if raw.trim().is_empty() {
                return;
            }
            if cfg!(target_os = "windows") {
                raw.replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_ascii_lowercase()
            } else {
                raw.into_owned()
            }
        };
        if seen.insert(key) {
            dirs.push(dir);
        }
    };

    if let Some(parent) = bin_path.parent() {
        push_if_dir(parent.to_path_buf());
    }
    for managed in super::node_runtime::existing_managed_bin_dirs() {
        push_if_dir(managed);
    }

    dirs
}

#[cfg(any(target_os = "windows", test))]
fn escape_cmd_percent(value: &str) -> String {
    value.replace('%', "%%")
}

#[cfg(any(target_os = "windows", test))]
fn build_windows_cli_launch_command(cli_cmd: &str, prepend_dirs: &[PathBuf]) -> String {
    let joined: String = prepend_dirs
        .iter()
        .map(|d| d.to_string_lossy().replace('"', ""))
        .filter(|s| !s.trim().is_empty())
        .map(|s| escape_cmd_percent(&s))
        .collect::<Vec<_>>()
        .join(";");

    if joined.is_empty() {
        format!("call {cli_cmd}")
    } else {
        // 先在纯 ASCII 行切换 UTF-8 代码页，再设置可能包含中文用户名的 PATH，
        // 避免 Windows 中文环境下 .bat 按 GBK 解析导致路径乱码。
        format!("chcp 65001>nul\r\nset \"PATH={joined};%PATH%\"\r\ncall {cli_cmd}")
    }
}

#[cfg(any(not(target_os = "windows"), test))]
fn posix_shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(any(not(target_os = "windows"), test))]
fn build_unix_cli_launch_command(cli_cmd: &str, prepend_dirs: &[PathBuf]) -> String {
    let joined: String = prepend_dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(":");

    if joined.is_empty() {
        cli_cmd.to_string()
    } else {
        format!(
            "export PATH={}:\"$PATH\"; {cli_cmd}",
            posix_shell_single_quote(&joined)
        )
    }
}

// ============================================================================
// 桌面端重启与启动实现（按平台严格隔离，避免跨平台死代码与未使用导入）
// ============================================================================

#[cfg(target_os = "windows")]
struct WindowsDesktopAppSpec {
    app_id: &'static str,
    display_name: &'static str,
    process_names: &'static [&'static str],
    exe_name: &'static str,
    allow_cli_fallback: bool,
    check_start_apps_msix: bool,
}

#[cfg(target_os = "windows")]
enum WindowsDesktopTarget {
    Exe(PathBuf),
    AppsFolder(String),
}

#[cfg(target_os = "windows")]
fn windows_desktop_spec(app_id: &str) -> Option<WindowsDesktopAppSpec> {
    match app_id {
        "workbuddy" => Some(WindowsDesktopAppSpec {
            app_id: "workbuddy",
            display_name: "WorkBuddy",
            // WorkBuddy 5.x 运行时真实主进程名为 WorkBuddy-app.exe，旧版为 WorkBuddy.exe。
            process_names: &["WorkBuddy-app", "WorkBuddy"],
            exe_name: "WorkBuddy.exe",
            allow_cli_fallback: false,
            check_start_apps_msix: false,
        }),
        "dsh" => Some(WindowsDesktopAppSpec {
            app_id: "dsh",
            display_name: "DeepSeek 桌面端",
            process_names: &["DeepSeek Harness"],
            exe_name: "DeepSeek Harness.exe",
            allow_cli_fallback: true,
            check_start_apps_msix: false,
        }),
        "dsh-desktop" => Some(WindowsDesktopAppSpec {
            app_id: "dsh-desktop",
            display_name: "DSH Desktop",
            // DSH Desktop 开源桌面客户端包含 DSH NEXT（主推）、DSH Desktop（稳定版）与 DSH Desktop Beta 三个通道。
            process_names: &["DSH NEXT", "DSH Desktop", "DSH Desktop Beta"],
            exe_name: "DSH NEXT.exe",
            allow_cli_fallback: false,
            check_start_apps_msix: false,
        }),
        "codex" => Some(WindowsDesktopAppSpec {
            app_id: "codex",
            display_name: "Codex 桌面端",
            // OpenAI.Codex MSIX 主窗口进程名为 ChatGPT.exe（路径含 OpenAI.Codex），旧版或独立版为 Codex.exe。
            process_names: &["Codex", "ChatGPT"],
            exe_name: "Codex.exe",
            allow_cli_fallback: true,
            check_start_apps_msix: true,
        }),
        "kimi" => Some(WindowsDesktopAppSpec {
            app_id: "kimi",
            display_name: "Kimi Code 桌面端",
            process_names: &["Kimi Code"],
            exe_name: "Kimi Code.exe",
            allow_cli_fallback: true,
            check_start_apps_msix: false,
        }),
        "claude-desktop" => Some(WindowsDesktopAppSpec {
            app_id: "claude-desktop",
            display_name: "Claude Desktop",
            process_names: &["Claude"],
            exe_name: "Claude.exe",
            allow_cli_fallback: false,
            check_start_apps_msix: true,
        }),
        "opencode" => Some(WindowsDesktopAppSpec {
            app_id: "opencode",
            display_name: "OpenCode 桌面端",
            process_names: &["OpenCode"],
            exe_name: "OpenCode.exe",
            allow_cli_fallback: true,
            check_start_apps_msix: false,
        }),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn windows_root_exe(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join(name)
}

#[cfg(target_os = "windows")]
fn windows_powershell_exe() -> PathBuf {
    let candidate = super::node_runtime::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe");
    if candidate.is_file() {
        candidate
    } else {
        PathBuf::from("powershell.exe")
    }
}

#[cfg(target_os = "windows")]
fn run_powershell_encoded(script: &str, timeout: Duration) -> Option<std::process::Output> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let encoded = encode_powershell_utf16le_base64(script);
    let mut cmd = Command::new(windows_powershell_exe());
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ])
    .creation_flags(CREATE_NO_WINDOW);
    run_helper_command_with_timeout(cmd, timeout)
}

#[cfg(any(target_os = "windows", test))]
const IMAGE_SUBSYSTEM_WINDOWS_GUI: u16 = 2;

#[cfg(any(target_os = "windows", test))]
fn is_windowsapps_path(path: &Path) -> bool {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase()
        .contains("\\windowsapps\\")
}

#[cfg(any(target_os = "windows", test))]
fn is_known_windows_cli_binary_path(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    [
        "\\.local\\bin\\",
        "\\.opencode\\bin\\",
        "\\programs\\openai\\codex\\bin\\",
        "\\.codex\\packages\\standalone\\",
        "\\node_modules\\",
        "\\runtimes\\npm-global\\",
        "\\appdata\\roaming\\npm\\",
        "\\.volta\\bin\\",
        "\\.bun\\bin\\",
        "\\.cargo\\bin\\",
        "\\.kimi-code\\bin\\",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
}

#[cfg(any(target_os = "windows", test))]
fn parse_pe_nt_subsystem(nt_headers: &[u8]) -> Option<u16> {
    // 4-byte "PE\0\0" signature + 20-byte COFF File Header + >= 70 bytes Optional Header.
    // Subsystem sits at offset 68 within both PE32 (0x010b) and PE32+ (0x020b) Optional Headers.
    if nt_headers.len() < 94 || &nt_headers[0..4] != b"PE\0\0" {
        return None;
    }
    let size_of_optional_header = u16::from_le_bytes([nt_headers[20], nt_headers[21]]) as usize;
    if size_of_optional_header < 70 {
        return None;
    }
    let opt = &nt_headers[24..];
    let magic = u16::from_le_bytes([opt[0], opt[1]]);
    if !matches!(magic, 0x010b | 0x020b) {
        return None;
    }
    Some(u16::from_le_bytes([opt[68], opt[69]]))
}

#[cfg(test)]
fn parse_pe_subsystem(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 64 || &bytes[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]) as usize;
    let end = e_lfanew.checked_add(94)?;
    if end > bytes.len() {
        return None;
    }
    parse_pe_nt_subsystem(&bytes[e_lfanew..end])
}

#[cfg(any(target_os = "windows", test))]
fn read_pe_subsystem(path: &Path) -> std::io::Result<Option<u16>> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path)?;
    let mut dos = [0u8; 64];
    if file.read_exact(&mut dos).is_err() || &dos[0..2] != b"MZ" {
        return Ok(None);
    }
    let e_lfanew = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    if file.seek(SeekFrom::Start(u64::from(e_lfanew))).is_err() {
        return Ok(None);
    }
    let mut nt = [0u8; 94];
    if file.read_exact(&mut nt).is_err() {
        return Ok(None);
    }
    Ok(parse_pe_nt_subsystem(&nt))
}

/// 校验 Windows 可执行文件是否为 GUI 桌面端程序（PE Subsystem == `IMAGE_SUBSYSTEM_WINDOWS_GUI`），
/// 并显式排除 `.local\bin`、`.opencode\bin`、`Programs\OpenAI\Codex\bin`、`node_modules`、`runtimes\npm-global`
/// 等 CLI 路径，防止把 `claude.exe` / `codex.exe` / `opencode.exe` 命令行程序误判或误杀为桌面端。
#[cfg(any(target_os = "windows", test))]
fn is_windows_gui_executable(path: &Path) -> bool {
    if is_known_windows_cli_binary_path(path) {
        return false;
    }
    match read_pe_subsystem(path) {
        Ok(Some(subsystem)) => subsystem == IMAGE_SUBSYSTEM_WINDOWS_GUI,
        Ok(None) => false,
        Err(err)
            if err.kind() == std::io::ErrorKind::PermissionDenied
                || (is_windowsapps_path(path) && err.kind() != std::io::ErrorKind::NotFound) =>
        {
            true
        }
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
struct WindowsDesktopRunningInfo {
    pids: Vec<u32>,
    captured_path: Option<PathBuf>,
}

#[cfg(target_os = "windows")]
fn resolve_workbuddy_launcher_exe(captured: &Path) -> PathBuf {
    // WorkBuddy 5.x 主进程位于 `<root>\versions\<ver>\WorkBuddy-app.exe`，重启时优先拉起根目录 `WorkBuddy.exe` 启动器。
    for ancestor in captured.ancestors().skip(1).take(4) {
        let candidate = ancestor.join("WorkBuddy.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    captured.to_path_buf()
}

#[cfg(target_os = "windows")]
fn probe_windows_desktop_running(spec: &WindowsDesktopAppSpec) -> WindowsDesktopRunningInfo {
    let names_literal = spec
        .process_names
        .iter()
        .map(|name| format!("'{}'", escape_ps_single_quote(name)))
        .collect::<Vec<_>>()
        .join(", ");
    let script = format!(
        "$ProgressPreference = 'SilentlyContinue'\n\
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
         $ErrorActionPreference = 'SilentlyContinue'\n\
         foreach ($name in @({names_literal})) {{\n\
           foreach ($p in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {{\n\
             $path = ''\n\
             try {{ if ($p.Path) {{ $path = [string]$p.Path }} }} catch {{}}\n\
             Write-Output ('PROC:' + $p.Id + ':' + $p.ProcessName + ':' + $path)\n\
           }}\n\
         }}"
    );
    let Some(output) = run_powershell_encoded(&script, HELPER_COMMAND_TIMEOUT) else {
        return WindowsDesktopRunningInfo {
            pids: Vec::new(),
            captured_path: None,
        };
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut pids: Vec<u32> = Vec::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();
    let mut captured_path: Option<PathBuf> = None;

    for line in stdout.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("PROC:") else {
            continue;
        };
        let Some((pid_str, rest)) = rest.split_once(':') else {
            continue;
        };
        let Ok(pid) = pid_str.trim().parse::<u32>() else {
            continue;
        };
        let Some((proc_name, path_str)) = rest.split_once(':') else {
            continue;
        };
        let path_str = path_str.trim();

        // Codex 的 ChatGPT.exe 仅在归属 OpenAI.Codex 包路径时才算 Codex 桌面端。
        if spec.app_id == "codex"
            && proc_name.eq_ignore_ascii_case("ChatGPT")
            && !path_str.to_ascii_lowercase().contains("openai.codex")
        {
            continue;
        }

        let verified = if path_str.is_empty() {
            // 与 CLI 同名的桌面端（Claude / Codex / OpenCode）在读不到路径时宁可跳过，绝不误杀 CLI。
            !matches!(spec.app_id, "claude-desktop" | "codex" | "opencode")
        } else {
            is_windows_gui_executable(Path::new(path_str))
        };
        if !verified {
            continue;
        }

        if seen_pids.insert(pid) {
            pids.push(pid);
        }
        if captured_path.is_none() && !path_str.is_empty() {
            let path = PathBuf::from(path_str);
            if path.is_file() {
                let resolved = if spec.app_id == "workbuddy" {
                    resolve_workbuddy_launcher_exe(&path)
                } else {
                    path
                };
                captured_path = Some(resolved);
            }
        }
    }

    WindowsDesktopRunningInfo {
        pids,
        captured_path,
    }
}

#[cfg(target_os = "windows")]
fn kill_windows_desktop_processes(pids: &[u32]) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    if pids.is_empty() {
        return;
    }
    let mut any_ran = false;
    for chunk in pids.chunks(32) {
        let mut cmd = Command::new(super::node_runtime::system32_exe("taskkill.exe"));
        for pid in chunk {
            cmd.args(["/PID", &pid.to_string()]);
        }
        cmd.args(["/T", "/F"]).creation_flags(CREATE_NO_WINDOW);
        if run_helper_command_with_timeout(cmd, Duration::from_secs(5)).is_some() {
            any_ran = true;
        }
    }
    if any_ran {
        std::thread::sleep(Duration::from_millis(700));
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_squirrel_app_version(dir_name: &str) -> Option<Vec<u64>> {
    let prefix = dir_name.get(..4)?;
    if !prefix.eq_ignore_ascii_case("app-") {
        return None;
    }
    let rest = &dir_name[4..];
    if rest.is_empty() {
        return None;
    }
    let core = rest.split(['-', '+']).next().unwrap_or(rest);
    let mut nums = Vec::new();
    for seg in core.split('.') {
        nums.push(seg.parse::<u64>().ok()?);
    }
    (!nums.is_empty()).then_some(nums)
}

#[cfg(any(target_os = "windows", test))]
fn compare_squirrel_app_dir_names(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_squirrel_app_version(a), parse_squirrel_app_version(b)) {
        (Some(va), Some(vb)) => va.cmp(&vb).then_with(|| a.cmp(b)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

#[cfg(any(target_os = "windows", test))]
fn find_newest_app_subdir_exe(base_dir: &Path, exe_name: &str) -> Option<PathBuf> {
    if !base_dir.is_dir() {
        return None;
    }
    let mut app_dirs: Vec<(String, PathBuf)> = std::fs::read_dir(base_dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.to_ascii_lowercase().starts_with("app-") {
                return None;
            }
            let candidate = path.join(exe_name);
            (candidate.is_file() && is_windows_gui_executable(&candidate))
                .then_some((name, candidate))
        })
        .collect();
    app_dirs.sort_by(|a, b| compare_squirrel_app_dir_names(&b.0, &a.0));
    app_dirs.into_iter().next().map(|(_, path)| path)
}

#[cfg(target_os = "windows")]
fn find_standard_windows_desktop_exe(app_id: &str) -> Option<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let app_data = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let program_files = std::env::var_os("ProgramFiles")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let program_files_x86 = std::env::var_os("ProgramFiles(x86)")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let mut direct_candidates: Vec<PathBuf> = Vec::new();
    let mut squirrel_bases: Vec<(PathBuf, &'static str)> = Vec::new();

    match app_id {
        "workbuddy" => {
            if let Some(ref local) = local_app_data {
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("WorkBuddy")
                        .join("WorkBuddy.exe"),
                );
                direct_candidates.push(local.join("WorkBuddy").join("WorkBuddy.exe"));
                squirrel_bases.push((local.join("WorkBuddy"), "WorkBuddy.exe"));
                squirrel_bases.push((local.join("Programs").join("WorkBuddy"), "WorkBuddy.exe"));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("WorkBuddy").join("WorkBuddy.exe"));
            }
            if let Some(ref pf86) = program_files_x86 {
                direct_candidates.push(pf86.join("WorkBuddy").join("WorkBuddy.exe"));
            }
            if let Some(ref roaming) = app_data {
                direct_candidates.push(roaming.join("WorkBuddy").join("WorkBuddy.exe"));
            }
        }
        "dsh" => {
            if let Some(ref local) = local_app_data {
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("DeepSeek Harness")
                        .join("DeepSeek Harness.exe"),
                );
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("deepseek-harness")
                        .join("DeepSeek Harness.exe"),
                );
                direct_candidates.push(local.join("DeepSeek Harness").join("DeepSeek Harness.exe"));
                squirrel_bases.push((local.join("DeepSeek Harness"), "DeepSeek Harness.exe"));
                squirrel_bases.push((
                    local.join("Programs").join("DeepSeek Harness"),
                    "DeepSeek Harness.exe",
                ));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("DeepSeek Harness").join("DeepSeek Harness.exe"));
            }
            if let Some(ref pf86) = program_files_x86 {
                direct_candidates.push(pf86.join("DeepSeek Harness").join("DeepSeek Harness.exe"));
            }
            if let Some(ref roaming) = app_data {
                direct_candidates.push(
                    roaming
                        .join("DeepSeek Harness")
                        .join("DeepSeek Harness.exe"),
                );
            }
        }
        "dsh-desktop" => {
            if let Some(ref local) = local_app_data {
                for (dir, exe) in [
                    ("dsh-desktop-next", "DSH NEXT.exe"),
                    ("DSH NEXT", "DSH NEXT.exe"),
                    ("dsh-desktop", "DSH Desktop.exe"),
                    ("DSH Desktop", "DSH Desktop.exe"),
                    ("dsh-desktop-beta", "DSH Desktop Beta.exe"),
                    ("DSH Desktop Beta", "DSH Desktop Beta.exe"),
                ] {
                    direct_candidates.push(local.join("Programs").join(dir).join(exe));
                    direct_candidates.push(local.join(dir).join(exe));
                }
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("DSH NEXT").join("DSH NEXT.exe"));
                direct_candidates.push(pf.join("DSH Desktop").join("DSH Desktop.exe"));
                direct_candidates.push(pf.join("DSH Desktop Beta").join("DSH Desktop Beta.exe"));
            }
            if let Some(ref pf86) = program_files_x86 {
                direct_candidates.push(pf86.join("DSH NEXT").join("DSH NEXT.exe"));
                direct_candidates.push(pf86.join("DSH Desktop").join("DSH Desktop.exe"));
            }
        }
        "claude-desktop" => {
            if let Some(ref local) = local_app_data {
                direct_candidates.push(local.join("AnthropicClaude").join("claude.exe"));
                squirrel_bases.push((local.join("AnthropicClaude"), "claude.exe"));
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("claude-desktop")
                        .join("Claude.exe"),
                );
                direct_candidates.push(local.join("Programs").join("Claude").join("Claude.exe"));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("Claude").join("Claude.exe"));
            }
        }
        "codex" => {
            if let Some(ref local) = local_app_data {
                direct_candidates.push(local.join("Programs").join("Codex").join("Codex.exe"));
                direct_candidates.push(local.join("Codex").join("Codex.exe"));
                squirrel_bases.push((local.join("Codex"), "Codex.exe"));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("Codex").join("Codex.exe"));
            }
        }
        "kimi" => {
            if let Some(ref local) = local_app_data {
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("Kimi Code")
                        .join("Kimi Code.exe"),
                );
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("kimi-code-desktop")
                        .join("Kimi Code.exe"),
                );
                direct_candidates.push(
                    local
                        .join("Programs")
                        .join("kimi-code")
                        .join("Kimi Code.exe"),
                );
                direct_candidates.push(local.join("Kimi Code").join("Kimi Code.exe"));
                squirrel_bases.push((local.join("Kimi Code"), "Kimi Code.exe"));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("Kimi Code").join("Kimi Code.exe"));
            }
            if let Some(ref pf86) = program_files_x86 {
                direct_candidates.push(pf86.join("Kimi Code").join("Kimi Code.exe"));
            }
        }
        "opencode" => {
            if let Some(ref local) = local_app_data {
                direct_candidates
                    .push(local.join("Programs").join("OpenCode").join("OpenCode.exe"));
                direct_candidates.push(local.join("OpenCode").join("OpenCode.exe"));
                squirrel_bases.push((local.join("OpenCode"), "OpenCode.exe"));
            }
            if let Some(ref pf) = program_files {
                direct_candidates.push(pf.join("OpenCode").join("OpenCode.exe"));
            }
        }
        _ => {}
    }

    for candidate in direct_candidates {
        if candidate.is_file() && is_windows_gui_executable(&candidate) {
            return Some(candidate);
        }
    }
    for (base, exe_name) in squirrel_bases {
        if let Some(found) = find_newest_app_subdir_exe(&base, exe_name) {
            return Some(found);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn is_valid_windows_app_id(app_id: &str) -> bool {
    !app_id.is_empty()
        && app_id.len() <= 256
        && app_id.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '!' | '{' | '}' | '\\')
        })
}

#[cfg(target_os = "windows")]
fn is_plausible_desktop_exe(path: &Path, expected_exe_name: &str) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    is_plausible_desktop_exe_name(file_name, expected_exe_name)
        && path.is_file()
        && is_windows_gui_executable(path)
}

#[cfg(any(target_os = "windows", test))]
fn is_plausible_desktop_exe_name(file_name: &str, expected_exe_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if !lower.ends_with(".exe")
        || lower == "cmd.exe"
        || lower == "powershell.exe"
        || lower.contains("uninstall")
        || lower.contains("unins")
        || lower.contains("update.exe")
        || lower.contains("setup")
        || lower.contains("installer")
    {
        return false;
    }
    let expected_lower = expected_exe_name.to_ascii_lowercase();
    let expected_stem = expected_lower.trim_end_matches(".exe");
    lower == expected_lower
        || lower == format!("{expected_stem} desktop.exe")
        || lower == format!("{expected_stem}-desktop.exe")
        || (expected_lower == "workbuddy.exe" && lower == "workbuddy-app.exe")
        || (expected_lower == "deepseek harness.exe"
            && matches!(lower.as_str(), "deepseek-harness.exe" | "deepseek.exe"))
        || (expected_lower == "dsh next.exe"
            && matches!(
                lower.as_str(),
                "dsh desktop.exe"
                    | "dsh desktop beta.exe"
                    | "dsh-desktop-next.exe"
                    | "dsh-desktop.exe"
                    | "dsh-desktop-beta.exe"
            ))
        || (expected_lower == "kimi code.exe"
            && matches!(lower.as_str(), "kimicode.exe" | "kimi-code.exe"))
}

#[cfg(target_os = "windows")]
fn discover_windows_desktop_via_powershell(
    spec: &WindowsDesktopAppSpec,
) -> Option<WindowsDesktopTarget> {
    let (display_filter, lnk_patterns, exe_name) = match spec.app_id {
        "workbuddy" => (
            "$dn -like '*WorkBuddy*'",
            "@('WorkBuddy*.lnk')",
            "@('WorkBuddy.exe')",
        ),
        "dsh" => (
            "($dn -like '*DeepSeek Harness*' -or $dn -eq 'DeepSeek' -or $dn -like 'DeepSeek Desktop*')",
            "@('DeepSeek*.lnk')",
            "@('DeepSeek Harness.exe')",
        ),
        "dsh-desktop" => (
            "($dn -like '*DSH NEXT*' -or $dn -like '*DSH Desktop*')",
            "@('DSH NEXT*.lnk', 'DSH Desktop*.lnk')",
            "@('DSH NEXT.exe', 'DSH Desktop.exe', 'DSH Desktop Beta.exe')",
        ),
        "codex" => (
            "($dn -like '*OpenAI Codex*' -or $dn -eq 'Codex' -or $dn -like 'Codex Desktop*')",
            "@('Codex*.lnk')",
            "@('Codex.exe')",
        ),
        "kimi" => (
            "($dn -like '*Kimi Code*' -or $dn -like 'KimiCode*')",
            "@('Kimi Code*.lnk', 'KimiCode*.lnk')",
            "@('Kimi Code.exe')",
        ),
        "claude-desktop" => (
            "($dn -eq 'Claude' -or $dn -like 'Claude Desktop*')",
            "@('Claude.lnk', 'Claude Desktop*.lnk')",
            "@('Claude.exe')",
        ),
        "opencode" => (
            "($dn -eq 'OpenCode' -or $dn -like 'OpenCode Desktop*')",
            "@('OpenCode.lnk', 'OpenCode Desktop*.lnk')",
            "@('OpenCode.exe')",
        ),
        _ => return None,
    };

    let msix_block = if !spec.check_start_apps_msix {
        ""
    } else if spec.app_id == "codex" {
        "try {\n\
           $appId = Get-StartApps | Where-Object { $_.AppID -like 'OpenAI.Codex_*!App' -or $_.AppID -like 'OpenAI.Codex_*' } | Sort-Object { if ($_.AppID -like '*!App') { 0 } else { 1 } } | Select-Object -First 1 -ExpandProperty AppID\n\
           if (-not $appId) {\n\
             $pkg = Get-AppxPackage -Name 'OpenAI.Codex' -ErrorAction SilentlyContinue | Select-Object -First 1\n\
             if ($pkg -and $pkg.PackageFamilyName) { $appId = $pkg.PackageFamilyName + '!App' }\n\
           }\n\
           if ($appId) { Write-Output ('APPID:' + $appId) }\n\
         } catch {}\n"
    } else {
        "try {\n\
           $appId = Get-StartApps | Where-Object { $_.AppID -like 'Claude_*' } | Sort-Object { if ($_.AppID -like '*!*') { 0 } else { 1 } } | Select-Object -First 1 -ExpandProperty AppID\n\
           if (-not $appId) {\n\
             $pkg = Get-AppxPackage -Name 'Claude' -ErrorAction SilentlyContinue | Select-Object -First 1\n\
             if ($pkg -and $pkg.PackageFamilyName) {\n\
               $manifestAppId = $null\n\
               try {\n\
                 $m = Get-AppxPackageManifest $pkg -ErrorAction SilentlyContinue\n\
                 $manifestAppId = $m.Package.Applications.Application | Select-Object -First 1 -ExpandProperty Id\n\
               } catch {}\n\
               if (-not $manifestAppId) { $manifestAppId = 'Claude' }\n\
               $appId = $pkg.PackageFamilyName + '!' + $manifestAppId\n\
             }\n\
           }\n\
           if ($appId) { Write-Output ('APPID:' + $appId) }\n\
         } catch {}\n"
    };

    let script = format!(
        "$ProgressPreference = 'SilentlyContinue'\n\
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
         $ErrorActionPreference = 'SilentlyContinue'\n\
         $exeNames = {exe_name}\n\
         $regPaths = @(\n\
           'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\n\
           'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\n\
           'HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'\n\
         )\n\
         foreach ($rp in $regPaths) {{\n\
           foreach ($item in (Get-ItemProperty $rp)) {{\n\
             $dn = [string]$item.DisplayName\n\
             if (-not $dn) {{ continue }}\n\
             if ({display_filter}) {{\n\
               $loc = ([string]$item.InstallLocation).Trim().Trim('\"')\n\
               if ($loc -and (Test-Path -LiteralPath $loc -PathType Container)) {{\n\
                 foreach ($en in $exeNames) {{\n\
                   $cand = Join-Path $loc $en\n\
                   if (Test-Path -LiteralPath $cand -PathType Leaf) {{ Write-Output ('EXE:' + $cand) }}\n\
                   $appDirs = Get-ChildItem -LiteralPath $loc -Directory -Filter 'app-*' -ErrorAction SilentlyContinue | Sort-Object -Descending -Property {{ $core = (($_.Name -replace '^(?i)app-', '') -split '[-+]')[0]; (($core -split '\\.') | ForEach-Object {{ if ($_ -match '^\\d+$') {{ $_.PadLeft(10, '0') }} else {{ $_ }} }}) -join '.' }}, Name\n\
                   foreach ($ad in $appDirs) {{\n\
                     $subCand = Join-Path $ad.FullName $en\n\
                     if (Test-Path -LiteralPath $subCand -PathType Leaf) {{ Write-Output ('EXE:' + $subCand); break }}\n\
                   }}\n\
                 }}\n\
               }}\n\
               if ($item.DisplayIcon) {{\n\
                 $icon = ([string]$item.DisplayIcon).Split(',')[0].Trim().Trim('\"')\n\
                 if ($icon -and (Test-Path -LiteralPath $icon -PathType Leaf) -and $icon.ToLowerInvariant().EndsWith('.exe')) {{\n\
                   Write-Output ('EXE:' + $icon)\n\
                 }}\n\
               }}\n\
             }}\n\
           }}\n\
         }}\n\
         {msix_block}\
         $lnkFiles = @()\n\
         foreach ($d in @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('CommonDesktopDirectory'))) {{\n\
           if ($d -and (Test-Path -LiteralPath $d)) {{\n\
             $lnkFiles += @(Get-ChildItem -LiteralPath $d -Filter '*.lnk' -File -ErrorAction SilentlyContinue)\n\
           }}\n\
         }}\n\
         foreach ($p in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('CommonPrograms'))) {{\n\
           if ($p -and (Test-Path -LiteralPath $p)) {{\n\
             $lnkFiles += @(Get-ChildItem -LiteralPath $p -Filter '*.lnk' -File -Recurse -Depth 2 -ErrorAction SilentlyContinue)\n\
           }}\n\
         }}\n\
         if ($lnkFiles.Count -gt 0) {{\n\
           $ws = New-Object -ComObject WScript.Shell\n\
           $pats = {lnk_patterns}\n\
           foreach ($f in $lnkFiles) {{\n\
             $matched = $false\n\
             foreach ($pat in $pats) {{\n\
               if ($f.Name -like $pat) {{ $matched = $true; break }}\n\
             }}\n\
             if (-not $matched) {{ continue }}\n\
             try {{\n\
               $target = $ws.CreateShortcut($f.FullName).TargetPath\n\
               if ($target -and (Test-Path -LiteralPath $target -PathType Leaf) -and $target.ToLowerInvariant().EndsWith('.exe')) {{\n\
                 Write-Output ('EXE:' + $target)\n\
               }}\n\
             }} catch {{}}\n\
           }}\n\
         }}"
    );

    let output = run_powershell_encoded(&script, HELPER_COMMAND_TIMEOUT)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().map(str::trim) {
        if let Some(exe_str) = line.strip_prefix("EXE:") {
            let path = PathBuf::from(exe_str.trim());
            if is_plausible_desktop_exe(&path, spec.exe_name) && !is_windowsapps_path(&path) {
                let resolved = if spec.app_id == "workbuddy" {
                    resolve_workbuddy_launcher_exe(&path)
                } else {
                    path
                };
                return Some(WindowsDesktopTarget::Exe(resolved));
            }
        } else if let Some(app_id) = line.strip_prefix("APPID:") {
            let trimmed = app_id.trim();
            if is_valid_windows_app_id(trimmed) {
                return Some(WindowsDesktopTarget::AppsFolder(trimmed.to_string()));
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn launch_windows_desktop_target(target: &WindowsDesktopTarget) -> Result<String, String> {
    use std::process::{Command, Stdio};

    match target {
        WindowsDesktopTarget::Exe(exe) => {
            let mut direct = Command::new(exe);
            if let Some(parent) = exe.parent() {
                direct.current_dir(parent);
            }
            direct
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            if direct.spawn().is_ok() {
                return Ok(exe.to_string_lossy().into_owned());
            }

            Command::new(windows_root_exe("explorer.exe"))
                .arg(exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("启动客户端失败: {e}"))?;
            Ok(exe.to_string_lossy().into_owned())
        }
        WindowsDesktopTarget::AppsFolder(app_id) => {
            let uri = format!("shell:AppsFolder\\{app_id}");
            Command::new(windows_root_exe("explorer.exe"))
                .arg(&uri)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("启动桌面应用失败: {e}"))?;
            Ok(uri)
        }
    }
}

#[cfg(target_os = "windows")]
fn restart_and_open_desktop_app(app_id: &str) -> Result<Option<ZhudongAppLaunchResult>, String> {
    let Some(spec) = windows_desktop_spec(app_id) else {
        return Ok(None);
    };

    let running = probe_windows_desktop_running(&spec);
    let restarted = if !running.pids.is_empty() {
        kill_windows_desktop_processes(&running.pids);
        true
    } else {
        false
    };

    let target = running
        .captured_path
        .as_ref()
        .filter(|p| p.is_file() && !is_windowsapps_path(p) && is_windows_gui_executable(p))
        .cloned()
        .map(WindowsDesktopTarget::Exe)
        .or_else(|| find_standard_windows_desktop_exe(spec.app_id).map(WindowsDesktopTarget::Exe))
        .or_else(|| discover_windows_desktop_via_powershell(&spec))
        .or_else(|| {
            running
                .captured_path
                .filter(|p| p.is_file() && is_windows_gui_executable(p))
                .map(WindowsDesktopTarget::Exe)
        });

    let Some(target) = target else {
        if spec.allow_cli_fallback {
            return Ok(None);
        }
        return Err(format!(
            "未检测到本机安装的 {}，请先点击「下载官方安装包」安装后再打开",
            spec.display_name
        ));
    };

    let target_label = launch_windows_desktop_target(&target)?;
    let message = if restarted {
        format!("已重启并打开 {}（最新诛冬配置已生效）", spec.display_name)
    } else {
        format!("已打开 {}（最新诛冬配置已生效）", spec.display_name)
    };

    Ok(Some(ZhudongAppLaunchResult {
        app: app_id.to_string(),
        mode: "desktop".to_string(),
        restarted,
        target_path: Some(target_label),
        message,
    }))
}

#[cfg(target_os = "macos")]
struct MacosDesktopAppSpec {
    display_name: &'static str,
    app_name: &'static str,
    bundle_id: Option<&'static str>,
    allow_cli_fallback: bool,
}

#[cfg(target_os = "macos")]
fn macos_desktop_spec(app_id: &str) -> Option<MacosDesktopAppSpec> {
    match app_id {
        "workbuddy" => Some(MacosDesktopAppSpec {
            display_name: "WorkBuddy",
            app_name: "WorkBuddy",
            bundle_id: Some("com.tencent.workbuddy.mac"),
            allow_cli_fallback: false,
        }),
        "dsh" => Some(MacosDesktopAppSpec {
            display_name: "DeepSeek 桌面端",
            app_name: "DeepSeek Harness",
            bundle_id: Some("com.deepseek.dsh"),
            allow_cli_fallback: true,
        }),
        "dsh-desktop" => Some(MacosDesktopAppSpec {
            display_name: "DSH Desktop",
            app_name: "DSH NEXT",
            bundle_id: Some("ai.deepseek.dsh.desktop.next"),
            allow_cli_fallback: false,
        }),
        "codex" => Some(MacosDesktopAppSpec {
            display_name: "Codex 桌面端",
            app_name: "Codex",
            bundle_id: Some("com.openai.codex"),
            allow_cli_fallback: true,
        }),
        "kimi" => Some(MacosDesktopAppSpec {
            display_name: "Kimi Code 桌面端",
            app_name: "Kimi Code",
            bundle_id: Some("com.kimi.code.desktop"),
            allow_cli_fallback: true,
        }),
        "claude-desktop" => Some(MacosDesktopAppSpec {
            display_name: "Claude Desktop",
            app_name: "Claude",
            bundle_id: Some("com.anthropic.claudefordesktop"),
            allow_cli_fallback: false,
        }),
        "opencode" => Some(MacosDesktopAppSpec {
            display_name: "OpenCode 桌面端",
            app_name: "OpenCode",
            bundle_id: None,
            allow_cli_fallback: true,
        }),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", test))]
fn bytes_contain_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(any(target_os = "macos", test))]
fn is_excluded_macos_bundle_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    raw.starts_with("/Volumes/") || raw.contains("/.Trash/") || raw.contains("/.Trashes/")
}

#[cfg(any(target_os = "macos", test))]
fn escape_posix_ere(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn macos_app_process_pattern(app_name: &str) -> String {
    format!("/{}\\.app/Contents/MacOS/", escape_posix_ere(app_name))
}

#[cfg(any(target_os = "macos", test))]
fn macos_bundle_process_pattern(bundle: &Path) -> String {
    format!(
        "{}/Contents/MacOS/",
        escape_posix_ere(&bundle.to_string_lossy())
    )
}

#[cfg(target_os = "macos")]
fn macos_plist_contains_bundle_id(bundle: &Path, bundle_id: &str) -> bool {
    let plist = bundle.join("Contents").join("Info.plist");
    std::fs::read(&plist).is_ok_and(|bytes| bytes_contain_subslice(&bytes, bundle_id.as_bytes()))
}

#[cfg(target_os = "macos")]
fn macos_pgrep_pattern(pattern: &str) -> bool {
    use std::process::Command;

    let mut cmd = Command::new("/usr/bin/pgrep");
    cmd.args(["-f", pattern]);
    run_helper_command_with_timeout(cmd, Duration::from_secs(3))
        .is_some_and(|out| out.status.success())
}

#[cfg(target_os = "macos")]
fn macos_is_app_running(app_name: &str) -> bool {
    let pattern = macos_app_process_pattern(app_name);
    macos_pgrep_pattern(&pattern)
}

#[cfg(target_os = "macos")]
fn macos_is_bundle_running(bundle: &Path) -> bool {
    let pattern = macos_bundle_process_pattern(bundle);
    macos_pgrep_pattern(&pattern)
}

#[cfg(target_os = "macos")]
fn mdfind_macos_app_bundle(query: &str) -> Option<PathBuf> {
    use std::process::Command;

    let mut cmd = Command::new("/usr/bin/mdfind");
    cmd.arg(query);
    let out = run_helper_command_with_timeout(cmd, Duration::from_secs(4))
        .filter(|out| out.status.success())?;
    for line in String::from_utf8_lossy(&out.stdout).lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let path = PathBuf::from(line);
        if !is_excluded_macos_bundle_path(&path)
            && path.extension().is_some_and(|e| e == "app")
            && path.is_dir()
        {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn find_macos_app_bundle(spec: &MacosDesktopAppSpec) -> Option<PathBuf> {
    let home = crate::config::get_home_dir();

    // OpenAI 官方 Codex.dmg 新版内部包名为 ChatGPT.app（CFBundleIdentifier = com.openai.codex），
    // 优先于旧版 Codex.app 检测；直接读取 Info.plist 原始字节以兼容二进制 plist。
    if spec.bundle_id == Some("com.openai.codex") {
        let mut alt_bundles = vec![PathBuf::from("/Applications/ChatGPT.app")];
        if !home.as_os_str().is_empty() {
            alt_bundles.push(home.join("Applications").join("ChatGPT.app"));
        }
        for candidate in alt_bundles {
            if candidate.is_dir() && macos_plist_contains_bundle_id(&candidate, "com.openai.codex")
            {
                return Some(candidate);
            }
        }
    }

    let system_bundle = PathBuf::from(format!("/Applications/{}.app", spec.app_name));
    if system_bundle.is_dir() {
        return Some(system_bundle);
    }

    if !home.as_os_str().is_empty() {
        let user_bundle = home
            .join("Applications")
            .join(format!("{}.app", spec.app_name));
        if user_bundle.is_dir() {
            return Some(user_bundle);
        }
    }

    // DSH Desktop 包含 DSH NEXT（主推）、DSH Desktop（稳定版）与 DSH Desktop Beta 三个发行通道。
    if spec.bundle_id == Some("ai.deepseek.dsh.desktop.next") {
        for alt_name in ["DSH Desktop", "DSH Desktop Beta"] {
            let sys = PathBuf::from(format!("/Applications/{alt_name}.app"));
            if sys.is_dir() {
                return Some(sys);
            }
            if !home.as_os_str().is_empty() {
                let user = home.join("Applications").join(format!("{alt_name}.app"));
                if user.is_dir() {
                    return Some(user);
                }
            }
        }
        for alt_bundle_id in ["ai.deepseek.dsh.desktop", "ai.deepseek.dsh.desktop.beta"] {
            if let Some(path) =
                mdfind_macos_app_bundle(&format!("kMDItemCFBundleIdentifier == '{alt_bundle_id}'"))
            {
                return Some(path);
            }
        }
    }

    if let Some(bundle_id) = spec.bundle_id {
        if let Some(path) =
            mdfind_macos_app_bundle(&format!("kMDItemCFBundleIdentifier == '{bundle_id}'"))
        {
            return Some(path);
        }
    }

    mdfind_macos_app_bundle(&format!(
        "kMDItemKind == 'Application' && kMDItemFSName == '{}.app'",
        spec.app_name
    ))
}

#[cfg(any(target_os = "macos", test))]
fn escape_applescript_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn macos_wait_for_exit(pattern: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !macos_pgrep_pattern(pattern) {
            return true;
        }
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|r| !r.is_zero())
        else {
            return false;
        };
        std::thread::sleep(remaining.min(Duration::from_millis(150)));
    }
}

#[cfg(target_os = "macos")]
fn macos_quit_and_kill(bundle_id: Option<&str>, quit_app_name: &str, process_pattern: &str) {
    use std::process::Command;

    let script = if let Some(bid) = bundle_id {
        format!(
            "tell application id \"{}\" to quit",
            escape_applescript_string(bid)
        )
    } else {
        format!(
            "tell application \"{}\" to quit",
            escape_applescript_string(quit_app_name)
        )
    };
    let mut quit_cmd = Command::new("/usr/bin/osascript");
    quit_cmd.args(["-e", &script]);
    let _ = run_helper_command_with_timeout(quit_cmd, Duration::from_secs(4));

    if macos_wait_for_exit(process_pattern, Duration::from_secs(3)) {
        return;
    }

    let mut term_cmd = Command::new("/usr/bin/pkill");
    term_cmd.args(["-TERM", "-f", process_pattern]);
    let _ = run_helper_command_with_timeout(term_cmd, Duration::from_secs(3));

    if macos_wait_for_exit(process_pattern, Duration::from_millis(1200)) {
        return;
    }

    let mut kill_cmd = Command::new("/usr/bin/pkill");
    kill_cmd.args(["-KILL", "-f", process_pattern]);
    let _ = run_helper_command_with_timeout(kill_cmd, Duration::from_secs(3));
    let _ = macos_wait_for_exit(process_pattern, Duration::from_millis(800));
}

#[cfg(target_os = "macos")]
fn restart_and_open_desktop_app(app_id: &str) -> Result<Option<ZhudongAppLaunchResult>, String> {
    use std::process::Command;

    let Some(spec) = macos_desktop_spec(app_id) else {
        return Ok(None);
    };

    let bundle_path = find_macos_app_bundle(&spec);
    let bundle_stem = bundle_path
        .as_deref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty());
    let mut candidate_app_names: Vec<&str> = Vec::new();
    if let Some(stem) = bundle_stem {
        candidate_app_names.push(stem);
    }
    if !candidate_app_names.contains(&spec.app_name) {
        candidate_app_names.push(spec.app_name);
    }
    if app_id == "dsh-desktop" {
        for alt in ["DSH Desktop", "DSH Desktop Beta"] {
            if !candidate_app_names.contains(&alt) {
                candidate_app_names.push(alt);
            }
        }
    }

    let (running_pattern, running_app_name) = if let Some(ref bundle) = bundle_path {
        if macos_is_bundle_running(bundle) {
            (Some(macos_bundle_process_pattern(bundle)), bundle_stem)
        } else if let Some(name) = candidate_app_names
            .iter()
            .copied()
            .filter(|name| Some(*name) != bundle_stem)
            .find(|name| macos_is_app_running(name))
        {
            (Some(macos_app_process_pattern(name)), Some(name))
        } else {
            (None, None)
        }
    } else if let Some(name) = candidate_app_names
        .iter()
        .copied()
        .find(|name| macos_is_app_running(name))
    {
        (Some(macos_app_process_pattern(name)), Some(name))
    } else {
        (None, None)
    };

    let effective_app_name = bundle_stem.or(running_app_name).unwrap_or(spec.app_name);
    let was_running = running_pattern.is_some();

    if bundle_path.is_none() && !was_running {
        if spec.allow_cli_fallback {
            return Ok(None);
        }
        return Err(format!(
            "未检测到本机安装的 {}，请先点击「下载官方安装包」安装后再打开",
            spec.display_name
        ));
    }

    let restarted = if let Some(ref pattern) = running_pattern {
        let quit_target = running_app_name.unwrap_or(effective_app_name);
        let quit_bundle_id = if app_id == "dsh-desktop" {
            match quit_target {
                "DSH Desktop" => Some("ai.deepseek.dsh.desktop"),
                "DSH Desktop Beta" => Some("ai.deepseek.dsh.desktop.beta"),
                _ => spec.bundle_id,
            }
        } else {
            spec.bundle_id
        };
        macos_quit_and_kill(quit_bundle_id, quit_target, pattern);
        true
    } else {
        false
    };

    let open_ok = |args: &[&std::ffi::OsStr]| -> bool {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.args(args);
        run_helper_command_with_timeout(cmd, HELPER_COMMAND_TIMEOUT)
            .is_some_and(|out| out.status.success())
    };

    let launched = if let Some(ref bundle) = bundle_path {
        open_ok(&[bundle.as_os_str()])
            || spec.bundle_id.is_some_and(|bundle_id| {
                open_ok(&[std::ffi::OsStr::new("-b"), std::ffi::OsStr::new(bundle_id)])
            })
            || open_ok(&[
                std::ffi::OsStr::new("-a"),
                std::ffi::OsStr::new(effective_app_name),
            ])
    } else if let Some(bundle_id) = spec.bundle_id {
        open_ok(&[std::ffi::OsStr::new("-b"), std::ffi::OsStr::new(bundle_id)])
            || open_ok(&[
                std::ffi::OsStr::new("-a"),
                std::ffi::OsStr::new(effective_app_name),
            ])
    } else {
        open_ok(&[
            std::ffi::OsStr::new("-a"),
            std::ffi::OsStr::new(effective_app_name),
        ])
    };

    if !launched {
        return Err(format!(
            "启动 {} 失败，请确认应用已正确安装",
            spec.display_name
        ));
    }

    let target_label = bundle_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{effective_app_name}.app"));
    let message = if restarted {
        format!("已重启并打开 {}（最新诛冬配置已生效）", spec.display_name)
    } else {
        format!("已打开 {}（最新诛冬配置已生效）", spec.display_name)
    };

    Ok(Some(ZhudongAppLaunchResult {
        app: app_id.to_string(),
        mode: "desktop".to_string(),
        restarted,
        target_path: Some(target_label),
        message,
    }))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn restart_and_open_desktop_app(app_id: &str) -> Result<Option<ZhudongAppLaunchResult>, String> {
    match app_id {
        "opencode" | "dsh" | "codex" | "kimi" => Ok(None),
        "workbuddy" | "dsh-desktop" | "claude-desktop" => Err(format!(
            "Linux 暂不支持自动重启打开 {}，请手动启动桌面客户端",
            desktop_display_name(app_id)
        )),
        _ => Ok(None),
    }
}

/// 快速只读检测本机已安装的官方桌面客户端（WorkBuddy / DeepSeek / DSH Desktop / Codex / Kimi Code / OpenCode / Claude Desktop）。
///
/// 绝不终止运行中进程，也不因仅存在配置目录而误报已安装。
#[cfg(target_os = "windows")]
pub fn detect_desktop_clients() -> ZhudongDesktopClientsStatus {
    let mut status = ZhudongDesktopClientsStatus {
        workbuddy: find_standard_windows_desktop_exe("workbuddy").is_some(),
        dsh: find_standard_windows_desktop_exe("dsh").is_some(),
        dsh_desktop: find_standard_windows_desktop_exe("dsh-desktop").is_some(),
        codex: find_standard_windows_desktop_exe("codex").is_some(),
        kimi: find_standard_windows_desktop_exe("kimi").is_some(),
        opencode: find_standard_windows_desktop_exe("opencode").is_some(),
        claude_desktop: find_standard_windows_desktop_exe("claude-desktop").is_some(),
    };

    if status.workbuddy
        && status.dsh
        && status.dsh_desktop
        && status.codex
        && status.kimi
        && status.opencode
        && status.claude_desktop
    {
        return status;
    }
    if crate::config::test_home_override().is_some() {
        return status;
    }

    // 仅启动一次 PowerShell，统一探测用户自定义安装目录（运行中进程 / MSIX / 注册表 / 快捷方式）。
    let mut prefound = String::new();
    for (id, already) in [
        ("workbuddy", status.workbuddy),
        ("dsh", status.dsh),
        ("dsh-desktop", status.dsh_desktop),
        ("codex", status.codex),
        ("kimi", status.kimi),
        ("opencode", status.opencode),
        ("claude-desktop", status.claude_desktop),
    ] {
        if already {
            prefound.push_str(&format!("$found['{id}'] = $true\n"));
        }
    }

    const DETECT_SCRIPT_HEAD: &str = "\
$ProgressPreference = 'SilentlyContinue'\n\
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
$ErrorActionPreference = 'SilentlyContinue'\n\
$found = @{}\n";

    const DETECT_SCRIPT_BODY: &str = "\
$procRules = @(\n\
  @{ id = 'workbuddy'; names = @('WorkBuddy', 'WorkBuddy-app'); requirePath = $false },\n\
  @{ id = 'dsh'; names = @('DeepSeek Harness'); requirePath = $false },\n\
  @{ id = 'dsh-desktop'; names = @('DSH NEXT', 'DSH Desktop', 'DSH Desktop Beta'); requirePath = $false },\n\
  @{ id = 'codex'; names = @('Codex'); requirePath = $true },\n\
  @{ id = 'kimi'; names = @('Kimi Code'); requirePath = $false },\n\
  @{ id = 'opencode'; names = @('OpenCode'); requirePath = $true },\n\
  @{ id = 'claude-desktop'; names = @('Claude'); requirePath = $true }\n\
)\n\
foreach ($rule in $procRules) {\n\
  $rid = $rule.id\n\
  if ($found[$rid]) { continue }\n\
  foreach ($pname in $rule.names) {\n\
    foreach ($p in @(Get-Process -Name $pname -ErrorAction SilentlyContinue)) {\n\
      $pp = ''\n\
      try { if ($p.Path) { $pp = [string]$p.Path } } catch {}\n\
      if ($pp) {\n\
        Write-Output ('PROC:' + $rid + ':' + $pp)\n\
      } elseif (-not $rule.requirePath) {\n\
        $found[$rid] = $true\n\
        Write-Output ('FOUND:' + $rid)\n\
        break\n\
      }\n\
    }\n\
    if ($found[$rid]) { break }\n\
  }\n\
}\n\
if (-not $found['codex']) {\n\
  foreach ($p in @(Get-Process -Name 'ChatGPT' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path -like '*OpenAI.Codex*' })) {\n\
    Write-Output ('PROC:codex:' + [string]$p.Path)\n\
  }\n\
}\n\
if (-not $found['claude-desktop'] -or -not $found['codex']) {\n\
  try {\n\
    $startApps = @(Get-StartApps)\n\
    if (-not $found['claude-desktop']) {\n\
      $claudeAppId = $startApps | Where-Object { $_.AppID -like 'Claude_*' } | Sort-Object { if ($_.AppID -like '*!*') { 0 } else { 1 } } | Select-Object -First 1 -ExpandProperty AppID\n\
      if ($claudeAppId) { $found['claude-desktop'] = $true; Write-Output 'FOUND:claude-desktop' }\n\
    }\n\
    if (-not $found['codex']) {\n\
      $codexAppId = $startApps | Where-Object { $_.AppID -like 'OpenAI.Codex_*!App' -or $_.AppID -like 'OpenAI.Codex_*' } | Sort-Object { if ($_.AppID -like '*!App') { 0 } else { 1 } } | Select-Object -First 1 -ExpandProperty AppID\n\
      if ($codexAppId) { $found['codex'] = $true; Write-Output 'FOUND:codex' }\n\
    }\n\
  } catch {}\n\
}\n\
if (-not $found['claude-desktop']) {\n\
  try {\n\
    if (@(Get-AppxPackage -Name 'Claude' -ErrorAction SilentlyContinue).Count -gt 0) { $found['claude-desktop'] = $true; Write-Output 'FOUND:claude-desktop' }\n\
  } catch {}\n\
}\n\
if (-not $found['codex']) {\n\
  try {\n\
    if (@(Get-AppxPackage -Name 'OpenAI.Codex' -ErrorAction SilentlyContinue).Count -gt 0) { $found['codex'] = $true; Write-Output 'FOUND:codex' }\n\
  } catch {}\n\
}\n\
$exeMap = @{\n\
  'workbuddy' = @('WorkBuddy.exe', 'WorkBuddy-app.exe');\n\
  'dsh' = @('DeepSeek Harness.exe');\n\
  'dsh-desktop' = @('DSH NEXT.exe', 'DSH Desktop.exe', 'DSH Desktop Beta.exe');\n\
  'codex' = @('Codex.exe');\n\
  'kimi' = @('Kimi Code.exe');\n\
  'opencode' = @('OpenCode.exe');\n\
  'claude-desktop' = @('Claude.exe')\n\
}\n\
$regPaths = @(\n\
  'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\n\
  'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\n\
  'HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'\n\
)\n\
foreach ($rp in $regPaths) {\n\
  foreach ($item in (Get-ItemProperty $rp)) {\n\
    $dn = [string]$item.DisplayName\n\
    if (-not $dn) { continue }\n\
    $regId = $null\n\
    if (-not $found['workbuddy'] -and ($dn -like '*WorkBuddy*')) { $regId = 'workbuddy' }\n\
    elseif (-not $found['dsh'] -and ($dn -like '*DeepSeek Harness*' -or $dn -eq 'DeepSeek' -or $dn -like 'DeepSeek Desktop*')) { $regId = 'dsh' }\n\
    elseif (-not $found['dsh-desktop'] -and ($dn -like '*DSH NEXT*' -or $dn -like '*DSH Desktop*')) { $regId = 'dsh-desktop' }\n\
    elseif (-not $found['codex'] -and ($dn -like '*OpenAI Codex*' -or $dn -eq 'Codex' -or $dn -like 'Codex Desktop*')) { $regId = 'codex' }\n\
    elseif (-not $found['kimi'] -and ($dn -like '*Kimi Code*' -or $dn -like 'KimiCode*')) { $regId = 'kimi' }\n\
    elseif (-not $found['opencode'] -and ($dn -eq 'OpenCode' -or $dn -like 'OpenCode Desktop*')) { $regId = 'opencode' }\n\
    elseif (-not $found['claude-desktop'] -and ($dn -eq 'Claude' -or $dn -like 'Claude Desktop*')) { $regId = 'claude-desktop' }\n\
    if (-not $regId) { continue }\n\
    $loc = ([string]$item.InstallLocation).Trim().Trim('\"')\n\
    if ($loc -and (Test-Path -LiteralPath $loc -PathType Container)) {\n\
      foreach ($en in $exeMap[$regId]) {\n\
        $cand = Join-Path $loc $en\n\
        if (Test-Path -LiteralPath $cand -PathType Leaf) { Write-Output ('EXE:' + $regId + ':' + $cand) }\n\
        $appDirs = Get-ChildItem -LiteralPath $loc -Directory -Filter 'app-*' -ErrorAction SilentlyContinue | Sort-Object -Descending -Property { $core = (($_.Name -replace '^(?i)app-', '') -split '[-+]')[0]; (($core -split '\\.') | ForEach-Object { if ($_ -match '^\\d+$') { $_.PadLeft(10, '0') } else { $_ } }) -join '.' }, Name\n\
        foreach ($ad in $appDirs) {\n\
          $subCand = Join-Path $ad.FullName $en\n\
          if (Test-Path -LiteralPath $subCand -PathType Leaf) { Write-Output ('EXE:' + $regId + ':' + $subCand); break }\n\
        }\n\
      }\n\
    }\n\
    if ($item.DisplayIcon) {\n\
      $icon = ([string]$item.DisplayIcon).Split(',')[0].Trim().Trim('\"')\n\
      if ($icon -and (Test-Path -LiteralPath $icon -PathType Leaf) -and $icon.ToLowerInvariant().EndsWith('.exe')) {\n\
        Write-Output ('EXE:' + $regId + ':' + $icon)\n\
      }\n\
    }\n\
  }\n\
}\n\
$lnkRules = @(\n\
  @{ id = 'workbuddy'; pats = @('WorkBuddy*.lnk') },\n\
  @{ id = 'dsh'; pats = @('DeepSeek*.lnk') },\n\
  @{ id = 'dsh-desktop'; pats = @('DSH NEXT*.lnk', 'DSH Desktop*.lnk') },\n\
  @{ id = 'codex'; pats = @('Codex*.lnk') },\n\
  @{ id = 'kimi'; pats = @('Kimi Code*.lnk', 'KimiCode*.lnk') },\n\
  @{ id = 'opencode'; pats = @('OpenCode.lnk', 'OpenCode Desktop*.lnk') },\n\
  @{ id = 'claude-desktop'; pats = @('Claude.lnk', 'Claude Desktop*.lnk') }\n\
)\n\
$activeRules = @($lnkRules | Where-Object { -not $found[$_.id] })\n\
if ($activeRules.Count -gt 0) {\n\
  $lnkFiles = @()\n\
  foreach ($d in @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('CommonDesktopDirectory'))) {\n\
    if ($d -and (Test-Path -LiteralPath $d)) {\n\
      $lnkFiles += @(Get-ChildItem -LiteralPath $d -Filter '*.lnk' -File -ErrorAction SilentlyContinue)\n\
    }\n\
  }\n\
  foreach ($p in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('CommonPrograms'))) {\n\
    if ($p -and (Test-Path -LiteralPath $p)) {\n\
      $lnkFiles += @(Get-ChildItem -LiteralPath $p -Filter '*.lnk' -File -Recurse -Depth 2 -ErrorAction SilentlyContinue)\n\
    }\n\
  }\n\
  if ($lnkFiles.Count -gt 0) {\n\
    $ws = New-Object -ComObject WScript.Shell\n\
    foreach ($f in $lnkFiles) {\n\
      $fname = $f.Name\n\
      foreach ($rule in $activeRules) {\n\
        $matched = $false\n\
        foreach ($pat in $rule.pats) {\n\
          if ($fname -like $pat) { $matched = $true; break }\n\
        }\n\
        if (-not $matched) { continue }\n\
        try {\n\
          $target = $ws.CreateShortcut($f.FullName).TargetPath\n\
          if ($target -and (Test-Path -LiteralPath $target -PathType Leaf) -and $target.ToLowerInvariant().EndsWith('.exe')) {\n\
            Write-Output ('LNK:' + $rule.id + ':' + $target)\n\
          }\n\
        } catch {}\n\
      }\n\
    }\n\
  }\n\
}";

    let script = format!("{DETECT_SCRIPT_HEAD}{prefound}{DETECT_SCRIPT_BODY}");

    if let Some(output) = run_powershell_encoded(&script, HELPER_COMMAND_TIMEOUT) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines().map(str::trim) {
            if let Some(found_id) = line.strip_prefix("FOUND:") {
                match found_id.trim() {
                    "workbuddy" => status.workbuddy = true,
                    "dsh" => status.dsh = true,
                    "dsh-desktop" => status.dsh_desktop = true,
                    "codex" => status.codex = true,
                    "kimi" => status.kimi = true,
                    "opencode" => status.opencode = true,
                    "claude-desktop" => status.claude_desktop = true,
                    _ => {}
                }
            } else if let Some((app_id, proc_path)) = line
                .strip_prefix("PROC:")
                .and_then(|rest| rest.split_once(':'))
            {
                let path = Path::new(proc_path.trim());
                if is_windows_gui_executable(path) {
                    match app_id.trim() {
                        "workbuddy" => status.workbuddy = true,
                        "dsh" => status.dsh = true,
                        "dsh-desktop" => status.dsh_desktop = true,
                        "codex" => status.codex = true,
                        "kimi" => status.kimi = true,
                        "opencode" => status.opencode = true,
                        "claude-desktop" => status.claude_desktop = true,
                        _ => {}
                    }
                }
            } else if let Some((app_id, exe_path)) = line
                .strip_prefix("EXE:")
                .or_else(|| line.strip_prefix("LNK:"))
                .and_then(|rest| rest.split_once(':'))
            {
                let path = Path::new(exe_path.trim());
                match app_id.trim() {
                    "workbuddy" if is_plausible_desktop_exe(path, "WorkBuddy.exe") => {
                        status.workbuddy = true;
                    }
                    "dsh" if is_plausible_desktop_exe(path, "DeepSeek Harness.exe") => {
                        status.dsh = true;
                    }
                    "dsh-desktop" if is_plausible_desktop_exe(path, "DSH NEXT.exe") => {
                        status.dsh_desktop = true;
                    }
                    "codex" if is_plausible_desktop_exe(path, "Codex.exe") => {
                        status.codex = true;
                    }
                    "kimi" if is_plausible_desktop_exe(path, "Kimi Code.exe") => {
                        status.kimi = true;
                    }
                    "opencode" if is_plausible_desktop_exe(path, "OpenCode.exe") => {
                        status.opencode = true;
                    }
                    "claude-desktop" if is_plausible_desktop_exe(path, "Claude.exe") => {
                        status.claude_desktop = true;
                    }
                    _ => {}
                }
            }
        }
    }

    status
}

/// 快速只读检测本机已安装的官方桌面客户端（macOS）。
#[cfg(target_os = "macos")]
pub fn detect_desktop_clients() -> ZhudongDesktopClientsStatus {
    let probe = |app_id: &str| -> bool {
        let Some(spec) = macos_desktop_spec(app_id) else {
            return false;
        };
        if find_macos_app_bundle(&spec).is_some() || macos_is_app_running(spec.app_name) {
            return true;
        }
        if app_id == "dsh-desktop" {
            return macos_is_app_running("DSH Desktop") || macos_is_app_running("DSH Desktop Beta");
        }
        false
    };
    ZhudongDesktopClientsStatus {
        workbuddy: probe("workbuddy"),
        dsh: probe("dsh"),
        dsh_desktop: probe("dsh-desktop"),
        codex: probe("codex"),
        kimi: probe("kimi"),
        opencode: probe("opencode"),
        claude_desktop: probe("claude-desktop"),
    }
}

/// 快速只读检测本机已安装的官方桌面客户端（Linux）。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn detect_desktop_clients() -> ZhudongDesktopClientsStatus {
    let opencode_desktop = Path::new("/usr/bin/opencode-desktop").is_file()
        || Path::new("/usr/local/bin/opencode-desktop").is_file();
    let dsh_desktop = Path::new("/usr/bin/dsh-desktop-next").is_file()
        || Path::new("/usr/local/bin/dsh-desktop-next").is_file()
        || Path::new("/usr/bin/dsh-desktop").is_file()
        || Path::new("/usr/local/bin/dsh-desktop").is_file();
    ZhudongDesktopClientsStatus {
        workbuddy: false,
        dsh: false,
        dsh_desktop,
        codex: false,
        kimi: false,
        opencode: opencode_desktop,
        claude_desktop: false,
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn run_helper_command_with_timeout(
    mut cmd: std::process::Command,
    timeout: Duration,
) -> Option<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = stdout_pipe.map(|pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_HELPER_OUTPUT_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = stderr_pipe.map(|pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_HELPER_OUTPUT_BYTES).read_to_end(&mut buf);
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
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(stdout_handle);
                    drop(stderr_handle);
                    return None;
                };
                std::thread::sleep(remaining.min(Duration::from_millis(40)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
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
    Some(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

// ============================================================================
// 二、官方桌面端安装包自动流式下载与交互式安装向导启动
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedInstallerSpec {
    display_name: &'static str,
    version: Option<String>,
    url: String,
    filename: String,
    expected_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WorkBuddyUpdateMeta {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha256hash: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KimiLatestFile {
    #[serde(default)]
    url: String,
}

#[derive(Debug, Deserialize)]
struct KimiLatestMeta {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    files: Vec<KimiLatestFile>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseMeta {
    #[serde(default)]
    tag_name: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

fn emit_installer_progress(
    app: &AppHandle,
    app_id: &str,
    stage: &str,
    line: impl Into<String>,
    percent: Option<u8>,
) {
    let _ = app.emit(
        INSTALLER_PROGRESS_EVENT,
        ZhudongInstallerProgressPayload {
            app: app_id.to_string(),
            stage: stage.to_string(),
            line: line.into(),
            percent,
        },
    );
}

/// 自动下载指定桌面端应用的官方安装包，并在校验后启动交互式安装向导。
pub async fn download_and_launch_installer(
    app: AppHandle,
    app_id: &str,
) -> Result<ZhudongInstallerResult, String> {
    let normalized = app_id.trim().to_ascii_lowercase();
    let _flight_guard = acquire_installer_flight(&normalized)?;

    match download_and_launch_installer_inner(&app, &normalized).await {
        Ok(result) => Ok(result),
        Err(err) => {
            emit_installer_progress(&app, &normalized, "error", err.clone(), None);
            Err(err)
        }
    }
}

async fn download_and_launch_installer_inner(
    app: &AppHandle,
    app_id: &str,
) -> Result<ZhudongInstallerResult, String> {
    if !matches!(
        app_id,
        "workbuddy" | "dsh" | "dsh-desktop" | "codex" | "kimi" | "claude-desktop" | "opencode"
    ) {
        return Err(
            "该工具暂未提供官方桌面安装包，请前往客户端安装中心展开更多开发者工具安装".to_string(),
        );
    }

    emit_installer_progress(
        app,
        app_id,
        "resolving",
        "正在获取官方最新安装包地址 (5%)...",
        Some(5),
    );

    let spec = match app_id {
        "workbuddy" => resolve_workbuddy_installer().await?,
        "dsh-desktop" => resolve_dsh_desktop_installer().await?,
        "kimi" => resolve_kimi_installer().await?,
        "dsh" => {
            let s = static_installer_spec("dsh", std::env::consts::OS, std::env::consts::ARCH)?;
            validate_dsh_download_url(&s.url)?;
            s
        }
        "codex" => {
            let s = static_installer_spec("codex", std::env::consts::OS, std::env::consts::ARCH)?;
            validate_codex_download_url(&s.url)?;
            s
        }
        _ => static_installer_spec(app_id, std::env::consts::OS, std::env::consts::ARCH)?,
    };

    let download_dir = tokio::task::spawn_blocking(resolve_installer_download_dir)
        .await
        .map_err(|e| format!("准备下载目录任务失败: {e}"))??;

    let part_path = download_dir.join(format!("{}.part", spec.filename));
    let actual_sha256 = match stream_download_installer(app, app_id, &spec, &part_path).await {
        Ok(hash) => hash,
        Err(err) => {
            let _ = std::fs::remove_file(&part_path);
            return Err(err);
        }
    };

    emit_installer_progress(
        app,
        app_id,
        "verifying",
        format!("正在校验 {} 安装包完整性...", spec.display_name),
        Some(94),
    );

    if spec
        .expected_sha256
        .as_deref()
        .is_some_and(|expected| !actual_sha256.eq_ignore_ascii_case(expected))
    {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!(
            "{} 安装包 SHA-256 校验失败，已自动清理受损文件，请重试",
            spec.display_name
        ));
    }

    let final_path = finalize_installer_file(download_dir, &spec.filename, part_path).await?;

    #[cfg(target_os = "windows")]
    if is_msix_installer_path(&final_path) {
        emit_installer_progress(
            app,
            app_id,
            "launching",
            format!("正在通过 Windows 原生包管理器安装 {}...", spec.display_name),
            Some(95),
        );
        install_windows_msix_package(app, app_id, spec.display_name, &final_path).await?;
        let message = if app_id == "codex" {
            "已完成 Codex 桌面端安装！现在可以直接点击「重启并打开」启动（开始菜单中显示为 ChatGPT / Codex）"
                .to_string()
        } else {
            format!(
                "已完成 {} 安装，现在可以直接点击「重启并打开」启动",
                spec.display_name
            )
        };
        emit_installer_progress(app, app_id, "done", message.clone(), Some(100));
        return Ok(ZhudongInstallerResult {
            app: app_id.to_string(),
            version: spec.version,
            installer_path: final_path.to_string_lossy().into_owned(),
            launched: true,
            message,
        });
    }

    emit_installer_progress(
        app,
        app_id,
        "launching",
        format!("正在启动 {} 安装向导...", spec.display_name),
        Some(98),
    );

    let launch_path = final_path.clone();
    tokio::task::spawn_blocking(move || launch_installer_file(&launch_path))
        .await
        .map_err(|e| format!("启动安装向导任务失败: {e}"))??;

    let message = format!(
        "已启动 {} 安装向导，请在弹出的窗口中自选安装位置完成安装",
        spec.display_name
    );
    emit_installer_progress(app, app_id, "done", message.clone(), Some(100));

    Ok(ZhudongInstallerResult {
        app: app_id.to_string(),
        version: spec.version,
        installer_path: final_path.to_string_lossy().into_owned(),
        launched: true,
        message,
    })
}

fn workbuddy_platform_param(os: &str, arch: &str) -> Result<&'static str, String> {
    match (os, arch) {
        ("windows", _) => Ok("workbuddy-win32-x64-user"),
        ("macos", "aarch64") => Ok("workbuddy-darwin-arm64"),
        ("macos", "x86_64") => Ok("workbuddy-darwin-x64"),
        ("linux", _) => {
            Err("Linux 暂不支持自动安装包，请前往 https://www.workbuddy.cn 下载".to_string())
        }
        _ => Err(format!(
            "当前系统 ({os}/{arch}) 暂不支持 WorkBuddy 自动安装包，请前往 https://www.workbuddy.cn 下载"
        )),
    }
}

/// 严格校验 WorkBuddy 下载地址：仅允许 `https://` 且域名必须为
/// `codebuddy.cn` / `*.codebuddy.cn`、`workbuddy.cn` / `*.workbuddy.cn` 或 `myqcloud.com` / `*.myqcloud.com`。
fn validate_workbuddy_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("WorkBuddy 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("WorkBuddy 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("WorkBuddy 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("WorkBuddy 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "codebuddy.cn"
        || host.ends_with(".codebuddy.cn")
        || host == "workbuddy.cn"
        || host.ends_with(".workbuddy.cn")
        || host == "myqcloud.com"
        || host.ends_with(".myqcloud.com");
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 WorkBuddy 安装包: {host}"));
    }
    Ok(parsed)
}

/// 严格校验 DeepSeek 桌面端下载地址：仅允许 `https://` 且域名必须为
/// `deepseek.com` / `*.deepseek.com` 或 `myqcloud.com` / `*.myqcloud.com`。
fn validate_dsh_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("DeepSeek 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("DeepSeek 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("DeepSeek 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("DeepSeek 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "deepseek.com"
        || host.ends_with(".deepseek.com")
        || host == "myqcloud.com"
        || host.ends_with(".myqcloud.com");
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 DeepSeek 安装包: {host}"));
    }
    Ok(parsed)
}

/// 严格校验 OpenAI Codex 桌面端下载地址：仅允许 `https://` 且域名必须为
/// `oaistatic.com` / `*.oaistatic.com`、`openai.com` / `*.openai.com` 或 `chatgpt.com` / `*.chatgpt.com`。
fn validate_codex_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Codex 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Codex 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Codex 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("Codex 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "oaistatic.com"
        || host.ends_with(".oaistatic.com")
        || host == "openai.com"
        || host.ends_with(".openai.com")
        || host == "chatgpt.com"
        || host.ends_with(".chatgpt.com");
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 Codex 安装包: {host}"));
    }
    Ok(parsed)
}

/// 严格校验 Kimi Code 桌面端下载地址：仅允许 `https://` 且域名必须为
/// `kimi.com` / `*.kimi.com`、`kimi.ai` / `*.kimi.ai` 或 GitHub 官方发布域名。
fn validate_kimi_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Kimi Code 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Kimi Code 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Kimi Code 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("Kimi Code 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "kimi.com"
        || host.ends_with(".kimi.com")
        || host == "kimi.ai"
        || host.ends_with(".kimi.ai")
        || host == "github.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com";
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 Kimi Code 安装包: {host}"));
    }
    Ok(parsed)
}

fn kimi_latest_yaml_filename(os: &str) -> Result<&'static str, String> {
    match os {
        "windows" => Ok("latest.yml"),
        "macos" => Ok("latest-mac.yml"),
        _ => Err(
            "Linux 请前往 https://github.com/MoonshotAI/kimi-code/releases 下载对应格式安装包"
                .to_string(),
        ),
    }
}

fn parse_kimi_latest_yaml(
    body: &str,
    base_url: &str,
    os: &str,
    arch: &str,
) -> Result<ResolvedInstallerSpec, String> {
    let meta: KimiLatestMeta =
        serde_yaml::from_str(body).map_err(|e| format!("解析 Kimi Code 更新清单失败: {e}"))?;
    let mut candidates: Vec<&str> = meta
        .files
        .iter()
        .map(|f| f.url.trim())
        .filter(|u| !u.is_empty())
        .collect();
    if let Some(p) = meta
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !candidates.contains(s))
    {
        candidates.push(p);
    }

    let picked = match (os, arch) {
        ("windows", _) => candidates
            .iter()
            .copied()
            .find(|u| u.to_ascii_lowercase().ends_with(".exe")),
        ("macos", "aarch64") => candidates
            .iter()
            .copied()
            .find(|u| {
                let lower = u.to_ascii_lowercase();
                lower.ends_with(".dmg") && lower.contains("arm64")
            })
            .or_else(|| {
                candidates
                    .iter()
                    .copied()
                    .find(|u| u.to_ascii_lowercase().ends_with(".dmg"))
            }),
        ("macos", _) => candidates
            .iter()
            .copied()
            .find(|u| {
                let lower = u.to_ascii_lowercase();
                lower.ends_with(".dmg") && (lower.contains("x64") || lower.contains("x86_64"))
            })
            .or_else(|| {
                candidates
                    .iter()
                    .copied()
                    .find(|u| u.to_ascii_lowercase().ends_with(".dmg"))
            }),
        _ => None,
    }
    .ok_or_else(|| "未在官方更新清单中找到匹配当前系统的 Kimi Code 安装包".to_string())?;

    let full_url = if picked.starts_with("https://") || picked.starts_with("http://") {
        picked.to_string()
    } else {
        let base =
            url::Url::parse(base_url).map_err(|e| format!("Kimi Code 更新基地址无效: {e}"))?;
        base.join(picked)
            .map_err(|e| format!("拼接 Kimi Code 下载地址失败: {e}"))?
            .to_string()
    };
    let parsed_url = validate_kimi_download_url(&full_url)?;

    let version = meta
        .version
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let safe_ver = sanitize_version_for_filename(version.as_deref());
    let ext = infer_installer_extension(&parsed_url, os);
    let filename = match (os, arch) {
        ("windows", _) => format!("KimiCode-Desktop-Setup-{safe_ver}.{ext}"),
        ("macos", "aarch64") => format!("KimiCode-Desktop-{safe_ver}-arm64.{ext}"),
        ("macos", _) => format!("KimiCode-Desktop-{safe_ver}-x64.{ext}"),
        _ => format!("KimiCode-Desktop-{safe_ver}.{ext}"),
    };

    Ok(ResolvedInstallerSpec {
        display_name: "Kimi Code 桌面端",
        version,
        url: parsed_url.to_string(),
        filename,
        expected_sha256: None,
    })
}

/// 严格校验 Claude Desktop 下载地址：仅允许 `https://` 且域名必须为
/// `storage.googleapis.com`、`claude.ai` / `*.claude.ai` 或 `anthropic.com` / `*.anthropic.com`。
fn validate_claude_desktop_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed =
        url::Url::parse(trimmed).map_err(|e| format!("Claude Desktop 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Claude Desktop 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Claude Desktop 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("Claude Desktop 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "storage.googleapis.com"
        || host == "claude.ai"
        || host.ends_with(".claude.ai")
        || host == "anthropic.com"
        || host.ends_with(".anthropic.com");
    if !allowed {
        return Err(format!(
            "拒绝从非官方域名下载 Claude Desktop 安装包: {host}"
        ));
    }
    Ok(parsed)
}

/// 严格校验 OpenCode 桌面端下载地址：仅允许 `https://` 且域名必须为
/// GitHub 官方发布域名或 `opencode.ai` / `*.opencode.ai`。
fn validate_opencode_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("OpenCode 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("OpenCode 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("OpenCode 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("OpenCode 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "github.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com"
        || host == "opencode.ai"
        || host.ends_with(".opencode.ai");
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 OpenCode 安装包: {host}"));
    }
    Ok(parsed)
}

/// 按应用 ID 统一校验安装包初始地址与每次重定向目标地址，防止开放重定向逃逸官方白名单。
fn validate_installer_download_url(app_id: &str, raw_url: &str) -> Result<url::Url, String> {
    match app_id {
        "workbuddy" => validate_workbuddy_download_url(raw_url),
        "dsh" => validate_dsh_download_url(raw_url),
        "dsh-desktop" => validate_dsh_desktop_download_url(raw_url),
        "codex" => validate_codex_download_url(raw_url),
        "kimi" => validate_kimi_download_url(raw_url),
        "claude-desktop" => validate_claude_desktop_download_url(raw_url),
        "opencode" => validate_opencode_download_url(raw_url),
        _ => Err(format!("不支持从未知应用下载安装包: {app_id}")),
    }
}

async fn read_bounded_utf8_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<String, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("{label}体积超过安全上限（{len} 字节）"));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|err| format!("读取{label}失败: {err}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label}体积超过安全上限（>{max_bytes} 字节）"));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|err| format!("{label}编码无效: {err}"))
}

async fn resolve_kimi_installer() -> Result<ResolvedInstallerSpec, String> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let yaml_file = kimi_latest_yaml_filename(os)?;
    let client = crate::proxy::http_client::https_only()?;
    let mut last_error = String::new();

    for base in KIMI_UPDATE_BASE_URLS {
        let query_url = format!("{base}{yaml_file}");
        let resp = match client
            .get(&query_url)
            .timeout(METADATA_TIMEOUT)
            .header(ACCEPT, "text/yaml, text/plain, */*")
            .header(ACCEPT_ENCODING, "identity")
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                log::warn!("[app_launcher] 请求 Kimi Code 更新源 {query_url} 失败: {err}");
                last_error = format!("请求官方更新接口失败: {err}");
                continue;
            }
        };

        let resp = match resp.error_for_status() {
            Ok(resp) => resp,
            Err(err) => {
                log::warn!("[app_launcher] Kimi Code 更新源 {query_url} 返回异常状态: {err}");
                last_error = format!("官方更新接口状态异常: {err}");
                continue;
            }
        };

        let body = match read_bounded_utf8_body(resp, MAX_INSTALLER_METADATA_BYTES, "官方更新响应")
            .await
        {
            Ok(body) => body,
            Err(err) => {
                last_error = err;
                continue;
            }
        };

        match parse_kimi_latest_yaml(&body, base, os, arch) {
            Ok(spec) => return Ok(spec),
            Err(err) => {
                last_error = err;
                continue;
            }
        }
    }

    Err(format!(
        "获取 Kimi Code 官方安装包地址失败: {}",
        if last_error.is_empty() {
            "请检查网络连接后重试".to_string()
        } else {
            last_error
        }
    ))
}

/// 严格校验 DSH Desktop 下载地址：仅允许 `https://` 且域名必须为
/// `dshdesktop.cn` / `*.dshdesktop.cn`、`modelscope.cn` / `*.modelscope.cn` 或 GitHub 官方发布域名。
fn validate_dsh_desktop_download_url(raw_url: &str) -> Result<url::Url, String> {
    let trimmed = raw_url.trim();
    let parsed =
        url::Url::parse(trimmed).map_err(|e| format!("DSH Desktop 安装包地址无效: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("DSH Desktop 安装包地址必须使用 https:// 协议".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("DSH Desktop 安装包地址禁止包含凭据".to_string());
    }
    let Some(url::Host::Domain(domain)) = parsed.host() else {
        return Err("DSH Desktop 安装包地址必须使用受信任的官方域名".to_string());
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    let allowed = host == "dshdesktop.cn"
        || host.ends_with(".dshdesktop.cn")
        || host == "modelscope.cn"
        || host.ends_with(".modelscope.cn")
        || host == "github.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com";
    if !allowed {
        return Err(format!("拒绝从非官方域名下载 DSH Desktop 安装包: {host}"));
    }
    Ok(parsed)
}

fn dsh_desktop_web_download_url(os: &str, arch: &str) -> Result<String, String> {
    match (os, arch) {
        ("windows", _) => Ok(format!(
            "{DSH_DESKTOP_WEB_DOWNLOAD_BASE}windows?fromweb=1&channel=next"
        )),
        ("macos", "aarch64") => Ok(format!(
            "{DSH_DESKTOP_WEB_DOWNLOAD_BASE}mac?fromweb=1&channel=next&arch=arm64"
        )),
        ("macos", _) => Ok(format!(
            "{DSH_DESKTOP_WEB_DOWNLOAD_BASE}mac?fromweb=1&channel=next&arch=x64"
        )),
        _ => Err(
            "Linux 请前往 https://github.com/anywhere-labs/dsh-desktop/releases 下载 .deb 或 .AppImage 安装包"
                .to_string(),
        ),
    }
}

fn infer_dsh_desktop_version_from_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    for prefix in [
        "DSH-NEXT-",
        "DSH-Desktop-Beta-",
        "DSH-Desktop-",
        "DSH%20Desktop-",
        "DSH Desktop-",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            for marker in [
                "-x64-Setup.",
                "-arm64-Setup.",
                "-arm64.dmg",
                "-x64.dmg",
                "-universal.dmg",
            ] {
                if let Some(idx) = rest.find(marker) {
                    let ver = rest[..idx].trim();
                    if !ver.is_empty() {
                        return Some(ver.to_string());
                    }
                }
            }
        }
    }
    None
}

fn parse_dsh_desktop_spec_from_url(
    raw_url: &str,
    os: &str,
    arch: &str,
) -> Result<ResolvedInstallerSpec, String> {
    let parsed = validate_dsh_desktop_download_url(raw_url)?;
    let last_segment = parsed
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or_default();
    let version = infer_dsh_desktop_version_from_name(last_segment);
    let safe_ver = sanitize_version_for_filename(version.as_deref());
    let ext = infer_installer_extension(&parsed, os);
    let arch_tag = if arch == "aarch64" { "arm64" } else { "x64" };
    let filename = match os {
        "windows" => format!("DSH-Desktop-{safe_ver}-{arch_tag}-Setup.{ext}"),
        "macos" => format!("DSH-Desktop-{safe_ver}-{arch_tag}.{ext}"),
        _ => format!("DSH-Desktop-{safe_ver}.{ext}"),
    };
    Ok(ResolvedInstallerSpec {
        display_name: "DSH Desktop",
        version,
        url: parsed.to_string(),
        filename,
        expected_sha256: None,
    })
}

fn parse_sha256sums_for_file(body: &str, target_filename: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let clean_name = name.trim_start_matches('*');
        if clean_name == target_filename
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn parse_dsh_desktop_github_release(
    body: &str,
    os: &str,
    arch: &str,
) -> Result<(ResolvedInstallerSpec, String, Option<String>), String> {
    let meta: GitHubReleaseMeta =
        serde_json::from_str(body).map_err(|e| format!("解析 DSH Desktop 发布信息失败: {e}"))?;
    let picked = match (os, arch) {
        ("windows", "aarch64") => meta
            .assets
            .iter()
            .find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.ends_with("-arm64-setup.exe")
            })
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with("-x64-setup.exe"))
            })
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with("-setup.exe"))
            }),
        ("windows", _) => meta
            .assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with("-x64-setup.exe"))
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with("-setup.exe"))
            }),
        ("macos", "aarch64") => meta
            .assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with("-arm64.dmg"))
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with("-universal.dmg"))
            })
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".dmg"))
            }),
        ("macos", _) => meta
            .assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with("-x64.dmg"))
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with("-universal.dmg"))
            })
            .or_else(|| {
                meta.assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".dmg"))
            }),
        _ => None,
    }
    .ok_or_else(|| "未在官方发布清单中找到匹配当前系统的 DSH Desktop 安装包".to_string())?;

    let parsed_url = validate_dsh_desktop_download_url(&picked.browser_download_url)?;
    let version = meta
        .tag_name
        .as_deref()
        .map(|t| t.trim().trim_start_matches('v').to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| infer_dsh_desktop_version_from_name(&picked.name));
    let safe_ver = sanitize_version_for_filename(version.as_deref());
    let ext = infer_installer_extension(&parsed_url, os);
    let arch_tag = if arch == "aarch64" { "arm64" } else { "x64" };
    let filename = match os {
        "windows" => format!("DSH-Desktop-{safe_ver}-{arch_tag}-Setup.{ext}"),
        "macos" => format!("DSH-Desktop-{safe_ver}-{arch_tag}.{ext}"),
        _ => format!("DSH-Desktop-{safe_ver}.{ext}"),
    };
    let sha256sums_url = meta
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .and_then(|a| validate_dsh_desktop_download_url(&a.browser_download_url).ok())
        .map(|u| u.to_string());

    Ok((
        ResolvedInstallerSpec {
            display_name: "DSH Desktop",
            version,
            url: parsed_url.to_string(),
            filename,
            expected_sha256: None,
        },
        picked.name.clone(),
        sha256sums_url,
    ))
}

async fn resolve_dsh_desktop_installer() -> Result<ResolvedInstallerSpec, String> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let web_url = dsh_desktop_web_download_url(os, arch)?;
    let ua = format!("ZhudongManager/{}", env!("CARGO_PKG_VERSION"));
    let mut last_error = String::new();

    // 1. 优先使用官网 www.dshdesktop.cn 官方下载分发接口（国内直连魔搭 ModelScope CDN，速度快）
    let no_redirect_builder = reqwest::Client::builder()
        .https_only(true)
        .user_agent(&ua)
        .timeout(METADATA_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    if let Ok(no_redirect_client) =
        crate::proxy::http_client::build_for_url(no_redirect_builder, &web_url)
    {
        match no_redirect_client
            .get(&web_url)
            .header(ACCEPT_ENCODING, "identity")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_redirection() => {
                if let Some(location) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                {
                    let resolved = url::Url::parse(&web_url)
                        .and_then(|base| base.join(location.trim()))
                        .map(|u| u.to_string())
                        .unwrap_or_else(|_| location.trim().to_string());
                    match parse_dsh_desktop_spec_from_url(&resolved, os, arch) {
                        Ok(spec) => return Ok(spec),
                        Err(err) => {
                            log::warn!("[app_launcher] 校验 DSH Desktop 官网跳转地址失败: {err}");
                            last_error = err;
                        }
                    }
                } else {
                    last_error = "DSH Desktop 官网未返回安装包跳转地址".to_string();
                }
            }
            Ok(resp) => {
                last_error = format!("DSH Desktop 官网下载接口返回异常状态: {}", resp.status());
            }
            Err(err) => {
                log::warn!("[app_launcher] 请求 DSH Desktop 官网下载接口失败: {err}");
                last_error = format!("请求 DSH Desktop 官网失败: {err}");
            }
        }
    }

    // 2. 自动回退 GitHub Releases 官方最新稳定版（anywhere-labs/dsh-desktop）
    let client = crate::proxy::http_client::https_only()?;
    let resp = client
        .get(DSH_DESKTOP_GITHUB_LATEST_API)
        .timeout(METADATA_TIMEOUT)
        .header(reqwest::header::USER_AGENT, &ua)
        .header(ACCEPT, "application/vnd.github+json")
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|err| {
            format!("获取 DSH Desktop 官方安装包地址失败（官网: {last_error}；GitHub: {err}）")
        })?
        .error_for_status()
        .map_err(|err| {
            format!("获取 DSH Desktop 官方安装包地址失败（官网: {last_error}；GitHub: {err}）")
        })?;
    let body =
        read_bounded_utf8_body(resp, MAX_INSTALLER_METADATA_BYTES, "DSH Desktop 发布清单").await?;
    let (mut spec, asset_name, sha256sums_url) = parse_dsh_desktop_github_release(&body, os, arch)?;

    if let Some(sums_url) = sha256sums_url {
        if let Ok(sums_client) = build_installer_download_client("dsh-desktop", &sums_url) {
            if let Ok(sums_resp) = sums_client
                .get(&sums_url)
                .timeout(METADATA_TIMEOUT)
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
            {
                if let Ok(ok_resp) = sums_resp.error_for_status() {
                    if let Ok(sums_text) = read_bounded_utf8_body(
                        ok_resp,
                        MAX_INSTALLER_METADATA_BYTES,
                        "DSH Desktop 校验清单",
                    )
                    .await
                    {
                        spec.expected_sha256 = parse_sha256sums_for_file(&sums_text, &asset_name);
                    }
                }
            }
        }
    }

    Ok(spec)
}

fn sanitize_version_for_filename(version: Option<&str>) -> String {
    let cleaned: String = version
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(48)
        .collect();
    let trimmed = cleaned.trim_matches(['.', '-', '_']);
    if trimmed.is_empty() {
        "latest".to_string()
    } else {
        trimmed.to_string()
    }
}

fn infer_installer_extension(url: &url::Url, os: &str) -> &'static str {
    let last_segment = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if last_segment.ends_with(".exe") {
        "exe"
    } else if last_segment.ends_with(".msi") {
        "msi"
    } else if last_segment.ends_with(".msix") {
        "msix"
    } else if last_segment.ends_with(".msixbundle") {
        "msixbundle"
    } else if last_segment.ends_with(".dmg") {
        "dmg"
    } else if last_segment.ends_with(".zip") {
        "zip"
    } else if last_segment.ends_with(".pkg") {
        "pkg"
    } else if os == "windows" {
        "exe"
    } else {
        "dmg"
    }
}

fn normalize_optional_sha256(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("官方返回的安装包校验摘要格式异常".to_string());
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

async fn resolve_workbuddy_installer() -> Result<ResolvedInstallerSpec, String> {
    let platform = workbuddy_platform_param(std::env::consts::OS, std::env::consts::ARCH)?;
    let client = crate::proxy::http_client::https_only()?;
    let mut last_error = String::new();

    for endpoint in WORKBUDDY_UPDATE_ENDPOINTS {
        let query_url = format!("{endpoint}?platform={platform}");
        let resp = match client
            .get(&query_url)
            .timeout(METADATA_TIMEOUT)
            .header(ACCEPT, "application/json")
            .header(ACCEPT_ENCODING, "identity")
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                log::warn!("[app_launcher] 请求 WorkBuddy 更新源 {endpoint} 失败: {err}");
                last_error = format!("请求官方更新接口失败: {err}");
                continue;
            }
        };

        let resp = match resp.error_for_status() {
            Ok(resp) => resp,
            Err(err) => {
                log::warn!("[app_launcher] WorkBuddy 更新源 {endpoint} 返回异常状态: {err}");
                last_error = format!("官方更新接口状态异常: {err}");
                continue;
            }
        };

        let body = match read_bounded_utf8_body(resp, MAX_INSTALLER_METADATA_BYTES, "官方更新响应")
            .await
        {
            Ok(body) => body,
            Err(err) => {
                last_error = err;
                continue;
            }
        };

        let meta: WorkBuddyUpdateMeta = match serde_json::from_str(&body) {
            Ok(meta) => meta,
            Err(err) => {
                last_error = format!("解析 WorkBuddy 更新信息失败: {err}");
                continue;
            }
        };

        let parsed_url = match validate_workbuddy_download_url(&meta.url) {
            Ok(url) => url,
            Err(err) => {
                last_error = err;
                continue;
            }
        };

        let expected_sha256 = match normalize_optional_sha256(meta.sha256hash) {
            Ok(hash) => hash,
            Err(err) => {
                last_error = err;
                continue;
            }
        };
        let version = meta
            .version
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let safe_ver = sanitize_version_for_filename(version.as_deref());
        let ext = infer_installer_extension(&parsed_url, std::env::consts::OS);
        let filename = if std::env::consts::OS == "windows" {
            format!("WorkBuddy-Setup-{safe_ver}.{ext}")
        } else {
            format!("WorkBuddy-{safe_ver}.{ext}")
        };

        return Ok(ResolvedInstallerSpec {
            display_name: "WorkBuddy",
            version,
            url: parsed_url.to_string(),
            filename,
            expected_sha256,
        });
    }

    Err(format!(
        "获取 WorkBuddy 官方安装包地址失败: {}",
        if last_error.is_empty() {
            "请检查网络连接后重试".to_string()
        } else {
            last_error
        }
    ))
}

fn static_installer_spec(
    app_id: &str,
    os: &str,
    arch: &str,
) -> Result<ResolvedInstallerSpec, String> {
    match app_id {
        "dsh" => match (os, arch) {
            ("windows", _) => Ok(ResolvedInstallerSpec {
                display_name: "DeepSeek 桌面端",
                version: None,
                url: "https://download.deepseek.com/desktop/dsh-latest-windows-x64.exe".to_string(),
                filename: "DeepSeek-Harness-Setup-x64.exe".to_string(),
                expected_sha256: None,
            }),
            ("macos", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "DeepSeek 桌面端",
                version: None,
                url: "https://download.deepseek.com/desktop/dsh-latest-macos-arm64.dmg".to_string(),
                filename: "DeepSeek-Harness-arm64.dmg".to_string(),
                expected_sha256: None,
            }),
            ("macos", _) => Ok(ResolvedInstallerSpec {
                display_name: "DeepSeek 桌面端",
                version: None,
                url: "https://download.deepseek.com/desktop/dsh-latest-macos-x64.dmg".to_string(),
                filename: "DeepSeek-Harness-x64.dmg".to_string(),
                expected_sha256: None,
            }),
            _ => Err(
                "DeepSeek 桌面端暂未提供 Linux 官方安装包，请前往 https://github.com/deepseek-ai/deepseek-harness 查看"
                    .to_string(),
            ),
        },
        "codex" => match (os, arch) {
            ("windows", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "Codex 桌面端",
                version: None,
                url: "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-arm64.msix"
                    .to_string(),
                filename: "Codex-Desktop-arm64.msix".to_string(),
                expected_sha256: None,
            }),
            ("windows", _) => Ok(ResolvedInstallerSpec {
                display_name: "Codex 桌面端",
                version: None,
                url: "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix".to_string(),
                filename: "Codex-Desktop-x64.msix".to_string(),
                expected_sha256: None,
            }),
            ("macos", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "Codex 桌面端",
                version: None,
                url: "https://persistent.oaistatic.com/codex-app-prod/Codex.dmg".to_string(),
                filename: "Codex-Desktop-arm64.dmg".to_string(),
                expected_sha256: None,
            }),
            ("macos", _) => Err(
                "OpenAI Codex 官方桌面端仅支持 Apple Silicon (M 系列) Mac；Intel Mac 可在客户端安装中心展开下方开发者工具安装命令行版"
                    .to_string(),
            ),
            _ => Err(
                "OpenAI Codex 暂未提供 Linux 官方桌面安装包，可在客户端安装中心展开下方开发者工具安装命令行版"
                    .to_string(),
            ),
        },
        "claude-desktop" => match (os, arch) {
            ("windows", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "Claude Desktop",
                version: None,
                url: "https://storage.googleapis.com/osprey-downloads-c02f6a0d-347c-492b-a752-3e0651722e97/nest-win-arm64/Claude-Setup-arm64.exe".to_string(),
                filename: "Claude-Desktop-Setup-arm64.exe".to_string(),
                expected_sha256: None,
            }),
            ("windows", _) => Ok(ResolvedInstallerSpec {
                display_name: "Claude Desktop",
                version: None,
                url: "https://storage.googleapis.com/osprey-downloads-c02f6a0d-347c-492b-a752-3e0651722e97/nest-win-x64/Claude-Setup-x64.exe".to_string(),
                filename: "Claude-Desktop-Setup-x64.exe".to_string(),
                expected_sha256: None,
            }),
            ("macos", _) => Ok(ResolvedInstallerSpec {
                display_name: "Claude Desktop",
                version: None,
                url: "https://storage.googleapis.com/osprey-downloads-c02f6a0d-347c-492b-a752-3e0651722e97/nest/Claude.dmg".to_string(),
                filename: "Claude-Desktop.dmg".to_string(),
                expected_sha256: None,
            }),
            _ => Err("Claude Desktop 暂未提供 Linux 官方桌面安装包".to_string()),
        },
        "opencode" => match (os, arch) {
            ("windows", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "OpenCode 桌面端",
                version: None,
                url: "https://github.com/anomalyco/opencode/releases/latest/download/opencode-desktop-win-arm64.exe".to_string(),
                filename: "OpenCode-Desktop-Setup-arm64.exe".to_string(),
                expected_sha256: None,
            }),
            ("windows", _) => Ok(ResolvedInstallerSpec {
                display_name: "OpenCode 桌面端",
                version: None,
                url: "https://github.com/anomalyco/opencode/releases/latest/download/opencode-desktop-win-x64.exe".to_string(),
                filename: "OpenCode-Desktop-Setup-x64.exe".to_string(),
                expected_sha256: None,
            }),
            ("macos", "aarch64") => Ok(ResolvedInstallerSpec {
                display_name: "OpenCode 桌面端",
                version: None,
                url: "https://github.com/anomalyco/opencode/releases/latest/download/opencode-desktop-mac-arm64.dmg".to_string(),
                filename: "OpenCode-Desktop-arm64.dmg".to_string(),
                expected_sha256: None,
            }),
            ("macos", _) => Ok(ResolvedInstallerSpec {
                display_name: "OpenCode 桌面端",
                version: None,
                url: "https://github.com/anomalyco/opencode/releases/latest/download/opencode-desktop-mac-x64.dmg".to_string(),
                filename: "OpenCode-Desktop-x64.dmg".to_string(),
                expected_sha256: None,
            }),
            _ => Err("Linux 请前往 https://opencode.ai/download 选择对应格式安装包".to_string()),
        },
        _ => Err(
            "该工具暂未提供官方桌面安装包，请前往客户端安装中心展开更多开发者工具安装"
                .to_string(),
        ),
    }
}

fn resolve_installer_download_dir() -> Result<PathBuf, String> {
    let preferred = dirs::download_dir()
        .map(|d| d.join("ZhudongInstallers"))
        .or_else(|| {
            let home = crate::config::get_home_dir();
            (!home.as_os_str().is_empty()).then(|| home.join("Downloads").join("ZhudongInstallers"))
        });

    if let Some(dir) = preferred.filter(|dir| std::fs::create_dir_all(dir).is_ok()) {
        return Ok(dir);
    }

    let fallback = std::env::temp_dir().join("zhudong-installers");
    std::fs::create_dir_all(&fallback).map_err(|e| format!("创建安装包下载目录失败: {e}"))?;
    Ok(fallback)
}

fn build_installer_download_client(app_id: &str, url: &str) -> Result<reqwest::Client, String> {
    validate_installer_download_url(app_id, url)?;
    let allowed_app_id = app_id.to_string();
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("安装包下载链接重定向次数过多");
        }
        if let Err(err) = validate_installer_download_url(&allowed_app_id, attempt.url().as_str()) {
            return attempt.error(err);
        }
        attempt.follow()
    });

    let builder = reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("ZhudongManager/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .read_timeout(DOWNLOAD_READ_TIMEOUT)
        .timeout(DOWNLOAD_TOTAL_TIMEOUT)
        .redirect(redirect_policy)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd();

    crate::proxy::http_client::build_for_url(builder, url)
}

async fn stream_download_installer(
    app: &AppHandle,
    app_id: &str,
    spec: &ResolvedInstallerSpec,
    part_path: &Path,
) -> Result<String, String> {
    validate_installer_download_url(app_id, &spec.url)?;

    let client = build_installer_download_client(app_id, &spec.url)?;
    let mut response = client
        .get(&spec.url)
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|e| format!("连接 {} 下载服务器失败: {e}", spec.display_name))?
        .error_for_status()
        .map_err(|e| format!("下载 {} 安装包返回异常状态: {e}", spec.display_name))?;

    validate_installer_download_url(app_id, response.url().as_str())
        .map_err(|e| format!("安装包下载链接被重定向到未受信任地址，已中止: {e}"))?;

    if response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"))
    {
        return Err(format!(
            "下载 {} 安装包时返回了网页内容，可能被网络代理或防火墙拦截",
            spec.display_name
        ));
    }

    let total_bytes = response.content_length();
    if let Some(total) = total_bytes.filter(|&total| total > MAX_INSTALLER_BYTES) {
        return Err(format!(
            "{} 安装包体积异常（{total} 字节），已中止下载",
            spec.display_name
        ));
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(16);
    let dest_owned = part_path.to_path_buf();
    let writer_task = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let file =
            std::fs::File::create(&dest_owned).map_err(|e| format!("创建临时安装包失败: {e}"))?;
        let mut writer = std::io::BufWriter::new(file);
        let mut hasher = Sha256::new();
        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| format!("写入安装包数据失败: {e}"))?;
            hasher.update(&chunk);
        }
        writer
            .flush()
            .map_err(|e| format!("刷新安装包文件缓冲区失败: {e}"))?;
        drop(writer);

        const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            hex.push(HEX_DIGITS[(byte >> 4) as usize] as char);
            hex.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
        }
        Ok(hex)
    });

    let mut downloaded: u64 = 0;
    let mut last_pct: Option<u64> = None;
    let started = Instant::now();
    let mut last_emit = started;
    let mut stream_err: Option<String> = None;

    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                downloaded = downloaded.saturating_add(chunk.len() as u64);
                if downloaded > MAX_INSTALLER_BYTES {
                    stream_err = Some(format!(
                        "{} 安装包下载体积超过安全上限，已中止",
                        spec.display_name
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
                        emit_installer_progress(
                            app,
                            app_id,
                            "downloading",
                            format!(
                                "正在下载 {} 安装包: {dl_mb:.1} / {total_mb:.1} MB ({pct}%, {speed:.1} MB/s)",
                                spec.display_name
                            ),
                            Some((pct as u8).clamp(8, 92)),
                        );
                        last_pct = Some(pct);
                        last_emit = Instant::now();
                    }
                } else if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL || last_pct.is_none() {
                    emit_installer_progress(
                        app,
                        app_id,
                        "downloading",
                        format!(
                            "正在下载 {} 安装包: {dl_mb:.1} MB ({speed:.1} MB/s)",
                            spec.display_name
                        ),
                        None,
                    );
                    last_pct = Some(0);
                    last_emit = Instant::now();
                }
            }
            Ok(None) => break,
            Err(err) => {
                stream_err = Some(format!("下载 {} 安装包中断: {err}", spec.display_name));
                break;
            }
        }
    }

    // 务必先关闭通道并等待写盘线程退出，确保临时文件句柄已释放后再校验或清理。
    drop(tx);
    let write_res = writer_task
        .await
        .map_err(|e| format!("写入安装包任务异常: {e}"))?;
    if let Some(err) = stream_err {
        return Err(err);
    }
    let actual_sha256 = write_res?;

    if downloaded < MIN_INSTALLER_BYTES {
        return Err(format!(
            "下载的 {} 安装包体积异常（仅 {downloaded} 字节），可能被网络拦截或官方链接暂时不可用",
            spec.display_name
        ));
    }

    Ok(actual_sha256)
}

async fn finalize_installer_file(
    download_dir: PathBuf,
    filename: &str,
    part_path: PathBuf,
) -> Result<PathBuf, String> {
    let filename = filename.to_string();
    tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let final_path = download_dir.join(&filename);
        if final_path.exists() {
            let _ = std::fs::remove_file(&final_path);
        }
        match std::fs::rename(&part_path, &final_path) {
            Ok(()) => Ok(final_path),
            Err(first_err) => {
                // Windows 上若同名旧安装向导仍在运行导致文件被占用，自动改用带时间戳的文件名落盘。
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let alt_name = match Path::new(&filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .zip(Path::new(&filename).extension().and_then(|e| e.to_str()))
                {
                    Some((stem, ext)) => format!("{stem}-{ts}.{ext}"),
                    None => format!("{filename}-{ts}"),
                };
                let alt_path = download_dir.join(alt_name);
                std::fs::rename(&part_path, &alt_path).map_err(|_| {
                    let _ = std::fs::remove_file(&part_path);
                    format!("保存安装包文件失败: {first_err}")
                })?;
                Ok(alt_path)
            }
        }
    })
    .await
    .map_err(|e| format!("保存安装包任务失败: {e}"))?
}

#[cfg(any(target_os = "windows", test))]
fn is_msix_installer_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("msix") || ext.eq_ignore_ascii_case("msixbundle")
        })
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MsixErrorDiagnosis {
    user_message: String,
    should_open_store_fallback: bool,
}

#[cfg(any(target_os = "windows", test))]
fn sanitize_msix_error_snippet(raw_error: &str) -> String {
    let collapsed = raw_error
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() <= 220 {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(217).collect();
        out.push_str("...");
        out
    }
}

#[cfg(any(target_os = "windows", test))]
fn diagnose_windows_msix_install_error(
    display_name: &str,
    raw_error: &str,
    user_cancelled_uac: bool,
) -> MsixErrorDiagnosis {
    let upper = raw_error.to_ascii_uppercase();
    let lower = raw_error.to_ascii_lowercase();

    if user_cancelled_uac
        || raw_error.contains("LAUNCH_ERR:1223:")
        || upper.contains("0X800704C7")
        || lower.contains("error 1223")
        || lower.contains("canceled by the user")
        || lower.contains("cancelled by the user")
        || raw_error.contains("操作已被用户取消")
    {
        return MsixErrorDiagnosis {
            user_message: format!(
                "已取消 Windows 管理员授权。{display_name} 安装包包含系统沙盒服务，需要管理员权限才能安装；请重新点击并在系统弹窗中点击「是」"
            ),
            should_open_store_fallback: false,
        };
    }

    if upper.contains("0X80070422") {
        return MsixErrorDiagnosis {
            user_message: "Windows 应用部署服务被禁用（0x80070422）。请在开始菜单搜索 services.msc，启动「AppX Deployment Service (AppXSVC)」与「Microsoft Store Install Service」后重试"
                .to_string(),
            should_open_store_fallback: false,
        };
    }

    if upper.contains("0X80073CF3") {
        return MsixErrorDiagnosis {
            user_message: format!(
                "当前系统缺少 {display_name} 所需的 Windows 运行库依赖（0x80073CF3），已为您打开 Microsoft Store 商店页，请直接在商店内点击「获取 / 安装」自动补齐依赖"
            ),
            should_open_store_fallback: true,
        };
    }

    if upper.contains("0X80073CFF") {
        return MsixErrorDiagnosis {
            user_message: "系统策略限制了离线应用包安装（0x80073CFF），请在 Windows「设置 → 系统 → 开发者选项」中开启开发人员模式，或直接在已打开的 Microsoft Store 商店页中安装"
                .to_string(),
            should_open_store_fallback: true,
        };
    }

    if upper.contains("0X80073D02") {
        return MsixErrorDiagnosis {
            user_message: "检测到旧版 ChatGPT / Codex 仍在后台占用文件（0x80073D02），请先完全退出相关程序后重试"
                .to_string(),
            should_open_store_fallback: false,
        };
    }

    if upper.contains("0X800B0109") {
        return MsixErrorDiagnosis {
            user_message: "系统证书链校验未通过（0x800B0109），请保持 Windows 系统更新正常，或直接在已打开的 Microsoft Store 商店页中安装"
                .to_string(),
            should_open_store_fallback: true,
        };
    }

    let snippet = sanitize_msix_error_snippet(raw_error);
    let user_message = if snippet.is_empty() {
        format!("安装 {display_name} 失败，请重试或通过 Microsoft Store 商店页安装")
    } else {
        format!(
            "安装 {display_name} 失败（{snippet}），请重试或直接在 Microsoft Store 商店页中安装"
        )
    };
    MsixErrorDiagnosis {
        user_message,
        should_open_store_fallback: true,
    }
}

#[cfg(target_os = "windows")]
const MSIX_STAGE1_TIMEOUT: Duration = Duration::from_secs(120);

#[cfg(target_os = "windows")]
const MSIX_STAGE2_TIMEOUT: Duration = Duration::from_secs(180);

#[cfg(target_os = "windows")]
const CODEX_MICROSOFT_STORE_URI: &str = "ms-windows-store://pdp/?ProductId=9PLM9XGG6VKS";

#[cfg(target_os = "windows")]
struct TempFilesCleanupGuard(Vec<PathBuf>);

#[cfg(target_os = "windows")]
impl Drop for TempFilesCleanupGuard {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn validate_windows_uri(uri: &str) -> Result<&str, String> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err("Windows URI 不能为空".to_string());
    }
    let allowed_scheme =
        trimmed.starts_with("ms-windows-store://") || trimmed.starts_with("https://");
    if !allowed_scheme {
        return Err("仅允许打开 ms-windows-store:// 或 https:// 链接".to_string());
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '&' | '|' | '<' | '>' | '^' | '%' | '"' | '\'' | '`' | ';'
            )
    }) {
        return Err("Windows URI 包含非法字符".to_string());
    }
    Ok(trimmed)
}

#[cfg(target_os = "windows")]
fn open_windows_uri(uri: &str) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    let Ok(valid_uri) = validate_windows_uri(uri) else {
        log::warn!("[app_launcher] 拒绝打开不安全的 Windows URI");
        return;
    };

    if Command::new(windows_root_exe("explorer.exe"))
        .arg(valid_uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
    {
        return;
    }

    let _ = Command::new(windows_powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Process -FilePath $env:ZHUDONG_OPEN_URI",
        ])
        .env("ZHUDONG_OPEN_URI", valid_uri)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// 构造无临时 `.ps1` 文件落盘的提权 MSIX 安装脚本并通过 UTF-16LE Base64 编码：
/// 1. 路径以 UTF-8 Base64 内嵌解码，彻底规避 PowerShell 引号/非 ASCII 代码页解析歧义；
/// 2. 直接通过 `-EncodedCommand` 传给 `Start-Process -Verb RunAs`，消除 `%TEMP%` 脚本 TOCTOU 提权风险；
/// 3. `0x80073CF0` 回退拷贝使用不可预测的随机 GUID 文件名而非可预测 `$PID`。
#[cfg(any(target_os = "windows", test))]
fn build_elevated_msix_encoded_command(
    msix_path: &Path,
    status_path: &Path,
) -> Result<String, String> {
    use base64::Engine;

    let msix_str = msix_path.to_string_lossy();
    let status_str = status_path.to_string_lossy();
    if msix_str.is_empty() || msix_str.chars().any(char::is_control) {
        return Err("MSIX 安装包路径包含非法控制字符".to_string());
    }
    if status_str.is_empty() || status_str.chars().any(char::is_control) {
        return Err("MSIX 状态文件路径包含非法控制字符".to_string());
    }

    let msix_b64 = base64::engine::general_purpose::STANDARD.encode(msix_str.as_bytes());
    let status_b64 = base64::engine::general_purpose::STANDARD.encode(status_str.as_bytes());

    let script = format!(
        "\
$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue'\r\n\
$MsixPath=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{msix_b64}'))\r\n\
$StatusFile=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{status_b64}'))\r\n\
try{{\r\n\
if($MsixPath -like '*Codex*' -or $MsixPath -like '*ChatGPT*'){{\r\n\
Stop-Service -Name 'CodexSandboxService.OpenAI.Codex' -Force -ErrorAction SilentlyContinue\r\n\
Get-Process -ErrorAction SilentlyContinue|Where-Object{{$_.Path -and $_.Path -like '*\\WindowsApps\\OpenAI.Codex_*'}}|Stop-Process -Force -ErrorAction SilentlyContinue\r\n\
}}\r\n\
Unblock-File -LiteralPath $MsixPath -ErrorAction SilentlyContinue\r\n\
try{{\r\n\
Add-AppxPackage -Path $MsixPath -ForceApplicationShutdown -ErrorAction Stop\r\n\
}}catch{{\r\n\
if($_.Exception.Message -match '0x80073CF0'){{\r\n\
$ext=[IO.Path]::GetExtension($MsixPath);if(-not $ext){{$ext='.msix'}}\r\n\
$tempCopy=Join-Path $env:TEMP ('zhudong-msix-copy-'+[Guid]::NewGuid().ToString('N')+$ext)\r\n\
try{{Copy-Item -LiteralPath $MsixPath -Destination $tempCopy -Force;Unblock-File -LiteralPath $tempCopy -ErrorAction SilentlyContinue;Add-AppxPackage -Path $tempCopy -ForceApplicationShutdown -ErrorAction Stop}}finally{{Remove-Item -LiteralPath $tempCopy -Force -ErrorAction SilentlyContinue}}\r\n\
}}else{{throw}}\r\n\
}}\r\n\
[IO.File]::WriteAllText($StatusFile,'OK',[Text.UTF8Encoding]::new($false));exit 0\r\n\
}}catch{{\r\n\
$msg=$_.Exception.Message\r\n\
if($_.ErrorDetails -and $_.ErrorDetails.Message){{$msg=\"$msg | $($_.ErrorDetails.Message)\"}}\r\n\
[IO.File]::WriteAllText($StatusFile,\"ERR:$msg\",[Text.UTF8Encoding]::new($false));exit 1\r\n\
}}\r\n"
    );

    Ok(encode_powershell_utf16le_base64(&script))
}

#[cfg(target_os = "windows")]
async fn install_windows_msix_package(
    app: &AppHandle,
    app_id: &str,
    display_name: &str,
    msix_path: &Path,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // Stage 1: 非提权快速通道（无 restricted capabilities 时可直接完成，无需弹窗）
    let stage1_path = msix_path.to_path_buf();
    let stage1_res = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(windows_powershell_exe());
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Add-AppxPackage -Path $env:ZHUDONG_MSIX_PATH -ForceApplicationShutdown -ErrorAction Stop",
        ])
        .env("ZHUDONG_MSIX_PATH", &stage1_path)
        .creation_flags(CREATE_NO_WINDOW);
        run_helper_command_with_timeout(cmd, MSIX_STAGE1_TIMEOUT)
    })
    .await
    .map_err(|e| format!("执行 Windows 原生包安装任务失败: {e}"))?;

    let mut stage1_err = String::new();
    if let Some(out) = stage1_res {
        if out.status.success() {
            return Ok(());
        }
        stage1_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        log::info!(
            "[app_launcher] 非提权安装 MSIX 未直接通过，准备拉起 UAC 管理员通道: {}",
            sanitize_msix_error_snippet(&stage1_err)
        );
    }

    // Stage 2: 自动提权 UAC 通道（用于含 packagedServices 等受限能力的官方 MSIX 包，如 Codex Desktop）
    emit_installer_progress(
        app,
        app_id,
        "launching",
        format!("请在弹出的 Windows 管理员授权窗口点击「是」，继续安装 {display_name}..."),
        Some(97),
    );

    let stage2_path = msix_path.to_path_buf();
    let stage2_app_id = app_id.to_string();
    let stage2_display_name = display_name.to_string();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let run_id = uuid::Uuid::new_v4().simple().to_string();
        let temp_dir = std::env::temp_dir();
        let status_path = temp_dir.join(format!("zhudong-msix-status-{run_id}.txt"));
        let _cleanup = TempFilesCleanupGuard(vec![status_path.clone()]);

        let encoded_elevated = build_elevated_msix_encoded_command(&stage2_path, &status_path)?;
        let _ = std::fs::write(&status_path, b"");

        let ps_exe = windows_powershell_exe();
        const LAUNCHER_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\r\n\
$ProgressPreference = 'SilentlyContinue'\r\n\
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\r\n\
try {\r\n\
  $argList = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-EncodedCommand',$env:ZHUDONG_ELEVATED_CMD)\r\n\
  $p = Start-Process -FilePath $env:ZHUDONG_PS_EXE -ArgumentList $argList -Verb RunAs -PassThru -Wait\r\n\
  if ($null -eq $p.ExitCode) { exit 2 } else { exit $p.ExitCode }\r\n\
} catch {\r\n\
  $code = if ($_.Exception -is [System.ComponentModel.Win32Exception]) { $_.Exception.NativeErrorCode } else { -1 }\r\n\
  [Console]::Error.WriteLine(\"LAUNCH_ERR:${code}:$($_.Exception.Message)\")\r\n\
  if ($code -eq 1223) { exit 1223 } else { exit 1 }\r\n\
}\r\n";

        let encoded_launcher = encode_powershell_utf16le_base64(LAUNCHER_SCRIPT);
        let mut cmd = Command::new(&ps_exe);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded_launcher,
        ])
        .env("ZHUDONG_PS_EXE", &ps_exe)
        .env("ZHUDONG_ELEVATED_CMD", &encoded_elevated)
        .creation_flags(CREATE_NO_WINDOW);

        let Some(out) = run_helper_command_with_timeout(cmd, MSIX_STAGE2_TIMEOUT) else {
            return Err(format!(
                "安装 {stage2_display_name} 超时，请确认未遗漏系统管理员授权弹窗后重试"
            ));
        };

        let status_content = std::fs::read_to_string(&status_path).unwrap_or_default();
        let trimmed_status = status_content.trim();
        if trimmed_status == "OK" {
            return Ok(());
        }
        let exit_code = out.status.code();

        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let user_cancelled_uac = stderr.contains("LAUNCH_ERR:1223:")
            || (exit_code == Some(1223) && !stderr.contains("LAUNCH_ERR:"));

        let raw_err = if let Some(err_detail) = trimmed_status.strip_prefix("ERR:") {
            err_detail.trim().to_string()
        } else if !stderr.is_empty() {
            stderr
        } else if !trimmed_status.is_empty() {
            trimmed_status.to_string()
        } else {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !stdout.is_empty() {
                stdout
            } else {
                stage1_err
            }
        };

        let diag =
            diagnose_windows_msix_install_error(&stage2_display_name, &raw_err, user_cancelled_uac);
        if diag.should_open_store_fallback && stage2_app_id == "codex" {
            open_windows_uri(CODEX_MICROSOFT_STORE_URI);
        }
        Err(diag.user_message)
    })
    .await
    .map_err(|e| format!("执行管理员安装任务失败: {e}"))?
}

#[cfg(target_os = "windows")]
fn launch_installer_file(installer_path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    if Command::new(windows_root_exe("explorer.exe"))
        .arg(installer_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
    {
        return Ok(());
    }

    Command::new(windows_powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Process -FilePath $env:ZHUDONG_INSTALLER_PATH",
        ])
        .env("ZHUDONG_INSTALLER_PATH", installer_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动安装向导失败: {e}"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn launch_installer_file(installer_path: &Path) -> Result<(), String> {
    use std::process::Command;

    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(installer_path);
    let output = run_helper_command_with_timeout(cmd, HELPER_COMMAND_TIMEOUT)
        .ok_or_else(|| "启动安装包超时，请前往下载目录手动双击打开".to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("打开安装包失败: {}", stderr.trim()));
    }
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn launch_installer_file(_installer_path: &Path) -> Result<(), String> {
    Err("当前系统不支持自动启动安装包向导".to_string())
}

// ============================================================================
// 三、Windows CLI 自动桌面快捷方式（安装后创建、卸载时按标记安全清理）
// ============================================================================

#[cfg(any(target_os = "windows", test))]
fn cli_shortcut_spec(tool_id: &str) -> Option<(&'static str, &'static str)> {
    match tool_id.trim().to_ascii_lowercase().as_str() {
        "claude" => Some(("Claude Code", "claude")),
        "codex" => Some(("Codex", "codex")),
        "dsh" => Some(("DeepSeek", "dsh web")),
        "opencode" => Some(("OpenCode", "opencode")),
        "openclaw" => Some(("OpenClaw", "openclaw")),
        "gemini" => Some(("Gemini", "gemini")),
        "kimi" => Some(("Kimi Code", "kimi")),
        "hermes" => Some(("Hermes", "hermes")),
        "pi" => Some(("Pi", "pi")),
        "omp" => Some(("Oh My Pi", "omp")),
        "grok" => Some(("Grok CLI", "grok")),
        "mcode" => Some(("MiniMax Code", "mcode")),
        "codebuddy" => Some(("CodeBuddy CLI", "codebuddy")),
        "qoder" => Some(("Qoder CLI", "qodercli")),
        "qodercn" => Some(("Qoder CLI CN", "qoderclicn")),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test))]
fn escape_ps_single_quote(value: &str) -> String {
    value.replace('\'', "''")
}

#[cfg(any(target_os = "windows", test))]
fn encode_powershell_utf16le_base64(script: &str) -> String {
    use base64::Engine;

    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(any(target_os = "windows", test))]
fn escape_cmd_title(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '%' => out.push_str("%%"),
            '^' | '&' | '|' | '<' | '>' => {
                out.push('^');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(any(target_os = "windows", test))]
fn build_cli_launcher_cmd_script(
    display_name: &str,
    cli_cmd: &str,
    managed_node_bin: &Path,
    managed_npm_prefix: &Path,
    extra_bin_dir: Option<&Path>,
) -> String {
    let mut path_parts: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_literal_dir = |dir: &Path| {
        let raw = dir.to_string_lossy().replace('"', "");
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = trimmed
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if seen.insert(key) {
            path_parts.push(escape_cmd_percent(trimmed));
        }
    };

    push_literal_dir(managed_node_bin);
    push_literal_dir(managed_npm_prefix);
    if let Some(extra) = extra_bin_dir {
        push_literal_dir(extra);
    }

    path_parts.push("%LOCALAPPDATA%\\omp".to_string());
    path_parts.push("%USERPROFILE%\\.local\\bin".to_string());
    path_parts.push("%APPDATA%\\npm".to_string());
    path_parts.push("%PATH%".to_string());

    let safe_title = escape_cmd_title(display_name);
    format!(
        "@chcp 65001>nul\r\n@echo off\r\ntitle {safe_title} - 诛冬AI管家\r\nset \"PATH={}\"\r\n{cli_cmd}\r\n",
        path_parts.join(";")
    )
}

/// 在 Windows 上为刚安装的 CLI 工具创建桌面 `.lnk` 快捷方式（失败仅记日志，绝不阻断安装流程）。
#[cfg(target_os = "windows")]
pub fn create_cli_desktop_shortcut(tool_id: &str) {
    if crate::config::test_home_override().is_some() {
        return;
    }
    let normalized = tool_id.trim().to_ascii_lowercase();
    let Some((display_name, cli_cmd)) = cli_shortcut_spec(&normalized) else {
        return;
    };

    let home = crate::config::get_home_dir();
    if home.as_os_str().is_empty() {
        return;
    }

    let launchers_dir = crate::config::get_default_app_config_dir().join("launchers");
    if let Err(err) = std::fs::create_dir_all(&launchers_dir) {
        log::warn!("[app_launcher] 创建 CLI 启动脚本目录失败（已忽略）: {err}");
        return;
    }

    let launcher_path = launchers_dir.join(format!("{normalized}.cmd"));
    let managed_node_bin = super::node_runtime::managed_node_bin_dir();
    let managed_npm_prefix = super::node_runtime::managed_npm_prefix();
    let extra_bin_dir = crate::commands::locate_cli_binary_for_zhudong(&normalized)
        .and_then(|bin| bin.parent().map(Path::to_path_buf));

    let cmd_content = build_cli_launcher_cmd_script(
        display_name,
        cli_cmd,
        &managed_node_bin,
        &managed_npm_prefix,
        extra_bin_dir.as_deref(),
    );

    if let Err(err) = std::fs::write(&launcher_path, cmd_content.as_bytes()) {
        log::warn!(
            "[app_launcher] 写入 CLI 启动脚本 {} 失败（已忽略）: {err}",
            launcher_path.display()
        );
        return;
    }

    let ps_display = escape_ps_single_quote(display_name);
    let ps_launcher = escape_ps_single_quote(&launcher_path.to_string_lossy());
    let ps_script = format!(
        "$ProgressPreference = 'SilentlyContinue'\n\
         $ErrorActionPreference = 'Stop'\n\
         $displayName = '{ps_display}'\n\
         $launcher = '{ps_launcher}'\n\
         $desktop = [Environment]::GetFolderPath('Desktop')\n\
         if (-not $desktop -or -not (Test-Path -LiteralPath $desktop)) {{ exit 0 }}\n\
         $lnk = Join-Path $desktop ($displayName + '.lnk')\n\
         $ws = New-Object -ComObject WScript.Shell\n\
         $s = $ws.CreateShortcut($lnk)\n\
         $s.TargetPath = (Join-Path $env:SystemRoot 'System32\\cmd.exe')\n\
         $s.Arguments = '/S /K \"\"' + $launcher + '\"\"'\n\
         $s.WorkingDirectory = [Environment]::GetFolderPath('UserProfile')\n\
         $s.IconLocation = (Join-Path $env:SystemRoot 'System32\\cmd.exe') + ',0'\n\
         $s.Description = '诛冬AI管家 - ' + $displayName\n\
         $s.Save()"
    );

    match run_powershell_encoded(&ps_script, HELPER_COMMAND_TIMEOUT) {
        Some(out) if out.status.success() => {
            log::info!("[app_launcher] 已为 {display_name} 创建桌面快捷方式");
        }
        Some(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            log::warn!(
                "[app_launcher] 为 {display_name} 创建桌面快捷方式失败（已忽略）: {}",
                stderr.trim()
            );
        }
        None => {
            log::warn!("[app_launcher] 为 {display_name} 创建桌面快捷方式超时（已忽略）");
        }
    }
}

/// 非 Windows 平台空操作。
#[cfg(not(target_os = "windows"))]
pub fn create_cli_desktop_shortcut(tool_id: &str) {
    let _ = tool_id;
}

/// 在 Windows 上清理指定 CLI 工具对应的启动脚本与桌面快捷方式（仅删除指向本应用启动脚本的 `.lnk`）。
#[cfg(target_os = "windows")]
pub fn remove_cli_desktop_shortcut(tool_id: &str) {
    if crate::config::test_home_override().is_some() {
        return;
    }
    let normalized = tool_id.trim().to_ascii_lowercase();
    let Some((display_name, _)) = cli_shortcut_spec(&normalized) else {
        return;
    };

    let home = crate::config::get_home_dir();
    if !home.as_os_str().is_empty() {
        for base_dir in [
            crate::config::get_default_app_config_dir(),
            crate::config::get_legacy_app_config_dir(),
        ] {
            let launcher_path = base_dir.join("launchers").join(format!("{normalized}.cmd"));
            match std::fs::remove_file(&launcher_path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    log::warn!(
                        "[app_launcher] 删除 CLI 启动脚本 {} 失败（已忽略）: {err}",
                        launcher_path.display()
                    );
                }
            }
        }
    }

    let marker_current = format!(
        r"{}\launchers\{normalized}.cmd",
        crate::config::APP_CONFIG_DIR_NAME
    );
    let marker_legacy = format!(
        r"{}\launchers\{normalized}.cmd",
        crate::config::LEGACY_APP_CONFIG_DIR_NAME
    );
    let ps_display = escape_ps_single_quote(display_name);
    let ps_marker_current = escape_ps_single_quote(&marker_current);
    let ps_marker_legacy = escape_ps_single_quote(&marker_legacy);
    let ps_script = format!(
        "$ProgressPreference = 'SilentlyContinue'\n\
         $ErrorActionPreference = 'Stop'\n\
         $displayName = '{ps_display}'\n\
         $markerCurrent = '{ps_marker_current}'\n\
         $markerLegacy = '{ps_marker_legacy}'\n\
         $desktop = [Environment]::GetFolderPath('Desktop')\n\
         if (-not $desktop -or -not (Test-Path -LiteralPath $desktop)) {{ exit 0 }}\n\
         $lnk = Join-Path $desktop ($displayName + '.lnk')\n\
         if (-not (Test-Path -LiteralPath $lnk)) {{ exit 0 }}\n\
         $ws = New-Object -ComObject WScript.Shell\n\
         $s = $ws.CreateShortcut($lnk)\n\
         if ($s.Arguments) {{\n\
           $argsLower = $s.Arguments.ToLowerInvariant()\n\
           if ($argsLower.Contains($markerCurrent.ToLowerInvariant()) -or $argsLower.Contains($markerLegacy.ToLowerInvariant())) {{\n\
             Remove-Item -LiteralPath $lnk -Force -ErrorAction SilentlyContinue\n\
           }}\n\
         }}"
    );

    match run_powershell_encoded(&ps_script, HELPER_COMMAND_TIMEOUT) {
        Some(out) if out.status.success() => {}
        Some(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            log::warn!(
                "[app_launcher] 清理 {display_name} 桌面快捷方式失败（已忽略）: {}",
                stderr.trim()
            );
        }
        None => {
            log::warn!("[app_launcher] 清理 {display_name} 桌面快捷方式超时（已忽略）");
        }
    }
}

/// 非 Windows 平台空操作。
#[cfg(not(target_os = "windows"))]
pub fn remove_cli_desktop_shortcut(tool_id: &str) {
    let _ = tool_id;
}

// ============================================================================
// 单元测试
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbuddy_download_url_allowlist_accepts_trusted_https_hosts_only() {
        for ok_url in [
            "https://www.workbuddy.cn/releases/WorkBuddy-Setup.exe",
            "https://workbuddy.cn/pkg/WorkBuddy.dmg",
            "https://cdn.codebuddy.cn/download/WorkBuddy-1.2.3.exe",
            "https://codebuddy.cn./download/WorkBuddy-1.2.3.exe",
            "https://workbuddy-1258344707.cos.ap-guangzhou.myqcloud.com/WorkBuddy-1.2.3.exe",
        ] {
            assert!(
                validate_workbuddy_download_url(ok_url).is_ok(),
                "expected allowed URL: {ok_url}"
            );
        }

        for bad_url in [
            "http://www.workbuddy.cn/releases/WorkBuddy.exe",
            "https://evilworkbuddy.cn/WorkBuddy.exe",
            "https://workbuddy.cn.evil.com/WorkBuddy.exe",
            "https://evil.myqcloud.com.attacker.org/WorkBuddy.exe",
            "https://127.0.0.1/WorkBuddy.exe",
            "https://user:pass@www.workbuddy.cn/WorkBuddy.exe",
            "ftp://www.codebuddy.cn/WorkBuddy.exe",
        ] {
            assert!(
                validate_workbuddy_download_url(bad_url).is_err(),
                "expected rejected URL: {bad_url}"
            );
        }
    }

    #[test]
    fn installer_spec_lookup_covers_all_targets_and_rejects_cli_only() {
        assert_eq!(
            workbuddy_platform_param("windows", "x86_64").unwrap(),
            "workbuddy-win32-x64-user"
        );
        assert_eq!(
            workbuddy_platform_param("macos", "aarch64").unwrap(),
            "workbuddy-darwin-arm64"
        );
        assert_eq!(
            workbuddy_platform_param("macos", "x86_64").unwrap(),
            "workbuddy-darwin-x64"
        );
        assert!(workbuddy_platform_param("linux", "x86_64").is_err());

        let dsh_win = static_installer_spec("dsh", "windows", "x86_64").unwrap();
        assert_eq!(dsh_win.filename, "DeepSeek-Harness-Setup-x64.exe");
        assert_eq!(
            dsh_win.url,
            "https://download.deepseek.com/desktop/dsh-latest-windows-x64.exe"
        );
        assert!(validate_dsh_download_url(&dsh_win.url).is_ok());

        let dsh_mac_arm = static_installer_spec("dsh", "macos", "aarch64").unwrap();
        assert_eq!(dsh_mac_arm.filename, "DeepSeek-Harness-arm64.dmg");
        assert!(validate_dsh_download_url(&dsh_mac_arm.url).is_ok());

        let dsh_mac_x64 = static_installer_spec("dsh", "macos", "x86_64").unwrap();
        assert_eq!(dsh_mac_x64.filename, "DeepSeek-Harness-x64.dmg");
        assert!(static_installer_spec("dsh", "linux", "x86_64").is_err());

        assert!(validate_dsh_download_url("http://download.deepseek.com/desktop/a.exe").is_err());
        assert!(validate_dsh_download_url("https://deepseek.com.evil.org/a.exe").is_err());

        let claude_win_x64 = static_installer_spec("claude-desktop", "windows", "x86_64").unwrap();
        assert_eq!(claude_win_x64.filename, "Claude-Desktop-Setup-x64.exe");
        assert!(claude_win_x64.url.ends_with("/Claude-Setup-x64.exe"));

        let claude_win_arm64 =
            static_installer_spec("claude-desktop", "windows", "aarch64").unwrap();
        assert_eq!(claude_win_arm64.filename, "Claude-Desktop-Setup-arm64.exe");

        let claude_mac = static_installer_spec("claude-desktop", "macos", "aarch64").unwrap();
        assert_eq!(claude_mac.filename, "Claude-Desktop.dmg");
        assert!(static_installer_spec("claude-desktop", "linux", "x86_64").is_err());

        let oc_win_x64 = static_installer_spec("opencode", "windows", "x86_64").unwrap();
        assert_eq!(oc_win_x64.filename, "OpenCode-Desktop-Setup-x64.exe");
        let oc_mac_arm = static_installer_spec("opencode", "macos", "aarch64").unwrap();
        assert_eq!(oc_mac_arm.filename, "OpenCode-Desktop-arm64.dmg");
        assert!(static_installer_spec("opencode", "linux", "x86_64").is_err());

        let codex_win_x64 = static_installer_spec("codex", "windows", "x86_64").unwrap();
        assert_eq!(codex_win_x64.filename, "Codex-Desktop-x64.msix");
        assert_eq!(
            codex_win_x64.url,
            "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix"
        );
        assert!(validate_codex_download_url(&codex_win_x64.url).is_ok());

        let codex_win_arm64 = static_installer_spec("codex", "windows", "aarch64").unwrap();
        assert_eq!(codex_win_arm64.filename, "Codex-Desktop-arm64.msix");
        assert!(validate_codex_download_url(&codex_win_arm64.url).is_ok());

        let codex_mac_arm = static_installer_spec("codex", "macos", "aarch64").unwrap();
        assert_eq!(codex_mac_arm.filename, "Codex-Desktop-arm64.dmg");
        assert_eq!(
            codex_mac_arm.url,
            "https://persistent.oaistatic.com/codex-app-prod/Codex.dmg"
        );
        assert!(validate_codex_download_url(&codex_mac_arm.url).is_ok());
        assert!(static_installer_spec("codex", "macos", "x86_64").is_err());
        assert!(static_installer_spec("codex", "linux", "x86_64").is_err());

        assert!(validate_codex_download_url(
            "http://persistent.oaistatic.com/codex-app-prod/Codex.dmg"
        )
        .is_err());
        assert!(validate_codex_download_url("https://oaistatic.com.evil.org/Codex.dmg").is_err());
        assert_eq!(desktop_display_name("codex"), "Codex 桌面端");
        assert_eq!(desktop_display_name("kimi"), "Kimi Code 桌面端");

        let kimi_win_yaml = "\
version: 1.6.0\n\
files:\n\
  - url: binaries/1.6.0/KimiCode-1.6.0-win-x64.exe\n\
    size: 152686536\n\
path: binaries/1.6.0/KimiCode-1.6.0-win-x64.exe\n";
        let kimi_win = parse_kimi_latest_yaml(
            kimi_win_yaml,
            "https://code.kimi.com/kimi-code/desktop/",
            "windows",
            "x86_64",
        )
        .unwrap();
        assert_eq!(kimi_win.version.as_deref(), Some("1.6.0"));
        assert_eq!(
            kimi_win.url,
            "https://code.kimi.com/kimi-code/desktop/binaries/1.6.0/KimiCode-1.6.0-win-x64.exe"
        );
        assert_eq!(kimi_win.filename, "KimiCode-Desktop-Setup-1.6.0.exe");

        let kimi_mac_yaml = "\
version: 1.6.0\n\
files:\n\
  - url: binaries/1.6.0/KimiCode-1.6.0-mac-arm64.zip\n\
  - url: binaries/1.6.0/KimiCode-1.6.0-mac-arm64.dmg\n\
  - url: binaries/1.6.0/KimiCode-1.6.0-mac-x64.dmg\n";
        let kimi_mac_arm = parse_kimi_latest_yaml(
            kimi_mac_yaml,
            "https://code.kimi.com/kimi-code/desktop/",
            "macos",
            "aarch64",
        )
        .unwrap();
        assert!(kimi_mac_arm.url.ends_with("/KimiCode-1.6.0-mac-arm64.dmg"));
        let kimi_mac_x64 = parse_kimi_latest_yaml(
            kimi_mac_yaml,
            "https://code.kimi.com/kimi-code/desktop/",
            "macos",
            "x86_64",
        )
        .unwrap();
        assert!(kimi_mac_x64.url.ends_with("/KimiCode-1.6.0-mac-x64.dmg"));
        assert!(validate_kimi_download_url("https://kimi.com.evil.org/Kimi.exe").is_err());
        assert!(kimi_latest_yaml_filename("linux").is_err());
        assert!(is_plausible_desktop_exe_name(
            "Kimi Code.exe",
            "Kimi Code.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "KimiCode.exe",
            "Kimi Code.exe"
        ));

        assert!(static_installer_spec("claude", "windows", "x86_64").is_err());
        assert!(static_installer_spec("gemini", "macos", "aarch64").is_err());
    }

    #[test]
    fn cli_launcher_cmd_script_builder_formats_utf8_and_escapes_percent() {
        let script = build_cli_launcher_cmd_script(
            "DeepSeek (dsh)",
            "dsh",
            Path::new(r"C:\Users\100%User\.cc-switch\runtimes\node\current"),
            Path::new(r"C:\Users\100%User\.cc-switch\runtimes\npm-global"),
            Some(Path::new(r"C:\Tools\dsh\bin")),
        );

        assert!(script.starts_with("@chcp 65001>nul\r\n@echo off\r\n"));
        assert!(script.contains("title DeepSeek (dsh) - 诛冬AI管家\r\n"));
        assert!(script.contains(
            r#"set "PATH=C:\Users\100%%User\.cc-switch\runtimes\node\current;C:\Users\100%%User\.cc-switch\runtimes\npm-global;C:\Tools\dsh\bin;%LOCALAPPDATA%\omp;%USERPROFILE%\.local\bin;%APPDATA%\npm;%PATH%""#
        ));
        assert!(script.ends_with("\r\ndsh\r\n"));
    }

    #[test]
    fn powershell_escaping_and_utf16le_base64_roundtrip() {
        assert_eq!(escape_ps_single_quote("O'Reilly's App"), "O''Reilly''s App");
        assert_eq!(escape_ps_single_quote("Claude Code"), "Claude Code");

        let sample = "$title = '诛冬AI管家 - O''Brien'";
        let encoded = encode_powershell_utf16le_base64(sample);
        use base64::Engine;
        let decoded_bytes = base64::engine::general_purpose::STANDARD
            .decode(&encoded)
            .unwrap();
        assert_eq!(decoded_bytes.len() % 2, 0);
        let units: Vec<u16> = decoded_bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let decoded = String::from_utf16(&units).unwrap();
        assert_eq!(decoded, sample);
    }

    #[test]
    fn cli_launch_commands_prepend_paths_safely_on_both_platforms() {
        let win_dirs = vec![
            PathBuf::from(r"C:\Users\张三\.cc-switch\runtimes\npm-global"),
            PathBuf::from(r"C:\Users\100%\node"),
        ];
        let win_cmd = build_windows_cli_launch_command("claude", &win_dirs);
        assert!(win_cmd.starts_with("chcp 65001>nul\r\n"));
        assert!(win_cmd.contains(
            r#"set "PATH=C:\Users\张三\.cc-switch\runtimes\npm-global;C:\Users\100%%\node;%PATH%""#
        ));
        assert!(win_cmd.ends_with("\r\ncall claude"));

        let unix_dirs = vec![
            PathBuf::from("/Users/alice/my dir"),
            PathBuf::from("/Users/o'brien/.cc-switch/runtimes/node/current/bin"),
        ];
        let unix_cmd = build_unix_cli_launch_command("codex", &unix_dirs);
        assert_eq!(
            unix_cmd,
            "export PATH='/Users/alice/my dir:/Users/o'\"'\"'brien/.cc-switch/runtimes/node/current/bin':\"$PATH\"; codex"
        );
    }

    #[test]
    fn cli_shortcut_and_launch_specs_cover_all_expected_tools() {
        for app in [
            "claude", "codex", "dsh", "opencode", "openclaw", "gemini", "kimi", "hermes", "pi",
            "omp",
        ] {
            assert!(
                cli_launch_spec(app).is_some(),
                "missing cli_launch_spec: {app}"
            );
            assert!(
                cli_shortcut_spec(app).is_some(),
                "missing cli_shortcut_spec: {app}"
            );
        }
        for extra in ["grok", "mcode", "codebuddy", "qoder", "qodercn"] {
            assert!(
                cli_shortcut_spec(extra).is_some(),
                "missing extra cli_shortcut_spec: {extra}"
            );
        }
    }

    #[test]
    fn version_sanitization_and_extension_inference_are_safe() {
        assert_eq!(
            sanitize_version_for_filename(Some("1.2.3-beta.1")),
            "1.2.3-beta.1"
        );
        assert_eq!(
            sanitize_version_for_filename(Some("../evil/1.0")),
            "evil1.0"
        );
        assert_eq!(sanitize_version_for_filename(None), "latest");

        let url_exe = url::Url::parse("https://cdn.workbuddy.cn/WorkBuddy-1.0.exe?sig=1").unwrap();
        assert_eq!(infer_installer_extension(&url_exe, "windows"), "exe");
        let url_zip = url::Url::parse("https://cdn.workbuddy.cn/WorkBuddy-1.0.zip").unwrap();
        assert_eq!(infer_installer_extension(&url_zip, "macos"), "zip");
        let url_none = url::Url::parse("https://cdn.workbuddy.cn/download").unwrap();
        assert_eq!(infer_installer_extension(&url_none, "macos"), "dmg");
    }

    #[test]
    fn installer_flight_guard_blocks_concurrent_duplicate_and_releases_on_drop() {
        let key = format!("test-app-{}", uuid::Uuid::new_v4());
        {
            let _guard = acquire_installer_flight(&key).expect("first lock succeeds");
            assert!(acquire_installer_flight(&key).is_err());
        }
        assert!(acquire_installer_flight(&key).is_ok());
    }

    #[test]
    fn optional_sha256_validation_and_cmd_title_escaping_work() {
        assert_eq!(normalize_optional_sha256(None).unwrap(), None);
        assert_eq!(
            normalize_optional_sha256(Some("   ".to_string())).unwrap(),
            None
        );
        let valid_hash = "A".repeat(64);
        assert_eq!(
            normalize_optional_sha256(Some(valid_hash)).unwrap(),
            Some("a".repeat(64))
        );
        assert!(normalize_optional_sha256(Some("not-hex".to_string())).is_err());
        assert!(normalize_optional_sha256(Some("a".repeat(63))).is_err());

        assert_eq!(escape_cmd_title("A & B | 100%\r\n"), "A ^& B ^| 100%%");
        assert_eq!(escape_cmd_title("DeepSeek (dsh)"), "DeepSeek (dsh)");

        assert!(is_plausible_desktop_exe_name(
            "WorkBuddy.exe",
            "WorkBuddy.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "WorkBuddy-app.exe",
            "WorkBuddy.exe"
        ));
        assert_eq!(
            escape_applescript_string(r#"App "Test" \Name"#),
            r#"App \"Test\" \\Name"#
        );
        assert!(is_plausible_desktop_exe_name("claude.exe", "Claude.exe"));
        assert!(is_plausible_desktop_exe_name(
            "OpenCode Desktop.exe",
            "OpenCode.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "DeepSeek Harness.exe",
            "DeepSeek Harness.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "deepseek-harness.exe",
            "DeepSeek Harness.exe"
        ));
        assert_eq!(cli_launch_spec("dsh").unwrap().cli_cmd, "dsh web");
        assert_eq!(desktop_display_name("dsh"), "DeepSeek 桌面端");
        assert_eq!(desktop_display_name("dsh-desktop"), "DSH Desktop");
        assert!(is_plausible_desktop_exe_name(
            "DSH NEXT.exe",
            "DSH NEXT.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "DSH Desktop.exe",
            "DSH NEXT.exe"
        ));
        assert!(is_plausible_desktop_exe_name(
            "DSH Desktop Beta.exe",
            "DSH NEXT.exe"
        ));
        assert!(!is_plausible_desktop_exe_name(
            "dsh-desktop.exe",
            "DeepSeek Harness.exe"
        ));
        assert!(!is_plausible_desktop_exe_name(
            "wb-switch-rust.exe",
            "WorkBuddy.exe"
        ));
        assert!(!is_plausible_desktop_exe_name(
            "WorkBuddySwitch.exe",
            "WorkBuddy.exe"
        ));
        assert!(!is_plausible_desktop_exe_name(
            "WorkBuddy-Setup-1.0.exe",
            "WorkBuddy.exe"
        ));
        assert!(!is_plausible_desktop_exe_name(
            "unins000.exe",
            "WorkBuddy.exe"
        ));
    }

    #[test]
    fn dsh_desktop_download_url_allowlist_and_release_parsers_work() {
        for ok_url in [
            "https://www.dshdesktop.cn/api/downloads/windows?fromweb=1&channel=next",
            "https://modelscope.cn/models/t4wefan/deepseek-harness-desktop/resolve/master/DSH-NEXT-2.0.24-next-x64-Setup.exe",
            "https://cdn-lfs-cn-1.modelscope.cn/prod/lfs-objects/80/47/abc?filename=DSH-NEXT.exe",
            "https://github.com/anywhere-labs/dsh-desktop/releases/download/v2.0.24-next/DSH-NEXT-2.0.24-next-x64-Setup.exe",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2",
        ] {
            assert!(
                validate_dsh_desktop_download_url(ok_url).is_ok(),
                "expected allowed URL: {ok_url}"
            );
        }
        for bad_url in [
            "http://www.dshdesktop.cn/api/downloads/windows",
            "https://dshdesktop.cn.evil.org/setup.exe",
            "https://modelscope.cn.attacker.com/setup.exe",
            "https://127.0.0.1/setup.exe",
            "https://user:pass@github.com/anywhere-labs/dsh-desktop/releases/latest",
        ] {
            assert!(
                validate_dsh_desktop_download_url(bad_url).is_err(),
                "expected rejected URL: {bad_url}"
            );
        }

        assert!(dsh_desktop_web_download_url("windows", "x86_64")
            .unwrap()
            .contains("windows?fromweb=1&channel=next"));
        assert!(dsh_desktop_web_download_url("macos", "aarch64")
            .unwrap()
            .contains("arch=arm64"));
        assert!(dsh_desktop_web_download_url("macos", "x86_64")
            .unwrap()
            .contains("arch=x64"));
        assert!(dsh_desktop_web_download_url("linux", "x86_64").is_err());

        let ms_spec = parse_dsh_desktop_spec_from_url(
            "https://modelscope.cn/models/t4wefan/deepseek-harness-desktop/resolve/master/DSH-NEXT-2.0.24-next-x64-Setup.exe",
            "windows",
            "x86_64",
        )
        .unwrap();
        assert_eq!(ms_spec.version.as_deref(), Some("2.0.24-next"));
        assert_eq!(ms_spec.filename, "DSH-Desktop-2.0.24-next-x64-Setup.exe");

        let ms_arm_spec = parse_dsh_desktop_spec_from_url(
            "https://modelscope.cn/models/t4wefan/deepseek-harness-desktop/resolve/master/DSH-NEXT-2.0.24-next-arm64-Setup.exe",
            "windows",
            "aarch64",
        )
        .unwrap();
        assert_eq!(
            ms_arm_spec.filename,
            "DSH-Desktop-2.0.24-next-arm64-Setup.exe"
        );

        let release_json = r#"{
            "tag_name": "v2.0.24-next",
            "assets": [
                {
                    "name": "DSH-NEXT-2.0.24-next-x64-Setup.exe",
                    "browser_download_url": "https://github.com/anywhere-labs/dsh-desktop/releases/download/v2.0.24-next/DSH-NEXT-2.0.24-next-x64-Setup.exe"
                },
                {
                    "name": "DSH-NEXT-2.0.24-next-arm64.dmg",
                    "browser_download_url": "https://github.com/anywhere-labs/dsh-desktop/releases/download/v2.0.24-next/DSH-NEXT-2.0.24-next-arm64.dmg"
                },
                {
                    "name": "DSH-NEXT-2.0.24-next-x64.dmg",
                    "browser_download_url": "https://github.com/anywhere-labs/dsh-desktop/releases/download/v2.0.24-next/DSH-NEXT-2.0.24-next-x64.dmg"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/anywhere-labs/dsh-desktop/releases/download/v2.0.24-next/SHA256SUMS.txt"
                }
            ]
        }"#;
        let (win_spec, win_asset, sums_url) =
            parse_dsh_desktop_github_release(release_json, "windows", "x86_64").unwrap();
        assert_eq!(win_spec.version.as_deref(), Some("2.0.24-next"));
        assert_eq!(win_asset, "DSH-NEXT-2.0.24-next-x64-Setup.exe");
        assert!(sums_url.is_some());

        let (mac_arm_spec, _, _) =
            parse_dsh_desktop_github_release(release_json, "macos", "aarch64").unwrap();
        assert!(mac_arm_spec.url.ends_with("-arm64.dmg"));
        let (mac_x64_spec, _, _) =
            parse_dsh_desktop_github_release(release_json, "macos", "x86_64").unwrap();
        assert!(mac_x64_spec.url.ends_with("-x64.dmg"));

        let sums_body = "8047a82ea030da0616f69dcc2223394e1194033a3503ab45f15fd6abc8179803  DSH-NEXT-2.0.24-next-x64-Setup.exe\n";
        assert_eq!(
            parse_sha256sums_for_file(sums_body, "DSH-NEXT-2.0.24-next-x64-Setup.exe").as_deref(),
            Some("8047a82ea030da0616f69dcc2223394e1194033a3503ab45f15fd6abc8179803")
        );
        assert_eq!(parse_sha256sums_for_file(sums_body, "missing.exe"), None);
    }

    #[test]
    fn is_msix_installer_path_matches_msix_and_msixbundle_case_insensitively() {
        assert!(is_msix_installer_path(Path::new(
            r"C:\Users\Alice\Downloads\Codex-Desktop-x64.msix"
        )));
        assert!(is_msix_installer_path(Path::new(
            r"C:\Users\Alice\Downloads\ChatGPT-arm64.MSIX"
        )));
        assert!(is_msix_installer_path(Path::new(
            "/tmp/AppPackage.MsixBundle"
        )));
        assert!(!is_msix_installer_path(Path::new(
            r"C:\Users\Alice\Downloads\Claude-Setup-x64.exe"
        )));
        assert!(!is_msix_installer_path(Path::new("/tmp/Codex.dmg")));
        assert!(!is_msix_installer_path(Path::new("/tmp/msix")));
    }

    #[test]
    fn diagnose_windows_msix_install_error_maps_uac_and_all_hresult_codes() {
        // 1. Explicit UAC cancellation flag
        let uac_flag = diagnose_windows_msix_install_error("Codex 桌面端", "", true);
        assert!(!uac_flag.should_open_store_fallback);
        assert!(uac_flag.user_message.contains("已取消 Windows 管理员授权"));
        assert!(uac_flag.user_message.contains("Codex 桌面端"));

        // 2. UAC cancellation detected via error text (1223 / English / Chinese)
        for msg in [
            "LAUNCH_ERR:1223:The operation was canceled by the user.",
            "The operation was canceled by the user.",
            "操作已被用户取消。",
        ] {
            let diag = diagnose_windows_msix_install_error("Codex 桌面端", msg, false);
            assert!(!diag.should_open_store_fallback, "msg={msg}");
            assert!(
                diag.user_message.contains("已取消 Windows 管理员授权"),
                "msg={msg}"
            );
        }

        // 3. 0x80070422 (AppXSVC disabled)
        let svc = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            "Deployment failed with HRESULT: 0x80070422, The service cannot be started",
            false,
        );
        assert!(!svc.should_open_store_fallback);
        assert!(svc.user_message.contains("0x80070422"));
        assert!(svc.user_message.contains("AppXSVC"));

        // 4. 0x80073CF3 (missing framework dependency, case-insensitive)
        let dep = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            "Add-AppxPackage : Deployment failed with HRESULT: 0x80073cf3, Package failed updates",
            false,
        );
        assert!(dep.should_open_store_fallback);
        assert!(dep.user_message.contains("0x80073CF3"));
        assert!(dep.user_message.contains("Microsoft Store"));

        // 5. 0x80073CFF (sideloading disabled)
        let policy = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            "HRESULT: 0x80073CFF sideloading policy",
            false,
        );
        assert!(policy.should_open_store_fallback);
        assert!(policy.user_message.contains("0x80073CFF"));
        assert!(policy.user_message.contains("开发人员模式"));

        // 6. 0x80073D02 (resources in use)
        let in_use = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            "error 0x80073D02: Unable to install because resources are in use",
            false,
        );
        assert!(!in_use.should_open_store_fallback);
        assert!(in_use.user_message.contains("0x80073D02"));

        // 7. 0x800B0109 (untrusted certificate chain)
        let cert = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            "HRESULT 0x800B0109: untrusted root",
            false,
        );
        assert!(cert.should_open_store_fallback);
        assert!(cert.user_message.contains("0x800B0109"));

        // 8. Default fallback: sanitizes multiline/long error snippet <= 220 chars and enables store fallback
        let long_raw = format!("line1\r\n\tline2  {}", "X".repeat(300));
        let fallback = diagnose_windows_msix_install_error("Codex 桌面端", &long_raw, false);
        assert!(fallback.should_open_store_fallback);
        assert!(!fallback.user_message.contains('\n'));
        assert!(!fallback.user_message.contains('\r'));
        assert!(fallback.user_message.contains("line1 line2"));
        let snippet = sanitize_msix_error_snippet(&long_raw);
        assert!(snippet.chars().count() <= 220);
        assert!(snippet.ends_with("..."));

        // 9. Paths/strings containing "1223" (e.g. username C:\Users\12234\...) must NOT be misclassified as UAC cancel,
        // while explicit Win32/HRESULT 1223 errors ARE classified as UAC cancel.
        let user_path_err = diagnose_windows_msix_install_error(
            "Codex 桌面端",
            r"Failed to read package C:\Users\12234\Downloads\Codex-Desktop-x64.msix",
            false,
        );
        assert!(user_path_err.should_open_store_fallback);
        assert!(
            !user_path_err
                .user_message
                .contains("已取消 Windows 管理员授权"),
            "username containing 1223 must not match UAC cancel: {}",
            user_path_err.user_message
        );
        for explicit_uac in [
            "Deployment failed with HRESULT: 0x800704C7",
            "Win32 error 1223 while starting elevated process",
        ] {
            let diag = diagnose_windows_msix_install_error("Codex 桌面端", explicit_uac, false);
            assert!(!diag.should_open_store_fallback, "msg={explicit_uac}");
            assert!(
                diag.user_message.contains("已取消 Windows 管理员授权"),
                "msg={explicit_uac}"
            );
        }
    }

    fn build_synthetic_pe(magic: u16, subsystem: u16) -> Vec<u8> {
        let pe_offset: usize = 0x80;
        let mut buf = vec![0u8; pe_offset + 94];
        buf[0..2].copy_from_slice(b"MZ");
        buf[60..64].copy_from_slice(&(pe_offset as u32).to_le_bytes());
        buf[pe_offset..pe_offset + 4].copy_from_slice(b"PE\0\0");
        // SizeOfOptionalHeader at pe_offset + 20
        let opt_size: u16 = if magic == 0x020b { 240 } else { 224 };
        buf[pe_offset + 20..pe_offset + 22].copy_from_slice(&opt_size.to_le_bytes());
        let opt = pe_offset + 24;
        buf[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
        buf[opt + 68..opt + 70].copy_from_slice(&subsystem.to_le_bytes());
        buf
    }

    #[test]
    fn windows_pe_subsystem_and_cli_path_filtering_work() {
        let gui_pe64 = build_synthetic_pe(0x020b, IMAGE_SUBSYSTEM_WINDOWS_GUI);
        let gui_pe32 = build_synthetic_pe(0x010b, IMAGE_SUBSYSTEM_WINDOWS_GUI);
        let console_pe64 = build_synthetic_pe(0x020b, 3);
        let console_pe32 = build_synthetic_pe(0x010b, 3);

        assert_eq!(parse_pe_subsystem(&gui_pe64), Some(2));
        assert_eq!(parse_pe_subsystem(&gui_pe32), Some(2));
        assert_eq!(parse_pe_subsystem(&console_pe64), Some(3));
        assert_eq!(parse_pe_subsystem(&console_pe32), Some(3));
        assert_eq!(parse_pe_subsystem(b"not a pe file"), None);
        assert_eq!(parse_pe_subsystem(b"MZ\0\0"), None);

        let dir = tempfile::tempdir().unwrap();
        let gui_exe = dir.path().join("Claude.exe");
        std::fs::write(&gui_exe, &gui_pe64).unwrap();
        assert!(is_windows_gui_executable(&gui_exe));

        let gui32_exe = dir.path().join("OpenCode.exe");
        std::fs::write(&gui32_exe, &gui_pe32).unwrap();
        assert!(is_windows_gui_executable(&gui32_exe));

        let console_exe = dir.path().join("claude-cli.exe");
        std::fs::write(&console_exe, &console_pe64).unwrap();
        assert!(!is_windows_gui_executable(&console_exe));

        let non_pe = dir.path().join("fake.exe");
        std::fs::write(&non_pe, b"#!/bin/sh\necho hi\n").unwrap();
        assert!(!is_windows_gui_executable(&non_pe));

        // Even a valid GUI PE placed under known CLI binary paths must be rejected.
        for rel in [
            ".local/bin/claude.exe",
            ".opencode/bin/opencode.exe",
            "Programs/OpenAI/Codex/bin/codex.exe",
            "node_modules/@openai/codex/bin/codex.exe",
            "runtimes/npm-global/claude.exe",
        ] {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, &gui_pe64).unwrap();
            assert!(
                !is_windows_gui_executable(&p),
                "CLI path must be rejected: {}",
                p.display()
            );
        }
    }

    #[test]
    fn squirrel_app_version_sorting_is_numeric_not_lexicographical() {
        assert_eq!(
            compare_squirrel_app_dir_names("app-1.10.0", "app-1.9.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_squirrel_app_dir_names("app-10.0.0", "app-2.9.9"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_squirrel_app_dir_names("app-1.2.10", "app-1.2.2"),
            std::cmp::Ordering::Greater
        );

        let dir = tempfile::tempdir().unwrap();
        let gui_pe = build_synthetic_pe(0x020b, IMAGE_SUBSYSTEM_WINDOWS_GUI);
        let console_pe = build_synthetic_pe(0x020b, 3);
        for (subdir, bytes) in [
            ("app-1.9.0", &gui_pe),
            ("app-1.10.0", &gui_pe),
            ("app-1.2.0", &gui_pe),
            ("app-2.0.0", &console_pe), // console binary must be skipped
        ] {
            let sub = dir.path().join(subdir);
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join("claude.exe"), bytes).unwrap();
        }
        let newest = find_newest_app_subdir_exe(dir.path(), "claude.exe")
            .expect("should select newest GUI Squirrel subdir");
        assert_eq!(newest, dir.path().join("app-1.10.0").join("claude.exe"));
    }

    #[test]
    fn macos_bundle_path_and_plist_helpers_handle_binary_plist_and_exclusions() {
        let mut bplist = b"bplist00\xff\xfe\x80".to_vec();
        bplist.extend_from_slice(b"CFBundleIdentifier\x00com.openai.codex\x00");
        assert!(bytes_contain_subslice(&bplist, b"com.openai.codex"));
        assert!(!bytes_contain_subslice(&bplist, b"com.openai.chat"));

        assert!(is_excluded_macos_bundle_path(Path::new(
            "/Volumes/Codex/ChatGPT.app"
        )));
        assert!(is_excluded_macos_bundle_path(Path::new(
            "/Users/alice/.Trash/Claude.app"
        )));
        assert!(!is_excluded_macos_bundle_path(Path::new(
            "/Applications/ChatGPT.app"
        )));

        assert_eq!(
            macos_app_process_pattern("Claude"),
            r"/Claude\.app/Contents/MacOS/"
        );
        assert_eq!(
            macos_bundle_process_pattern(Path::new("/Applications/DSH NEXT.app")),
            r"/Applications/DSH NEXT\.app/Contents/MacOS/"
        );
    }

    #[test]
    fn elevated_msix_encoded_command_embeds_base64_paths_uses_guid_and_rejects_control_chars() {
        use base64::Engine;

        let msix = Path::new(r"C:\Users\O'Brien ‘张三’\Downloads\Codex-Desktop-x64.msix");
        let status = Path::new(r"C:\Temp\zhudong-msix-status-abc.txt");
        let encoded = build_elevated_msix_encoded_command(msix, status).unwrap();
        assert!(encoded.is_ascii());
        assert!(
            encoded.len() < 8000,
            "encoded command should stay well under Windows command-line limits: {}",
            encoded.len()
        );

        let raw_utf16 = base64::engine::general_purpose::STANDARD
            .decode(&encoded)
            .unwrap();
        assert_eq!(raw_utf16.len() % 2, 0);
        let u16s: Vec<u16> = raw_utf16
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let script = String::from_utf16(&u16s).unwrap();
        assert!(script.contains("[Guid]::NewGuid().ToString('N')"));
        assert!(!script.contains("+$PID") && !script.contains("+ $PID"));
        assert!(script.contains("FromBase64String('"));
        assert!(!script.contains("O'Brien"));

        assert!(
            build_elevated_msix_encoded_command(Path::new("C:\\bad\npath.msix"), status).is_err()
        );
        assert!(
            build_elevated_msix_encoded_command(msix, Path::new("C:\\bad\0status.txt")).is_err()
        );
    }

    #[test]
    fn installer_download_url_validator_covers_all_apps_and_rejects_untrusted_redirects() {
        for (app_id, ok_url) in [
            ("workbuddy", "https://cdn.workbuddy.cn/setup.exe"),
            ("dsh", "https://download.deepseek.com/desktop/dsh.exe"),
            ("dsh-desktop", "https://cdn-lfs-cn-1.modelscope.cn/pkg.exe"),
            (
                "codex",
                "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix",
            ),
            ("kimi", "https://code.kimi.com/kimi-code/desktop/Kimi.exe"),
            (
                "claude-desktop",
                "https://storage.googleapis.com/osprey/Claude.exe",
            ),
            (
                "opencode",
                "https://objects.githubusercontent.com/release/opencode.exe",
            ),
        ] {
            assert!(
                validate_installer_download_url(app_id, ok_url).is_ok(),
                "{app_id} should accept {ok_url}"
            );
            assert!(
                validate_installer_download_url(app_id, "https://evil.attacker.example/setup.exe")
                    .is_err(),
                "{app_id} must reject untrusted redirect host"
            );
            assert!(
                validate_installer_download_url(app_id, "http://download.deepseek.com/setup.exe")
                    .is_err(),
                "{app_id} must reject http downgrade"
            );
            assert!(
                validate_installer_download_url(app_id, "https://127.0.0.1/setup.exe").is_err(),
                "{app_id} must reject loopback IP literal"
            );
        }
        assert!(validate_installer_download_url("unknown-app", "https://github.com/a").is_err());

        assert!(validate_windows_uri("ms-windows-store://pdp/?ProductId=9PLM9XGG6VKS").is_ok());
        assert!(validate_windows_uri("https://zdai.xyz/client/").is_ok());
        for bad_uri in [
            "",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-windows-store://pdp/?ProductId=1&calc.exe",
            "https://zdai.xyz/?a=1|calc",
            "https://zdai.xyz/%PATH%",
            "https://zdai.xyz/\ncalc",
        ] {
            assert!(validate_windows_uri(bad_uri).is_err(), "bad_uri={bad_uri}");
        }
    }
}
