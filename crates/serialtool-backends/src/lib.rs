//! Transport backends (Serial, TCP, Telnet, SSH, J-Link RTT, ConPTY)
//! and generation-isolated background session actor for Serial Tool v1.9.0.

pub mod cancel;
pub mod errors;
pub mod pty;
pub mod rtt;
pub mod runtime;
pub mod serial;
pub mod session;
pub mod ssh;
pub mod tcp;
pub mod telnet;

use std::time::SystemTime;

use bytes::Bytes;
use thiserror::Error;

pub use cancel::{ConnectCancelToken, DrainingPortRegistry, PortDrainGuard, ThreadCancelGuard};

pub use errors::{BackendErrorKind, BackendErrors, extract_win32_error_code};
pub use pty::{ConPtyBackend, ConPtyConfig};
pub use rtt::{
    JLinkEmuConnectInfo, JLinkNative, RttBackend, RttConfig, RttEngine, RttProbeInfo,
    RttProbeScanResult,
};
pub use serial::{
    SerialBackend, SerialLineParams, SerialParity, SerialPortConfig, SerialStopBits,
    validate_serial_line_params,
};
pub use session::{
    BackgroundSession, LoggerStats, SessionCommand, SessionFrameNotice, SessionLogger,
    SessionLoggerConfig, SessionMetrics, TerminalSessionLogger,
};
pub use ssh::{
    HostKeyChallengeHook, HostKeyDecision, KnownHostsStore, SshBackend, SshConfig,
    SshHostKeyChallenge,
};
pub use tcp::{
    DEFAULT_TCP_CONNECT_TIMEOUT_MS, DEFAULT_TCP_WRITE_TIMEOUT_MS, TcpBackend, TcpConfig,
};
pub use telnet::{TelnetBackend, TelnetConfig, TelnetFeedResult, TelnetNegotiator};

/// Monotonic connection identifier + switch generation (prevents stale port-A replies from leaking to port-B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub id: u64,
    pub generation: u64,
}

/// Incoming data chunk carrying both wall-clock time (for logs) and monotonic microseconds (for framing/waveforms).
#[derive(Debug, Clone)]
pub struct TimedChunk {
    pub wall_time: SystemTime,
    pub mono_us: u64,
    pub data: Bytes,
}

/// Event emitted by a backend tagged with its [`SessionKey`].
#[derive(Debug, Clone)]
pub struct SessionEvent {
    pub key: SessionKey,
    pub event: BackendEvent,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    Data(TimedChunk),
    WriteCompleted {
        request_id: u64,
        bytes: usize,
    },
    WriteFailed {
        request_id: u64,
        written: usize,
        reason: String,
    },
    Disconnected {
        reason: String,
    },
    Warning(String),
}

#[derive(Debug, Error, Clone)]
pub enum BackendError {
    #[error("参数无效：{0}")]
    InvalidParameter(String),
    #[error("已手动取消连接")]
    Cancelled,
    #[error("设备未连接")]
    NotOpen,
    #[error("连接代次已失效（预期 {expected:?}，当前 {actual:?}）")]
    StaleGeneration {
        expected: SessionKey,
        actual: SessionKey,
    },
    #[error("发送队列已满，数据未入队")]
    WriteQueueFull,
    #[error("驱动拒绝参数且已回滚旧配置：{0}")]
    DriverRejectedRolledBack(String),
    #[error("驱动拒绝参数且回滚失败，端口状态不确定：{0}")]
    DriverRejectedRollbackFailed(String),
    #[error("底层 I/O 错误：{0}")]
    Io(String),
}

/// Bus-agnostic transport backend trait (Section 2.4).
pub trait BusBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_open(&self) -> bool;
    /// Non-blocking write submission; returns request ID or immediate error when full/stale/closed.
    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError>;
    /// Idempotent close.
    fn close(&self);
}

/// Interactive terminal resize extension (SSH / ConPTY).
pub trait TerminalResizeExt {
    fn resize(&self, cols: u16, rows: u16);
}

/// All connections and the silent-frame timer must use the same time origin.
pub(crate) fn capture_epoch() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}
