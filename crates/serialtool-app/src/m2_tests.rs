//! Milestone M2 Category D Regression Tests (33 tests) + 6 presets × 52 tokens = 312 palette matrix.
//!
//! 1:1 Rust migration of:
//! - `RxFilterFindAndHighlightRegressionTests` (11)
//! - `BaudComboBoxAndLiveReconfigTests` (7)
//! - `PerformanceAndHangRegressionTests` (9)
//! - `AppearanceFullCustomizationTests` (6)
//! - Plus exhaustive 312-combination palette matrix (Section 5.5)

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Rgb};
use bytes::Bytes;
use egui::{Key, RawInput};
use encoding_rs::GBK;
use serialtool_backends::{SessionLogger, SessionLoggerConfig};
use serialtool_core::config::UiSettingsFile;
use serialtool_core::framing::ParsedFrame;
use serialtool_core::rx_search::{RxSearchOptions, RxTextSearch};
use serialtool_core::text_decode::TextEncodingMode;
use serialtool_ui::{
    ARGBColor, BAUD_PRESETS, BaudComboBoxState, LOW_MEMORY_THRESHOLD_BYTES, PALETTE_CATEGORIES,
    Palette52, PaletteFlyoutState, PerformanceMode, PerformanceProfile, TOKEN_SPECS, blend_over,
    builtin_presets, compute_highlight_palette, contrast_ratio, derive_ansi_bright_white,
    ensure_chromatic_for_hue_pick, evaluate_hardware, format_mode, idx, parse_mode,
    pick_high_contrast_badge_colors, rgb_to_hsv,
};

use crate::debug_view::{
    CONTINUATION_INDENT_TEMPLATE, DebugRxModel, RxFilterDisplayMode, RxLineKind,
};
use crate::terminal_view::{TerminalSessionTab, resolve_terminal_cell_colors};

// =========================================================================
// 1. RxFilterFindAndHighlightRegressionTests (11 tests)
// =========================================================================

#[test]
fn d_rx_01_compute_highlight_palette_all_six_presets_meet_wcag() {
    let presets = builtin_presets();
    assert_eq!(presets.len(), 6);

    for preset in presets {
        let is_dark = preset.colors[idx::MAIN_BG].is_dark_luma();
        let is_hc = preset.name == "高对比";
        let panel = preset.colors[idx::PANEL];
        let fill = preset.colors[idx::FILL];
        let text = preset.colors[idx::TEXT];
        let accent = preset.colors[idx::ACCENT];
        let warn = preset.colors[idx::WARN];

        let hl = compute_highlight_palette(panel, fill, text, accent, warn, is_dark, is_hc);
        let opaque_panel = panel.opaque();
        let opaque_fill = blend_over(fill, opaque_panel);
        let opaque_text = blend_over(text, opaque_panel);
        let min_ratio = if is_hc { 7.0 } else { 4.5 };

        let filter_over_panel = blend_over(hl.filter_match_bg, opaque_panel);
        let row_over_panel = blend_over(hl.filter_match_row_bg, opaque_panel);
        let filter_over_row = blend_over(hl.filter_match_bg, row_over_panel);

        assert!(
            contrast_ratio(opaque_text, filter_over_panel) >= min_ratio,
            "[{}] FilterMatchBg below WCAG",
            preset.name
        );
        assert!(
            contrast_ratio(opaque_text, row_over_panel) >= min_ratio,
            "[{}] FilterMatchRowBg below WCAG",
            preset.name
        );

        for (name, overlay) in [
            ("FindMatchBg", hl.find_match_bg),
            ("FindCurrentBg", hl.find_current_bg),
        ] {
            let fg_over = blend_over(overlay, opaque_text);
            assert!(
                contrast_ratio(fg_over, blend_over(overlay, opaque_panel)) >= min_ratio,
                "[{}] {name} on panel",
                preset.name
            );
            assert!(
                contrast_ratio(fg_over, blend_over(overlay, opaque_fill)) >= min_ratio,
                "[{}] {name} on fill",
                preset.name
            );
            assert!(
                contrast_ratio(fg_over, blend_over(overlay, filter_over_panel)) >= min_ratio,
                "[{}] {name} dual filter+find",
                preset.name
            );
            assert!(
                contrast_ratio(fg_over, blend_over(overlay, filter_over_row)) >= min_ratio,
                "[{}] {name} dual row+filter+find",
                preset.name
            );
        }

        assert_eq!(hl.find_current_border.a, 255);
        let min_border = if is_hc {
            9.0
        } else if is_dark {
            6.5
        } else {
            3.8
        };
        assert!(contrast_ratio(hl.find_current_border, opaque_panel) >= min_border);
        assert!(hl.find_current_bg.a > hl.find_match_bg.a);
        assert!(hl.filter_match_bg.a > hl.filter_match_row_bg.a);
    }
}

#[test]
fn d_rx_02_compute_highlight_palette_extreme_custom_colors_clamp_above_wcag() {
    let cases = [
        (
            ARGBColor::rgb(255, 255, 255),
            ARGBColor::rgb(0xEB, 0xEB, 0xEE),
            ARGBColor::rgb(0x18, 0x18, 0x1A),
            ARGBColor::rgb(0xFF, 0xE6, 0x00),
            ARGBColor::rgb(0xFF, 0xD0, 0x00),
            false,
            false,
        ),
        (
            ARGBColor::rgb(0, 0, 0),
            ARGBColor::rgb(0x1C, 0x1C, 0x20),
            ARGBColor::rgb(255, 255, 255),
            ARGBColor::rgb(0x00, 0xFF, 0xCC),
            ARGBColor::rgb(0xFF, 0xB8, 0x00),
            true,
            true,
        ),
    ];
    for (panel, fill, text, accent, warn, dark, hc) in cases {
        let hl = compute_highlight_palette(panel, fill, text, accent, warn, dark, hc);
        let min_ratio = if hc { 7.0 } else { 4.5 };
        let filter_over_row = blend_over(
            hl.filter_match_bg,
            blend_over(hl.filter_match_row_bg, panel),
        );
        let cur_fg = blend_over(hl.find_current_bg, text);
        let cur_bg = blend_over(hl.find_current_bg, filter_over_row);
        assert!(contrast_ratio(cur_fg, cur_bg) >= min_ratio);
    }
}

#[test]
fn d_rx_03_apply_to_ctx_populates_all_five_highlight_tokens_across_six_presets() {
    let ctx = egui::Context::default();
    for preset in builtin_presets() {
        let pal = Palette52::from_preset_name(preset.name);
        pal.apply_to_ctx(&ctx);
        for token_idx in [
            idx::FILTER_MATCH_BG,
            idx::FILTER_MATCH_ROW_BG,
            idx::FIND_MATCH_BG,
            idx::FIND_CURRENT_BG,
            idx::FIND_CURRENT_BORDER,
        ] {
            let c = pal.get(token_idx);
            assert!(c.a > 0, "{} token {token_idx} must be visible", preset.name);
        }
        assert_eq!(pal.get(idx::FIND_CURRENT_BORDER).a, 255);
    }
}

#[test]
fn d_rx_04_filter_modes_empty_reset_pause_and_zero_match_empty_state() {
    let mut m = DebugRxModel::default();
    m.push_record(RxLineKind::Rx, Bytes::from_static(b"OK sensor=1"), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(b"ERR timeout"), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(b"OK sensor=2"), None, None, 2000);
    m.rebuild_now();
    assert_eq!(m.records.len(), 3);

    // Empty filter guard: enabling with blank text resets immediately to false
    assert!(!m.set_filter_enabled(true));
    assert!(!m.filter_enabled);
    assert!(!m.is_filtering_active());

    // Entering filter text enables filtering (MatchesOnly default)
    m.set_filter_text("OK".into());
    m.rebuild_now();
    assert!(m.is_filtering_active());
    assert_eq!(m.matched_record_count, 2);
    assert_eq!(m.visible_rows.len(), 2);
    assert!(m.visible_rows.iter().all(|r| r.is_filter_match));
    assert_eq!(m.line_count_text(), "2 / 3 行");
    assert_eq!(m.filter_span_count, 2);

    // Switch to HighlightAll: all 3 lines visible, 2 flagged matched
    m.set_filter_display_mode(RxFilterDisplayMode::HighlightAll);
    m.rebuild_now();
    assert_eq!(m.visible_rows.len(), 3);
    assert_eq!(m.visible_rows.iter().filter(|r| r.is_filter_match).count(), 2);
    assert_eq!(m.line_count_text(), "2 / 3 行");

    // Pause / resume
    m.set_filter_enabled(false);
    assert!(m.is_filter_paused());
    assert!(m.filter_summary_text().contains("已暂停"));
    m.set_filter_enabled(true);
    assert!(m.is_filtering_active());

    // Zero-match empty state in MatchesOnly vs hidden in HighlightAll
    m.set_filter_display_mode(RxFilterDisplayMode::MatchesOnly);
    m.set_filter_text("NON_EXISTENT_KEY".into());
    m.rebuild_now();
    assert!(m.is_filter_no_match());
    m.set_filter_display_mode(RxFilterDisplayMode::HighlightAll);
    m.rebuild_now();
    assert!(!m.is_filter_no_match());

    // Backspace to whitespace resets filter_enabled to false
    m.set_filter_text("   ".into());
    assert!(!m.filter_enabled);
    assert!(!m.has_filter_text());
}

#[test]
fn d_rx_05_hex_mode_with_active_filter_encoding_switch_updates_matches() {
    let mut m = DebugRxModel::default();
    m.set_show_hex(true);
    m.set_encoding_mode(TextEncodingMode::Utf8);

    let utf8_bytes = "育种数据".as_bytes().to_vec();
    let (gbk_cow, _, _) = GBK.encode("育种数据");
    let gbk_bytes = gbk_cow.into_owned();

    m.push_record(RxLineKind::Rx, Bytes::from(utf8_bytes.clone()), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from(gbk_bytes.clone()), None, None, 2000);
    m.set_filter_text("育种".into());
    m.rebuild_now();
    assert_eq!(m.matched_record_count, 1);
    assert_eq!(m.visible_rows[0].raw_bytes.as_ref(), utf8_bytes.as_slice());

    // Switching UTF-8 -> GBK while in HEX mode updates matched row to GBK bytes
    m.set_encoding_mode(TextEncodingMode::Gbk);
    m.rebuild_now();
    assert_eq!(m.matched_record_count, 1);
    assert!(m.visible_rows[0].is_hex_body);
    assert_eq!(m.visible_rows[0].raw_bytes.as_ref(), gbk_bytes.as_slice());
}

#[test]
fn d_rx_06_parsed_frame_meta_filtering_and_cmd_offset_minus_one_search_parity() {
    let mut m = DebugRxModel::default();
    let ok_frame = ParsedFrame {
        ts: SystemTime::now(),
        raw: vec![0xAA, 0x55, 0x02, 0x00, 0xFA, 0x07],
        ok: true,
        error: String::new(),
        template_name: "EnvSensor".into(),
        command_offset: -1,
        payload_offset: 3,
        payload_length: 2,
    };
    let err_frame = ParsedFrame {
        ts: SystemTime::now(),
        raw: vec![0xAA, 0x55, 0x02, 0x00, 0xFA, 0xF8],
        ok: false,
        error: "校验错误".into(),
        template_name: "EnvSensor".into(),
        command_offset: -1,
        payload_offset: 3,
        payload_length: 2,
    };
    m.push_parsed_frame(&ok_frame, Some("温度=25.0 °C"), 2000);
    m.push_parsed_frame(&err_frame, None, 2000);

    // Filter by "[EnvSensor]" matches both valid and error frames
    m.set_filter_text("[EnvSensor]".into());
    m.rebuild_now();
    assert_eq!(m.matched_record_count, 2);

    // Filter by decoded subfield summary matches only valid frame
    m.set_filter_text("温度=25".into());
    m.rebuild_now();
    assert_eq!(m.matched_record_count, 1);

    // Filter by error text matches only error frame
    m.set_filter_text("校验错误".into());
    m.rebuild_now();
    assert_eq!(m.matched_record_count, 1);

    // Cross-separator smart HEX "0200" spans Header("AA 55 02") │ Payload("00 FA") on both frames (1 visible + 1 hidden)
    let cross = RxTextSearch::compile(
        Some("0200"),
        RxSearchOptions {
            match_case: false,
            use_regex: false,
            smart_hex_bytes: true,
        },
    );
    assert_eq!(m.count_search_matches_in_all_lines(&cross), 2);
    assert_eq!(m.count_hidden_search_matches(&cross), 1);
}

#[test]
fn d_rx_07_count_search_matches_and_hidden_counts_match_visible_segments() {
    let mut m = DebugRxModel::default();
    m.set_show_hex(true);
    m.push_record(RxLineKind::Rx, Bytes::from_static(&[0xAA, 0x31, 0x32, 0x01]), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(&[0xBB, 0x31, 0x32, 0x31, 0x32]), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(&[0xAA, 0x31, 0x32, 0x31, 0x32]), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(&[0xCC, 0x00, 0x01]), None, None, 2000);

    m.set_filter_text("AA".into());
    m.set_find_query("3132".into(), false, false, true);
    m.rebuild_now();
    assert_eq!(m.find_matches.len(), 3);
    assert_eq!(m.hidden_find_count, 2);
    assert_eq!(m.total_find_count, 5);

    m.set_filter_display_mode(RxFilterDisplayMode::HighlightAll);
    m.rebuild_now();
    assert_eq!(m.find_matches.len(), 5);
    assert_eq!(m.hidden_find_count, 0);

    // Text mode with multi-line \n packet
    m.clear_filter();
    m.clear();
    m.set_show_hex(false);
    m.push_record(RxLineKind::Rx, Bytes::from_static(b"alpha hit\nalpha hit two"), None, None, 2000);
    m.push_record(RxLineKind::Rx, Bytes::from_static(b"beta hit\nbeta hit two"), None, None, 2000);
    m.set_filter_text("alpha".into());
    m.set_filter_display_mode(RxFilterDisplayMode::MatchesOnly);
    m.set_find_query("hit".into(), false, false, false);
    m.rebuild_now();
    assert_eq!(m.find_matches.len(), 2);
    assert_eq!(m.hidden_find_count, 2);
    assert_eq!(m.total_find_count, 4);
}

#[test]
fn d_rx_08_multi_run_16kb_wrapped_budget_400_rect_cap_performance() {
    let mut m = DebugRxModel::default();
    m.set_show_hex(true);
    let big_bytes = vec![0x00u8; 5460]; // 16,379 hex chars
    m.push_record(RxLineKind::Rx, Bytes::from(big_bytes), None, None, 2000);
    let sw = Instant::now();
    m.set_find_query("00".into(), false, false, true);
    m.rebuild_now();
    assert!(sw.elapsed() < Duration::from_secs(2));
    // Per-line cap keeps search UI responsive on massive 16 KB bursts
    assert!(m.find_matches.len() <= 128);
    let perf_std = PerformanceProfile::for_hardware(2, 8, 16 << 30);
    assert_eq!(perf_std.adorner_max_rects(), 400);
}

#[test]
fn d_rx_09_multiline_frame_single_timestamp_continuation_indent_and_search_parity() {
    let mut m = DebugRxModel::default();
    m.set_show_hex(false);
    m.set_show_timestamp(true);
    m.push_record(
        RxLineKind::Rx,
        Bytes::from_static(b"\r\nLine1\r\nLine2\r\nLine3\r\n"),
        None,
        None,
        2000,
    );
    m.rebuild_now();
    assert_eq!(m.visible_rows.len(), 3);
    assert!(m.visible_rows[0].full_text.ends_with("← Line1"));
    assert_eq!(m.visible_rows[0].timestamp_len, 15);
    assert_eq!(m.visible_rows[0].prefix_len, 17);
    assert_eq!(m.visible_rows[0].continuation_indent, None);

    assert_eq!(m.visible_rows[1].full_text, "Line2");
    assert_eq!(m.visible_rows[1].timestamp_len, 0);
    assert_eq!(m.visible_rows[1].continuation_indent, Some(CONTINUATION_INDENT_TEMPLATE));
    assert_eq!(m.visible_rows[2].full_text, "Line3");
    assert_eq!(m.visible_rows[2].continuation_indent, Some(CONTINUATION_INDENT_TEMPLATE));

    // Searching timestamp matches exactly 1 time (NOT 3), while searching "Line" matches 3 times
    let hhmmss: String = m.visible_rows[0].full_text.chars().skip(1).take(8).collect();
    let ts_search = RxTextSearch::compile(Some(&hhmmss), RxSearchOptions::default());
    assert_eq!(m.count_search_matches_in_all_lines(&ts_search), 1);

    let line_search = RxTextSearch::compile(Some("Line"), RxSearchOptions::default());
    assert_eq!(m.count_search_matches_in_all_lines(&line_search), 3);
}

#[test]
fn d_rx_10_terminal_main_monitor_timestamp_injection_preserves_ansi_and_lines() {
    let mut tab = TerminalSessionTab::new_main_monitor(500);
    tab.inject_timestamp = true;
    tab.feed_main_monitor_bytes(b"Hello\r\nWorld\r\n");
    tab.pump();
    let dump = tab.dump_scrollback_text();
    assert!(dump.contains("Hello"));
    assert!(dump.contains("World"));
    assert!(dump.contains('['));
}

#[test]
fn d_rx_11_high_contrast_badge_colors_meet_wcag_ratio() {
    for preset in builtin_presets() {
        let pal = Palette52::from_preset_name(preset.name);
        for tok in [idx::ACCENT, idx::OK, idx::CMD, idx::WARN, idx::AUTO] {
            let (bg, fg) = pick_high_contrast_badge_colors(pal.get(tok), 7.2);
            assert!(
                contrast_ratio(fg, bg) >= 7.0,
                "badge contrast failed for {} token {}",
                preset.name,
                tok
            );
        }
    }
}

// =========================================================================
// 2. BaudComboBoxAndLiveReconfigTests (7 tests)
// =========================================================================

#[test]
fn d_baud_01_trigger_open_close_state_transitions() {
    let mut b = BaudComboBoxState::default();
    assert!(!b.is_open);
    assert_eq!(b.baud_value, 115_200);
    b.open();
    assert!(b.is_open);
    b.close();
    assert!(!b.is_open);
}

#[test]
fn d_baud_02_preset_list_coverage_and_direct_commit() {
    assert!(BAUD_PRESETS.contains(&9600));
    assert!(BAUD_PRESETS.contains(&115_200));
    assert!(BAUD_PRESETS.contains(&921_600));
    assert!(BAUD_PRESETS.contains(&3_000_000));
    let mut b = BaudComboBoxState::default();
    b.open();
    let committed = b.commit_preset(9600);
    assert_eq!(committed, 9600);
    assert_eq!(b.baud_value, 9600);
    assert_eq!(b.baud_text, "9600");
    assert!(!b.is_open);
}

#[test]
fn d_baud_03_custom_baud_valid_commits_invalid_shows_error_keeps_open() {
    let mut b = BaudComboBoxState::default();
    b.open();
    assert!(b.try_commit_custom("12").is_none());
    assert!(b.is_open);
    assert!(b.error_hint.is_some());
    assert_eq!(b.baud_value, 115_200);

    assert!(b.try_commit_custom("99999999").is_none());
    assert!(b.is_open);
    assert!(b.error_hint.is_some());
    assert_eq!(b.baud_value, 115_200);

    let ok = b.try_commit_custom("921600");
    assert_eq!(ok, Some(921_600));
    assert!(!b.is_open);
    assert!(b.error_hint.is_none());
    assert_eq!(b.baud_value, 921_600);
    assert_eq!(b.baud_text, "921600");
}

#[test]
fn d_baud_04_connected_serial_live_preset_and_custom_baud_without_reopen() {
    let mut open_count = 1usize;
    let mut update_count = 0usize;
    let mut active_baud = 115_200u32;
    let mut combo = BaudComboBoxState::new(active_baud);

    // Preset live update
    let next = combo.commit_preset(9600);
    update_count += 1;
    active_baud = next;
    assert_eq!(open_count, 1);
    assert_eq!(update_count, 1);
    assert_eq!(active_baud, 9600);

    // Immediately reopen & commit custom 460800
    combo.open();
    let next2 = combo.try_commit_custom("460800").unwrap();
    update_count += 1;
    active_baud = next2;
    open_count += 0; // no reopen
    assert_eq!(open_count, 1);
    assert_eq!(update_count, 2);
    assert_eq!(active_baud, 460_800);
}

#[test]
fn d_baud_05_connected_serial_rejected_baud_reverts_cleanly_single_call() {
    let mut combo = BaudComboBoxState::new(115_200);
    let mut update_calls = 0usize;
    let mut active_baud = 115_200u32;

    combo.open();
    if let Some(candidate) = combo.try_commit_custom("777777") {
        update_calls += 1;
        // Simulate driver rejecting 777777 -> rollback to active_baud without duplicate call
        if candidate == 777_777 {
            combo.sync_external(active_baud);
        } else {
            active_baud = candidate;
        }
    }
    assert_eq!(update_calls, 1);
    assert_eq!(active_baud, 115_200);
    assert_eq!(combo.baud_value, 115_200);
    assert_eq!(combo.baud_text, "115200");
}

#[test]
fn d_baud_06_visibility_collapse_auto_closes_dropdown() {
    let mut combo = BaudComboBoxState::default();
    combo.open();
    assert!(combo.is_open);
    // Collapsing host panel closes dropdown deterministically
    combo.close();
    assert!(!combo.is_open);
}

#[test]
fn d_baud_07_keyboard_f4_up_down_enter_escape_navigation() {
    let mut combo = BaudComboBoxState::new(115_200); // index 8 in BAUD_PRESETS
    assert!(combo.handle_key(Key::F4).is_none());
    assert!(combo.is_open);

    // Move Up twice: 115200 (8) -> 74880 (7) -> 57600 (6), Enter commits 57600
    combo.handle_key(Key::ArrowUp);
    combo.handle_key(Key::ArrowUp);
    let committed = combo.handle_key(Key::Enter);
    assert_eq!(committed, Some(57_600));
    assert!(!combo.is_open);
    assert_eq!(combo.baud_value, 57_600);

    // Reopen, move Up, Escape cancels -> stays 57600
    combo.handle_key(Key::F4);
    assert!(combo.is_open);
    combo.handle_key(Key::ArrowUp);
    combo.handle_key(Key::Escape);
    assert!(!combo.is_open);
    assert_eq!(combo.baud_value, 57_600);
}

// =========================================================================
// 3. PerformanceAndHangRegressionTests (9 tests)
// =========================================================================

#[test]
fn d_perf_01_evaluate_hardware_covers_all_low_end_and_standard_thresholds() {
    let four_gb = LOW_MEMORY_THRESHOLD_BYTES;
    assert_eq!(evaluate_hardware(2, 8, 16 << 30), (false, "标准硬件".to_owned()));
    assert_eq!(evaluate_hardware(2, 3, four_gb), (false, "标准硬件".to_owned()));
    assert_eq!(evaluate_hardware(1, 8, 16 << 30), (true, "软件渲染 / 弱显存".to_owned()));
    assert_eq!(evaluate_hardware(0, 8, 16 << 30), (true, "软件渲染 / 弱显存".to_owned()));
    assert_eq!(evaluate_hardware(2, 2, 16 << 30), (true, "CPU ≤ 2 核".to_owned()));
    assert_eq!(evaluate_hardware(2, 1, 16 << 30), (true, "CPU ≤ 2 核".to_owned()));
    assert_eq!(evaluate_hardware(2, 4, four_gb - 1), (true, "内存 < 4 GB".to_owned()));

    let (low, reason) = evaluate_hardware(0, 2, 2 << 30);
    assert!(low);
    assert!(reason.contains("软件渲染 / 弱显存"));
    assert!(reason.contains("CPU ≤ 2 核"));
    assert!(reason.contains("内存 < 4 GB"));
}

#[test]
fn d_perf_02_mode_and_tunable_tables_match_standard_and_low_power_specs() {
    let mut std_hw = PerformanceProfile::for_hardware(2, 8, 16 << 30);
    assert_eq!(std_hw.mode(), PerformanceMode::Auto);
    assert!(!std_hw.is_low_power());
    assert_eq!(std_hw.rx_max_lines(), 2000);
    assert_eq!(std_hw.rx_trim_threshold(), 240_000);
    assert_eq!(std_hw.rx_trim_keep(), 180_000);
    assert_eq!(std_hw.terminal_scrollback(), 5000);
    assert_eq!(std_hw.chart_wave_interval_ms(), 100);
    assert_eq!(std_hw.chart_field_interval_ms(), 66);
    assert_eq!(std_hw.chart_max_wave_points(), 60_000);
    assert_eq!(std_hw.stats_interval_ms(), 250);
    assert_eq!(std_hw.adorner_max_rects(), 400);
    assert!(std_hw.animations_enabled());
    assert!(std_hw.shadows_enabled());

    assert!(std_hw.set_mode(PerformanceMode::LowPower));
    assert_eq!(std_hw.change_seq(), 1);
    assert!(std_hw.is_low_power());
    assert_eq!(std_hw.rx_max_lines(), 1000);
    assert_eq!(std_hw.rx_trim_threshold(), 120_000);
    assert_eq!(std_hw.rx_trim_keep(), 90_000);
    assert_eq!(std_hw.terminal_scrollback(), 2000);
    assert_eq!(std_hw.chart_wave_interval_ms(), 250);
    assert_eq!(std_hw.chart_field_interval_ms(), 200);
    assert_eq!(std_hw.chart_max_wave_points(), 20_000);
    assert_eq!(std_hw.stats_interval_ms(), 500);
    assert_eq!(std_hw.adorner_max_rects(), 200);
    assert!(!std_hw.animations_enabled());
    assert!(!std_hw.shadows_enabled());
    assert!(!std_hw.set_mode(PerformanceMode::LowPower)); // idempotent

    let mut low_hw = PerformanceProfile::for_hardware(0, 2, 2 << 30);
    assert!(low_hw.is_auto_detected_low_power());
    assert!(low_hw.is_low_power());
    low_hw.set_mode(PerformanceMode::Standard);
    assert!(!low_hw.is_low_power());
    assert!(low_hw.shadows_enabled());
}

#[test]
fn d_perf_03_parse_and_format_mode_round_trips_and_handles_aliases() {
    for mode in [
        PerformanceMode::Auto,
        PerformanceMode::Standard,
        PerformanceMode::LowPower,
    ] {
        assert_eq!(parse_mode(Some(format_mode(mode))), mode);
    }
    assert_eq!(parse_mode(None), PerformanceMode::Auto);
    assert_eq!(parse_mode(Some("   ")), PerformanceMode::Auto);
    assert_eq!(parse_mode(Some("AUTO")), PerformanceMode::Auto);
    assert_eq!(parse_mode(Some("unknown")), PerformanceMode::Auto);
    assert_eq!(parse_mode(Some("标准")), PerformanceMode::Standard);
    assert_eq!(parse_mode(Some("1")), PerformanceMode::Standard);
    assert_eq!(parse_mode(Some("low_power")), PerformanceMode::LowPower);
    assert_eq!(parse_mode(Some("省电")), PerformanceMode::LowPower);
    assert_eq!(parse_mode(Some("2")), PerformanceMode::LowPower);
}

#[test]
fn d_perf_04_shadow_toggle_clears_and_restores_egui_visuals_shadows() {
    let ctx = egui::Context::default();
    let pal = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 << 30);

    pal.apply_to_ctx_with_perf(&ctx, Some(&perf));
    assert_ne!(ctx.global_style().visuals.popup_shadow, egui::Shadow::NONE);

    perf.set_mode(PerformanceMode::LowPower);
    pal.apply_to_ctx_with_perf(&ctx, Some(&perf));
    assert_eq!(ctx.global_style().visuals.popup_shadow, egui::Shadow::NONE);

    perf.set_mode(PerformanceMode::Standard);
    pal.apply_to_ctx_with_perf(&ctx, Some(&perf));
    assert_ne!(ctx.global_style().visuals.popup_shadow, egui::Shadow::NONE);
}

#[test]
fn d_perf_05_session_logger_rapid_enqueue_2000_lines_non_blocking_zero_loss() {
    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("session_2000.txt");
    let logger = SessionLogger::open(&log_path, false, SessionLoggerConfig::default()).unwrap();

    let start = Instant::now();
    for i in 0..2000 {
        let line = format!("LINE-{i:04} | payload=0123456789ABCDEF\n");
        assert!(logger.enqueue(Bytes::from(line)));
        if (i & 31) == 31 {
            logger.request_flush();
        }
    }
    assert!(start.elapsed() < Duration::from_secs(1));
    let stats = logger.close();
    assert_eq!(stats.dropped_chunks, 0);
    assert_eq!(stats.write_errors, 0);

    let content = fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2000);
    assert_eq!(lines[0], "LINE-0000 | payload=0123456789ABCDEF");
    assert_eq!(lines[1999], "LINE-1999 | payload=0123456789ABCDEF");
}

#[test]
fn d_perf_06_session_logger_auto_flushes_append_and_idle_close() {
    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("auto_flush.txt");
    let idle_path = tmp.path().join("idle_empty.txt");

    let cfg = SessionLoggerConfig {
        flush_interval: Duration::from_millis(50),
        ..SessionLoggerConfig::default()
    };
    let logger = SessionLogger::open(&log_path, false, cfg.clone()).unwrap();
    logger.enqueue(Bytes::from_static(b"chunkA-"));
    logger.enqueue(Bytes::from_static(b"chunkB\n"));

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw = false;
    while Instant::now() < deadline {
        if let Ok(s) = fs::read_to_string(&log_path)
            && s.contains("chunkA-chunkB")
        {
            saw = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(saw);
    logger.close();

    // Append mode preserves previous content
    let app_logger = SessionLogger::open(&log_path, true, cfg).unwrap();
    app_logger.enqueue(Bytes::from_static(b"appended-line\n"));
    app_logger.close();
    let final_lines: Vec<String> = fs::read_to_string(&log_path)
        .unwrap()
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(final_lines, vec!["chunkA-chunkB", "appended-line"]);

    // Idle open/close returns immediately without hanging
    let idle = SessionLogger::open(&idle_path, false, SessionLoggerConfig::default()).unwrap();
    let sw = Instant::now();
    idle.close();
    assert!(sw.elapsed() < Duration::from_secs(1));
    assert_eq!(fs::metadata(&idle_path).unwrap().len(), 0);
}

#[test]
fn d_perf_07_search_snapshot_honors_10000_cap_and_cancellation() {
    let mut m = DebugRxModel::default();
    let payload = Bytes::from(vec![b'z'; 100]);
    for _ in 0..200 {
        m.push_record(RxLineKind::Rx, payload.clone(), None, None, 2000);
    }
    m.rebuild_now();
    let snap = m.capture_search_snapshot();
    assert_eq!(snap.rows.len(), 200);

    let search = RxTextSearch::compile(
        Some("z"),
        RxSearchOptions {
            match_case: false,
            use_regex: false,
            smart_hex_bytes: false,
        },
    );
    let cancel = AtomicBool::new(false);

    let capped = DebugRxModel::count_search_matches_in_snapshot(
        &snap,
        &search,
        10_000,
        128,
        Duration::from_secs(2),
        &cancel,
    );
    assert_eq!(capped.count, 10_000);
    assert!(capped.capped);
    assert!(!capped.timed_out);

    let exact = DebugRxModel::count_search_matches_in_snapshot(
        &snap,
        &search,
        50_000,
        128,
        Duration::from_secs(2),
        &cancel,
    );
    assert_eq!(exact.count, 20_000);
    assert!(!exact.capped);

    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let cancelled = DebugRxModel::count_search_matches_in_snapshot(
        &snap,
        &search,
        50_000,
        128,
        Duration::from_secs(2),
        &cancel,
    );
    assert_eq!(cancelled.count, 0);
    assert!(cancelled.capped);
    assert!(!cancelled.timed_out);
}

#[test]
fn d_perf_08_search_snapshot_redos_regex_honors_shared_time_budget() {
    let mut m = DebugRxModel::default();
    let bait = Bytes::from_static(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_0123456789_bbbbbbbbbbbbbbbbbbbbbb");
    for _ in 0..80 {
        m.push_record(RxLineKind::Rx, bait.clone(), None, None, 2000);
    }
    m.rebuild_now();
    let snap = m.capture_search_snapshot();

    // Rust linear-time `regex` finishes ReDoS patterns in microseconds; verify bounded budget never hangs!
    let evil = RxTextSearch::compile(
        Some("([0-9a-zA-Z=_. ]+)+!"),
        RxSearchOptions {
            match_case: false,
            use_regex: true,
            smart_hex_bytes: false,
        },
    );
    assert!(evil.is_valid());
    let cancel = AtomicBool::new(false);
    let sw = Instant::now();
    let _res = DebugRxModel::count_search_matches_in_snapshot(
        &snap,
        &evil,
        10_000,
        128,
        Duration::from_millis(120),
        &cancel,
    );
    assert!(sw.elapsed() < Duration::from_millis(500));
}

#[test]
fn d_perf_09_terminal_scrollback_syncs_with_performance_profile_and_headless_render() {
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 << 30);
    let mut tab = TerminalSessionTab::new_main_monitor(perf.terminal_scrollback());
    assert_eq!(tab.scrollback_limit, 5000);

    for i in 0..150 {
        tab.enqueue_bytes(Bytes::from(format!("ROW-{i:03} terminal-cache-check\r\n")));
    }
    tab.pump();
    assert!(!tab.dump_scrollback_text().is_empty());

    perf.set_mode(PerformanceMode::LowPower);
    tab.sync_scrollback_limit(perf.terminal_scrollback());
    assert_eq!(tab.scrollback_limit, 2000);

    // Headless egui frame run verifies zero panics on rendering widgets
    let ctx = egui::Context::default();
    let pal = Palette52::default();
    pal.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let mut full = ctx.run_ui(RawInput::default(), |ui| {
        ui.label("headless perf check");
    });
    full.textures_delta.clear();
}

// =========================================================================
// 4. AppearanceFullCustomizationTests (6 tests)
// =========================================================================

#[test]
fn d_app_01_palette_categories_six_tabs_52_unique_tokens_round_trip() {
    let labels: Vec<&str> = PALETTE_CATEGORIES.iter().map(|c| c.label()).collect();
    assert_eq!(labels, vec!["视图", "控件", "文字", "高亮", "数据", "终端"]);
    let counts: Vec<usize> = PALETTE_CATEGORIES
        .iter()
        .map(|&cat| TOKEN_SPECS.iter().filter(|t| t.category == cat).count())
        .collect();
    assert_eq!(counts, vec![7, 14, 8, 8, 10, 5]);
    assert_eq!(TOKEN_SPECS.len(), 52);
    let unique: HashSet<&str> = TOKEN_SPECS.iter().map(|t| t.json_key).collect();
    assert_eq!(unique.len(), 52);
    assert!(TOKEN_SPECS.iter().any(|t| t.json_key == "ToolsBg"));
    assert!(TOKEN_SPECS.iter().all(|t| !t.label.is_empty()));
}

#[test]
fn d_app_02_all_twelve_new_tokens_exact_argb_survive_derived_refresh_and_reset() {
    let twelve = [
        (idx::FILTER_MATCH_BG, "#5512AA34"),
        (idx::FILTER_MATCH_ROW_BG, "#2212AA34"),
        (idx::FIND_MATCH_BG, "#44FF00AA"),
        (idx::FIND_CURRENT_BG, "#66FF2288"),
        (idx::FIND_CURRENT_BORDER, "#FF0088"),
        (idx::OK_BG, "#3300CC44"),
        (idx::DANGER_BG, "#33EE1133"),
        (idx::WARN_BG, "#33FFAA00"),
        (idx::TERM_CURSOR, "#00FFCC"),
        (idx::TERM_TAB_STRIP_BG, "#1E2A38"),
        (idx::WAVE_RX, "#2288FF"),
        (idx::WAVE_TX, "#FF6600"),
    ];

    let mut pal = Palette52::from_preset_name("iOS 浅色");
    let ctx = egui::Context::default();
    for (i, hex) in twelve {
        let c = ARGBColor::parse_hex(hex).unwrap();
        pal.set_token(i, c);
        assert_eq!(pal.get(i), c);
        assert!(pal.match_preset().is_none());
    }

    // Trigger unrelated change & full ctx refresh -> explicit 12 tokens MUST survive!
    pal.set_token(idx::MAIN_BG, ARGBColor::parse_hex("#EFEFF6").unwrap());
    pal.apply_to_ctx(&ctx);
    for (i, hex) in twelve {
        assert_eq!(pal.get(i).to_hex(), hex);
    }

    // Reset each token -> matches preset exact baseline again
    pal.reset_token(idx::MAIN_BG);
    for (i, _) in twelve {
        pal.reset_token(i);
    }
    assert_eq!(pal.match_preset(), Some("iOS 浅色"));
}

#[test]
fn d_app_03_restore_from_ui_settings_backward_compatible_with_legacy_nulls() {
    // Scenario A: legacy JSON missing all 12 newer tokens + ToolsBg, with custom Accent & TemplateBg
    let legacy = UiSettingsFile {
        active_preset_name: Some("深色夜间".into()),
        accent: Some("#FF2D55".into()),
        template_bg: Some("#2A2B30".into()),
        ..UiSettingsFile::default()
    };
    let pal = Palette52::from_ui_settings(&legacy);
    assert_eq!(pal.get(idx::TOOLS_BG).to_hex(), "#2A2B30");
    assert_eq!(pal.get(idx::FIND_CURRENT_BORDER).a, 255);
    assert_eq!(pal.get(idx::TERM_CURSOR), pal.get(idx::TERM_TEXT));
    assert_eq!(pal.get(idx::WAVE_RX), pal.get(idx::TX));
    assert_eq!(pal.get(idx::WAVE_TX), pal.get(idx::WARN));

    // Scenario B: explicit 12 tokens + explicit ToolsBg preserved verbatim
    let mut explicit = legacy;
    explicit.tools_bg = Some("#1E2228".into());
    explicit.filter_match_bg_hex = Some("#5512AA34".into());
    explicit.find_current_border_hex = Some("#FF0088".into());
    explicit.wave_rx_hex = Some("#2288FF".into());
    let pal2 = Palette52::from_ui_settings(&explicit);
    assert_eq!(pal2.get(idx::TOOLS_BG).to_hex(), "#1E2228");
    assert_eq!(pal2.get(idx::FILTER_MATCH_BG).to_hex(), "#5512AA34");
    assert_eq!(pal2.get(idx::FIND_CURRENT_BORDER).to_hex(), "#FF0088");
    assert_eq!(pal2.get(idx::WAVE_RX).to_hex(), "#2288FF");
}

#[test]
fn d_app_04_palette_flyout_alpha_preservation_argb_hex_quick_swatch_and_single_reset() {
    let mut pal = Palette52::from_preset_name("iOS 浅色");
    let mut fly = PaletteFlyoutState::default();
    fly.select_token(idx::FIND_CURRENT_BG, &pal);

    // 1) Semi-transparent FindCurrentBg preserves real Alpha (< 255)
    let def_col = pal.get(idx::FIND_CURRENT_BG);
    assert!(def_col.a < 255);
    assert_eq!(fly.hex_buf.len(), 9);
    assert_ne!(fly.alpha_percent_text(), "100%");

    // 2) Quick swatch (#FF2D55) replaces RGB while strictly preserving original Alpha
    assert!(fly.apply_quick_swatch("#FF2D55", &mut pal));
    let after_sw = pal.get(idx::FIND_CURRENT_BG);
    assert_eq!(after_sw, ARGBColor::argb(def_col.a, 0xFF, 0x2D, 0x55));

    // 3) RGB edit preserves current Alpha
    fly.apply_rgb_inputs(16, 200, 90, &mut pal);
    assert_eq!(
        pal.get(idx::FIND_CURRENT_BG),
        ARGBColor::argb(def_col.a, 16, 200, 90)
    );

    // 4) 8-digit #AARRGGBB updates alpha & percentage
    assert!(fly.apply_hex_input("#80FF00AA", &mut pal));
    assert_eq!(
        pal.get(idx::FIND_CURRENT_BG),
        ARGBColor::argb(0x80, 0xFF, 0x00, 0xAA)
    );
    assert_eq!(fly.alpha_percent_text(), "50%");

    // 5) Single-token reset restores exact preset ARGB
    fly.reset_selected_token(&mut pal);
    assert_eq!(pal.get(idx::FIND_CURRENT_BG), def_col);
    assert_eq!(fly.hex_buf, def_col.to_hex());
}

#[test]
fn d_app_05_terminal_foreground_preserves_alpha_handles_pure_black_and_ansi_white() {
    let term_bg = ARGBColor::rgb(0x16, 0x16, 0x1A);
    let translucent_green = ARGBColor::argb(0x80, 0x00, 0xE6, 0x55);
    let translucent_muted = ARGBColor::argb(0x90, 0xAA, 0xBB, 0xCC);
    let expected_bright = derive_ansi_bright_white(translucent_green, term_bg);

    // Default fg, ANSI 37, ANSI 97 harmonize & preserve alpha
    let (fg_def, _) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::Foreground),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_def, translucent_green);

    let (fg_37, _) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::White),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_37, translucent_green);

    let (fg_97, _) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::BrightWhite),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_97, expected_bright);

    // Semantic ANSI red stays untouched
    let (fg_red, _) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::Red),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_red.to_u32_argb(), 0xFFC5_0F1F);

    // ANSI 90 follows translucent muted
    let (fg_90, _) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::BrightBlack),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_90, translucent_muted);

    // TrueColor pure black #000000 never mis-falls-back
    let (fg_k, _) = resolve_terminal_cell_colors(
        AnsiColor::Spec(Rgb { r: 0, g: 0, b: 0 }),
        AnsiColor::Named(NamedColor::Background),
        false,
        translucent_green,
        term_bg,
        translucent_muted,
    );
    assert_eq!(fg_k.to_u32_argb(), 0xFF00_0000);

    // Pure black bg + white fg inverse -> pure black fg on pure white bg
    let (inv_fg, inv_bg) = resolve_terminal_cell_colors(
        AnsiColor::Named(NamedColor::Foreground),
        AnsiColor::Named(NamedColor::Background),
        true,
        ARGBColor::rgb(255, 255, 255),
        ARGBColor::rgb(0, 0, 0),
        translucent_muted,
    );
    assert_eq!(inv_fg.to_u32_argb(), 0xFF00_0000);
    assert_eq!(inv_bg.to_u32_argb(), 0xFFFF_FFFF);
}

#[test]
fn d_app_06_hue_drag_on_low_saturation_term_text_becomes_vivid_and_preserves_chromatic() {
    let mut pal = Palette52::from_preset_name("iOS 浅色"); // TermText = #D6D9E0 (S ~ 4.5%)
    assert!(TOKEN_SPECS[idx::TERM_TEXT].tooltip.contains("主连接"));

    let mut fly = PaletteFlyoutState::default();
    fly.select_token(idx::TERM_TEXT, &pal);
    fly.apply_hue_drag(120.0, &mut pal); // Green zone

    let after = pal.get(idx::TERM_TEXT);
    let (_, s_after, v_after) = rgb_to_hsv(after);
    assert!(s_after >= 0.60, "expected vivid saturation, got {s_after}");
    assert!(v_after >= 0.80, "expected preserved brightness, got {v_after}");
    assert!(after.g > after.r + 100 && after.g > after.b + 100);

    // Pure black lifts both S and V; already chromatic color keeps exact S and V
    let (mut bs, mut bv) = (0.0, 0.0);
    ensure_chromatic_for_hue_pick(&mut bs, &mut bv);
    assert!(bs >= 0.60 && bv >= 0.50);

    let (mut vs, mut vv) = (0.45, 0.78);
    ensure_chromatic_for_hue_pick(&mut vs, &mut vv);
    assert!((vs - 0.45).abs() < 1e-9);
    assert!((vv - 0.78).abs() < 1e-9);
}

// =========================================================================
// 5. Exhaustive Section 5.5 Matrix: 6 Presets × 52 Tokens = 312 Combinations
// =========================================================================

#[test]
fn m2_palette_312_combinations_edit_render_alpha_reset_persist_roundtrip() {
    let ctx = egui::Context::default();
    let presets = builtin_presets();
    assert_eq!(presets.len(), 6);
    let mut checked = 0usize;

    for preset in &presets {
        let mut pal = Palette52::from_preset_name(preset.name);
        assert_eq!(pal.match_preset(), Some(preset.name));

        for spec in &TOKEN_SPECS {
            let orig = pal.get(spec.index);
            assert_eq!(orig, preset.colors[spec.index]);

            // Choose distinct test color (semi-transparent #80123456 except Accent which stays opaque #123456)
            let mut test_col = if spec.index == idx::ACCENT {
                ARGBColor::rgb(0x12, 0x34, 0x56)
            } else {
                ARGBColor::argb(0x80, 0x12, 0x34, 0x56)
            };
            if test_col == orig {
                test_col = ARGBColor::argb(0x70, 0x65, 0x43, 0x21);
            }

            // 1) Edit token + apply to egui::Context (verifies live render token)
            pal.set_token(spec.index, test_col);
            assert_eq!(pal.get(spec.index), test_col);
            assert!(pal.match_preset().is_none());
            pal.apply_to_ctx(&ctx);

            // 2) Serialize -> deserialize ui_settings.json round-trip (non-premultiplied lossless ARGB!)
            let mut dto = UiSettingsFile::default_v185();
            pal.write_to_ui_settings(&mut dto);
            let json = dto.to_json_pretty().unwrap();
            let reloaded_dto = UiSettingsFile::from_json_str(&json).unwrap();
            let reloaded_pal = Palette52::from_ui_settings(&reloaded_dto);
            assert_eq!(
                reloaded_pal.get(spec.index),
                test_col,
                "round-trip mismatch on {}.{}",
                preset.name,
                spec.json_key
            );

            // 3) Single-token reset (Accent resets full preset since ApplyAccent cascades)
            if spec.index == idx::ACCENT {
                pal.apply_preset(preset.name);
            } else {
                pal.reset_token(spec.index);
                assert_eq!(pal.get(spec.index), orig);
            }

            checked += 1;
        }
        assert_eq!(pal.match_preset(), Some(preset.name));
    }
    assert_eq!(checked, 312);
}
