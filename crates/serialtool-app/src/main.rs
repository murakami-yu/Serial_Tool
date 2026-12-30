#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod ultra;
mod connect_manager;
mod debug_view;
mod reader;
mod flyout_guard;
#[cfg(test)]
mod m2_tests;
#[cfg(test)]
mod m3_tests;
mod support_flyout;
mod template_view;
mod terminal_view;
mod toolkit_view;
mod update_flyout;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serialtool_platform::app_log::AppLogger;
use serialtool_platform::crash_logger::{
    CONSECUTIVE_MISSED_THRESHOLD, SLEEP_JUMP_THRESHOLD_MS, UiHeartbeat, WATCHDOG_POLL_MS,
    configure_crash_test_flag, install_crash_logger, spawn_ui_watchdog,
};
use serialtool_platform::paths::StorageRoots;
use serialtool_platform::self_update::{
    MigrationGuard, parse_startup_args, recover_interrupted_upgrade, run_update_helper,
};

use crate::app::{AppLaunchOptions, SerialToolApp};

/// Use one decoded copy of the EXE artwork across all native windows.
/// egui compares icon pointers when a viewport is updated on each frame.
fn app_viewport() -> egui::ViewportBuilder {
    static ICON: std::sync::LazyLock<Arc<egui::IconData>> = std::sync::LazyLock::new(|| {
        let rgba = image::load_from_memory_with_format(
            include_bytes!("../../../assets/app.ico"),
            image::ImageFormat::Ico,
        )
        .expect("valid Serial Tool icon")
        .into_rgba8();
        Arc::new(egui::IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        })
    });
    egui::ViewportBuilder::default().with_icon(Arc::clone(&ICON))
}

#[test]
fn native_windows_share_the_full_size_serial_tool_icon() {
    let main = app_viewport().icon.unwrap();
    let monitor = app_viewport().icon.unwrap();
    assert!(Arc::ptr_eq(&main, &monitor));
    assert_eq!((main.width, main.height), (256, 256));
    assert_eq!(main.rgba.len(), 256 * 256 * 4);
    assert!(main.rgba.chunks_exact(4).any(|pixel| pixel[3] == 255));
}

fn parse_extra_cli_flag(args: &[String], flag: &str) -> Option<PathBuf> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(PathBuf::from(&args[i + 1]));
        }
        if let Some(rest) = args[i].strip_prefix(&format!("{flag}=")) {
            return Some(PathBuf::from(rest));
        }
        i += 1;
    }
    None
}

fn main() {
    let process_start = Instant::now();
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let startup_args = parse_startup_args(&raw_args);
    let custom_config_dir = parse_extra_cli_flag(&raw_args, "--config-dir");
    let qa_screenshots_dir = parse_extra_cli_flag(&raw_args, "--qa-screenshots");
    let qa_m3_screenshots_dir = parse_extra_cli_flag(&raw_args, "--qa-m3-screenshots");
    let qa_anim_screenshots_dir = parse_extra_cli_flag(&raw_args, "--qa-anim-screenshots");
    let qa_connect_abort_dir = parse_extra_cli_flag(&raw_args, "--qa-connect-abort-screenshots");
    let _ = configure_crash_test_flag(&raw_args);
    let release_label = env!("SERIALTOOL_RELEASE_LABEL");

    // 1. Single-file temporary updater helper mode (Section 3.3)
    if let Some(ref helper_args) = startup_args.helper_mode {
        let outcome = run_update_helper(helper_args);
        if outcome.confirmed {
            std::process::exit(0);
        } else {
            std::process::exit(if outcome.rolled_back { 2 } else { 3 });
        }
    }

    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("SerialTool.exe"));
    let exe_dir = exe_path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut roots = StorageRoots::resolve_for_exe_dir(&exe_dir);
    if let Some(cfg_override) = custom_config_dir {
        let _ = std::fs::create_dir_all(&cfg_override);
        roots.config_dir = cfg_override;
    }

    // 2. Initialize AppLogger & CrashLogger (panic hook + Win32 SEH + 5s UI watchdog)
    let app_log = Some(Arc::new(AppLogger::open(roots.logs_dir.join("app"))));
    let crash_dir = install_crash_logger(&roots.logs_dir, release_label);
    let ui_heartbeat = UiHeartbeat::new();
    let _watchdog = spawn_ui_watchdog(
        crash_dir.clone(),
        ui_heartbeat.clone(),
        Duration::from_millis(WATCHDOG_POLL_MS),
        Duration::from_millis(SLEEP_JUMP_THRESHOLD_MS),
        CONSECUTIVE_MISSED_THRESHOLD,
    );
    if let Some(ref log) = app_log {
        log.info(&format!(
            "Serial Tool v{} starting (sha={})",
            release_label,
            env!("SERIALTOOL_GIT_SHA")
        ));
    }

    // 3. Recover any prior interrupted mid-swap on normal launch, or begin new upgrade snapshot!
    if startup_args.updated_from.is_none()
        && let Ok(true) = recover_interrupted_upgrade(&exe_path, &roots.config_dir)
        && let Some(ref log) = app_log
    {
        log.warn("检测到上次未完成的更新事务，已幂等恢复配置快照与旧版文件", None);
    }
    let migration_guard = MigrationGuard::begin_if_upgraded(
        &exe_path,
        &roots.config_dir,
        release_label,
        &startup_args,
    )
    .ok()
    .flatten();

    // 4. Fault-injection hook for pre-first-frame failure recovery rehearsal
    if startup_args.simulate_pre_first_frame_fail {
        eprintln!(
            "SIMULATED_PRE_FIRST_FRAME_FAILURE: exiting before graphics init; config & .old backup remain untouched."
        );
        std::process::exit(42);
    }

    let native_options = eframe::NativeOptions {
        viewport: app_viewport()
            // The main HWND handles WM_DROPFILES, which retains the actual release point.
            .with_drag_and_drop(false)
            .with_title(format!("Serial Tool v{release_label}"))
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([960.0, 620.0])
            .with_decorations(false),
        #[cfg(all(feature = "wgpu-renderer", not(feature = "glow-renderer")))]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(feature = "glow-renderer")]
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let (qa_dir, qa_m3_mode, qa_anim_mode, qa_connect_abort_mode) =
        if let Some(ca) = qa_connect_abort_dir {
            (Some(ca), false, false, true)
        } else if let Some(anim) = qa_anim_screenshots_dir {
            (Some(anim), false, true, false)
        } else if let Some(m3) = qa_m3_screenshots_dir {
            (Some(m3), true, false, false)
        } else {
            (qa_screenshots_dir, false, false, false)
        };

    let launch_opts = AppLaunchOptions {
        roots: roots.clone(),
        startup_args,
        migration_guard,
        qa_screenshots_dir: qa_dir,
        qa_m3_mode,
        qa_anim_mode,
        qa_connect_abort_mode,
        app_log,
        crash_dir,
        ui_heartbeat,
    };

    let run_res = eframe::run_native(
        "Serial Tool",
        native_options,
        Box::new(move |cc| Ok(Box::new(SerialToolApp::new(cc, process_start, launch_opts)))),
    );

    if let Err(err) = run_res {
        let log_path = roots.logs_dir.join("startup_renderer_error.log");
        let _ = std::fs::create_dir_all(&roots.logs_dir);
        let msg = format!(
            "图形渲染器初始化失败：{err}\n请检查显卡驱动或尝试切换渲染后端；用户配置目录未改动：{}\n",
            roots.config_dir.display()
        );
        let _ = std::fs::write(&log_path, &msg);
        eprintln!("{msg}");
        std::process::exit(11);
    }
}
