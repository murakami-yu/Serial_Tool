//! Headless Spike verification CLI:
//! - `scan`: SetupAPI + SERIALCOMM enumeration with latency & VID/PID
//! - `conpty-stress`: real Win32 ConPTY open/echo/exit/teardown stress test
//! - `stream-bench`: 1 MiB/s continuous background session stream + logger integrity benchmark
//! - `loopback-rehearsal`: isolated HTTP loopback update + pre-first-frame recovery + Rust helper rollback

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use clap::{Parser, Subcommand};
use crossbeam_channel::bounded;
use serialtool_backends::{
    BackendError, BackendEvent, BackgroundSession, BusBackend, SerialBackend, SerialLineParams,
    SerialParity, SerialPortConfig, SerialStopBits, SessionCommand, SessionEvent, SessionKey,
    SessionLogger, SessionLoggerConfig, TimedChunk,
};
use serialtool_core::{
    MirrorManifest, MirrorPackage, TxLineEnding, build_tx_payload, format_hex, sha256_hex_bytes,
};
use serialtool_platform::enumerate_serial_ports;
use serialtool_platform::process_metrics::current_process_memory;
use serialtool_platform::self_update::{HelperOutcome, UpgradeStage, UpgradeTransaction};

#[derive(Parser)]
#[command(name = "serialtool-cli", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Enumerate serial ports via SetupAPI + SERIALCOMM and report latency.
    Scan,
    /// Test real plugged-in serial port (open, baud/parity/stop-bits, rollback, RTS/DTR, TX/RX).
    SerialHwTest {
        #[arg(long, default_value = "COM4")]
        port: String,
    },
    /// Run N real Win32 ConPTY spawn -> echo -> exit -> teardown cycles.
    ConptyStress {
        #[arg(long, default_value_t = 10)]
        iterations: usize,
    },
    /// Run continuous 1 MiB/s background stream + timeout framing + SessionLogger benchmark.
    StreamBench {
        #[arg(long, default_value_t = 60)]
        seconds: u64,
        #[arg(long, default_value_t = 1_048_576)]
        bytes_per_sec: u64,
    },
    /// Run isolated loopback upgrade, pre-first-frame failure recovery, and Rust helper rollback rehearsals.
    LoopbackRehearsal {
        /// Path to the built Rust Spike executable (`SerialTool.exe`).
        #[arg(long)]
        spike_exe: PathBuf,
        /// Optional path to WPF v1.8.5 executable for side-by-side copy verification.
        #[arg(long)]
        wpf_exe: Option<PathBuf>,
        /// Isolated rehearsal directory (e.g. `dist/rehearsal/spike-run-1`).
        #[arg(long)]
        work_dir: PathBuf,
    },
    /// Run standalone M0 core throughput benchmarks (FrameParser, TextDecode, Hex, RxTextSearch).
    CoreBench {
        #[arg(long, default_value_t = 3)]
        repeats: usize,
    },
    /// Run M1 headless serial benchmark (real COM hardware check + background session throughput).
    SerialBench {
        #[arg(long, default_value = "COM4")]
        port: String,
        #[arg(long, default_value_t = 2)]
        stream_seconds: u64,
    },
    /// Run M1 headless SSH connectivity & TOFU known_hosts verification.
    SshCheck {
        #[arg(long)]
        host: String,
        #[arg(long, default_value_t = 22)]
        port: u16,
        #[arg(long, default_value = "root")]
        user: String,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
        #[arg(long)]
        known_hosts: Option<PathBuf>,
        #[arg(long, default_value_t = false)]
        trust_new: bool,
    },
    /// Run M1 headless J-Link RTT probe scan & pre-OpenEx non-hang verification.
    RttCheck {
        #[arg(long, default_value = "Cortex-M4")]
        device: String,
        #[arg(long)]
        probe_sn: Option<u32>,
    },
    /// Verify all 11 v1.8.5 golden config fixtures and core algorithm invariants.
    GoldenDiff {
        #[arg(long, default_value = "fixtures/config_v185")]
        fixtures_dir: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Scan => cmd_scan(),
        Cmd::SerialHwTest { port } => cmd_serial_hw_test(&port),
        Cmd::ConptyStress { iterations } => cmd_conpty_stress(iterations),
        Cmd::StreamBench {
            seconds,
            bytes_per_sec,
        } => cmd_stream_bench(seconds, bytes_per_sec),
        Cmd::LoopbackRehearsal {
            spike_exe,
            wpf_exe,
            work_dir,
        } => cmd_loopback_rehearsal(&spike_exe, wpf_exe.as_deref(), &work_dir),
        Cmd::CoreBench { repeats } => cmd_core_bench(repeats),
        Cmd::SerialBench {
            port,
            stream_seconds,
        } => cmd_serial_bench(&port, stream_seconds),
        Cmd::SshCheck {
            host,
            port,
            user,
            password,
            key_file,
            known_hosts,
            trust_new,
        } => cmd_ssh_check(
            &host,
            port,
            &user,
            password,
            key_file,
            known_hosts,
            trust_new,
        ),
        Cmd::RttCheck { device, probe_sn } => cmd_rtt_check(&device, probe_sn),
        Cmd::GoldenDiff { fixtures_dir } => cmd_golden_diff(&fixtures_dir),
    }
}

fn cmd_scan() {
    let t0 = Instant::now();
    let ports = enumerate_serial_ports();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("SetupAPI+SERIALCOMM enumeration: {} port(s) in {ms:.2} ms", ports.len());
    for p in ports {
        println!(
            "  - {} | display={:?} | vid={:?} | pid={:?}",
            p.port_name,
            p.display_name,
            p.usb_vid.map(|v| format!("0x{v:04X}")),
            p.usb_pid.map(|v| format!("0x{v:04X}")),
        );
    }

    // Also print AT 4 line-ending check
    println!("AT line-ending verification (v1.8.5 indices):");
    for idx in 0..=3 {
        let le = TxLineEnding::from_index(idx);
        let text_wire = build_tx_payload("AT", false, le).unwrap();
        let hex_wire = build_tx_payload("41 54", true, le).unwrap();
        println!(
            "  index={idx} ({}): text('AT')={} | hex('41 54')={}",
            le.label(),
            format_hex(&text_wire),
            format_hex(&hex_wire)
        );
    }
}

fn cmd_serial_hw_test(port_name: &str) {
    println!("=== Real Hardware Serial Test on {port_name} ===");
    let (ev_tx, ev_rx) = bounded::<SessionEvent>(4096);
    let backend = SerialBackend::new(ev_tx);
    let key = SessionKey {
        id: 1,
        generation: 1,
    };

    let base_cfg = SerialPortConfig {
        port_name: port_name.to_string(),
        params: SerialLineParams {
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: SerialStopBits::One,
        },
    };

    if let Err(err) = backend.open(key, base_cfg) {
        eprintln!("[FAIL] Open {port_name} @ 115200 8-N-1 failed: {err}");
        std::process::exit(1);
    }
    println!("[PASS] Open {port_name} @ 115200 8-N-1 (DCB readback verified)");

    // 1. Live parameter reconfig tests on real CH340 driver
    let param_cases: &[(&str, SerialLineParams)] = &[
        (
            "9600 8-N-1 (standard)",
            SerialLineParams {
                baud_rate: 9_600,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "74880 8-N-1 (custom ESP8266 baud)",
            SerialLineParams {
                baud_rate: 74_880,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "921600 8-N-1 (high speed)",
            SerialLineParams {
                baud_rate: 921_600,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "2000000 8-N-1 (2 Mbps)",
            SerialLineParams {
                baud_rate: 2_000_000,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "3000000 8-N-1 (3 Mbps)",
            SerialLineParams {
                baud_rate: 3_000_000,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "115200 8-E-1 (Even parity)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::Even,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "115200 8-O-1 (Odd parity)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::Odd,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "115200 8-M-1 (Mark parity)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::Mark,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "115200 8-S-1 (Space parity)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::Space,
                stop_bits: SerialStopBits::One,
            },
        ),
        (
            "115200 8-N-2 (2 stop bits)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::Two,
            },
        ),
        (
            "115200 5-N-1.5 (5 data bits + 1.5 stop bits)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 5,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::OnePointFive,
            },
        ),
        (
            "115200 8-N-1.5 (INVALID combo - expect reject)",
            SerialLineParams {
                baud_rate: 115_200,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::OnePointFive,
            },
        ),
        (
            "12000000 8-N-1 (driver limit rollback test)",
            SerialLineParams {
                baud_rate: 12_000_000,
                data_bits: 8,
                parity: SerialParity::None,
                stop_bits: SerialStopBits::One,
            },
        ),
    ];

    for (label, params) in param_cases {
        let before = backend.current_config().map(|c| c.params);
        match backend.update_parameters(*params) {
            Ok(()) => println!("  [OK]   {label}"),
            Err(err) => {
                let after = backend.current_config().map(|c| c.params);
                println!(
                    "  [REJ]  {label} -> {err} (config_preserved={})",
                    before == after
                );
            }
        }
    }

    // Restore 115200 8-N-1
    backend
        .update_parameters(SerialLineParams::default())
        .expect("restore 115200 8-N-1");
    println!("[PASS] Restored 115200 8-N-1");

    // 2. RTS/DTR toggle & CTS/DSR read
    let rts_hi = backend.set_rts(true);
    let dtr_hi = backend.set_dtr(true);
    thread::sleep(Duration::from_millis(30));
    let sig_hi = backend.signals();
    let rts_lo = backend.set_rts(false);
    let dtr_lo = backend.set_dtr(false);
    thread::sleep(Duration::from_millis(30));
    let sig_lo = backend.signals();
    println!(
        "[PASS] Signals: set_rts(true)={:?}, set_dtr(true)={:?}, CTS/DSR(hi)={:?} | set_rts(false)={:?}, set_dtr(false)={:?}, CTS/DSR(lo)={:?}",
        rts_hi.is_ok(),
        dtr_hi.is_ok(),
        sig_hi,
        rts_lo.is_ok(),
        dtr_lo.is_ok(),
        sig_lo
    );

    // 3. Real TX (AT\r\n + HEX 41 54) & listen 1200ms for device output/echo
    let tx_at = build_tx_payload("AT", false, TxLineEnding::CrLf).unwrap();
    let req1 = backend.try_write(key, Bytes::from(tx_at)).expect("tx AT CRLF");
    let tx_hex = build_tx_payload("41 54", true, TxLineEnding::CrLf).unwrap();
    let req2 = backend.try_write(key, Bytes::from(tx_hex)).expect("tx HEX 41 54");
    println!("[PASS] Queued real TX req1={req1} (AT\\r\\n = 4B), req2={req2} (HEX 41 54 = 2B)");

    let listen_end = Instant::now() + Duration::from_millis(1200);
    let mut rx_total = Vec::new();
    let mut write_done = 0usize;
    let mut write_fail = 0usize;
    while Instant::now() < listen_end {
        match ev_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(ev) => match ev.event {
                BackendEvent::Data(chunk) => rx_total.extend_from_slice(&chunk.data),
                BackendEvent::WriteCompleted { request_id, bytes } => {
                    write_done += 1;
                    println!("  [TX-OK] req={request_id} written={bytes}B");
                }
                BackendEvent::WriteFailed {
                    request_id,
                    written,
                    reason,
                } => {
                    write_fail += 1;
                    println!("  [TX-FAIL] req={request_id} written={written}B reason={reason}");
                }
                BackendEvent::Disconnected { reason } => {
                    println!("  [DISC] {reason}");
                    break;
                }
                BackendEvent::Warning(w) => println!("  [WARN] {w}"),
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }

    if rx_total.is_empty() {
        println!("[INFO] RX during 1200ms listen: 0 bytes (device quiet or different baud/no loopback)");
    } else {
        let preview_len = rx_total.len().min(96);
        println!(
            "[PASS] RX during 1200ms listen: {} bytes | hex={} | text={:?}",
            rx_total.len(),
            format_hex(&rx_total[..preview_len]),
            String::from_utf8_lossy(&rx_total[..preview_len])
        );
    }
    println!(
        "[SUMMARY] write_completed={write_done}, write_failed={write_fail}, rx_bytes={}",
        rx_total.len()
    );

    backend.close();
    println!("[PASS] Closed {port_name} cleanly");
}

fn cmd_conpty_stress(iterations: usize) {
    #[cfg(not(windows))]
    {
        let _ = iterations;
        eprintln!("ConPTY stress test is Windows-only.");
        std::process::exit(1);
    }

    #[cfg(windows)]
    {
        use serialtool_platform::windows::conpty::{ConPtyEvent, ConPtySession};

        let start = Instant::now();
        let mut natural_exits = 0usize;
        let mut echoed_ok = 0usize;
        let mut teardown_timeouts = 0usize;

        for i in 0..iterations {
            let (tx, rx) = bounded::<ConPtyEvent>(1024);
            let session = ConPtySession::spawn("cmd.exe /Q", 80, 24, None, tx)
                .unwrap_or_else(|e| panic!("iter {i}: spawn failed: {e}"));

            let token = format!("ST_PTY_OK_{i}");
            let cmd_line = format!("echo {token}\r\nexit\r\n");
            session
                .write(cmd_line.as_bytes())
                .unwrap_or_else(|e| panic!("iter {i}: write failed: {e}"));

            let deadline = Instant::now() + Duration::from_secs(5);
            let mut output = String::new();
            let mut got_exit = false;

            while Instant::now() < deadline {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(ConPtyEvent::Data(b)) => {
                        output.push_str(&String::from_utf8_lossy(&b));
                        if output.contains(&token) && got_exit {
                            break;
                        }
                    }
                    Ok(ConPtyEvent::Exited(_)) => {
                        got_exit = true;
                        // Drain any trailing bytes briefly
                        while let Ok(ConPtyEvent::Data(b)) = rx.try_recv() {
                            output.push_str(&String::from_utf8_lossy(&b));
                        }
                        break;
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                        if got_exit {
                            break;
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }

            if output.contains(&token) {
                echoed_ok += 1;
            }
            if got_exit {
                natural_exits += 1;
            }
            if !session.dispose_for_exit_blocking(Duration::from_secs(2)) {
                teardown_timeouts += 1;
            }
        }

        let elapsed = start.elapsed().as_secs_f64();
        println!(
            "ConPTY stress complete: iterations={iterations}, echoed_ok={echoed_ok}, natural_exits={natural_exits}, teardown_timeouts={teardown_timeouts}, elapsed={elapsed:.2}s"
        );
        if echoed_ok != iterations || teardown_timeouts > 0 {
            std::process::exit(2);
        }
    }
}

struct NullBackend;
impl BusBackend for NullBackend {
    fn name(&self) -> &'static str {
        "BenchNull"
    }
    fn is_open(&self) -> bool {
        true
    }
    fn try_write(&self, _key: SessionKey, _data: Bytes) -> Result<u64, BackendError> {
        Ok(1)
    }
    fn close(&self) {}
}

fn cmd_stream_bench(seconds: u64, bytes_per_sec: u64) {
    let dir = std::env::temp_dir().join(format!("st_stream_bench_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let log_path = dir.join("bench_session.log");

    let (ev_tx, ev_rx) = bounded::<SessionEvent>(4096);
    let (ui_tx, ui_rx) = bounded::<serialtool_backends::SessionFrameNotice>(2048);
    let key = SessionKey {
        id: 1,
        generation: 1,
    };

    // Use 0ms timeout framing so each sequenced 1024B packet is framed immediately & logged!
    let session = BackgroundSession::spawn(key, Arc::new(NullBackend), ev_rx, ui_tx, 0);
    let logger = SessionLogger::open(&log_path, false, SessionLoggerConfig::default())
        .expect("open bench session logger");
    session.send_command(SessionCommand::SetLogger(Some(logger)));

    // Drain UI notices periodically in a simulated UI consumer (even if slower than producer, background logger must lose 0 frames!)
    let stop_drain = Arc::new(AtomicBool::new(false));
    let stop_drain_clone = Arc::clone(&stop_drain);
    let drain_thread = thread::spawn(move || {
        let mut drained = 0u64;
        while !stop_drain_clone.load(Ordering::Acquire) {
            while ui_rx.try_recv().is_ok() {
                drained += 1;
            }
            thread::sleep(Duration::from_millis(16));
        }
        while ui_rx.try_recv().is_ok() {
            drained += 1;
        }
        drained
    });

    let chunk_size = 1024usize;
    let total_target_bytes = seconds * bytes_per_sec;
    let total_chunks = total_target_bytes / chunk_size as u64;
    let start = Instant::now();
    let mut sent_bytes = 0u64;
    let mut peak_ws_mib = 0.0f64;

    for seq in 0..total_chunks {
        let target_elapsed = Duration::from_secs_f64((seq as f64 * chunk_size as f64) / bytes_per_sec as f64);
        let now_elapsed = start.elapsed();
        if target_elapsed > now_elapsed {
            thread::sleep(target_elapsed - now_elapsed);
        }

        let mut payload = vec![0x5Au8; chunk_size];
        payload[0..8].copy_from_slice(&seq.to_le_bytes());
        ev_tx
            .send(SessionEvent {
                key,
                event: BackendEvent::Data(TimedChunk {
                    wall_time: SystemTime::now(),
                    mono_us: start.elapsed().as_micros() as u64,
                    data: Bytes::from(payload),
                }),
            })
            .expect("send bench chunk");
        sent_bytes += chunk_size as u64;

        if seq % 1024 == 0 {
            let ws = current_process_memory().working_set_mib();
            if ws > peak_ws_mib {
                peak_ws_mib = ws;
            }
        }
    }

    // Allow background session & logger to drain cleanly
    thread::sleep(Duration::from_millis(250));
    let elapsed_s = start.elapsed().as_secs_f64();
    let metrics = session.shutdown();
    stop_drain.store(true, Ordering::SeqCst);
    let ui_drained = drain_thread.join().unwrap_or(0);

    let log_meta = fs::metadata(&log_path).expect("bench log file exists");
    let end_mem = current_process_memory();
    if end_mem.working_set_mib() > peak_ws_mib {
        peak_ws_mib = end_mem.working_set_mib();
    }

    // Verify exact line count == total_chunks (zero sequence loss in SessionLogger!)
    let line_count = fs::read_to_string(&log_path)
        .map(|s| s.lines().count() as u64)
        .unwrap_or(0);

    let _ = fs::remove_dir_all(&dir);

    let actual_mib_s = (sent_bytes as f64 / (1024.0 * 1024.0)) / elapsed_s.max(0.001);
    println!(
        "StreamBench complete:\n  duration={elapsed_s:.2}s | rate={actual_mib_s:.2} MiB/s | sent_bytes={sent_bytes} ({total_chunks} chunks)\n  frames_assembled={} | log_lines={line_count} | log_file_mib={:.2}\n  ui_drained={ui_drained} | display_dropped={} | write_failures={}\n  peak_ws_mib={peak_ws_mib:.2} | end_ws_mib={:.2}",
        metrics.frames_assembled,
        log_meta.len() as f64 / (1024.0 * 1024.0),
        metrics.display_dropped_notices,
        metrics.write_failures,
        end_mem.working_set_mib(),
    );

    if metrics.frames_assembled != total_chunks || line_count != total_chunks {
        eprintln!(
            "ERROR: sequence loss detected! expected={total_chunks}, assembled={}, logged={line_count}",
            metrics.frames_assembled
        );
        std::process::exit(3);
    }
}

fn cmd_loopback_rehearsal(spike_exe: &Path, wpf_exe: Option<&Path>, work_dir: &Path) {
    assert!(spike_exe.is_file(), "spike_exe not found: {}", spike_exe.display());
    let _ = fs::remove_dir_all(work_dir);
    fs::create_dir_all(work_dir).expect("create rehearsal dir");
    let work_dir = fs::canonicalize(work_dir).expect("canonicalize rehearsal work_dir");
    let work_dir = work_dir.as_path();
    let spike_exe = fs::canonicalize(spike_exe).expect("canonicalize spike_exe");
    let spike_exe = spike_exe.as_path();
    let wpf_exe = wpf_exe.and_then(|p| fs::canonicalize(p).ok());
    let wpf_exe = wpf_exe.as_deref();

    let spike_bytes = fs::read(spike_exe).expect("read spike exe");
    let spike_sha256 = sha256_hex_bytes(&spike_bytes);
    let spike_size = spike_bytes.len() as u64;

    // 1. Start local loopback HTTP manifest + package server (127.0.0.1:0)
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback server");
    let addr = listener.local_addr().unwrap();
    let _ = listener.set_nonblocking(true);

    let manifest = MirrorManifest {
        schema_version: 1,
        app_name: "Serial Tool".into(),
        version: "1.9.0-spike.1".into(),
        tag_name: "v1.9.0-spike.1".into(),
        title: "Serial Tool v1.9.0-spike.1 — Loopback Rehearsal".into(),
        channel: "preview".into(),
        prerelease: true,
        published_at: "2026-12-23T14:00:00Z".into(),
        release_notes: "- Spike loopback rehearsal package".into(),
        html_url: format!("http://{addr}/releases/tag/v1.9.0-spike.1"),
        packages: vec![MirrorPackage {
            rid: "win-x64".into(),
            asset_name: "SerialTool.exe".into(),
            url: "./latest/SerialTool.exe".into(),
            sha256: spike_sha256.clone(),
            size_bytes: spike_size,
            self_contained: true,
        }],
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest).unwrap();

    let stop_srv = Arc::new(AtomicBool::new(false));
    let stop_srv_clone = Arc::clone(&stop_srv);
    let srv_manifest = manifest_json.clone();
    let srv_exe = spike_bytes.clone();
    let srv_handle = thread::spawn(move || {
        while !stop_srv_clone.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut req_buf = [0u8; 2048];
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    if let Ok(n) = stream.read(&mut req_buf) {
                        let req = String::from_utf8_lossy(&req_buf[..n]);
                        let first_line = req.lines().next().unwrap_or("");
                        if first_line.contains("GET /manifest.json") {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                srv_manifest.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&srv_manifest);
                        } else if first_line.contains("GET /latest/SerialTool.exe") {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                srv_exe.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&srv_exe);
                        } else {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => break,
            }
        }
    });

    println!("Loopback server listening on http://{addr}/manifest.json (sha256={spike_sha256}, size={spike_size} B)");

    // Verify loopback manifest fetch + download + SHA-256 + PE64
    let downloaded_path = work_dir.join("downloaded_spike.exe");
    let fetched_manifest = http_get_loopback(addr, "/manifest.json").expect("GET /manifest.json");
    let parsed_manifest: MirrorManifest = serde_json::from_slice(&fetched_manifest).expect("parse manifest");
    assert_eq!(parsed_manifest.schema_version, 1);
    let pkg = &parsed_manifest.packages[0];
    let downloaded_exe = http_get_loopback(addr, "/latest/SerialTool.exe").expect("GET /latest/SerialTool.exe");
    fs::write(&downloaded_path, &downloaded_exe).expect("write downloaded exe");
    serialtool_platform::self_update::verify_staged_package(&downloaded_path, &pkg.sha256)
        .expect("PE64 + SHA-256 verification passed");
    println!("[PASS] Loopback manifest fetch + PE64 + SHA-256 triple gate verified");

    // Seed helper: creates isolated Config/ + unrelated .old file
    let seed_config = |dir: &Path| -> (PathBuf, String) {
        let cfg = dir.join("Config");
        fs::create_dir_all(&cfg).unwrap();
        let sample_ui = r##"{"Baud":"921600","TxLineEndingIndex":3,"ActivePresetName":"iOS 深色","MainBg":"#111114"}"##;
        fs::write(cfg.join("ui_settings.json"), sample_ui).unwrap();
        fs::write(dir.join("UnrelatedTool.exe.old"), b"DO_NOT_DELETE").unwrap();
        (cfg, sha256_hex_bytes(sample_ui.as_bytes()))
    };

    // --- Scenario A: WPF v1.8.5 -> Rust Spike normal first-frame confirmation ---
    let scen_a = work_dir.join("scenario_a_wpf_to_rust_ok");
    fs::create_dir_all(&scen_a).unwrap();
    let (cfg_a, cfg_a_sha) = seed_config(&scen_a);
    let old_backup_a = scen_a.join("SerialTool.exe.old");
    if let Some(wpf) = wpf_exe.filter(|p| p.is_file()) {
        fs::copy(wpf, &old_backup_a).unwrap();
    } else {
        fs::write(&old_backup_a, b"MZ_FAKE_WPF_185").unwrap();
    }
    let target_a = scen_a.join("SerialTool.exe");
    fs::copy(&downloaded_path, &target_a).unwrap();
    let confirm_a = scen_a.join("first_frame.ok");

    let status_a = Command::new(&target_a)
        .current_dir(&scen_a)
        .arg("--wait-pid")
        .arg("999999")
        .arg("--cleanup-old")
        .arg(&old_backup_a)
        .arg("--updated-from")
        .arg("1.8.5")
        .arg("--confirm-file")
        .arg(&confirm_a)
        .arg("--auto-exit-after-first-frame")
        .status()
        .expect("spawn Scenario A");
    assert!(status_a.success(), "Scenario A failed with {status_a}");
    assert!(confirm_a.is_file(), "Scenario A first-frame confirmation missing");
    // Give background cleanup thread a moment to delete verified old backup
    thread::sleep(Duration::from_millis(300));
    assert!(!old_backup_a.exists(), "Scenario A old backup should be cleaned up after confirmation");
    assert!(
        scen_a.join("UnrelatedTool.exe.old").exists(),
        "Scenario A must NEVER delete unrelated .old files!"
    );
    let tx_a: UpgradeTransaction = serde_json::from_slice(
        &fs::read(scen_a.join(".update_staging").join("pending_upgrade.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(tx_a.stage, UpgradeStage::Confirmed);
    assert_eq!(
        sha256_hex_bytes(&fs::read(cfg_a.join("ui_settings.json")).unwrap()),
        cfg_a_sha
    );
    println!("[PASS] Scenario A: WPF v1.8.5 -> Rust Spike first-frame confirmation, private snapshot, strict cleanup");

    // --- Scenario B: WPF v1.8.5 -> Rust Spike pre-first-frame failure recovery ---
    let scen_b = work_dir.join("scenario_b_pre_first_frame_fail");
    fs::create_dir_all(&scen_b).unwrap();
    let (cfg_b, cfg_b_sha) = seed_config(&scen_b);
    let old_backup_b = scen_b.join("SerialTool.exe.old");
    let wpf_orig_sha = if let Some(wpf) = wpf_exe.filter(|p| p.is_file()) {
        fs::copy(wpf, &old_backup_b).unwrap();
        sha256_hex_bytes(&fs::read(wpf).unwrap())
    } else {
        fs::write(&old_backup_b, b"MZ_FAKE_WPF_185_B").unwrap();
        sha256_hex_bytes(b"MZ_FAKE_WPF_185_B")
    };
    let target_b = scen_b.join("SerialTool.exe");
    fs::copy(&downloaded_path, &target_b).unwrap();

    let status_b = Command::new(&target_b)
        .current_dir(&scen_b)
        .arg("--wait-pid")
        .arg("999999")
        .arg("--cleanup-old")
        .arg(&old_backup_b)
        .arg("--updated-from")
        .arg("1.8.5")
        .arg("--simulate-pre-first-frame-fail")
        .status()
        .expect("spawn Scenario B");
    assert!(!status_b.success(), "Scenario B expected non-zero exit");
    assert!(old_backup_b.is_file(), "Scenario B MUST preserve SerialTool.exe.old on pre-first-frame crash!");
    assert_eq!(
        sha256_hex_bytes(&fs::read(cfg_b.join("ui_settings.json")).unwrap()),
        cfg_b_sha,
        "Scenario B MUST NOT corrupt or overwrite user Config/!"
    );
    let tx_b: UpgradeTransaction = serde_json::from_slice(
        &fs::read(scen_b.join(".update_staging").join("pending_upgrade.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(tx_b.stage, UpgradeStage::PendingFirstFrame);
    assert!(tx_b.config_snapshot_dir.as_ref().is_some_and(|p| p.join("ui_settings.json").is_file()));

    // Verify manual recovery steps: move failed exe aside, restore SerialTool.exe.old -> SerialTool.exe
    fs::rename(&target_b, scen_b.join("SerialTool.failed.exe")).unwrap();
    fs::rename(&old_backup_b, &target_b).unwrap();
    assert_eq!(sha256_hex_bytes(&fs::read(&target_b).unwrap()), wpf_orig_sha);
    println!("[PASS] Scenario B: Pre-first-frame failure preserves old WPF exe + config snapshot + manual recovery verified");

    // --- Scenario C: Rust single-file temp helper automatic rollback on pre-first-frame failure/timeout ---
    let scen_c = work_dir.join("scenario_c_rust_helper_rollback");
    fs::create_dir_all(&scen_c).unwrap();
    let (cfg_c, cfg_c_sha) = seed_config(&scen_c);
    let target_c = scen_c.join("SerialTool.exe");
    let old_rust_payload = fs::read(spike_exe).unwrap();
    // Copy current exe as "old v1.9.0" and also stage a copy as "new v1.9.1"
    fs::write(&target_c, &old_rust_payload).unwrap();
    let old_rust_sha = sha256_hex_bytes(&old_rust_payload);

    let staged_new_c = scen_c.join(".update_staging").join("SerialTool_v1.9.1.verified.exe");
    fs::create_dir_all(staged_new_c.parent().unwrap()).unwrap();
    fs::copy(&downloaded_path, &staged_new_c).unwrap();

    // Create temporary single-file helper copy of the same Rust exe!
    let helper_copy = std::env::temp_dir().join(format!(
        "SerialTool_helper_{}_{}.exe",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()
    ));
    fs::copy(spike_exe, &helper_copy).unwrap();
    let helper_result_file = scen_c.join("helper_outcome.json");

    let status_c = Command::new(&helper_copy)
        .arg("--update-helper")
        .arg("--helper-old-pid")
        .arg("999999")
        .arg("--helper-target-exe")
        .arg(&target_c)
        .arg("--helper-staged-exe")
        .arg(&staged_new_c)
        .arg("--helper-sha256")
        .arg(&spike_sha256)
        .arg("--helper-config-dir")
        .arg(&cfg_c)
        .arg("--helper-confirm-timeout-ms")
        .arg("1500")
        .arg("--helper-forward-arg")
        .arg("--simulate-pre-first-frame-fail")
        .arg("--helper-result-file")
        .arg(&helper_result_file)
        .status()
        .expect("spawn Rust helper");
    let _ = fs::remove_file(&helper_copy);

    let outcome: HelperOutcome = serde_json::from_slice(&fs::read(&helper_result_file).unwrap()).unwrap();
    assert_eq!(status_c.code(), Some(2), "helper should exit code 2 on clean rollback");
    assert!(outcome.rolled_back && outcome.old_exe_restored && outcome.config_restored);
    assert_eq!(sha256_hex_bytes(&fs::read(&target_c).unwrap()), old_rust_sha);
    assert_eq!(
        sha256_hex_bytes(&fs::read(cfg_c.join("ui_settings.json")).unwrap()),
        cfg_c_sha
    );
    assert!(
        scen_c.join("UnrelatedTool.exe.old").exists(),
        "Scenario C must NEVER touch unrelated .old files!"
    );
    println!(
        "[PASS] Scenario C: Rust single-file temp helper automatic rollback verified ({})",
        outcome.detail
    );

    stop_srv.store(true, Ordering::SeqCst);
    let _ = srv_handle.join();
}

fn http_get_loopback(addr: std::net::SocketAddr, path: &str) -> std::io::Result<Vec<u8>> {
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing HTTP header end"))?;
    Ok(raw[sep + 4..].to_vec())
}

fn cmd_core_bench(repeats: usize) {
    use serialtool_core::framing::{FrameParser, FrameTemplate};
    use serialtool_core::hex as core_hex;
    use serialtool_core::rx_search::{RxSearchOptions, RxTextSearch};
    use serialtool_core::text_decode::{self, StreamTextDecoder, TextEncodingMode};

    let repeats = repeats.max(1);
    println!("=== SerialTool M0 Standalone Core Throughput Benchmark (repeats={repeats}) ===");

    // 1. FrameParser (AA55 sensor telemetry frames, 100,000 frames per run = 1.1 MB)
    let tpl = FrameTemplate::default_presets()[2].clone(); // AA55 传感器遥测帧 (11 bytes/frame)
    let sample_frame = core_hex::try_parse(Some(&tpl.sample_hex)).unwrap();
    let frame_count = 100_000usize;
    let mut frame_stream = Vec::with_capacity(sample_frame.len() * frame_count);
    for _ in 0..frame_count {
        frame_stream.extend_from_slice(&sample_frame);
    }
    let mut fp_rates = Vec::with_capacity(repeats);
    let mut fp_fps = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let mut parser = FrameParser::new(tpl.clone()).unwrap();
        let mut ok_frames = 0usize;
        let t0 = Instant::now();
        for chunk in frame_stream.chunks(4096) {
            for f in parser.feed(chunk) {
                if f.ok {
                    ok_frames += 1;
                }
            }
        }
        let secs = t0.elapsed().as_secs_f64();
        assert_eq!(ok_frames, frame_count);
        if run > 0 {
            fp_rates.push(frame_stream.len() as f64 / (1024.0 * 1024.0) / secs);
            fp_fps.push(frame_count as f64 / secs);
        }
    }
    fp_rates.sort_by(|a, b| a.total_cmp(b));
    fp_fps.sort_by(|a, b| a.total_cmp(b));
    println!(
        "1) FrameParser (AA55 CRC16-CCITT, 4KB chunks): median {:.2} MiB/s ({:.0} frames/s) | runs={:.2?}",
        fp_rates[fp_rates.len() / 2],
        fp_fps[fp_fps.len() / 2],
        fp_rates
    );

    // 2. TextDecode (StreamTextDecoder UTF-8 + GBK mixed 4 MiB stream)
    let utf8_line = "2026-12-24 12:00:00.123 [RX] 温度=25.31°C 湿度=58.0% 电压=3.710V OK\r\n";
    let mut utf8_buf = Vec::with_capacity(4 * 1024 * 1024);
    while utf8_buf.len() < 4 * 1024 * 1024 {
        utf8_buf.extend_from_slice(utf8_line.as_bytes());
    }
    let mut td_utf8_rates = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let mut dec = StreamTextDecoder::new();
        let mut out_len = 0usize;
        let t0 = Instant::now();
        for chunk in utf8_buf.chunks(2048) {
            out_len += dec.decode(chunk, TextEncodingMode::Auto, true).len();
        }
        out_len += dec.flush(TextEncodingMode::Auto, true).len();
        let secs = t0.elapsed().as_secs_f64();
        assert!(out_len > 0);
        if run > 0 {
            td_utf8_rates.push(utf8_buf.len() as f64 / (1024.0 * 1024.0) / secs);
        }
    }
    td_utf8_rates.sort_by(|a, b| a.total_cmp(b));
    println!(
        "2) TextDecode (StreamTextDecoder Auto/UTF-8, 2KB chunks): median {:.2} MiB/s | runs={:.2?}",
        td_utf8_rates[td_utf8_rates.len() / 2],
        td_utf8_rates
    );

    let gbk_single = serialtool_core::toolkit::EncodingConverter::text_to_bytes(
        Some(utf8_line),
        serialtool_core::toolkit::TextEncodingKind::Gbk,
    );
    let mut gbk_buf = Vec::with_capacity(4 * 1024 * 1024);
    while gbk_buf.len() < 4 * 1024 * 1024 {
        gbk_buf.extend_from_slice(&gbk_single);
    }
    let mut td_gbk_rates = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let t0 = Instant::now();
        let s = text_decode::to_display_with(&gbk_buf, TextEncodingMode::Gbk, true);
        let secs = t0.elapsed().as_secs_f64();
        assert!(!s.is_empty());
        if run > 0 {
            td_gbk_rates.push(gbk_buf.len() as f64 / (1024.0 * 1024.0) / secs);
        }
    }
    td_gbk_rates.sort_by(|a, b| a.total_cmp(b));
    println!(
        "   TextDecode (GBK bulk 4 MiB): median {:.2} MiB/s | runs={:.2?}",
        td_gbk_rates[td_gbk_rates.len() / 2],
        td_gbk_rates
    );

    // 3. Hex encode_to_ascii_bytes & try_parse_into (8 MiB binary payload)
    let raw_hex_src: Vec<u8> = (0..(8 * 1024 * 1024)).map(|i| (i & 0xFF) as u8).collect();
    let mut ascii_dst = vec![0u8; 4096 * 3];
    let mut hex_enc_rates = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let mut total_chars = 0usize;
        let t0 = Instant::now();
        for chunk in raw_hex_src.chunks(4096) {
            total_chars += core_hex::encode_to_ascii_bytes(chunk, &mut ascii_dst);
        }
        let secs = t0.elapsed().as_secs_f64();
        assert!(total_chars > 0);
        if run > 0 {
            hex_enc_rates.push(raw_hex_src.len() as f64 / (1024.0 * 1024.0) / secs);
        }
    }
    hex_enc_rates.sort_by(|a, b| a.total_cmp(b));

    let sample_hex_block = core_hex::encode(&raw_hex_src[..4096]);
    let mut parse_dst = [0u8; 4096];
    let parse_iters = 2048usize; // 8 MiB decoded
    let mut hex_dec_rates = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let mut total_bytes = 0usize;
        let t0 = Instant::now();
        for _ in 0..parse_iters {
            total_bytes += core_hex::try_parse_into(&sample_hex_block, &mut parse_dst).unwrap();
        }
        let secs = t0.elapsed().as_secs_f64();
        assert_eq!(total_bytes, parse_iters * 4096);
        if run > 0 {
            hex_dec_rates.push(total_bytes as f64 / (1024.0 * 1024.0) / secs);
        }
    }
    hex_dec_rates.sort_by(|a, b| a.total_cmp(b));
    println!(
        "3) Hex: encode_to_ascii_bytes median {:.2} MiB/s | try_parse_into median {:.2} MiB/s",
        hex_enc_rates[hex_enc_rates.len() / 2],
        hex_dec_rates[hex_dec_rates.len() / 2]
    );

    // 4. RxTextSearch (literal & smart-HEX search over 10,000 log lines)
    use serialtool_core::rx_filter::HexRenderSegment;
    let sample_err_bytes = core_hex::try_parse(Some("AA 55 06 81 09 E3 74 0E 7E 53 0F")).unwrap();
    let sample_ok_bytes = core_hex::try_parse(Some("01 03 04 00 FA 01 2C DA 4F")).unwrap();
    let mut lines: Vec<(String, usize, usize, Vec<u8>, Vec<HexRenderSegment>)> =
        Vec::with_capacity(10_000);
    let mut total_doc_bytes = 0usize;
    for i in 0..10_000usize {
        let prefix = format!("[12:00:{:02}.{:03}] ← ", i % 60, i % 1000);
        let prefix_chars = prefix.chars().count();
        if i % 100 == 0 {
            let body = format!("AA 55 06 81 09 E3 74 0E 7E 53 0F │ ERROR_CODE={i}");
            let body_chars = body.chars().count();
            let line = format!("{prefix}{body}");
            total_doc_bytes += line.len();
            let seg = HexRenderSegment::new(prefix_chars, 0, sample_err_bytes.len());
            lines.push((
                line,
                prefix_chars,
                body_chars,
                sample_err_bytes.clone(),
                vec![seg],
            ));
        } else {
            let body = "01 03 04 00 FA 01 2C DA 4F │ OK_TEMP=25.0C".to_string();
            let body_chars = body.chars().count();
            let line = format!("{prefix}{body}");
            total_doc_bytes += line.len();
            let seg = HexRenderSegment::new(prefix_chars, 0, sample_ok_bytes.len());
            lines.push((
                line,
                prefix_chars,
                body_chars,
                sample_ok_bytes.clone(),
                vec![seg],
            ));
        }
    }
    let lit_search = RxTextSearch::compile(
        Some("ERROR_CODE"),
        RxSearchOptions {
            match_case: false,
            use_regex: false,
            smart_hex_bytes: false,
        },
    );
    let hex_search = RxTextSearch::compile(
        Some("AA 55 06 81"),
        RxSearchOptions {
            match_case: false,
            use_regex: false,
            smart_hex_bytes: true,
        },
    );
    let mut srch_lit_rates = Vec::with_capacity(repeats);
    let mut srch_hex_rates = Vec::with_capacity(repeats);
    for run in 0..=repeats {
        let t0 = Instant::now();
        let mut lit_hits = 0usize;
        for (line, b_start, b_len, raw, segs) in &lines {
            lit_hits += lit_search
                .find_matches_in_line(line, *b_start, *b_len, raw, false, segs, 64)
                .len();
        }
        let s1 = t0.elapsed().as_secs_f64();
        assert_eq!(lit_hits, 100);

        let t1 = Instant::now();
        let mut hex_hits = 0usize;
        for (line, b_start, b_len, raw, segs) in &lines {
            hex_hits += hex_search
                .find_matches_in_line(line, *b_start, *b_len, raw, true, segs, 64)
                .len();
        }
        let s2 = t1.elapsed().as_secs_f64();
        assert_eq!(hex_hits, 100);

        if run > 0 {
            srch_lit_rates.push(total_doc_bytes as f64 / (1024.0 * 1024.0) / s1);
            srch_hex_rates.push(total_doc_bytes as f64 / (1024.0 * 1024.0) / s2);
        }
    }
    srch_lit_rates.sort_by(|a, b| a.total_cmp(b));
    srch_hex_rates.sort_by(|a, b| a.total_cmp(b));
    println!(
        "4) RxTextSearch (10k lines, {:.2} KiB): literal median {:.2} MiB/s | smart-HEX median {:.2} MiB/s",
        total_doc_bytes as f64 / 1024.0,
        srch_lit_rates[srch_lit_rates.len() / 2],
        srch_hex_rates[srch_hex_rates.len() / 2]
    );
}

fn cmd_serial_bench(port: &str, stream_seconds: u64) {
    println!("=== M1 SerialBench: Hardware Check ({port}) + Background Stream ({stream_seconds}s) ===");
    cmd_serial_hw_test(port);
    if stream_seconds > 0 {
        cmd_stream_bench(stream_seconds, 1_048_576);
    }
}

fn cmd_ssh_check(
    host: &str,
    port: u16,
    user: &str,
    password: Option<String>,
    key_file: Option<PathBuf>,
    known_hosts_path: Option<PathBuf>,
    trust_new: bool,
) {
    use serialtool_backends::{HostKeyDecision, KnownHostsStore, SshBackend, SshConfig};

    println!("=== M1 SSH Check: {user}@{host}:{port} ===");
    let (ev_tx, ev_rx) = bounded::<SessionEvent>(128);
    let kh = known_hosts_path.map(KnownHostsStore::open);
    let backend = SshBackend::new(ev_tx, kh);
    backend.set_host_key_challenge_hook(Arc::new(move |ch| {
        println!(
            "  [TOFU] host={}:{} alg={} fp={} changed={}",
            ch.host, ch.port, ch.algorithm, ch.fingerprint_sha256, ch.changed
        );
        let decision = if trust_new && !ch.changed {
            HostKeyDecision::TrustAndSave
        } else {
            HostKeyDecision::Reject
        };
        let _ = ch.responder.send(decision);
    }));

    let cfg = SshConfig {
        host: host.to_string(),
        port,
        username: user.to_string(),
        password,
        key_file_path: key_file,
        key_passphrase: None,
        cols: 80,
        rows: 24,
    };
    let key = SessionKey { id: 1, generation: 1 };
    match backend.open(key, cfg) {
        Ok(()) => {
            println!("[PASS] SSH connected & PTY shell opened");
            let _ = backend.try_write(key, Bytes::from_static(b"echo SERIALTOOL_SSH_OK\n"));
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut rx = Vec::new();
            while Instant::now() < deadline {
                if let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(50))
                    && let BackendEvent::Data(chunk) = ev.event
                {
                    rx.extend_from_slice(&chunk.data);
                }
            }
            println!("[INFO] Received {} bytes", rx.len());
            backend.close();
        }
        Err(err) => {
            println!("[FAIL] SSH check failed: {err}");
            std::process::exit(1);
        }
    }
}

fn cmd_rtt_check(device: &str, probe_sn: Option<u32>) {
    use serialtool_backends::{RttBackend, RttConfig};

    println!("=== M1 J-Link RTT Check (device={device}, probe_sn={probe_sn:?}) ===");
    let (ev_tx, _ev_rx) = bounded::<SessionEvent>(64);
    let rtt = RttBackend::new(ev_tx);

    let t0 = Instant::now();
    let scan = rtt.scan_detailed();
    let scan_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[SCAN] dll_loaded={} probes={} ({scan_ms:.2} ms) | {}",
        scan.dll_loaded,
        scan.probes.len(),
        scan.diagnostic_message
    );
    for p in &scan.probes {
        println!("  - S/N {} ({})", p.serial_number, p.display_name);
    }

    // Verify pre-OpenEx non-hang guard when no probe is attached or target S/N missing
    let mut cfg = RttConfig::new(device);
    cfg.serial_number = probe_sn.or_else(|| if scan.probes.is_empty() { None } else { Some(999_999_999) });
    let t1 = Instant::now();
    let res = rtt.open(SessionKey { id: 1, generation: 1 }, cfg);
    let open_ms = t1.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok(()) => {
            println!("[PASS] RTT opened on real probe in {open_ms:.2} ms");
            rtt.close();
        }
        Err(err) => {
            println!("[PASS-NON-HANG] Pre-OpenEx guard returned cleanly in {open_ms:.2} ms: {err}");
        }
    }
}

fn cmd_golden_diff(fixtures_dir: &Path) {
    use serialtool_core::config::{
        FeedbackSettingsData, ToolsSettingsDto, UiSettingsFile, UpdateSettingsData,
        load_auto_replies_from_str, load_field_plots_from_str, load_frame_templates_from_str,
        load_known_hosts_from_str, load_rtt_last_from_str, load_send_frames_from_str,
        load_terminal_sessions_from_str,
    };

    println!("=== M1 Golden Diff Verification ({}) ===", fixtures_dir.display());
    let read = |name: &str| {
        fs::read_to_string(fixtures_dir.join(name))
            .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"))
    };

    let ui = UiSettingsFile::from_json_str(&read("ui_settings.json")).expect("ui_settings");
    assert_eq!(ui.color_tokens_52().len(), 52);
    assert!(ui.extra.is_empty());

    let tpls = load_frame_templates_from_str(&read("frame_templates.json")).expect("frame_templates");
    assert_eq!(tpls.templates.len(), 5);

    let frames = load_send_frames_from_str(&read("send_frames.json")).expect("send_frames");
    assert_eq!(frames.len(), 8);

    let plots = load_field_plots_from_str(&read("field_plots.json")).expect("field_plots");
    assert_eq!(plots.len(), 1);

    let replies = load_auto_replies_from_str(&read("auto_reply.json")).expect("auto_reply");
    assert_eq!(replies.len(), 2);

    let kh = load_known_hosts_from_str(&read("known_hosts.json")).expect("known_hosts");
    assert_eq!(kh.len(), 2);

    let sessions =
        load_terminal_sessions_from_str(&read("terminal_sessions.json")).expect("terminal_sessions");
    assert_eq!(sessions.len(), 3);

    let rtt = load_rtt_last_from_str(&read("rtt_last.json")).expect("rtt_last").unwrap();
    assert_eq!(rtt.device, "STM32F407VG");

    let tools = ToolsSettingsDto::from_json_str(&read("tools_settings.json")).expect("tools_settings");
    assert!(tools.extra.is_empty());

    let upd = UpdateSettingsData::from_json_str(&read("update_settings.json")).expect("update_settings");
    assert!(upd.extra.is_empty());

    let fb = FeedbackSettingsData::from_json_str(&read("feedback_settings.json")).expect("feedback_settings");
    assert!(fb.extra.is_empty());

    println!("[PASS] All 11 v1.8.5 golden fixtures parsed & validated with 0 unmodeled keys.");
}
