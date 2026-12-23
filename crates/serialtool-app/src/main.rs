#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod terminal_widget;

use std::path::PathBuf;
use std::time::Instant;

use serialtool_platform::paths::StorageRoots;
use serialtool_platform::self_update::{MigrationGuard, parse_startup_args, run_update_helper};

use crate::app::SerialToolSpikeApp;

fn main() {
    let process_start = Instant::now();
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let startup_args = parse_startup_args(&raw_args);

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
    let roots = StorageRoots::resolve_for_exe_dir(&exe_dir);

    // 2. Begin upgrade transaction & private config snapshot BEFORE graphics or config writes!
    let migration_guard = MigrationGuard::begin_if_upgraded(
        &exe_path,
        &roots.config_dir,
        env!("CARGO_PKG_VERSION"),
        &startup_args,
    )
    .ok()
    .flatten();

    // 3. Fault-injection hook for pre-first-frame failure recovery rehearsal
    if startup_args.simulate_pre_first_frame_fail {
        eprintln!(
            "SIMULATED_PRE_FIRST_FRAME_FAILURE: exiting before graphics init; config & .old backup remain untouched."
        );
        std::process::exit(42);
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Serial Tool v{} Spike", env!("CARGO_PKG_VERSION")))
            .with_inner_size([1160.0, 700.0])
            .with_min_inner_size([860.0, 560.0])
            .with_decorations(false),
        #[cfg(all(feature = "wgpu-renderer", not(feature = "glow-renderer")))]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(feature = "glow-renderer")]
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let run_res = eframe::run_native(
        "Serial Tool Spike",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(SerialToolSpikeApp::new(
                cc,
                process_start,
                startup_args,
                migration_guard,
            )))
        }),
    );

    if let Err(err) = run_res {
        // Explicit renderer-unavailable recovery notice (Section 6.2 checklist #4)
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
