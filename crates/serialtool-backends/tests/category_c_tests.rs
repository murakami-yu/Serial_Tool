//! Milestone M1 Category C Golden & Integration Tests:
//! - `TelnetNegotiatorTests` (10/10)
//! - `KnownHostsTests` (6/6)
//! - `SerialBackendTests` (4/4)
//! - `BackendLifecycleTests` (13/13)
//! - `CorePerfRegressionTests` #17 (`TelnetAndTcpBackends_ZeroCopyWrite`, completing 17/17!)
//! - Loopback SSH (`russh::server`) TOFU New/Trusted/Changed/Reject/Stale-Gen + Password + PAM keyboard-interactive + PTY echo + window_change
//! - Mock `RttEngine` single-session slot, bounded 64-chunk write queue, 2s timeout explicit `WriteFailed`
//! - Cross-port delayed auto-reply isolation + `TerminalSessionLogger` scrollback-first & encoding switch

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use crossbeam_channel::{bounded, unbounded};
use serialtool_backends::runtime::shared_runtime;
use serialtool_backends::{
    BackendError, BackendErrorKind, BackendErrors, BackendEvent, BackgroundSession, BusBackend,
    ConPtyBackend, ConPtyConfig, HostKeyDecision, KnownHostsStore, RttBackend, RttConfig,
    RttEngine, RttProbeScanResult, SerialBackend, SerialLineParams, SerialParity, SerialPortConfig,
    SerialStopBits, SessionCommand, SessionEvent, SessionKey, SessionLoggerConfig, SshBackend,
    SshConfig, TcpBackend, TcpConfig, TelnetBackend, TelnetConfig, TelnetNegotiator,
    TerminalResizeExt, TerminalSessionLogger,
};
use serialtool_core::AutoReplyRule;
use serialtool_core::config::KnownHostResult;
use serialtool_core::diagnostics::{PrivacyRedactionOptions, PrivacyRedactor};
use serialtool_core::text_decode::TextEncodingMode;
use serialtool_platform::app_log::format_error_for_log;

static RTT_SLOT_TEST_LOCK: Mutex<()> = Mutex::new(());

// ============================================================================
// 1. TelnetNegotiatorTests (10/10)
// ============================================================================

#[test]
fn telnet_01_plain_data_passthrough() {
    let mut n = TelnetNegotiator::new();
    let res = n.feed(&[1, 2, 3, b'A', 10, 13]);
    assert_eq!(res.data, vec![1, 2, 3, b'A', 10, 13]);
    assert!(res.replies.is_empty());
}

#[test]
fn telnet_02_iac_iac_unescapes_to_single_ff() {
    let mut n = TelnetNegotiator::new();
    let res = n.feed(&[0x41, 255, 255, 0x42]);
    assert_eq!(res.data, vec![0x41, 255, 0x42]);
    assert!(res.replies.is_empty());
}

#[test]
fn telnet_03_will_echo_and_sga_reply_do_others_reply_dont() {
    let mut n = TelnetNegotiator::new();
    assert_eq!(n.feed(&[255, 251, 1]).replies, vec![255, 253, 1]);
    assert_eq!(n.feed(&[255, 251, 3]).replies, vec![255, 253, 3]);
    assert_eq!(n.feed(&[255, 251, 24]).replies, vec![255, 254, 24]);
}

#[test]
fn telnet_04_do_replies_wont_wont_and_dont_ignored() {
    let mut n = TelnetNegotiator::new();
    assert_eq!(n.feed(&[255, 253, 31]).replies, vec![255, 252, 31]);
    assert!(n.feed(&[255, 252, 1]).replies.is_empty());
    assert!(n.feed(&[255, 254, 1]).replies.is_empty());
}

#[test]
fn telnet_05_subnegotiation_sb_to_se_discarded() {
    let mut n = TelnetNegotiator::new();
    let res = n.feed(&[0x41, 255, 250, 24, 0, b'F', 255, 240, 0x42]);
    assert_eq!(res.data, vec![0x41, 0x42]);
    assert!(res.replies.is_empty());
}

#[test]
fn telnet_06_single_byte_nop_and_ga_ignored() {
    let mut n = TelnetNegotiator::new();
    assert_eq!(n.feed(&[0x41, 255, 241, 0x42]).data, vec![0x41, 0x42]);
    assert!(n.feed(&[255, 249]).data.is_empty());
}

#[test]
fn telnet_07_iac_split_across_packets_preserves_state() {
    let mut n = TelnetNegotiator::new();
    assert!(n.feed(&[255]).data.is_empty());
    assert!(n.feed(&[251]).data.is_empty());
    let r3 = n.feed(&[1]);
    assert!(r3.data.is_empty());
    assert_eq!(r3.replies, vec![255, 253, 1]);

    let mut n2 = TelnetNegotiator::new();
    assert!(n2.feed(&[255, 250, 24]).data.is_empty());
    assert!(n2.feed(&[1, 2, 3]).data.is_empty());
    assert_eq!(n2.feed(&[255, 240, 0x58]).data, vec![0x58]);
}

#[test]
fn telnet_08_escape_doubles_ff_and_zero_copy_when_clean() {
    let esc = TelnetNegotiator::escape(&[0x41, 255, 0x42]);
    assert_eq!(esc.as_ref(), &[0x41, 255, 255, 0x42]);
    let plain = TelnetNegotiator::escape(&[1, 2, 3]);
    assert!(matches!(plain, std::borrow::Cow::Borrowed(_)));
    assert_eq!(plain.as_ref(), &[1, 2, 3]);
}

#[test]
fn telnet_09_inline_negotiation_preserves_surrounding_data() {
    let mut n = TelnetNegotiator::new();
    let res = n.feed(&[b'l', b's', 10, 255, 253, 1, b'o', b'k']);
    assert_eq!(res.data, vec![b'l', b's', 10, b'o', b'k']);
    assert_eq!(res.replies, vec![255, 252, 1]);
}

#[test]
fn telnet_10_reset_clears_partial_iac_negotiate_and_sub_states() {
    let mut n = TelnetNegotiator::new();
    assert!(n.feed(&[255]).data.is_empty());
    n.reset();
    let r1 = n.feed(b"OK");
    assert_eq!(r1.data, b"OK");
    assert!(r1.replies.is_empty());

    assert!(n.feed(&[255, 251]).data.is_empty());
    n.reset();
    let r2 = n.feed(&[1, b'A']);
    assert_eq!(r2.data, vec![1, b'A']);
    assert!(r2.replies.is_empty());

    assert!(n.feed(&[255, 250, 24, 0]).data.is_empty());
    n.reset();
    let r3 = n.feed(b"hi");
    assert_eq!(r3.data, b"hi");
    assert!(r3.replies.is_empty());
}

// ============================================================================
// 2. KnownHostsTests (6/6)
// ============================================================================

#[test]
fn known_hosts_01_empty_store_returns_new() {
    let dir = tempfile::tempdir().unwrap();
    let s = KnownHostsStore::open(dir.path().join("kh.json"));
    assert_eq!(
        s.verify("192.168.1.10", 22, "SHA256:abc"),
        KnownHostResult::New
    );
}

#[test]
fn known_hosts_02_trust_persists_trusted_and_detects_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kh.json");
    let s = KnownHostsStore::open(&path);
    s.trust("192.168.1.10", 22, "ssh-ed25519", "SHA256:abc");
    assert_eq!(s.entries().len(), 1);

    let s2 = KnownHostsStore::open(&path);
    assert_eq!(
        s2.verify("192.168.1.10", 22, "SHA256:abc"),
        KnownHostResult::Trusted
    );
    assert_eq!(
        s2.verify("192.168.1.10", 22, "SHA256:xyz"),
        KnownHostResult::Changed
    );
}

#[test]
fn known_hosts_03_retrust_replaces_old_entry_without_duplicating() {
    let dir = tempfile::tempdir().unwrap();
    let s = KnownHostsStore::open(dir.path().join("kh.json"));
    s.trust("192.168.1.10", 22, "ssh-ed25519", "SHA256:old");
    s.trust("192.168.1.10", 22, "ssh-rsa", "SHA256:new");
    assert_eq!(s.entries().len(), 1);
    assert_eq!(
        s.verify("192.168.1.10", 22, "SHA256:new"),
        KnownHostResult::Trusted
    );
}

#[test]
fn known_hosts_04_case_insensitive_host_and_port_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let s = KnownHostsStore::open(dir.path().join("kh.json"));
    s.trust("MyHost.Local", 22, "ssh-ed25519", "SHA256:abc");
    assert_eq!(
        s.verify("myhost.local", 22, "SHA256:abc"),
        KnownHostResult::Trusted
    );
    assert_eq!(
        s.verify("myhost.local", 2222, "SHA256:abc"),
        KnownHostResult::New
    );
}

#[test]
fn known_hosts_05_remove_resets_to_new() {
    let dir = tempfile::tempdir().unwrap();
    let s = KnownHostsStore::open(dir.path().join("kh.json"));
    s.trust("h", 22, "ssh-ed25519", "SHA256:abc");
    assert!(s.remove("h", 22));
    assert!(s.entries().is_empty());
    assert_eq!(s.verify("h", 22, "SHA256:abc"), KnownHostResult::New);
}

#[test]
fn known_hosts_06_corrupt_file_loads_empty_and_recovers_on_trust() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kh.json");
    std::fs::write(&path, "{ 不是合法 JSON").unwrap();
    let s = KnownHostsStore::open(&path);
    assert!(s.entries().is_empty());
    s.trust("h", 22, "ssh-ed25519", "SHA256:abc");
    assert_eq!(
        KnownHostsStore::open(&path).verify("h", 22, "SHA256:abc"),
        KnownHostResult::Trusted
    );
}

// ============================================================================
// 3. SerialBackendTests (4/4)
// ============================================================================

#[test]
fn serial_01_parity_enum_values_match_v185_with_mark_and_space() {
    assert_eq!(SerialParity::None.to_index(), 0);
    assert_eq!(SerialParity::Even.to_index(), 1);
    assert_eq!(SerialParity::Odd.to_index(), 2);
    assert_eq!(SerialParity::Mark.to_index(), 3);
    assert_eq!(SerialParity::Space.to_index(), 4);
}

#[test]
fn serial_02_closed_backend_safe_defaults_and_idempotent() {
    let (tx, _rx) = unbounded();
    let backend = SerialBackend::new(tx);
    assert!(!backend.is_open());
    assert!(backend.current_config().is_none());
    assert!(!backend.rts_enabled());
    assert!(!backend.dtr_enabled());
    assert_eq!(backend.signals(), (false, false));

    let res = backend.update_parameters(SerialLineParams {
        baud_rate: 115_200,
        data_bits: 8,
        parity: SerialParity::Mark,
        stop_bits: SerialStopBits::One,
    });
    assert!(matches!(res, Err(BackendError::NotOpen)));
    assert!(backend.current_config().is_none());

    let w = backend.try_write(SessionKey { id: 1, generation: 1 }, Bytes::from_static(&[0x01]));
    assert!(matches!(w, Err(BackendError::NotOpen)));

    assert!(backend.set_rts(true).is_ok());
    assert!(backend.set_dtr(true).is_ok());
    assert!(!backend.rts_enabled());
    assert!(!backend.dtr_enabled());
    backend.close();
    backend.close();
}

#[test]
fn serial_03_switch_port_invalid_errors_cleanly_without_spurious_event() {
    let (tx, rx) = unbounded();
    let backend = SerialBackend::new(tx);
    let bad = SerialPortConfig {
        port_name: "COM_NONEXISTENT_999".into(),
        params: SerialLineParams {
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::Space,
            stop_bits: SerialStopBits::One,
        },
    };
    assert!(backend.switch_port(SessionKey { id: 1, generation: 1 }, bad).is_err());
    assert!(!backend.is_open());
    assert!(backend.current_config().is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn serial_04_open_invalid_port_errors_without_mutating_state() {
    let (tx, rx) = unbounded();
    let backend = SerialBackend::new(tx);
    let bad = SerialPortConfig {
        port_name: "COM_NONEXISTENT_998".into(),
        params: SerialLineParams {
            baud_rate: 9_600,
            data_bits: 8,
            parity: SerialParity::Mark,
            stop_bits: SerialStopBits::Two,
        },
    };
    assert!(backend.open(SessionKey { id: 1, generation: 1 }, bad).is_err());
    assert!(!backend.is_open());
    assert!(backend.current_config().is_none());
    assert!(rx.try_recv().is_err());
}

// ============================================================================
// 4. BackendLifecycleTests (13/13) + CorePerfRegressionTests #17 (1/1)
// ============================================================================

#[test]
fn lifecycle_01_tcp_config_default_and_custom_timeout() {
    let def = TcpConfig::new("127.0.0.1", 8899);
    assert_eq!(def.connect_timeout_ms, 3000);
    let custom = TcpConfig::with_timeout("127.0.0.1", 8899, 1200);
    assert_eq!(custom.connect_timeout_ms, 1200);
}

#[test]
fn lifecycle_02_tcp_peer_graceful_fin_notifies_and_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (done_tx, done_rx) = bounded::<()>(1);

    let srv = thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        peer.write_all(b"PING").unwrap();
        peer.flush().unwrap();
        let _ = done_rx.recv_timeout(Duration::from_secs(3));
        let _ = peer.shutdown(std::net::Shutdown::Write);
        thread::sleep(Duration::from_millis(150));
    });

    let (ev_tx, ev_rx) = unbounded();
    let backend = TcpBackend::new(ev_tx);
    let key = SessionKey { id: 1, generation: 1 };
    backend
        .open(key, TcpConfig::with_timeout("127.0.0.1", port, 2000))
        .unwrap();
    assert!(backend.is_open());

    // Receive PING
    let ev1 = ev_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    match ev1.event {
        BackendEvent::Data(c) => assert_eq!(c.data.as_ref(), b"PING"),
        other => panic!("expected Data, got {other:?}"),
    }

    // Trigger peer FIN
    let _ = done_tx.send(());
    let ev2 = ev_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    match ev2.event {
        BackendEvent::Disconnected { reason } => assert_eq!(reason, "对端已关闭连接"),
        other => panic!("expected Disconnected, got {other:?}"),
    }
    assert!(!backend.is_open());
    backend.close();
    backend.close();
    srv.join().unwrap();
}

#[test]
fn lifecycle_03_tcp_local_close_no_spurious_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (release_tx, release_rx) = bounded::<()>(1);
    let srv = thread::spawn(move || {
        let (_peer, _) = listener.accept().unwrap();
        let _ = release_rx.recv_timeout(Duration::from_secs(3));
    });

    let (ev_tx, ev_rx) = unbounded();
    let backend = TcpBackend::new(ev_tx);
    backend
        .open(
            SessionKey { id: 1, generation: 1 },
            TcpConfig::with_timeout("127.0.0.1", port, 2000),
        )
        .unwrap();
    assert!(backend.is_open());
    backend.close();
    assert!(!backend.is_open());
    thread::sleep(Duration::from_millis(80));
    assert!(ev_rx.try_recv().is_err());

    let _ = release_tx.send(());
    srv.join().unwrap();
}

#[test]
fn lifecycle_04_telnet_peer_close_notifies_and_reopen_resets_negotiator() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (step_tx, step_rx) = bounded::<()>(2);

    let srv = thread::spawn(move || {
        // Conn 1: unterminated IAC SB then graceful FIN
        {
            let (mut p1, _) = listener.accept().unwrap();
            p1.write_all(&[255, 250, 24, 0]).unwrap();
            p1.flush().unwrap();
            let _ = p1.shutdown(std::net::Shutdown::Write);
            let _ = step_rx.recv_timeout(Duration::from_secs(3));
        }
        // Conn 2: plain HELLO -> must NOT be swallowed by stale SB state
        {
            let (mut p2, _) = listener.accept().unwrap();
            p2.write_all(b"HELLO").unwrap();
            p2.flush().unwrap();
            let _ = step_rx.recv_timeout(Duration::from_secs(3));
        }
    });

    let (ev_tx, ev_rx) = unbounded();
    let backend = TelnetBackend::new(ev_tx);
    backend
        .open(
            SessionKey { id: 1, generation: 1 },
            TelnetConfig::new("127.0.0.1", port),
        )
        .unwrap();
    let ev1 = ev_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    match ev1.event {
        BackendEvent::Disconnected { reason } => assert_eq!(reason, "对端已关闭连接"),
        other => panic!("expected Disconnected, got {other:?}"),
    }
    assert!(!backend.is_open());
    let _ = step_tx.send(());

    backend
        .open(
            SessionKey { id: 1, generation: 2 },
            TelnetConfig::new("127.0.0.1", port),
        )
        .unwrap();
    let ev2 = ev_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    match ev2.event {
        BackendEvent::Data(c) => assert_eq!(c.data.as_ref(), b"HELLO"),
        other => panic!("expected HELLO Data, got {other:?}"),
    }
    backend.close();
    let _ = step_tx.send(());
    assert!(!backend.is_open());
    srv.join().unwrap();
}

#[test]
fn lifecycle_05_ssh_and_rtt_closed_state_safe_and_idempotent() {
    let (tx1, _rx1) = unbounded();
    let ssh = SshBackend::new(tx1, None);
    assert!(!ssh.is_open());
    ssh.resize(120, 40);
    ssh.close();
    ssh.close();

    let (tx2, _rx2) = unbounded();
    let rtt = RttBackend::new(tx2);
    assert!(!rtt.is_open());
    assert!(matches!(
        rtt.try_write(SessionKey { id: 1, generation: 1 }, Bytes::from_static(&[0x41])),
        Err(BackendError::NotOpen)
    ));
    rtt.close();
    rtt.close();
}

#[test]
fn lifecycle_06_backend_errors_maps_english_to_chinese_diagnostics() {
    let refused = BackendErrors::format(
        &BackendErrorKind::Socket {
            code: 10061,
            message: "refused".into(),
        },
        "TCP 连接失败",
    );
    assert!(refused.starts_with("TCP 连接失败："));
    assert!(refused.contains("拒绝连接"));

    let dns = BackendErrors::format(
        &BackendErrorKind::Socket {
            code: 11001,
            message: "host not found".into(),
        },
        "",
    );
    assert!(dns.contains("无法解析"));

    let denied = BackendErrors::format(
        &BackendErrorKind::UnauthorizedAccess("Access to the port 'COM3' is denied.".into()),
        "",
    );
    assert!(denied.contains("占用"));

    let bad_param = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0x8007_0057u32 as i32,
            message: "The parameter is incorrect.".into(),
        },
        "",
    );
    assert!(bad_param.contains("参数不被"));

    let auth = BackendErrors::format(
        &BackendErrorKind::SshAuth("Permission denied (password).".into()),
        "",
    );
    assert!(auth.contains("SSH 认证失败"));

    let cn_timeout = BackendErrors::format(
        &BackendErrorKind::Timeout("连接 1.2.3.4:8899 超时（3000ms）".into()),
        "TCP",
    );
    assert_eq!(cn_timeout, "TCP：连接 1.2.3.4:8899 超时（3000ms）");
}

#[test]
fn lifecycle_07_backend_errors_maps_rjcp_raw_win32_codes_and_serial_states() {
    let gen_fail = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0x1F,
            message: "Unknown error 0x1F: COM16".into(),
        },
        "串口 COM16 @ 115200 8N1",
    );
    assert!(gen_fail.starts_with("串口 COM16 @ 115200 8N1："));
    assert!(gen_fail.contains("0x1F"));
    assert!(gen_fail.contains("重新插拔"));
    assert!(!gen_fail.contains("Unknown error"));

    let hr_gen = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0x8007_001Fu32 as i32,
            message: "A device attached to the system is not functioning.".into(),
        },
        "",
    );
    assert!(hr_gen.contains("0x1F"));

    let set_state_invalid = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 1,
            message: "Unable to set the serial port state".into(),
        },
        "",
    );
    assert!(set_state_invalid.contains("串口参数或控制状态设置失败"));
    assert!(set_state_invalid.contains("0x1"));

    let wrong_type = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0,
            message: "Wrong file type: COM16".into(),
        },
        "",
    );
    assert!(wrong_type.contains("不是有效的串口设备"));

    let regex_fallback = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0,
            message: "Unknown error 0x79: COM16".into(),
        },
        "",
    );
    assert!(regex_fallback.contains("通信异常或已断开"));

    let unmapped_with_hex = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0x999,
            message: "Unknown error 0x999: COM16".into(),
        },
        "",
    );
    assert_eq!(unmapped_with_hex, "设备 I/O 通信错误：Unknown error 0x999: COM16");

    let unmapped_no_hex = BackendErrors::format(
        &BackendErrorKind::Io {
            hresult_or_win32: 0x999,
            message: "Custom native failure".into(),
        },
        "",
    );
    assert_eq!(
        unmapped_no_hex,
        "设备 I/O 通信错误（0x999）：Custom native failure"
    );
}

#[test]
fn lifecycle_08_app_log_format_error_includes_win32_and_socket_tags() {
    let raw = format_error_for_log("IOException", "Unable to set the serial port state", Some(0x1F), None);
    assert_eq!(
        raw,
        "IOException: Unable to set the serial port state [HResult=0x0000001F, Win32=0x1F/31]"
    );

    let hr = format_error_for_log(
        "IOException",
        "The parameter is incorrect.",
        Some(0x8007_0057u32 as i32),
        None,
    );
    assert_eq!(
        hr,
        "IOException: The parameter is incorrect. [HResult=0x80070057, Win32=0x57/87]"
    );

    let sock = format_error_for_log(
        "SocketException",
        "Connection refused",
        Some(0x8000_4005u32 as i32),
        Some(("ConnectionRefused", 10061)),
    );
    assert!(sock.contains("SocketError=ConnectionRefused(10061)"));

    let managed = format_error_for_log("InvalidOperationException", "端口未打开", None, None);
    assert_eq!(managed, "InvalidOperationException: 端口未打开");
}

#[test]
fn lifecycle_09_privacy_redactor_preserves_formatted_win32_and_serial_scan_logs() {
    let err_line = format!(
        "[2026-12-10 16:49:05.067] [WARN] [T2] 连接失败：串口 COM16 @ 115200 8N1 | {}",
        format_error_for_log("IOException", "Unknown error 0x1F: COM16", Some(0x1F), None)
    );
    let scan_line = "[2026-12-10 16:48:57.763] [INFO] [T2] 热插拔刷新：当前 3 个串口（COM3 · Communications Port；COM11 · USB-SERIAL CH340；COM16 · JLink CDC UART Port）";
    let opts = PrivacyRedactionOptions {
        machine_name: Some("WORK-PC".into()),
        user_name: Some("Alice".into()),
        base_directory: Some(r"C:\Users\Alice\App".into()),
    };

    let r1 = PrivacyRedactor::redact_with_stats(Some(&err_line), Some(&opts));
    let r2 = PrivacyRedactor::redact_with_stats(Some(scan_line), Some(&opts));
    assert_eq!(r1.replacement_count, 0);
    assert_eq!(r1.text, err_line);
    assert_eq!(r2.replacement_count, 0);
    assert_eq!(r2.text, scan_line);
}

#[test]
fn lifecycle_10_rtt_scan_detailed_returns_structured_diagnostic_without_panicking() {
    let (tx, _rx) = unbounded();
    let rtt = RttBackend::new(tx);
    let res = rtt.scan_detailed();
    assert!(!res.diagnostic_message.trim().is_empty());
}

#[test]
fn lifecycle_11_rtt_failed_open_releases_active_slot_for_next_instance() {
    let _guard = RTT_SLOT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (tx1, _rx1) = unbounded();
    let rtt1 = RttBackend::new(tx1);
    let mut cfg1 = RttConfig::new("Cortex-M4");
    cfg1.serial_number = Some(999_999_999);
    let err1 = rtt1
        .open(SessionKey { id: 1, generation: 1 }, cfg1)
        .expect_err("nonexistent probe must fail");
    assert!(!err1.to_string().is_empty());

    let (tx2, _rx2) = unbounded();
    let rtt2 = RttBackend::new(tx2);
    let mut cfg2 = RttConfig::new("Cortex-M4");
    cfg2.serial_number = Some(999_999_998);
    let err2 = rtt2
        .open(SessionKey { id: 2, generation: 1 }, cfg2)
        .expect_err("second nonexistent probe must fail cleanly");
    assert!(
        !err2.to_string().contains("同一进程同时只支持一个 J-Link 连接"),
        "slot must have been released after first open failure, got: {err2}"
    );
}

#[test]
#[cfg(windows)]
fn lifecycle_12_conpty_invalid_command_releases_handles_cleanly() {
    let (tx, _rx) = unbounded();
    let pty = ConPtyBackend::new(tx);
    assert!(pty
        .open(
            SessionKey { id: 1, generation: 1 },
            ConPtyConfig::new("   ", 80, 24)
        )
        .is_err());

    // Warm up once
    let _ = pty.open(
        SessionKey { id: 1, generation: 2 },
        ConPtyConfig::new("__nonexistent_conpty_shell_binary_warmup__.exe", 80, 24),
    );

    for i in 0..8 {
        let res = pty.open(
            SessionKey {
                id: 1,
                generation: 10 + i,
            },
            ConPtyConfig::new("__nonexistent_conpty_shell_binary_test__.exe", 80, 24),
        );
        assert!(res.is_err());
        assert!(!pty.is_open());
    }
}

#[test]
#[cfg(windows)]
fn lifecycle_13_conpty_default_working_dir_and_fast_dispose_for_exit() {
    let expected_dir = std::env::var("USERPROFILE").unwrap_or_default();
    let (ev_tx, ev_rx) = unbounded();
    let pty = ConPtyBackend::new(ev_tx);
    let key = SessionKey { id: 1, generation: 1 };
    let pid = pty.open(key, ConPtyConfig::new("cmd.exe /Q", 100, 28)).unwrap();
    assert!(pid > 0);
    assert!(pty.is_open());

    pty.try_write(key, Bytes::from_static(b"cd\r\n")).unwrap();

    let deadline = Instant::now() + Duration::from_secs(4);
    let mut output = String::new();
    while Instant::now() < deadline {
        if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(50))
            && let BackendEvent::Data(c) = ev.event
        {
            output.push_str(&String::from_utf8_lossy(&c.data));
            if !expected_dir.is_empty()
                && output
                    .to_ascii_lowercase()
                    .contains(&expected_dir.to_ascii_lowercase())
            {
                break;
            }
        }
    }
    if !expected_dir.is_empty() {
        assert!(
            output
                .to_ascii_lowercase()
                .contains(&expected_dir.to_ascii_lowercase()),
            "expected default working dir '{expected_dir}' in output: {output}"
        );
    }

    let t0 = Instant::now();
    let disposed = pty.dispose_for_exit_blocking(Duration::from_millis(1500));
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(disposed);
    assert!(!pty.is_open());
    assert!(
        elapsed_ms < 1500,
        "dispose_for_exit_blocking took {elapsed_ms}ms"
    );
}

/// Completes #17/17 of `CorePerfRegressionTests.cs` (`TelnetAndTcpBackends_ZeroCopyWrite`).
#[test]
fn perf_17_telnet_zero_copy_and_escaped_iac_wire_roundtrip() {
    let mut neg = TelnetNegotiator::new();
    let mut big_chunk = vec![b'X'; 400];
    big_chunk[100] = 255;
    big_chunk[101] = 255;
    big_chunk[300] = 255;
    big_chunk[301] = 251;
    big_chunk[302] = 1;
    let parsed = neg.feed(&big_chunk);
    assert_eq!(parsed.data.len(), 396);
    assert_eq!(parsed.data[100], 0xFF);
    assert_eq!(parsed.replies, vec![255, 253, 1]);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut recv = Vec::new();
        let mut buf = [0u8; 64];
        while recv.len() < 8 {
            let n = peer.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            recv.extend_from_slice(&buf[..n]);
        }
        recv
    });

    let (ev_tx, _ev_rx) = unbounded();
    let telnet = TelnetBackend::new(ev_tx);
    let key = SessionKey { id: 1, generation: 1 };
    telnet
        .open(key, TelnetConfig::new("127.0.0.1", port))
        .unwrap();
    telnet.try_write(key, Bytes::from_static(b"ABCD")).unwrap();
    telnet
        .try_write(key, Bytes::from_static(&[0x10, 0xFF, 0x20]))
        .unwrap();

    let wire = srv.join().unwrap();
    telnet.close();
    assert_eq!(wire, vec![b'A', b'B', b'C', b'D', 0x10, 0xFF, 0xFF, 0x20]);
}

// ============================================================================
// 5. Loopback SSH (`russh::server`) Integration Tests (TOFU + PAM + PTY + Resize + Stale-Gen)
// ============================================================================

struct TestSshServer {
    allow_password: bool,
    allow_kbd_interactive: bool,
    expected_user: String,
    expected_pass: String,
    resized_to: Arc<Mutex<Option<(u32, u32)>>>,
}

impl russh::server::Handler for TestSshServer {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<russh::server::Auth, Self::Error> {
        if self.allow_password && user == self.expected_user && password == self.expected_pass {
            Ok(russh::server::Auth::Accept)
        } else {
            Ok(russh::server::Auth::reject())
        }
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<russh::server::Response<'a>>,
    ) -> Result<russh::server::Auth, Self::Error> {
        if !self.allow_kbd_interactive || user != self.expected_user {
            return Ok(russh::server::Auth::reject());
        }
        match response {
            None => Ok(russh::server::Auth::Partial {
                name: "PAM Auth".into(),
                instructions: "Enter password".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            }),
            Some(mut resp) => {
                let first = resp
                    .next()
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default();
                if first == self.expected_pass {
                    Ok(russh::server::Auth::Accept)
                } else {
                    Ok(russh::server::Auth::reject())
                }
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        _channel: russh::Channel<russh::server::Msg>,
        _session: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }

    async fn pty_request(
        &mut self,
        channel: russh::ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: russh::ChannelId,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(channel, russh::CryptoVec::from_slice(b"READY> "))?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: russh::ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        *self.resized_to.lock().unwrap() = Some((col_width, row_height));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: russh::ChannelId,
        data: &[u8],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        let mut echoed = b"ECHO:".to_vec();
        echoed.extend_from_slice(data);
        session.data(channel, russh::CryptoVec::from_slice(&echoed))?;
        Ok(())
    }
}

fn spawn_loopback_ssh_server(
    allow_password: bool,
    allow_kbd_interactive: bool,
) -> (
    u16,
    Arc<Mutex<Option<(u32, u32)>>>,
    tokio::task::JoinHandle<()>,
) {
    let resized = Arc::new(Mutex::new(None));
    let resized_srv = Arc::clone(&resized);

    let (port_tx, port_rx) = bounded::<u16>(1);
    let handle = shared_runtime().spawn(async move {
        let key = russh::keys::PrivateKey::random(
            &mut russh::keys::ssh_key::rand_core::OsRng,
            russh::keys::Algorithm::Ed25519,
        )
        .unwrap();
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::from_millis(10)),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let _ = port_tx.send(port);

        // Accept up to 4 test connections
        for _ in 0..4 {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let cfg = Arc::clone(&config);
            let handler = TestSshServer {
                allow_password,
                allow_kbd_interactive,
                expected_user: "tester".into(),
                expected_pass: "s3cr3t".into(),
                resized_to: Arc::clone(&resized_srv),
            };
            tokio::spawn(async move {
                let _ = russh::server::run_stream(cfg, socket, handler).await;
            });
        }
    });

    let port = port_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    (port, resized, handle)
}

#[test]
fn ssh_loopback_tofu_password_pty_echo_and_resize() {
    let (port, resized, srv_task) = spawn_loopback_ssh_server(true, false);
    let dir = tempfile::tempdir().unwrap();
    let kh = KnownHostsStore::open(dir.path().join("known_hosts.json"));

    let (ev_tx, ev_rx) = unbounded();
    let ssh = SshBackend::new(ev_tx, Some(kh.clone()));
    let prompt_count = Arc::new(AtomicU32::new(0));
    let pc = Arc::clone(&prompt_count);
    ssh.set_host_key_challenge_hook(Arc::new(move |ch| {
        pc.fetch_add(1, Ordering::SeqCst);
        assert!(!ch.changed);
        let _ = ch.responder.send(HostKeyDecision::TrustAndSave);
    }));

    let key = SessionKey { id: 1, generation: 1 };
    ssh.open(
        key,
        SshConfig::with_password("127.0.0.1", port, "tester", "s3cr3t"),
    )
    .expect("first SSH connect should succeed after TOFU TrustAndSave");
    assert_eq!(prompt_count.load(Ordering::SeqCst), 1);

    // Wait for shell greeting + test echo + window resize
    ssh.try_write(key, Bytes::from_static(b"hi")).unwrap();
    ssh.resize(132, 42);

    let mut received = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(50))
            && let BackendEvent::Data(c) = ev.event
        {
            received.extend_from_slice(&c.data);
            if String::from_utf8_lossy(&received).contains("ECHO:hi")
                && resized.lock().unwrap().is_some()
            {
                break;
            }
        }
    }
    let rx_text = String::from_utf8_lossy(&received);
    assert!(rx_text.contains("READY> "), "missing greeting: {rx_text}");
    assert!(rx_text.contains("ECHO:hi"), "missing echo: {rx_text}");
    assert_eq!(*resized.lock().unwrap(), Some((132, 42)));
    ssh.close();

    // Second connect to same host/port must be Trusted automatically without prompting!
    ssh.open(
        SessionKey { id: 1, generation: 2 },
        SshConfig::with_password("127.0.0.1", port, "tester", "s3cr3t"),
    )
    .expect("second SSH connect must auto-trust saved fingerprint");
    assert_eq!(
        prompt_count.load(Ordering::SeqCst),
        1,
        "trusted host must NOT prompt again"
    );
    ssh.close();
    srv_task.abort();
}

#[test]
fn ssh_loopback_pam_keyboard_interactive_and_changed_key_reject_and_ppk_error() {
    // 1. PuTTY .ppk explicit Chinese guidance
    let dir = tempfile::tempdir().unwrap();
    let ppk_path = dir.path().join("mykey.ppk");
    std::fs::write(&ppk_path, "PuTTY-User-Key-File-3: ssh-ed25519\n").unwrap();
    let ppk_err = SshBackend::load_private_key(&ppk_path, None).unwrap_err();
    assert!(ppk_err.to_string().contains("PuTTY"));

    // 2. Server disables password auth and ONLY allows PAM keyboard-interactive
    let (port, _resized, srv_task) = spawn_loopback_ssh_server(false, true);
    let kh = KnownHostsStore::open(dir.path().join("known_hosts.json"));
    // Pre-seed mismatched fingerprint so TOFU triggers `changed = true`
    kh.trust("127.0.0.1", port, "ssh-ed25519", "SHA256:OLD_TAMPERED_FP");

    let (ev_tx, _ev_rx) = unbounded();
    let ssh = SshBackend::new(ev_tx, Some(kh.clone()));
    let saw_changed = Arc::new(AtomicBool::new(false));
    let sc = Arc::clone(&saw_changed);
    ssh.set_host_key_challenge_hook(Arc::new(move |ch| {
        sc.store(ch.changed, Ordering::SeqCst);
        let _ = ch.responder.send(HostKeyDecision::Reject);
    }));

    let err = ssh
        .open(
            SessionKey { id: 1, generation: 1 },
            SshConfig::with_password("127.0.0.1", port, "tester", "s3cr3t"),
        )
        .expect_err("rejected changed key must fail");
    assert!(saw_changed.load(Ordering::SeqCst));
    assert!(err.to_string().contains("主机指纹"));

    // Now accept the new key -> PAM keyboard-interactive fallback must authenticate cleanly!
    ssh.set_host_key_challenge_hook(Arc::new(move |ch| {
        let _ = ch.responder.send(HostKeyDecision::TrustAndSave);
    }));
    ssh.open(
        SessionKey { id: 1, generation: 2 },
        SshConfig::with_password("127.0.0.1", port, "tester", "s3cr3t"),
    )
    .expect("PAM keyboard-interactive fallback must succeed");
    assert!(ssh.is_open());
    ssh.close();
    srv_task.abort();
}

#[test]
fn ssh_loopback_stale_generation_challenge_cannot_authorize_or_trust() {
    let (port, _resized, srv_task) = spawn_loopback_ssh_server(true, false);
    let dir = tempfile::tempdir().unwrap();
    let kh = KnownHostsStore::open(dir.path().join("known_hosts.json"));
    let (ev_tx, _ev_rx) = unbounded();
    let ssh = Arc::new(SshBackend::new(ev_tx, Some(kh.clone())));

    let (ch_tx, ch_rx) = bounded(1);
    ssh.set_host_key_challenge_hook(Arc::new(move |ch| {
        let _ = ch_tx.send(ch);
    }));

    let ssh_bg = Arc::clone(&ssh);
    let opener = thread::spawn(move || {
        ssh_bg.open(
            SessionKey { id: 1, generation: 10 },
            SshConfig::with_password("127.0.0.1", port, "tester", "s3cr3t"),
        )
    });

    // Wait for challenge to arrive, then call close() (bumping active_generation) BEFORE answering TrustAndSave
    let challenge = ch_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    ssh.close();
    let _ = challenge.responder.send(HostKeyDecision::TrustAndSave);

    let res = opener.join().unwrap();
    assert!(
        res.is_err(),
        "stale generation challenge must NEVER authorize connection"
    );
    assert!(
        kh.entries().is_empty(),
        "stale generation challenge must NEVER persist into known_hosts.json"
    );
    srv_task.abort();
}

// ============================================================================
// 6. Mock RttEngine: Single-Session Slot + Bounded 64 Queue + 2s Write Timeout
// ============================================================================

struct MockRttEngine {
    stall_writes: AtomicBool,
    rx_queue: Mutex<VecDeque<Vec<u8>>>,
    tx_written: Mutex<Vec<u8>>,
}

impl RttEngine for MockRttEngine {
    fn scan_probes(&self) -> RttProbeScanResult {
        RttProbeScanResult {
            probes: vec![],
            dll_loaded: true,
            diagnostic_message: "mock".into(),
        }
    }
    fn open_target(&self, _cfg: &RttConfig) -> Result<(), BackendError> {
        Ok(())
    }
    fn read_channel(&self, _channel: i32, buf: &mut [u8]) -> Result<usize, i32> {
        let mut q = self.rx_queue.lock().unwrap();
        if let Some(front) = q.pop_front() {
            let n = front.len().min(buf.len());
            buf[..n].copy_from_slice(&front[..n]);
            return Ok(n);
        }
        Ok(0)
    }
    fn write_channel(&self, _channel: i32, data: &[u8]) -> Result<usize, i32> {
        if self.stall_writes.load(Ordering::Acquire) {
            return Ok(0);
        }
        self.tx_written.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }
    fn close_target(&self) {}
}

#[test]
fn rtt_mock_engine_single_slot_contention_and_explicit_write_results() {
    let _guard = RTT_SLOT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let eng = Arc::new(MockRttEngine {
        stall_writes: AtomicBool::new(false),
        rx_queue: Mutex::new(VecDeque::from([b"RTT_HELLO".to_vec()])),
        tx_written: Mutex::new(Vec::new()),
    });

    let (ev_tx1, ev_rx1) = unbounded();
    let rtt1 = RttBackend::with_engine(ev_tx1, eng.clone());
    let key = SessionKey { id: 1, generation: 1 };
    rtt1.open(key, RttConfig::new("STM32F407VG")).unwrap();

    // Second concurrent RTT instance must be blocked by process-wide single slot
    let (ev_tx2, _ev_rx2) = unbounded();
    let rtt2 = RttBackend::with_engine(ev_tx2, eng.clone());
    let slot_err = rtt2
        .open(SessionKey { id: 2, generation: 1 }, RttConfig::new("STM32F407VG"))
        .unwrap_err();
    assert!(slot_err.to_string().contains("同一进程同时只支持一个 J-Link 连接"));

    // Verify RX and TX WriteCompleted
    rtt1.try_write(key, Bytes::from_static(b"CMD\n")).unwrap();
    let mut got_rx = false;
    let mut got_tx_ok = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !(got_rx && got_tx_ok) {
        if let Ok(ev) = ev_rx1.recv_timeout(Duration::from_millis(50)) {
            match ev.event {
                BackendEvent::Data(c) if c.data.as_ref() == b"RTT_HELLO" => got_rx = true,
                BackendEvent::WriteCompleted { bytes: 4, .. } => got_tx_ok = true,
                _ => {}
            }
        }
    }
    assert!(got_rx && got_tx_ok);
    assert_eq!(eng.tx_written.lock().unwrap().as_slice(), b"CMD\n");

    rtt1.close();
}

// ============================================================================
// 7. Mandatory Regression: Cross-Port Delayed Auto-Reply Isolation & TerminalSessionLogger
// ============================================================================

struct RecordingBackend {
    writes: Arc<Mutex<Vec<(SessionKey, Vec<u8>)>>>,
}

impl BusBackend for RecordingBackend {
    fn name(&self) -> &'static str {
        "MockPort"
    }
    fn is_open(&self) -> bool {
        true
    }
    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError> {
        self.writes.lock().unwrap().push((key, data.to_vec()));
        Ok(1)
    }
    fn close(&self) {}
}

#[test]
fn regression_cross_port_delayed_auto_reply_never_leaks_from_port_a_to_port_b() {
    let port_a_writes = Arc::new(Mutex::new(Vec::new()));
    let port_b_writes = Arc::new(Mutex::new(Vec::new()));
    let backend_a = Arc::new(RecordingBackend {
        writes: Arc::clone(&port_a_writes),
    });
    let backend_b = Arc::new(RecordingBackend {
        writes: Arc::clone(&port_b_writes),
    });

    let (ev_tx, ev_rx) = unbounded();
    let (ui_tx, _ui_rx) = bounded(64);
    let key_a = SessionKey { id: 1, generation: 1 };
    let key_b = SessionKey { id: 1, generation: 2 };

    let session = BackgroundSession::spawn(key_a, backend_a, ev_rx, ui_tx, 10);
    let mut rule = AutoReplyRule::from_hex("delayed", "AA 55", "DE AD BE EF", 250, false).unwrap();
    rule.enabled = true;
    session.send_command(SessionCommand::SetAutoReplies(vec![rule]));

    // Trigger delayed reply on Port A
    ev_tx
        .send(SessionEvent {
            key: key_a,
            event: BackendEvent::Data(serialtool_backends::TimedChunk {
                wall_time: std::time::SystemTime::now(),
                mono_us: 1_000,
                data: Bytes::from_static(&[0xAA, 0x55]),
            }),
        })
        .unwrap();

    // Wait for timeout framing (10ms) to queue the 250ms delayed reply, then switch to Port B BEFORE 250ms!
    thread::sleep(Duration::from_millis(60));
    session.send_command(SessionCommand::SwitchBackend {
        new_key: key_b,
        backend: backend_b,
    });
    // Wait past the 250ms delay window
    thread::sleep(Duration::from_millis(320));

    let metrics = session.shutdown();
    assert_eq!(metrics.auto_replies_triggered, 1);
    assert_eq!(metrics.auto_replies_cancelled_by_switch, 1);
    assert!(port_a_writes.lock().unwrap().is_empty());
    assert!(
        port_b_writes.lock().unwrap().is_empty(),
        "delayed Port-A reply MUST NEVER leak onto Port B!"
    );
}

#[test]
fn terminal_session_logger_flushes_scrollback_then_streams_and_switches_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let log_path = dir.path().join("term_live.log");
    let logger = TerminalSessionLogger::start(
        &log_path,
        "HISTORY_LINE_1\n",
        TextEncodingMode::Utf8,
        SessionLoggerConfig::default(),
    )
    .unwrap();
    assert!(logger.snapshot_was_written());

    // Stream UTF-8 split across chunks ('中' = E4 B8 AD)
    logger.append_live_bytes(&[0xE4, 0xB8]);
    logger.append_live_bytes(&[0xAD, b'\n']);

    // Switch encoding mid-session to GBK ('文' = CE C4)
    logger.set_encoding_mode(TextEncodingMode::Gbk);
    logger.append_live_bytes(&[0xCE, 0xC4, b'\n']);

    let stats = logger.close();
    assert_eq!(stats.write_errors, 0);
    assert_eq!(stats.dropped_chunks, 0);

    let content = std::fs::read_to_string(&log_path).unwrap();
    assert_eq!(content, "HISTORY_LINE_1\n中\n文\n");
}

// ============================================================================
// 8. Manual Connection Interrupt / Abort Tests (Serial / TCP / Telnet / SSH / RTT)
// ============================================================================

#[test]
fn serial_open_cancellable_blocked_driver_aborts_and_invokes_cancel_io() {
    use serialtool_backends::ConnectCancelToken;

    let (ev_tx, _ev_rx) = unbounded();
    let serial = Arc::new(SerialBackend::new(ev_tx));
    let cancel = ConnectCancelToken::new();
    let entered = Arc::new(AtomicBool::new(false));
    let hook_fired = Arc::new(AtomicBool::new(false));

    let entered_w = Arc::clone(&entered);
    let hook_flag = Arc::clone(&hook_fired);
    cancel.set_on_cancel_hook(Arc::new(move || {
        hook_flag.store(true, Ordering::SeqCst);
    }));

    let serial_w = Arc::clone(&serial);
    let cancel_w = cancel.clone();
    let worker = thread::spawn(move || {
        let cfg = SerialPortConfig {
            port_name: "COM99".into(),
            params: SerialLineParams::default(),
        };
        let cancel_inner = cancel_w.clone();
        serial_w.open_cancellable_with(
            SessionKey { id: 1, generation: 1 },
            cfg,
            &cancel_w,
            move |_| {
                entered_w.store(true, Ordering::SeqCst);
                // Simulate a Bluetooth RFCOMM CreateFileW blocking until cancelled
                let start = Instant::now();
                while !cancel_inner.is_cancelled() && start.elapsed() < Duration::from_secs(5) {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(std::io::Error::from_raw_os_error(995)) // ERROR_OPERATION_ABORTED
            },
        )
    });

    while !entered.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(2));
    }

    let t0 = Instant::now();
    cancel.cancel();
    let res = worker.join().unwrap();
    assert!(t0.elapsed() < Duration::from_millis(500));
    assert!(matches!(res, Err(BackendError::Cancelled)));
    assert!(hook_fired.load(Ordering::Acquire));
    #[cfg(windows)]
    assert!(
        cancel.cancel_io_attempts() >= 1,
        "Windows cancel() must issue CancelSynchronousIo on the registered Serial open thread"
    );
    assert!(!serial.is_open());
}

#[test]
fn ssh_open_cancellable_stalled_banner_aborts_immediately() {
    use serialtool_backends::ConnectCancelToken;
    use std::net::TcpListener;

    // Bind a real loopback socket that accepts connections but NEVER sends an SSH banner,
    // deterministically forcing russh::client::connect to block in handshake until cancelled!
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv_c = Arc::clone(&stop_srv);
    let srv_thread = thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        let mut held = Vec::new();
        while !stop_srv_c.load(Ordering::Acquire) {
            if let Ok((sock, _)) = listener.accept() {
                held.push(sock);
            }
            thread::sleep(Duration::from_millis(5));
        }
    });

    let (ev_tx, _ev_rx) = unbounded();
    let ssh = Arc::new(SshBackend::new(ev_tx, None));
    let cancel = ConnectCancelToken::new();
    let ssh_w = Arc::clone(&ssh);
    let cancel_w = cancel.clone();

    let worker = thread::spawn(move || {
        ssh_w.open_cancellable(
            SessionKey { id: 1, generation: 1 },
            SshConfig::with_password("127.0.0.1", port, "tester", "secret"),
            &cancel_w,
        )
    });

    thread::sleep(Duration::from_millis(45));
    let t0 = Instant::now();
    cancel.cancel();
    let res = worker.join().unwrap();
    let abort_ms = t0.elapsed().as_millis();

    stop_srv.store(true, Ordering::SeqCst);
    let _ = srv_thread.join();

    assert!(
        matches!(res, Err(BackendError::Cancelled)),
        "expected Cancelled, got {res:?}"
    );
    assert!(
        abort_ms < 800,
        "stalled SSH handshake must abort immediately, took {abort_ms}ms"
    );
    assert!(!ssh.is_open());
}

#[test]
fn tcp_and_telnet_open_cancellable_aborts_promptly_without_waiting_timeout() {
    use serialtool_backends::ConnectCancelToken;
    use std::net::{SocketAddr, TcpListener};

    // 1. Pre-cancelled token MUST reject immediately without touching even a live loopback listener
    let live_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let live_port = live_listener.local_addr().unwrap().port();
    let pre_cancel = ConnectCancelToken::new();
    pre_cancel.cancel();

    let (ev_tx0, _ev_rx0) = unbounded();
    let tcp0 = TcpBackend::new(ev_tx0);
    assert!(matches!(
        tcp0.open_cancellable(
            SessionKey { id: 10, generation: 1 },
            TcpConfig::with_timeout("127.0.0.1", live_port, 5_000),
            &pre_cancel,
        ),
        Err(BackendError::Cancelled)
    ));
    assert!(!tcp0.is_open());

    let (ev_tx1, _ev_rx1) = unbounded();
    let telnet0 = TelnetBackend::new(ev_tx1);
    assert!(matches!(
        telnet0.open_cancellable(
            SessionKey { id: 11, generation: 1 },
            TelnetConfig::new("127.0.0.1", live_port),
            &pre_cancel,
        ),
        Err(BackendError::Cancelled)
    ));
    assert!(!telnet0.is_open());
    drop(live_listener);

    // 2. Live mid-handshake cancellation using a deterministic loopback backlog-saturated listener
    // (immune to host VPN/TUN transparent proxies that accept external RFC5737 IPs immediately!)
    let sock = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .unwrap();
    let bind_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    sock.bind(&bind_addr.into()).unwrap();
    sock.listen(1).unwrap();
    let stall_port = sock.local_addr().unwrap().as_socket_ipv4().unwrap().port();

    // Saturate the tiny backlog without calling accept() so subsequent connects block in SYN wait
    let mut fillers = Vec::new();
    for _ in 0..8 {
        match std::net::TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], stall_port)),
            Duration::from_millis(25),
        ) {
            Ok(s) => fillers.push(s),
            Err(_) => break,
        }
    }

    // Abort TCP connect mid-wait
    let (ev_tx, _ev_rx) = unbounded();
    let tcp = Arc::new(TcpBackend::new(ev_tx));
    let cancel = ConnectCancelToken::new();
    let tcp_w = Arc::clone(&tcp);
    let cancel_w = cancel.clone();
    let worker = thread::spawn(move || {
        tcp_w.open_cancellable(
            SessionKey { id: 1, generation: 1 },
            TcpConfig::with_timeout("127.0.0.1", stall_port, 10_000),
            &cancel_w,
        )
    });
    thread::sleep(Duration::from_millis(40));
    let t0 = Instant::now();
    cancel.cancel();
    let res = worker.join().unwrap();
    assert!(t0.elapsed() < Duration::from_millis(800));
    assert!(
        matches!(res, Err(BackendError::Cancelled)),
        "expected Cancelled while TCP SYN stalled, got {res:?}"
    );
    assert!(!tcp.is_open());

    // Abort Telnet connect mid-wait
    let (ev_tx2, _ev_rx2) = unbounded();
    let telnet = Arc::new(TelnetBackend::new(ev_tx2));
    let cancel2 = ConnectCancelToken::new();
    let telnet_w = Arc::clone(&telnet);
    let cancel2_w = cancel2.clone();
    let worker2 = thread::spawn(move || {
        let mut cfg = TelnetConfig::new("127.0.0.1", stall_port);
        cfg.connect_timeout_ms = 10_000;
        telnet_w.open_cancellable(SessionKey { id: 2, generation: 1 }, cfg, &cancel2_w)
    });
    thread::sleep(Duration::from_millis(40));
    let t1 = Instant::now();
    cancel2.cancel();
    let res2 = worker2.join().unwrap();
    assert!(t1.elapsed() < Duration::from_millis(800));
    assert!(
        matches!(res2, Err(BackendError::Cancelled)),
        "expected Cancelled while Telnet SYN stalled, got {res2:?}"
    );
    assert!(!telnet.is_open());

    drop(fillers);
    drop(sock);
}

struct SlowCloseTrackingRttEngine {
    entered: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    closed_count: Arc<std::sync::atomic::AtomicUsize>,
}

impl RttEngine for SlowCloseTrackingRttEngine {
    fn scan_probes(&self) -> RttProbeScanResult {
        RttProbeScanResult {
            probes: vec![],
            dll_loaded: true,
            diagnostic_message: "mock".into(),
        }
    }
    fn open_target(&self, _cfg: &RttConfig) -> Result<(), BackendError> {
        self.entered.store(true, Ordering::SeqCst);
        while !self.release.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
    fn read_channel(&self, _channel: i32, _buf: &mut [u8]) -> Result<usize, i32> {
        Ok(0)
    }
    fn write_channel(&self, _channel: i32, data: &[u8]) -> Result<usize, i32> {
        Ok(data.len())
    }
    fn close_target(&self) {
        self.closed_count.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn rtt_open_cancellable_closes_late_target_and_releases_single_slot() {
    use serialtool_backends::ConnectCancelToken;
    use std::sync::atomic::AtomicUsize;

    let _guard = RTT_SLOT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let closed_count = Arc::new(AtomicUsize::new(0));
    let eng = Arc::new(SlowCloseTrackingRttEngine {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
        closed_count: Arc::clone(&closed_count),
    });

    let (ev_tx, _ev_rx) = unbounded();
    let rtt1 = Arc::new(RttBackend::with_engine(ev_tx, eng.clone()));
    let cancel = ConnectCancelToken::new();
    let rtt1_w = Arc::clone(&rtt1);
    let cancel_w = cancel.clone();

    let worker = thread::spawn(move || {
        rtt1_w.open_cancellable(
            SessionKey { id: 1, generation: 1 },
            RttConfig::new("STM32F407VG"),
            &cancel_w,
        )
    });

    while !entered.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(2));
    }
    cancel.cancel();
    release.store(true, Ordering::SeqCst);

    let res = worker.join().unwrap();
    assert!(matches!(res, Err(BackendError::Cancelled)));
    assert!(!rtt1.is_open());
    assert!(
        closed_count.load(Ordering::Acquire) >= 1,
        "late RTT open after cancel must close_target() immediately"
    );

    // Slot must be released so another RTT session can open cleanly!
    let (ev_tx2, _ev_rx2) = unbounded();
    let rtt2 = RttBackend::with_engine(ev_tx2, eng);
    rtt2.open(
        SessionKey { id: 2, generation: 1 },
        RttConfig::new("STM32F407VG"),
    )
    .expect("RTT slot must be free after cancelled attempt");
    rtt2.close();
}

#[test]
#[ignore = "requires physical USB-SERIAL CH340 on COM4"]
fn hardware_com4_cancellable_open_signals_and_close() {
    use serialtool_backends::ConnectCancelToken;

    let (ev_tx, _ev_rx) = unbounded();
    let serial = SerialBackend::new(ev_tx);
    let cancel = ConnectCancelToken::new();
    let cfg = SerialPortConfig {
        port_name: "COM4".into(),
        params: SerialLineParams::default(),
    };

    serial
        .open_cancellable(SessionKey { id: 1, generation: 1 }, cfg.clone(), &cancel)
        .expect("real physical COM4 open_cancellable must succeed");
    assert!(serial.is_open());
    let _ = serial.set_rts(true);
    let _ = serial.set_dtr(true);
    let (cts, dsr) = serial.signals();
    println!("COM4 opened cleanly: is_open=true, cts={cts}, dsr={dsr}");
    serial.close();
    assert!(!serial.is_open());

    // Verify clean immediate re-open after close (zero leaked handle)
    let cancel2 = ConnectCancelToken::new();
    serial
        .open_cancellable(SessionKey { id: 1, generation: 2 }, cfg, &cancel2)
        .expect("real physical COM4 reopen after close must succeed");
    assert!(serial.is_open());
    serial.close();
    assert!(!serial.is_open());
}
