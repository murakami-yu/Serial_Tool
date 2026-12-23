//! Daily rolling application log (`Logs/app/app_yyyyMMdd.log`, 30-day retention,
//! non-blocking bounded background writer, `flush()`, and Win32/Socket error code formatter).
//!
//! 1:1 port of `src/SerialTool.App/Services/AppLog.cs`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime};

use chrono::Local;
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

const RETENTION_DAYS: u64 = 30;
const MAX_QUEUED_ENTRIES: usize = 16_384;

enum AppLogCmd {
    Line { day: String, line: String },
    Flush(Arc<(Mutex<bool>, Condvar)>),
}

/// Instance-based or global daily rolling application logger.
pub struct AppLogger {
    dir: PathBuf,
    tx: Sender<AppLogCmd>,
}

impl AppLogger {
    /// Create a new daily rolling logger rooted at `dir` (cleans up files older than 30 days).
    #[must_use]
    pub fn open(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        cleanup_old_logs(&dir);

        let (tx, rx) = bounded::<AppLogCmd>(MAX_QUEUED_ENTRIES);
        let worker_dir = dir.clone();
        let _ = thread::Builder::new()
            .name("AppLogWriter".into())
            .spawn(move || run_writer_loop(&worker_dir, rx));

        Self { dir, tx }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn info(&self, msg: &str) {
        self.write_entry("INFO", msg, None);
    }

    pub fn warn(&self, msg: &str, detail: Option<&str>) {
        self.write_entry("WARN", msg, detail);
    }

    pub fn error(&self, msg: &str, detail: Option<&str>) {
        self.write_entry("ERROR", msg, detail);
    }

    /// Synchronously drain pending log lines to disk (up to `timeout`).
    pub fn flush(&self, timeout: Duration) {
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        if self.tx.send(AppLogCmd::Flush(Arc::clone(&signal))).is_err() {
            return;
        }
        let (lock, cv) = &*signal;
        if let Ok(done) = lock.lock()
            && !*done
        {
            let _ = cv.wait_timeout(done, timeout);
        }
    }

    fn write_entry(&self, level: &str, message: &str, detail: Option<&str>) {
        let now = Local::now();
        let day = now.format("%Y%m%d").to_string();
        let ts = now.format("%Y-%m-%d %H:%M:%S%.3f");
        let tid = current_thread_tag();
        let line = match detail {
            Some(d) if !d.is_empty() => format!("[{ts}] [{level}] [{tid}] {message} | {d}"),
            _ => format!("[{ts}] [{level}] [{tid}] {message}"),
        };
        if let Err(TrySendError::Full(_)) = self.tx.try_send(AppLogCmd::Line { day, line }) {
            // Bounded non-blocking log queue never stalls UI or native DLL callbacks
        }
    }
}

fn current_thread_tag() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        format!("T{}", unsafe { GetCurrentThreadId() })
    }
    #[cfg(not(windows))]
    {
        format!("{:?}", thread::current().id())
    }
}

fn run_writer_loop(dir: &Path, rx: Receiver<AppLogCmd>) {
    let mut current_day = String::new();
    let mut writer: Option<BufWriter<File>> = None;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            AppLogCmd::Line { day, line } => {
                write_line(dir, &mut current_day, &mut writer, &day, &line);
                // Drain burst before flushing once
                while let Ok(next) = rx.try_recv() {
                    match next {
                        AppLogCmd::Line { day: d2, line: l2 } => {
                            write_line(dir, &mut current_day, &mut writer, &d2, &l2);
                        }
                        AppLogCmd::Flush(sig) => {
                            if let Some(ref mut w) = writer {
                                let _ = w.flush();
                            }
                            notify_flush(&sig);
                        }
                    }
                }
                if let Some(ref mut w) = writer {
                    let _ = w.flush();
                }
            }
            AppLogCmd::Flush(sig) => {
                if let Some(ref mut w) = writer {
                    let _ = w.flush();
                }
                notify_flush(&sig);
            }
        }
    }

    if let Some(ref mut w) = writer {
        let _ = w.flush();
    }
}

fn write_line(
    dir: &Path,
    current_day: &mut String,
    writer: &mut Option<BufWriter<File>>,
    day: &str,
    line: &str,
) {
    if writer.is_none() || current_day != day {
        if let Some(mut old) = writer.take() {
            let _ = old.flush();
        }
        let path = dir.join(format!("app_{day}.log"));
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
            *writer = Some(BufWriter::with_capacity(8192, file));
            current_day.clear();
            current_day.push_str(day);
        }
    }
    if let Some(ref mut w) = *writer
        && writeln!(w, "{line}").is_err()
    {
        *writer = None;
        current_day.clear();
    }
}

fn notify_flush(sig: &(Mutex<bool>, Condvar)) {
    if let Ok(mut done) = sig.0.lock() {
        *done = true;
        sig.1.notify_all();
    }
}

fn cleanup_old_logs(dir: &Path) {
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(RETENTION_DAYS * 86_400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_app_log = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("app_") && n.ends_with(".log"));
        if !is_app_log {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && let Ok(modified) = meta.modified()
            && modified < cutoff
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Format a structured error line matching `AppLog.FormatExceptionForLog` (Win32 / HRESULT / Socket tags).
#[must_use]
pub fn format_error_for_log(
    type_name: &str,
    message: &str,
    hresult_or_win32: Option<i32>,
    socket_error: Option<(&str, i32)>,
) -> String {
    if let Some((sock_name, sock_code)) = socket_error {
        let uhr = hresult_or_win32.unwrap_or(0) as u32;
        return format!(
            "{type_name}: {message} [SocketError={sock_name}({sock_code}), HResult=0x{uhr:08X}]"
        );
    }

    if let Some(hr) = hresult_or_win32 {
        let uhr = hr as u32;
        let has_win32_hr = (uhr & 0xFFFF_0000) == 0x8007_0000;
        let has_raw_win32 = (1..=0xFFFF).contains(&hr);
        if has_win32_hr || has_raw_win32 {
            let win32 = if has_win32_hr { hr & 0xFFFF } else { hr };
            return format!(
                "{type_name}: {message} [HResult=0x{uhr:08X}, Win32=0x{win32:X}/{win32}]"
            );
        }
        if hr != 0 {
            return format!("{type_name}: {message} [HResult=0x{uhr:08X}]");
        }
    }

    format!("{type_name}: {message}")
}

/// Convenience helper formatting a `std::io::Error` with raw OS / Win32 code when present.
#[must_use]
pub fn format_io_error_for_log(err: &io::Error) -> String {
    format_error_for_log("IOError", &err.to_string(), err.raw_os_error(), None)
}

static GLOBAL_APP_LOG: OnceLock<AppLogger> = OnceLock::new();

/// Initialize or retrieve the global `AppLog` rooted under `<logs_dir>/app`.
pub fn init_global_app_log(logs_dir: &Path) -> &'static AppLogger {
    GLOBAL_APP_LOG.get_or_init(|| AppLogger::open(logs_dir.join("app")))
}

/// Retrieve global `AppLog` if already initialized.
#[must_use]
pub fn global_app_log() -> Option<&'static AppLogger> {
    GLOBAL_APP_LOG.get()
}
