//! Pass F Golden Tests: 1:1 port of the 16 pure-core tests in `CorePerfRegressionTests.cs`.
//! (The 17th C# test `TelnetAndTcpBackends_ZeroCopyWrite_HandlesPlainAndEscapedIacCleanly`
//! tests `TelnetBackend`/`TcpListener` and is tracked for Milestone M1.)

use std::time::SystemTime;

use serialtool_core::checksum::{self, ChecksumAlgorithm};
use serialtool_core::framing::{
    AutoReplyMatcher, AutoReplyRule, FieldPlotConfig, FieldPlotEvaluator, FrameField, FrameParser,
    FrameTemplate, FrameTester, MultiFrameParser, ParsedFrame, PayloadSubField, RxTimeoutAssembler,
    UartWaveDecoder, WaveEdge,
};
use serialtool_core::hex;
use serialtool_core::text_decode::{self, StreamTextDecoder, TextEncodingMode};

// ==================== 1. Hex zero-alloc encode/decode & large formatting ====================

#[test]
fn perf_01_hex_encode_to_ascii_bytes_and_encode_all_256_values() {
    let all: Vec<u8> = (0u8..=255).collect();
    let expected: String = all
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(hex::encode(&all), expected);

    let mut dst = vec![0u8; 256 * 3 - 1];
    let written = hex::encode_to_ascii_bytes(&all, &mut dst);
    assert_eq!(written, expected.len());
    assert_eq!(std::str::from_utf8(&dst[..written]).unwrap(), expected);

    assert_eq!(hex::encode_to_ascii_bytes(&[], &mut []), 0);

    let panic_res = std::panic::catch_unwind(|| {
        let mut small = [0u8; 4];
        hex::encode_to_ascii_bytes(&[0xAA, 0x55], &mut small);
    });
    assert!(panic_res.is_err());
}

#[test]
fn perf_02_hex_to_ascii_all_256_byte_values() {
    let all: Vec<u8> = (0u8..=255).collect();
    let actual = hex::to_ascii(&all);
    assert_eq!(actual.len(), 256);
    for (i, ch) in actual.chars().enumerate() {
        let exp = if (0x20..0x7F).contains(&i) {
            (i as u8) as char
        } else {
            '.'
        };
        assert_eq!(ch, exp);
    }
}

#[test]
fn perf_03_hex_try_parse_into_valid_invalid_odd_and_small_buffer() {
    let mut buf = [0u8; 8];
    assert_eq!(hex::try_parse_into("", &mut buf), Some(0));
    assert_eq!(hex::try_parse_into("  , - : \r\n ", &mut buf), Some(0));

    let n = hex::try_parse_into("aa 55,01-fe:09", &mut buf).unwrap();
    assert_eq!(n, 5);
    assert_eq!(&buf[..n], &[0xAA, 0x55, 0x01, 0xFE, 0x09]);

    assert_eq!(hex::try_parse_into("AA 5", &mut buf), None);
    assert_eq!(hex::try_parse_into("AA GG", &mut buf), None);

    let mut tiny = [0u8; 2];
    assert_eq!(hex::try_parse_into("AA 55 01", &mut tiny), None);

    // Hot-loop sanity (zero heap allocation by signature)
    let sample = "AA 55 01 02 03 04";
    let mut out_ascii = [0u8; 32];
    for _ in 0..100 {
        let len = hex::try_parse_into(sample, &mut buf).unwrap();
        let chars = hex::encode_to_ascii_bytes(&buf[..len], &mut out_ascii);
        assert_eq!(chars, 17);
    }
}

#[test]
fn perf_04_hex_format_input_canonical_and_large_paste() {
    let canonical = "AA 55 01 02";
    let res = hex::format_input(Some(canonical), canonical.len(), false);
    assert_eq!(res.text, canonical);
    assert_eq!(res.caret_index, canonical.len());

    let raw_hex = "A5".repeat(300); // 600 hex digits = 300 bytes
    let formatted = hex::format_input(Some(&raw_hex), raw_hex.len(), false);
    assert_eq!(formatted.text.len(), 300 * 3 - 1);
    assert_eq!(formatted.caret_index, formatted.text.len());
    let parsed = hex::try_parse(Some(&formatted.text)).unwrap();
    assert_eq!(parsed.len(), 300);
}

// ==================== 2. TextDecode sanitize & StreamTextDecoder ====================

#[test]
fn perf_05_text_decode_sanitize_matches_reference_across_all_bmp_chars() {
    let mut raw = String::with_capacity(64_000);
    let mut exp_no_nl = String::with_capacity(64_000);
    let mut exp_preserve = String::with_capacity(64_000);

    for code in 0u32..=0xFFFF {
        if (0xD800..=0xDFFF).contains(&code) {
            continue;
        }
        let ch = char::from_u32(code).unwrap();
        if ch == '\r' {
            continue;
        }
        raw.push(ch);
        let is_bad = ch.is_control() || ch == '\u{FFFD}';
        exp_no_nl.push(if is_bad { '.' } else { ch });
        exp_preserve.push(if matches!(ch, '\n' | '\t') {
            ch
        } else if is_bad {
            '.'
        } else {
            ch
        });
    }

    let utf8 = raw.as_bytes();
    assert_eq!(
        text_decode::to_display_with(utf8, TextEncodingMode::Utf8, false),
        exp_no_nl
    );
    assert_eq!(
        text_decode::to_display_with(utf8, TextEncodingMode::Utf8, true),
        exp_preserve
    );
}

#[test]
fn perf_06_stream_text_decoder_large_split_packet_and_dense_gbk_tail() {
    let long_text = "串口高速零分配流式解码测试🚀".repeat(25);
    let utf8 = long_text.as_bytes();
    let cut = 2; // '串' is 3 bytes in UTF-8
    let mut dec = StreamTextDecoder::new();
    let p1 = dec.decode(&utf8[..cut], TextEncodingMode::Auto, true);
    let p2 = dec.decode(&utf8[cut..], TextEncodingMode::Auto, true);
    let tail = dec.flush(TextEncodingMode::Auto, true);
    assert_eq!(format!("{p1}{p2}{tail}"), long_text);

    // Dense Chinese GBK split on odd 7-byte boundaries
    let dense_cn = "育种恒温箱传感器遥测帧数据流".repeat(30);
    let (gbk_bytes, _, _) = encoding_rs::GBK.encode(&dense_cn);
    let mut gbk_dec = StreamTextDecoder::new();
    let mut out = String::new();
    for chunk in gbk_bytes.chunks(7) {
        out.push_str(&gbk_dec.decode(chunk, TextEncodingMode::Gbk, true));
    }
    out.push_str(&gbk_dec.flush(TextEncodingMode::Gbk, true));
    assert_eq!(out, dense_cn);
}

// ==================== 3. Checksums buffer overload ====================

#[test]
fn perf_07_checksums_compute_into_matches_heap_and_verifies() {
    let data = b"123456789_SerialTool_v1.6.0";
    let mut dst = [0u8; 8];
    let algs = [
        ChecksumAlgorithm::None,
        ChecksumAlgorithm::Xor,
        ChecksumAlgorithm::Sum8,
        ChecksumAlgorithm::Crc8,
        ChecksumAlgorithm::Crc16Modbus,
        ChecksumAlgorithm::Crc16CcittFalse,
        ChecksumAlgorithm::Crc32,
    ];
    for alg in algs {
        let expected = checksum::compute(alg, data);
        let written = checksum::compute_into(alg, data, &mut dst);
        assert_eq!(written, expected.len());
        assert_eq!(&dst[..written], expected.as_slice());
    }

    let panic_res = std::panic::catch_unwind(|| {
        let mut tiny = [0u8; 1];
        checksum::compute_into(ChecksumAlgorithm::Crc16Modbus, data, &mut tiny);
    });
    assert!(panic_res.is_err());

    assert!(!checksum::verify(ChecksumAlgorithm::Crc32, &[0x01, 0x02]));

    let mut valid_frame = data.to_vec();
    valid_frame.extend_from_slice(&checksum::compute(ChecksumAlgorithm::Crc16Modbus, data));
    for _ in 0..100 {
        checksum::compute_into(ChecksumAlgorithm::Crc32, data, &mut dst);
        assert!(checksum::verify(ChecksumAlgorithm::Crc16Modbus, &valid_frame));
    }
}

// ==================== 4. MultiFrameParser arbitration & embedded footer ====================

#[test]
fn perf_08_multi_frame_parser_shared_header_arbitration_and_embedded_footer() {
    let presets = FrameTemplate::default_presets();
    let mut multi = MultiFrameParser::new(vec![presets[0].clone(), presets[1].clone()]).unwrap();

    let req_bytes = hex::try_parse(Some(&presets[1].sample_hex)).unwrap();
    let resp_bytes = hex::try_parse(Some(&presets[0].sample_hex)).unwrap();
    let mut combined = req_bytes;
    combined.extend_from_slice(&resp_bytes);

    let emitted = multi.feed(&combined);

    assert_eq!(emitted.len(), 2);
    assert!(emitted[0].ok);
    assert_eq!(emitted[0].template_name, presets[1].name);
    assert!(emitted[1].ok);
    assert_eq!(emitted[1].template_name, presets[0].name);

    // Footer-scan template with fake 0xED inside payload
    let em_tpl = &presets[3];
    let payload_fake_footers = [0xED, 0x11, 0xED, 0xED, 0x22];
    let sample_hex =
        FrameTester::build_sample_hex(em_tpl, Some(&payload_fake_footers), Some(&[0x12]));
    let em_frame = hex::try_parse(Some(&sample_hex)).unwrap();

    let mut em_parser = FrameParser::new(em_tpl.clone()).unwrap();
    let em_list = em_parser.feed(&em_frame);
    assert_eq!(em_list.len(), 1);
    assert!(em_list[0].ok);
    assert_eq!(em_list[0].raw, em_frame);

    // Bad CRC frame followed immediately by good frame -> resyncs with Chinese diagnostic
    let normal_hex =
        FrameTester::build_sample_hex(em_tpl, Some(&[0x11, 0x22, 0x33]), Some(&[0x12]));
    let normal_frame = hex::try_parse(Some(&normal_hex)).unwrap();
    let mut corrupted = normal_frame.clone();
    let crc_pos = corrupted.len() - 2;
    corrupted[crc_pos] ^= 0xFF;

    let mut stream = corrupted;
    stream.extend_from_slice(&normal_frame);
    let em_list = em_parser.feed(&stream);
    assert_eq!(em_list.len(), 2);
    assert!(!em_list[0].ok);
    assert!(em_list[0].error.contains("校验错误(期望"));
    assert!(em_list[1].ok);
}

// ==================== 5. RxTimeoutAssembler single-chunk fast path ====================

#[test]
fn perf_09_rx_timeout_assembler_single_chunk_flush_exact() {
    let mut asm = RxTimeoutAssembler::default();
    let t0 = 1_000_000u64;
    let original = vec![0xAA, 0x55, 0x01, 0x02];

    assert!(asm.feed_ms(t0, &original, 20).is_none());
    let flushed = asm
        .flush_if_due_ms(t0 + 25, 20)
        .expect("must flush after timeout");
    assert_eq!(flushed.bytes, original);
    assert_eq!(flushed.timestamp_ms, t0);
}

// ==================== 6. UartWaveDecoder monotonic cursor (4 rates) + FormatByte ====================

macro_rules! uart_cursor_test {
    ($name:ident, $actual_baud:expr, $decode_baud:expr) => {
        #[test]
        fn $name() {
            // Deterministic LCG matching 128 pseudo-random bytes
            let mut seed = 42u64;
            let mut data = [0u8; 128];
            for b in &mut data {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *b = (seed >> 33) as u8;
            }

            let mut edges: Vec<WaveEdge> = Vec::new();
            let mut prev_level = 1;
            let mut t = 0.0005;
            for (idx, chunk) in data.chunks(8).enumerate() {
                t = UartWaveDecoder::encode_bytes(
                    chunk,
                    t,
                    $actual_baud,
                    &mut prev_level,
                    &mut edges,
                    ((idx * 8) % 3) as f64 * 0.25,
                );
                t += 0.0002;
            }

            let decoded = UartWaveDecoder::decode(&edges, $decode_baud);
            assert!(!decoded.is_empty());
            let bit_sec = 1.0 / ($decode_baud as f64);
            for d in &decoded {
                for k in 0..10 {
                    let expected = UartWaveDecoder::level_at(
                        &edges,
                        d.start_sec + (k as f64 + 0.5) * bit_sec,
                    ) as u8;
                    assert_eq!(d.bits[k], expected);
                }
            }
        }
    };
}

uart_cursor_test!(perf_10_uart_cursor_115200_115200, 115_200, 115_200);
uart_cursor_test!(perf_11_uart_cursor_115200_57600, 115_200, 57_600);
uart_cursor_test!(perf_12_uart_cursor_115200_230400, 115_200, 230_400);
uart_cursor_test!(perf_13_uart_cursor_921600_115200, 921_600, 115_200);

#[test]
fn perf_14_uart_wave_decoder_format_byte_static_lookup() {
    for b in 0u8..=255 {
        let a = UartWaveDecoder::format_byte(b, true, false, false);
        let c = UartWaveDecoder::format_byte(b, true, true, true);
        let d = UartWaveDecoder::format_byte(b, false, false, false);
        let e = UartWaveDecoder::format_byte(b, false, true, true);
        assert_eq!(a.len(), 2);
        assert!(c.starts_with("0x") && c.ends_with('!'));
        assert!(!d.is_empty());
        assert!(e.ends_with('!'));
    }
}

// ==================== 7. FieldPlot & AutoReply hot path ====================

#[test]
fn perf_15_field_plot_and_auto_reply_mutation_and_hot_path() {
    let frame = ParsedFrame {
        ts: SystemTime::UNIX_EPOCH,
        raw: vec![0xAA, 0x55, 0x81, 0x09, 0xE3, 0x11, 0x22],
        ok: true,
        error: String::new(),
        template_name: "T1".to_string(),
        command_offset: 2,
        payload_offset: 3,
        payload_length: 2,
    };

    let mut plot = FieldPlotConfig {
        enabled: true,
        template: "T1".to_string(),
        command_hex: "81".to_string(),
        offset: 0,
        width: 2,
        big_endian: true,
        signed: true,
        scale: 0.01,
        ..Default::default()
    };
    let val = FieldPlotEvaluator::evaluate(&plot, &frame).unwrap();
    assert!((val - 25.31).abs() < 1e-4);

    plot.command_hex = "ZZ".to_string();
    assert!(FieldPlotEvaluator::evaluate(&plot, &frame).is_none());
    plot.command_hex = "82".to_string();
    assert!(FieldPlotEvaluator::evaluate(&plot, &frame).is_none());
    plot.command_hex = "81".to_string();
    assert!(FieldPlotEvaluator::evaluate(&plot, &frame).is_some());

    let mut rule = AutoReplyRule {
        enabled: true,
        template: "T1".to_string(),
        command_hex: "81".to_string(),
        match_hex: "09 E3".to_string(),
        reply_hex: "AA 55 00".to_string(),
        ..Default::default()
    };
    assert!(AutoReplyMatcher::is_match(&rule, &frame));
    rule.match_hex = "FF FF".to_string();
    assert!(!AutoReplyMatcher::is_match(&rule, &frame));
    rule.match_hex = "09 E3".to_string();
    assert!(AutoReplyMatcher::is_match(&rule, &frame));

    for _ in 0..200 {
        assert!(FieldPlotEvaluator::evaluate(&plot, &frame).is_some());
        assert!(AutoReplyMatcher::is_match(&rule, &frame));
    }
}

// ==================== 8. FrameTester scientific scale & ASCII summary ====================

#[test]
fn perf_16_frame_tester_format_sub_field_summary_scientific_and_ascii() {
    let tpl = FrameTemplate {
        name: "SciTest".to_string(),
        header: "AA".to_string(),
        checksum: "xor".to_string(),
        fields: vec![
            FrameField {
                kind: "cmd".to_string(),
                size: 1,
                ..Default::default()
            },
            FrameField {
                kind: "data".to_string(),
                data_fixed_size: 8,
                sub_fields: vec![
                    PayloadSubField {
                        name: "u_sci".to_string(),
                        data_type: "u16".to_string(),
                        offset: 0,
                        length: 0,
                        big_endian: true,
                        scale: 1e-5,
                        unit: "A".to_string(),
                        ..Default::default()
                    },
                    PayloadSubField {
                        name: "f_val".to_string(),
                        data_type: "f32".to_string(),
                        offset: 2,
                        length: 0,
                        big_endian: false,
                        scale: 1.0,
                        unit: "V".to_string(),
                        ..Default::default()
                    },
                    PayloadSubField {
                        name: "tag".to_string(),
                        data_type: "ascii".to_string(),
                        offset: 6,
                        length: 2,
                        big_endian: true,
                        scale: 1.0,
                        unit: String::new(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let mut payload = [0u8; 8];
    payload[0] = 0x00;
    payload[1] = 0x19; // 25 * 1e-5 = 0.00025
    payload[2..6].copy_from_slice(&3.3f32.to_le_bytes());
    payload[6] = b'O';
    payload[7] = 0;

    let raw_hex = FrameTester::build_sample_hex(&tpl, Some(&payload), Some(&[0x01]));
    let raw_bytes = hex::try_parse(Some(&raw_hex)).unwrap();
    let mut parser = FrameParser::new(tpl.clone()).unwrap();
    let parsed_list = parser.feed(&raw_bytes);
    let parsed = parsed_list.into_iter().next().expect("frame parsed");

    let summary_from_tpl = FrameTester::format_sub_field_summary(&tpl, &parsed);
    let summary_direct =
        FrameTester::format_sub_field_summary_from_payload(&tpl.fields[1].sub_fields, &payload);
    assert_eq!(summary_from_tpl, summary_direct);
    assert_eq!(summary_direct, "u_sci=0.00025A  f_val=3.3V  tag=O");
}
