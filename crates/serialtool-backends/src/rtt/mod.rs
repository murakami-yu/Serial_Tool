//! SEGGER J-Link RTT backend & extensible `RttEngine` trait (ready for future `probe-rs` impl).

pub mod backend;
pub mod jlink;

pub use backend::{RttBackend, RttConfig, RttProbeInfo, RttProbeScanResult};
pub use jlink::{JLinkEmuConnectInfo, JLinkNative};

use crate::BackendError;

/// Engine abstraction separating RTT session orchestration from the concrete probe driver
/// (`JLinkNative` today; optional `probe-rs` engine in future releases without touching UI/session code).
pub trait RttEngine: Send + Sync {
    fn scan_probes(&self) -> RttProbeScanResult;
    fn open_target(&self, cfg: &RttConfig) -> Result<(), BackendError>;
    fn read_channel(&self, channel: i32, buf: &mut [u8]) -> Result<usize, i32>;
    fn write_channel(&self, channel: i32, data: &[u8]) -> Result<usize, i32>;
    fn close_target(&self);
}
