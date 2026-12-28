//! 从历史共享目录 `~/.cc-switch/` 向诛冬AI管家独立目录 `~/.zhudong-manager/` 的一次性安全迁移。
//!
//! 背景：
//! - 诛冬AI管家 v0.2.3 及之前与原版 CC Switch 共用 `~/.cc-switch/cc-switch.db`。
//! - 当用户同时使用最新版原版 CC Switch（如 Schema v32+）时，原版会自动升级共享数据库版本，
//!   导致诛冬AI管家因「数据库版本过新」彻底无法启动。
//!
//! 迁移原则（只读复制、永不破坏原版目录）：
//! 1. **幂等且只执行一次**：目标目录存在迁移标记 `.migrated-from-cc-switch` 或已有数据时立即跳过。
//! 2. **绝不修改 `~/.cc-switch/`**：所有读取均以只读方式进行；数据库通过 SQLite Online Backup API
//!    生成一致性独立快照后原子 rename 落盘（如只读打开因未回放 WAL 失败，则在目标目录内临时暂存副本
//!    完成回放与校验，仍绝不写入源目录）。
//! 3. **向前兼容防御**：若旧库 `PRAGMA user_version > SCHEMA_VERSION`（例如未来原版 CC Switch 升至 v33+），
//!    主动跳过数据库复制并记录清晰告警，仍迁移 `zhudong.json`、`zhudong-keys.vault`、`settings.json` 等文件，
//!    让诛冬AI管家在独立目录中正常启动而不再卡死。
//! 4. **跳过大体积/无需迁移内容**：不复制 `logs/`、`runtimes/`、`launchers/`、`session-index.db` 与
//!    历史 `backups/db_backup_*.db`（仅保留小体积的 `backups/live-first-write/`）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};

#[cfg(windows)]
use crate::config::LEGACY_APP_CONFIG_DIR_NAME;
use crate::config::{atomic_write_private, get_default_app_config_dir, get_legacy_app_config_dir};
use crate::database::SCHEMA_VERSION;

/// 迁移完成标记文件名（位于 `~/.zhudong-manager/` 根目录）。
pub const MIGRATION_MARKER_FILENAME: &str = ".migrated-from-cc-switch";

const DB_FILENAME: &str = "cc-switch.db";
const DB_MIGRATING_TMP: &str = ".cc-switch.db.migrating.tmp";

/// 判定目标或源目录“已有实际应用数据”的核心文件名集合。
const STATE_SENTINEL_FILES: &[&str] = &[
    DB_FILENAME,
    "config.json",
    "zhudong.json",
    "zhudong-keys.vault",
    "settings.json",
    "live-state.json",
];

/// 当用户配置了自定义 `app_config_dir_override` 时，仅需迁移到默认设备目录的设备级文件。
const DEVICE_LOCAL_FILES: &[&str] = &[
    "settings.json",
    "live-state.json",
    "skill-repo-tokens.json",
    "codex-login-stash.json",
    "codex-login-history.json",
    "codex-catalog-history.json",
    "codex-client-ack.json",
    "codex-official-models.json",
    "grok-login-stash.json",
];

/// 完整迁移时需递归复制的应用数据子目录（显式排除 `logs/`、`runtimes/`、`launchers/` 与主 `backups/`）。
const APP_DATA_SUBDIRS: &[&str] = &[
    "skills",
    "skill-backups",
    "agy",
    "claude-accounts",
    "claude-login-stash",
];

/// 启动迁移结果摘要（在 logger 初始化前执行，随后统一落盘日志）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LegacyMigrationReport {
    pub migrated: bool,
    pub source_dir: Option<PathBuf>,
    pub target_dir: Option<PathBuf>,
    pub copied_db_version: Option<i32>,
    pub skipped_db_too_new: Option<i32>,
    pub copied_files: usize,
    pub copied_dirs: usize,
    pub warnings: Vec<String>,
}

impl LegacyMigrationReport {
    /// 将迁移报告输出到应用日志系统。
    pub fn log_summary(&self) {
        if let (Some(src), Some(dst)) = (&self.source_dir, &self.target_dir) {
            if self.migrated {
                log::info!(
                    "[LegacyMigration] 已从 {} 安全迁移至独立目录 {}（copied_db_version={:?}, skipped_db_too_new={:?}, files={}, dirs={}）",
                    src.display(),
                    dst.display(),
                    self.copied_db_version,
                    self.skipped_db_too_new,
                    self.copied_files,
                    self.copied_dirs,
                );
            }
        }
        for warning in &self.warnings {
            log::warn!("[LegacyMigration] {warning}");
        }
    }
}

/// 在应用启动最早期调用：若 `~/.zhudong-manager/` 尚未初始化且存在历史 `~/.cc-switch/` 数据，
/// 执行一次性只读复制迁移。
pub fn migrate_legacy_cc_switch_dir_if_needed() -> LegacyMigrationReport {
    let target_dir = get_default_app_config_dir();
    let has_override = crate::app_store::get_app_config_dir_override().is_some();

    let Some(legacy_dir) = resolve_legacy_source_dir(&target_dir) else {
        return LegacyMigrationReport::default();
    };

    migrate_legacy_dir_inner(&legacy_dir, &target_dir, has_override)
}

fn resolve_legacy_source_dir(target_dir: &Path) -> Option<PathBuf> {
    let primary = get_legacy_app_config_dir();
    if primary != target_dir && dir_has_legacy_state(&primary) {
        return Some(primary);
    }

    // 兼容 Windows v3.10.3 历史场景：当默认 `~/.cc-switch` 无数据时检查 `HOME/.cc-switch`。
    #[cfg(windows)]
    if crate::config::test_home_override().is_none() {
        if let Ok(home_env) = std::env::var("HOME") {
            let trimmed = home_env.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed).join(LEGACY_APP_CONFIG_DIR_NAME);
                if candidate != target_dir
                    && candidate != primary
                    && candidate.join(DB_FILENAME).is_file()
                {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

fn dir_has_state_files(dir: &Path) -> bool {
    STATE_SENTINEL_FILES
        .iter()
        .any(|name| dir.join(name).is_file())
}

fn dir_has_legacy_state(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    dir_has_state_files(dir) || dir.join("skills").is_dir()
}

pub(crate) fn migrate_legacy_dir_inner(
    legacy_dir: &Path,
    target_dir: &Path,
    has_override: bool,
) -> LegacyMigrationReport {
    let mut report = LegacyMigrationReport::default();

    if legacy_dir == target_dir || !dir_has_legacy_state(legacy_dir) {
        return report;
    }

    let marker_path = target_dir.join(MIGRATION_MARKER_FILENAME);
    if marker_path.exists() {
        return report;
    }

    // 若目标独立目录已有实际数据（例如已先初始化过），绝不覆盖，直接写入完成标记并退出。
    if dir_has_state_files(target_dir) {
        let _ = write_marker(
            &marker_path,
            legacy_dir,
            "skipped: target directory already initialized",
        );
        return report;
    }

    if let Err(err) = fs::create_dir_all(target_dir) {
        report.warnings.push(format!(
            "创建独立配置目录 {} 失败，已跳过旧数据迁移: {err}",
            target_dir.display()
        ));
        return report;
    }

    report.source_dir = Some(legacy_dir.to_path_buf());
    report.target_dir = Some(target_dir.to_path_buf());

    let legacy_db_path = legacy_dir.join(DB_FILENAME);
    let legacy_db_exists = legacy_db_path.is_file();
    let mut db_transient_error = false;

    // 1. 若未启用自定义数据目录覆盖，安全快照迁移主数据库 cc-switch.db
    if !has_override && legacy_db_exists {
        let target_db_path = target_dir.join(DB_FILENAME);
        if !target_db_path.exists() {
            match snapshot_legacy_database(&legacy_db_path, &target_db_path, target_dir) {
                Ok(DbSnapshotOutcome::Copied { version }) => {
                    report.copied_db_version = Some(version);
                    report.copied_files += 1;
                }
                Ok(DbSnapshotOutcome::SkippedTooNew { version }) => {
                    report.skipped_db_too_new = Some(version);
                    report.warnings.push(format!(
                        "旧目录数据库 {} 的版本为 v{version}，高于当前应用支持版本 v{SCHEMA_VERSION}；已跳过数据库复制，将在独立目录 {} 初始化新数据库（诛冬账号会话与配置仍已迁移）",
                        legacy_db_path.display(),
                        target_dir.display(),
                    ));
                }
                Err(err) => {
                    db_transient_error = true;
                    report.warnings.push(format!(
                        "复制旧数据库 {} 失败（将在下次启动重试或新建库）: {err}",
                        legacy_db_path.display()
                    ));
                }
            }
        }
    }

    // 2. 复制顶层配置文件
    if has_override {
        for filename in DEVICE_LOCAL_FILES {
            let src = legacy_dir.join(filename);
            let dst = target_dir.join(filename);
            if src.is_file() && !dst.exists() {
                match copy_file_atomically_private(&src, &dst) {
                    Ok(()) => report.copied_files += 1,
                    Err(err) => report
                        .warnings
                        .push(format!("复制设备配置文件 {filename} 失败: {err}")),
                }
            }
        }
    } else {
        match fs::read_dir(legacy_dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let src = entry.path();
                    let Ok(file_type) = entry.file_type() else {
                        continue;
                    };
                    if !file_type.is_file() {
                        continue;
                    }
                    let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                        continue;
                    };
                    if should_skip_top_level_file(&name, legacy_db_exists) {
                        continue;
                    }
                    let dst = target_dir.join(&name);
                    if dst.exists() {
                        continue;
                    }
                    match copy_file_atomically_private(&src, &dst) {
                        Ok(()) => report.copied_files += 1,
                        Err(err) => report
                            .warnings
                            .push(format!("复制配置文件 {name} 失败: {err}")),
                    }
                }
            }
            Err(err) => {
                report.warnings.push(format!(
                    "读取旧配置目录 {} 失败: {err}",
                    legacy_dir.display()
                ));
            }
        }
    }

    // 3. 复制关键子目录（始终包含设备级 live-first-write 备份；非覆盖模式包含 skills/agy/账号目录）
    let legacy_first_write = legacy_dir.join("backups").join("live-first-write");
    let target_first_write = target_dir.join("backups").join("live-first-write");
    if legacy_first_write.is_dir() && !target_first_write.exists() {
        match copy_dir_recursive_safe(&legacy_first_write, &target_first_write) {
            Ok(count) if count > 0 => report.copied_dirs += 1,
            Ok(_) => {}
            Err(err) => report.warnings.push(format!(
                "复制首写备份目录 backups/live-first-write 失败: {err}"
            )),
        }
    }

    if !has_override {
        for subdir in APP_DATA_SUBDIRS {
            let src = legacy_dir.join(subdir);
            let dst = target_dir.join(subdir);
            if src.is_dir() && !is_symlink(&src) && !dst.exists() {
                match copy_dir_recursive_safe(&src, &dst) {
                    Ok(count) if count > 0 => report.copied_dirs += 1,
                    Ok(_) => {}
                    Err(err) => report
                        .warnings
                        .push(format!("复制子目录 {subdir} 失败: {err}")),
                }
            }
        }
    }

    report.migrated = true;

    // 仅当数据库未发生可重试的瞬态 I/O 失败时写入完成标记
    if !db_transient_error {
        let status = match (report.copied_db_version, report.skipped_db_too_new) {
            (Some(v), _) => format!("migrated db v{v}"),
            (_, Some(v)) => format!("skipped incompatible db v{v} (supported v{SCHEMA_VERSION})"),
            (None, None) => "migrated files without db".to_string(),
        };
        if let Err(err) = write_marker(&marker_path, legacy_dir, &status) {
            report
                .warnings
                .push(format!("写入迁移完成标记失败（不影响正常启动）: {err}"));
        }
    }

    report
}

fn should_skip_top_level_file(name: &str, legacy_db_exists: bool) -> bool {
    if name.starts_with('.') {
        return true;
    }
    if matches!(
        name,
        "cc-switch.db"
            | "cc-switch.db-wal"
            | "cc-switch.db-shm"
            | "cc-switch.db-journal"
            | "session-index.db"
            | "session-index.db-wal"
            | "session-index.db-shm"
            | "session-index.db-journal"
            | "skill-discovery-cache.json"
            | "crash.log"
    ) {
        return true;
    }
    if name.starts_with("crash.log.") {
        return true;
    }
    if name.ends_with(".tmp") || name.ends_with(".lock") || name.ends_with(".bak") {
        return true;
    }
    // 若旧目录已有 cc-switch.db（包括因版本过高被跳过的 v33+ 库），绝不把更古老的 config.json
    // 拷过来，防止启动流程误触发旧版 config.json -> SQLite 迁移。
    if name == "config.json" && legacy_db_exists {
        return true;
    }
    false
}

enum DbSnapshotOutcome {
    Copied { version: i32 },
    SkippedTooNew { version: i32 },
}

fn snapshot_legacy_database(
    legacy_db_path: &Path,
    target_db_path: &Path,
    target_dir: &Path,
) -> Result<DbSnapshotOutcome, String> {
    // 优先尝试纯只读直连快照（完全不写入源目录）
    match try_snapshot_via_connection(legacy_db_path, target_db_path, target_dir, true) {
        Ok(outcome) => Ok(outcome),
        Err(readonly_err) => {
            // 兜底：若源库处于冷 WAL 未恢复状态导致只读连接受阻，先把源库及旁路文件只读复制到
            // 目标目录内的私有暂存区，再在私有暂存区上校验与快照，仍绝不修改源目录。
            snapshot_via_private_staging(legacy_db_path, target_db_path, target_dir)
                .map_err(|stage_err| format!("readonly={readonly_err}; staging={stage_err}"))
        }
    }
}

fn try_snapshot_via_connection(
    source_db_path: &Path,
    target_db_path: &Path,
    target_dir: &Path,
    read_only: bool,
) -> Result<DbSnapshotOutcome, String> {
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX
    };
    let src_conn = Connection::open_with_flags(source_db_path, flags)
        .map_err(|e| format!("打开源库失败: {e}"))?;
    let _ = src_conn.busy_timeout(Duration::from_secs(3));

    let version: i32 = src_conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .map_err(|e| format!("读取源库 user_version 失败: {e}"))?;

    if version > SCHEMA_VERSION {
        return Ok(DbSnapshotOutcome::SkippedTooNew { version });
    }

    let tmp_db = target_dir.join(DB_MIGRATING_TMP);
    remove_sqlite_sidecars(&tmp_db);
    let _ = fs::remove_file(&tmp_db);

    {
        let mut dst_conn =
            Connection::open(&tmp_db).map_err(|e| format!("创建目标临时库失败: {e}"))?;
        let backup =
            Backup::new(&src_conn, &mut dst_conn).map_err(|e| format!("初始化备份失败: {e}"))?;
        backup
            .run_to_completion(128, Duration::from_millis(5), None)
            .map_err(|e| format!("执行数据库快照失败: {e}"))?;
    }

    remove_sqlite_sidecars(&tmp_db);
    restrict_file_permissions(&tmp_db);

    if let Err(err) = fs::rename(&tmp_db, target_db_path) {
        let _ = fs::remove_file(&tmp_db);
        return Err(format!("落盘目标数据库失败: {err}"));
    }

    Ok(DbSnapshotOutcome::Copied { version })
}

fn snapshot_via_private_staging(
    legacy_db_path: &Path,
    target_db_path: &Path,
    target_dir: &Path,
) -> Result<DbSnapshotOutcome, String> {
    let staging_dir = target_dir.join(format!(".legacy-db-stage-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging_dir);
    fs::create_dir_all(&staging_dir).map_err(|e| format!("创建暂存目录失败: {e}"))?;

    let staged_db = staging_dir.join(DB_FILENAME);
    let result = (|| {
        fs::copy(legacy_db_path, &staged_db).map_err(|e| format!("复制源主库至暂存区失败: {e}"))?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar_name = format!("{DB_FILENAME}{suffix}");
            if let Some(parent) = legacy_db_path.parent() {
                let src_sidecar = parent.join(&sidecar_name);
                if src_sidecar.is_file() {
                    let _ = fs::copy(&src_sidecar, staging_dir.join(&sidecar_name));
                }
            }
        }
        try_snapshot_via_connection(&staged_db, target_db_path, target_dir, false)
    })();

    let _ = fs::remove_dir_all(&staging_dir);
    result
}

fn remove_sqlite_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut s = db_path.as_os_str().to_os_string();
        s.push(suffix);
        let _ = fs::remove_file(PathBuf::from(s));
    }
}

fn copy_file_atomically_private(src: &Path, dst: &Path) -> Result<(), String> {
    let bytes = fs::read(src).map_err(|e| format!("读取 {} 失败: {e}", src.display()))?;
    atomic_write_private(dst, &bytes).map_err(|e| e.to_string())
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn copy_dir_recursive_safe(src: &Path, dst: &Path) -> Result<usize, String> {
    if is_symlink(src) {
        return Ok(0);
    }
    let entries = fs::read_dir(src).map_err(|e| format!("读取目录 {} 失败: {e}", src.display()))?;
    let mut copied = 0usize;

    for entry in entries.flatten() {
        let child_src = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // 安全约束：绝不跟随符号链接，避免目录穿越或复制到外部位置
        if file_type.is_symlink() {
            continue;
        }
        let child_dst = dst.join(entry.file_name());
        if file_type.is_dir() {
            copied += copy_dir_recursive_safe(&child_src, &child_dst)?;
        } else if file_type.is_file() {
            if let Some(parent) = child_dst.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("创建子目录 {} 失败: {e}", parent.display()))?;
            }
            if !child_dst.exists() {
                copy_file_atomically_private(&child_src, &child_dst)?;
                copied += 1;
            }
        }
    }

    Ok(copied)
}

fn restrict_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn write_marker(marker_path: &Path, legacy_dir: &Path, status: &str) -> Result<(), String> {
    let payload = serde_json::json!({
        "migratedAt": chrono::Utc::now().to_rfc3339(),
        "sourceDir": legacy_dir.to_string_lossy(),
        "status": status,
        "appVersion": env!("CARGO_PKG_VERSION"),
        "supportedSchemaVersion": SCHEMA_VERSION,
    });
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
    atomic_write_private(marker_path, &bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use tempfile::TempDir;

    fn seed_sqlite_db(path: &Path, user_version: i32, wal_mode: bool) {
        let conn = Connection::open(path).expect("open sqlite db");
        if wal_mode {
            conn.execute_batch("PRAGMA journal_mode = WAL;")
                .expect("enable wal");
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sample (id TEXT PRIMARY KEY, val TEXT);
             INSERT INTO sample (id, val) VALUES ('k1', 'v1');",
        )
        .expect("seed table");
        conn.execute(&format!("PRAGMA user_version = {user_version};"), [])
            .expect("set user_version");
    }

    #[test]
    fn migrates_v31_and_v32_databases_with_zhudong_files_without_touching_legacy_dir() {
        for version in [31, 32] {
            let tmp = TempDir::new().expect("tempdir");
            let legacy = tmp.path().join(".cc-switch");
            let target = tmp.path().join(".zhudong-manager");
            fs::create_dir_all(legacy.join("skills").join("demo-skill")).unwrap();
            fs::create_dir_all(legacy.join("backups").join("live-first-write")).unwrap();
            fs::create_dir_all(legacy.join("logs")).unwrap();
            fs::create_dir_all(legacy.join("runtimes").join("node")).unwrap();

            // 模拟源库正处于 WAL 模式（且故意保留一个打开的读连接验证并发快照安全）
            let legacy_db = legacy.join(DB_FILENAME);
            seed_sqlite_db(&legacy_db, version, true);
            let live_conn = Connection::open(&legacy_db).expect("open live conn");
            live_conn
                .execute("INSERT INTO sample (id, val) VALUES ('k2', 'from-wal')", [])
                .expect("write wal row");

            fs::write(legacy.join("zhudong.json"), br#"{"authMode":"jwt"}"#).unwrap();
            fs::write(legacy.join("zhudong-keys.vault"), br#"{"version":1}"#).unwrap();
            fs::write(legacy.join("settings.json"), br#"{"language":"zh"}"#).unwrap();
            fs::write(legacy.join("live-state.json"), br#"{"apps":{}}"#).unwrap();
            fs::write(legacy.join("session-index.db"), b"cache").unwrap();
            fs::write(legacy.join("crash.log"), b"old crash").unwrap();
            fs::write(legacy.join("logs").join("cc-switch.log"), b"old log").unwrap();
            fs::write(legacy.join("backups").join("db_backup_old.db"), b"huge").unwrap();
            fs::write(
                legacy
                    .join("backups")
                    .join("live-first-write")
                    .join("claude.bak"),
                b"orig",
            )
            .unwrap();
            fs::write(
                legacy.join("skills").join("demo-skill").join("SKILL.md"),
                b"# demo",
            )
            .unwrap();
            fs::write(
                legacy.join("runtimes").join("node").join("node.exe"),
                b"bin",
            )
            .unwrap();

            let report = migrate_legacy_dir_inner(&legacy, &target, false);
            drop(live_conn);

            assert!(report.migrated);
            assert_eq!(report.copied_db_version, Some(version));
            assert_eq!(report.skipped_db_too_new, None);
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);

            // 目标库包含 WAL 中最新提交的行
            let dst_conn = Connection::open(target.join(DB_FILENAME)).expect("open dst db");
            let dst_ver: i32 = dst_conn
                .query_row("PRAGMA user_version;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(dst_ver, version);
            let val: String = dst_conn
                .query_row("SELECT val FROM sample WHERE id = 'k2'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(val, "from-wal");

            // 关键文件与目录均已迁移
            assert!(target.join("zhudong.json").is_file());
            assert!(target.join("zhudong-keys.vault").is_file());
            assert!(target.join("settings.json").is_file());
            assert!(target.join("live-state.json").is_file());
            assert!(target
                .join("skills")
                .join("demo-skill")
                .join("SKILL.md")
                .is_file());
            assert!(target
                .join("backups")
                .join("live-first-write")
                .join("claude.bak")
                .is_file());
            assert!(target.join(MIGRATION_MARKER_FILENAME).is_file());

            // 大体积/日志/缓存文件被跳过
            assert!(!target.join("session-index.db").exists());
            assert!(!target.join("crash.log").exists());
            assert!(!target.join("logs").exists());
            assert!(!target.join("runtimes").exists());
            assert!(!target.join("backups").join("db_backup_old.db").exists());

            // 源目录毫发无伤
            assert!(legacy.join(DB_FILENAME).is_file());
            assert!(legacy.join("zhudong.json").is_file());

            // 第二次运行必须是幂等空操作
            let second = migrate_legacy_dir_inner(&legacy, &target, false);
            assert!(!second.migrated);
        }
    }

    #[test]
    fn skips_future_schema_db_but_still_migrates_zhudong_session_and_settings() {
        let tmp = TempDir::new().expect("tempdir");
        let legacy = tmp.path().join(".cc-switch");
        let target = tmp.path().join(".zhudong-manager");
        fs::create_dir_all(&legacy).unwrap();

        let future_version = SCHEMA_VERSION + 1;
        seed_sqlite_db(&legacy.join(DB_FILENAME), future_version, false);
        fs::write(legacy.join("config.json"), br#"{"version":2}"#).unwrap();
        fs::write(legacy.join("zhudong.json"), br#"{"authMode":"jwt"}"#).unwrap();
        fs::write(legacy.join("zhudong-keys.vault"), br#"{"version":1}"#).unwrap();
        fs::write(legacy.join("settings.json"), br#"{"language":"zh"}"#).unwrap();

        let report = migrate_legacy_dir_inner(&legacy, &target, false);

        assert!(report.migrated);
        assert_eq!(report.copied_db_version, None);
        assert_eq!(report.skipped_db_too_new, Some(future_version));
        assert!(!target.join(DB_FILENAME).exists());
        // 有旧库时绝不拷旧 config.json，防止误触发古早 JSON 迁移
        assert!(!target.join("config.json").exists());
        // 诛冬会话与设备设置依然保留
        assert!(target.join("zhudong.json").is_file());
        assert!(target.join("zhudong-keys.vault").is_file());
        assert!(target.join("settings.json").is_file());
        assert!(target.join(MIGRATION_MARKER_FILENAME).is_file());

        // 确认随后可在独立目录里直接初始化一个健康的新数据库
        assert_eq!(
            Database::stored_user_version_exceeds_supported(&target.join(DB_FILENAME)).unwrap(),
            None
        );
    }

    #[test]
    fn respects_override_mode_by_migrating_only_device_local_files() {
        let tmp = TempDir::new().expect("tempdir");
        let legacy = tmp.path().join(".cc-switch");
        let target = tmp.path().join(".zhudong-manager");
        fs::create_dir_all(&legacy).unwrap();

        seed_sqlite_db(&legacy.join(DB_FILENAME), SCHEMA_VERSION, false);
        fs::write(legacy.join("zhudong.json"), br#"{"authMode":"jwt"}"#).unwrap();
        fs::write(legacy.join("settings.json"), br#"{"language":"zh"}"#).unwrap();
        fs::write(legacy.join("live-state.json"), br#"{"apps":{}}"#).unwrap();

        let report = migrate_legacy_dir_inner(&legacy, &target, true);

        assert!(report.migrated);
        assert_eq!(report.copied_db_version, None);
        assert!(!target.join(DB_FILENAME).exists());
        assert!(!target.join("zhudong.json").exists());
        assert!(target.join("settings.json").is_file());
        assert!(target.join("live-state.json").is_file());
    }

    #[test]
    fn does_not_overwrite_already_initialized_target_dir() {
        let tmp = TempDir::new().expect("tempdir");
        let legacy = tmp.path().join(".cc-switch");
        let target = tmp.path().join(".zhudong-manager");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        fs::write(legacy.join("settings.json"), br#"{"language":"en"}"#).unwrap();
        fs::write(target.join("settings.json"), br#"{"language":"zh"}"#).unwrap();

        let report = migrate_legacy_dir_inner(&legacy, &target, false);

        assert!(!report.migrated);
        assert_eq!(
            fs::read_to_string(target.join("settings.json")).unwrap(),
            r#"{"language":"zh"}"#
        );
        assert!(target.join(MIGRATION_MARKER_FILENAME).is_file());
    }
}
