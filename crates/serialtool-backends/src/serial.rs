//! Serial port backend built on `serial2 0.2.41` with full Win32 DCB support for
//! Mark/Space parity, 1.5 stop bits (5 data bits), custom baud rates (50..=12,000,000),
//! read-back verification, full DCB rollback on driver rejection, and atomic `switch_port`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::{Receiver, Sender, bounded};
use serial2::SerialPort;

use crate::cancel::ConnectCancelToken;
use crate::{BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TimedChunk};

pub const MIN_CUSTOM_BAUD: u32 = 50;
pub const MAX_CUSTOM_BAUD: u32 = 12_000_000;

/// Serial parity matching `Config/ui_settings.json` `ParityIndex` (0..=4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum SerialParity {
    #[default]
    None = 0,
    Even = 1,
    Odd = 2,
    Mark = 3,
    Space = 4,
}

impl SerialParity {
    #[must_use]
    pub const fn from_index(idx: i64) -> Self {
        match idx {
            1 => Self::Even,
            2 => Self::Odd,
            3 => Self::Mark,
            4 => Self::Space,
            _ => Self::None,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> i64 {
        self as i64
    }

    /// Map to Win32 DCB `Parity` byte (`NOPARITY=0, ODDPARITY=1, EVENPARITY=2, MARKPARITY=3, SPACEPARITY=4`).
    #[must_use]
    pub const fn to_win32_dcb_byte(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Odd => 1,
            Self::Even => 2,
            Self::Mark => 3,
            Self::Space => 4,
        }
    }

    #[must_use]
    pub const fn from_win32_dcb_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::Odd),
            2 => Some(Self::Even),
            3 => Some(Self::Mark),
            4 => Some(Self::Space),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Even => "Even",
            Self::Odd => "Odd",
            Self::Mark => "Mark",
            Self::Space => "Space",
        }
    }
}

/// Serial stop bits matching `Config/ui_settings.json` `StopBitsIndex` (0..=2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum SerialStopBits {
    #[default]
    One = 0,
    OnePointFive = 1,
    Two = 2,
}

impl SerialStopBits {
    #[must_use]
    pub const fn from_index(idx: i64) -> Self {
        match idx {
            1 => Self::OnePointFive,
            2 => Self::Two,
            _ => Self::One,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> i64 {
        self as i64
    }

    /// Map to Win32 DCB `StopBits` byte (`ONESTOPBIT=0, ONE5STOPBITS=1, TWOSTOPBITS=2`).
    #[must_use]
    pub const fn to_win32_dcb_byte(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn from_win32_dcb_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::One),
            1 => Some(Self::OnePointFive),
            2 => Some(Self::Two),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::OnePointFive => "1.5",
            Self::Two => "2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerialLineParams {
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: SerialParity,
    pub stop_bits: SerialStopBits,
}

impl Default for SerialLineParams {
    fn default() -> Self {
        Self {
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: SerialStopBits::One,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialPortConfig {
    pub port_name: String,
    pub params: SerialLineParams,
}

/// Validate line parameters against Windows DCB rules BEFORE touching hardware.
pub fn validate_serial_line_params(p: SerialLineParams) -> Result<(), BackendError> {
    if !(MIN_CUSTOM_BAUD..=MAX_CUSTOM_BAUD).contains(&p.baud_rate) {
        return Err(BackendError::InvalidParameter(format!(
            "波特率 {} 超出允许范围（{}..={}）",
            p.baud_rate, MIN_CUSTOM_BAUD, MAX_CUSTOM_BAUD
        )));
    }
    if !(5..=8).contains(&p.data_bits) {
        return Err(BackendError::InvalidParameter(format!(
            "数据位 {} 非法（仅支持 5..=8）",
            p.data_bits
        )));
    }
    // Windows SetCommState rule: 5 data bits with 2 stop bits is invalid,
    // and 6/7/8 data bits with 1.5 stop bits is invalid.
    if p.stop_bits == SerialStopBits::OnePointFive && p.data_bits != 5 {
        return Err(BackendError::InvalidParameter(format!(
            "Windows 串口规范要求 1.5 停止位只能与 5 数据位搭配（当前数据位={}）",
            p.data_bits
        )));
    }
    if p.stop_bits == SerialStopBits::Two && p.data_bits == 5 {
        return Err(BackendError::InvalidParameter(
            "Windows 串口规范不允许 5 数据位搭配 2 停止位（请选 1 或 1.5）".into(),
        ));
    }
    Ok(())
}

/// Apply `SerialLineParams` to an open `SerialPort` with read-back verification and automatic DCB rollback.
#[cfg(windows)]
pub fn apply_params_with_readback_and_rollback(
    port: &SerialPort,
    params: SerialLineParams,
) -> Result<SerialLineParams, BackendError> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Devices::Communication::{
        DCB, DCB_PARITY, DCB_STOP_BITS, GetCommState, SetCommState,
    };
    use windows::Win32::Foundation::HANDLE;

    validate_serial_line_params(params)?;
    let handle = HANDLE(port.as_raw_handle() as *mut c_void);

    let mut old_dcb: DCB = unsafe { zeroed() };
    old_dcb.DCBlength = size_of::<DCB>() as u32;
    unsafe {
        GetCommState(handle, &raw mut old_dcb)
            .map_err(|e| BackendError::Io(format!("GetCommState 失败: {e}")))?;
    }

    let mut next_dcb = old_dcb;
    next_dcb.BaudRate = params.baud_rate;
    next_dcb.ByteSize = params.data_bits;
    next_dcb.Parity = DCB_PARITY(params.parity.to_win32_dcb_byte());
    next_dcb.StopBits = DCB_STOP_BITS(params.stop_bits.to_win32_dcb_byte());
    // Bit 1 of DCB._bitfield is fParity (enable parity checking when parity != None)
    if params.parity == SerialParity::None {
        next_dcb._bitfield &= !(1u32 << 1);
    } else {
        next_dcb._bitfield |= 1u32 << 1;
    }

    let set_res = unsafe { SetCommState(handle, &raw const next_dcb) };
    if let Err(err) = set_res {
        return rollback_dcb(handle, &old_dcb, format!("SetCommState 拒绝参数: {err}"));
    }

    // Mandatory read-back verification (Section 4.1)
    let mut actual_dcb: DCB = unsafe { zeroed() };
    actual_dcb.DCBlength = size_of::<DCB>() as u32;
    if let Err(err) = unsafe { GetCommState(handle, &raw mut actual_dcb) } {
        return rollback_dcb(handle, &old_dcb, format!("回读 DCB 失败: {err}"));
    }

    let actual_parity = SerialParity::from_win32_dcb_byte(actual_dcb.Parity.0);
    let actual_stop = SerialStopBits::from_win32_dcb_byte(actual_dcb.StopBits.0);
    if actual_dcb.BaudRate != params.baud_rate
        || actual_dcb.ByteSize != params.data_bits
        || actual_parity != Some(params.parity)
        || actual_stop != Some(params.stop_bits)
    {
        return rollback_dcb(
            handle,
            &old_dcb,
            format!(
                "驱动静默降级参数（请求 {} {}-{}-{}，读回 {} {}-{:?}-{:?}）",
                params.baud_rate,
                params.data_bits,
                params.parity.label(),
                params.stop_bits.label(),
                actual_dcb.BaudRate,
                actual_dcb.ByteSize,
                actual_parity,
                actual_stop,
            ),
        );
    }

    Ok(params)
}

#[cfg(windows)]
fn rollback_dcb(
    handle: windows::Win32::Foundation::HANDLE,
    old_dcb: &windows::Win32::Devices::Communication::DCB,
    reason: String,
) -> Result<SerialLineParams, BackendError> {
    use windows::Win32::Devices::Communication::SetCommState;
    match unsafe { SetCommState(handle, old_dcb) } {
        Ok(()) => Err(BackendError::DriverRejectedRolledBack(reason)),
        Err(rb_err) => Err(BackendError::DriverRejectedRollbackFailed(format!(
            "{reason}；回滚旧 DCB 亦失败: {rb_err}"
        ))),
    }
}

#[cfg(not(windows))]
pub fn apply_params_with_readback_and_rollback(
    port: &SerialPort,
    params: SerialLineParams,
) -> Result<SerialLineParams, BackendError> {
    validate_serial_line_params(params)?;
    let mut cfg = port
        .get_configuration()
        .map_err(|e| BackendError::Io(e.to_string()))?;
    cfg.set_baud_rate(params.baud_rate)
        .map_err(|e| BackendError::Io(e.to_string()))?;
    port.set_configuration(&cfg)
        .map_err(|e| BackendError::DriverRejectedRolledBack(e.to_string()))?;
    Ok(params)
}

struct WriteJob {
    request_id: u64,
    data: Bytes,
}

struct ActivePort {
    key: SessionKey,
    config: SerialPortConfig,
    port: Arc<SerialPort>,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    write_tx: Sender<WriteJob>,
    read_thread: Option<JoinHandle<()>>,
    write_thread: Option<JoinHandle<()>>,
}

/// Real Windows/cross-platform Serial backend with single write thread, read-back DCB verification,
/// and generation-safe atomic port switching.
pub struct SerialBackend {
    inner: Mutex<Option<ActivePort>>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
    next_req_id: AtomicU64,
    rts_state: AtomicBool,
    dtr_state: AtomicBool,
    last_cts: AtomicBool,
    last_dsr: AtomicBool,
}

impl SerialBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>) -> Self {
        Self {
            inner: Mutex::new(None),
            events_tx,
            epoch: crate::capture_epoch(),
            next_req_id: AtomicU64::new(1),
            rts_state: AtomicBool::new(false),
            dtr_state: AtomicBool::new(false),
            last_cts: AtomicBool::new(false),
            last_dsr: AtomicBool::new(false),
        }
    }

    pub fn open(&self, key: SessionKey, cfg: SerialPortConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.open_cancellable(key, cfg, &cancel)
    }

    /// Open a serial port with Win32 `CancelSynchronousIo` support so a blocked Bluetooth
    /// virtual COM port (`CreateFileW`) can be interrupted manually at any time.
    pub fn open_cancellable(
        &self,
        key: SessionKey,
        cfg: SerialPortConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        self.open_cancellable_with(key, cfg, cancel, default_open_serial_port)
    }

    /// Testable cancellable open allowing an injected port-open hook to simulate blocked drivers.
    pub fn open_cancellable_with<F>(
        &self,
        key: SessionKey,
        cfg: SerialPortConfig,
        cancel: &ConnectCancelToken,
        open_fn: F,
    ) -> Result<(), BackendError>
    where
        F: FnOnce(&SerialPortConfig) -> std::io::Result<SerialPort>,
    {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        self.close();
        let active = self.spawn_port_session_cancellable(key, cfg, false, cancel, open_fn)?;
        if cancel.is_cancelled() {
            active.silent_close.store(true, Ordering::SeqCst);
            teardown_active_port(active);
            return Err(BackendError::Cancelled);
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(active);
        Ok(())
    }

    /// Update parameters live without closing the handle, with read-back verification and rollback.
    pub fn update_parameters(&self, params: SerialLineParams) -> Result<(), BackendError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_mut() else {
            return Err(BackendError::NotOpen);
        };
        apply_params_with_readback_and_rollback(&active.port, params)?;
        active.config.params = params;
        Ok(())
    }

    /// Atomic port switch: opens & verifies new port first (inheriting RTS/DTR),
    /// swaps active session cleanly, then silently closes old port without firing `Disconnected`.
    pub fn switch_port(
        &self,
        new_key: SessionKey,
        cfg: SerialPortConfig,
    ) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.switch_port_cancellable(new_key, cfg, &cancel)
    }

    pub fn switch_port_cancellable(
        &self,
        new_key: SessionKey,
        cfg: SerialPortConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cur) = guard.as_mut()
                && cur.config.port_name.eq_ignore_ascii_case(&cfg.port_name)
            {
                apply_params_with_readback_and_rollback(&cur.port, cfg.params)?;
                cur.config.params = cfg.params;
                cur.key = new_key;
                return Ok(());
            }
        }

        let new_active = self.spawn_port_session_cancellable(
            new_key,
            cfg,
            true,
            cancel,
            default_open_serial_port,
        )?;
        if cancel.is_cancelled() {
            new_active.silent_close.store(true, Ordering::SeqCst);
            teardown_active_port(new_active);
            return Err(BackendError::Cancelled);
        }
        let old = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace(new_active)
        };
        if let Some(old_port) = old {
            old_port.silent_close.store(true, Ordering::SeqCst);
            teardown_active_port(old_port);
        }
        Ok(())
    }

    pub fn set_rts(&self, enabled: bool) -> Result<(), BackendError> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_ref() else {
            self.rts_state.store(false, Ordering::Relaxed);
            return Ok(());
        };
        match active.port.set_rts(enabled) {
            Ok(()) => {
                self.rts_state.store(enabled, Ordering::Relaxed);
                Ok(())
            }
            Err(_) => {
                // Silent convergence on cheap USB-UART adapters that refuse modem control lines
                Ok(())
            }
        }
    }

    pub fn set_dtr(&self, enabled: bool) -> Result<(), BackendError> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_ref() else {
            self.dtr_state.store(false, Ordering::Relaxed);
            return Ok(());
        };
        match active.port.set_dtr(enabled) {
            Ok(()) => {
                self.dtr_state.store(enabled, Ordering::Relaxed);
                Ok(())
            }
            Err(_) => {
                // Silent convergence on cheap USB-UART adapters that refuse modem control lines
                Ok(())
            }
        }
    }

    #[must_use]
    pub fn rts_enabled(&self) -> bool {
        self.is_open() && self.rts_state.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn dtr_enabled(&self) -> bool {
        self.is_open() && self.dtr_state.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn signals(&self) -> (bool, bool) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_ref() else {
            return (false, false);
        };
        if let Ok(cts) = active.port.read_cts() {
            self.last_cts.store(cts, Ordering::Relaxed);
        }
        if let Ok(dsr) = active.port.read_dsr() {
            self.last_dsr.store(dsr, Ordering::Relaxed);
        }
        (
            self.last_cts.load(Ordering::Relaxed),
            self.last_dsr.load(Ordering::Relaxed),
        )
    }

    #[must_use]
    pub fn current_config(&self) -> Option<SerialPortConfig> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| a.config.clone())
    }

    fn spawn_port_session_cancellable<F>(
        &self,
        key: SessionKey,
        cfg: SerialPortConfig,
        inherit_signals: bool,
        cancel: &ConnectCancelToken,
        open_fn: F,
    ) -> Result<ActivePort, BackendError>
    where
        F: FnOnce(&SerialPortConfig) -> std::io::Result<SerialPort>,
    {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        validate_serial_line_params(cfg.params)?;

        let mut port = {
            // Register OS thread handle ONLY around blocking open/DCB calls so CancelSynchronousIo
            // can abort a stalled Bluetooth RFCOMM CreateFileW / SetCommState immediately.
            let _thread_guard = cancel.register_current_thread()?;
            let port = match open_fn(&cfg) {
                Ok(p) => p,
                Err(e) => {
                    if cancel.is_cancelled() {
                        return Err(BackendError::Cancelled);
                    }
                    return Err(BackendError::Io(format!(
                        "打开 {} 失败：{}",
                        cfg.port_name,
                        crate::BackendErrors::serial_open(&e),
                    )));
                }
            };
            if cancel.is_cancelled() {
                drop(port);
                return Err(BackendError::Cancelled);
            }
            port
        };

        let _ = port.set_read_timeout(Duration::from_millis(50));
        let _ = port.set_write_timeout(Duration::from_millis(3000));
        {
            let _thread_guard = cancel.register_current_thread()?;
            apply_params_with_readback_and_rollback(&port, cfg.params).map_err(|err| {
                if cancel.is_cancelled() {
                    BackendError::Cancelled
                } else {
                    err
                }
            })?;
            if cancel.is_cancelled() {
                drop(port);
                return Err(BackendError::Cancelled);
            }
        }

        if inherit_signals {
            let _ = port.set_rts(self.rts_state.load(Ordering::Relaxed));
            let _ = port.set_dtr(self.dtr_state.load(Ordering::Relaxed));
        }

        if cancel.is_cancelled() {
            drop(port);
            return Err(BackendError::Cancelled);
        }

        let port = Arc::new(port);
        let running = Arc::new(AtomicBool::new(true));
        let silent_close = Arc::new(AtomicBool::new(false));
        let (write_tx, write_rx) = bounded::<WriteJob>(256);

        let write_thread = spawn_write_loop(
            key,
            Arc::clone(&port),
            Arc::clone(&running),
            write_rx,
            self.events_tx.clone(),
        );
        let read_thread = spawn_read_loop(
            key,
            Arc::clone(&port),
            Arc::clone(&running),
            Arc::clone(&silent_close),
            self.events_tx.clone(),
            self.epoch,
        );

        Ok(ActivePort {
            key,
            config: cfg,
            port,
            running,
            silent_close,
            write_tx,
            read_thread: Some(read_thread),
            write_thread: Some(write_thread),
        })
    }
}

impl BusBackend for SerialBackend {
    fn name(&self) -> &'static str {
        "Serial"
    }

    fn is_open(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|a| a.running.load(Ordering::Acquire))
    }

    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err(BackendError::NotOpen);
        };
        if active.key != key {
            return Err(BackendError::StaleGeneration {
                expected: key,
                actual: active.key,
            });
        }
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        active
            .write_tx
            .try_send(WriteJob {
                request_id: req_id,
                data,
            })
            .map_err(|_| BackendError::WriteQueueFull)?;
        Ok(req_id)
    }

    fn close(&self) {
        let old = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(active) = old {
            active.silent_close.store(true, Ordering::SeqCst);
            teardown_active_port(active);
        }
    }
}

impl Drop for SerialBackend {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn_write_loop(
    key: SessionKey,
    port: Arc<SerialPort>,
    running: Arc<AtomicBool>,
    rx: Receiver<WriteJob>,
    events_tx: Sender<SessionEvent>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("SerialWrite".into())
        .spawn(move || {
            while running.load(Ordering::Acquire) {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(job) => {
                        let mut written = 0usize;
                        let mut err_msg = None;
                        while written < job.data.len() && running.load(Ordering::Acquire) {
                            match port.write(&job.data[written..]) {
                                Ok(0) => {
                                    err_msg = Some("串口写入返回 0 字节".into());
                                    break;
                                }
                                Ok(n) => written += n,
                                Err(e) => {
                                    err_msg = Some(e.to_string());
                                    break;
                                }
                            }
                        }
                        let ev = match err_msg {
                            None if written == job.data.len() => BackendEvent::WriteCompleted {
                                request_id: job.request_id,
                                bytes: written,
                            },
                            other => BackendEvent::WriteFailed {
                                request_id: job.request_id,
                                written,
                                reason: other.unwrap_or_else(|| "写入中断".into()),
                            },
                        };
                        let _ = events_tx.send(SessionEvent { key, event: ev });
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .expect("spawn serial write thread")
}

fn spawn_read_loop(
    key: SessionKey,
    port: Arc<SerialPort>,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("SerialRead".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            while running.load(Ordering::Acquire) {
                match port.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        let chunk = TimedChunk {
                            wall_time: SystemTime::now(),
                            mono_us: epoch.elapsed().as_micros() as u64,
                            data: Bytes::copy_from_slice(&buf[..n]),
                        };
                        let _ = events_tx.try_send(SessionEvent {
                            key,
                            event: BackendEvent::Data(chunk),
                        });
                    }
                    Ok(_) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) => {}
                    Err(e) => {
                        running.store(false, Ordering::SeqCst);
                        if !silent_close.load(Ordering::Acquire) {
                            let _ = events_tx.send(SessionEvent {
                                key,
                                event: BackendEvent::Disconnected {
                                    reason: format!("串口连接断开: {e}"),
                                },
                            });
                        }
                        break;
                    }
                }
            }
        })
        .expect("spawn serial read thread")
}

fn default_open_serial_port(cfg: &SerialPortConfig) -> std::io::Result<SerialPort> {
    SerialPort::open(&cfg.port_name, |mut settings: serial2::Settings| {
        settings.set_raw();
        settings.set_baud_rate(cfg.params.baud_rate)?;
        Ok(settings)
    })
}

fn teardown_active_port(mut active: ActivePort) {
    active.running.store(false, Ordering::SeqCst);
    drop(active.write_tx);
    if let Some(wt) = active.write_thread.take() {
        let _ = wt.join();
    }
    if let Some(rt) = active.read_thread.take() {
        let _ = rt.join();
    }
    // `active.port` drops here, releasing the Win32 COM handle immediately.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_mapping_preserves_v185_indices_and_win32_dcb_values() {
        assert_eq!(SerialParity::from_index(0), SerialParity::None);
        assert_eq!(SerialParity::from_index(1), SerialParity::Even);
        assert_eq!(SerialParity::from_index(2), SerialParity::Odd);
        assert_eq!(SerialParity::from_index(3), SerialParity::Mark);
        assert_eq!(SerialParity::from_index(4), SerialParity::Space);

        // Win32 DCB swaps Odd(1) and Even(2) relative to v1.8.5 UI index!
        assert_eq!(SerialParity::None.to_win32_dcb_byte(), 0);
        assert_eq!(SerialParity::Odd.to_win32_dcb_byte(), 1);
        assert_eq!(SerialParity::Even.to_win32_dcb_byte(), 2);
        assert_eq!(SerialParity::Mark.to_win32_dcb_byte(), 3);
        assert_eq!(SerialParity::Space.to_win32_dcb_byte(), 4);
    }

    #[test]
    fn stop_bits_and_custom_baud_validation_enforces_windows_rules() {
        // Valid 5 data bits + 1.5 stop bits + Mark parity + custom baud
        let valid_5_15 = SerialLineParams {
            baud_rate: 74_880,
            data_bits: 5,
            parity: SerialParity::Mark,
            stop_bits: SerialStopBits::OnePointFive,
        };
        assert!(validate_serial_line_params(valid_5_15).is_ok());

        // Valid 8 data bits + Space parity + 3 Mbps
        let valid_3m = SerialLineParams {
            baud_rate: 3_000_000,
            data_bits: 8,
            parity: SerialParity::Space,
            stop_bits: SerialStopBits::One,
        };
        assert!(validate_serial_line_params(valid_3m).is_ok());

        // Invalid: 8 data bits + 1.5 stop bits
        let bad_8_15 = SerialLineParams {
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: SerialStopBits::OnePointFive,
        };
        assert!(matches!(
            validate_serial_line_params(bad_8_15),
            Err(BackendError::InvalidParameter(_))
        ));

        // Invalid: 5 data bits + 2 stop bits
        let bad_5_2 = SerialLineParams {
            baud_rate: 115_200,
            data_bits: 5,
            parity: SerialParity::None,
            stop_bits: SerialStopBits::Two,
        };
        assert!(matches!(
            validate_serial_line_params(bad_5_2),
            Err(BackendError::InvalidParameter(_))
        ));
    }
}
