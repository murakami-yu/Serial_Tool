//! SEGGER RTT backend implementing [`BusBackend`] with:
//! - Process-wide single-session `AtomicU64` slot (always released on `open()` error)
//! - Pre-`OpenEx` `enum_usb_serial_numbers()` non-hang guard
//! - `ResetAndRun` + `-2` 300ms retry
//! - Bounded 64-chunk / 2s-timeout async TX thread with explicit `WriteCompleted` / `WriteFailed`
//! - 4096B / 10ms RX loop

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::{Receiver, Sender, bounded};

use super::RttEngine;
use super::jlink::JLinkNative;
use crate::cancel::ConnectCancelToken;
use crate::{BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TimedChunk};

const READ_BUF_SIZE: usize = 4096;
const IDLE_POLL_MS: u64 = 10;
const WRITE_QUEUE_CAP: usize = 64;
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_RETRY_SLEEP: Duration = Duration::from_millis(10);

static NEXT_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_RTT_SLOT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RttConfig {
    pub device: String,
    pub speed_khz: i32,
    /// `0` = SWD, `1` = JTAG
    pub interface: i32,
    pub channel: i32,
    pub control_block_address: Option<u32>,
    pub serial_number: Option<u32>,
    pub reset_target: bool,
}

impl RttConfig {
    #[must_use]
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            device: device.into(),
            speed_khz: 4000,
            interface: 0,
            channel: 0,
            control_block_address: None,
            serial_number: None,
            reset_target: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RttProbeInfo {
    pub serial_number: u32,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RttProbeScanResult {
    pub probes: Vec<RttProbeInfo>,
    pub dll_loaded: bool,
    pub diagnostic_message: String,
}

/// Default SEGGER J-Link [`RttEngine`] implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct JLinkRttEngine;

impl RttEngine for JLinkRttEngine {
    fn scan_probes(&self) -> RttProbeScanResult {
        let jlink = match JLinkNative::ensure_loaded() {
            Ok(j) => j,
            Err(err) => {
                let diag = if err.trim().is_empty() {
                    "未找到可用的 64 位 SEGGER J-Link DLL（请安装 J-Link 软件或将 JLink_x64.dll 放入程序目录）".into()
                } else {
                    err
                };
                return RttProbeScanResult {
                    probes: Vec::new(),
                    dll_loaded: false,
                    diagnostic_message: diag,
                };
            }
        };

        let sns = {
            let _gate = jlink.gate.lock().unwrap_or_else(|e| e.into_inner());
            jlink.enum_usb_serial_numbers(16)
        };
        let probes: Vec<RttProbeInfo> = sns
            .into_iter()
            .map(|sn| RttProbeInfo {
                serial_number: sn,
                display_name: format!("J-Link S/N {sn}"),
            })
            .collect();
        let ver = jlink.version_string();
        let msg = match probes.len() {
            0 => format!("J-Link DLL {ver} 已就绪，但未检测到 USB 探针（请检查探针连接或驱动）"),
            1 => format!("已检测到 {}（J-Link DLL {ver}）", probes[0].display_name),
            n => format!("已检测到 {n} 个 J-Link 探针（J-Link DLL {ver}）"),
        };
        RttProbeScanResult {
            probes,
            dll_loaded: true,
            diagnostic_message: msg,
        }
    }

    fn open_target(&self, cfg: &RttConfig) -> Result<(), BackendError> {
        let jlink = JLinkNative::ensure_loaded().map_err(BackendError::Io)?;
        let _gate = jlink.gate.lock().unwrap_or_else(|e| e.into_inner());

        // CRITICAL pre-OpenEx check: NEVER call JLINKARM_OpenEx when no USB probe is attached
        // (avoids native GUI error dialog hang on worker threads).
        let online = jlink.enum_usb_serial_numbers(16);
        if online.is_empty() {
            return Err(BackendError::Io(
                "未检测到 USB 上的 J-Link 探针：请检查探针连接/驱动（可在 SEGGER J-Link Control Panel 中确认）".into(),
            ));
        }
        if let Some(want) = cfg.serial_number
            && !online.contains(&want)
        {
            let online_list: Vec<String> = online.iter().map(u32::to_string).collect();
            return Err(BackendError::Io(format!(
                "未找到 S/N {want} 的 J-Link 探针（当前在线：{}）",
                online_list.join("、")
            )));
        }

        let mut dll_opened = false;
        let setup_res: Result<(), BackendError> = (|| {
            jlink.open_probe(cfg.serial_number).map_err(BackendError::Io)?;
            dll_opened = true;

            if !jlink.tif_select(cfg.interface == 1) {
                return Err(BackendError::Io(format!(
                    "设置调试接口失败（{} 不受探针/目标支持）",
                    if cfg.interface == 1 { "JTAG" } else { "SWD" }
                )));
            }
            jlink.set_speed(cfg.speed_khz);

            let _ = jlink.device_supported(&cfg.device);
            let cmd = format!("Device = {}", cfg.device);
            let exec_ret = jlink.exec_command(&cmd);
            if exec_ret < 0 {
                return Err(BackendError::Io(format!(
                    "器件名 {} 设置失败（{}）",
                    cfg.device,
                    describe_jlink_error(exec_ret)
                )));
            }

            if !jlink.is_connected() {
                let conn_ret = jlink.connect();
                if conn_ret < 0 {
                    return Err(BackendError::Io(format!(
                        "J-Link 连接目标失败（{}）：请检查器件名/接口/接线/目标供电",
                        describe_jlink_error(conn_ret)
                    )));
                }
            }

            if cfg.reset_target
                && let Err(code) = jlink.reset_and_run(10)
            {
                return Err(BackendError::Io(format!(
                    "目标复位失败（{}）",
                    describe_jlink_error(code)
                )));
            }

            let mut rtt_ret = jlink.rtt_start(cfg.control_block_address);
            if rtt_ret == -2 && cfg.reset_target && cfg.control_block_address.is_none() {
                thread::sleep(Duration::from_millis(300));
                rtt_ret = jlink.rtt_start(cfg.control_block_address);
            }
            if rtt_ret < 0 {
                let _ = jlink.rtt_stop();
                let msg = if rtt_ret == -2 {
                    "RTT 控制块未找到：确认固件已初始化 SEGGER RTT 且控制块未被链接器裁剪（--gc-sections/LTO），或在连接时手动指定控制块地址".into()
                } else {
                    format!("启动 RTT 失败（{}）", describe_jlink_error(rtt_ret))
                };
                return Err(BackendError::Io(msg));
            }
            Ok(())
        })();

        if let Err(err) = setup_res {
            if dll_opened {
                jlink.close_dll();
            }
            return Err(err);
        }
        Ok(())
    }

    fn read_channel(&self, channel: i32, buf: &mut [u8]) -> Result<usize, i32> {
        let jlink = JLinkNative::ensure_loaded().map_err(|_| -258)?;
        let _gate = jlink.gate.lock().unwrap_or_else(|e| e.into_inner());
        let n = jlink.rtt_read(channel, buf);
        if n < 0 { Err(n) } else { Ok(n as usize) }
    }

    fn write_channel(&self, channel: i32, data: &[u8]) -> Result<usize, i32> {
        let jlink = JLinkNative::ensure_loaded().map_err(|_| -258)?;
        let _gate = jlink.gate.lock().unwrap_or_else(|e| e.into_inner());
        let n = jlink.rtt_write(channel, data);
        if n < 0 { Err(n) } else { Ok(n as usize) }
    }

    fn close_target(&self) {
        if let Ok(jlink) = JLinkNative::ensure_loaded() {
            let _gate = jlink.gate.lock().unwrap_or_else(|e| e.into_inner());
            let _ = jlink.rtt_stop();
            jlink.close_dll();
        }
    }
}

struct WriteJob {
    request_id: u64,
    data: Bytes,
}

struct ActiveRtt {
    key: SessionKey,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    write_tx: Sender<WriteJob>,
    read_thread: Option<JoinHandle<()>>,
    write_thread: Option<JoinHandle<()>>,
}

/// SEGGER J-Link RTT transport backend (single active session per process).
pub struct RttBackend {
    instance_id: u64,
    engine: Arc<dyn RttEngine>,
    inner: Mutex<Option<ActiveRtt>>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
    next_req_id: AtomicU64,
}

impl RttBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>) -> Self {
        Self::with_engine(events_tx, Arc::new(JLinkRttEngine))
    }

    #[must_use]
    pub fn with_engine(events_tx: Sender<SessionEvent>, engine: Arc<dyn RttEngine>) -> Self {
        Self {
            instance_id: NEXT_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            engine,
            inner: Mutex::new(None),
            events_tx,
            epoch: Instant::now(),
            next_req_id: AtomicU64::new(1),
        }
    }

    #[must_use]
    pub fn scan_detailed(&self) -> RttProbeScanResult {
        self.engine.scan_probes()
    }

    pub fn open(&self, key: SessionKey, cfg: RttConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.open_cancellable(key, cfg, &cancel)
    }

    pub fn open_cancellable(
        &self,
        key: SessionKey,
        cfg: RttConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        validate_rtt_config(&cfg)?;
        self.close();

        // Acquire process-wide single J-Link slot
        if ACTIVE_RTT_SLOT
            .compare_exchange(0, self.instance_id, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(BackendError::Io(
                "同一进程同时只支持一个 J-Link 连接：请先关闭现有 RTT 会话".into(),
            ));
        }

        let open_res = {
            match cancel.register_current_thread() {
                Ok(_guard) => self.engine.open_target(&cfg),
                Err(err) => Err(err),
            }
        };
        if let Err(err) = open_res {
            self.release_slot();
            return Err(if cancel.is_cancelled() {
                BackendError::Cancelled
            } else {
                err
            });
        }
        if cancel.is_cancelled() {
            self.engine.close_target();
            self.release_slot();
            return Err(BackendError::Cancelled);
        }

        let running = Arc::new(AtomicBool::new(true));
        let silent_close = Arc::new(AtomicBool::new(false));
        let (write_tx, write_rx) = bounded::<WriteJob>(WRITE_QUEUE_CAP);

        let write_thread = spawn_rtt_write_loop(
            key,
            cfg.channel,
            Arc::clone(&self.engine),
            Arc::clone(&running),
            write_rx,
            self.events_tx.clone(),
        );
        let read_thread = spawn_rtt_read_loop(
            key,
            cfg.channel,
            self.instance_id,
            Arc::clone(&self.engine),
            Arc::clone(&running),
            Arc::clone(&silent_close),
            self.events_tx.clone(),
            self.epoch,
        );

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveRtt {
            key,
            running,
            silent_close,
            write_tx,
            read_thread: Some(read_thread),
            write_thread: Some(write_thread),
        });
        Ok(())
    }

    fn release_slot(&self) {
        let _ = ACTIVE_RTT_SLOT.compare_exchange(
            self.instance_id,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }
}

impl BusBackend for RttBackend {
    fn name(&self) -> &'static str {
        "RTT"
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
        if !active.running.load(Ordering::Acquire) {
            return Err(BackendError::NotOpen);
        }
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
        if let Some(mut active) = old {
            active.silent_close.store(true, Ordering::SeqCst);
            active.running.store(false, Ordering::SeqCst);
            drop(active.write_tx);
            if let Some(wt) = active.write_thread.take()
                && wt.thread().id() != thread::current().id()
            {
                let _ = wt.join();
            }
            if let Some(rt) = active.read_thread.take()
                && rt.thread().id() != thread::current().id()
            {
                let _ = rt.join();
            }
            self.engine.close_target();
            self.release_slot();
        }
    }
}

impl Drop for RttBackend {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn_rtt_write_loop(
    key: SessionKey,
    channel: i32,
    engine: Arc<dyn RttEngine>,
    running: Arc<AtomicBool>,
    rx: Receiver<WriteJob>,
    events_tx: Sender<SessionEvent>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("RttWrite".into())
        .spawn(move || {
            while running.load(Ordering::Acquire) {
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(job) => {
                        let deadline = Instant::now() + WRITE_TIMEOUT;
                        let mut sent = 0usize;
                        let mut fail_reason: Option<String> = None;

                        while sent < job.data.len() && running.load(Ordering::Acquire) {
                            match engine.write_channel(channel, &job.data[sent..]) {
                                Ok(0) => {
                                    if Instant::now() >= deadline {
                                        fail_reason = Some(
                                            "RTT 写入超时：目标机持续未读取下行缓冲（2s），已丢弃本次待发数据"
                                                .into(),
                                        );
                                        break;
                                    }
                                    thread::sleep(WRITE_RETRY_SLEEP);
                                }
                                Ok(n) => sent += n,
                                Err(code) => {
                                    fail_reason = Some(format!(
                                        "RTT 写入失败（{}）",
                                        describe_jlink_error(code)
                                    ));
                                    break;
                                }
                            }
                        }

                        let ev = match fail_reason {
                            None if sent == job.data.len() => BackendEvent::WriteCompleted {
                                request_id: job.request_id,
                                bytes: sent,
                            },
                            other => BackendEvent::WriteFailed {
                                request_id: job.request_id,
                                written: sent,
                                reason: other.unwrap_or_else(|| "RTT 写入中断".into()),
                            },
                        };
                        let _ = events_tx.send(SessionEvent { key, event: ev });
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .expect("spawn RTT write thread")
}

#[allow(clippy::too_many_arguments)]
fn spawn_rtt_read_loop(
    key: SessionKey,
    channel: i32,
    instance_id: u64,
    engine: Arc<dyn RttEngine>,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("RttRead".into())
        .spawn(move || {
            let mut buf = [0u8; READ_BUF_SIZE];
            while running.load(Ordering::Acquire) {
                match engine.read_channel(channel, &mut buf) {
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
                    Ok(_) => thread::sleep(Duration::from_millis(IDLE_POLL_MS)),
                    Err(code) => {
                        let should_notify = running.swap(false, Ordering::SeqCst)
                            && !silent_close.load(Ordering::Acquire);
                        engine.close_target();
                        let _ = ACTIVE_RTT_SLOT.compare_exchange(
                            instance_id,
                            0,
                            Ordering::SeqCst,
                            Ordering::SeqCst,
                        );
                        if should_notify {
                            let _ = events_tx.send(SessionEvent {
                                key,
                                event: BackendEvent::Disconnected {
                                    reason: format!(
                                        "J-Link 连接中断（{}）",
                                        describe_jlink_error(code)
                                    ),
                                },
                            });
                        }
                        break;
                    }
                }
            }
        })
        .expect("spawn RTT read thread")
}

pub fn validate_rtt_config(cfg: &RttConfig) -> Result<(), BackendError> {
    if cfg.device.trim().is_empty() || !cfg.device.is_ascii() {
        return Err(BackendError::InvalidParameter(
            "器件名不能为空且须为 ASCII（如 STM32F407VG）".into(),
        ));
    }
    if !(1000..=50_000).contains(&cfg.speed_khz) {
        return Err(BackendError::InvalidParameter(
            "接口速度须在 1000–50000 kHz 之间".into(),
        ));
    }
    if !matches!(cfg.interface, 0 | 1) {
        return Err(BackendError::InvalidParameter(
            "接口须为 SWD(0) 或 JTAG(1)".into(),
        ));
    }
    if !(0..=3).contains(&cfg.channel) {
        return Err(BackendError::InvalidParameter(
            "RTT 通道须在 0–3 之间".into(),
        ));
    }
    Ok(())
}

#[must_use]
pub fn describe_jlink_error(code: i32) -> String {
    match code {
        -2 => "RTT 控制块未找到（-2）".into(),
        -256 => "探针无连接（-256）".into(),
        -258 => "DLL 未打开（-258）".into(),
        -259 => "目标 VCC 检测失败（-259）".into(),
        -261 => "找不到 CPU：器件名/接口/接线/供电错误（-261）".into(),
        -1 => "通用错误（-1）".into(),
        _ => format!("J-Link 错误码 {code}"),
    }
}
