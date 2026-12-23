//! Portable Config/Logs directory resolution, atomic file writes, corrupt backups,
//! and typed `ConfigStorage` for all 11 `Config/*.json` v1.8.5-compatible files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serialtool_core::config::{
    AUTO_REPLY_FILE_NAME, AutoReplyDto, FEEDBACK_SETTINGS_FILE_NAME, FIELD_PLOTS_FILE_NAME,
    FRAME_TEMPLATES_FILE_NAME, FeedbackSettingsData, FieldPlotDto, KNOWN_HOSTS_FILE_NAME,
    KnownHostEntry, RTT_LAST_FILE_NAME, RttLastUsedDto, SEND_FRAMES_FILE_NAME, SavedSessionDto,
    SendFrameDto, TERMINAL_SESSIONS_FILE_NAME, TOOLS_SETTINGS_FILE_NAME, ToolsSettingsDto,
    UI_SETTINGS_FILE_NAME, UPDATE_SETTINGS_FILE_NAME, UiSettingsFile, UpdateSettingsData,
    default_auto_replies, default_field_plots, default_send_frames, load_auto_replies_from_str,
    load_field_plots_from_str, load_frame_templates_from_str, load_known_hosts_from_str,
    load_rtt_last_from_str, load_send_frames_from_str, load_terminal_sessions_from_str,
    save_auto_replies_to_string, save_field_plots_to_string, save_frame_templates_to_string,
    save_known_hosts_to_string, save_rtt_last_to_string, save_send_frames_to_string,
    save_terminal_sessions_to_string,
};
use serialtool_core::framing::FrameTemplate;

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
        let fallback_base = local_app_data_root().join("SerialTool");
        Self::resolve_with_fallback(exe_dir, &fallback_base)
    }

    /// Resolve portable roots relative to `exe_dir`, falling back to `fallback_base` if `exe_dir/Config` is not writable.
    #[must_use]
    pub fn resolve_with_fallback(exe_dir: &Path, fallback_base: &Path) -> Self {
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

        let cfg = fallback_base.join("Config");
        let logs = fallback_base.join("Logs");
        let _ = fs::create_dir_all(&cfg);
        let _ = fs::create_dir_all(&logs);
        Self {
            exe_dir: exe_dir.to_path_buf(),
            config_dir: cfg,
            logs_dir: logs,
            fell_back_to_local_appdata: true,
        }
    }

    /// Resolve primary write path in the active writable `Config/` directory.
    #[must_use]
    pub fn resolve_write_path(&self, file_name: &str) -> PathBuf {
        self.config_dir.join(file_name)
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

/// Result of loading a JSON configuration file via [`ConfigStorage`].
#[derive(Debug, Clone)]
pub struct ConfigLoadOutcome<T> {
    pub value: T,
    pub read_path: PathBuf,
    pub used_default: bool,
    pub corrupt_backup: Option<PathBuf>,
    pub skipped_corrupt_items: usize,
    pub warning: Option<String>,
}

/// Typed anti-corruption persistence manager for all 11 `Config/*.json` files.
#[derive(Debug, Clone)]
pub struct ConfigStorage {
    roots: StorageRoots,
}

impl ConfigStorage {
    #[must_use]
    pub fn new(roots: StorageRoots) -> Self {
        Self { roots }
    }

    #[must_use]
    pub fn for_exe_dir(exe_dir: &Path) -> Self {
        Self::new(StorageRoots::resolve_for_exe_dir(exe_dir))
    }

    #[must_use]
    pub fn roots(&self) -> &StorageRoots {
        &self.roots
    }

    #[must_use]
    pub fn write_path(&self, file_name: &str) -> PathBuf {
        self.roots.resolve_write_path(file_name)
    }

    #[must_use]
    pub fn read_path(&self, file_name: &str) -> PathBuf {
        self.roots.resolve_read_path(file_name)
    }

    fn backup_if_writable(&self, read_path: &Path) -> Option<PathBuf> {
        let primary_dir = &self.roots.config_dir;
        if read_path.starts_with(primary_dir) {
            backup_corrupt(read_path).ok()
        } else {
            None
        }
    }

    fn read_utf8_strip_bom(path: &Path) -> io::Result<String> {
        let raw = fs::read_to_string(path)?;
        Ok(raw.strip_prefix('\u{FEFF}').unwrap_or(&raw).to_string())
    }

    // ---------- 1. ui_settings.json ----------

    #[must_use]
    pub fn load_ui_settings(&self) -> ConfigLoadOutcome<UiSettingsFile> {
        let path = self.read_path(UI_SETTINGS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: UiSettingsFile::default_v185(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            UiSettingsFile::from_json_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: UiSettingsFile::default_v185(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {UI_SETTINGS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_ui_settings(&self, value: &UiSettingsFile) -> io::Result<()> {
        let json = value
            .to_json_pretty()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(UI_SETTINGS_FILE_NAME), &json)
    }

    // ---------- 2. frame_templates.json ----------

    #[must_use]
    pub fn load_frame_templates(&self) -> ConfigLoadOutcome<Vec<FrameTemplate>> {
        let path = self.read_path(FRAME_TEMPLATES_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: FrameTemplate::default_presets(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_frame_templates_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(res) => ConfigLoadOutcome {
                value: res.templates,
                read_path: path,
                used_default: res.fell_back_to_defaults,
                corrupt_backup: None,
                skipped_corrupt_items: res.skipped_corrupt_items,
                warning: if res.skipped_corrupt_items > 0 {
                    Some(format!(
                        "{FRAME_TEMPLATES_FILE_NAME} 跳过 {} 个损坏模板项",
                        res.skipped_corrupt_items
                    ))
                } else {
                    None
                },
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: FrameTemplate::default_presets(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {FRAME_TEMPLATES_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_frame_templates(&self, templates: &[FrameTemplate]) -> io::Result<()> {
        let json = save_frame_templates_to_string(templates)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(FRAME_TEMPLATES_FILE_NAME), &json)
    }

    // ---------- 3. send_frames.json ----------

    #[must_use]
    pub fn load_send_frames(&self) -> ConfigLoadOutcome<Vec<SendFrameDto>> {
        let path = self.read_path(SEND_FRAMES_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: default_send_frames(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_send_frames_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: default_send_frames(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {SEND_FRAMES_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_send_frames(&self, frames: &[SendFrameDto]) -> io::Result<()> {
        let json = save_send_frames_to_string(frames)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(SEND_FRAMES_FILE_NAME), &json)
    }

    // ---------- 4. field_plots.json ----------

    #[must_use]
    pub fn load_field_plots(&self) -> ConfigLoadOutcome<Vec<FieldPlotDto>> {
        let path = self.read_path(FIELD_PLOTS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: default_field_plots(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_field_plots_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: default_field_plots(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {FIELD_PLOTS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_field_plots(&self, plots: &[FieldPlotDto]) -> io::Result<()> {
        let json = save_field_plots_to_string(plots)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(FIELD_PLOTS_FILE_NAME), &json)
    }

    // ---------- 5. auto_reply.json ----------

    #[must_use]
    pub fn load_auto_replies(&self) -> ConfigLoadOutcome<Vec<AutoReplyDto>> {
        let path = self.read_path(AUTO_REPLY_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: default_auto_replies(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_auto_replies_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: default_auto_replies(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {AUTO_REPLY_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_auto_replies(&self, replies: &[AutoReplyDto]) -> io::Result<()> {
        let json = save_auto_replies_to_string(replies)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(AUTO_REPLY_FILE_NAME), &json)
    }

    // ---------- 6. known_hosts.json ----------
    // Matches `KnownHostsStore.cs`: corrupt file returns empty table in memory and NEVER auto-overwrites disk.

    #[must_use]
    pub fn load_known_hosts(&self) -> ConfigLoadOutcome<Vec<KnownHostEntry>> {
        let path = self.read_path(KNOWN_HOSTS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: Vec::new(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_known_hosts_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => ConfigLoadOutcome {
                value: Vec::new(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: Some(format!(
                    "读取 {KNOWN_HOSTS_FILE_NAME} 失败（保持原文件不覆盖）: {err}"
                )),
            },
        }
    }

    pub fn save_known_hosts(&self, entries: &[KnownHostEntry]) -> io::Result<()> {
        let json = save_known_hosts_to_string(entries)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(KNOWN_HOSTS_FILE_NAME), &json)
    }

    // ---------- 7. terminal_sessions.json ----------

    #[must_use]
    pub fn load_terminal_sessions(&self) -> ConfigLoadOutcome<Vec<SavedSessionDto>> {
        let path = self.read_path(TERMINAL_SESSIONS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: Vec::new(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_terminal_sessions_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: Vec::new(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {TERMINAL_SESSIONS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_terminal_sessions(&self, sessions: &[SavedSessionDto]) -> io::Result<()> {
        let json = save_terminal_sessions_to_string(sessions)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(TERMINAL_SESSIONS_FILE_NAME), &json)
    }

    // ---------- 8. rtt_last.json ----------

    #[must_use]
    pub fn load_rtt_last(&self) -> ConfigLoadOutcome<Option<RttLastUsedDto>> {
        let path = self.read_path(RTT_LAST_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: None,
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            load_rtt_last_from_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                used_default: value.is_none(),
                value,
                read_path: path,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: None,
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {RTT_LAST_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_rtt_last(&self, value: &RttLastUsedDto) -> io::Result<()> {
        let json = save_rtt_last_to_string(value)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(RTT_LAST_FILE_NAME), &json)
    }

    // ---------- 9. tools_settings.json ----------

    #[must_use]
    pub fn load_tools_settings(&self) -> ConfigLoadOutcome<ToolsSettingsDto> {
        let path = self.read_path(TOOLS_SETTINGS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: ToolsSettingsDto::default(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            ToolsSettingsDto::from_json_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: ToolsSettingsDto::default(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {TOOLS_SETTINGS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_tools_settings(&self, value: &ToolsSettingsDto) -> io::Result<()> {
        let json = value
            .to_json_pretty()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(TOOLS_SETTINGS_FILE_NAME), &json)
    }

    // ---------- 10. update_settings.json ----------

    #[must_use]
    pub fn load_update_settings(&self) -> ConfigLoadOutcome<UpdateSettingsData> {
        let path = self.read_path(UPDATE_SETTINGS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: UpdateSettingsData::default(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            UpdateSettingsData::from_json_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: UpdateSettingsData::default(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {UPDATE_SETTINGS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_update_settings(&self, value: &UpdateSettingsData) -> io::Result<()> {
        let json = value
            .to_json_pretty()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(UPDATE_SETTINGS_FILE_NAME), &json)
    }

    // ---------- 11. feedback_settings.json ----------

    #[must_use]
    pub fn load_feedback_settings(&self) -> ConfigLoadOutcome<FeedbackSettingsData> {
        let path = self.read_path(FEEDBACK_SETTINGS_FILE_NAME);
        if !path.exists() {
            return ConfigLoadOutcome {
                value: FeedbackSettingsData::default(),
                read_path: path,
                used_default: true,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            };
        }
        match Self::read_utf8_strip_bom(&path).and_then(|s| {
            FeedbackSettingsData::from_json_str(&s)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(value) => ConfigLoadOutcome {
                value,
                read_path: path,
                used_default: false,
                corrupt_backup: None,
                skipped_corrupt_items: 0,
                warning: None,
            },
            Err(err) => {
                let bak = self.backup_if_writable(&path);
                ConfigLoadOutcome {
                    value: FeedbackSettingsData::default(),
                    read_path: path,
                    used_default: true,
                    corrupt_backup: bak,
                    skipped_corrupt_items: 0,
                    warning: Some(format!("读取 {FEEDBACK_SETTINGS_FILE_NAME} 失败: {err}")),
                }
            }
        }
    }

    pub fn save_feedback_settings(&self, value: &FeedbackSettingsData) -> io::Result<()> {
        let json = value
            .to_json_pretty()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_text_atomic(&self.write_path(FEEDBACK_SETTINGS_FILE_NAME), &json)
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

/// Atomically write UTF-8 (no BOM) text to `path`.
pub fn write_text_atomic(path: &Path, text: &str) -> io::Result<()> {
    write_bytes_atomic(path, text.as_bytes())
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
