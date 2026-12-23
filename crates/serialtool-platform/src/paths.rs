//! Portable Config/Logs directory resolution, atomic file writes, and corrupt backups.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Resolved Config & Logs root directories (portable exe-adjacent or `%LOCALAPPDATA%\SerialTool`).
#[derive(Debug, Clone)]
pub struct StorageRoots {
    pub exe_dir: PathBuf,
    pub config_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub fell_back_to_local_appdata: bool,
}

impl StorageRoots {
    /// Resolve portable roots relative to `exe_dir`, falling back to `%LOCALAPPDATA%\SerialTool` if read-only.
    #[must_use]
    pub fn resolve_for_exe_dir(exe_dir: &Path) -> Self {
        let portable_cfg = exe_dir.join("Config");
        let portable_logs = exe_dir.join("Logs");
        if is_dir_writable(&portable_cfg) {
            let _ = fs::create_dir_all(&portable_logs);
            return Self {
                exe_dir: exe_dir.to_path_buf(),
                config_dir: portable_cfg,
                logs_dir: portable_logs,
                fell_back_to_local_appdata: false,
            };
        }

        let base = local_app_data_root().join("SerialTool");
        let cfg = base.join("Config");
        let logs = base.join("Logs");
        let _ = fs::create_dir_all(&cfg);
        let _ = fs::create_dir_all(&logs);
        Self {
            exe_dir: exe_dir.to_path_buf(),
            config_dir: cfg,
            logs_dir: logs,
            fell_back_to_local_appdata: true,
        }
    }

    /// Resolve read path: primary writable `Config/` first, falling back to read-only exe-adjacent seed.
    #[must_use]
    pub fn resolve_read_path(&self, file_name: &str) -> PathBuf {
        let primary = self.config_dir.join(file_name);
        if primary.exists() {
            return primary;
        }
        let seed = self.exe_dir.join("Config").join(file_name);
        if seed != primary && seed.exists() {
            return seed;
        }
        primary
    }
}

#[must_use]
pub fn is_dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let probe = dir.join(format!(".probe_{}_{nanos}", std::process::id()));
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// Atomically write UTF-8 (no BOM) bytes to `path` via same-directory temp file + replace.
pub fn write_bytes_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp = path.with_file_name(format!(".{file_name}.{}.{nanos}.tmp", std::process::id()));
    fs::write(&tmp, data)?;

    match replace_file_atomic(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

/// Atomically replace `dst` with `src` on the same volume.
pub fn replace_file_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::PCWSTR;

        let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: Both buffers are NUL-terminated UTF-16 slices live for the duration of the call.
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst)
    }
}

/// Backup a corrupt file to `<path>.corrupt.<epoch>.bak`.
pub fn backup_corrupt(path: &Path) -> io::Result<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut bak = PathBuf::from(format!("{}.corrupt.{secs}.bak", path.display()));
    if bak.exists() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        bak = PathBuf::from(format!("{}.corrupt.{secs}_{nanos}.bak", path.display()));
    }
    if fs::rename(path, &bak).is_err() {
        fs::copy(path, &bak)?;
    }
    Ok(bak)
}

fn local_app_data_root() -> PathBuf {
    if let Some(v) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(v);
    }
    std::env::temp_dir()
}
