//! OS platform abstraction layer for Serial Tool v1.9.0.

pub mod app_log;
pub mod crash_logger;
pub mod diagnostic_client;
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
