//! Self-update transaction state, private config snapshot, first-frame confirmation,
//! WPF v1.8.5 -> Rust migration safety, and single-file temporary helper rollback.
//!
//! Aligns strictly with Section 3.3 of `Docs/Rust重构_v1.9.0详细设计规格书.md`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serialtool_core::{PeValidationResult, sha256_hex_bytes, validate_pe64_header};

use crate::paths::{is_dir_writable, replace_file_atomic, write_bytes_atomic};

/// Parsed startup flags compatible with WPF v1.8.5 and Rust single-file helper modes.
#[derive(Debug, Clone, Default)]
pub struct UpdateStartupArgs {
    pub wait_pid: Option<u32>,
    pub cleanup_old: Option<PathBuf>,
    pub updated_from: Option<String>,
    pub confirm_file: Option<PathBuf>,
    pub test_mirror_url: Option<String>,
    pub test_update_api: Option<String>,
    pub simulate_pre_first_frame_fail: bool,
    pub auto_exit_after_first_frame: bool,
    pub bench_ui_output: Option<PathBuf>,
    pub helper_mode: Option<UpdateHelperArgs>,
}

/// Arguments passed when a temporary copy of the single-file exe runs as the updater helper.
#[derive(Debug, Clone)]
pub struct UpdateHelperArgs {
    pub old_pid: u32,
    pub target_exe: PathBuf,
    pub staged_new_exe: PathBuf,
    pub expected_sha256: String,
    pub config_dir: PathBuf,
    pub from_version: String,
    pub confirm_timeout_ms: u64,
    pub forward_args: Vec<String>,
    pub result_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeTransaction {
    pub updated_from: String,
    pub target_version: String,
    pub target_exe: PathBuf,
    pub old_backup_path: Option<PathBuf>,
    pub config_snapshot_dir: Option<PathBuf>,
    pub stage: UpgradeStage,
    pub created_epoch_sec: u64,
    pub confirmed_epoch_sec: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpgradeStage {
    PendingFirstFrame,
    Confirmed,
    RolledBack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperOutcome {
    pub status: String,
    pub confirmed: bool,
    pub rolled_back: bool,
    pub old_exe_restored: bool,
    pub config_restored: bool,
    pub detail: String,
}

/// Parse CLI args supporting both v1.8.5 flags and Spike/helper flags.
#[must_use]
pub fn parse_startup_args(args: &[String]) -> UpdateStartupArgs {
    let mut out = UpdateStartupArgs::default();
    let mut i = 0;
    let mut is_helper = false;
    let mut helper_old_pid: u32 = 0;
    let mut helper_target: Option<PathBuf> = None;
    let mut helper_staged: Option<PathBuf> = None;
    let mut helper_sha256 = String::new();
    let mut helper_cfg_dir: Option<PathBuf> = None;
    let mut helper_from_ver: Option<String> = None;
    let mut helper_timeout_ms: u64 = 10_000;
    let mut helper_forward = Vec::new();
    let mut helper_result: Option<PathBuf> = None;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--wait-pid" if i + 1 < args.len() => {
                out.wait_pid = args[i + 1].parse().ok();
                i += 2;
            }
            "--cleanup-old" if i + 1 < args.len() => {
                out.cleanup_old = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--updated-from" if i + 1 < args.len() => {
                out.updated_from = Some(args[i + 1].clone());
                i += 2;
            }
            "--confirm-file" if i + 1 < args.len() => {
                out.confirm_file = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--test-mirror-url" if i + 1 < args.len() => {
                out.test_mirror_url = Some(args[i + 1].clone());
                i += 2;
            }
            "--test-update-api" if i + 1 < args.len() => {
                out.test_update_api = Some(args[i + 1].clone());
                i += 2;
            }
            "--simulate-pre-first-frame-fail" => {
                out.simulate_pre_first_frame_fail = true;
                i += 1;
            }
            "--auto-exit-after-first-frame" => {
                out.auto_exit_after_first_frame = true;
                i += 1;
            }
            "--bench-ui" if i + 1 < args.len() => {
                out.bench_ui_output = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--update-helper" => {
                is_helper = true;
                i += 1;
            }
            "--helper-old-pid" if i + 1 < args.len() => {
                helper_old_pid = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--helper-target-exe" if i + 1 < args.len() => {
                helper_target = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--helper-staged-exe" if i + 1 < args.len() => {
                helper_staged = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--helper-sha256" if i + 1 < args.len() => {
                helper_sha256 = args[i + 1].clone();
                i += 2;
            }
            "--helper-config-dir" if i + 1 < args.len() => {
                helper_cfg_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--helper-from-version" if i + 1 < args.len() => {
                helper_from_ver = Some(args[i + 1].clone());
                i += 2;
            }
            "--helper-confirm-timeout-ms" if i + 1 < args.len() => {
                helper_timeout_ms = args[i + 1].parse().unwrap_or(10_000);
                i += 2;
            }
            "--helper-forward-arg" if i + 1 < args.len() => {
                helper_forward.push(args[i + 1].clone());
                i += 2;
            }
            "--helper-result-file" if i + 1 < args.len() => {
                helper_result = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => {
                i += 1;
            }
        }
    }

    if is_helper
        && let (Some(target_exe), Some(staged_new_exe), Some(config_dir)) =
            (helper_target, helper_staged, helper_cfg_dir)
    {
        out.helper_mode = Some(UpdateHelperArgs {
            old_pid: helper_old_pid,
            target_exe,
            staged_new_exe,
            expected_sha256: helper_sha256,
            config_dir,
            from_version: helper_from_ver
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
            confirm_timeout_ms: helper_timeout_ms,
            forward_args: helper_forward,
            result_file: helper_result,
        });
    }

    out
}

/// Guard object held from early startup (BEFORE graphics/config load) until first frame succeeds.
///
/// While pending:
/// - Writes a transaction record in `.update_staging/pending_upgrade.json`.
/// - Creates a private snapshot of existing `Config/*.json` before any new-version write can occur.
/// - Config writes are held read-only until [`Self::confirm_first_frame`] is called.
pub struct MigrationGuard {
    pub tx_path: PathBuf,
    pub tx: UpgradeTransaction,
    pub config_writes_allowed: bool,
    pub confirm_file: Option<PathBuf>,
    pub wait_pid: Option<u32>,
}

impl MigrationGuard {
    /// Prepare migration snapshot & pending state BEFORE graphics or config writes.
    pub fn begin_if_upgraded(
        exe_path: &Path,
        config_dir: &Path,
        current_version: &str,
        args: &UpdateStartupArgs,
    ) -> io::Result<Option<Self>> {
        let Some(ref from_ver) = args.updated_from else {
            return Ok(None);
        };

        let exe_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
        let staging_dir = exe_dir.join(".update_staging");
        fs::create_dir_all(&staging_dir)?;

        let epoch = now_epoch_sec();
        let snapshot_dir = snapshot_config_dir(config_dir, &staging_dir, epoch)?;

        let tx = UpgradeTransaction {
            updated_from: from_ver.clone(),
            target_version: current_version.to_string(),
            target_exe: exe_path.to_path_buf(),
            old_backup_path: args.cleanup_old.clone(),
            config_snapshot_dir: snapshot_dir,
            stage: UpgradeStage::PendingFirstFrame,
            created_epoch_sec: epoch,
            confirmed_epoch_sec: None,
        };
        let tx_path = staging_dir.join("pending_upgrade.json");
        let json = serde_json::to_vec_pretty(&tx)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_bytes_atomic(&tx_path, &json)?;

        Ok(Some(Self {
            tx_path,
            tx,
            config_writes_allowed: false,
            confirm_file: args.confirm_file.clone(),
            wait_pid: args.wait_pid,
        }))
    }

    /// Call ONLY after config read, core services init, and main window first frame presentation succeed.
    pub fn confirm_first_frame(&mut self) -> io::Result<()> {
        if self.config_writes_allowed {
            return Ok(());
        }
        self.tx.stage = UpgradeStage::Confirmed;
        self.tx.confirmed_epoch_sec = Some(now_epoch_sec());
        let json = serde_json::to_vec_pretty(&self.tx)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_bytes_atomic(&self.tx_path, &json)?;
        self.config_writes_allowed = true;

        if let Some(ref cf) = self.confirm_file {
            let marker = format!(
                "confirmed pid={} version={} epoch={}\n",
                std::process::id(),
                self.tx.target_version,
                now_epoch_sec()
            );
            write_bytes_atomic(cf, marker.as_bytes())?;
        }

        // Wait for old PID to exit and clean up ONLY the exact recorded backup belonging to this transaction.
        if let Some(old_path) = self.tx.old_backup_path.clone() {
            let wait_pid = self.wait_pid;
            let expected_dir = self
                .tx
                .target_exe
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let expected_stem = self
                .tx
                .target_exe
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("SerialTool.exe")
                .to_string();

            thread::spawn(move || {
                if let Some(pid) = wait_pid {
                    wait_for_pid_exit(pid, Duration::from_secs(10));
                }
                let _ = remove_verified_old_backup(&old_path, &expected_dir, &expected_stem);
            });
        }

        Ok(())
    }
}

/// Strictly verify an update package before auto-replace:
/// 1. Size >= 4096 bytes
/// 2. Windows PE64 (AMD64 + PE32+) header check
/// 3. Exact lowercase SHA-256 match against trusted metadata (NEVER self-computed fallback).
pub fn verify_staged_package(path: &Path, expected_sha256: &str) -> io::Result<()> {
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "缺少可信的 64 位 SHA-256 摘要，禁止自动原位替换",
        ));
    }

    let data = fs::read(path)?;
    if data.len() < 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("安装包体积异常过小（{} 字节）", data.len()),
        ));
    }
    let pe_res = validate_pe64_header(&data[..data.len().min(4096)]);
    if pe_res != PeValidationResult::ValidAmd64Pe32Plus {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("PE64 可执行头校验失败：{pe_res:?}"),
        ));
    }
    let actual = sha256_hex_bytes(&data);
    if actual != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("SHA-256 校验失败：预期 {expected}，实际 {actual}"),
        ));
    }
    Ok(())
}

/// Execute single-file temporary helper logic for Rust -> next upgrades with automatic rollback.
///
/// Steps:
/// 1. Wait for `old_pid` to exit.
/// 2. Verify `staged_new_exe` (PE64 + SHA-256).
/// 3. Snapshot `config_dir`.
/// 4. Rename `target_exe` -> `<target_exe>.<pid>.old`, move `staged_new_exe` -> `target_exe`.
/// 5. Spawn new `target_exe` with `--confirm-file <marker>` + `--updated-from`.
/// 6. Poll for `<marker>` up to `confirm_timeout_ms` (and detect early child crash).
/// 7. On timeout or early crash: terminate child if still alive, move failed new exe aside,
///    restore `<target_exe>.<pid>.old` -> `target_exe`, and restore config snapshot!
pub fn run_update_helper(args: &UpdateHelperArgs) -> HelperOutcome {
    let outcome = run_update_helper_inner(args);
    if let Some(ref rf) = args.result_file
        && let Ok(bytes) = serde_json::to_vec_pretty(&outcome)
    {
        let _ = write_bytes_atomic(rf, &bytes);
    }
    outcome
}

fn run_update_helper_inner(args: &UpdateHelperArgs) -> HelperOutcome {
    if args.old_pid > 0 {
        wait_for_pid_exit(args.old_pid, Duration::from_secs(10));
    }

    if let Err(err) = verify_staged_package(&args.staged_new_exe, &args.expected_sha256) {
        return HelperOutcome {
            status: "verify_failed".into(),
            confirmed: false,
            rolled_back: false,
            old_exe_restored: true,
            config_restored: true,
            detail: err.to_string(),
        };
    }

    let exe_dir = args
        .target_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let staging_dir = exe_dir.join(".update_staging");
    let _ = fs::create_dir_all(&staging_dir);

    let epoch = now_epoch_sec();
    let snapshot_dir = snapshot_config_dir(&args.config_dir, &staging_dir, epoch).ok().flatten();

    let old_backup = PathBuf::from(format!(
        "{}.{}.old",
        args.target_exe.display(),
        std::process::id()
    ));
    let failed_new = staging_dir.join(format!("failed_new_{epoch}.exe"));
    let confirm_file = staging_dir.join(format!("confirm_{epoch}_{}.ok", std::process::id()));
    let _ = fs::remove_file(&confirm_file);

    // Atomic swap: target -> old_backup, staged -> target
    if let Err(err) = replace_file_atomic(&args.target_exe, &old_backup) {
        return HelperOutcome {
            status: "backup_old_failed".into(),
            confirmed: false,
            rolled_back: false,
            old_exe_restored: args.target_exe.exists(),
            config_restored: true,
            detail: format!("备份旧版 exe 失败: {err}"),
        };
    }
    if let Err(err) = replace_file_atomic(&args.staged_new_exe, &args.target_exe) {
        let restored = replace_file_atomic(&old_backup, &args.target_exe).is_ok();
        return HelperOutcome {
            status: "move_new_failed".into(),
            confirmed: false,
            rolled_back: true,
            old_exe_restored: restored,
            config_restored: true,
            detail: format!("移入新版 exe 失败并已回滚: {err}"),
        };
    }

    // Launch new exe and await first-frame confirmation
    let mut cmd = Command::new(&args.target_exe);
    cmd.current_dir(&exe_dir)
        .arg("--updated-from")
        .arg(&args.from_version)
        .arg("--confirm-file")
        .arg(&confirm_file);
    for fa in &args.forward_args {
        cmd.arg(fa);
    }

    let child_res = cmd.spawn();
    let mut child = match child_res {
        Ok(c) => c,
        Err(err) => {
            let (old_ok, cfg_ok) = rollback_swap(
                &args.target_exe,
                &old_backup,
                &failed_new,
                &args.config_dir,
                snapshot_dir.as_deref(),
            );
            return HelperOutcome {
                status: "spawn_failed_rolled_back".into(),
                confirmed: false,
                rolled_back: true,
                old_exe_restored: old_ok,
                config_restored: cfg_ok,
                detail: format!("拉起新版进程失败，已回滚: {err}"),
            };
        }
    };

    let deadline = Instant::now() + Duration::from_millis(args.confirm_timeout_ms.max(200));
    let mut confirmed = false;
    let mut early_exit_reason: Option<String> = None;

    while Instant::now() < deadline {
        if confirm_file.exists() {
            confirmed = true;
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if confirm_file.exists() {
                    confirmed = true;
                } else {
                    early_exit_reason = Some(format!("新版进程在首帧确认前退出（{status}）"));
                }
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(30)),
            Err(err) => {
                early_exit_reason = Some(format!("查询子进程状态失败: {err}"));
                break;
            }
        }
    }

    if confirmed {
        // Confirmation received! Clean up ONLY this transaction's old backup.
        let _ = fs::remove_file(&confirm_file);
        let _ = fs::remove_file(&old_backup);
        return HelperOutcome {
            status: "confirmed".into(),
            confirmed: true,
            rolled_back: false,
            old_exe_restored: false,
            config_restored: false,
            detail: "新版首帧确认成功，事务完成".into(),
        };
    }

    // Timeout or pre-first-frame failure -> stop child and roll back atomically.
    terminate_child_and_wait(&mut child);
    let (old_ok, cfg_ok) = rollback_swap(
        &args.target_exe,
        &old_backup,
        &failed_new,
        &args.config_dir,
        snapshot_dir.as_deref(),
    );
    let reason = early_exit_reason
        .unwrap_or_else(|| format!("等待新版首帧确认超时（{}ms）", args.confirm_timeout_ms));
    HelperOutcome {
        status: "rolled_back".into(),
        confirmed: false,
        rolled_back: true,
        old_exe_restored: old_ok,
        config_restored: cfg_ok,
        detail: format!("{reason}；已自动恢复旧版 exe 与配置快照"),
    }
}

fn terminate_child_and_wait(child: &mut Child) {
    let _ = child.kill();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => thread::sleep(Duration::from_millis(30)),
            Err(_) => return,
        }
    }
}

fn rollback_swap(
    target_exe: &Path,
    old_backup: &Path,
    failed_new: &Path,
    config_dir: &Path,
    snapshot_dir: Option<&Path>,
) -> (bool, bool) {
    let mut old_restored = false;
    for _ in 0..20 {
        let moved_failed = if target_exe.exists() {
            replace_file_atomic(target_exe, failed_new).is_ok()
        } else {
            true
        };
        if moved_failed && replace_file_atomic(old_backup, target_exe).is_ok() {
            old_restored = true;
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let cfg_restored = if let Some(snap) = snapshot_dir {
        restore_config_snapshot(snap, config_dir).is_ok()
    } else {
        true
    };

    (old_restored, cfg_restored)
}

/// Check whether `target_exe`'s parent directory allows safe in-place replacement.
#[must_use]
pub fn is_in_place_update_allowed(target_exe: &Path) -> bool {
    target_exe.parent().is_some_and(is_dir_writable)
}

/// Save a verified update binary into an isolated fallback `Updates/` directory when the install
/// directory is read-only (ACL protected). NEVER touches `target_exe` or its directory!
pub fn save_verified_fallback_update(
    staged_new_exe: &Path,
    expected_sha256: &str,
    fallback_updates_dir: &Path,
    tag_name: &str,
) -> io::Result<PathBuf> {
    verify_staged_package(staged_new_exe, expected_sha256)?;
    fs::create_dir_all(fallback_updates_dir)?;
    let safe_tag: String = tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let file_name = if safe_tag.is_empty() {
        "SerialTool_update.exe".to_string()
    } else {
        format!("SerialTool_v{safe_tag}.exe")
    };
    let dest = fallback_updates_dir.join(file_name);
    let bytes = fs::read(staged_new_exe)?;
    write_bytes_atomic(&dest, &bytes)?;
    Ok(dest)
}

/// Idempotently recover from an interrupted mid-swap crash / power-loss:
/// - If `target_exe` is missing while a verified `<target_exe>.<pid>.old` (or `.old`) backup exists
///   in the same directory, restores it atomically to `target_exe`.
/// - If `.update_staging/pending_upgrade.json` was left in `PendingFirstFrame` and holds a valid
///   config snapshot, restores the snapshot and marks the transaction `RolledBack`.
/// Returns `Ok(true)` if any recovery action was performed, `Ok(false)` if already clean.
pub fn recover_interrupted_upgrade(
    target_exe: &Path,
    config_dir: &Path,
) -> io::Result<bool> {
    let Some(exe_dir) = target_exe.parent() else {
        return Ok(false);
    };
    let exe_name = target_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("SerialTool.exe");
    let lower_exe = exe_name.to_ascii_lowercase();
    let mut recovered = false;

    // 1. Restore missing target_exe from exact matching `<exe>.old` or `<exe>.<pid>.old`
    if !target_exe.exists() && exe_dir.is_dir() {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = fs::read_dir(exe_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && let Some(n) = p.file_name().and_then(|s| s.to_str())
                {
                    let ln = n.to_ascii_lowercase();
                    if ln == format!("{lower_exe}.old")
                        || (ln.starts_with(&format!("{lower_exe}.")) && ln.ends_with(".old"))
                    {
                        candidates.push(p);
                    }
                }
            }
        }
        candidates.sort();
        if let Some(backup) = candidates.last() {
            replace_file_atomic(backup, target_exe)?;
            recovered = true;
        }
    }

    // 2. If pending_upgrade.json remained in PendingFirstFrame, restore its config snapshot once
    let tx_path = exe_dir.join(".update_staging").join("pending_upgrade.json");
    if tx_path.is_file()
        && let Ok(raw) = fs::read_to_string(&tx_path)
        && let Ok(mut tx) = serde_json::from_str::<UpgradeTransaction>(&raw)
        && tx.stage == UpgradeStage::PendingFirstFrame
    {
        if let Some(ref snap) = tx.config_snapshot_dir
            && snap.is_dir()
        {
            restore_config_snapshot(snap, config_dir)?;
            recovered = true;
        }
        tx.stage = UpgradeStage::RolledBack;
        if let Ok(json) = serde_json::to_vec_pretty(&tx) {
            let _ = write_bytes_atomic(&tx_path, &json);
        }
    }

    Ok(recovered)
}

/// Build the CLI argument list passed to the temporary single-file update helper executable.
#[must_use]
pub fn build_update_helper_args(
    old_pid: u32,
    target_exe: &Path,
    staged_new_exe: &Path,
    expected_sha256: &str,
    config_dir: &Path,
    from_version: &str,
    confirm_timeout_ms: u64,
) -> Vec<String> {
    vec![
        "--update-helper".to_string(),
        "--helper-old-pid".to_string(),
        old_pid.to_string(),
        "--helper-target-exe".to_string(),
        target_exe.to_string_lossy().into_owned(),
        "--helper-staged-exe".to_string(),
        staged_new_exe.to_string_lossy().into_owned(),
        "--helper-sha256".to_string(),
        expected_sha256.to_string(),
        "--helper-config-dir".to_string(),
        config_dir.to_string_lossy().into_owned(),
        "--helper-from-version".to_string(),
        from_version.to_string(),
        "--helper-confirm-timeout-ms".to_string(),
        confirm_timeout_ms.to_string(),
    ]
}

/// Copy the currently running single-file exe to a temporary helper executable and spawn it
/// in `--update-helper` mode so the main app can exit cleanly while the helper swaps & monitors first frame.
pub fn spawn_single_file_update_helper(
    target_exe: &Path,
    staged_new_exe: &Path,
    expected_sha256: &str,
    config_dir: &Path,
    from_version: &str,
) -> io::Result<()> {
    let pid = std::process::id();
    let helper_exe = std::env::temp_dir().join(format!("SerialTool_updater_{pid}.exe"));
    fs::copy(target_exe, &helper_exe)?;
    let args = build_update_helper_args(
        pid,
        target_exe,
        staged_new_exe,
        expected_sha256,
        config_dir,
        from_version,
        15_000,
    );
    Command::new(&helper_exe).args(&args).spawn()?;
    Ok(())
}

/// Snapshot all top-level `.json` files in `config_dir` into a private staging snapshot folder.
pub fn snapshot_config_dir(
    config_dir: &Path,
    staging_dir: &Path,
    epoch: u64,
) -> io::Result<Option<PathBuf>> {
    if !config_dir.is_dir() {
        return Ok(None);
    }
    let snap = staging_dir.join(format!("config_snapshot_{epoch}_{}", std::process::id()));
    fs::create_dir_all(&snap)?;
    let mut copied = 0usize;
    for entry in fs::read_dir(config_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            && let Some(name) = path.file_name()
        {
            fs::copy(&path, snap.join(name))?;
            copied += 1;
        }
    }
    if copied == 0 {
        let _ = fs::remove_dir_all(&snap);
        Ok(None)
    } else {
        Ok(Some(snap))
    }
}

/// Restore backed-up JSON files from `snapshot_dir` back into `config_dir` atomically.
pub fn restore_config_snapshot(snapshot_dir: &Path, config_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(config_dir)?;
    for entry in fs::read_dir(snapshot_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file()
            && let Some(name) = path.file_name()
        {
            let bytes = fs::read(&path)?;
            write_bytes_atomic(&config_dir.join(name), &bytes)?;
        }
    }
    Ok(())
}

/// Strictly remove ONLY the verified old backup belonging to this transaction in `expected_dir`.
/// Never wildcard-sweeps unrelated `.old` files!
pub fn remove_verified_old_backup(
    old_path: &Path,
    expected_dir: &Path,
    expected_exe_name: &str,
) -> io::Result<bool> {
    let Some(parent) = old_path.parent() else {
        return Ok(false);
    };
    let canon_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let canon_expected =
        fs::canonicalize(expected_dir).unwrap_or_else(|_| expected_dir.to_path_buf());
    if canon_parent != canon_expected {
        return Ok(false);
    }

    let Some(name) = old_path.file_name().and_then(|n| n.to_str()) else {
        return Ok(false);
    };
    let lower_name = name.to_ascii_lowercase();
    let lower_exe = expected_exe_name.to_ascii_lowercase();
    // Accept only `<exe>.old` or `<exe>.<pid>.old`
    let valid_backup_name = lower_name == format!("{lower_exe}.old")
        || (lower_name.starts_with(&format!("{lower_exe}.")) && lower_name.ends_with(".old"));
    if !valid_backup_name {
        return Ok(false);
    }

    for _ in 0..20 {
        if !old_path.exists() {
            return Ok(true);
        }
        if fs::remove_file(old_path).is_ok() {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(false)
}

pub fn wait_for_pid_exit(pid: u32, timeout: Duration) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };

        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
                let _ = WaitForSingleObject(handle, ms);
                let _ = CloseHandle(handle);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout);
    }
}

fn now_epoch_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_cleanup_refuses_unrelated_old_files_in_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        let unrelated = dir.path().join("OtherApp.exe.old");
        let valid = dir.path().join("SerialTool.exe.old");
        fs::write(&unrelated, b"keep-me").unwrap();
        fs::write(&valid, b"remove-me").unwrap();

        assert!(!remove_verified_old_backup(&unrelated, dir.path(), "SerialTool.exe").unwrap());
        assert!(unrelated.exists(), "unrelated .old file must NEVER be deleted");

        assert!(remove_verified_old_backup(&valid, dir.path(), "SerialTool.exe").unwrap());
        assert!(!valid.exists());
    }

    #[test]
    fn migration_guard_snapshots_config_and_locks_writes_until_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_dir = dir.path().join("Config");
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::write(cfg_dir.join("ui_settings.json"), br#"{"Baud":"115200"}"#).unwrap();

        let exe_path = dir.path().join("SerialTool.exe");
        let args = UpdateStartupArgs {
            updated_from: Some("1.8.5".into()),
            ..Default::default()
        };

        let mut guard = MigrationGuard::begin_if_upgraded(&exe_path, &cfg_dir, "1.9.0", &args)
            .unwrap()
            .expect("guard active");
        assert!(!guard.config_writes_allowed);
        assert_eq!(guard.tx.stage, UpgradeStage::PendingFirstFrame);
        let snap = guard
            .tx
            .config_snapshot_dir
            .as_ref()
            .expect("snapshot created");
        assert!(snap.join("ui_settings.json").exists());

        guard.confirm_first_frame().unwrap();
        assert!(guard.config_writes_allowed);
        assert_eq!(guard.tx.stage, UpgradeStage::Confirmed);
    }

    #[test]
    fn helper_args_round_trip_uses_update_helper_and_preserves_prerelease_from_version() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("SerialTool.exe");
        let staged = dir.path().join("staged.exe");
        let cfg = dir.path().join("Config");
        let args = build_update_helper_args(
            4242,
            &target,
            &staged,
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            &cfg,
            "1.9.0-preview.1",
            15_000,
        );
        let parsed = parse_startup_args(&args);
        let h = parsed
            .helper_mode
            .expect("build_update_helper_args must parse into helper_mode");
        assert_eq!(h.old_pid, 4242);
        assert_eq!(h.from_version, "1.9.0-preview.1");
        assert_eq!(h.target_exe, target);
        assert_eq!(h.staged_new_exe, staged);
        assert_eq!(h.config_dir, cfg);
    }

    #[test]
    fn interrupted_mid_swap_recovery_is_idempotent_and_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("SerialTool.exe");
        let backup = dir.path().join("SerialTool.exe.9999.old");
        let sibling = dir.path().join("OtherApp.exe.old");
        let cfg = dir.path().join("Config");
        let snap = dir.path().join(".update_staging").join("config_snapshot_1");
        fs::create_dir_all(&cfg).unwrap();
        fs::create_dir_all(&snap).unwrap();

        fs::write(&backup, b"OLD_EXE_BYTES").unwrap();
        fs::write(&sibling, b"UNRELATED_APP").unwrap();
        fs::write(cfg.join("ui_settings.json"), b"CORRUPTED_PARTIAL").unwrap();
        fs::write(snap.join("ui_settings.json"), br#"{"Baud":"115200"}"#).unwrap();

        let tx = UpgradeTransaction {
            updated_from: "1.9.0-preview.1".into(),
            target_version: "1.9.0-rc.1".into(),
            target_exe: target.clone(),
            old_backup_path: Some(backup.clone()),
            config_snapshot_dir: Some(snap),
            stage: UpgradeStage::PendingFirstFrame,
            created_epoch_sec: 1,
            confirmed_epoch_sec: None,
        };
        let tx_path = dir.path().join(".update_staging").join("pending_upgrade.json");
        fs::write(&tx_path, serde_json::to_vec_pretty(&tx).unwrap()).unwrap();

        // First recovery restores target_exe & config snapshot cleanly
        assert!(recover_interrupted_upgrade(&target, &cfg).unwrap());
        assert_eq!(fs::read(&target).unwrap(), b"OLD_EXE_BYTES");
        assert_eq!(
            fs::read_to_string(cfg.join("ui_settings.json")).unwrap(),
            r#"{"Baud":"115200"}"#
        );
        assert!(sibling.exists(), "unrelated sibling backup must never be touched");

        // Second recovery call is a clean idempotent no-op
        assert!(!recover_interrupted_upgrade(&target, &cfg).unwrap());
    }
}
