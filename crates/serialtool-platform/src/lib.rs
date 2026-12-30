//! OS platform abstraction layer for Serial Tool v1.9.0.

pub mod app_log;
pub mod crash_logger;
pub mod diagnostic_client;
pub mod local_drafts;
pub mod paths;
pub mod process_metrics;
pub mod self_update;
pub mod update_service;

#[cfg(windows)]
pub mod windows;

/// Bus-independent serial/device enumeration descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumeratedPort {
    pub port_name: String,
    pub display_name: String,
    pub friendly_desc: Option<String>,
    pub usb_vid: Option<u16>,
    pub usb_pid: Option<u16>,
}

/// Enumerate available serial ports on this host with friendly descriptions and numeric COM order.
pub fn enumerate_serial_ports() -> Vec<EnumeratedPort> {
    #[cfg(windows)]
    {
        windows::serial_enum::enumerate_serial_ports()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Show OS-native Open File dialog.
pub fn pick_open_file(
    hwnd_owner: isize,
    title: &str,
    filters: &[(&str, &str)],
    initial_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        windows::dialogs::open_file_dialog(hwnd_owner, title, filters, initial_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_owner, title, filters, initial_dir);
        None
    }
}

/// Show OS-native Save File dialog.
pub fn pick_save_file(
    hwnd_owner: isize,
    title: &str,
    default_file_name: &str,
    default_ext: &str,
    filters: &[(&str, &str)],
    initial_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        windows::dialogs::save_file_dialog(
            hwnd_owner,
            title,
            default_file_name,
            default_ext,
            filters,
            initial_dir,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (
            hwnd_owner,
            title,
            default_file_name,
            default_ext,
            filters,
            initial_dir,
        );
        None
    }
}

/// Show OS-native Folder Picker dialog.
pub fn pick_folder(
    hwnd_owner: isize,
    title: &str,
    initial_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        windows::dialogs::pick_folder_dialog(hwnd_owner, title, initial_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_owner, title, initial_dir);
        None
    }
}

/// Open a directory in the host file explorer.
pub fn open_directory_in_explorer(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows::dialogs::open_directory_in_explorer(dir)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}
