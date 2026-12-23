//! 1:1 golden tests for Pass A core primitives:
//! - ChecksumTests (16 cases)
//! - HexTests (36 cases)
//! - TextDecodeTests (10 cases)
//! - RxFilterTests (31 cases)
//! - RxTextSearchTests (40 cases)
//! Total: 133 test cases.

use std::time::{Duration, Instant};

use encoding_rs::GBK;
use serialtool_core::checksum::{self, ChecksumAlgorithm};
use serialtool_core::hex::{self, HexErrorKind, HexErrorSpan};
use serialtool_core::rx_filter::{
    self, ByteSpan, CompiledRxFilter, FilterEncoding, HexRenderSegment, ParsedFrameByteRanges,
    RxFilterMode, TextSpan,
};
use serialtool_core::rx_search::{RxSearchOptions, RxTextSearch, slice_by_char_span};
use serialtool_core::text_decode::{self, StreamTextDecoder, TextEncodingMode};

fn gbk_bytes(s: &str) -> Vec<u8> {
    let (cow, _, _) = GBK.encode(s);
    cow.into_owned()
}

fn parse_compact_hex(s: &str) -> Vec<u8> {
    hex::try_parse(Some(s)).expect("valid compact hex")
}

// ==================== ChecksumTests (16 cases) ====================

mod checksum_tests {
    use super::*;
    const CHECK: &[u8] = b"123456789";

    macro_rules! std_vec_test {
        ($name:ident, $alg:expr, $expected:expr) => {
            #[test]
            fn $name() {
                let v = checksum::compute($alg, CHECK);
                assert_eq!(parse_compact_hex($expected), v);
            }
        };
    }

    std_vec_test!(standard_vector_xor, ChecksumAlgorithm::Xor, "31");
    std_vec_test!(standard_vector_sum8, ChecksumAlgorithm::Sum8, "DD");
    std_vec_test!(standard_vector_crc8, ChecksumAlgorithm::Crc8, "F4");
    std_vec_test!(standard_vector_crc16_modbus, ChecksumAlgorithm::Crc16Modbus, "374B");
    std_vec_test!(standard_vector_crc16_ccitt_false, ChecksumAlgorithm::Crc16CcittFalse, "29B1");
    std_vec_test!(standard_vector_crc32, ChecksumAlgorithm::Crc32, "CBF43926");

    macro_rules! size_of_test {
        ($name:ident, $alg:expr, $size:expr) => {
            #[test]
            fn $name() {
                assert_eq!($size, checksum::size_of($alg));
            }
        };
    }

    size_of_test!(size_of_none, ChecksumAlgorithm::None, 0);
    size_of_test!(size_of_xor, ChecksumAlgorithm::Xor, 1);
    size_of_test!(size_of_sum8, ChecksumAlgorithm::Sum8, 1);
    size_of_test!(size_of_crc8, ChecksumAlgorithm::Crc8, 1);
    size_of_test!(size_of_crc16_modbus, ChecksumAlgorithm::Crc16Modbus, 2);
    size_of_test!(size_of_crc16_ccitt_false, ChecksumAlgorithm::Crc16CcittFalse, 2);
    size_of_test!(size_of_crc32, ChecksumAlgorithm::Crc32, 4);

    #[test]
    fn verify_accepts_appended_checksum() {
        for alg in [
            ChecksumAlgorithm::Xor,
            ChecksumAlgorithm::Sum8,
            ChecksumAlgorithm::Crc8,
            ChecksumAlgorithm::Crc16Modbus,
            ChecksumAlgorithm::Crc16CcittFalse,
            ChecksumAlgorithm::Crc32,
        ] {
            let mut frame = CHECK.to_vec();
            frame.extend_from_slice(&checksum::compute(alg, CHECK));
            assert!(checksum::verify(alg, &frame), "{alg:?}");
        }
    }

    #[test]
    fn verify_rejects_corrupted() {
        let mut frame = CHECK.to_vec();
        frame.extend_from_slice(&checksum::compute(ChecksumAlgorithm::Crc16Modbus, CHECK));
        *frame.last_mut().unwrap() ^= 0xFF;
        assert!(!checksum::verify(ChecksumAlgorithm::Crc16Modbus, &frame));
    }

    #[test]
    fn empty_input() {
        assert_eq!(vec![0x00], checksum::compute(ChecksumAlgorithm::Xor, &[]));
        assert_eq!(vec![0x00], checksum::compute(ChecksumAlgorithm::Sum8, &[]));
    }
}

// ==================== HexTests (36 cases) ====================

mod hex_tests {
    use super::*;

    macro_rules! tolerant_parse_test {
        ($name:ident, $input:expr, $expected:expr) => {
            #[test]
            fn $name() {
                let bytes = hex::try_parse(Some($input)).expect("valid hex");
                assert_eq!($expected.as_slice(), bytes.as_slice());
            }
        };
    }

    tolerant_parse_test!(parse_tolerant_spaces, "AA 55 01", [0xAA, 0x55, 0x01]);
    tolerant_parse_test!(parse_tolerant_lower_mixed, "aa55 01", [0xAA, 0x55, 0x01]);
    tolerant_parse_test!(parse_tolerant_dash_comma_nl, "AA-55,0F\n01", [0xAA, 0x55, 0x0F, 0x01]);
    tolerant_parse_test!(parse_tolerant_colon, "Aa:b5", [0xAA, 0xB5]);

    #[test]
    fn parse_empty_returns_empty_array() {
        assert_eq!(hex::try_parse(Some("")), Some(Vec::new()));
        assert_eq!(hex::try_parse(None), Some(Vec::new()));
    }

    macro_rules! invalid_parse_test {
        ($name:ident, $input:expr) => {
            #[test]
            fn $name() {
                assert!(hex::try_parse(Some($input)).is_none());
            }
        };
    }

    invalid_parse_test!(parse_invalid_odd, "AA5");
    invalid_parse_test!(parse_invalid_gg, "GG");
    invalid_parse_test!(parse_invalid_mixed, "AA 0G");
    invalid_parse_test!(parse_invalid_0x_prefix, "0x55");

    #[test]
    fn encode_uppercase_space_separated() {
        assert_eq!("AA 55 01", hex::encode(&[0xAA, 0x55, 0x01]));
        assert_eq!("", hex::encode(&[]));
    }

    #[test]
    fn encode_roundtrip_with_parse() {
        let bytes = hex::try_parse(Some("AA 55 01")).unwrap();
        assert_eq!("AA 55 01", hex::encode(&bytes));
    }

    #[test]
    fn to_ascii_printable_and_dot() {
        assert_eq!("A..z", hex::to_ascii(&[0x41, 0x01, 0x7F, 0x7A]));
        assert_eq!("", hex::to_ascii(&[]));
    }

    #[test]
    fn try_parse_detailed_valid_and_empty_returns_ok() {
        let bytes = hex::try_parse_detailed(Some("AA 55,01-0F:a0")).unwrap();
        assert_eq!(vec![0xAA, 0x55, 0x01, 0x0F, 0xA0], bytes);

        assert!(hex::try_parse_detailed(Some("  ,-: ")).unwrap().is_empty());
        assert!(hex::try_parse_detailed(None).unwrap().is_empty());
    }

    macro_rules! detailed_invalid_char_test {
        ($name:ident, $input:expr, $pos:expr, $ch:expr) => {
            #[test]
            fn $name() {
                let err = hex::try_parse_detailed(Some($input)).unwrap_err();
                assert!(err.contains($pos), "err={err}");
                assert!(err.contains($ch), "err={err}");
            }
        };
    }

    detailed_invalid_char_test!(detailed_invalid_char_1, "AA 0G", "第 5 个字符", "'G'");
    detailed_invalid_char_test!(detailed_invalid_char_2, "AA G", "第 4 个字符", "'G'");
    detailed_invalid_char_test!(detailed_invalid_char_3, "0x55", "第 2 个字符", "'x'");

    macro_rules! detailed_odd_test {
        ($name:ident, $input:expr, $pos:expr) => {
            #[test]
            fn $name() {
                let err = hex::try_parse_detailed(Some($input)).unwrap_err();
                assert!(err.contains($pos), "err={err}");
                assert!(err.contains("奇数"), "err={err}");
            }
        };
    }

    detailed_odd_test!(detailed_odd_1, "AA5", "第 3 个字符");
    detailed_odd_test!(detailed_odd_2, "AA 5", "第 4 个字符");
    detailed_odd_test!(detailed_odd_3, "F", "第 1 个字符");

    macro_rules! format_input_test {
        ($name:ident, $raw:expr, $caret:expr, $exp_text:expr, $exp_caret:expr) => {
            #[test]
            fn $name() {
                let res = hex::format_input(Some($raw), $caret, false);
                assert_eq!($exp_text, res.text);
                assert_eq!($exp_caret, res.caret_index);
            }
        };
    }

    format_input_test!(format_1, "aaaaaa", 6, "aa aa aa", 8);
    format_input_test!(format_2, "aaaaaaa", 7, "aa aa aa a", 10);
    format_input_test!(format_3, "aaggffee", 8, "aa gg ff ee", 11);
    format_input_test!(format_4, "AA5501", 6, "AA 55 01", 8);
    format_input_test!(format_5, "01,02-03:04", 11, "01 02 03 04", 11);
    format_input_test!(format_6, "a", 1, "a", 1);
    format_input_test!(format_7, "aa", 2, "aa", 2);
    format_input_test!(format_8, "aaa", 3, "aa a", 4);
    format_input_test!(format_9, "aa aaa", 6, "aa aa a", 7);
    format_input_test!(format_10, "aa  bb   cc", 11, "aa bb cc", 8);
    format_input_test!(format_11, "", 0, "", 0);

    #[test]
    fn format_input_keep_trailing_space_only_when_manually_typed_at_even_boundary() {
        let r1 = hex::format_input(Some("aa "), 3, true);
        assert_eq!("aa ", r1.text);
        assert_eq!(3, r1.caret_index);

        let r2 = hex::format_input(Some("aa  "), 4, true);
        assert_eq!("aa ", r2.text);
        assert_eq!(3, r2.caret_index);

        let r_odd = hex::format_input(Some("a "), 2, true);
        assert_eq!("a", r_odd.text);
        assert_eq!(1, r_odd.caret_index);

        let r_back = hex::format_input(Some("aa "), 3, false);
        assert_eq!("aa", r_back.text);
        assert_eq!(2, r_back.caret_index);

        let r_mid = hex::format_input(Some("aa  bb"), 3, true);
        assert_eq!("aa bb", r_mid.text);
        assert_eq!(3, r_mid.caret_index);
    }

    #[test]
    fn format_input_middle_insert_and_multiline_preserves_caret_and_newlines() {
        let mid1 = hex::format_input(Some("afa bb"), 2, false);
        assert_eq!("af ab b", mid1.text);
        assert_eq!(2, mid1.caret_index);

        let mid2 = hex::format_input(Some("aff ab b"), 3, false);
        assert_eq!("af fa bb", mid2.text);
        assert_eq!(4, mid2.caret_index);

        let multi = hex::format_input(Some("aa55\r\n0102"), 10, false);
        assert_eq!("aa 55\r\n01 02", multi.text);
        assert_eq!(12, multi.caret_index);

        let trailing_nl = hex::format_input(Some("aa55\r\n"), 6, false);
        assert_eq!("aa 55\r\n", trailing_nl.text);
        assert_eq!(7, trailing_nl.caret_index);
    }

    #[test]
    fn diagnose_valid_hex_no_errors() {
        let d = hex::diagnose(Some("aa aa aa"));
        assert!(d.is_valid);
        assert!(!d.has_invalid_char);
        assert!(!d.has_odd_nibble);
        assert_eq!(3, d.byte_count);
        assert!(d.error_message.is_none());
        assert!(d.error_spans.is_empty());
    }

    #[test]
    fn diagnose_odd_nibble_only() {
        let d = hex::diagnose(Some("aa aa aa a"));
        assert!(!d.is_valid);
        assert!(!d.has_invalid_char);
        assert!(d.has_odd_nibble);
        assert_eq!(3, d.byte_count);
        assert_eq!(
            vec![HexErrorSpan {
                start: 9,
                length: 1,
                kind: HexErrorKind::OddNibble
            }],
            d.error_spans
        );
    }

    #[test]
    fn diagnose_invalid_chars() {
        let d = hex::diagnose(Some("aa gg ff ee"));
        assert!(!d.is_valid);
        assert!(d.has_invalid_char);
        assert!(!d.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 3,
                length: 2,
                kind: HexErrorKind::InvalidChar
            }],
            d.error_spans
        );
        assert!(d.error_message.as_deref().unwrap().contains("'g'"));
    }

    #[test]
    fn diagnose_first_error_only_reveals_next_error_after_fix() {
        let d1 = hex::diagnose(Some("aa gg ff e"));
        assert!(d1.has_invalid_char);
        assert!(d1.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 3,
                length: 2,
                kind: HexErrorKind::InvalidChar
            }],
            d1.error_spans
        );

        let d1_fixed = hex::diagnose(Some("aa 11 ff e"));
        assert!(!d1_fixed.has_invalid_char);
        assert!(d1_fixed.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 9,
                length: 1,
                kind: HexErrorKind::OddNibble
            }],
            d1_fixed.error_spans
        );

        let d2 = hex::diagnose(Some("aa aa aa g"));
        assert!(d2.has_invalid_char);
        assert!(d2.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 9,
                length: 1,
                kind: HexErrorKind::InvalidChar
            }],
            d2.error_spans
        );

        let d3 = hex::diagnose(Some("aa gf ff"));
        assert!(d3.has_invalid_char);
        assert!(!d3.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 3,
                length: 1,
                kind: HexErrorKind::InvalidChar
            }],
            d3.error_spans
        );

        let d4 = hex::diagnose(Some("aa gg zz ee"));
        assert_eq!(
            vec![HexErrorSpan {
                start: 3,
                length: 2,
                kind: HexErrorKind::InvalidChar
            }],
            d4.error_spans
        );

        let d4_next = hex::diagnose(Some("aa 22 zz ee"));
        assert_eq!(
            vec![HexErrorSpan {
                start: 6,
                length: 2,
                kind: HexErrorKind::InvalidChar
            }],
            d4_next.error_spans
        );

        let d5 = hex::diagnose(Some("aa a\r\nbb"));
        assert!(!d5.has_invalid_char);
        assert!(d5.has_odd_nibble);
        assert_eq!(
            vec![HexErrorSpan {
                start: 3,
                length: 1,
                kind: HexErrorKind::OddNibble
            }],
            d5.error_spans
        );
    }
}

// ==================== TextDecodeTests (10 cases) ====================

mod text_decode_tests {
    use super::*;

    #[test]
    fn pure_ascii_passthrough() {
        assert_eq!("Hello 123", text_decode::to_display(b"Hello 123"));
    }

    #[test]
    fn utf8_chinese_decoded() {
        assert_eq!("育种测试", text_decode::to_display("育种测试".as_bytes()));
    }

    #[test]
    fn gbk_chinese_decoded() {
        let bytes = gbk_bytes("育种温度 25.6C");
        assert_eq!("育种温度 25.6C", text_decode::to_display(&bytes));
    }

    #[test]
    fn control_chars_dots() {
        assert_eq!(
            "A....B",
            text_decode::to_display(&[0x41, 0x01, 0x0D, 0x0A, 0x7F, 0x42])
        );
    }

    #[test]
    fn mixed_chinese_and_control() {
        let mut bytes = vec![0x01];
        bytes.extend_from_slice(&gbk_bytes("种"));
        bytes.push(0x00);
        assert_eq!(".种.", text_decode::to_display(&bytes));
    }

    #[test]
    fn empty_input() {
        assert_eq!("", text_decode::to_display(&[]));
    }

    #[test]
    fn to_display_explicit_encoding_and_preserve_newlines() {
        let gbk_b = gbk_bytes("第一行\r\n第二\t行\x01完");
        assert_eq!(
            "第一行\n第二\t行.完",
            text_decode::to_display_with(&gbk_b, TextEncodingMode::Gbk, true)
        );

        let utf8_b = "行1\r\n行2\r行3\t\x02".as_bytes();
        assert_eq!(
            "行1\n行2\n行3\t.",
            text_decode::to_display_with(utf8_b, TextEncodingMode::Utf8, true)
        );
    }

    #[test]
    fn stream_text_decoder_split_utf8_across_packets() {
        let full = "育种测试🚀完成".as_bytes();
        let mut dec_utf8 = StreamTextDecoder::new();
        let mut dec_auto = StreamTextDecoder::new();

        let mut sb_utf8 = String::new();
        let mut sb_auto = String::new();
        for &b in full {
            sb_utf8.push_str(&dec_utf8.decode(&[b], TextEncodingMode::Utf8, true));
            sb_auto.push_str(&dec_auto.decode(&[b], TextEncodingMode::Auto, true));
        }
        sb_utf8.push_str(&dec_utf8.flush(TextEncodingMode::Utf8, true));
        sb_auto.push_str(&dec_auto.flush(TextEncodingMode::Auto, true));

        assert_eq!("育种测试🚀完成", sb_utf8);
        assert_eq!("育种测试🚀完成", sb_auto);
    }

    #[test]
    fn stream_text_decoder_split_gbk_across_packets() {
        let full = gbk_bytes("OK:育种温度25.6度");
        let mut dec_gbk = StreamTextDecoder::new();
        let mut dec_auto = StreamTextDecoder::new();

        let mut sb_gbk = String::new();
        let mut sb_auto = String::new();
        for &b in &full {
            sb_gbk.push_str(&dec_gbk.decode(&[b], TextEncodingMode::Gbk, true));
            sb_auto.push_str(&dec_auto.decode(&[b], TextEncodingMode::Auto, true));
        }
        sb_gbk.push_str(&dec_gbk.flush(TextEncodingMode::Gbk, true));
        sb_auto.push_str(&dec_auto.flush(TextEncodingMode::Auto, true));

        assert_eq!("OK:育种温度25.6度", sb_gbk);
        assert_eq!("OK:育种温度25.6度", sb_auto);
    }

    #[test]
    fn stream_text_decoder_split_crlf_and_reset() {
        let mut dec = StreamTextDecoder::new();
        let p1 = dec.decode(b"line1\r", TextEncodingMode::Utf8, true);
        let p2 = dec.decode(b"\nline2\r", TextEncodingMode::Utf8, true);
        let p3 = dec.decode(b"line3", TextEncodingMode::Utf8, true);
        assert_eq!("line1\nline2\nline3", format!("{p1}{p2}{p3}"));

        assert_eq!("", dec.decode(&[0xE6, 0xB5], TextEncodingMode::Utf8, true));
        dec.reset();
        assert_eq!("AB", dec.decode(b"AB", TextEncodingMode::Utf8, true));
    }
}

// ==================== RxFilterTests (31 cases) ====================

mod rx_filter_tests {
    use super::*;
    const HAY: &[u8] = &[0xAA, 0x55, 0x01, 0x02];

    #[test]
    fn empty_needle_null_matches() {
        assert!(rx_filter::is_match(None, HAY));
    }
    #[test]
    fn empty_needle_empty_matches() {
        assert!(rx_filter::is_match(Some(""), HAY));
    }
    #[test]
    fn empty_needle_spaces_matches() {
        assert!(rx_filter::is_match(Some("   "), HAY));
    }
    #[test]
    fn empty_hay_never_matches() {
        assert!(!rx_filter::is_match(Some("AA"), &[]));
    }

    macro_rules! hex_sub_test {
        ($name:ident, $needle:expr, $expected:expr) => {
            #[test]
            fn $name() {
                assert_eq!($expected, rx_filter::is_match(Some($needle), HAY));
            }
        };
    }

    hex_sub_test!(hex_sub_1, "AA 55", true);
    hex_sub_test!(hex_sub_2, "aa55", true);
    hex_sub_test!(hex_sub_3, "aa,55-01", true);
    hex_sub_test!(hex_sub_4, "5501", true);
    hex_sub_test!(hex_non_1, "AB 55", false);
    hex_sub_test!(hex_non_2, "AA 56", false);
    hex_sub_test!(hex_non_3, "0102AA", false);

    #[test]
    fn odd_hex_digits_falls_back_to_text() {
        assert!(!rx_filter::is_match(Some("A"), HAY));
        assert!(rx_filter::is_match(Some("hel"), b"hello"));
    }

    #[test]
    fn text_needle_matches_decoded_text() {
        let data = gbk_bytes("育种数据");
        assert!(rx_filter::is_match(Some("育种"), &data));
        assert!(!rx_filter::is_match(Some("灌溉"), &data));
    }

    #[test]
    fn normalize_hex_strips_separators_and_uppercases() {
        assert_eq!("AA5501", rx_filter::normalize_hex("aa 55,01"));
        assert_eq!("", rx_filter::normalize_hex(" - : "));
    }

    hex_sub_test!(cross_nibble_1, "A5", false);
    hex_sub_test!(cross_nibble_2, "50", false);
    hex_sub_test!(cross_nibble_3, "A5 50", false);
    hex_sub_test!(cross_nibble_4, "10", false);

    #[test]
    fn separator_only_needle_falls_back_to_text() {
        assert!(rx_filter::is_match(Some("-"), b"A-B"));
        assert!(!rx_filter::is_match(Some("-"), b"AB"));
    }

    #[test]
    fn hex_like_ascii_word_matches_case_insensitive_text() {
        assert!(rx_filter::is_match(Some("dead"), b"DeadBeef"));
    }

    #[test]
    fn compiled_rx_filter_predecoded_and_byte_aligned() {
        let empty = CompiledRxFilter::compile(Some("   "));
        assert!(empty.is_empty());
        assert!(empty.is_match(&[], None));

        let hex_f = CompiledRxFilter::compile(Some("AA 55"));
        assert!(!hex_f.is_empty());
        assert!(hex_f.is_match(HAY, None));
        assert!(!CompiledRxFilter::compile(Some("A5")).is_match(HAY, None));

        let text_f = CompiledRxFilter::compile(Some("热切换"));
        assert!(text_f.is_match(&[], Some("已从 COM1 热切换到 COM2")));
        assert!(!text_f.is_match(&[], Some("已断开")));
        assert!(!text_f.is_match(&[], None));
    }

    #[test]
    fn compiled_rx_filter_exposes_metadata() {
        let empty = CompiledRxFilter::compile(Some("  \t "));
        assert!(empty.is_empty());
        assert_eq!("", empty.needle_text());
        assert!(!empty.has_hex_bytes());
        assert_eq!(RxFilterMode::None, empty.mode());

        let hex_and_text = CompiledRxFilter::compile(Some("  aa 55  "));
        assert!(!hex_and_text.is_empty());
        assert_eq!("aa 55", hex_and_text.needle_text());
        assert!(hex_and_text.has_hex_bytes());
        assert_eq!(RxFilterMode::HexAndText, hex_and_text.mode());
        assert_eq!(&[0xAA, 0x55], hex_and_text.hex_bytes());

        let text_only = CompiledRxFilter::compile(Some("  OK "));
        assert!(!text_only.is_empty());
        assert_eq!("OK", text_only.needle_text());
        assert!(!text_only.has_hex_bytes());
        assert_eq!(RxFilterMode::TextOnly, text_only.mode());

        let odd_hex = CompiledRxFilter::compile(Some("A"));
        assert!(!odd_hex.has_hex_bytes());
        assert_eq!(RxFilterMode::TextOnly, odd_hex.mode());
    }

    #[test]
    fn parsed_frame_byte_ranges_handles_command_and_no_command() {
        let with_cmd = ParsedFrameByteRanges::from_offsets(7, 2, 4, 2);
        assert_eq!(
            ParsedFrameByteRanges {
                header_end: 2,
                cmd_start: 2,
                cmd_end: 4,
                payload_start: 4,
                payload_end: 6,
                tail_start: 6,
            },
            with_cmd
        );
        let segs = with_cmd.build_hex_segments(7, 10, 3);
        assert_eq!(
            vec![
                HexRenderSegment::new(0, 2, 10),
                HexRenderSegment::new(2, 4, 18),
                HexRenderSegment::new(4, 6, 26),
                HexRenderSegment::new(6, 7, 34),
            ],
            segs
        );

        let no_cmd = ParsedFrameByteRanges::from_offsets(6, -1, 3, 2);
        assert_eq!(
            ParsedFrameByteRanges {
                header_end: 3,
                cmd_start: 3,
                cmd_end: 3,
                payload_start: 3,
                payload_end: 5,
                tail_start: 5,
            },
            no_cmd
        );
        let segs_nc = no_cmd.build_hex_segments(6, 0, 3);
        assert_eq!(
            vec![
                HexRenderSegment::new(0, 3, 0),
                HexRenderSegment::new(3, 5, 11),
                HexRenderSegment::new(5, 6, 19),
            ],
            segs_nc
        );

        let clamped = ParsedFrameByteRanges::from_offsets(4, -1, 10, 10);
        assert_eq!(
            ParsedFrameByteRanges {
                header_end: 4,
                cmd_start: 4,
                cmd_end: 4,
                payload_start: 4,
                payload_end: 4,
                tail_start: 4,
            },
            clamped
        );
    }

    #[test]
    fn matches_parsed_frame_meta() {
        let empty = CompiledRxFilter::compile(Some(""));
        assert!(!empty.matches_parsed_frame_meta(Some("Modbus"), Some("temp=25.5"), Some("校验错误")));

        let f_tpl = CompiledRxFilter::compile(Some("modbus"));
        assert!(f_tpl.matches_parsed_frame_meta(Some("Modbus-RTU"), None, None));
        assert!(!f_tpl.matches_parsed_frame_meta(Some("Sensor"), Some("temp=25"), Some("")));

        let f_bracket = CompiledRxFilter::compile(Some("[modbus]"));
        assert!(f_bracket.matches_parsed_frame_meta(Some("Modbus"), None, None));
        assert!(!f_bracket.matches_parsed_frame_meta(Some(""), None, None));

        let f_sum = CompiledRxFilter::compile(Some("TEMP=25"));
        assert!(f_sum.matches_parsed_frame_meta(Some("Sensor"), Some("temp=25.5°C"), None));

        let f_err = CompiledRxFilter::compile(Some("校验错误"));
        assert!(f_err.matches_parsed_frame_meta(Some("Sensor"), None, Some("校验错误(期望 AA 实际 BB)")));
    }

    #[test]
    fn find_text_spans_non_overlapping_and_capped_at_64() {
        let empty = CompiledRxFilter::compile(Some("  "));
        assert!(empty.find_text_spans(Some("hello"), 64).is_empty());

        let f = CompiledRxFilter::compile(Some("aa"));
        assert_eq!(
            vec![TextSpan::new(0, 2), TextSpan::new(2, 2)],
            f.find_text_spans(Some("AaAaA"), 64)
        );

        let repeated = "OK ".repeat(100);
        let ok_f = CompiledRxFilter::compile(Some("ok"));
        let capped = ok_f.find_text_spans(Some(&repeated), 64);
        assert_eq!(64, capped.len());
        assert_eq!(TextSpan::new(0, 2), capped[0]);
        assert_eq!(TextSpan::new(63 * 3, 2), capped[63]);
    }

    #[test]
    fn find_hex_byte_spans_non_overlapping() {
        let f = CompiledRxFilter::compile(Some("AA AA"));
        assert_eq!(
            vec![ByteSpan::new(0, 2), ByteSpan::new(2, 2)],
            f.find_hex_byte_spans(&[0xAA, 0xAA, 0xAA, 0xAA, 0xAA])
        );
        let text_only = CompiledRxFilter::compile(Some("OK"));
        assert!(text_only.find_hex_byte_spans(b"OK").is_empty());
    }

    #[test]
    fn find_text_byte_spans_utf8_and_gbk_cross_mode() {
        let utf8_b = "前育种OK".as_bytes();
        let gbk_b = gbk_bytes("前育种OK");

        let f_zh = CompiledRxFilter::compile(Some("育种"));
        assert_eq!(vec![ByteSpan::new(3, 6)], f_zh.find_text_byte_spans(utf8_b, FilterEncoding::Utf8));
        assert!(f_zh.find_text_byte_spans(utf8_b, FilterEncoding::Gbk).is_empty());

        assert_eq!(vec![ByteSpan::new(2, 4)], f_zh.find_text_byte_spans(&gbk_b, FilterEncoding::Gbk));
        assert!(f_zh.find_text_byte_spans(&gbk_b, FilterEncoding::Utf8).is_empty());

        let f_mix = CompiledRxFilter::compile(Some("种ok"));
        assert_eq!(vec![ByteSpan::new(6, 5)], f_mix.find_text_byte_spans(utf8_b, FilterEncoding::Utf8));
        assert_eq!(vec![ByteSpan::new(4, 4)], f_mix.find_text_byte_spans(&gbk_b, FilterEncoding::Gbk));

        assert_eq!(vec![ByteSpan::new(2, 4)], f_zh.find_text_byte_spans_mode(&gbk_b, TextEncodingMode::Gbk));
        assert_eq!(vec![ByteSpan::new(3, 6)], f_zh.find_text_byte_spans_mode(utf8_b, TextEncodingMode::Auto));
    }

    #[test]
    fn find_text_byte_spans_truncated_and_invalid_multibyte_never_panics() {
        let malformed_utf8 = [0xE4u8, 0xE4, 0xB8, 0xAD, 0xE4, 0xB8];
        let f_zhong = CompiledRxFilter::compile(Some("中"));
        assert_eq!(
            vec![ByteSpan::new(1, 3)],
            f_zhong.find_text_byte_spans(&malformed_utf8, FilterEncoding::Utf8)
        );

        let invalid_lead = [0xFFu8, b'O', b'K', 0xE4];
        let f_ok = CompiledRxFilter::compile(Some("ok"));
        assert_eq!(
            vec![ByteSpan::new(1, 2)],
            f_ok.find_text_byte_spans(&invalid_lead, FilterEncoding::Utf8)
        );

        let emoji_utf8 = "A😀B".as_bytes();
        assert_eq!(
            vec![ByteSpan::new(1, 4)],
            CompiledRxFilter::compile(Some("😀")).find_text_byte_spans(emoji_utf8, FilterEncoding::Utf8)
        );
        assert_eq!(
            vec![ByteSpan::new(5, 1)],
            CompiledRxFilter::compile(Some("b")).find_text_byte_spans(emoji_utf8, FilterEncoding::Utf8)
        );

        let truncated_gbk = [0xD3u8, 0xFD, 0xD6];
        assert_eq!(
            vec![ByteSpan::new(0, 2)],
            CompiledRxFilter::compile(Some("育")).find_text_byte_spans(&truncated_gbk, FilterEncoding::Gbk)
        );
        assert!(
            CompiledRxFilter::compile(Some("种"))
                .find_text_byte_spans(&truncated_gbk, FilterEncoding::Gbk)
                .is_empty()
        );

        let stray_lead_gbk = [0xD3u8, 0x20, b'O', b'K'];
        assert_eq!(
            vec![ByteSpan::new(2, 2)],
            f_ok.find_text_byte_spans(&stray_lead_gbk, FilterEncoding::Gbk)
        );

        let ascii_invalid = [0xFFu8, b'O', b'K'];
        assert_eq!(
            vec![ByteSpan::new(1, 2)],
            f_ok.find_text_byte_spans(&ascii_invalid, FilterEncoding::Ascii)
        );
        assert!(
            CompiledRxFilter::compile(Some("?"))
                .find_text_byte_spans(&ascii_invalid, FilterEncoding::Ascii)
                .is_empty()
        );

        let utf16_trunc = [b'O', 0x00, b'K', 0x00, b'X'];
        assert_eq!(
            vec![ByteSpan::new(0, 4)],
            f_ok.find_text_byte_spans(&utf16_trunc, FilterEncoding::Utf16Le)
        );
    }

    #[test]
    fn find_all_matching_byte_spans_merges_and_coalesces() {
        let f = CompiledRxFilter::compile(Some("dead"));
        let adjacent = [0xDE, 0xAD, b'd', b'e', b'a', b'd'];
        assert_eq!(
            vec![ByteSpan::new(0, 6)],
            f.find_all_matching_byte_spans(&adjacent, FilterEncoding::Utf8)
        );

        let separated = [0xDE, 0xAD, 0x20, b'D', b'E', b'A', b'D'];
        assert_eq!(
            vec![ByteSpan::new(0, 2), ByteSpan::new(3, 4)],
            f.find_all_matching_byte_spans(&separated, FilterEncoding::Utf8)
        );
    }

    #[test]
    fn project_byte_spans_to_hex_char_spans_merges_and_caps_64() {
        let hundred_zeros = [0u8; 100];
        let f_zero = CompiledRxFilter::compile(Some("00"));
        let raw_spans = f_zero.find_hex_byte_spans(&hundred_zeros);
        assert_eq!(100, raw_spans.len());

        let projected = rx_filter::project_byte_spans_to_hex_char_spans(&raw_spans, hundred_zeros.len(), 64);
        assert_eq!(vec![TextSpan::new(0, 299)], projected);

        let mut alternating = [0u8; 200];
        for (i, b) in alternating.iter_mut().enumerate() {
            *b = if (i & 1) == 0 { 0x00 } else { 0xFF };
        }
        let alt_spans = f_zero.find_all_matching_byte_spans(&alternating, FilterEncoding::Utf8);
        assert_eq!(100, alt_spans.len());
        let capped = rx_filter::project_byte_spans_to_hex_char_spans(&alt_spans, alternating.len(), 64);
        assert_eq!(64, capped.len());
        assert_eq!(TextSpan::new(0, 2), capped[0]);
        assert_eq!(TextSpan::new(63 * 2 * 3, 2), capped[63]);
    }

    #[test]
    fn project_byte_spans_to_segmented_hex_never_paints_across_separator() {
        let ranges = ParsedFrameByteRanges::from_offsets(6, 2, 3, 2);
        let segments = ranges.build_hex_segments(6, 10, 3);

        let spans = rx_filter::project_byte_spans_to_segmented_hex_char_spans(
            &[ByteSpan::new(1, 3)],
            6,
            &segments,
            64,
        );
        assert_eq!(
            vec![
                TextSpan::new(13, 2),
                TextSpan::new(18, 2),
                TextSpan::new(23, 2),
            ],
            spans
        );

        let merged = rx_filter::project_byte_spans_to_segmented_hex_char_spans(
            &[ByteSpan::new(3, 1), ByteSpan::new(4, 1)],
            6,
            &segments,
            64,
        );
        assert_eq!(vec![TextSpan::new(23, 5)], merged);
    }
}

// ==================== RxTextSearchTests (40 cases) ====================

mod rx_text_search_tests {
    use super::*;

    #[test]
    fn compile_empty_and_null_query() {
        let s1 = RxTextSearch::compile(None, RxSearchOptions::default());
        assert!(s1.is_empty());
        assert!(s1.is_valid());
        assert!(s1.error_message().is_none());
        assert_eq!("", s1.query());
        assert!(!s1.has_smart_hex_needle());
        assert!(s1.find_matches_in_line("hello", 0, 5, &[], false, &[], 512).is_empty());
        assert_eq!(0, s1.count_matches_in_line("hello", 0, 5, &[], false, &[]));

        let s2 = RxTextSearch::compile_default(Some(""));
        assert!(s2.is_empty());
        assert!(s2.is_valid());
    }

    macro_rules! smart_hex_rule_test {
        ($name:ident, $query:expr, $expected:expr) => {
            #[test]
            fn $name() {
                let s = RxTextSearch::compile(
                    Some($query),
                    RxSearchOptions {
                        match_case: false,
                        use_regex: false,
                        smart_hex_bytes: true,
                    },
                );
                assert!(s.is_valid());
                assert_eq!($expected, s.has_smart_hex_needle());

                let disabled = RxTextSearch::compile(
                    Some($query),
                    RxSearchOptions {
                        match_case: false,
                        use_regex: false,
                        smart_hex_bytes: false,
                    },
                );
                assert!(!disabled.has_smart_hex_needle());

                let regex = RxTextSearch::compile(
                    Some($query),
                    RxSearchOptions {
                        match_case: false,
                        use_regex: true,
                        smart_hex_bytes: true,
                    },
                );
                assert!(!regex.has_smart_hex_needle());
            }
        };
    }

    smart_hex_rule_test!(smart_hex_rule_01, "31", true);
    smart_hex_rule_test!(smart_hex_rule_02, "3132", true);
    smart_hex_rule_test!(smart_hex_rule_03, "31 32", true);
    smart_hex_rule_test!(smart_hex_rule_04, "31-32", true);
    smart_hex_rule_test!(smart_hex_rule_05, "31,32", true);
    smart_hex_rule_test!(smart_hex_rule_06, "0xAA 0x55", true);
    smart_hex_rule_test!(smart_hex_rule_07, "0xAA, 0x55", true);
    smart_hex_rule_test!(smart_hex_rule_08, "0Xaa55", true);
    smart_hex_rule_test!(smart_hex_rule_09, "  aa-55,01 ", true);
    smart_hex_rule_test!(smart_hex_rule_10, "3", false);
    smart_hex_rule_test!(smart_hex_rule_11, "31 3", false);
    smart_hex_rule_test!(smart_hex_rule_12, "3 1", false);
    smart_hex_rule_test!(smart_hex_rule_13, "0x", false);
    smart_hex_rule_test!(smart_hex_rule_14, "0x1 0x2", false);
    smart_hex_rule_test!(smart_hex_rule_15, "10x2", false);
    smart_hex_rule_test!(smart_hex_rule_16, "23:27:59", false);
    smart_hex_rule_test!(smart_hex_rule_17, "23:27", false);
    smart_hex_rule_test!(smart_hex_rule_18, "OK", false);
    smart_hex_rule_test!(smart_hex_rule_19, "   ", false);
    smart_hex_rule_test!(smart_hex_rule_20, "---", false);

    #[test]
    fn plain_text_matches_case_sensitivity_and_timestamp() {
        let line = "[23:27:59.123] ← Hello HELLO hello";
        let body_start = 17;
        let line_chars = line.chars().count();
        let raw = b"Hello HELLO hello";

        let insensitive = RxTextSearch::compile(Some("hello"), RxSearchOptions { match_case: false, ..Default::default() });
        let m1 = insensitive.find_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[], 512);
        assert_eq!(3, m1.len());
        assert_eq!(3, insensitive.count_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[]));

        let sensitive = RxTextSearch::compile(Some("HELLO"), RxSearchOptions { match_case: true, ..Default::default() });
        let m2 = sensitive.find_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[], 512);
        assert_eq!(1, m2.len());
        assert_eq!(TextSpan::new(23, 5), m2[0].visual_spans[0]);
        assert_eq!(1, sensitive.count_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[]));

        let ts = RxTextSearch::compile_default(Some("23:27:59"));
        let m3 = ts.find_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[], 512);
        assert_eq!(1, m3.len());
        assert_eq!(1, m3[0].primary_start);
        assert_eq!(8, m3[0].primary_length);
        assert_eq!(1, ts.count_matches_in_line(line, body_start, line_chars - body_start, raw, false, &[]));
    }

    macro_rules! flat_smart_hex_test {
        ($name:ident, $query:expr) => {
            #[test]
            fn $name() {
                let raw = [0x31u8, 0x32, 0x33];
                let body = hex::encode(&raw);
                let prefix = "[23:27:59.123] ← ";
                let prefix_chars = prefix.chars().count();
                let full_line = format!("{prefix}{body}");

                let search = RxTextSearch::compile(Some($query), RxSearchOptions { smart_hex_bytes: true, ..Default::default() });
                let matches = search.find_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[], 512);
                let count = search.count_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[]);

                assert_eq!(1, matches.len());
                assert_eq!(1, count);
                assert_eq!(prefix_chars, matches[0].primary_start);
                assert_eq!(5, matches[0].primary_length);
                assert_eq!(vec![TextSpan::new(prefix_chars, 5)], matches[0].visual_spans);
            }
        };
    }

    flat_smart_hex_test!(flat_hex_1, "3132");
    flat_smart_hex_test!(flat_hex_2, "31 32");
    flat_smart_hex_test!(flat_hex_3, "31-32");
    flat_smart_hex_test!(flat_hex_4, "31,32");
    flat_smart_hex_test!(flat_hex_5, "0x31 0x32");
    flat_smart_hex_test!(flat_hex_6, "0x3132");

    #[test]
    fn smart_hex_never_falsely_matches_timestamp_and_deduplicates() {
        let raw = [0x23u8, 0x27, 0x59];
        let body = hex::encode(&raw);
        let prefix = "[23:27:59.123] ← ";
        let prefix_chars = prefix.chars().count();
        let full_line = format!("{prefix}{body}");

        let ts_only = RxTextSearch::compile_default(Some("23:27:59"));
        let m_ts = ts_only.find_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[], 512);
        assert_eq!(1, m_ts.len());
        assert_eq!(1, m_ts[0].primary_start);
        assert_eq!(8, m_ts[0].primary_length);
        assert_eq!(1, ts_only.count_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[]));

        let other_raw = [0x11u8, 0x22, 0x33];
        let other_body = hex::encode(&other_raw);
        let other_line = format!("{prefix}{other_body}");
        let s2327 = RxTextSearch::compile_default(Some("2327"));
        assert!(s2327.find_matches_in_line(&other_line, prefix_chars, other_body.len(), &other_raw, true, &[], 512).is_empty());
        assert_eq!(0, s2327.count_matches_in_line(&other_line, prefix_chars, other_body.len(), &other_raw, true, &[]));

        let s23 = RxTextSearch::compile_default(Some("23"));
        let m23 = s23.find_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[], 512);
        let c23 = s23.count_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[]);
        assert_eq!(3, m23.len());
        assert_eq!(3, c23);
        assert_eq!(1, m23[0].primary_start);
        assert_eq!(11, m23[1].primary_start);
        assert_eq!(prefix_chars, m23[2].primary_start);

        let text_line = "[23:27:59.123] ← 12";
        let s3132 = RxTextSearch::compile_default(Some("3132"));
        assert!(s3132.find_matches_in_line(text_line, prefix_chars, 2, &[0x31, 0x32], false, &[], 512).is_empty());
        assert_eq!(0, s3132.count_matches_in_line(text_line, prefix_chars, 2, &[0x31, 0x32], false, &[]));
    }

    #[test]
    fn smart_hex_cross_separator_produces_one_logical_match() {
        let raw = [0xAAu8, 0x55, 0x81, 0x10, 0x20, 0xFF];
        let ranges = ParsedFrameByteRanges::from_offsets(raw.len(), 2, 3, 2);
        let prefix = "[23:27:59.123] ✓ [55] ";
        let prefix_chars = prefix.chars().count();
        let hex_body = "AA 55 │ 81 │ 10 20 │ FF";
        let body_chars = hex_body.chars().count();
        let full_line = format!("{prefix}{hex_body}");
        let segments = ranges.build_hex_segments(raw.len(), prefix_chars, 3);

        let s5581 = RxTextSearch::compile_default(Some("5581"));
        let m1 = s5581.find_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments, 512);
        assert_eq!(1, m1.len());
        assert_eq!(1, s5581.count_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments));
        assert_eq!(2, m1[0].visual_spans.len());
        assert_eq!("55", slice_by_char_span(&full_line, m1[0].visual_spans[0]));
        assert_eq!("81", slice_by_char_span(&full_line, m1[0].visual_spans[1]));
        assert_eq!(m1[0].visual_spans[0].start, m1[0].primary_start);
        assert_eq!(
            m1[0].visual_spans[1].start + 2 - m1[0].visual_spans[0].start,
            m1[0].primary_length
        );

        let s3 = RxTextSearch::compile_default(Some("55-81-10"));
        let m2 = s3.find_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments, 512);
        assert_eq!(1, m2.len());
        assert_eq!(1, s3.count_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments));
        assert_eq!(3, m2[0].visual_spans.len());
        assert_eq!("55", slice_by_char_span(&full_line, m2[0].visual_spans[0]));
        assert_eq!("81", slice_by_char_span(&full_line, m2[0].visual_spans[1]));
        assert_eq!("10", slice_by_char_span(&full_line, m2[0].visual_spans[2]));

        let s55 = RxTextSearch::compile_default(Some("55"));
        let m3 = s55.find_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments, 512);
        assert_eq!(2, m3.len());
        assert_eq!(2, s55.count_matches_in_line(&full_line, prefix_chars, body_chars, &raw, true, &segments));
        assert_eq!(18, m3[0].primary_start);
        assert_eq!(prefix_chars + 3, m3[1].primary_start);
    }

    #[test]
    fn regex_invalid_patterns_return_chinese_error() {
        for bad in ["[", "(abc", "*", "[z-a]", "\\"] {
            let s = RxTextSearch::compile(Some(bad), RxSearchOptions { use_regex: true, ..Default::default() });
            assert!(!s.is_valid(), "pattern {bad} should be invalid");
            let msg = s.error_message().unwrap_or("");
            assert!(msg.contains("正则"), "pattern {bad} msg={msg}");
            assert!(s.find_matches_in_line("abc 123", 0, 7, &[], false, &[], 512).is_empty());
            assert_eq!(0, s.count_matches_in_line("abc 123", 0, 7, &[], false, &[]));
        }
    }

    macro_rules! regex_zero_len_test {
        ($name:ident, $pat:expr, $line:expr, $expected:expr) => {
            #[test]
            fn $name() {
                let s = RxTextSearch::compile(Some($pat), RxSearchOptions { use_regex: true, ..Default::default() });
                assert!(s.is_valid(), "pattern {} should be valid", $pat);
                let matches = s.find_matches_in_line($line, 0, $line.len(), &[], false, &[], 512);
                let count = s.count_matches_in_line($line, 0, $line.len(), &[], false, &[]);
                assert_eq!($expected, matches.len());
                assert_eq!($expected, count);
                assert!(matches.iter().all(|m| m.primary_length > 0));
            }
        };
    }

    regex_zero_len_test!(zero_len_caret, "^", "abc", 0);
    regex_zero_len_test!(zero_len_dollar, "$", "abc", 0);
    regex_zero_len_test!(zero_len_word_bound, r"\b", "abc def", 0);
    regex_zero_len_test!(zero_len_lookahead, "(?=a)", "aaa", 0);
    regex_zero_len_test!(zero_len_a_star, "a*", "aba", 2);
    regex_zero_len_test!(zero_len_dot_star, ".*", "hello", 1);

    #[test]
    fn regex_catastrophic_backtracking_terminates_safely() {
        let s = RxTextSearch::compile(Some("(a+)+$"), RxSearchOptions { use_regex: true, ..Default::default() });
        assert!(s.is_valid());
        let evil = format!("{}!", "a".repeat(45));
        let start = Instant::now();
        let matches = s.find_matches_in_line(&evil, 0, evil.len(), &[], false, &[], 512);
        let count = s.count_matches_in_line(&evil, 0, evil.len(), &[], false, &[]);
        assert!(matches.is_empty());
        assert_eq!(0, count);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn regex_matches_timestamp_and_honors_match_case() {
        let line = "[23:27:59.123] ← ok OK Ok";
        let ts = RxTextSearch::compile(Some(r"\d{2}:\d{2}:\d{2}"), RxSearchOptions { use_regex: true, ..Default::default() });
        let m_ts = ts.find_matches_in_line(line, 17, 8, &[], false, &[], 512);
        assert_eq!(1, m_ts.len());
        assert_eq!("23:27:59", slice_by_char_span(line, m_ts[0].visual_spans[0]));

        let sensitive = RxTextSearch::compile(Some("OK"), RxSearchOptions { match_case: true, use_regex: true, ..Default::default() });
        assert_eq!(1, sensitive.find_matches_in_line(line, 17, 8, &[], false, &[], 512).len());
        assert_eq!(1, sensitive.count_matches_in_line(line, 17, 8, &[], false, &[]));

        let insensitive = RxTextSearch::compile(Some("OK"), RxSearchOptions { match_case: false, use_regex: true, ..Default::default() });
        assert_eq!(3, insensitive.find_matches_in_line(line, 17, 8, &[], false, &[], 512).len());
        assert_eq!(3, insensitive.count_matches_in_line(line, 17, 8, &[], false, &[]));
    }

    #[test]
    fn smart_hex_trailing_space_overlapping_body_prefers_smart_hex() {
        let raw = [0x31u8, 0x32, 0x33];
        let prefix = "[00:00:00.000] ← ";
        let prefix_chars = prefix.chars().count();
        let body = hex::encode(&raw);
        let full_line = format!("{prefix}{body}");

        let s = RxTextSearch::compile_default(Some("31 32 "));
        let matches = s.find_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[], 512);
        let count = s.count_matches_in_line(&full_line, prefix_chars, body.len(), &raw, true, &[]);
        assert_eq!(1, matches.len());
        assert_eq!(1, count);
        assert_eq!(vec![TextSpan::new(prefix_chars, 5)], matches[0].visual_spans);
    }
}
