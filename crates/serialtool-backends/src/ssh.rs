//! Pure-Rust async SSH backend (`russh 0.52`) with:
//! - Password + automatic PAM `keyboard-interactive` fallback
//! - OpenSSH / PEM private key loading (explicit Chinese error for PuTTY `.ppk`)
//! - `KnownHostsStore` (`Config/known_hosts.json`) + generation-bound async `oneshot` TOFU challenge
//! - `xterm-256color` PTY, runtime `window_change`, and 20s KeepAlive

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::Sender;
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, load_secret_key};
use russh::{ChannelMsg, Disconnect};
use serialtool_core::config::{
    KnownHostEntry, KnownHostResult, KnownHostsTable, load_known_hosts_from_str,
    save_known_hosts_to_string,
};
use serialtool_platform::paths::write_text_atomic;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::cancel::ConnectCancelToken;
use crate::errors::{BackendErrorKind, BackendErrors};
use crate::runtime::shared_runtime;
use crate::{
    BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TerminalResizeExt, TimedChunk,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HOST_KEY_PROMPT_TIMEOUT: Duration = Duration::from_secs(60);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);
const WRITE_QUEUE_CAP: usize = 256;

/// SSH connection parameters (credentials are kept strictly in memory and never persisted).
#[derive(Debug, Clone)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub key_file_path: Option<PathBuf>,
    pub key_passphrase: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

impl SshConfig {
    #[must_use]
    pub fn with_password(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            password: Some(password.into()),
            key_file_path: None,
            key_passphrase: None,
            cols: 80,
            rows: 24,
        }
    }
}

/// User / caller decision for an untrusted or changed SSH host key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyDecision {
    AcceptOnce,
    TrustAndSave,
    Reject,
}

/// Generation-bound TOFU host-key verification challenge.
/// Dropping `responder` or responding after session close/switch cleanly rejects the handshake.
pub struct SshHostKeyChallenge {
    pub key: SessionKey,
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint_sha256: String,
    pub changed: bool,
    pub responder: oneshot::Sender<HostKeyDecision>,
}

/// Disk-backed TOFU known-hosts store (`Config/known_hosts.json`).
/// Corrupt files load as empty without auto-overwriting disk; only `trust` / `remove` writes atomically.
#[derive(Debug, Clone)]
pub struct KnownHostsStore {
    path: PathBuf,
    table: Arc<Mutex<KnownHostsTable>>,
}

impl KnownHostsStore {
    #[must_use]
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|s| {
                let clean = s.strip_prefix('\u{FEFF}').unwrap_or(&s);
                load_known_hosts_from_str(clean).ok()
            })
            .unwrap_or_default();
        Self {
            path,
            table: Arc::new(Mutex::new(KnownHostsTable::from_entries(entries))),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn entries(&self) -> Vec<KnownHostEntry> {
        self.table
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries()
            .to_vec()
    }

    #[must_use]
    pub fn verify(&self, host: &str, port: u16, fingerprint_sha256: &str) -> KnownHostResult {
        self.table
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .verify(host, i32::from(port), fingerprint_sha256)
    }

    pub fn trust(&self, host: &str, port: u16, algorithm: &str, fingerprint_sha256: &str) {
        let snapshot = {
            let mut guard = self.table.lock().unwrap_or_else(|e| e.into_inner());
            guard.trust(host, i32::from(port), algorithm, fingerprint_sha256);
            guard.entries().to_vec()
        };
        if let Ok(json) = save_known_hosts_to_string(&snapshot) {
            let _ = write_text_atomic(&self.path, &json);
        }
    }

    pub fn remove(&self, host: &str, port: u16) -> bool {
        let (removed, snapshot) = {
            let mut guard = self.table.lock().unwrap_or_else(|e| e.into_inner());
            let r = guard.remove(host, i32::from(port));
            (r, guard.entries().to_vec())
        };
        if removed && let Ok(json) = save_known_hosts_to_string(&snapshot) {
            let _ = write_text_atomic(&self.path, &json);
        }
        removed
    }
}

/// Callback invoked whenever a server host key is `New` or `Changed`.
pub type HostKeyChallengeHook = Arc<dyn Fn(SshHostKeyChallenge) + Send + Sync>;

struct SshClientHandler {
    key: SessionKey,
    host: String,
    port: u16,
    known_hosts: Option<KnownHostsStore>,
    challenge_hook: Option<HostKeyChallengeHook>,
    active_generation: Arc<AtomicU64>,
    host_key_rejected: Arc<AtomicBool>,
    cancel: ConnectCancelToken,
    prompt_timeout: Duration,
}

impl client::Handler for SshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        // Reject immediately if cancelled or superseded by a newer generation/close
        if self.cancel.is_cancelled()
            || self.active_generation.load(Ordering::Acquire) != self.key.generation
        {
            self.host_key_rejected.store(true, Ordering::SeqCst);
            return Ok(false);
        }

        let algorithm = server_public_key.algorithm().to_string();
        let fingerprint_sha256 = server_public_key.fingerprint(HashAlg::Sha256).to_string();

        let status = self.known_hosts.as_ref().map_or(KnownHostResult::New, |kh| {
            kh.verify(&self.host, self.port, &fingerprint_sha256)
        });

        if status == KnownHostResult::Trusted {
            return Ok(true);
        }

        let Some(ref hook) = self.challenge_hook else {
            self.host_key_rejected.store(true, Ordering::SeqCst);
            return Ok(false);
        };

        let (tx, rx) = oneshot::channel::<HostKeyDecision>();
        let challenge = SshHostKeyChallenge {
            key: self.key,
            host: self.host.clone(),
            port: self.port,
            algorithm: algorithm.clone(),
            fingerprint_sha256: fingerprint_sha256.clone(),
            changed: status == KnownHostResult::Changed,
            responder: tx,
        };
        hook(challenge);

        let decision = tokio::select! {
            biased;
            () = self.cancel.cancelled() => HostKeyDecision::Reject,
            res = timeout(self.prompt_timeout, rx) => match res {
                Ok(Ok(d)) => d,
                _ => HostKeyDecision::Reject,
            },
        };

        // Re-check cancellation & generation AFTER user answers so a stale dialog can never authorize
        if self.cancel.is_cancelled()
            || self.active_generation.load(Ordering::Acquire) != self.key.generation
        {
            self.host_key_rejected.store(true, Ordering::SeqCst);
            return Ok(false);
        }

        match decision {
            HostKeyDecision::AcceptOnce => Ok(true),
            HostKeyDecision::TrustAndSave => {
                if let Some(ref kh) = self.known_hosts {
                    kh.trust(&self.host, self.port, &algorithm, &fingerprint_sha256);
                }
                Ok(true)
            }
            HostKeyDecision::Reject => {
                self.host_key_rejected.store(true, Ordering::SeqCst);
                Ok(false)
            }
        }
    }
}

enum SshControl {
    Write { request_id: u64, data: Bytes },
    Resize { cols: u16, rows: u16 },
    Close,
}

struct ActiveSsh {
    key: SessionKey,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    ctrl_tx: mpsc::Sender<SshControl>,
    io_task: JoinHandle<()>,
}

/// Pure-Rust async SSH interactive shell backend implementing [`BusBackend`] + [`TerminalResizeExt`].
pub struct SshBackend {
    inner: Mutex<Option<ActiveSsh>>,
    events_tx: Sender<SessionEvent>,
    known_hosts: Option<KnownHostsStore>,
    challenge_hook: Mutex<Option<HostKeyChallengeHook>>,
    active_generation: Arc<AtomicU64>,
    epoch: Instant,
    next_req_id: AtomicU64,
    prompt_timeout: Duration,
}

impl SshBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>, known_hosts: Option<KnownHostsStore>) -> Self {
        Self {
            inner: Mutex::new(None),
            events_tx,
            known_hosts,
            challenge_hook: Mutex::new(None),
            active_generation: Arc::new(AtomicU64::new(0)),
            epoch: crate::capture_epoch(),
            next_req_id: AtomicU64::new(1),
            prompt_timeout: HOST_KEY_PROMPT_TIMEOUT,
        }
    }

    pub fn set_host_key_challenge_hook(&self, hook: HostKeyChallengeHook) {
        *self
            .challenge_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(hook);
    }

    /// Override host-key prompt timeout (useful for tests).
    pub fn set_prompt_timeout(&mut self, dur: Duration) {
        self.prompt_timeout = dur;
    }

    /// Validate and load an OpenSSH/PEM private key, rejecting PuTTY `.ppk` with explicit Chinese guidance.
    pub fn load_private_key(
        path: &Path,
        passphrase: Option<&str>,
    ) -> Result<russh::keys::PrivateKey, BackendError> {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ppk"))
        {
            return Err(BackendError::InvalidParameter(
                "不支持 PuTTY (.ppk) 私钥格式，请使用 PuTTYgen 转换为 OpenSSH / PEM 格式后重试"
                    .into(),
            ));
        }

        if let Ok(head) = fs::read_to_string(path)
            && head.trim_start().starts_with("PuTTY-User-Key-File")
        {
            return Err(BackendError::InvalidParameter(
                "检测到 PuTTY (.ppk) 私钥格式，本工具仅支持 OpenSSH / PEM 格式，请用 PuTTYgen 转换后重试".into(),
            ));
        }

        let pass = passphrase.filter(|p| !p.is_empty());
        load_secret_key(path, pass).map_err(|err| {
            BackendError::InvalidParameter(format!(
                "加载私钥失败（仅支持 OpenSSH/PEM 格式，PuTTY .ppk 需转换）：{err}"
            ))
        })
    }

    /// Connect, verify host key (TOFU), authenticate, open `xterm-256color` PTY shell, and spawn I/O tasks.
    pub fn open(&self, key: SessionKey, cfg: SshConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.open_cancellable(key, cfg, &cancel)
    }

    /// Cancellable SSH connect: aborts TCP handshake, TOFU challenge, authentication, and PTY setup immediately.
    pub fn open_cancellable(
        &self,
        key: SessionKey,
        cfg: SshConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        self.close();
        if cfg.host.trim().is_empty() {
            return Err(BackendError::InvalidParameter("SSH 主机地址不能为空".into()));
        }
        if cfg.port == 0 {
            return Err(BackendError::InvalidParameter("SSH 端口必须大于 0".into()));
        }
        if cfg.username.trim().is_empty() {
            return Err(BackendError::InvalidParameter("SSH 用户名不能为空".into()));
        }

        // Validate credentials upfront before opening socket
        let loaded_key = if let Some(ref kp) = cfg.key_file_path
            && !kp.as_os_str().is_empty()
        {
            Some(Self::load_private_key(kp, cfg.key_passphrase.as_deref())?)
        } else {
            None
        };
        let password = cfg.password.clone().filter(|p| !p.is_empty());
        if loaded_key.is_none() && password.is_none() {
            return Err(BackendError::InvalidParameter(
                "未配置认证方式：请填写密码或选择私钥文件".into(),
            ));
        }

        // Publish active generation BEFORE handshake so stale challenges are cleanly fenced
        self.active_generation
            .store(key.generation, Ordering::SeqCst);

        let hook = self
            .challenge_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let known_hosts = self.known_hosts.clone();
        let active_gen = Arc::clone(&self.active_generation);
        let host_key_rejected = Arc::new(AtomicBool::new(false));
        let prompt_timeout = self.prompt_timeout;

        let active = shared_runtime().block_on(connect_and_start_ssh(
            key,
            cfg,
            loaded_key,
            password,
            known_hosts,
            hook,
            active_gen,
            host_key_rejected,
            cancel.clone(),
            prompt_timeout,
            self.events_tx.clone(),
            self.epoch,
        ))?;

        if cancel.is_cancelled() {
            active.silent_close.store(true, Ordering::SeqCst);
            active.running.store(false, Ordering::SeqCst);
            let _ = active.ctrl_tx.try_send(SshControl::Close);
            active.io_task.abort();
            return Err(BackendError::Cancelled);
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(active);
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn connect_and_start_ssh(
    key: SessionKey,
    cfg: SshConfig,
    loaded_key: Option<russh::keys::PrivateKey>,
    password: Option<String>,
    known_hosts: Option<KnownHostsStore>,
    challenge_hook: Option<HostKeyChallengeHook>,
    active_generation: Arc<AtomicU64>,
    host_key_rejected: Arc<AtomicBool>,
    cancel: ConnectCancelToken,
    prompt_timeout: Duration,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
) -> Result<ActiveSsh, BackendError> {
    if cancel.is_cancelled() {
        return Err(BackendError::Cancelled);
    }
    let client_cfg = Arc::new(client::Config {
        inactivity_timeout: None,
        keepalive_interval: Some(KEEPALIVE_INTERVAL),
        keepalive_max: 3,
        ..Default::default()
    });

    let handler = SshClientHandler {
        key,
        host: cfg.host.clone(),
        port: cfg.port,
        known_hosts,
        challenge_hook,
        active_generation,
        host_key_rejected: Arc::clone(&host_key_rejected),
        cancel: cancel.clone(),
        prompt_timeout,
    };

    let addr = (cfg.host.trim(), cfg.port);
    let conn_res = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BackendError::Cancelled),
        res = timeout(CONNECT_TIMEOUT, client::connect(client_cfg, addr, handler)) => res,
    };
    let mut handle = match conn_res {
        Ok(Ok(h)) => h,
        Ok(Err(err)) => {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            if host_key_rejected.load(Ordering::Acquire) {
                return Err(BackendError::Io(
                    "已拒绝该服务器的主机指纹，连接未建立".into(),
                ));
            }
            return Err(BackendError::Io(BackendErrors::format(
                &BackendErrorKind::SshConnection(err.to_string()),
                "SSH 连接失败",
            )));
        }
        Err(_) => {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            return Err(BackendError::Io(BackendErrors::format(
                &BackendErrorKind::SshTimeout("SSH 连接超时".into()),
                "SSH 连接失败",
            )));
        }
    };

    // Authentication: publickey OR password with automatic PAM keyboard-interactive fallback
    let authed = if let Some(priv_key) = loaded_key {
        let best_rsa = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
                return Err(BackendError::Cancelled);
            }
            res = handle.best_supported_rsa_hash() => res.ok().flatten().flatten(),
        };
        let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(priv_key), best_rsa);
        let auth_res = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
                return Err(BackendError::Cancelled);
            }
            res = timeout(
                CONNECT_TIMEOUT,
                handle.authenticate_publickey(&cfg.username, key_with_alg),
            ) => res,
        };
        match auth_res {
            Ok(Ok(AuthResult::Success)) => true,
            Ok(Ok(_)) => false,
            Ok(Err(e)) => {
                return Err(BackendError::Io(format!("SSH 公钥认证错误：{e}")));
            }
            Err(_) => {
                return Err(BackendError::Io(BackendErrors::format(
                    &BackendErrorKind::SshTimeout("SSH 认证超时".into()),
                    "SSH 认证失败",
                )));
            }
        }
    } else if let Some(ref pwd) = password {
        let pwd_res = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
                return Err(BackendError::Cancelled);
            }
            res = timeout(
                CONNECT_TIMEOUT,
                handle.authenticate_password(&cfg.username, pwd),
            ) => res,
        };
        let mut ok = matches!(pwd_res, Ok(Ok(AuthResult::Success)));
        if !ok {
            // Automatic PAM keyboard-interactive fallback
            ok = authenticate_kbd_interactive(&mut handle, &cfg.username, pwd, &cancel).await?;
        }
        ok
    } else {
        false
    };

    if cancel.is_cancelled() {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        return Err(BackendError::Cancelled);
    }

    if !authed {
        let _ = handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
        return Err(BackendError::Io(BackendErrors::format(
            &BackendErrorKind::SshAuth("authentication failed".into()),
            "",
        )));
    }

    // Open interactive PTY shell (`xterm-256color`)
    let channel = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            return Err(BackendError::Cancelled);
        }
        res = handle.channel_open_session() => {
            res.map_err(|e| BackendError::Io(format!("打开 SSH 会话通道失败：{e}")))?
        }
    };

    let cols = u32::from(cfg.cols.max(10));
    let rows = u32::from(cfg.rows.max(2));
    tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            return Err(BackendError::Cancelled);
        }
        res = channel.request_pty(
            true,
            "xterm-256color",
            cols,
            rows,
            cols * 10,
            rows * 20,
            &[],
        ) => {
            res.map_err(|e| BackendError::Io(format!("请求 SSH PTY 失败：{e}")))?;
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            return Err(BackendError::Cancelled);
        }
        res = channel.request_shell(true) => {
            res.map_err(|e| BackendError::Io(format!("启动 SSH Shell 失败：{e}")))?;
        }
    };

    if cancel.is_cancelled() {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        return Err(BackendError::Cancelled);
    }

    let (mut read_half, write_half) = channel.split();
    let running = Arc::new(AtomicBool::new(true));
    let silent_close = Arc::new(AtomicBool::new(false));
    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<SshControl>(WRITE_QUEUE_CAP);

    let r_running = Arc::clone(&running);
    let r_silent = Arc::clone(&silent_close);
    let io_task = tokio::spawn(async move {
        let mut close_reason: Option<String> = None;
        loop {
            tokio::select! {
                msg = read_half.wait() => {
                    match msg {
                        Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                            if !data.is_empty() {
                                let chunk = TimedChunk {
                                    wall_time: SystemTime::now(),
                                    mono_us: epoch.elapsed().as_micros() as u64,
                                    data: Bytes::copy_from_slice(&data),
                                };
                                let _ = events_tx.try_send(SessionEvent {
                                    key,
                                    event: BackendEvent::Data(chunk),
                                });
                            }
                        }
                        Some(ChannelMsg::Eof | ChannelMsg::Close) | None => {
                            close_reason = Some("SSH 会话已关闭".into());
                            break;
                        }
                        _ => {}
                    }
                }
                ctrl = ctrl_rx.recv() => {
                    match ctrl {
                        Some(SshControl::Write { request_id, data }) => {
                            let ev = match write_half.data(data.as_ref()).await {
                                Ok(()) => BackendEvent::WriteCompleted {
                                    request_id,
                                    bytes: data.len(),
                                },
                                Err(err) => BackendEvent::WriteFailed {
                                    request_id,
                                    written: 0,
                                    reason: format!("SSH 写入失败：{err}"),
                                },
                            };
                            let _ = events_tx.send(SessionEvent { key, event: ev });
                        }
                        Some(SshControl::Resize { cols, rows }) => {
                            let c = u32::from(cols.max(10));
                            let r = u32::from(rows.max(2));
                            let _ = write_half.window_change(c, r, c * 10, r * 20).await;
                        }
                        Some(SshControl::Close) | None => {
                            break;
                        }
                    }
                }
            }
        }

        r_running.store(false, Ordering::SeqCst);
        let _ = write_half.close().await;
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        if let Some(reason) = close_reason
            && !r_silent.load(Ordering::Acquire)
        {
            let _ = events_tx.send(SessionEvent {
                key,
                event: BackendEvent::Disconnected { reason },
            });
        }
    });

    Ok(ActiveSsh {
        key,
        running,
        silent_close,
        ctrl_tx,
        io_task,
    })
}

async fn authenticate_kbd_interactive(
    handle: &mut client::Handle<SshClientHandler>,
    username: &str,
    password: &str,
    cancel: &ConnectCancelToken,
) -> Result<bool, BackendError> {
    let start_res = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BackendError::Cancelled),
        res = timeout(
            CONNECT_TIMEOUT,
            handle.authenticate_keyboard_interactive_start(username, None),
        ) => res,
    };
    let mut resp = match start_res {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => return Ok(false),
        Err(_) => {
            return Err(BackendError::Io(BackendErrors::format(
                &BackendErrorKind::SshTimeout("SSH keyboard-interactive 超时".into()),
                "SSH 认证失败",
            )));
        }
    };

    for _ in 0..8 {
        match resp {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let answers: Vec<String> = prompts.iter().map(|_| password.to_string()).collect();
                let step_res = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(BackendError::Cancelled),
                    res = timeout(
                        CONNECT_TIMEOUT,
                        handle.authenticate_keyboard_interactive_respond(answers),
                    ) => res,
                };
                resp = match step_res {
                    Ok(Ok(r)) => r,
                    Ok(Err(_)) => return Ok(false),
                    Err(_) => {
                        return Err(BackendError::Io(BackendErrors::format(
                            &BackendErrorKind::SshTimeout("SSH keyboard-interactive 超时".into()),
                            "SSH 认证失败",
                        )));
                    }
                };
            }
        }
    }
    Ok(false)
}

impl BusBackend for SshBackend {
    fn name(&self) -> &'static str {
        "SSH"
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
            .ctrl_tx
            .try_send(SshControl::Write {
                request_id: req_id,
                data,
            })
            .map_err(|_| BackendError::WriteQueueFull)?;
        Ok(req_id)
    }

    fn close(&self) {
        // Bump generation immediately so any in-flight host-key challenge is invalidated
        self.active_generation.fetch_add(1, Ordering::SeqCst);
        let old = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(active) = old {
            active.silent_close.store(true, Ordering::SeqCst);
            active.running.store(false, Ordering::SeqCst);
            let _ = active.ctrl_tx.try_send(SshControl::Close);
            active.io_task.abort();
        }
    }
}

impl TerminalResizeExt for SshBackend {
    fn resize(&self, cols: u16, rows: u16) {
        if let Ok(guard) = self.inner.lock()
            && let Some(active) = guard.as_ref()
            && active.running.load(Ordering::Acquire)
        {
            let _ = active.ctrl_tx.try_send(SshControl::Resize { cols, rows });
        }
    }
}

impl Drop for SshBackend {
    fn drop(&mut self) {
        self.close();
    }
}
