//! 1:1 golden tests for Pass B (Framing, Tester, TimeoutAssembler, TerminalBreak, Wave, FieldPlot, ChartExport, AutoReply):
//! - FrameParserTests (29 cases)
//! - FrameTesterAndExtensionsTests (13 cases)
//! - RxTimeoutAssemblerTests (6 cases)
//! - TerminalFrameBreakTrackerTests (9 cases)
//! - UartWaveDecoderTests (20 cases)
//! - FieldPlotTests (17 cases)
//! - ChartExportTests (8 cases)
//! - AutoReplyTests (9 cases)
//! Total: 111 test cases.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serialtool_core::checksum::{self, ChecksumAlgorithm};
use serialtool_core::framing::{
    AutoReplyMatcher, AutoReplyRule, ChartExport, DecodedByte, FieldPlotConfig, FieldPlotEvaluator,
    FieldSeriesSnapshot, FrameField, FrameParser, FrameTemplate, FrameTester, MultiFrameParser,
    ParsedFrame, PayloadSubField, RxTimeoutAssembler, TerminalBreakDecision,
    TerminalFrameBreakTracker, UartWaveDecoder, WaveEdge,
};
use serialtool_core::hex;

fn h(s: &str) -> Vec<u8> {
    hex::try_parse(Some(s)).unwrap_or_else(|| panic!("HEX 非法: {s}"))
}

fn append_ck(t: &FrameTemplate, body: &[u8]) -> Vec<u8> {
    let alg = t.checksum_alg();
    let mut ck = checksum::compute(alg, body);
    if t.checksum_big_endian != checksum::wire_is_big_endian(alg) {
        ck.reverse();
    }
    let mut out = body.to_vec();
    out.extend_from_slice(&ck);
    out
}

fn make_frame(t: &FrameTemplate, body: &[u8]) -> Vec<u8> {
    let mut out = append_ck(t, body);
    out.extend_from_slice(&h(&t.footer));
    out
}

fn run_single(t: FrameTemplate, chunks: &[&[u8]]) -> Vec<ParsedFrame> {
    let mut parser = FrameParser::new(t).expect("valid template");
    let mut frames = Vec::new();
    for c in chunks {
        frames.extend(parser.feed(c));
    }
    frames
}

fn run_multi(ts: Vec<FrameTemplate>, chunks: &[&[u8]]) -> Vec<ParsedFrame> {
    let mut parser = MultiFrameParser::new(ts).expect("valid templates");
    let mut frames = Vec::new();
    for c in chunks {
        frames.extend(parser.feed(c));
    }
    frames
}

// ==================== FrameParserTests (29 cases) ====================

mod frame_parser_tests {
    use super::*;

    #[test]
    fn modbus_read_request_010300000001() {
        let t = FrameTemplate::samples().remove(0);
        let frame = make_frame(&t, &h("01 03 00 00 00 01"));
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(1, f[0].command_offset);
        assert_eq!(6, f[0].payload_offset);
        assert_eq!(0, f[0].payload_length);
        assert_eq!(8, f[0].raw.len());
    }

    #[test]
    fn modbus_write_request_length_in_middle() {
        let t = FrameTemplate::samples().remove(1);
        let payload = h("AA 01 52 03 00 01 4E 96 3C 40");
        let mut body = h("01 10 00 00 00 01");
        body.push(0x0A);
        body.extend_from_slice(&payload);
        let frame = make_frame(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(0x10, f[0].raw[1]);
        assert_eq!(7, f[0].payload_offset);
        assert_eq!(10, f[0].payload_length);
        assert_eq!(19, f[0].raw.len());
    }

    #[test]
    fn modbus_read_response_length_field() {
        let t = FrameTemplate::samples().remove(2);
        let mut body = h("01 03 02");
        body.extend_from_slice(&h("12 34"));
        let frame = make_frame(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(2, f[0].payload_length);
    }

    #[test]
    fn checksum_big_endian_wire_order_applied() {
        let big = FrameTemplate::samples().remove(0);
        let little = FrameTemplate {
            name: "小端版".to_owned(),
            header: "01".to_owned(),
            fields: vec![
                FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "fixed".to_owned(), size: 4, ..Default::default() },
                FrameField { kind: "data".to_owned(), data_fixed_size: 0, ..Default::default() },
            ],
            checksum: "crc16Modbus".to_owned(),
            checksum_big_endian: false,
            ..Default::default()
        };
        let frame_big = make_frame(&big, &h("01 03 00 00 00 01"));
        assert!(run_single(big, &[&frame_big])[0].ok);
        assert!(!run_single(little.clone(), &[&frame_big])[0].ok);
        let frame_little = make_frame(&little, &h("01 03 00 00 00 01"));
        assert!(run_single(little, &[&frame_little])[0].ok);
    }

    #[test]
    fn em_scan_to_footer() {
        let t = FrameTemplate::samples().remove(3);
        let mut body = h("EA 01 02 05");
        body.extend_from_slice(&h("11 22 33"));
        let frame = make_frame(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(3, f[0].command_offset);
        assert_eq!(4, f[0].payload_offset);
        assert_eq!(3, f[0].payload_length);
    }

    #[test]
    fn em_data_contains_footer_byte_scan_next() {
        let t = FrameTemplate::samples().remove(3);
        let mut body = h("EA 01 02 05");
        body.extend_from_slice(&h("11 ED 33"));
        let frame = make_frame(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(3, f[0].payload_length);
    }

    #[test]
    fn multi_modbus_read_and_write_mixed() {
        let ts = FrameTemplate::samples();
        let read = make_frame(&ts[0], &h("01 03 00 00 00 01"));
        let mut wb = h("01 10 00 00 00 02");
        wb.push(0x04);
        wb.extend_from_slice(&h("AA BB CC DD"));
        let write = make_frame(&ts[1], &wb);
        let mut combined = read;
        combined.extend_from_slice(&write);
        let n0 = ts[0].name.clone();
        let n1 = ts[1].name.clone();
        let f = run_multi(ts, &[&combined]);
        assert_eq!(2, f.len());
        assert!(f.iter().all(|x| x.ok));
        assert_eq!(n0, f[0].template_name);
        assert_eq!(n1, f[1].template_name);
        assert_eq!(4, f[1].payload_length);
    }

    #[test]
    fn multi_different_headers_stream_split() {
        let ts = FrameTemplate::samples();
        let mut eb = h("EA 01 02 05");
        eb.extend_from_slice(&h("77 88"));
        let em = make_frame(&ts[3], &eb);
        let read = make_frame(&ts[0], &h("01 03 00 00 00 01"));
        let mut combined = em;
        combined.extend_from_slice(&read);
        let n3 = ts[3].name.clone();
        let n0 = ts[0].name.clone();
        let f = run_multi(ts, &[&combined]);
        assert_eq!(2, f.len());
        assert!(f.iter().all(|x| x.ok));
        assert_eq!(n3, f[0].template_name);
        assert_eq!(n0, f[1].template_name);
    }

    #[test]
    fn multi_bad_frame_same_family_emits_error_then_parses_good() {
        let ts = FrameTemplate::samples();
        let mut bad = make_frame(&ts[0], &h("01 03 00 00 00 01"));
        let len = bad.len();
        bad[len - 2] ^= 0xFF;
        let good = make_frame(&ts[0], &h("01 03 00 00 00 02"));
        bad.extend_from_slice(&good);
        let f = run_multi(ts, &[&bad]);
        assert_eq!(2, f.len());
        assert!(!f[0].ok);
        assert!(f[0].error.contains("校验错误"));
        assert!(f[1].ok);
    }

    #[test]
    fn multi_corrupt_bytes_before_foreign_good_frame_absorbed_as_garbage() {
        let ts = FrameTemplate::samples();
        let mut bad = make_frame(&ts[0], &h("01 03 00 00 00 01"));
        let len = bad.len();
        bad[len - 2] ^= 0xFF;
        let mut eb = h("EA 01 02 05");
        eb.extend_from_slice(&h("99"));
        let good = make_frame(&ts[3], &eb);
        let n3 = ts[3].name.clone();
        bad.extend_from_slice(&good);
        let mut parser = MultiFrameParser::new(ts).unwrap();
        let f = parser.feed(&bad);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(n3, f[0].template_name);
        assert_eq!(8, parser.dropped_bytes());
    }

    #[test]
    fn half_packet_byte_by_byte_feed() {
        let t = FrameTemplate::samples().remove(2);
        let mut body = h("01 03 02");
        body.extend_from_slice(&h("56 78"));
        let frame = make_frame(&t, &body);
        let mut parser = FrameParser::new(t).unwrap();
        let mut frames = Vec::new();
        for &b in &frame {
            frames.extend(parser.feed(&[b]));
        }
        assert_eq!(1, frames.len());
        assert!(frames[0].ok);
    }

    #[test]
    fn sticky_packets_two_frames_one_chunk() {
        let t = FrameTemplate::samples().remove(2);
        let a = make_frame(&t, &h("01 03 02 01 02"));
        let b = make_frame(&t, &h("01 03 02 03 04"));
        let mut combined = a;
        combined.extend_from_slice(&b);
        let f = run_single(t, &[&combined]);
        assert_eq!(2, f.len());
        assert!(f.iter().all(|x| x.ok));
    }

    #[test]
    fn false_header_huge_length_skipped() {
        let mut t = FrameTemplate::samples().remove(2);
        t.max_frame_length = 32;
        let mut combined = h("01 03 FF");
        combined.extend_from_slice(&make_frame(&t, &h("01 03 02 0A 0B")));
        let f = run_single(t, &[&combined]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
    }

    #[test]
    fn no_checksum_passes_through() {
        let t = FrameTemplate {
            name: "无校验定长".to_owned(),
            header: "AA".to_owned(),
            fields: vec![FrameField { kind: "data".to_owned(), data_fixed_size: 3, ..Default::default() }],
            checksum: "none".to_owned(),
            ..Default::default()
        };
        let f = run_single(t, &[&h("AA 12 34 56")]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(3, f[0].payload_length);
    }

    #[test]
    fn two_byte_length_big_endian() {
        let t = FrameTemplate {
            name: "双字节大端长度".to_owned(),
            header: "AA 55".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 2, big_endian: true, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            checksum: "xor".to_owned(),
            ..Default::default()
        };
        let mut body = vec![0xAA, 0x55, 0x01, 0x2C];
        for i in 0..300usize {
            body.push(i as u8);
        }
        let frame = append_ck(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(300, f[0].payload_length);
    }

    #[test]
    fn four_byte_length_big_endian_max() {
        let t = FrameTemplate {
            name: "四字节大端长度".to_owned(),
            header: "AA 55".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 4, big_endian: true, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            checksum: "xor".to_owned(),
            ..Default::default()
        };
        let mut body = vec![0xAA, 0x55, 0x00, 0x00, 0x01, 0x2C];
        body.resize(body.len() + 300, 0);
        let frame = append_ck(&t, &body);
        let f = run_single(t, &[&frame]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(300, f[0].payload_length);
    }

    #[test]
    fn four_byte_length_high_bit_overflow_does_not_panic() {
        let t = FrameTemplate {
            name: "四字节大端长度".to_owned(),
            header: "AA 55".to_owned(),
            max_frame_length: 32,
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 4, big_endian: true, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            checksum: "xor".to_owned(),
            ..Default::default()
        };
        let mut combined = h("AA 55 80 00 00 05 01 02 03 04 05");
        combined.extend_from_slice(&append_ck(&t, &h("AA 55 00 00 00 02 99 88")));
        let f = run_single(t, &[&combined]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(2, f[0].payload_length);
    }

    #[test]
    fn four_byte_length_high_bit_overflow_little_endian_does_not_panic() {
        let t = FrameTemplate {
            name: "四字节小端长度".to_owned(),
            header: "AA 55".to_owned(),
            max_frame_length: 32,
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 4, big_endian: false, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            checksum: "xor".to_owned(),
            ..Default::default()
        };
        let mut combined = h("AA 55 05 00 00 80 01 02 03 04 05");
        combined.extend_from_slice(&append_ck(&t, &h("AA 55 02 00 00 00 99 88")));
        let f = run_single(t, &[&combined]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(2, f[0].payload_length);
    }

    #[test]
    fn reset_clears_buffer() {
        let t = FrameTemplate::samples().remove(2);
        let good = make_frame(&t, &h("01 03 02 34 56"));
        let mut parser = FrameParser::new(t).unwrap();
        let _ = parser.feed(&h("01 03 02 12"));
        parser.reset();
        let frames = parser.feed(&good);
        assert_eq!(1, frames.len());
        assert!(frames[0].ok);
    }

    #[test]
    fn template_validate_bad_header_errors() {
        let mut t = FrameTemplate::samples().remove(0);
        t.header = "GG".to_owned();
        assert!(FrameParser::new(t).is_err());
    }

    #[test]
    fn template_validate_two_length_fields_errors() {
        let t = FrameTemplate {
            header: "AA".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "length".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            ..Default::default()
        };
        assert!(t.validate().is_err());
    }

    #[test]
    fn template_validate_scan_without_footer_errors() {
        let t = FrameTemplate {
            header: "AA".to_owned(),
            fields: vec![FrameField { kind: "data".to_owned(), scan_to_footer: true, ..Default::default() }],
            ..Default::default()
        };
        assert!(t.validate().is_err());
    }

    #[test]
    fn migrate_v1_converts_to_field_chain() {
        let v1 = r#"{
          "name": "旧模板",
          "header": "AA 55",
          "lengthBytes": 1,
          "lengthBigEndian": false,
          "cmdBytes": 1,
          "checksum": "crc16Modbus",
          "maxFrameLength": 256
        }"#;
        let val: serde_json::Value = serde_json::from_str(v1).unwrap();
        let migrated = FrameTemplate::migrate_v1(&val).expect("v1 migrated");
        assert_eq!(3, migrated.fields.len());
        assert_eq!("cmd", migrated.fields[0].kind);
        assert_eq!("length", migrated.fields[1].kind);
        assert_eq!("data", migrated.fields[2].kind);

        let v2 = serde_json::to_value(&FrameTemplate::samples()[0]).unwrap();
        assert!(FrameTemplate::migrate_v1(&v2).is_none());
    }

    #[test]
    fn timeout_mode_single_parser_flushes_on_idle_and_inter_frame_gap() {
        let t = FrameTemplate {
            name: "超时变长帧".to_owned(),
            framing_mode: "timeout".to_owned(),
            timeout_ms: 20,
            header: "AA 55".to_owned(),
            checksum: "xor".to_owned(),
            fields: vec![
                FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            ..Default::default()
        };
        let f1 = append_ck(&t, &h("AA 55 01 11 22 33"));
        let f2 = append_ck(&t, &h("AA 55 02 99"));

        let mut parser = FrameParser::new(t).unwrap();
        let mut emitted = Vec::new();
        let t0 = 1_000_000u64;

        parser.feed_at_into(&f1[..4], t0, &mut emitted);
        parser.feed_at_into(&f1[4..], t0 + 5, &mut emitted);
        assert!(emitted.is_empty());

        parser.flush_timeout_into(t0 + 15, &mut emitted);
        assert!(emitted.is_empty());

        parser.feed_at_into(&f2, t0 + 30, &mut emitted);
        assert_eq!(1, emitted.len());
        assert!(emitted[0].ok);
        assert_eq!(2, emitted[0].command_offset);
        assert_eq!(3, emitted[0].payload_offset);
        assert_eq!(3, emitted[0].payload_length);

        parser.flush_timeout_into(t0 + 55, &mut emitted);
        assert_eq!(2, emitted.len());
        assert!(emitted[1].ok);
        assert_eq!(1, emitted[1].payload_length);
    }

    #[test]
    fn timeout_mode_multi_parser_mixed_with_streaming() {
        let streaming = FrameTemplate::samples().remove(2);
        let timeout = FrameTemplate {
            name: "自定义超时帧".to_owned(),
            framing_mode: "timeout".to_owned(),
            timeout_ms: 25,
            header: "BB 66".to_owned(),
            checksum: "sum8".to_owned(),
            fields: vec![
                FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            ..Default::default()
        };
        let modbus = make_frame(&streaming, &h("01 03 02 12 34"));
        let custom = append_ck(&timeout, &h("BB 66 07 AA BB CC"));
        let s_name = streaming.name.clone();
        let t_name = timeout.name.clone();

        let mut parser = MultiFrameParser::new(vec![streaming, timeout]).unwrap();
        let mut emitted = Vec::new();
        let t0 = 1_000_000u64;

        parser.feed_at_into(&modbus, t0, &mut emitted);
        assert_eq!(1, emitted.len());
        assert_eq!(s_name, emitted[0].template_name);

        parser.feed_at_into(&custom, t0 + 5, &mut emitted);
        assert_eq!(1, emitted.len());

        parser.flush_timeout_into(t0 + 35, &mut emitted);
        assert_eq!(2, emitted.len());
        assert!(emitted[1].ok);
        assert_eq!(t_name, emitted[1].template_name);
        assert_eq!(3, emitted[1].payload_length);
    }

    #[test]
    fn footer_scan_bad_checksum_followed_by_good_frame_resyncs() {
        let t = FrameTemplate::samples().remove(3);
        let mut bad = make_frame(&t, &h("EA 01 02 05 11 22"));
        let len = bad.len();
        bad[len - 2] ^= 0xFF;
        let good = make_frame(&t, &h("EA 01 02 06 33 44 55"));
        bad.extend_from_slice(&good);
        let f = run_single(t, &[&bad]);
        assert_eq!(2, f.len());
        assert!(!f[0].ok);
        assert!(f[0].error.contains("校验错误"));
        assert!(f[1].ok);
        assert_eq!(3, f[1].payload_length);
    }

    #[test]
    fn footer_scan_missing_footer_exceeding_max_does_not_stall() {
        let mut t = FrameTemplate::samples().remove(3);
        t.max_frame_length = 32;
        let mut truncated = vec![0x10u8; 40];
        truncated[0] = 0xEA;
        let good = make_frame(&t, &h("EA 01 02 05 77 88"));
        truncated.extend_from_slice(&good);
        let f = run_single(t, &[&truncated]);
        assert_eq!(1, f.len());
        assert!(f[0].ok);
        assert_eq!(2, f[0].payload_length);
    }

    #[test]
    fn fixed_mode_with_stray_length_field_honors_fixed_size() {
        let t = FrameTemplate {
            name: "定长残留长度段".to_owned(),
            framing_mode: "fixed".to_owned(),
            header: "AA".to_owned(),
            checksum: "xor".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), data_fixed_size: 2, ..Default::default() },
            ],
            ..Default::default()
        };
        let frame = append_ck(&t, &h("AA 99 11 22"));
        let test_res = FrameTester::test(&t, &hex::encode(&frame));
        assert!(test_res.ok, "{}", test_res.error);

        let parsed = run_single(t, &[&frame]);
        assert_eq!(1, parsed.len());
        assert!(parsed[0].ok);
        assert_eq!(2, parsed[0].payload_length);
    }

    #[test]
    fn head_cursor_compaction_heavy_leading_noise_preserves_drop_count() {
        let t = FrameTemplate::samples().remove(2);
        let noise = vec![0xEEu8; 5000];
        let good = make_frame(&t, &h("01 03 02 55 AA"));
        let mut parser = FrameParser::new(t).unwrap();
        let mut frames = parser.feed(&noise);
        frames.extend(parser.feed(&good));
        assert_eq!(1, frames.len());
        assert!(frames[0].ok);
        assert_eq!(5000, parser.dropped_bytes());
    }
}

// ==================== FrameTesterAndExtensionsTests (13 cases) ====================

mod frame_tester_tests {
    use super::*;

    #[test]
    fn default_presets_all_five_validate_and_pass_tester_and_parser() {
        let presets = FrameTemplate::default_presets();
        assert_eq!(5, presets.len());
        assert_eq!("Modbus-RTU 读响应 (03)", presets[0].name);
        assert_eq!("Modbus-RTU 读请求 (03)", presets[1].name);
        assert_eq!("AA55 传感器遥测帧", presets[2].name);
        assert_eq!("EM 帧尾定界协议", presets[3].name);
        assert_eq!("NMEA / ASCII 行协议", presets[4].name);

        for t in presets {
            t.validate().unwrap();
            assert!(!t.sample_hex.trim().is_empty());

            let res = FrameTester::test(&t, &t.sample_hex);
            assert!(res.ok, "模板 {} 示例帧失败: {}", t.name, res.error);
            assert!(!res.segments.is_empty());
            assert!(!res.sub_fields.is_empty());
            assert_eq!(Some(true), res.checksum_ok);

            let bytes = h(&t.sample_hex);
            let parsed = run_single(t, &[&bytes]);
            assert_eq!(1, parsed.len());
            assert!(parsed[0].ok, "{}", parsed[0].error);
            assert_eq!(res.total_bytes, parsed[0].raw.len());
        }
    }

    #[test]
    fn samples_all_four_backward_compat_pass_tester() {
        let samples = FrameTemplate::samples();
        assert_eq!(4, samples.len());
        for t in samples {
            t.validate().unwrap();
            assert!(!t.sample_hex.trim().is_empty());
            let res = FrameTester::test(&t, &t.sample_hex);
            assert!(res.ok, "{}", res.error);
        }
    }

    #[test]
    fn default_presets_specific_decoded_values_match_spec() {
        let presets = FrameTemplate::default_presets();

        let r0 = FrameTester::test(&presets[0], &presets[0].sample_hex);
        assert!(r0.ok);
        assert_eq!(2, r0.sub_fields.len());
        assert_eq!("reg0", r0.sub_fields[0].name);
        assert_eq!("25.0", r0.sub_fields[0].value_text);
        assert_eq!("°C", r0.sub_fields[0].unit);
        assert_eq!("reg1", r0.sub_fields[1].name);
        assert_eq!("3.00", r0.sub_fields[1].value_text);
        assert_eq!("V", r0.sub_fields[1].unit);

        assert_eq!("01 03 00 00 00 02 C4 0B", presets[1].sample_hex);
        let r1 = FrameTester::test(&presets[1], &presets[1].sample_hex);
        assert!(r1.ok);
        assert_eq!("0", r1.sub_fields[0].value_text);
        assert_eq!("2", r1.sub_fields[1].value_text);
        assert_eq!("reg", r1.sub_fields[1].unit);

        let r2 = FrameTester::test(&presets[2], &presets[2].sample_hex);
        assert!(r2.ok);
        assert_eq!("25.31", r2.sub_fields[0].value_text);
        assert_eq!("58.0", r2.sub_fields[1].value_text);
        assert_eq!("3.710", r2.sub_fields[2].value_text);

        let r3 = FrameTester::test(&presets[3], &presets[3].sample_hex);
        assert!(r3.ok);
        assert!(r3.segments.iter().any(|s| s.kind == "addr" && !s.is_error));
        assert!(r3.segments.iter().any(|s| s.kind == "tail"));
        assert_eq!("1", r3.sub_fields[0].value_text);
        assert_eq!("3.710", r3.sub_fields[1].value_text);

        let r4_hex = FrameTester::test(&presets[4], &presets[4].sample_hex);
        assert!(r4_hex.ok);
        assert_eq!("TEMP,25.31,58.2", r4_hex.sub_fields[0].value_text);

        let xor_byte = checksum::compute(ChecksumAlgorithm::Xor, b"TEMP,25.31,58.2")[0];
        let raw_ascii = format!("$TEMP,25.31,58.2{}\r\n", xor_byte as char);
        let r4_ascii = FrameTester::test(&presets[4], &raw_ascii);
        assert!(r4_ascii.ok, "{}", r4_ascii.error);
        assert_eq!("TEMP,25.31,58.2", r4_ascii.sub_fields[0].value_text);
    }

    #[test]
    fn legacy_v2_json_deserializes_cleanly_with_defaults() {
        let legacy_json = r#"{
          "name": "旧版v2协议",
          "header": "AA 55",
          "footer": "",
          "fields": [
            { "kind": "cmd", "size": 1, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false },
            { "kind": "length", "size": 1, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false },
            { "kind": "data", "size": 0, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false }
          ],
          "checksum": "xor",
          "checksumBigEndian": true,
          "maxFrameLength": 256,
          "enabled": true
        }"#;
        let t: FrameTemplate = serde_json::from_str(legacy_json).unwrap();
        t.validate().unwrap();
        assert_eq!("binary", t.format);
        assert_eq!("length", t.framing_mode);
        assert!(t.default_big_endian);
        assert_eq!(20, t.timeout_ms);
        assert_eq!("all", t.checksum_scope);
        assert_eq!("", t.sample_hex);
        assert_eq!("payload", t.fields[1].length_scope);
        assert_eq!(0, t.fields[1].length_offset);
        assert!(t.fields[2].sub_fields.is_empty());

        let sample = FrameTester::build_sample_hex(&t, Some(&[0x11, 0x22]), Some(&[0x05]));
        let parsed = run_single(t, &[&h(&sample)]);
        assert_eq!(1, parsed.len());
        assert!(parsed[0].ok);
        assert_eq!(2, parsed[0].payload_length);
    }

    #[test]
    fn frame_parser_addr_field_with_match_hex_filters_wrong_addr() {
        let t = FrameTemplate {
            name: "地址过滤协议".to_owned(),
            header: "EA".to_owned(),
            footer: "ED".to_owned(),
            checksum: "xor".to_owned(),
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField { kind: "addr".to_owned(), size: 1, match_hex: "02".to_owned(), ..Default::default() },
                FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), data_fixed_size: 2, ..Default::default() },
            ],
            ..Default::default()
        };
        let mut combined = make_frame(&t, &h("EA 01 10 11 22"));
        combined.extend_from_slice(&make_frame(&t, &h("EA 02 10 33 44")));
        let parsed = run_single(t, &[&combined]);
        assert_eq!(1, parsed.len());
        assert!(parsed[0].ok);
        assert_eq!(0x02, parsed[0].raw[1]);
        assert_eq!(2, parsed[0].command_offset);
        assert_eq!(3, parsed[0].payload_offset);
        assert_eq!(2, parsed[0].payload_length);
    }

    #[test]
    fn frame_parser_length_scope_cmd_and_payload_and_offset() {
        let t = FrameTemplate {
            name: "命令加载荷口径".to_owned(),
            header: "AA 55".to_owned(),
            checksum: "sum8".to_owned(),
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 1, big_endian: true, length_scope: "cmdAndPayload".to_owned(), length_offset: -1, ..Default::default() },
                FrameField { kind: "cmd".to_owned(), size: 2, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            ..Default::default()
        };
        let sample = FrameTester::build_sample_hex(&t, Some(&[0xA1, 0xB2, 0xC3]), Some(&[0x01, 0x02]));
        let bytes = h(&sample);
        assert_eq!(0x06, bytes[2]);
        assert!(FrameTester::test(&t, &sample).ok);

        let parsed = run_single(t, &[&bytes]);
        assert_eq!(1, parsed.len());
        assert!(parsed[0].ok);
        assert_eq!(3, parsed[0].command_offset);
        assert_eq!(5, parsed[0].payload_offset);
        assert_eq!(3, parsed[0].payload_length);
    }

    #[test]
    fn frame_parser_length_scope_total_and_offset() {
        let t = FrameTemplate {
            name: "整帧长度口径".to_owned(),
            header: "AA".to_owned(),
            footer: "55".to_owned(),
            checksum: "xor".to_owned(),
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 1, big_endian: true, length_scope: "total".to_owned(), length_offset: 2, ..Default::default() },
                FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                FrameField { kind: "data".to_owned(), ..Default::default() },
            ],
            ..Default::default()
        };
        let sample = FrameTester::build_sample_hex(&t, Some(&[0x10, 0x20, 0x30, 0x40]), Some(&[0x77]));
        let bytes = h(&sample);
        assert_eq!(9, bytes.len());
        assert_eq!(7, bytes[1]);
        assert!(FrameTester::test(&t, &sample).ok);

        let parsed = run_single(t, &[&bytes]);
        assert_eq!(1, parsed.len());
        assert!(parsed[0].ok);
        assert_eq!(4, parsed[0].payload_length);
    }

    macro_rules! checksum_scope_test {
        ($name:ident, $scope:expr) => {
            #[test]
            fn $name() {
                let mut t = FrameTemplate {
                    name: format!("scope-{}", $scope),
                    header: "AA 55".to_owned(),
                    footer: "0D".to_owned(),
                    checksum: "crc16Modbus".to_owned(),
                    checksum_big_endian: false,
                    checksum_scope: $scope.to_owned(),
                    fields: vec![
                        FrameField { kind: "addr".to_owned(), size: 1, ..Default::default() },
                        FrameField { kind: "cmd".to_owned(), size: 1, ..Default::default() },
                        FrameField { kind: "length".to_owned(), size: 1, ..Default::default() },
                        FrameField { kind: "data".to_owned(), ..Default::default() },
                    ],
                    ..Default::default()
                };
                let sample = FrameTester::build_sample_hex(&t, Some(&[0xDE, 0xAD, 0xBE, 0xEF]), Some(&[0x42]));
                let bytes = h(&sample);
                assert!(FrameTester::test(&t, &sample).ok);
                let parsed = run_single(t.clone(), &[&bytes]);
                assert_eq!(1, parsed.len());
                assert!(parsed[0].ok);

                let other = match $scope {
                    "all" => "afterHeader",
                    "afterHeader" => "payload",
                    _ => "all",
                };
                t.checksum_scope = other.to_owned();
                let wrong_res = FrameTester::test(&t, &sample);
                assert!(!wrong_res.ok);
                assert_eq!(Some(false), wrong_res.checksum_ok);
                assert!(wrong_res.error.contains("校验不匹配"));

                let wrong_parsed = run_single(t, &[&bytes]);
                assert_eq!(1, wrong_parsed.len());
                assert!(!wrong_parsed[0].ok);
            }
        };
    }

    checksum_scope_test!(checksum_scope_all, "all");
    checksum_scope_test!(checksum_scope_after_header, "afterHeader");
    checksum_scope_test!(checksum_scope_payload, "payload");

    #[test]
    fn frame_tester_decodes_all_subfield_data_types() {
        let mut payload = [0u8; 20];
        payload[0] = 200;
        payload[1] = (-12i8) as u8;
        payload[2..4].copy_from_slice(&1234u16.to_be_bytes());
        payload[4..6].copy_from_slice(&(-250i16).to_le_bytes());
        payload[6..10].copy_from_slice(&100000u32.to_be_bytes());
        payload[10..14].copy_from_slice(&(-42i32).to_le_bytes());
        payload[14..18].copy_from_slice(&3.5f32.to_be_bytes());
        payload[18] = b'O';
        payload[19] = b'K';

        let t = FrameTemplate {
            name: "全类型解码".to_owned(),
            header: "AA".to_owned(),
            checksum: "crc8".to_owned(),
            fields: vec![
                FrameField { kind: "length".to_owned(), size: 1, ..Default::default() },
                FrameField {
                    kind: "data".to_owned(),
                    sub_fields: vec![
                        PayloadSubField { name: "f_u8".to_owned(), data_type: "u8".to_owned(), offset: 0, scale: 1.0, ..Default::default() },
                        PayloadSubField { name: "f_i8".to_owned(), data_type: "i8".to_owned(), offset: 1, scale: 1.0, ..Default::default() },
                        PayloadSubField { name: "f_u16".to_owned(), data_type: "u16".to_owned(), offset: 2, big_endian: true, scale: 0.1, unit: "V".to_owned(), ..Default::default() },
                        PayloadSubField { name: "f_i16".to_owned(), data_type: "i16".to_owned(), offset: 4, big_endian: false, scale: 0.01, unit: "A".to_owned(), ..Default::default() },
                        PayloadSubField { name: "f_u32".to_owned(), data_type: "u32".to_owned(), offset: 6, big_endian: true, scale: 1.0, ..Default::default() },
                        PayloadSubField { name: "f_i32".to_owned(), data_type: "i32".to_owned(), offset: 10, big_endian: false, scale: 1.0, ..Default::default() },
                        PayloadSubField { name: "f_f32".to_owned(), data_type: "f32".to_owned(), offset: 14, big_endian: true, scale: 1.0, unit: "m/s".to_owned(), ..Default::default() },
                        PayloadSubField { name: "f_asc".to_owned(), data_type: "ascii".to_owned(), offset: 18, length: 2, ..Default::default() },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let sample = FrameTester::build_sample_hex(&t, Some(&payload), None);
        let res = FrameTester::test(&t, &sample);
        assert!(res.ok, "{}", res.error);
        assert_eq!(8, res.sub_fields.len());
        assert_eq!("200", res.sub_fields[0].value_text);
        assert_eq!("-12", res.sub_fields[1].value_text);
        assert_eq!("123.4", res.sub_fields[2].value_text);
        assert_eq!("V", res.sub_fields[2].unit);
        assert_eq!("-2.50", res.sub_fields[3].value_text);
        assert_eq!("100000", res.sub_fields[4].value_text);
        assert_eq!("-42", res.sub_fields[5].value_text);
        assert_eq!("3.5", res.sub_fields[6].value_text);
        assert_eq!("m/s", res.sub_fields[6].unit);
        assert_eq!("OK", res.sub_fields[7].value_text);
        assert!(res.sub_fields[7].numeric_value.is_none());
    }

    #[test]
    fn frame_tester_failure_diagnostics_are_clear() {
        let t = FrameTemplate::default_presets().remove(3);

        let empty = FrameTester::test(&t, "   ");
        assert!(!empty.ok);
        assert!(empty.error.contains("请输入"));

        let bad_hex = FrameTester::test(&t, "EA 01 ZZ");
        assert!(!bad_hex.ok);
        assert!(bad_hex.error.contains("HEX"));

        let bad_head = FrameTester::test(&t, "FF 01 12 01 7E 0E 00 00 ED");
        assert!(!bad_head.ok);
        assert!(bad_head.error.contains("帧头不匹配"));
        assert!(bad_head.segments.iter().any(|s| s.kind == "head" && s.is_error));

        let bad_tail = FrameTester::test(&t, "EA 01 12 01 7E 0E 00 00 EE");
        assert!(!bad_tail.ok);
        assert!(bad_tail.error.contains("帧尾不匹配"));

        let mut bytes = h(&t.sample_hex);
        bytes[1] = 0x09;
        let len = bytes.len();
        bytes[len - 2] ^= 0xFF;
        let bad_both = FrameTester::test(&t, &hex::encode(&bytes));
        assert!(!bad_both.ok);
        assert_eq!(Some(false), bad_both.checksum_ok);
        assert_ne!(bad_both.expected_checksum_hex, bad_both.actual_checksum_hex);
        assert!(bad_both.segments.iter().any(|s| s.kind == "addr" && s.is_error));
        assert!(bad_both.segments.iter().any(|s| s.kind == "checksum" && s.is_error));
    }

    #[test]
    fn format_subfield_summary_formats_and_skips_invalid() {
        let telemetry = FrameTemplate::default_presets().remove(2);
        let bytes = h(&telemetry.sample_hex);
        let parsed = run_single(telemetry.clone(), &[&bytes]);
        assert_eq!(1, parsed.len());

        let summary = FrameTester::format_sub_field_summary(&telemetry, &parsed[0]);
        assert_eq!("temp=25.31°C  humi=58.0%  vbat=3.710V", summary);

        let mut failed = parsed[0].clone();
        failed.ok = false;
        failed.error = "校验错误".to_owned();
        assert_eq!("", FrameTester::format_sub_field_summary(&telemetry, &failed));

        let no_sub = FrameTemplate::samples().remove(0);
        let p_no_sub = run_single(no_sub.clone(), &[&h(&no_sub.sample_hex)]);
        assert_eq!("", FrameTester::format_sub_field_summary(&no_sub, &p_no_sub[0]));
    }
}

// ==================== RxTimeoutAssemblerTests (6 cases) ====================

mod rx_timeout_assembler_tests {
    use super::*;
    const T0: u64 = 1_796_472_000_000;

    #[test]
    fn zero_timeout_passes_through_immediately() {
        let mut asm = RxTimeoutAssembler::default();
        let p1 = asm.feed_ms(T0, &[0x01, 0x02], 0).unwrap();
        let p2 = asm.feed_ms(T0 + 5, &[0x03], -1).unwrap();
        assert_eq!(T0, p1.timestamp_ms);
        assert_eq!(vec![0x01, 0x02], p1.bytes);
        assert_eq!(T0 + 5, p2.timestamp_ms);
        assert_eq!(vec![0x03], p2.bytes);
        assert!(!asm.has_pending());
    }

    #[test]
    fn rapid_chunks_merge_and_flush_after_idle_timeout() {
        let mut asm = RxTimeoutAssembler::default();
        assert!(asm.feed_ms(T0, &[0xAA, 0x55], 20).is_none());
        assert!(asm.feed_ms(T0 + 8, &[0x01, 0x02], 20).is_none());
        assert!(asm.feed_ms(T0 + 18, &[0x03], 20).is_none());
        assert!(asm.has_pending());
        assert_eq!(5, asm.pending_bytes());

        assert!(asm.flush_if_due_ms(T0 + 37, 20).is_none());
        let pkt = asm.flush_if_due_ms(T0 + 38, 20).unwrap();
        assert_eq!(T0, pkt.timestamp_ms);
        assert_eq!(vec![0xAA, 0x55, 0x01, 0x02, 0x03], pkt.bytes);
        assert!(!asm.has_pending());
        assert_eq!(0, asm.pending_bytes());
    }

    #[test]
    fn feed_after_idle_gap_flushes_previous_and_buffers_new() {
        let mut asm = RxTimeoutAssembler::default();
        assert!(asm.feed_ms(T0, &[0x11, 0x22], 20).is_none());
        let emitted = asm.feed_ms(T0 + 50, &[0x33, 0x44], 20).unwrap();
        assert_eq!(T0, emitted.timestamp_ms);
        assert_eq!(vec![0x11, 0x22], emitted.bytes);
        assert_eq!(2, asm.pending_bytes());

        let second = asm.flush_all().unwrap();
        assert_eq!(T0 + 50, second.timestamp_ms);
        assert_eq!(vec![0x33, 0x44], second.bytes);
        assert!(asm.flush_all().is_none());
    }

    #[test]
    fn buffer_exceeding_safety_limit_flushes_immediately() {
        let mut asm = RxTimeoutAssembler::with_max_buffer(10);
        assert!(asm.feed_ms(T0, &[0u8; 6], 100).is_none());
        let pkt = asm.feed_ms(T0 + 2, &[0u8; 5], 100).unwrap();
        assert_eq!(T0, pkt.timestamp_ms);
        assert_eq!(11, pkt.bytes.len());
        assert!(!asm.has_pending());
    }

    #[test]
    fn switching_to_zero_timeout_flushes_pending_with_incoming() {
        let mut asm = RxTimeoutAssembler::default();
        assert!(asm.feed_ms(T0, &[0x01, 0x02], 20).is_none());
        let pkt = asm.feed_ms(T0 + 5, &[0x03], 0).unwrap();
        assert_eq!(T0, pkt.timestamp_ms);
        assert_eq!(vec![0x01, 0x02, 0x03], pkt.bytes);
        assert!(!asm.has_pending());
    }

    #[test]
    fn clear_discards_pending_without_emitting() {
        let mut asm = RxTimeoutAssembler::default();
        assert!(asm.feed_ms(T0, &[0xAA], 20).is_none());
        asm.clear();
        assert!(!asm.has_pending());
        assert!(asm.flush_all().is_none());
    }
}

// ==================== TerminalFrameBreakTrackerTests (9 cases) ====================

mod terminal_frame_break_tests {
    use super::*;
    const T0: u64 = 1_796_572_800_000;

    fn feed_and_record(
        tracker: &mut TerminalFrameBreakTracker,
        stream: &mut Vec<u8>,
        ts_ms: u64,
        payload: &[u8],
        timeout_ms: i32,
        enabled: bool,
    ) {
        let dec = tracker.on_data_received(ts_ms, payload, timeout_ms, enabled);
        if dec.break_before {
            stream.extend_from_slice(b"\r\n");
        }
        stream.extend_from_slice(payload);
        if dec.break_after {
            stream.extend_from_slice(b"\r\n");
        }
    }

    #[test]
    fn continuous_no_newline_frames_idle_timeout_appends_crlf() {
        let mut tracker = TerminalFrameBreakTracker::default();
        let mut stream = Vec::new();

        feed_and_record(&mut tracker, &mut stream, T0, b"aa ", 20, true);
        assert!(tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 19, 20, true));
        assert!(tracker.flush_if_due(T0 + 20, 20, true));
        stream.extend_from_slice(b"\r\n");
        assert!(!tracker.has_pending_timeout_break());

        feed_and_record(&mut tracker, &mut stream, T0 + 50, b"aa ", 20, true);
        assert!(tracker.flush_if_due(T0 + 70, 20, true));
        stream.extend_from_slice(b"\r\n");

        assert_eq!("aa \r\naa \r\n", String::from_utf8(stream).unwrap());
    }

    #[test]
    fn multi_chunk_same_frame_does_not_split_until_idle() {
        let mut tracker = TerminalFrameBreakTracker::default();
        let mut stream = Vec::new();
        feed_and_record(&mut tracker, &mut stream, T0, b"aa", 20, true);
        feed_and_record(&mut tracker, &mut stream, T0 + 6, b" bb", 20, true);
        feed_and_record(&mut tracker, &mut stream, T0 + 15, b" cc", 20, true);

        assert_eq!("aa bb cc", String::from_utf8(stream.clone()).unwrap());
        assert!(!tracker.flush_if_due(T0 + 34, 20, true));
        assert!(tracker.flush_if_due(T0 + 35, 20, true));
        stream.extend_from_slice(b"\r\n");
        assert!(!tracker.flush_if_due(T0 + 60, 20, true));
        assert_eq!("aa bb cc\r\n", String::from_utf8(stream).unwrap());
    }

    #[test]
    fn packet_ending_with_crlf_or_lf_never_produces_extra_blank_line() {
        let mut tracker = TerminalFrameBreakTracker::default();
        let mut stream = Vec::new();

        feed_and_record(&mut tracker, &mut stream, T0, b"hello\r\n", 20, true);
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 25, 20, true));

        feed_and_record(&mut tracker, &mut stream, T0 + 40, b"world\n", 20, true);
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 65, 20, true));

        feed_and_record(&mut tracker, &mut stream, T0 + 80, b"split\r", 20, true);
        assert!(tracker.has_pending_timeout_break());
        feed_and_record(&mut tracker, &mut stream, T0 + 84, b"\n", 20, true);
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 110, 20, true));

        let dec = tracker.on_data_received(T0 + 130, b"next", 20, true);
        assert!(!dec.break_before);
        assert_eq!("hello\r\nworld\nsplit\r\n", String::from_utf8(stream).unwrap());
    }

    #[test]
    fn packet_ending_with_bare_cr_emits_break_on_timeout() {
        let mut tracker = TerminalFrameBreakTracker::default();
        let mut stream = Vec::new();
        feed_and_record(&mut tracker, &mut stream, T0, b"progress 50%\r", 20, true);
        assert!(tracker.has_pending_timeout_break());
        assert!(tracker.flush_if_due(T0 + 20, 20, true));
        stream.extend_from_slice(b"\r\n");

        feed_and_record(&mut tracker, &mut stream, T0 + 50, b"done", 20, true);
        assert_eq!("progress 50%\r\r\ndone", String::from_utf8(stream).unwrap());
    }

    #[test]
    fn two_packets_across_timeout_gap_emits_break_strictly_before_second() {
        let mut tracker = TerminalFrameBreakTracker::default();
        let mut stream = Vec::new();
        feed_and_record(&mut tracker, &mut stream, T0, b"pkt1", 20, true);
        feed_and_record(&mut tracker, &mut stream, T0 + 25, b"pkt2\r\n", 20, true);
        assert_eq!("pkt1\r\npkt2\r\n", String::from_utf8(stream).unwrap());
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 50, 20, true));
    }

    #[test]
    fn zero_timeout_ssh_disabled_flush_all_and_reset() {
        let mut tracker = TerminalFrameBreakTracker::default();

        assert_eq!(TerminalBreakDecision::default(), tracker.on_data_received(T0, b"abc", 0, true));
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 50, 0, true));

        assert_eq!(TerminalBreakDecision::default(), tracker.on_data_received(T0, b"root@host:~# ", 20, false));
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 50, 20, false));
        assert!(!tracker.flush_all(false));

        tracker.on_data_received(T0, b"tail", 20, true);
        assert!(tracker.flush_all(true));
        assert!(!tracker.flush_all(true));

        tracker.on_data_received(T0, b"discard", 20, true);
        tracker.reset();
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_all(true));
    }

    #[test]
    fn max_buffer_safety_cap_emits_break_after_immediately() {
        let mut tracker = TerminalFrameBreakTracker::new(8);
        let mut stream = Vec::new();
        feed_and_record(&mut tracker, &mut stream, T0, b"12345", 100, true);
        assert_eq!("12345", String::from_utf8(stream.clone()).unwrap());
        feed_and_record(&mut tracker, &mut stream, T0 + 2, b"6789", 100, true);
        assert_eq!("123456789\r\n", String::from_utf8(stream).unwrap());
        assert!(!tracker.has_pending_timeout_break());
        assert!(!tracker.flush_if_due(T0 + 200, 100, true));
    }

    #[test]
    fn protocol_parser_mode_synchronizes_with_streaming_and_lf_templates() {
        let bin_tpl = FrameTemplate {
            name: "BinFixed".to_owned(),
            enabled: true,
            header: "AA 55".to_owned(),
            framing_mode: "fixed".to_owned(),
            checksum: "none".to_owned(),
            fields: vec![FrameField { label: "Data".to_owned(), kind: "data".to_owned(), data_fixed_size: 2, ..Default::default() }],
            ..Default::default()
        };
        let ascii_tpl = FrameTemplate {
            name: "AsciiFooter".to_owned(),
            enabled: true,
            header: "24".to_owned(),
            footer: "0D 0A".to_owned(),
            framing_mode: "footer".to_owned(),
            checksum: "none".to_owned(),
            fields: vec![FrameField { label: "Body".to_owned(), kind: "data".to_owned(), scan_to_footer: true, ..Default::default() }],
            ..Default::default()
        };

        let mut tracker = TerminalFrameBreakTracker::default();
        let mut term_breaks = 0usize;
        let mut parser = MultiFrameParser::new(vec![bin_tpl, ascii_tpl]).unwrap();

        let part1 = [0xAA, 0x55];
        tracker.on_raw_bytes_for_parser(&part1, true);
        for f in parser.feed_at(&part1, T0) {
            if tracker.on_frame_emitted(&f.raw, true) {
                term_breaks += 1;
            }
        }
        assert_eq!(0, term_breaks);

        let part2 = [0x01, 0x02];
        tracker.on_raw_bytes_for_parser(&part2, true);
        for f in parser.feed_at(&part2, T0 + 30) {
            if tracker.on_frame_emitted(&f.raw, true) {
                term_breaks += 1;
            }
        }
        assert_eq!(1, term_breaks);

        let glued = [0xAA, 0x55, 0x03, 0x04, 0xAA, 0x55, 0x05, 0x06];
        tracker.on_raw_bytes_for_parser(&glued, true);
        for f in parser.feed_at(&glued, T0 + 60) {
            if tracker.on_frame_emitted(&f.raw, true) {
                term_breaks += 1;
            }
        }
        assert_eq!(2, term_breaks);

        let ascii_frame = b"$OK\r\n";
        tracker.on_raw_bytes_for_parser(ascii_frame, true);
        for f in parser.feed_at(ascii_frame, T0 + 90) {
            if tracker.on_frame_emitted(&f.raw, true) {
                term_breaks += 1;
            }
        }
        assert_eq!(2, term_breaks);
    }

    #[test]
    fn concurrent_read_and_flush_threads_preserve_byte_order() {
        let state = Arc::new(Mutex::new((TerminalFrameBreakTracker::default(), Vec::<u8>::new())));
        let stop = Arc::new(AtomicBool::new(false));
        let epoch = Instant::now();

        let flusher_state = Arc::clone(&state);
        let flusher_stop = Arc::clone(&stop);
        let flusher = thread::spawn(move || {
            while !flusher_stop.load(Ordering::Relaxed) {
                let now_ms = epoch.elapsed().as_millis() as u64;
                if let Ok(mut guard) = flusher_state.lock()
                    && guard.0.flush_if_due(now_ms, 1, true)
                {
                    guard.1.extend_from_slice(b"\r\n");
                }
                thread::yield_now();
            }
        });

        const FRAME_COUNT: usize = 300;
        for i in 0..FRAME_COUNT {
            let payload = format!("F{i:04}");
            let now_ms = epoch.elapsed().as_millis() as u64;
            {
                let mut guard = state.lock().unwrap();
                let dec = guard.0.on_data_received(now_ms, payload.as_bytes(), 1, true);
                if dec.break_before {
                    guard.1.extend_from_slice(b"\r\n");
                }
                guard.1.extend_from_slice(payload.as_bytes());
                if dec.break_after {
                    guard.1.extend_from_slice(b"\r\n");
                }
            }
            if i % 30 == 0 {
                thread::sleep(Duration::from_millis(2));
            }
        }

        {
            let mut guard = state.lock().unwrap();
            if guard.0.flush_all(true) {
                guard.1.extend_from_slice(b"\r\n");
            }
        }
        stop.store(true, Ordering::Relaxed);
        flusher.join().unwrap();

        let text = String::from_utf8(state.lock().unwrap().1.clone()).unwrap();
        assert!(!text.contains("\r\n\r\n"));
        assert!(text.ends_with("\r\n"));

        let stripped = text.replace("\r\n", "");
        let expected: String = (0..FRAME_COUNT).map(|i| format!("F{i:04}")).collect();
        assert_eq!(expected, stripped);
        for line in text.split("\r\n").filter(|l| !l.is_empty()) {
            assert_eq!(0, line.len() % 5);
            assert!(line.starts_with('F'));
        }
    }
}

// ==================== UartWaveDecoderTests (20 cases) ====================

mod uart_wave_decoder_tests {
    use super::*;

    #[test]
    fn encode_and_decode_all_256_bytes_zero_fe() {
        let all: Vec<u8> = (0..=255).collect();
        let mut edges = Vec::new();
        let mut level = 1;
        let end_sec = UartWaveDecoder::encode_bytes(&all, 0.001, 115200, &mut level, &mut edges, 0.25);
        assert_eq!(1, level);
        assert!(end_sec > 0.001);

        let decoded = UartWaveDecoder::decode(&edges, 115200);
        assert_eq!(256, decoded.len());
        for (i, d) in decoded.iter().enumerate() {
            assert_eq!(i as u8, d.value);
            assert!(!d.framing_error);
            assert_eq!(10, d.bits.len());
            assert_eq!(0, d.bits[0]);
            assert_eq!(1, d.bits[9]);
        }
    }

    #[test]
    fn encode_and_decode_zero_gap_back_to_back() {
        let data = [0x00, 0xFF, 0x55, 0xAA, 0x01, 0x80];
        let mut edges = Vec::new();
        let mut level = 1;
        UartWaveDecoder::encode_bytes(&data, 0.0, 9600, &mut level, &mut edges, 0.0);
        let decoded = UartWaveDecoder::decode(&edges, 9600);
        assert_eq!(data.len(), decoded.len());
        for (i, d) in decoded.iter().enumerate() {
            assert_eq!(data[i], d.value);
            assert!(!d.framing_error);
        }
    }

    #[test]
    fn encode_and_decode_chained_chunks_preserve_timing() {
        let mut edges = Vec::new();
        let mut level = 1;
        let t1 = UartWaveDecoder::encode_bytes(&[0xAA, 0x55], 0.0, 57600, &mut level, &mut edges, 0.25);
        let t2 = UartWaveDecoder::encode_bytes(&[0x01, 0x02, 0x03], t1 + 0.002, 57600, &mut level, &mut edges, 0.25);
        assert!(t2 > t1 + 0.002);

        let decoded = UartWaveDecoder::decode(&edges, 57600);
        let vals: Vec<u8> = decoded.iter().map(|d| d.value).collect();
        assert_eq!(vec![0xAA, 0x55, 0x01, 0x02, 0x03], vals);
        assert!(decoded.iter().all(|d| !d.framing_error));
        assert!(decoded[2].start_sec >= t1 + 0.002 - 1e-9);
    }

    #[test]
    fn decode_mismatched_baud_flags_framing_error() {
        let data = [0xAA, 0x55, 0x05, 0x81, 0x12, 0x34, 0x56, 0x78, 0x3C];
        let mut edges = Vec::new();
        let mut level = 1;
        UartWaveDecoder::encode_bytes(&data, 0.0, 115200, &mut level, &mut edges, 0.25);

        let wrong_slow = UartWaveDecoder::decode(&edges, 57600);
        assert!(wrong_slow.iter().any(|d| d.framing_error));

        let wrong_fast = UartWaveDecoder::decode(&edges, 230400);
        assert!(wrong_fast.iter().any(|d| d.framing_error));
    }

    #[test]
    fn level_at_returns_idle_and_tracks_transitions() {
        let mut edges = Vec::new();
        let mut level = 1;
        UartWaveDecoder::encode_bytes(&[0x01], 1.0, 1000, &mut level, &mut edges, 0.25);

        assert_eq!(1, UartWaveDecoder::level_at(&edges, 0.5));
        assert_eq!(0, UartWaveDecoder::level_at(&edges, 1.0005));
        assert_eq!(1, UartWaveDecoder::level_at(&edges, 1.0015));
        assert_eq!(0, UartWaveDecoder::level_at(&edges, 1.0025));
        assert_eq!(1, UartWaveDecoder::level_at(&edges, 1.0095));
        assert_eq!(1, UartWaveDecoder::level_at(&edges, 5.0));
    }

    macro_rules! format_byte_test {
        ($name:ident, $b:expr, $hex:expr, $fe:expr, $cross:expr, $exp:expr) => {
            #[test]
            fn $name() {
                assert_eq!($exp, UartWaveDecoder::format_byte($b, $hex, $fe, $cross));
            }
        };
    }

    format_byte_test!(fmt_byte_01, 0xAA, true, false, false, "AA");
    format_byte_test!(fmt_byte_02, 0xAA, true, false, true, "0xAA");
    format_byte_test!(fmt_byte_03, 0xAA, true, true, false, "AA!");
    format_byte_test!(fmt_byte_04, 0xAA, true, true, true, "0xAA!");
    format_byte_test!(fmt_byte_05, 0x41, false, false, false, "A");
    format_byte_test!(fmt_byte_06, 0x41, false, false, true, "'A'");
    format_byte_test!(fmt_byte_07, 0x41, false, true, false, "A!");
    format_byte_test!(fmt_byte_08, 0x41, false, true, true, "'A'!");
    format_byte_test!(fmt_byte_09, 0x0D, false, false, false, r"\r");
    format_byte_test!(fmt_byte_10, 0x0A, false, false, false, r"\n");
    format_byte_test!(fmt_byte_11, 0x09, false, false, false, r"\t");
    format_byte_test!(fmt_byte_12, 0x00, false, false, false, "␀");
    format_byte_test!(fmt_byte_13, 0xFF, false, false, false, "·");
    format_byte_test!(fmt_byte_14, 0x0A, false, true, true, r"'\n'!");

    #[test]
    fn invalid_arguments_panic() {
        let r1 = std::panic::catch_unwind(|| {
            let mut level = 1;
            let mut edges = Vec::new();
            UartWaveDecoder::encode_bytes(&[0x01], 0.0, 0, &mut level, &mut edges, 0.25);
        });
        assert!(r1.is_err());

        let r2 = std::panic::catch_unwind(|| {
            let edges: Vec<WaveEdge> = Vec::new();
            let _ = UartWaveDecoder::decode(&edges, -9600);
        });
        assert!(r2.is_err());
    }
}

// ==================== FieldPlotTests (17 cases) ====================

mod field_plot_tests {
    use super::*;

    fn make_pf(cmd: u8, payload: &[u8]) -> ParsedFrame {
        let mut raw = vec![0u8; 2 + 1 + payload.len() + 2];
        raw[0] = 0xAA;
        raw[1] = 0x55;
        raw[2] = cmd;
        raw[3..3 + payload.len()].copy_from_slice(payload);
        ParsedFrame {
            ts: SystemTime::now(),
            raw,
            ok: true,
            error: String::new(),
            template_name: "T1".to_owned(),
            command_offset: 2,
            payload_offset: 3,
            payload_length: payload.len(),
        }
    }

    #[test]
    fn little_endian_width_2() {
        let f = make_pf(0x01, &[0x34, 0x12]);
        assert_eq!(Some(0x1234 as f64), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 2, ..Default::default() }, &f));
    }

    #[test]
    fn big_endian_width_2() {
        let f = make_pf(0x01, &[0x12, 0x34]);
        assert_eq!(Some(0x1234 as f64), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 2, big_endian: true, ..Default::default() }, &f));
    }

    #[test]
    fn width_1() {
        let f = make_pf(0x01, &[0xAB, 0x00, 0x00, 0x00]);
        assert_eq!(Some(0xAB as f64), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 1, ..Default::default() }, &f));
    }

    #[test]
    fn width_4() {
        let f = make_pf(0x01, &[0x01, 0x00, 0x00, 0x00]);
        assert_eq!(Some(1.0), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 4, ..Default::default() }, &f));
    }

    #[test]
    fn signed_negative() {
        let f = make_pf(0x01, &[0xFF, 0xFF]);
        assert_eq!(Some(-1.0), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 2, signed: true, ..Default::default() }, &f));
    }

    #[test]
    fn signed_width_1() {
        let f = make_pf(0x01, &[0x80]);
        assert_eq!(Some(-128.0), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 1, signed: true, ..Default::default() }, &f));
    }

    #[test]
    fn scale() {
        let f = make_pf(0x01, &[0xD0, 0x07]);
        assert_eq!(Some(200.0), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 2, scale: 0.1, ..Default::default() }, &f));
    }

    #[test]
    fn offset_inside_payload() {
        let f = make_pf(0x01, &[0x00, 0xCD, 0xAB, 0x00]);
        assert_eq!(Some(0xABCD as f64), FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 1, width: 2, ..Default::default() }, &f));
    }

    #[test]
    fn out_of_range_offset_returns_none() {
        let f = make_pf(0x01, &[0x11, 0x22, 0x33]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 4, width: 2, ..Default::default() }, &f).is_none());
    }

    #[test]
    fn invalid_width_8_returns_none() {
        let f = make_pf(0x01, &[0x11, 0x22, 0x33]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 8, ..Default::default() }, &f).is_none());
    }

    #[test]
    fn negative_offset_returns_none() {
        let f = make_pf(0x01, &[0x11, 0x22, 0x33]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: -1, width: 2, ..Default::default() }, &f).is_none());
    }

    #[test]
    fn template_mismatch_returns_none() {
        let f = make_pf(0x01, &[0x11, 0x22]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { template: "OTHER".to_owned(), ..Default::default() }, &f).is_none());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { template: "T1".to_owned(), ..Default::default() }, &f).is_some());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { template: String::new(), ..Default::default() }, &f).is_some());
    }

    #[test]
    fn command_prefix_filter() {
        let f = make_pf(0x10, &[0x11, 0x22]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { command_hex: "03".to_owned(), ..Default::default() }, &f).is_none());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { command_hex: "10".to_owned(), ..Default::default() }, &f).is_some());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { command_hex: "10 11".to_owned(), ..Default::default() }, &f).is_some());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { command_hex: "10 11 22 33".to_owned(), ..Default::default() }, &f).is_none());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { command_hex: "AA 55 10 11 22 33 44".to_owned(), ..Default::default() }, &f).is_none());
    }

    #[test]
    fn disabled_returns_none() {
        let f = make_pf(0x01, &[0x11, 0x22]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { enabled: false, ..Default::default() }, &f).is_none());
    }

    #[test]
    fn empty_payload_no_sample() {
        let f = make_pf(0x01, &[]);
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 1, ..Default::default() }, &f).is_none());
    }

    #[test]
    fn float32_little_and_big_endian_with_scale() {
        let f_le = make_pf(0x01, &(-12.5f32).to_le_bytes());
        let v_le = FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 4, big_endian: false, is_float: true, scale: 2.0, ..Default::default() }, &f_le).unwrap();
        assert!((v_le - (-25.0)).abs() < 1e-5);

        let f_be = make_pf(0x01, &3.25f32.to_be_bytes());
        let v_be = FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 4, big_endian: true, is_float: true, scale: 1.0, ..Default::default() }, &f_be).unwrap();
        assert!((v_be - 3.25).abs() < 1e-5);
    }

    #[test]
    fn float32_non_finite_or_wrong_width_returns_none() {
        let f_nan = make_pf(0x01, &f32::NAN.to_be_bytes());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 4, big_endian: true, is_float: true, ..Default::default() }, &f_nan).is_none());

        let f_inf = make_pf(0x01, &f32::INFINITY.to_le_bytes());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 4, big_endian: false, is_float: true, ..Default::default() }, &f_inf).is_none());

        let f_w2 = make_pf(0x01, &1.5f32.to_le_bytes());
        assert!(FieldPlotEvaluator::evaluate(&FieldPlotConfig { offset: 0, width: 2, is_float: true, ..Default::default() }, &f_w2).is_none());
    }
}

// ==================== ChartExportTests (8 cases) ====================

mod chart_export_tests {
    use super::*;

    #[test]
    fn build_wave_csv_merges_rx_and_tx_chronologically() {
        let bit = 1.0 / 115200.0;
        let rx = vec![
            DecodedByte { start_sec: 0.002, bit_sec: bit, value: 0x41, framing_error: false, bits: [0; 10] },
            DecodedByte { start_sec: 0.005, bit_sec: bit, value: 0xFF, framing_error: true, bits: [0; 10] },
        ];
        let tx = vec![
            DecodedByte { start_sec: 0.001, bit_sec: bit, value: 0x0D, framing_error: false, bits: [0; 10] },
        ];

        let csv = ChartExport::build_wave_csv(&rx, &tx, 115200);
        let lines: Vec<&str> = csv.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(4, lines.len());
        assert_eq!("时间(s),时间(ms),方向,HEX,字符,帧错误(FE),解码波特率", lines[0]);
        assert!(lines[1].starts_with("0.001000,1.000,TX,0x0D,"));
        assert!(lines[1].ends_with(",115200"));
        assert!(lines[2].starts_with("0.002000,2.000,RX,0x41,A,,115200"));
        assert!(lines[3].contains(",RX,0xFF,"));
        assert!(lines[3].contains(",FE,115200"));
    }

    #[test]
    fn build_field_csv_aligns_channels_and_coalesces_near_timestamps() {
        let series = vec![
            FieldSeriesSnapshot::new("temp", "°C", vec![1.0, 2.0, 3.0], vec![24.5, 25.0, 25.5]),
            FieldSeriesSnapshot::new("humi", "%", vec![1.0000004, 3.0], vec![55.2, 56.1]),
        ];
        let csv = ChartExport::build_field_csv(&series);
        let lines: Vec<&str> = csv.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(4, lines.len());
        assert_eq!("时间(s),temp (°C),humi (%)", lines[0]);
        assert_eq!("1.000000,24.5,55.2", lines[1]);
        assert_eq!("2.000000,25,", lines[2]);
        assert_eq!("3.000000,25.5,56.1", lines[3]);
    }

    #[test]
    fn build_field_csv_empty_series_returns_header_only() {
        let csv = ChartExport::build_field_csv(&[]);
        assert_eq!("时间(s)", csv.trim());
    }

    macro_rules! escape_csv_test {
        ($name:ident, $inp:expr, $exp:expr) => {
            #[test]
            fn $name() {
                assert_eq!($exp, ChartExport::escape_csv($inp));
            }
        };
    }

    escape_csv_test!(escape_csv_plain, "plain", "plain");
    escape_csv_test!(escape_csv_comma, "a,b", "\"a,b\"");
    escape_csv_test!(escape_csv_quote, "say \"hi\"", "\"say \"\"hi\"\"\"");
    escape_csv_test!(escape_csv_newline, "line1\nline2", "\"line1\nline2\"");
    escape_csv_test!(escape_csv_empty, "", "");
}

// ==================== AutoReplyTests (9 cases) ====================

mod auto_reply_tests {
    use super::*;

    fn make_pf(cmd: u8, payload: &[u8]) -> ParsedFrame {
        let mut raw = vec![0u8; 2 + 1 + payload.len() + 2];
        raw[0] = 0xAA;
        raw[1] = 0x55;
        raw[2] = cmd;
        raw[3..3 + payload.len()].copy_from_slice(payload);
        ParsedFrame {
            ts: SystemTime::now(),
            raw,
            ok: true,
            error: String::new(),
            template_name: "T1".to_owned(),
            command_offset: 2,
            payload_offset: 3,
            payload_length: payload.len(),
        }
    }

    fn rule(template: &str, cmd: &str, match_hex: &str, reply_hex: &str, enabled: bool) -> AutoReplyRule {
        AutoReplyRule {
            enabled,
            template: template.to_owned(),
            command_hex: cmd.to_owned(),
            match_hex: match_hex.to_owned(),
            reply_hex: reply_hex.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn match_no_conditions_any_ok_frame_matches() {
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "", "05 06", true)], &make_pf(0x10, &[0x11])).is_some());
    }

    #[test]
    fn match_disabled_rule_skipped() {
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "", "05 06", false)], &make_pf(0x10, &[0x11])).is_none());
    }

    #[test]
    fn match_template_filter() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("T1", "", "", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("OTHER", "", "", "05 06", true)], &f).is_none());
    }

    #[test]
    fn match_command_prefix_filter() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("", "10", "", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("", "10 11", "", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("", "03", "", "05 06", true)], &f).is_none());
    }

    #[test]
    fn match_substring_anywhere() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "AA 55", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "11 00", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "AA 56", "05 06", true)], &f).is_none());
    }

    #[test]
    fn match_command_and_substring_combined_as_and() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("", "10", "AA 55", "05 06", true)], &f).is_some());
        assert!(AutoReplyMatcher::match_first(&[rule("", "03", "AA 55", "05 06", true)], &f).is_none());
        assert!(AutoReplyMatcher::match_first(&[rule("", "10", "BB", "05 06", true)], &f).is_none());
    }

    #[test]
    fn match_first_enabled_rule_wins() {
        let rules = [rule("", "", "", "01", true), rule("", "", "", "02", true)];
        assert_eq!("01", AutoReplyMatcher::match_first(&rules, &make_pf(0x10, &[])).unwrap().reply_hex);
    }

    #[test]
    fn match_empty_or_invalid_reply_skipped() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "", "", true)], &f).is_none());
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "", "0", true)], &f).is_none());
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "", "XY", true)], &f).is_none());
    }

    #[test]
    fn match_invalid_filter_hex_skipped() {
        let f = make_pf(0x10, &[0x11]);
        assert!(AutoReplyMatcher::match_first(&[rule("", "GG", "", "05 06", true)], &f).is_none());
        assert!(AutoReplyMatcher::match_first(&[rule("", "", "0", "05 06", true)], &f).is_none());
    }
}
