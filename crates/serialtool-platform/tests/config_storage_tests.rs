//! Platform-layer `ConfigStorage` tests:
//! - Portable vs fallback directory resolution & read-seed inheritance
//! - Atomic UTF-8 (no BOM) writes
//! - Corrupt JSON backup (`.corrupt.<ts>.bak`) for normal configs
//! - Corrupt `known_hosts.json` never auto-overwritten on disk

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serialtool_core::config::{
    KNOWN_HOSTS_FILE_NAME, TOOLS_SETTINGS_FILE_NAME, UI_SETTINGS_FILE_NAME, ToolsSettingsDto,
    UiSettingsFile,
};
use serialtool_platform::paths::{ConfigStorage, StorageRoots};

fn make_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "serialtool_cfg_test_{label}_{}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn config_storage_atomic_write_no_bom_and_corrupt_backup() {
    let root = make_temp_dir("atomic_corrupt");
    let storage = ConfigStorage::new(StorageRoots::resolve_with_fallback(
        &root,
        &root.join("fallback"),
    ));
    assert!(!storage.roots().fell_back_to_local_appdata);

    // Save & reload UiSettings
    let mut ui = UiSettingsFile::default_v185();
    ui.selected_port_name = Some("COM7".to_string());
    storage.save_ui_settings(&ui).unwrap();

    let raw_bytes = fs::read(storage.write_path(UI_SETTINGS_FILE_NAME)).unwrap();
    assert!(
        !raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "config files must be UTF-8 without BOM"
    );

    let loaded = storage.load_ui_settings();
    assert!(!loaded.used_default);
    assert_eq!(loaded.value.selected_port_name.as_deref(), Some("COM7"));

    // Corrupt tools_settings.json -> backed up to .corrupt.<ts>.bak and falls back to default
    let tools_path = storage.write_path(TOOLS_SETTINGS_FILE_NAME);
    fs::write(&tools_path, "{ not valid json !!!").unwrap();
    let corrupt_outcome = storage.load_tools_settings();
    assert!(corrupt_outcome.used_default);
    let bak = corrupt_outcome
        .corrupt_backup
        .expect("corrupt tools_settings.json must produce .corrupt.*.bak");
    assert!(bak.exists());
    assert!(bak.to_string_lossy().contains(".corrupt."));
    assert_eq!(corrupt_outcome.value, ToolsSettingsDto::default());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn config_storage_corrupt_known_hosts_never_auto_overwrites_disk() {
    let root = make_temp_dir("known_hosts_corrupt");
    let storage = ConfigStorage::new(StorageRoots::resolve_with_fallback(
        &root,
        &root.join("fallback"),
    ));

    let kh_path = storage.write_path(KNOWN_HOSTS_FILE_NAME);
    let original = "<<< CORRUPT KNOWN HOSTS >>>";
    fs::write(&kh_path, original).unwrap();

    let outcome = storage.load_known_hosts();
    assert!(outcome.used_default);
    assert!(outcome.value.is_empty());
    assert!(outcome.corrupt_backup.is_none());
    // Original file on disk must remain untouched (matching KnownHostsStore.cs)
    assert_eq!(fs::read_to_string(&kh_path).unwrap(), original);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn config_storage_fallback_inherits_seed_without_mutating_seed_dir() {
    let root = make_temp_dir("seed_inherit");
    let exe_dir = root.join("exe_ro");
    let seed_cfg = exe_dir.join("Config");
    let fallback_cfg = root.join("local_appdata").join("Config");
    let fallback_logs = root.join("local_appdata").join("Logs");
    fs::create_dir_all(&seed_cfg).unwrap();
    fs::create_dir_all(&fallback_cfg).unwrap();
    fs::create_dir_all(&fallback_logs).unwrap();

    // Place a v1.8.5 seed config in exe_dir/Config/
    let mut seed_ui = UiSettingsFile::default_v185();
    seed_ui.selected_port_name = Some("COM12".to_string());
    let seed_file = seed_cfg.join(UI_SETTINGS_FILE_NAME);
    fs::write(&seed_file, seed_ui.to_json_pretty().unwrap()).unwrap();

    // Construct fallback StorageRoots pointing writes to fallback_cfg while exe_dir holds read-only seed
    let storage = ConfigStorage::new(StorageRoots {
        exe_dir: exe_dir.clone(),
        config_dir: fallback_cfg.clone(),
        logs_dir: fallback_logs,
        fell_back_to_local_appdata: true,
    });

    // Read inherits seed from exe_dir/Config/ui_settings.json
    let loaded = storage.load_ui_settings();
    assert_eq!(loaded.read_path, seed_file);
    assert_eq!(loaded.value.selected_port_name.as_deref(), Some("COM12"));

    // Subsequent save writes to fallback_cfg without modifying seed_file
    let mut modified = loaded.value;
    modified.selected_port_name = Some("COM99".to_string());
    storage.save_ui_settings(&modified).unwrap();

    assert_eq!(
        UiSettingsFile::from_json_str(&fs::read_to_string(&seed_file).unwrap())
            .unwrap()
            .selected_port_name
            .as_deref(),
        Some("COM12")
    );
    let reloaded = storage.load_ui_settings();
    assert_eq!(reloaded.read_path, fallback_cfg.join(UI_SETTINGS_FILE_NAME));
    assert_eq!(reloaded.value.selected_port_name.as_deref(), Some("COM99"));

    let _ = fs::remove_dir_all(&root);
}
