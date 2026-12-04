//! 安装 / 升级 / 卸载过程的进度上报。
//!
//! 所有写入按全局锁串行（见 `ToolLifecycleCoordinator`），一个慢的升级会让其余的
//! 排队等待；安装脚本又是静默执行的。没有这些事件时界面上只有转圈，用户分不清
//! 「在下载一个 100 MB 的包」「排在别人后面」和「真卡住了」。

use crate::sync_utils::MutexExt;
use regex::Regex;
use serde::Serialize;
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub(super) const TOOL_LIFECYCLE_PROGRESS_EVENT: &str = "tool-lifecycle-progress";

/// 一行输出最多保留的字符数；界面上只显示一行，再长也看不全。
const MAX_LINE_CHARS: usize = 200;
/// 两次推送输出之间的最短间隔：带 `\r` 的进度条一秒能刷几十行。
const OUTPUT_THROTTLE: Duration = Duration::from_millis(150);
/// 单次安装 / 升级 / 卸载命令的最长执行时间（10 分钟），防止交互提示或卡死脚本永久锁死 `TOOL_LIFECYCLE`。
const LIFECYCLE_EXECUTION_TIMEOUT: Duration = Duration::from_secs(600);
/// 子进程退出后等待 stdout/stderr 管道读尽的宽限期，防止后台守护进程继承管道句柄导致死锁。
const PIPE_DRAIN_GRACE: Duration = Duration::from_secs(3);
/// 轮询子进程与管道读取线程状态的间隔。
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ToolLifecycleStage {
    /// 前面还有别的工具在安装或升级
    Queued,
    /// 轮到这次操作，命令已开始执行
    Running,
    /// 命令的最新一行输出
    Output,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ToolLifecycleProgressPayload {
    pub tools: Vec<String>,
    pub stage: ToolLifecycleStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
}

type Sink = Arc<dyn Fn(ToolLifecycleProgressPayload) + Send + Sync>;

/// 给一次操作涉及的工具发进度事件。克隆开销很小，可以分别交给排队回调和执行闭包。
#[derive(Clone)]
pub(super) struct ToolLifecycleProgress {
    tools: Vec<String>,
    sink: Sink,
}

impl ToolLifecycleProgress {
    pub fn from_app<R: tauri::Runtime>(app: tauri::AppHandle<R>, tools: &[&str]) -> Self {
        use tauri::Emitter;
        Self::with_sink(
            tools,
            Arc::new(move |payload| {
                match payload.stage {
                    ToolLifecycleStage::Queued => {
                        log::info!(
                            "[tool-lifecycle] {:?} 排队等待前一个写入结束",
                            payload.tools
                        )
                    }
                    ToolLifecycleStage::Running => {
                        log::info!("[tool-lifecycle] {:?} 开始执行", payload.tools)
                    }
                    ToolLifecycleStage::Output => {}
                }
                if let Err(e) = app.emit(TOOL_LIFECYCLE_PROGRESS_EVENT, payload) {
                    log::debug!("推送工具安装进度失败: {e}");
                }
            }),
        )
    }

    pub fn with_sink(tools: &[&str], sink: Sink) -> Self {
        Self {
            tools: tools.iter().map(|tool| tool.to_string()).collect(),
            sink,
        }
    }

    /// 测试用：不上报任何事件。
    #[cfg(all(test, target_os = "windows"))]
    pub fn noop() -> Self {
        Self::with_sink(&[], Arc::new(|_| {}))
    }

    fn send(&self, stage: ToolLifecycleStage, line: Option<String>, percent: Option<u8>) {
        (self.sink)(ToolLifecycleProgressPayload {
            tools: self.tools.clone(),
            stage,
            line,
            percent,
        });
    }

    pub fn queued(&self) {
        self.send(ToolLifecycleStage::Queued, None, None);
    }

    pub fn running(&self) {
        self.send(ToolLifecycleStage::Running, None, None);
    }

    pub fn output(&self, line: String) {
        let pct = extract_percent_from_line(&line);
        self.output_with_percent(line, pct);
    }

    pub fn output_with_percent(&self, line: String, percent: Option<u8>) {
        self.send(
            ToolLifecycleStage::Output,
            Some(line),
            percent.map(|p| p.min(100)),
        );
    }
}

/// 和 `Command::output()` 一样执行到结束并收齐 stdout / stderr，
/// 同时把清洗后的每一行（按 `\n` 或 `\r` 断行）节流后交给 `progress`。
/// 内置 10 分钟总执行超时（超时后整树终止）与 3 秒退出后管道排空宽限，
/// 防止卡死脚本或后台子进程继承管道句柄永久死锁 `TOOL_LIFECYCLE`。
pub(super) fn run_with_progress(
    command: Command,
    progress: &ToolLifecycleProgress,
) -> std::io::Result<Output> {
    run_with_progress_with_limits(
        command,
        progress,
        LIFECYCLE_EXECUTION_TIMEOUT,
        PIPE_DRAIN_GRACE,
    )
}

fn run_with_progress_with_limits(
    mut command: Command,
    progress: &ToolLifecycleProgress,
    execution_timeout: Duration,
    pipe_drain_grace: Duration,
) -> std::io::Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(not(target_os = "windows"))]
    super::tool_process::isolate_child_process_group(&mut command);

    let mut child = command.spawn()?;
    let throttle = Arc::new(LineThrottle::new(OUTPUT_THROTTLE));
    let tracker = Arc::new(Mutex::new(ProgressTracker::default()));
    let stopped = Arc::new(AtomicBool::new(false));
    let readers = [
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    ]
    .map(|pipe| {
        pipe.map(|pipe| {
            let progress = progress.clone();
            let throttle = throttle.clone();
            let tracker = tracker.clone();
            let stopped = stopped.clone();
            let captured = Arc::new(Mutex::new(Vec::new()));
            let captured_for_thread = captured.clone();
            let handle = std::thread::spawn(move || {
                read_lines(
                    pipe,
                    &progress,
                    &throttle,
                    &tracker,
                    &captured_for_thread,
                    &stopped,
                )
            });
            (handle, captured)
        })
    });

    let deadline = Instant::now() + execution_timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let Some(remaining) = deadline
                    .checked_duration_since(Instant::now())
                    .filter(|r| !r.is_zero())
                else {
                    stopped.store(true, Ordering::Relaxed);
                    if super::tool_process::terminate_child_tree(&mut child) {
                        let _ = child.wait();
                    }
                    drop(readers);
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        format!(
                            "命令执行超时（超过 {} 秒），已终止进程树",
                            execution_timeout.as_secs()
                        ),
                    ));
                };
                std::thread::sleep(remaining.min(WAIT_POLL_INTERVAL));
            }
            Err(err) => {
                stopped.store(true, Ordering::Relaxed);
                if super::tool_process::terminate_child_tree(&mut child) {
                    let _ = child.wait();
                }
                drop(readers);
                return Err(err);
            }
        }
    };

    let drain_deadline = Instant::now() + pipe_drain_grace;
    while readers
        .iter()
        .flatten()
        .any(|(handle, _)| !handle.is_finished())
    {
        let Some(remaining) = drain_deadline
            .checked_duration_since(Instant::now())
            .filter(|r| !r.is_zero())
        else {
            log::warn!(
                "[tool-lifecycle] 子进程已退出，但 stdout/stderr 管道在 {}s 内未关闭（可能有后台子进程继承了句柄），放弃继续等待",
                pipe_drain_grace.as_secs()
            );
            break;
        };
        std::thread::sleep(remaining.min(WAIT_POLL_INTERVAL));
    }
    stopped.store(true, Ordering::Relaxed);

    let [stdout, stderr] = readers.map(|reader| match reader {
        Some((handle, captured)) => {
            if handle.is_finished() {
                let _ = handle.join();
            }
            captured.lock_recover().clone()
        }
        None => Vec::new(),
    });
    // 最后一行可能因节流还没推出去；命令结束前补发，界面停在真正的最后一句。
    throttle.flush(progress);
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// 读完整个管道并持续写入 `captured`（失败时拼错误详情要用），边读边按行上报。
fn read_lines(
    mut pipe: Box<dyn Read + Send>,
    progress: &ToolLifecycleProgress,
    throttle: &LineThrottle,
    tracker: &Mutex<ProgressTracker>,
    captured: &Mutex<Vec<u8>>,
    stopped: &AtomicBool,
) {
    let mut pending = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        captured.lock_recover().extend_from_slice(&chunk[..read]);
        for &byte in &chunk[..read] {
            if byte == b'\n' || byte == b'\r' {
                offer_line(&pending, progress, throttle, tracker);
                pending.clear();
            } else {
                pending.push(byte);
            }
        }
    }
    if !stopped.load(Ordering::Relaxed) {
        offer_line(&pending, progress, throttle, tracker);
    }
}

fn offer_line(
    bytes: &[u8],
    progress: &ToolLifecycleProgress,
    throttle: &LineThrottle,
    tracker: &Mutex<ProgressTracker>,
) {
    if bytes.is_empty() {
        return;
    }
    if let Some(cleaned) = clean_progress_line(&super::decode_command_output(bytes)) {
        let (line, percent) = tracker.lock_recover().transform_line(cleaned);
        throttle.offer(line, percent, progress);
    }
}

/// 从单行输出提取结构化百分比（`0..=100`）：
/// - 优先匹配显式百分比（如 `45%`、`45.6%`、`(45%)`）；
/// - 其次匹配步骤标记（如 `[4/5]`，其中 `0 < k <= n <= 100`）。
pub(super) fn extract_percent_from_line(line: &str) -> Option<u8> {
    static PERCENT_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^0-9A-Za-z.%])(\d{1,3}(?:\.\d+)?)%(?:[^0-9A-Za-z]|$)")
            .expect("valid regex")
    });
    if let Some(val) = PERCENT_RE
        .captures(line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
    {
        return Some(val.round().clamp(0.0, 100.0) as u8);
    }

    static STEP_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[(\d{1,3})\s*/\s*(\d{1,3})\]").expect("valid regex"));
    STEP_RE.captures_iter(line).find_map(|caps| {
        let k = caps.get(1)?.as_str().parse::<u32>().ok()?;
        let n = caps.get(2)?.as_str().parse::<u32>().ok()?;
        (n <= 100 && (1..=n).contains(&k)).then_some(((k * 100) / n) as u8)
    })
}

/// 跨 stdout / stderr 共享的流式进度解析器：将 `npm http fetch` 与完成汇总行映射为
/// 人类可读文案和递增百分比，同时完全不修改 `captured` 原始字节。
#[derive(Default)]
struct ProgressTracker {
    npm_fetches: u32,
}

impl ProgressTracker {
    fn transform_line(&mut self, line: String) -> (String, Option<u8>) {
        if let Some(pkg) = parse_npm_http_fetch_package(&line) {
            self.npm_fetches = self.npm_fetches.saturating_add(1);
            let n = self.npm_fetches;
            let n_u64 = u64::from(n);
            let pct = (12 + (76 * n_u64) / (n_u64 + 12)).min(88) as u8;
            return (format!("正在下载依赖包（已完成 {n} 项）: {pkg}"), Some(pct));
        }
        if is_npm_install_summary_line(&line) {
            return (line, Some(96));
        }
        let pct = extract_percent_from_line(&line);
        (line, pct)
    }
}

fn parse_npm_http_fetch_package(line: &str) -> Option<String> {
    static NPM_HTTP_FETCH_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bnpm\s+http\s+fetch\s+GET\s+(?:200|304)\s+(https?://\S+)")
            .expect("valid regex")
    });
    let caps = NPM_HTTP_FETCH_RE.captures(line)?;
    let raw_url = caps.get(1)?.as_str();
    let parsed = url::Url::parse(raw_url).ok()?;
    extract_npm_package_from_url_path(parsed.path())
        .or_else(|| parsed.host_str().map(str::to_string))
}

fn extract_npm_package_from_url_path(path: &str) -> Option<String> {
    let decoded = decode_url_path_segment(path);
    let segments: Vec<&str> = decoded.split('/').filter(|seg| !seg.is_empty()).collect();
    let last = *segments.last()?;
    if last.to_ascii_lowercase().ends_with(".tgz") {
        return Some(last.to_string());
    }
    if let Some(pair) = segments
        .windows(2)
        .rev()
        .find(|pair| pair[0].starts_with('@') && pair[1] != "-")
    {
        return Some(format!("{}/{}", pair[0], pair[1]));
    }
    Some(last.to_string())
}

fn decode_url_path_segment(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(byte) = decode_percent_escape(bytes, i) {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_percent_escape(bytes: &[u8], idx: usize) -> Option<u8> {
    if *bytes.get(idx)? != b'%' {
        return None;
    }
    let hi = hex_val(*bytes.get(idx + 1)?)?;
    let lo = hex_val(*bytes.get(idx + 2)?)?;
    Some((hi << 4) | lo)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_npm_install_summary_line(line: &str) -> bool {
    static SUMMARY_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:added|changed)\s+\d+\s+packages?\b|\bup to date\b")
            .expect("valid regex")
    });
    SUMMARY_RE.is_match(line)
}

/// 去掉终端控制序列和不可见字符，过长截断；没有字母或数字的行（空行、纯框线）返回 `None`。
///
/// 转圈动画不一定用 `\r`：有的安装器（如 OpenCode）用「光标回行首 / 清行」序列在同一行
/// 重画，所有帧落在同一「行」里。这类序列之后的内容才是屏幕上最终看到的，取最后一段。
pub(super) fn clean_progress_line(raw: &str) -> Option<String> {
    static REDRAW: LazyLock<Regex> = LazyLock::new(|| {
        // 光标上移 / 左移 / 换行 / 定位，以及清屏、清行
        Regex::new(r"\x1b\[[0-?]*[ -/]*[ADEFGHJKf]").expect("valid regex")
    });
    REDRAW
        .split(raw)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .find_map(clean_segment)
}

fn clean_segment(raw: &str) -> Option<String> {
    static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
        // CSI（颜色、光标移动）与 OSC（窗口标题、超链接）序列
        Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-_]")
            .expect("valid regex")
    });
    let stripped = ESCAPES.replace_all(raw, "");
    let visible: String = stripped
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let line = visible.trim();
    if !line.chars().any(char::is_alphanumeric) {
        return None;
    }
    if line.chars().count() <= MAX_LINE_CHARS {
        return Some(line.to_string());
    }
    let mut truncated: String = line.chars().take(MAX_LINE_CHARS).collect();
    truncated.push('…');
    Some(truncated)
}

/// 间隔内来的行先记下最新一行，下一次放行或命令结束时再推。
struct LineThrottle {
    interval: Duration,
    state: Mutex<ThrottleState>,
}

struct ThrottleState {
    last_sent: Option<Instant>,
    held: Option<(String, Option<u8>)>,
}

impl LineThrottle {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            state: Mutex::new(ThrottleState {
                last_sent: None,
                held: None,
            }),
        }
    }

    fn offer(&self, line: String, percent: Option<u8>, progress: &ToolLifecycleProgress) {
        let send_now = {
            let mut state = self.state.lock_recover();
            let due = state
                .last_sent
                .is_none_or(|sent| sent.elapsed() >= self.interval);
            if due {
                state.last_sent = Some(Instant::now());
                state.held = None;
            } else {
                state.held = Some((line.clone(), percent));
            }
            due
        };
        if send_now {
            progress.output_with_percent(line, percent);
        }
    }

    fn flush(&self, progress: &ToolLifecycleProgress) {
        let held = self.state.lock_recover().held.take();
        if let Some((line, percent)) = held {
            progress.output_with_percent(line, percent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(
        tools: &[&str],
    ) -> (
        ToolLifecycleProgress,
        Arc<Mutex<Vec<ToolLifecycleProgressPayload>>>,
    ) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let progress = ToolLifecycleProgress::with_sink(
            tools,
            Arc::new(move |payload| sink_events.lock().unwrap().push(payload)),
        );
        (progress, events)
    }

    #[test]
    fn from_app_emits_events_listeners_receive() {
        use tauri::Listener;
        let app = tauri::test::mock_app();
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink = received.clone();
        app.listen_any(TOOL_LIFECYCLE_PROGRESS_EVENT, move |event| {
            sink.lock().unwrap().push(event.payload().to_string());
        });
        let progress = ToolLifecycleProgress::from_app(app.handle().clone(), &["gemini"]);
        progress.queued();
        progress.running();
        progress.output("added 1 package".into());
        let received = received.lock().unwrap();
        assert_eq!(
            *received,
            [
                r#"{"tools":["gemini"],"stage":"queued"}"#,
                r#"{"tools":["gemini"],"stage":"running"}"#,
                r#"{"tools":["gemini"],"stage":"output","line":"added 1 package"}"#,
            ]
        );
    }

    #[test]
    fn clean_progress_line_strips_escapes_and_truncates() {
        assert_eq!(
            clean_progress_line("\x1b[1;32m==>\x1b[0m [4/5] Installing\t pkg  "),
            Some("==> [4/5] Installing  pkg".to_string())
        );
        assert_eq!(
            clean_progress_line("\x1b]0;title\x07\x1b[2K   "),
            None,
            "只有控制序列的行不算输出"
        );
        // 用光标序列原地重画的转圈动画只留最后一帧；末尾的清行不吞掉前面的内容
        assert_eq!(
            clean_progress_line(
                "\x1b[?25l◒  Upgrading\x1b[999D\x1b[J◐  Upgrading\x1b[1G\x1b[2K◓  Upgrading\x1b[2K"
            ),
            Some("◓  Upgrading".to_string())
        );
        assert_eq!(clean_progress_line("│"), None, "纯框线不算输出");
        assert_eq!(clean_progress_line("└  Done"), Some("└  Done".to_string()));
        let long = "下".repeat(MAX_LINE_CHARS + 10);
        let cleaned = clean_progress_line(&long).unwrap();
        assert_eq!(cleaned.chars().count(), MAX_LINE_CHARS + 1);
        assert!(cleaned.ends_with('…'));
    }

    #[test]
    fn throttle_holds_fast_lines_and_flushes_the_last_one() {
        let (progress, events) = recording(&["codex"]);
        let throttle = LineThrottle::new(Duration::from_secs(60));
        throttle.offer("first".into(), Some(10), &progress);
        throttle.offer("second".into(), Some(50), &progress);
        throttle.offer("third".into(), Some(90), &progress);
        throttle.flush(&progress);
        throttle.flush(&progress);
        let received = events.lock().unwrap();
        let lines: Vec<_> = received
            .iter()
            .map(|event| (event.line.clone().unwrap(), event.percent))
            .collect();
        assert_eq!(
            lines,
            [
                ("first".to_string(), Some(10)),
                ("third".to_string(), Some(90))
            ]
        );
    }

    #[test]
    fn extract_percent_from_line_handles_percentages_and_steps() {
        assert_eq!(extract_percent_from_line("(45%)"), Some(45));
        assert_eq!(extract_percent_from_line("45.6%"), Some(46));
        assert_eq!(
            extract_percent_from_line(
                "正在下载内置 Node.js v24.23.0 LTS: 12.0 / 30.0 MB (40%, 8.5 MB/s)"
            ),
            Some(40)
        );
        assert_eq!(extract_percent_from_line("150%"), Some(100));
        assert_eq!(extract_percent_from_line("==> [4/5] Installing"), Some(80));
        assert_eq!(extract_percent_from_line("[1/4] Resolving"), Some(25));
        assert_eq!(extract_percent_from_line("added 1 package"), None);
        assert_eq!(extract_percent_from_line("plain status text"), None);
        assert_eq!(extract_percent_from_line("[0/5] invalid"), None);
        assert_eq!(extract_percent_from_line("[6/5] invalid"), None);
        assert_eq!(
            extract_percent_from_line("https://registry.npmjs.org/%40anthropic-ai%2fclaude-code"),
            None
        );
    }

    #[test]
    fn progress_tracker_transforms_npm_http_fetch_and_climbs_percent() {
        let mut tracker = ProgressTracker::default();

        let (line1, pct1) = tracker.transform_line(
            "npm http fetch GET 200 https://registry.npmjs.org/@anthropic-ai%2fclaude-code 120ms (cache miss)"
                .to_string(),
        );
        assert_eq!(
            line1,
            "正在下载依赖包（已完成 1 项）: @anthropic-ai/claude-code"
        );
        assert_eq!(pct1, Some(17));

        let (line2, pct2) = tracker.transform_line(
            "NPM HTTP FETCH GET 200 https://registry.npmmirror.com/openclaw/-/openclaw-2026.3.1.tgz 310ms"
                .to_string(),
        );
        assert_eq!(
            line2,
            "正在下载依赖包（已完成 2 项）: openclaw-2026.3.1.tgz"
        );
        assert_eq!(pct2, Some(22));
        assert!(pct2 > pct1);

        let mut prev = pct2.unwrap();
        for _ in 0..200 {
            let (_, pct) = tracker.transform_line(
                "npm http fetch GET 200 https://registry.npmmirror.com/dep/-/dep-1.0.0.tgz 10ms"
                    .to_string(),
            );
            let cur = pct.unwrap();
            assert!((prev..=88).contains(&cur));
            prev = cur;
        }

        // Non-npm step line keeps exact text while extracting percentage.
        let (step_line, step_pct) = tracker.transform_line("==> [4/5] Installing".to_string());
        assert_eq!(step_line, "==> [4/5] Installing");
        assert_eq!(step_pct, Some(80));
    }

    #[test]
    fn progress_tracker_marks_npm_summary_lines_at_96_percent() {
        let mut tracker = ProgressTracker::default();
        for summary in [
            "added 42 packages",
            "added 1 package in 2s",
            "changed 3 packages in 4s",
            "up to date, audited 10 packages in 1s",
        ] {
            let (line, pct) = tracker.transform_line(summary.to_string());
            assert_eq!(line, summary);
            assert_eq!(pct, Some(96), "{summary}");
        }
    }

    #[test]
    fn output_with_percent_serializes_percent_field_when_present() {
        let (progress, events) = recording(&["claude"]);
        progress.output("正在检测最快内置 Node.js 下载镜像 (2%)...".into());
        progress.output_with_percent("正在连接下载源并准备执行...".into(), Some(5));
        let events = events.lock().unwrap();
        assert_eq!(
            serde_json::to_string(&events[0]).unwrap(),
            r#"{"tools":["claude"],"stage":"output","line":"正在检测最快内置 Node.js 下载镜像 (2%)...","percent":2}"#
        );
        assert_eq!(
            serde_json::to_string(&events[1]).unwrap(),
            r#"{"tools":["claude"],"stage":"output","line":"正在连接下载源并准备执行...","percent":5}"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_with_progress_collects_output_and_reports_lines() {
        let (progress, events) = recording(&["claude"]);
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("printf 'downloading 10%%\\rdownloading 90%%\\n'; printf 'oops\\n' >&2; exit 3");
        let output = run_with_progress(command, &progress).unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stdout, b"downloading 10%\rdownloading 90%\n");
        assert_eq!(output.stderr, b"oops\n");
        let events = events.lock().unwrap();
        assert!(events
            .iter()
            .all(|event| event.stage == ToolLifecycleStage::Output && event.tools == ["claude"]));
        // 节流下中间行可能被跳过，但第一行与最后一行一定送达
        assert!(!events.is_empty());
        let last = events.last().unwrap().line.as_deref().unwrap();
        assert!(last == "oops" || last == "downloading 90%", "{last}");
    }

    #[cfg(unix)]
    #[test]
    fn run_with_progress_times_out_and_terminates_hung_child() {
        let (progress, _) = recording(&["claude"]);
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30"]);
        let started = Instant::now();
        let err = run_with_progress_with_limits(
            command,
            &progress,
            Duration::from_millis(200),
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout should kill child promptly instead of waiting out sleep"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_with_progress_returns_after_grace_when_background_child_holds_pipe() {
        let (progress, _) = recording(&["openclaw"]);
        let mut command = Command::new("sh");
        command.args(["-c", "echo installer-done; (sleep 5) & exit 0"]);
        let started = Instant::now();
        let output = run_with_progress_with_limits(
            command,
            &progress,
            Duration::from_secs(10),
            Duration::from_millis(250),
        )
        .expect("installer that leaves a background child should not deadlock");
        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("installer-done"),
            "captured stdout before pipe drain cutoff should be preserved"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "should return after pipe drain grace instead of waiting for background child"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn run_with_progress_times_out_and_terminates_hung_child_windows() {
        use std::os::windows::process::CommandExt;

        let (progress, _) = recording(&["claude"]);
        let mut command = Command::new(crate::zhudong::node_runtime::system32_exe("ping.exe"));
        command
            .args(["-n", "30", "127.0.0.1"])
            .creation_flags(super::super::CREATE_NO_WINDOW);
        let started = Instant::now();
        let err = run_with_progress_with_limits(
            command,
            &progress,
            Duration::from_millis(250),
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout should terminate child tree promptly on Windows"
        );
    }
}
