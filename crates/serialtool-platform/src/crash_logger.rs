//! Crash & UI-hang diagnostic logger (`Logs/crash/crash_yyyyMMdd_HHmmss_<kind>.log` + `.dmp`):
//! - `panic::set_hook` + Win32 `SetUnhandledExceptionFilter`
//! - `dbghelp.dll` `MiniDumpWriteDump` (dynamically loaded; keeps max 5 `.dmp` files)
//! - UI 5s heartbeat watchdog with 8s sleep-jump guard & 3 consecutive missed cycles
//! - `session.log` startup/exit markers and `--enable-crash-test` support

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;

use crate::app_log::global_app_log;

pub const WATCHDOG_POLL_MS: u64 = 5_000;
pub const SLEEP_JUMP_THRESHOLD_MS: u64 = 8_000;
pub const CONSECUTIVE_MISSED_THRESHOLD: u32 = 3;
pub const MAX_DUMP_FILES: usize = 5;

static CRASH_DIR: OnceLock<PathBuf> = OnceLock::new();
static APP_VERSION: OnceLock<String> = OnceLock::new();
static DUMP_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static FATAL_REPORTED: AtomicBool = AtomicBool::new(false);
static CRASH_TEST_ENABLED: AtomicBool = AtomicBool::new(false);

/// Handle for UI frame loop to report heartbeats to the hang watchdog.
#[derive(Debug, Clone)]
pub struct UiHeartbeat {
    last_beat_epoch_ms: Arc<AtomicU64>,
    stopped: Arc<AtomicBool>,
}

impl UiHeartbeat {
    #[must_use]
    pub fn new() -> Self {
        Self {
            last_beat_epoch_ms: Arc::new(AtomicU64::new(now_epoch_ms())),
            stopped: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Call once per UI frame (or on heartbeat ping) to confirm the UI thread is responsive.
    pub fn beat(&self) {
        self.last_beat_epoch_ms
            .store(now_epoch_ms(), Ordering::Release);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn last_beat_ms(&self) -> u64 {
        self.last_beat_epoch_ms.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

impl Default for UiHeartbeat {
    fn default() -> Self {
        Self::new()
    }
}

/// Check CLI args for `--enable-crash-test` and enable controlled crash-test triggers if present.
pub fn configure_crash_test_flag(args: &[String]) -> bool {
    let enabled = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--enable-crash-test"));
    CRASH_TEST_ENABLED.store(enabled, Ordering::SeqCst);
    enabled
}

#[must_use]
pub fn is_crash_test_enabled() -> bool {
    CRASH_TEST_ENABLED.load(Ordering::Acquire)
}

/// Install panic hook, Win32 unhandled exception filter, and write startup session marker.
pub fn install_crash_logger(logs_dir: &Path, app_version: &str) -> PathBuf {
    let crash_dir = logs_dir.join("crash");
    let _ = fs::create_dir_all(&crash_dir);
    let _ = CRASH_DIR.set(crash_dir.clone());
    let _ = APP_VERSION.set(app_version.to_string());

    write_session_marker(&crash_dir, "启动");

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let detail = format!("{info}\n\n===== Backtrace =====\n{bt}");
        let _ = write_crash_report_to_dir(
            CRASH_DIR.get().map(PathBuf::as_path),
            "Rust Panic 未捕获异常",
            &detail,
            true,
            true,
        );
        prev_hook(info);
    }));

    #[cfg(windows)]
    install_win32_unhandled_exception_filter();

    crash_dir
}

/// Record graceful exit marker in `Logs/crash/session.log`.
pub fn record_clean_exit(crash_dir: &Path) {
    write_session_marker(crash_dir, "正常退出");
}

/// Spawn UI hang watchdog thread (`5s` poll, `8s` sleep-jump guard, `3` consecutive stalls -> dump).
pub fn spawn_ui_watchdog(
    crash_dir: PathBuf,
    heartbeat: UiHeartbeat,
    poll_interval: Duration,
    sleep_jump_threshold: Duration,
    missed_threshold: u32,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("CrashWatchdog".into())
        .spawn(move || {
            let mut missed = 0u32;
            let mut last_seen_beat = heartbeat.last_beat_ms();
            let mut hang_dumped = false;
            let mut recovered_logged = false;
            let mut last_report: Option<PathBuf> = None;

            while !heartbeat.is_stopped() {
                let tick_start = Instant::now();
                let wall_start = SystemTime::now();
                thread::sleep(poll_interval);
                if heartbeat.is_stopped() {
                    break;
                }

                // Sleep/lid-close guard: if wall clock jumped significantly beyond poll interval or backwards,
                // reset missed counter so waking from hibernation never writes a false-positive hang dump.
                let wall_elapsed = SystemTime::now().duration_since(wall_start);
                let mono_elapsed = tick_start.elapsed();
                if wall_elapsed.is_err()
                    || wall_elapsed.is_ok_and(|d| d > sleep_jump_threshold)
                    || mono_elapsed > sleep_jump_threshold
                {
                    missed = 0;
                    last_seen_beat = heartbeat.last_beat_ms();
                    continue;
                }

                let cur_beat = heartbeat.last_beat_ms();
                if cur_beat != last_seen_beat {
                    last_seen_beat = cur_beat;
                    missed = 0;
                    if hang_dumped && !recovered_logged {
                        recovered_logged = true;
                        if let Some(ref p) = last_report {
                            let line = format!(
                                "[{}] UI 线程恢复响应\n",
                                Local::now().format("%Y-%m-%d %H:%M:%S%.3f")
                            );
                            let _ = append_text(p, &line);
                        }
                    }
                } else {
                    missed += 1;
                    if missed >= missed_threshold && !hang_dumped {
                        hang_dumped = true;
                        recovered_logged = false;
                        let approx_secs = (missed as u64) * poll_interval.as_secs().max(1);
                        let kind = format!(
                            "UI 线程挂起（连续 {missed} 周期 / ~{approx_secs}s 无响应）"
                        );
                        last_report = write_crash_report_to_dir(
                            Some(&crash_dir),
                            &kind,
                            "看门狗检出 UI 线程长时间无响应，转储中含全部线程栈，查 UI 主线程等待点即死锁位置",
                            true,
                            false,
                        );
                    }
                }
            }
        })
        .expect("spawn CrashWatchdog thread")
}

/// Write a crash or hang report `.log` (and optionally a `.dmp` via `dbghelp.dll` `MiniDumpWriteDump`).
pub fn write_crash_report_to_dir(
    dir_override: Option<&Path>,
    kind: &str,
    detail: &str,
    with_dump: bool,
    is_fatal: bool,
) -> Option<PathBuf> {
    if is_fatal && FATAL_REPORTED.swap(true, Ordering::SeqCst) {
        return None;
    }
    if DUMP_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return None;
    }

    let result = (|| -> Option<PathBuf> {
        let crash_dir = dir_override
            .map(Path::to_path_buf)
            .or_else(|| CRASH_DIR.get().cloned())?;
        let _ = fs::create_dir_all(&crash_dir);

        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        let base_name = format!("crash_{stamp}_{}", sanitize_filename(kind));
        let log_path = crash_dir.join(format!("{base_name}.log"));
        let dmp_path = crash_dir.join(format!("{base_name}.dmp"));

        let version = APP_VERSION
            .get()
            .map(String::as_str)
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.display().to_string()))
            .unwrap_or_else(|| ".".into());
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".into());

        let report = format!(
            "时间: {}\n类型: {}\n机器: {} / Windows {}\n运行时: Rust {}\n版本: {}\n进程: PID {}，工作目录 {}\n\n===== 异常全文 =====\n{}\n\n请将本文件与同名 .dmp 一并发回诊断；.dmp 可用 Visual Studio / WinDbg 打开查看全部线程栈。\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            kind,
            host,
            std::env::consts::ARCH,
            env!("CARGO_PKG_VERSION"),
            version,
            std::process::id(),
            exe_dir,
            detail
        );
        let _ = fs::write(&log_path, report.as_bytes());

        if let Some(app_log) = global_app_log() {
            app_log.error(&format!("崩溃诊断已写入 {}（{kind}）", log_path.display()), None);
            app_log.flush(Duration::from_millis(500));
        }

        if with_dump {
            #[cfg(windows)]
            {
                match try_write_minidump(&dmp_path) {
                    Ok(()) => {
                        let _ = append_text(
                            &log_path,
                            &format!(
                                "[{}] 转储写入成功: {}\n",
                                Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                                dmp_path.display()
                            ),
                        );
                        cleanup_old_dumps(&crash_dir);
                    }
                    Err(err) => {
                        let _ = append_text(
                            &log_path,
                            &format!(
                                "[{}] 转储写入失败: {err}\n",
                                Local::now().format("%Y-%m-%d %H:%M:%S%.3f")
                            ),
                        );
                        let _ = fs::remove_file(&dmp_path);
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let _ = &dmp_path;
            }
        }

        Some(log_path)
    })();

    DUMP_IN_FLIGHT.store(false, Ordering::SeqCst);
    result
}

/// Cleanup old `.dmp` files keeping at most `MAX_DUMP_FILES` (5) newest dumps.
pub fn cleanup_old_dumps(crash_dir: &Path) {
    let Ok(entries) = fs::read_dir(crash_dir) else {
        return;
    };
    let mut dumps: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
            {
                let mtime = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                Some((mtime, p))
            } else {
                None
            }
        })
        .collect();
    dumps.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, stale) in dumps.into_iter().skip(MAX_DUMP_FILES) {
        let _ = fs::remove_file(stale);
    }
}

fn write_session_marker(crash_dir: &Path, text: &str) {
    let line = format!(
        "[{}] {} (PID {})\n",
        Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
        text,
        std::process::id()
    );
    let _ = append_text(&crash_dir.join("session.log"), &line);
}

fn append_text(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(text.as_bytes())
}

fn sanitize_filename(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | ' ' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect()
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(windows)]
fn install_win32_unhandled_exception_filter() {
    use windows::Win32::System::Diagnostics::Debug::{
        EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
    };

    unsafe extern "system" fn exception_filter(info: *const EXCEPTION_POINTERS) -> i32 {
        let code = if !info.is_null() {
            unsafe {
                let rec = (*info).ExceptionRecord;
                if !rec.is_null() {
                    (*rec).ExceptionCode.0 as u32
                } else {
                    0
                }
            }
        } else {
            0
        };
        let detail = format!("Win32 未处理原生异常 ExceptionCode=0x{code:08X}");
        let _ = write_crash_report_to_dir(
            CRASH_DIR.get().map(PathBuf::as_path),
            "Win32_SEH_未处理异常",
            &detail,
            true,
            true,
        );
        EXCEPTION_CONTINUE_SEARCH
    }

    unsafe {
        let _ = SetUnhandledExceptionFilter(Some(exception_filter));
    }
}

#[cfg(windows)]
fn try_write_minidump(dmp_path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    use libloading::Library;
    use windows::Win32::System::Threading::GetCurrentProcess;

    type FnMiniDumpWriteDump = unsafe extern "system" fn(
        h_process: *mut c_void,
        process_id: u32,
        h_file: *mut c_void,
        dump_type: u32,
        exception_param: *const c_void,
        user_stream_param: *const c_void,
        callback_param: *const c_void,
    ) -> i32;

    let lib = unsafe { Library::new("dbghelp.dll") }
        .map_err(|e| format!("加载 dbghelp.dll 失败: {e}"))?;
    let func: libloading::Symbol<'_, FnMiniDumpWriteDump> = unsafe { lib.get(b"MiniDumpWriteDump\0") }
        .map_err(|e| format!("查找 MiniDumpWriteDump 失败: {e}"))?;

    // WithDataSegs | WithHandleData | WithUnloadedModules | WithIndirectlyReferencedMemory | WithProcessThreadData | WithThreadInfo
    const FULL_DUMP_TYPE: u32 =
        0x0000_0001 | 0x0000_0004 | 0x0000_0020 | 0x0000_0040 | 0x0000_0100 | 0x0000_1000;
    // Fallback without WithHandleData/WithIndirectlyReferencedMemory when concurrent thread/handle churn causes ERROR_PARTIAL_COPY
    const FALLBACK_DUMP_TYPE: u32 = 0x0000_0001 | 0x0000_0020 | 0x0000_0100 | 0x0000_1000;
    let proc = unsafe { GetCurrentProcess() };
    for &dump_type in &[FULL_DUMP_TYPE, FALLBACK_DUMP_TYPE, 0x0000_1000] {
        let file = fs::File::create(dmp_path).map_err(|e| format!("创建转储文件失败: {e}"))?;
        let ok = unsafe {
            func(
                proc.0,
                std::process::id(),
                file.as_raw_handle(),
                dump_type,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if ok != 0 {
            return Ok(());
        }
    }
    Err("MiniDumpWriteDump 返回 FALSE".into())
}
