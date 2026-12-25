//! Bidirectional v1.8.5 ↔ Rust v1.9.0 Config Compatibility Suite (22 tests: 2 per each of the 11 files).
//! Validates exact JSON casing, all 52 color tokens, `#AARRGGBB` transparency, unknown-field preservation,
//! out-of-range normalization, explicit `null` handling, missing keys, legacy aliases, and corrupt-item isolation.

use std::path::PathBuf;

use serialtool_core::config::{
    AutoReplyDto, FeedbackSettingsData, FieldPlotDto, KnownHostEntry, KnownHostResult,
    KnownHostsTable, RttLastUsedDto, SavedSessionDto, SendFrameDto, ToolsSettingsDto,
    UiSettingsFile, UpdateSettingsData, UpdateSourceMode, load_auto_replies_from_str,
    load_field_plots_from_str, load_frame_templates_from_str, load_known_hosts_from_str,
    load_rtt_last_from_str, load_send_frames_from_str, load_terminal_sessions_from_str,
    save_auto_replies_to_string, save_field_plots_to_string, save_frame_templates_to_string,
    save_known_hosts_to_string, save_rtt_last_to_string, save_send_frames_to_string,
    save_terminal_sessions_to_string,
};
use serialtool_core::framing::FrameTemplate;

fn fixture_str(file_name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("config_v185")
        .join(file_name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()))
}

// ============================================================================
// 1. ui_settings.json (2 tests)
// ============================================================================

#[test]
fn cfg01_ui_settings_v185_to_rust_all_52_colors_and_legacy_aliases() {
    let raw = fixture_str("ui_settings.json");
    let loaded = UiSettingsFile::from_json_str(&raw).expect("load v1.8.5 ui_settings.json");

    assert_eq!(loaded.selected_port_name.as_deref(), Some("COM3"));
    assert_eq!(loaded.baud.as_deref(), Some("115200"));
    assert_eq!(loaded.tx_line_ending_index, Some(0));
    assert_eq!(loaded.active_preset_name.as_deref(), Some("iOS 浅色"));
    assert!(
        loaded.extra.is_empty(),
        "all v1.8.5 fields must be explicitly modeled, extra={:?}",
        loaded.extra.keys().collect::<Vec<_>>()
    );

    let tokens = loaded.color_tokens_52();
    assert_eq!(tokens.len(), 52);
    for (k, v) in &tokens {
        assert!(v.is_some(), "color token {k} missing from v1.8.5 fixture");
    }

    // Legacy aliases + out-of-range + explicit null + missing keys
    let legacy_json = r##"{
        "ConnTypeIndex": 99,
        "DataBits": 4,
        "TcpPort": 70000,
        "SshPort": -5,
        "Baud": "99999999",
        "TxLineEndingIndex": null,
        "TxColor": "#112233",
        "RxColor": "#80445566",
        "TemplateBg": "#ABCDEF",
        "UnknownFutureFlag": "keep-me"
    }"##;
    let migrated = UiSettingsFile::from_json_str(legacy_json).unwrap();
    assert_eq!(migrated.conn_type_index, Some(0));
    assert_eq!(migrated.data_bits, Some(8));
    assert_eq!(migrated.tcp_port, Some(8899));
    assert_eq!(migrated.ssh_port, Some(22));
    assert_eq!(migrated.baud.as_deref(), Some("115200"));
    assert_eq!(migrated.tx_line_ending_index, Some(0));
    // Tx / Rx inherited from legacy TxColor / RxColor (preserving #AARRGGBB alpha)
    assert_eq!(migrated.tx.as_deref(), Some("#112233"));
    assert_eq!(migrated.rx.as_deref(), Some("#80445566"));
    // ToolsBg inherited from TemplateBg
    assert_eq!(migrated.tools_bg.as_deref(), Some("#ABCDEF"));
    assert_eq!(
        migrated
            .extra
            .get("UnknownFutureFlag")
            .and_then(|v| v.as_str()),
        Some("keep-me")
    );
}

#[test]
fn cfg02_ui_settings_rust_to_v185_roundtrip_and_argb_alpha() {
    let raw = fixture_str("ui_settings.json");
    let mut cfg = UiSettingsFile::from_json_str(&raw).unwrap();
    cfg.term_content_bg = Some("#CC16161A".to_string());
    cfg.term_text = Some("#80FFFFFF".to_string());
    cfg.extra
        .insert("FutureExtension".to_string(), serde_json::json!(42));

    let serialized = cfg.to_json_pretty().unwrap();
    let val: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    // Exact PascalCase keys required by v1.8.5 C# System.Text.Json
    assert_eq!(val["TermContentBg"].as_str(), Some("#CC16161A"));
    assert_eq!(val["TermText"].as_str(), Some("#80FFFFFF"));
    assert_eq!(val["FilterMatchBgHex"].as_str(), Some("#2E007AFF"));
    assert_eq!(val["TermTabStripBgHex"].as_str(), Some("#333337"));
    assert_eq!(val["WaveRxHex"].as_str(), Some("#007AFF"));
    assert_eq!(val["WaveTxHex"].as_str(), Some("#E08200"));
    assert_eq!(val["ToolsBg"].as_str(), Some("#F2F2F7"));
    assert_eq!(val["FutureExtension"].as_i64(), Some(42));

    let reloaded = UiSettingsFile::from_json_str(&serialized).unwrap();
    assert_eq!(reloaded.term_content_bg.as_deref(), Some("#CC16161A"));
    assert_eq!(reloaded.term_text.as_deref(), Some("#80FFFFFF"));
    assert_eq!(reloaded.color_tokens_52().len(), 52);
}

// ============================================================================
// 2. frame_templates.json (2 tests)
// ============================================================================

#[test]
fn cfg03_frame_templates_v185_to_rust_and_partial_corrupt_isolation() {
    let raw = fixture_str("frame_templates.json");
    let res = load_frame_templates_from_str(&raw).expect("load v1.8.5 frame_templates.json");
    assert!(!res.fell_back_to_defaults);
    assert_eq!(res.skipped_corrupt_items, 0);
    assert_eq!(res.templates.len(), 5);
    assert_eq!(res.templates[0].name, "Modbus-RTU 读响应 (03)");
    assert_eq!(res.templates[2].name, "AA55 传感器遥测帧");

    // 2 valid + 1 corrupt item: MUST preserve the 2 valid templates!
    let mixed = serde_json::json!([
        serde_json::to_value(&res.templates[0]).unwrap(),
        { "name": "Broken", "framingMode": "fixed", "header": "ZZ_NOT_HEX", "fields": [] },
        serde_json::to_value(&res.templates[2]).unwrap()
    ]);
    let mixed_res = load_frame_templates_from_str(&mixed.to_string()).unwrap();
    assert!(!mixed_res.fell_back_to_defaults);
    assert_eq!(mixed_res.skipped_corrupt_items, 1);
    assert_eq!(mixed_res.templates.len(), 2);
    assert_eq!(mixed_res.templates[0].name, "Modbus-RTU 读响应 (03)");
    assert_eq!(mixed_res.templates[1].name, "AA55 传感器遥测帧");

    // Empty array falls back to 5 default presets
    let empty_res = load_frame_templates_from_str("[]").unwrap();
    assert!(empty_res.fell_back_to_defaults);
    assert_eq!(empty_res.templates.len(), FrameTemplate::default_presets().len());
}

#[test]
fn cfg04_frame_templates_rust_to_v185_camel_case_roundtrip() {
    let raw = fixture_str("frame_templates.json");
    let res = load_frame_templates_from_str(&raw).unwrap();
    let out = save_frame_templates_to_string(&res.templates).unwrap();
    let val: serde_json::Value = serde_json::from_str(&out).unwrap();
    let first = &val.as_array().unwrap()[0];
    // MUST stay camelCase (the only camelCase config file in v1.8.5)
    assert!(first.get("framingMode").is_some());
    assert!(first.get("defaultBigEndian").is_some());
    assert!(first.get("checksumBigEndian").is_some());
    assert!(first.get("maxFrameLength").is_some());
    assert!(first.get("FramingMode").is_none());

    let reloaded = load_frame_templates_from_str(&out).unwrap();
    assert_eq!(reloaded.templates.len(), 5);
    assert_eq!(reloaded.templates[0].fields.len(), res.templates[0].fields.len());
}

// ============================================================================
// 3. send_frames.json (2 tests)
// ============================================================================

#[test]
fn cfg05_send_frames_v185_to_rust_and_boundary_nulls() {
    let raw = fixture_str("send_frames.json");
    let loaded = load_send_frames_from_str(&raw).unwrap();
    assert_eq!(loaded.len(), 8);
    assert!(loaded.iter().all(|f| f.is_hex && f.period_ms == 1000 && !f.is_cyclic));

    // Explicit null & out-of-range period_ms
    let edge = r#"[{"Content":null,"Note":null,"IsHex":null,"PeriodMs":-10,"IsCyclic":null,"ExtraKey":"ok"}]"#;
    let edge_loaded = load_send_frames_from_str(edge).unwrap();
    assert_eq!(edge_loaded.len(), 1);
    assert_eq!(edge_loaded[0].content, "");
    assert_eq!(edge_loaded[0].note, "");
    assert!(edge_loaded[0].is_hex);
    assert_eq!(edge_loaded[0].period_ms, 1000);
    assert!(!edge_loaded[0].is_cyclic);
    assert_eq!(edge_loaded[0].extra["ExtraKey"], "ok");

    // Empty array seeds 8 defaults
    assert_eq!(load_send_frames_from_str("[]").unwrap().len(), 8);
}

#[test]
fn cfg06_send_frames_rust_to_v185_roundtrip() {
    let mut frames = load_send_frames_from_str(&fixture_str("send_frames.json")).unwrap();
    frames[0] = SendFrameDto {
        content: "AA 55 01 02".to_string(),
        note: "心跳帧".to_string(),
        is_hex: true,
        period_ms: 500,
        is_cyclic: true,
        extra: Default::default(),
    };
    let json = save_send_frames_to_string(&frames).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val[0]["Content"], "AA 55 01 02");
    assert_eq!(val[0]["Note"], "心跳帧");
    assert_eq!(val[0]["IsHex"], true);
    assert_eq!(val[0]["PeriodMs"], 500);
    assert_eq!(val[0]["IsCyclic"], true);

    let reloaded = load_send_frames_from_str(&json).unwrap();
    assert_eq!(reloaded[0].content, "AA 55 01 02");
    assert_eq!(reloaded[0].period_ms, 500);
}

// ============================================================================
// 4. field_plots.json (2 tests)
// ============================================================================

#[test]
fn cfg07_field_plots_v185_to_rust_and_camel_alias_and_nulls() {
    let raw = fixture_str("field_plots.json");
    let loaded = load_field_plots_from_str(&raw).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "temp");
    assert_eq!(loaded[0].template, "AA55 传感器遥测帧");
    assert_eq!(loaded[0].command_hex, "81");
    assert_eq!(loaded[0].width, 2);
    assert_eq!(loaded[0].scale, 0.01);
    assert_eq!(loaded[0].unit, "°C");
    assert_eq!(loaded[0].color_hex.as_deref(), Some("#007AFF"));

    // Read camelCase aliases + explicit nulls + float forcing width=4,signed=false
    let camel = r#"[{"enabled":null,"name":"","template":"T","commandHex":"03","offset":-3,"width":99,"bigEndian":true,"signed":true,"scale":0,"unit":null,"colorHex":"bad","isFloat":true}]"#;
    let norm = load_field_plots_from_str(camel).unwrap();
    assert!(norm[0].enabled);
    assert_eq!(norm[0].name, "curve1");
    assert_eq!(norm[0].offset, 0);
    assert_eq!(norm[0].width, 4);
    assert!(!norm[0].signed);
    assert_eq!(norm[0].scale, 1.0);
    assert_eq!(norm[0].color_hex.as_deref(), Some("#007AFF"));
}

#[test]
fn cfg08_field_plots_rust_to_v185_pascal_case_roundtrip() {
    let mut plots = load_field_plots_from_str(&fixture_str("field_plots.json")).unwrap();
    plots.push(FieldPlotDto {
        enabled: true,
        name: "vbat".to_string(),
        template: "AA55 传感器遥测帧".to_string(),
        command_hex: "81".to_string(),
        offset: 3,
        width: 2,
        big_endian: true,
        signed: false,
        scale: 0.001,
        unit: "V".to_string(),
        color_hex: Some("#34C759".to_string()),
        is_float: false,
        extra: Default::default(),
    });
    let json = save_field_plots_to_string(&plots).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    // Must write PascalCase
    assert_eq!(val[1]["Name"], "vbat");
    assert_eq!(val[1]["CommandHex"], "81");
    assert_eq!(val[1]["BigEndian"], true);
    assert_eq!(val[1]["ColorHex"], "#34C759");
    assert_eq!(val[1]["IsFloat"], false);
    assert!(val[1].get("commandHex").is_none());

    let reloaded = load_field_plots_from_str(&json).unwrap();
    assert_eq!(reloaded.len(), 2);
    assert_eq!(reloaded[1].name, "vbat");
}

// ============================================================================
// 5. auto_reply.json (2 tests)
// ============================================================================

#[test]
fn cfg09_auto_reply_v185_to_rust_and_camel_alias_and_nulls() {
    let raw = fixture_str("auto_reply.json");
    let loaded = load_auto_replies_from_str(&raw).unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].name, "reply1");
    assert_eq!(loaded[1].name, "reply2");
    assert!(!loaded[0].enabled);

    // camelCase + negative delay + explicit null
    let camel = r#"[{"enabled":true,"name":null,"template":"T","commandHex":"81","matchHex":"AA 55","replyHex":"55 AA","delayMs":-50,"once":true}]"#;
    let parsed = load_auto_replies_from_str(camel).unwrap();
    assert_eq!(parsed[0].name, "reply");
    assert_eq!(parsed[0].delay_ms, 0);
    assert_eq!(parsed[0].match_hex, "AA 55");
    assert_eq!(parsed[0].reply_hex, "55 AA");
    assert!(parsed[0].once);
}

#[test]
fn cfg10_auto_reply_rust_to_v185_pascal_case_roundtrip() {
    let rules = vec![AutoReplyDto {
        enabled: true,
        name: "ack".to_string(),
        template: "Modbus".to_string(),
        command_hex: "03".to_string(),
        match_hex: "01 03".to_string(),
        reply_hex: "01 03 00".to_string(),
        delay_ms: 25,
        once: false,
        extra: Default::default(),
    }];
    let json = save_auto_replies_to_string(&rules).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val[0]["Name"], "ack");
    assert_eq!(val[0]["CommandHex"], "03");
    assert_eq!(val[0]["MatchHex"], "01 03");
    assert_eq!(val[0]["ReplyHex"], "01 03 00");
    assert_eq!(val[0]["DelayMs"], 25);
    assert!(val[0].get("replyHex").is_none());

    let reloaded = load_auto_replies_from_str(&json).unwrap();
    assert_eq!(reloaded[0].delay_ms, 25);
}

// ============================================================================
// 6. known_hosts.json (2 tests)
// ============================================================================

#[test]
fn cfg11_known_hosts_v185_to_rust_and_tofu_verify() {
    let raw = fixture_str("known_hosts.json");
    let entries = load_known_hosts_from_str(&raw).unwrap();
    assert_eq!(entries.len(), 2);

    let table = KnownHostsTable::from_entries(entries);
    assert_eq!(
        table.verify(
            "192.0.2.10",
            22,
            "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        ),
        KnownHostResult::Trusted
    );
    assert_eq!(
        table.verify("192.0.2.10", 22, "SHA256:DIFFERENT"),
        KnownHostResult::Changed
    );
    assert_eq!(
        table.verify("203.0.113.9", 22, "SHA256:NEW"),
        KnownHostResult::New
    );

    // Filter blank host / out-of-range port / explicit null
    let messy = r#"[{"Host":"","Port":22,"Algorithm":"ssh-ed25519","FingerprintSha256":"x"},{"Host":"192.0.2.5","Port":0,"Algorithm":null,"FingerprintSha256":"x"},{"Host":"192.0.2.6","Port":22,"Algorithm":null,"FingerprintSha256":"SHA256:OK"}]"#;
    let filtered = load_known_hosts_from_str(messy).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].host, "192.0.2.6");
}

#[test]
fn cfg12_known_hosts_rust_to_v185_roundtrip() {
    let mut table =
        KnownHostsTable::from_entries(load_known_hosts_from_str(&fixture_str("known_hosts.json")).unwrap());
    table.trust("192.0.2.99", 2200, "ssh-ed25519", "SHA256:CCCCCCCCCCC");
    let json = save_known_hosts_to_string(table.entries()).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val[2]["Host"], "192.0.2.99");
    assert_eq!(val[2]["Port"], 2200);
    assert_eq!(val[2]["Algorithm"], "ssh-ed25519");
    assert_eq!(val[2]["FingerprintSha256"], "SHA256:CCCCCCCCCCC");

    let reloaded: Vec<KnownHostEntry> = load_known_hosts_from_str(&json).unwrap();
    assert_eq!(reloaded.len(), 3);
}

// ============================================================================
// 7. terminal_sessions.json (2 tests)
// ============================================================================

#[test]
fn cfg13_terminal_sessions_v185_to_rust_and_secret_stripping() {
    let raw = fixture_str("terminal_sessions.json");
    let sessions = load_terminal_sessions_from_str(&raw).unwrap();
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].kind, "ssh");
    assert_eq!(sessions[1].kind, "telnet");
    assert_eq!(sessions[2].kind, "rtt");
    assert_eq!(sessions[2].notes, "sn=000123456;reset=1");

    // Blank name/host filtered; out-of-range port reset; injected Password stripped
    let dirty = r#"[
        {"Name":"","Kind":"ssh","Host":"192.0.2.1","Port":22},
        {"Name":"S1","Kind":"telnet","Host":"192.0.2.2","Port":99999,"AuthIndex":9,"Password":"secret","CustomTag":"keep"}
    ]"#;
    let cleaned = load_terminal_sessions_from_str(dirty).unwrap();
    assert_eq!(cleaned.len(), 1);
    assert_eq!(cleaned[0].port, 23);
    assert_eq!(cleaned[0].auth_index, 1);
    assert!(!cleaned[0].extra.contains_key("Password"));
    assert_eq!(cleaned[0].extra["CustomTag"], "keep");
}

#[test]
fn cfg14_terminal_sessions_rust_to_v185_roundtrip() {
    let mut sessions =
        load_terminal_sessions_from_str(&fixture_str("terminal_sessions.json")).unwrap();
    sessions.push(SavedSessionDto {
        name: "Board UART".to_string(),
        kind: "ssh".to_string(),
        host: "192.0.2.50".to_string(),
        port: 2222,
        user: "dev".to_string(),
        auth_index: 0,
        key_path: String::new(),
        notes: String::new(),
        extra: Default::default(),
    });
    let json = save_terminal_sessions_to_string(&sessions).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val[3]["Name"], "Board UART");
    assert_eq!(val[3]["Kind"], "ssh");
    assert_eq!(val[3]["Host"], "192.0.2.50");
    assert_eq!(val[3]["Port"], 2222);
    assert_eq!(val[3]["AuthIndex"], 0);
    assert_eq!(val[3]["Notes"], "");

    let reloaded = load_terminal_sessions_from_str(&json).unwrap();
    assert_eq!(reloaded.len(), 4);
}

// ============================================================================
// 8. rtt_last.json (2 tests)
// ============================================================================

#[test]
fn cfg15_rtt_last_v185_to_rust_and_legacy_missing_sn() {
    let raw = fixture_str("rtt_last.json");
    let loaded = load_rtt_last_from_str(&raw).unwrap().unwrap();
    assert_eq!(loaded.device, "STM32F407VG");
    assert_eq!(loaded.speed_khz, 4000);
    assert_eq!(loaded.iface, 0);
    assert_eq!(loaded.channel, 0);
    assert!(!loaded.reset);
    assert_eq!(loaded.sn, "000123456");

    // Legacy file without Sn + out-of-range speed/iface/channel + null
    let legacy = r#"{"Device":"NRF52840_XXAA","SpeedKhz":0,"Iface":9,"Channel":-2,"Reset":null}"#;
    let norm = load_rtt_last_from_str(legacy).unwrap().unwrap();
    assert_eq!(norm.device, "NRF52840_XXAA");
    assert_eq!(norm.speed_khz, 4000);
    assert_eq!(norm.iface, 1);
    assert_eq!(norm.channel, 0);
    assert!(!norm.reset);
    assert_eq!(norm.sn, "");
}

#[test]
fn cfg16_rtt_last_rust_to_v185_roundtrip() {
    let dto = RttLastUsedDto {
        device: "STM32H743VI".to_string(),
        speed_khz: 12000,
        iface: 0,
        channel: 1,
        reset: true,
        sn: "000654321".to_string(),
        extra: Default::default(),
    };
    let json = save_rtt_last_to_string(&dto).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["Device"], "STM32H743VI");
    assert_eq!(val["SpeedKhz"], 12000);
    assert_eq!(val["Iface"], 0);
    assert_eq!(val["Channel"], 1);
    assert_eq!(val["Reset"], true);
    assert_eq!(val["Sn"], "000654321");

    let reloaded = load_rtt_last_from_str(&json).unwrap().unwrap();
    assert_eq!(reloaded, dto);
}

// ============================================================================
// 9. tools_settings.json (2 tests)
// ============================================================================

#[test]
fn cfg17_tools_settings_v185_to_rust_all_34_fields_and_clamps() {
    let raw = fixture_str("tools_settings.json");
    let loaded = ToolsSettingsDto::from_json_str(&raw).unwrap();
    assert!(
        loaded.extra.is_empty(),
        "all 34 fields must be explicitly modeled, extra={:?}",
        loaded.extra.keys().collect::<Vec<_>>()
    );
    assert_eq!(loaded.selected_tool_index, Some(2));
    assert_eq!(loaded.custom_crc_poly.as_deref(), Some("1021"));
    assert_eq!(loaded.adc_r1_kohm, Some(20.0));
    assert_eq!(loaded.adc_r2_kohm, Some(10.0));
    assert_eq!(loaded.ip_cidr_prefix, Some(24));

    // Out-of-range values, invalid hex tokens, explicit null
    let bad = r#"{
        "SelectedToolIndex": 99,
        "CustomCrcWidth": 12,
        "CustomCrcPoly": "0xGGGG",
        "CustomCrcInit": "0xabcd",
        "McuOversampling": 12,
        "UartDataBits": 9,
        "AdcResolutionBits": 64,
        "AdcR1KOhm": -1.0,
        "AdcR2KOhm": null,
        "IpCidrPrefix": 128
    }"#;
    let clamped = ToolsSettingsDto::from_json_str(bad).unwrap();
    assert_eq!(clamped.selected_tool_index, Some(6));
    assert_eq!(clamped.custom_crc_width, Some(16));
    assert_eq!(clamped.custom_crc_poly.as_deref(), Some("8005"));
    assert_eq!(clamped.custom_crc_init.as_deref(), Some("ABCD"));
    assert_eq!(clamped.mcu_oversampling, Some(16));
    assert_eq!(clamped.uart_data_bits, Some(8));
    assert_eq!(clamped.adc_resolution_bits, Some(24));
    assert_eq!(clamped.adc_r1_kohm, Some(10.0));
    assert_eq!(clamped.adc_r2_kohm, Some(10.0));
    assert_eq!(clamped.ip_cidr_prefix, Some(32));
}

#[test]
fn cfg18_tools_settings_rust_to_v185_exact_acronym_casing_roundtrip() {
    let mut cfg = ToolsSettingsDto::from_json_str(&fixture_str("tools_settings.json")).unwrap();
    cfg.adc_r1_kohm = Some(47.0);
    cfg.adc_r2_kohm = Some(10.0);
    let json = cfg.to_json_pretty().unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    // Exact C# casing: AdcR1KOhm / AdcR2KOhm (NOT AdcR1Kohm)
    assert_eq!(val["AdcR1KOhm"], 47.0);
    assert_eq!(val["AdcR2KOhm"], 10.0);
    assert!(val.get("AdcR1Kohm").is_none());
    assert_eq!(val.as_object().unwrap().len(), 34);

    let reloaded = ToolsSettingsDto::from_json_str(&json).unwrap();
    assert_eq!(reloaded.adc_r1_kohm, Some(47.0));
}

// ============================================================================
// 10. update_settings.json (2 tests)
// ============================================================================

#[test]
fn cfg19_update_settings_v185_to_rust_etag_casing_and_cache_cap() {
    let raw = fixture_str("update_settings.json");
    let loaded = UpdateSettingsData::from_json_str(&raw).unwrap();
    assert!(
        loaded.extra.is_empty(),
        "all 12 update_settings fields must be explicitly modeled, extra={:?}",
        loaded.extra.keys().collect::<Vec<_>>()
    );
    assert!(loaded.auto_check_on_startup);
    assert_eq!(loaded.source_mode, UpdateSourceMode::Auto);
    assert!(loaded.mirror_etag.contains("6b1d9f8a-5d1"));
    assert!(loaded.cached_mirror_json.contains("1.8.5"));

    // Unknown SourceMode / explicit null / >256 KiB cache truncation
    let huge = "x".repeat(300_000);
    let edge = serde_json::json!({
        "AutoCheckOnStartup": null,
        "SourceMode": "UnknownMirror",
        "SkippedVersion": "  v1.8.4  ",
        "MirrorETag": null,
        "CachedMirrorJson": huge
    });
    let norm = UpdateSettingsData::from_json_str(&edge.to_string()).unwrap();
    assert!(norm.auto_check_on_startup);
    assert_eq!(norm.source_mode, UpdateSourceMode::Auto);
    assert_eq!(norm.skipped_version, "v1.8.4");
    assert_eq!(norm.mirror_etag, "");
    assert_eq!(norm.cached_mirror_json, "");
}

#[test]
fn cfg20_update_settings_rust_to_v185_exact_etag_casing_roundtrip() {
    let mut cfg = UpdateSettingsData::from_json_str(&fixture_str("update_settings.json")).unwrap();
    cfg.source_mode = UpdateSourceMode::OfficialMirror;
    cfg.stable_etag = "\"stable-etag\"".to_string();
    cfg.preview_etag = "\"preview-etag\"".to_string();

    let json = cfg.to_json_pretty().unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["SourceMode"], "OfficialMirror");
    assert_eq!(val["StableETag"], "\"stable-etag\"");
    assert_eq!(val["PreviewETag"], "\"preview-etag\"");
    assert!(val.get("MirrorETag").is_some());
    assert!(val.get("MirrorEtag").is_none());

    let reloaded = UpdateSettingsData::from_json_str(&json).unwrap();
    assert_eq!(reloaded.source_mode, UpdateSourceMode::OfficialMirror);
    assert_eq!(reloaded.stable_etag, "\"stable-etag\"");
}

// ============================================================================
// 11. feedback_settings.json (2 tests)
// ============================================================================

#[test]
fn cfg21_feedback_settings_v185_to_rust_and_whitespace_trim() {
    let raw = fixture_str("feedback_settings.json");
    let loaded = FeedbackSettingsData::from_json_str(&raw).unwrap();
    assert!(loaded.extra.is_empty());
    assert_eq!(
        loaded.last_acknowledged_crash_utc.as_deref(),
        Some("2026-12-15T08:00:00Z")
    );
    assert!(loaded.prefer_redact_privacy);
    assert!(loaded.submission_endpoint_url.is_none());
    assert!(loaded.submission_app_key.is_none());

    // Whitespace-only endpoint/key collapses to None; null PreferRedactPrivacy defaults to true
    let edge = r#"{"LastAcknowledgedCrashUtc":"  ","PreferRedactPrivacy":null,"SubmissionEndpointUrl":"   ","SubmissionAppKey":"  abc  "}"#;
    let norm = FeedbackSettingsData::from_json_str(edge).unwrap();
    assert!(norm.last_acknowledged_crash_utc.is_none());
    assert!(norm.prefer_redact_privacy);
    assert!(norm.submission_endpoint_url.is_none());
    assert_eq!(norm.submission_app_key.as_deref(), Some("abc"));
}

#[test]
fn cfg22_feedback_settings_rust_to_v185_roundtrip() {
    let mut cfg =
        FeedbackSettingsData::from_json_str(&fixture_str("feedback_settings.json")).unwrap();
    cfg.prefer_redact_privacy = false;
    cfg.submission_endpoint_url = Some("https://intake.example.com".to_string());
    let json = cfg.to_json_pretty().unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["PreferRedactPrivacy"], false);
    assert_eq!(val["SubmissionEndpointUrl"], "https://intake.example.com");
    assert!(val["SubmissionAppKey"].is_null());

    let reloaded = FeedbackSettingsData::from_json_str(&json).unwrap();
    assert_eq!(reloaded, cfg);
}
