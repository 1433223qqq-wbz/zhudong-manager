use regex::Regex;
use std::sync::LazyLock;
use tauri::AppHandle;

use crate::config::write_text_file;
use crate::openclaw_config::get_openclaw_dir;

/// Allowed workspace filenames (whitelist for security)
const ALLOWED_FILES: &[&str] = &[
    "AGENTS.md",
    "SOUL.md",
    "USER.md",
    "IDENTITY.md",
    "TOOLS.md",
    "MEMORY.md",
    "HEARTBEAT.md",
    "BOOTSTRAP.md",
    "BOOT.md",
];

fn validate_filename(filename: &str) -> Result<(), String> {
    if !ALLOWED_FILES.contains(&filename) {
        return Err(format!(
            "Invalid workspace filename: {filename}. Allowed: {}",
            ALLOWED_FILES.join(", ")
        ));
    }
    Ok(())
}

// --- Daily memory files (memory/YYYY-MM-DD.md) ---

static DAILY_MEMORY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}\.md$").unwrap());

fn validate_daily_memory_filename(filename: &str) -> Result<(), String> {
    if !DAILY_MEMORY_RE.is_match(filename) {
        return Err(format!(
            "Invalid daily memory filename: {filename}. Expected: YYYY-MM-DD.md"
        ));
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyMemoryFileInfo {
    pub filename: String,
    pub date: String,
    pub size_bytes: u64,
    pub modified_at: u64,
    pub preview: String,
}

// --- Daily memory commands ---

/// List all daily memory files under `workspace/memory/`.
#[tauri::command]
pub async fn list_daily_memory_files() -> Result<Vec<DailyMemoryFileInfo>, String> {
    let memory_dir = get_openclaw_dir().join("workspace").join("memory");

    if !memory_dir.exists() {
        return Ok(Vec::new());
    }

    let mut files: Vec<DailyMemoryFileInfo> = Vec::new();

    let entries = std::fs::read_dir(&memory_dir)
        .map_err(|e| format!("Failed to read memory directory: {e}"))?;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".md") {
            continue;
        }

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }

        let date = name.trim_end_matches(".md").to_string();

        let size_bytes = meta.len();
        let modified_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let preview = std::fs::read_to_string(entry.path())
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect::<String>();

        files.push(DailyMemoryFileInfo {
            filename: name,
            date,
            size_bytes,
            modified_at,
            preview,
        });
    }

    // Sort by filename descending (newest date first, YYYY-MM-DD.md)
    files.sort_by(|a, b| b.filename.cmp(&a.filename));

    Ok(files)
}

/// Read a daily memory file.
#[tauri::command]
pub async fn read_daily_memory_file(filename: String) -> Result<Option<String>, String> {
    validate_daily_memory_filename(&filename)?;

    let path = get_openclaw_dir()
        .join("workspace")
        .join("memory")
        .join(&filename);

    if !path.exists() {
        return Ok(None);
    }

    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("Failed to read daily memory file {filename}: {e}"))
}

/// Write a daily memory file (atomic write).
#[tauri::command]
pub async fn write_daily_memory_file(filename: String, content: String) -> Result<(), String> {
    validate_daily_memory_filename(&filename)?;

    let memory_dir = get_openclaw_dir().join("workspace").join("memory");

    std::fs::create_dir_all(&memory_dir)
        .map_err(|e| format!("Failed to create memory directory: {e}"))?;

    let path = memory_dir.join(&filename);

    write_text_file(&path, &content)
        .map_err(|e| format!("Failed to write daily memory file {filename}: {e}"))
}

/// Find the largest index `<= i` that is a valid UTF-8 char boundary.
/// Equivalent to the unstable `str::floor_char_boundary` (stabilized in 1.91).
fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Find the smallest index `>= i` that is a valid UTF-8 char boundary.
/// Equivalent to the unstable `str::ceil_char_boundary` (stabilized in 1.91).
fn ceil_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Search result for daily memory full-text search.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyMemorySearchResult {
    pub filename: String,
    pub date: String,
    pub size_bytes: u64,
    pub modified_at: u64,
    pub snippet: String,
    pub match_count: usize,
}

const MAX_DAILY_MEMORY_SEARCH_BYTES: u64 = 5 * 1024 * 1024;

/// Case-insensitive full-text match helper that maps lowered byte positions
/// back to exact UTF-8 char boundaries in the original string, preventing
/// runtime panics on Unicode characters whose `.to_lowercase()` changes byte
/// length (e.g. Turkish `İ` U+0130 -> `i\u{307}`).
fn search_content_case_insensitive(content: &str, query_lower: &str) -> (usize, Option<String>) {
    if query_lower.is_empty() {
        return (0, None);
    }

    let mut content_lower = String::with_capacity(content.len());
    let mut orig_byte_map: Vec<usize> = Vec::with_capacity(content.len());
    for (orig_idx, ch) in content.char_indices() {
        for lc in ch.to_lowercase() {
            let lc_len = lc.len_utf8();
            content_lower.push(lc);
            orig_byte_map.extend(std::iter::repeat_n(orig_idx, lc_len));
        }
    }

    let mut match_count = 0usize;
    let mut first_orig_pos: Option<usize> = None;
    for (lower_pos, _) in content_lower.match_indices(query_lower) {
        match_count += 1;
        if first_orig_pos.is_none() {
            first_orig_pos = orig_byte_map
                .get(lower_pos)
                .copied()
                .map(|pos| pos.min(content.len()));
        }
    }

    let snippet = first_orig_pos.map(|orig_pos| {
        let start = floor_char_boundary(content, orig_pos.saturating_sub(50));
        let end = ceil_char_boundary(content, orig_pos.saturating_add(70).min(content.len()));
        let safe_start = start.min(end);
        let mut s = String::new();
        if safe_start > 0 {
            s.push_str("...");
        }
        s.push_str(&content[safe_start..end]);
        if end < content.len() {
            s.push_str("...");
        }
        s
    });

    (match_count, snippet)
}

fn search_daily_memory_files_in_dir(
    memory_dir: &std::path::Path,
    query: &str,
) -> Result<Vec<DailyMemorySearchResult>, String> {
    if !memory_dir.exists() || query.is_empty() {
        return Ok(Vec::new());
    }

    let query_lower = query.to_lowercase();
    let mut results: Vec<DailyMemorySearchResult> = Vec::new();

    let entries = std::fs::read_dir(memory_dir)
        .map_err(|e| format!("Failed to read memory directory: {e}"))?;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".md") {
            continue;
        }
        let path = entry.path();
        // Use symlink_metadata to avoid following symlinks outside the memory directory.
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_file() => m,
            _ => continue,
        };
        if meta.len() > MAX_DAILY_MEMORY_SEARCH_BYTES {
            log::warn!(
                "[workspace] Skipping oversized daily memory file ({} bytes): {}",
                meta.len(),
                name
            );
            continue;
        }

        let date = name.trim_end_matches(".md").to_string();
        let content = std::fs::read_to_string(&path).unwrap_or_default();

        let (match_count, content_snippet) =
            search_content_case_insensitive(&content, &query_lower);
        let date_matches = date.to_lowercase().contains(&query_lower);

        if match_count == 0 && !date_matches {
            continue;
        }

        let snippet = content_snippet.unwrap_or_else(|| {
            let end = ceil_char_boundary(&content, 120.min(content.len()));
            let mut s = content[..end].to_string();
            if end < content.len() {
                s.push_str("...");
            }
            s
        });

        let size_bytes = meta.len();
        let modified_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        results.push(DailyMemorySearchResult {
            filename: name,
            date,
            size_bytes,
            modified_at,
            snippet,
            match_count,
        });
    }

    // Sort by filename descending (newest date first)
    results.sort_by(|a, b| b.filename.cmp(&a.filename));

    Ok(results)
}

/// Full-text search across all daily memory files.
///
/// Performs case-insensitive search on both the date field and file content.
/// Returns results sorted by filename descending (newest first), each with a
/// snippet showing ~120 characters of context around the first match.
#[tauri::command]
pub async fn search_daily_memory_files(
    query: String,
) -> Result<Vec<DailyMemorySearchResult>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let memory_dir = get_openclaw_dir().join("workspace").join("memory");
    tokio::task::spawn_blocking(move || search_daily_memory_files_in_dir(&memory_dir, &query))
        .await
        .map_err(|e| format!("Failed to search daily memory files: {e}"))?
}

/// Delete a daily memory file (idempotent).
#[tauri::command]
pub async fn delete_daily_memory_file(filename: String) -> Result<(), String> {
    validate_daily_memory_filename(&filename)?;

    let path = get_openclaw_dir()
        .join("workspace")
        .join("memory")
        .join(&filename);

    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|e| format!("Failed to delete daily memory file {filename}: {e}"))?;
    }

    Ok(())
}

// --- Workspace file commands ---

/// Read an OpenClaw workspace file content.
/// Returns None if the file does not exist.
#[tauri::command]
pub async fn read_workspace_file(filename: String) -> Result<Option<String>, String> {
    validate_filename(&filename)?;

    let path = get_openclaw_dir().join("workspace").join(&filename);

    if !path.exists() {
        return Ok(None);
    }

    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("Failed to read workspace file {filename}: {e}"))
}

/// Write content to an OpenClaw workspace file (atomic write).
/// Creates the workspace directory if it does not exist.
#[tauri::command]
pub async fn write_workspace_file(filename: String, content: String) -> Result<(), String> {
    validate_filename(&filename)?;

    let workspace_dir = get_openclaw_dir().join("workspace");

    // Ensure workspace directory exists
    std::fs::create_dir_all(&workspace_dir)
        .map_err(|e| format!("Failed to create workspace directory: {e}"))?;

    let path = workspace_dir.join(&filename);

    write_text_file(&path, &content)
        .map_err(|e| format!("Failed to write workspace file {filename}: {e}"))
}

/// Open the workspace or memory directory in the system file manager.
/// `subdir`: "workspace" opens `~/.openclaw/workspace/`,
///           "memory" opens `~/.openclaw/workspace/memory/`.
#[tauri::command]
pub async fn open_workspace_directory(handle: AppHandle, subdir: String) -> Result<bool, String> {
    let dir = match subdir.as_str() {
        "memory" => get_openclaw_dir().join("workspace").join("memory"),
        _ => get_openclaw_dir().join("workspace"),
    };

    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create directory: {e}"))?;
    }

    crate::host_open::open_path(&handle, &dir)
        .map_err(|e| format!("Failed to open directory: {e}"))?;

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_daily_memory_files_handles_expanding_unicode_case_without_panic() {
        // Turkish capital dotted I (`İ`, 2 bytes) expands to `i\u{307}` (3 bytes) on `.to_lowercase()`.
        // Repeating it many times pushes `content_lower` byte offsets past `content.len()`, which
        // previously panicked when slicing `&content[start..end]`.
        let expanding = format!("{} target-needle end", "İ".repeat(80));
        let (count, snippet) = search_content_case_insensitive(&expanding, "target-needle");
        assert_eq!(count, 1);
        let snippet = snippet.expect("snippet must be produced");
        assert!(snippet.contains("target-needle"));

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("2026-12-20.md"), &expanding).unwrap();
        let results = search_daily_memory_files_in_dir(dir.path(), "TARGET-NEEDLE").unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].match_count, 1);
        assert!(results[0].snippet.contains("target-needle"));
    }
}
