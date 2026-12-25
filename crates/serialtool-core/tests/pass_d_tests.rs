//! Pass D Golden Tests: 1:1 port of `CoreToolkitMathTests.cs` (56 cases)
//! and `CoreToolkitProtocolHwTests.cs` (31 cases) = 87 cases total.

use serialtool_core::hex;
use serialtool_core::toolkit::checksum_calc::{ALL_PRESETS, CRC_PRESETS};
use serialtool_core::toolkit::{
    AsciiFilterMode, AsciiTableData, BitRegisterModel, BitWidth, ByteOrder2, ByteOrder4,
    ByteOrder8, ChecksumCalculator, ChecksumPreset, CustomCrcParams, DateTimeOffsetUtc,
    EncodingConverter, FloatEndianConverter, HardwareNetworkConverter, HexOutputFormat,
    ModbusFunctionCode, ModbusHelper, ModbusTransport, RtcBcdLayout, TextEncodingKind,
    TimestampHexKind, TimestampRtcConverter, UartFrameSpec, UartParityMode, UartTimingCalculator,
};

const STANDARD_VECTOR: &[u8] = b"123456789";

fn assert_approx(actual: f64, expected: f64, decimals: i32) {
    let tol = 10f64.powi(-decimals) * 0.5000001;
    assert!(
        (actual - expected).abs() <= tol,
        "expected {expected} (±{tol}), got {actual}"
    );
}

// ============================================================================
// CoreToolkitMathTests (56 cases)
// ============================================================================

// --- 1. EncodingConverter (21 cases) ---

#[test]
fn encoding_converter_text_roundtrip_ascii_utf8_gbk() {
    let ascii = "AT+RST\r\n";
    let ascii_bytes = EncodingConverter::text_to_bytes(Some(ascii), TextEncodingKind::Ascii);
    assert_eq!(
        ascii_bytes,
        vec![0x41, 0x54, 0x2B, 0x52, 0x53, 0x54, 0x0D, 0x0A]
    );
    assert_eq!(
        EncodingConverter::bytes_to_text(&ascii_bytes, TextEncodingKind::Ascii, false),
        ascii
    );

    let zh = "中文";
    let utf8_bytes = EncodingConverter::text_to_bytes(Some(zh), TextEncodingKind::Utf8);
    assert_eq!(utf8_bytes, vec![0xE4, 0xB8, 0xAD, 0xE6, 0x96, 0x87]);
    assert_eq!(
        EncodingConverter::bytes_to_text(&utf8_bytes, TextEncodingKind::Utf8, false),
        zh
    );

    let gbk_bytes = EncodingConverter::text_to_bytes(Some(zh), TextEncodingKind::Gbk);
    assert_eq!(gbk_bytes, vec![0xD6, 0xD0, 0xCE, 0xC4]);
    assert_eq!(
        EncodingConverter::bytes_to_text(&gbk_bytes, TextEncodingKind::Gbk, false),
        zh
    );
}

#[test]
fn encoding_converter_bytes_to_text_replace_control_chars() {
    let raw = [0x48, 0x69, 0x00, 0x01, 0x0D, 0x0A, 0x09, 0x7F];
    assert_eq!(
        EncodingConverter::bytes_to_text(&raw, TextEncodingKind::Ascii, true),
        "Hi..\r\n\t."
    );
    assert_eq!(
        EncodingConverter::bytes_to_printable_preview(&raw, TextEncodingKind::Ascii, false),
        "Hi......"
    );
}

#[test]
fn encoding_converter_format_bytes_all_formats() {
    let sample = [0xAA, 0x55];
    assert_eq!(
        EncodingConverter::format_bytes(&sample, HexOutputFormat::SpacedHex),
        "AA 55"
    );
    assert_eq!(
        EncodingConverter::format_bytes(&sample, HexOutputFormat::CompactHex),
        "AA55"
    );
    assert_eq!(
        EncodingConverter::format_bytes(&sample, HexOutputFormat::Prefix0x),
        "0xAA, 0x55"
    );
    assert_eq!(
        EncodingConverter::format_bytes(&sample, HexOutputFormat::CArray),
        "const uint8_t data[2] = { 0xAA, 0x55 };"
    );

    let mixed = [0x41, 0x22, 0x5C, 0x00, 0x09, 0x0A, 0x0D, 0xAA, 0xFF];
    assert_eq!(
        EncodingConverter::format_bytes(&mixed, HexOutputFormat::CEscape),
        "A\\\"\\\\\\0\\t\\n\\r\\xAA\\xFF"
    );

    assert_eq!(
        EncodingConverter::format_bytes(&[], HexOutputFormat::SpacedHex),
        ""
    );
    assert_eq!(
        EncodingConverter::format_bytes(&[], HexOutputFormat::CArray),
        "const uint8_t data[0] = {};"
    );
}

#[test]
fn encoding_converter_c_escape_full_byte_range_roundtrip() {
    let all_bytes: Vec<u8> = (0u8..=255).collect();
    let escaped = EncodingConverter::format_bytes(&all_bytes, HexOutputFormat::CEscape);
    let decoded =
        EncodingConverter::try_unescape_c_string(Some(&escaped), TextEncodingKind::Ascii)
            .expect("full byte range should unescape");
    assert_eq!(decoded, all_bytes);
}

#[test]
fn encoding_converter_unescape_c_string_supports_text_and_errors() {
    let bytes = EncodingConverter::try_unescape_c_string(
        Some("AT+OK\\r\\n\\0\\t\\\\\\xAA\\x55"),
        TextEncodingKind::Utf8,
    )
    .unwrap();
    assert_eq!(
        bytes,
        vec![
            b'A', b'T', b'+', b'O', b'K', 0x0D, 0x0A, 0x00, 0x09, b'\\', 0xAA, 0x55
        ]
    );

    let gbk_bytes =
        EncodingConverter::try_unescape_c_string(Some("中文\\x0D\\x0A"), TextEncodingKind::Gbk)
            .unwrap();
    assert_eq!(gbk_bytes, vec![0xD6, 0xD0, 0xCE, 0xC4, 0x0D, 0x0A]);

    assert!(
        EncodingConverter::try_unescape_c_string(Some("AT\\"), TextEncodingKind::Utf8).is_err()
    );
    assert!(
        EncodingConverter::try_unescape_c_string(Some("\\xA"), TextEncodingKind::Utf8).is_err()
    );
    assert!(
        EncodingConverter::try_unescape_c_string(Some("\\xGG"), TextEncodingKind::Utf8).is_err()
    );
    assert!(
        EncodingConverter::try_unescape_c_string(Some("\\q"), TextEncodingKind::Utf8).is_err()
    );
    assert!(
        EncodingConverter::try_unescape_c_string(Some("\\xZ1"), TextEncodingKind::Utf8).is_err()
    );
}

macro_rules! hex_tolerant_test {
    ($name:ident, $input:expr, $expected:expr) => {
        #[test]
        fn $name() {
            let actual = EncodingConverter::try_parse_hex(Some($input))
                .expect("should parse tolerant hex input");
            assert_eq!(actual, $expected);
        }
    };
}

hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_1,
    "AA 55 01 02",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_2,
    "AA550102",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_3,
    "aa:55-01,02\r\n",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_4,
    "0xAA, 0X55, 0x1, 0x02",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_5,
    "{ 0xAA, 0x55, 0x01, 0x02 };",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_6,
    "const uint8_t data[4] = { 0xAA, 0x55, 0x01, 0x02 };",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_7,
    "static const unsigned char buf[] = {\n  0xAA, // header\n  /* payload */ 0x55, 0x01, 0x02\n};",
    vec![0xAA, 0x55, 0x01, 0x02]
);
hex_tolerant_test!(
    encoding_try_parse_hex_tolerant_8,
    "   // only comment\n   /* block */ ",
    Vec::<u8>::new()
);

macro_rules! hex_malformed_test {
    ($name:ident, $input:expr) => {
        #[test]
        fn $name() {
            let err = EncodingConverter::try_parse_hex(Some($input))
                .expect_err("malformed input should be rejected");
            assert!(!err.trim().is_empty());
        }
    };
}

hex_malformed_test!(encoding_try_parse_hex_malformed_1, "AA 5");
hex_malformed_test!(encoding_try_parse_hex_malformed_2, "0x123");
hex_malformed_test!(encoding_try_parse_hex_malformed_3, "0x");
hex_malformed_test!(encoding_try_parse_hex_malformed_4, "AA GG");
hex_malformed_test!(
    encoding_try_parse_hex_malformed_5,
    "const uint8_t d[2] = { 0xAA, 0xZZ };"
);
hex_malformed_test!(encoding_try_parse_hex_malformed_6, "{ 0xAA, 0x55");
hex_malformed_test!(
    encoding_try_parse_hex_malformed_7,
    "/* unclosed comment 0xAA"
);

#[test]
fn encoding_converter_base64_roundtrip_and_validation() {
    let data = [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD];
    let b64 = EncodingConverter::bytes_to_base64(&data);
    assert_eq!(b64, "AQMAAAAKxc0=");

    let decoded = EncodingConverter::try_base64_to_bytes(Some("AQMA\r\n AAAK xc0=")).unwrap();
    assert_eq!(decoded, data);

    let empty = EncodingConverter::try_base64_to_bytes(Some("   ")).unwrap();
    assert!(empty.is_empty());

    assert!(EncodingConverter::try_base64_to_bytes(Some("ABC")).is_err());
    assert!(EncodingConverter::try_base64_to_bytes(Some("@@@@")).is_err());
}

// --- 2. ChecksumCalculator (19 cases) ---

macro_rules! checksum_vector_test {
    ($name:ident, $preset:expr, $raw:expr, $hex:expr, $be:expr, $le:expr, $def_be:expr) => {
        #[test]
        fn $name() {
            let row = ChecksumCalculator::compute_preset($preset, STANDARD_VECTOR);
            assert_eq!(row.preset, Some($preset));
            assert_eq!(row.raw_value, $raw);
            assert_eq!(row.value_hex, $hex);
            assert_eq!(row.big_endian_hex, $be);
            assert_eq!(row.little_endian_hex, $le);
            assert_eq!(row.default_wire_is_big_endian, $def_be);

            let prefix = hex::encode(STANDARD_VECTOR);
            assert_eq!(row.full_frame_big_endian, format!("{prefix} {}", $be));
            assert_eq!(row.full_frame_little_endian, format!("{prefix} {}", $le));
            assert_eq!(
                row.default_full_frame(),
                if $def_be {
                    row.full_frame_big_endian.as_str()
                } else {
                    row.full_frame_little_endian.as_str()
                }
            );
        }
    };
}

checksum_vector_test!(
    checksum_vec_xor8,
    ChecksumPreset::Xor8,
    0x31,
    "0x31",
    "31",
    "31",
    true
);
checksum_vector_test!(
    checksum_vec_sum8,
    ChecksumPreset::Sum8,
    0xDD,
    "0xDD",
    "DD",
    "DD",
    true
);
checksum_vector_test!(
    checksum_vec_sum16_be,
    ChecksumPreset::Sum16BigEndian,
    0x01DD,
    "0x01DD",
    "01 DD",
    "DD 01",
    true
);
checksum_vector_test!(
    checksum_vec_sum16_le,
    ChecksumPreset::Sum16LittleEndian,
    0x01DD,
    "0x01DD",
    "01 DD",
    "DD 01",
    false
);
checksum_vector_test!(
    checksum_vec_twos_comp8,
    ChecksumPreset::TwosComplement8,
    0x23,
    "0x23",
    "23",
    "23",
    true
);
checksum_vector_test!(
    checksum_vec_lrc,
    ChecksumPreset::Lrc,
    0x23,
    "0x23",
    "23",
    "23",
    true
);
checksum_vector_test!(
    checksum_vec_crc8_smbus,
    ChecksumPreset::Crc8Smbus,
    0xF4,
    "0xF4",
    "F4",
    "F4",
    true
);
checksum_vector_test!(
    checksum_vec_crc8_maxim,
    ChecksumPreset::Crc8Maxim,
    0xA1,
    "0xA1",
    "A1",
    "A1",
    true
);
checksum_vector_test!(
    checksum_vec_crc8_rohc,
    ChecksumPreset::Crc8Rohc,
    0xD0,
    "0xD0",
    "D0",
    "D0",
    true
);
checksum_vector_test!(
    checksum_vec_crc16_modbus,
    ChecksumPreset::Crc16Modbus,
    0x4B37,
    "0x4B37",
    "4B 37",
    "37 4B",
    false
);
checksum_vector_test!(
    checksum_vec_crc16_ccitt_false,
    ChecksumPreset::Crc16CcittFalse,
    0x29B1,
    "0x29B1",
    "29 B1",
    "B1 29",
    true
);
checksum_vector_test!(
    checksum_vec_crc16_xmodem,
    ChecksumPreset::Crc16Xmodem,
    0x31C3,
    "0x31C3",
    "31 C3",
    "C3 31",
    true
);
checksum_vector_test!(
    checksum_vec_crc16_ibm,
    ChecksumPreset::Crc16Ibm,
    0xBB3D,
    "0xBB3D",
    "BB 3D",
    "3D BB",
    false
);
checksum_vector_test!(
    checksum_vec_crc16_kermit,
    ChecksumPreset::Crc16Kermit,
    0x2189,
    "0x2189",
    "21 89",
    "89 21",
    false
);
checksum_vector_test!(
    checksum_vec_crc32_ieee,
    ChecksumPreset::Crc32Ieee,
    0xCBF4_3926,
    "0xCBF43926",
    "CB F4 39 26",
    "26 39 F4 CB",
    true
);
checksum_vector_test!(
    checksum_vec_crc32_mpeg2,
    ChecksumPreset::Crc32Mpeg2,
    0x0376_E6E7,
    "0x0376E6E7",
    "03 76 E6 E7",
    "E7 E6 76 03",
    true
);

#[test]
fn checksum_calculator_rocksoft_custom_crc_matches_all_builtin_crc_presets() {
    let payloads: [&[u8]; 5] = [
        STANDARD_VECTOR,
        &[],
        &[0x00],
        &[0x01, 0x03, 0x00, 0x00, 0x00, 0x0A],
        &[0xAA, 0x55, 0xFF, 0x10, 0x20, 0x7F, 0x80],
    ];

    for &preset in CRC_PRESETS {
        let p = ChecksumCalculator::try_get_preset_params(preset).expect("CRC preset has params");
        ChecksumCalculator::validate_custom_crc_params(p).expect("valid preset params");
        for payload in payloads {
            let preset_val = ChecksumCalculator::compute_preset_value(preset, payload);
            let custom_val = ChecksumCalculator::try_compute_custom_crc_value(payload, p).unwrap();
            assert_eq!(preset_val, custom_val);
        }
    }
}

#[test]
fn checksum_calculator_known_modbus_frame_and_extra_rocksoft_vectors() {
    let modbus_body = [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A];
    let modbus_row = ChecksumCalculator::compute_preset(ChecksumPreset::Crc16Modbus, &modbus_body);
    assert_eq!(modbus_row.value_hex, "0xCDC5");
    assert_eq!(modbus_row.little_endian_hex, "C5 CD");
    assert_eq!(modbus_row.default_full_frame(), "01 03 00 00 00 0A C5 CD");

    let lrc_row = ChecksumCalculator::compute_preset(ChecksumPreset::Lrc, &modbus_body);
    assert_eq!(lrc_row.value_hex, "0xF2");

    // CRC-16/USB -> 0xB4C8
    let crc16_usb = ChecksumCalculator::try_compute_custom_crc_value(
        STANDARD_VECTOR,
        CustomCrcParams {
            width: 16,
            polynomial: 0x8005,
            init: 0xFFFF,
            ref_in: true,
            ref_out: true,
            xor_out: 0xFFFF,
        },
    )
    .unwrap();
    assert_eq!(crc16_usb, 0xB4C8);

    // CRC-16/X-25 -> 0x906E
    let crc16_x25 = ChecksumCalculator::try_compute_custom_crc_value(
        STANDARD_VECTOR,
        CustomCrcParams {
            width: 16,
            polynomial: 0x1021,
            init: 0xFFFF,
            ref_in: true,
            ref_out: true,
            xor_out: 0xFFFF,
        },
    )
    .unwrap();
    assert_eq!(crc16_x25, 0x906E);

    // CRC-32/BZIP2 -> 0xFC891918
    let crc32_bzip2 = ChecksumCalculator::try_compute_custom_crc_value(
        STANDARD_VECTOR,
        CustomCrcParams {
            width: 32,
            polynomial: 0x04C1_1DB7,
            init: 0xFFFF_FFFF,
            ref_in: false,
            ref_out: false,
            xor_out: 0xFFFF_FFFF,
        },
    )
    .unwrap();
    assert_eq!(crc32_bzip2, 0xFC89_1918);
}

#[test]
fn checksum_calculator_compute_all_presets_and_validation() {
    let all = ChecksumCalculator::compute_all_presets(STANDARD_VECTOR);
    assert_eq!(all.len(), ALL_PRESETS.len());
    assert_eq!(all.len(), 16);

    assert!(ChecksumCalculator::try_get_preset_params(ChecksumPreset::Xor8).is_none());
    assert!(ChecksumCalculator::try_get_preset_params(ChecksumPreset::Sum8).is_none());

    assert!(ChecksumCalculator::validate_custom_crc_params(CustomCrcParams {
        width: 12,
        polynomial: 0x07,
        init: 0,
        ref_in: false,
        ref_out: false,
        xor_out: 0,
    })
    .is_err());
    assert!(ChecksumCalculator::validate_custom_crc_params(CustomCrcParams {
        width: 8,
        polynomial: 0x1FF,
        init: 0,
        ref_in: false,
        ref_out: false,
        xor_out: 0,
    })
    .is_err());
    assert!(ChecksumCalculator::validate_custom_crc_params(CustomCrcParams {
        width: 16,
        polynomial: 0x1021,
        init: 0x10000,
        ref_in: false,
        ref_out: false,
        xor_out: 0,
    })
    .is_err());
    assert!(ChecksumCalculator::validate_custom_crc_params(CustomCrcParams {
        width: 8,
        polynomial: 0x07,
        init: 0,
        ref_in: false,
        ref_out: false,
        xor_out: 0x100,
    })
    .is_err());
    assert!(ChecksumCalculator::try_compute_custom_crc_value(
        STANDARD_VECTOR,
        CustomCrcParams {
            width: 8,
            polynomial: 0x1021,
            init: 0,
            ref_in: false,
            ref_out: false,
            xor_out: 0,
        }
    )
    .is_err());
}

// --- 3. BitRegisterModel (12 cases) ---

macro_rules! bit_signed_test {
    ($name:ident, $width:expr, $raw:expr, $signed:expr) => {
        #[test]
        fn $name() {
            let raw: u64 = $raw;
            let signed: i64 = $signed;
            assert_eq!(BitRegisterModel::to_signed(raw, $width), signed);
            assert_eq!(BitRegisterModel::from_signed(signed, $width), raw);
            assert_eq!(
                BitRegisterModel::format_dec(raw, $width, true),
                signed.to_string()
            );
            assert_eq!(
                BitRegisterModel::format_dec(raw, $width, false),
                raw.to_string()
            );
        }
    };
}

bit_signed_test!(bit_signed_8_ff, BitWidth::Bits8, 0xFF, -1);
bit_signed_test!(bit_signed_8_80, BitWidth::Bits8, 0x80, -128);
bit_signed_test!(bit_signed_8_7f, BitWidth::Bits8, 0x7F, 127);
bit_signed_test!(bit_signed_16_ffff, BitWidth::Bits16, 0xFFFF, -1);
bit_signed_test!(bit_signed_16_8000, BitWidth::Bits16, 0x8000, -32768);
bit_signed_test!(bit_signed_32_ffff_ffff, BitWidth::Bits32, 0xFFFF_FFFF, -1);
bit_signed_test!(
    bit_signed_32_8000_0000,
    BitWidth::Bits32,
    0x8000_0000,
    i32::MIN as i64
);
bit_signed_test!(
    bit_signed_64_max,
    BitWidth::Bits64,
    0xFFFF_FFFF_FFFF_FFFF,
    -1
);
bit_signed_test!(
    bit_signed_64_min,
    BitWidth::Bits64,
    0x8000_0000_0000_0000,
    i64::MIN
);

#[test]
fn bit_register_model_parse_and_format_all_bases() {
    assert_eq!(
        BitRegisterModel::format_bin(0xA5, BitWidth::Bits8, true),
        "1010 0101"
    );
    assert_eq!(
        BitRegisterModel::format_bin(0xA5, BitWidth::Bits8, false),
        "10100101"
    );
    assert_eq!(BitRegisterModel::format_oct(0xA5, BitWidth::Bits8), "245");
    assert_eq!(
        BitRegisterModel::format_hex(0xA5, BitWidth::Bits8, false, true),
        "A5"
    );
    assert_eq!(
        BitRegisterModel::format_hex(0xA5, BitWidth::Bits16, true, true),
        "0x00A5"
    );
    assert_eq!(
        BitRegisterModel::format_oct(u64::MAX, BitWidth::Bits64),
        "1777777777777777777777"
    );

    assert_eq!(
        BitRegisterModel::try_parse_bin(Some("0b1010_0101"), BitWidth::Bits8).unwrap(),
        0xA5
    );
    assert_eq!(
        BitRegisterModel::try_parse_oct(Some("0o245"), BitWidth::Bits8).unwrap(),
        0xA5
    );
    assert_eq!(
        BitRegisterModel::try_parse_hex(Some("0xDEAD_BEEF"), BitWidth::Bits32).unwrap(),
        0xDEAD_BEEF
    );
    assert_eq!(
        BitRegisterModel::try_parse_dec(Some("-128"), BitWidth::Bits8, true).unwrap(),
        0x80
    );
    assert_eq!(
        BitRegisterModel::try_parse_dec(Some("18446744073709551615"), BitWidth::Bits64, false)
            .unwrap(),
        u64::MAX
    );
    assert_eq!(
        BitRegisterModel::try_parse_oct(Some("1777777777777777777777"), BitWidth::Bits64).unwrap(),
        u64::MAX
    );

    assert!(BitRegisterModel::try_parse_bin(Some("1_0000_0000"), BitWidth::Bits8).is_err());
    assert!(BitRegisterModel::try_parse_oct(Some("0o400"), BitWidth::Bits8).is_err());
    assert!(BitRegisterModel::try_parse_dec(Some("-1"), BitWidth::Bits8, false).is_err());
    assert!(BitRegisterModel::try_parse_dec(Some("128"), BitWidth::Bits8, true).is_err());
    assert!(BitRegisterModel::try_parse_hex(Some("0x100"), BitWidth::Bits8).is_err());
    assert!(
        BitRegisterModel::try_parse_hex(Some("0x1_0000_0000_0000_0000"), BitWidth::Bits64).is_err()
    );
}

#[test]
fn bit_register_model_bit_operations_and_endian_swap() {
    let mut v = 0u64;
    v = BitRegisterModel::set_bit(v, 3, true, BitWidth::Bits8);
    assert_eq!(v, 0x08);
    assert!(BitRegisterModel::get_bit(v, 3, BitWidth::Bits8));

    v = BitRegisterModel::flip_bit(v, 3, BitWidth::Bits8);
    assert_eq!(v, 0x00);

    assert_eq!(BitRegisterModel::set_all(BitWidth::Bits16), 0xFFFF);
    assert_eq!(BitRegisterModel::clear_all(), 0);
    assert_eq!(BitRegisterModel::bitwise_not(0xA5, BitWidth::Bits8), 0x5A);

    assert_eq!(BitRegisterModel::shift_left(0xA5, BitWidth::Bits8, 1), 0x4A);
    assert_eq!(
        BitRegisterModel::shift_right_logical(0xA5, BitWidth::Bits8, 1),
        0x52
    );
    assert_eq!(BitRegisterModel::shift_left(0xFF, BitWidth::Bits8, 8), 0);
    assert_eq!(
        BitRegisterModel::shift_right_logical(0xFF, BitWidth::Bits8, 8),
        0
    );
    assert_eq!(
        BitRegisterModel::shift_left(u64::MAX, BitWidth::Bits64, 64),
        0
    );

    assert_eq!(BitRegisterModel::endian_swap(0xAB, BitWidth::Bits8), 0xAB);
    assert_eq!(
        BitRegisterModel::endian_swap(0x1234, BitWidth::Bits16),
        0x3412
    );
    assert_eq!(
        BitRegisterModel::endian_swap(0x1234_5678, BitWidth::Bits32),
        0x7856_3412
    );
    assert_eq!(
        BitRegisterModel::endian_swap(0x0102_0304_0506_0708, BitWidth::Bits64),
        0x0807_0605_0403_0201
    );
}

#[test]
fn bit_register_model_extract_bit_field() {
    let field =
        BitRegisterModel::try_extract_bit_field(0x1234_5678, BitWidth::Bits32, 7, 4).unwrap();
    assert_eq!(field.high_bit, 7);
    assert_eq!(field.low_bit, 4);
    assert_eq!(field.length, 4);
    assert_eq!(field.value, 0x7);
    assert_eq!(field.hex_value, "0x7");
    assert_eq!(field.bin_value, "0111");
    assert_eq!(field.mask_hex, "0x000000F0");
    assert_eq!(field.c_expression, "(val >> 4) & 0xFU");

    let low_field = BitRegisterModel::try_extract_bit_field(0xABCD, BitWidth::Bits16, 7, 0).unwrap();
    assert_eq!(low_field.value, 0xCD);
    assert_eq!(low_field.hex_value, "0xCD");
    assert_eq!(low_field.c_expression, "val & 0xFFU");

    let full64 =
        BitRegisterModel::try_extract_bit_field(0x0123_4567_89AB_CDEF, BitWidth::Bits64, 63, 0)
            .unwrap();
    assert_eq!(full64.value, 0x0123_4567_89AB_CDEF);
    assert_eq!(full64.c_expression, "val & 0xFFFFFFFFFFFFFFFFULL");

    assert!(BitRegisterModel::try_extract_bit_field(0xFF, BitWidth::Bits8, 2, 5).is_err());
    assert!(BitRegisterModel::try_extract_bit_field(0xFF, BitWidth::Bits8, 8, 0).is_err());
    assert!(BitRegisterModel::try_extract_bit_field(0, BitWidth::Bits8, 9, 0).is_err());
}

// --- 4. FloatEndianConverter (4 cases) ---

#[test]
fn float_endian_converter_16bit_encode_decode() {
    let neg: i16 = -12345; // 0xCFC7
    assert_eq!(
        FloatEndianConverter::encode_int16(neg, ByteOrder2::AbBigEndian),
        [0xCF, 0xC7]
    );
    assert_eq!(
        FloatEndianConverter::encode_int16(neg, ByteOrder2::BaLittleEndian),
        [0xC7, 0xCF]
    );

    assert_eq!(
        FloatEndianConverter::decode_int16(&[0xCF, 0xC7], ByteOrder2::AbBigEndian),
        neg
    );
    assert_eq!(
        FloatEndianConverter::decode_int16(&[0xC7, 0xCF], ByteOrder2::BaLittleEndian),
        neg
    );
    assert_eq!(
        FloatEndianConverter::decode_uint16(&[0xCF, 0xC7], ByteOrder2::AbBigEndian),
        0xCFC7
    );

    let all = FloatEndianConverter::encode_all_16_i16(neg);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].hex_bytes, "CF C7");
    assert_eq!(all[1].hex_bytes, "C7 CF");
}

#[test]
fn float_endian_converter_32bit_all_four_byte_orders() {
    let val: f32 = 25.0; // 0x41C80000
    let abcd = FloatEndianConverter::encode_float32(val, ByteOrder4::AbcdBigEndian);
    let dcba = FloatEndianConverter::encode_float32(val, ByteOrder4::DcbaLittleEndian);
    let cdab = FloatEndianConverter::encode_float32(val, ByteOrder4::CdabWordSwapLe);
    let badc = FloatEndianConverter::encode_float32(val, ByteOrder4::BadcByteSwapBe);

    assert_eq!(abcd, [0x41, 0xC8, 0x00, 0x00]);
    assert_eq!(dcba, [0x00, 0x00, 0xC8, 0x41]);
    assert_eq!(cdab, [0x00, 0x00, 0x41, 0xC8]);
    assert_eq!(badc, [0xC8, 0x41, 0x00, 0x00]);

    assert_eq!(
        FloatEndianConverter::decode_float32(&abcd, ByteOrder4::AbcdBigEndian),
        val
    );
    assert_eq!(
        FloatEndianConverter::decode_float32(&dcba, ByteOrder4::DcbaLittleEndian),
        val
    );
    assert_eq!(
        FloatEndianConverter::decode_float32(&cdab, ByteOrder4::CdabWordSwapLe),
        val
    );
    assert_eq!(
        FloatEndianConverter::decode_float32(&badc, ByteOrder4::BadcByteSwapBe),
        val
    );

    let u: u32 = 0x1234_5678;
    assert_eq!(
        FloatEndianConverter::encode_uint32(u, ByteOrder4::AbcdBigEndian),
        [0x12, 0x34, 0x56, 0x78]
    );
    assert_eq!(
        FloatEndianConverter::encode_uint32(u, ByteOrder4::DcbaLittleEndian),
        [0x78, 0x56, 0x34, 0x12]
    );
    assert_eq!(
        FloatEndianConverter::encode_uint32(u, ByteOrder4::CdabWordSwapLe),
        [0x56, 0x78, 0x12, 0x34]
    );
    assert_eq!(
        FloatEndianConverter::encode_uint32(u, ByteOrder4::BadcByteSwapBe),
        [0x34, 0x12, 0x78, 0x56]
    );

    assert_eq!(
        FloatEndianConverter::decode_uint32(&[0x56, 0x78, 0x12, 0x34], ByteOrder4::CdabWordSwapLe),
        u
    );
    assert_eq!(
        FloatEndianConverter::decode_uint32(&[0x34, 0x12, 0x78, 0x56], ByteOrder4::BadcByteSwapBe),
        u
    );

    let decoded_all = FloatEndianConverter::decode_all_32(&abcd);
    assert_eq!(decoded_all.len(), 4);
    assert_eq!(decoded_all[0].float32_value, 25.0);
    assert_eq!(decoded_all[0].float32_text, "25");
}

#[test]
fn float_endian_converter_64bit_all_four_byte_orders() {
    let u64v: u64 = 0x0102_0304_0506_0708;
    let be = FloatEndianConverter::encode_uint64(u64v, ByteOrder8::BigEndian);
    let le = FloatEndianConverter::encode_uint64(u64v, ByteOrder8::LittleEndian);
    let word_swap = FloatEndianConverter::encode_uint64(u64v, ByteOrder8::WordSwapLe);
    let dword_swap = FloatEndianConverter::encode_uint64(u64v, ByteOrder8::DWordSwap);

    assert_eq!(be, [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);
    assert_eq!(le, [0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
    assert_eq!(word_swap, [0x07, 0x08, 0x05, 0x06, 0x03, 0x04, 0x01, 0x02]);
    assert_eq!(dword_swap, [0x05, 0x06, 0x07, 0x08, 0x01, 0x02, 0x03, 0x04]);

    assert_eq!(
        FloatEndianConverter::decode_uint64(&be, ByteOrder8::BigEndian),
        u64v
    );
    assert_eq!(
        FloatEndianConverter::decode_uint64(&le, ByteOrder8::LittleEndian),
        u64v
    );
    assert_eq!(
        FloatEndianConverter::decode_uint64(&word_swap, ByteOrder8::WordSwapLe),
        u64v
    );
    assert_eq!(
        FloatEndianConverter::decode_uint64(&dword_swap, ByteOrder8::DWordSwap),
        u64v
    );

    let pi = std::f64::consts::PI;
    for order in [
        ByteOrder8::BigEndian,
        ByteOrder8::LittleEndian,
        ByteOrder8::WordSwapLe,
        ByteOrder8::DWordSwap,
    ] {
        let encoded = FloatEndianConverter::encode_double64(pi, order);
        assert_eq!(FloatEndianConverter::decode_double64(&encoded, order), pi);
    }

    let fixed4 =
        FloatEndianConverter::try_parse_fixed_bytes(Some("0x41, 0xC8, 0x00, 0x00"), 4).unwrap();
    assert_eq!(
        FloatEndianConverter::decode_float32(&fixed4, ByteOrder4::AbcdBigEndian),
        25.0
    );
    assert!(FloatEndianConverter::try_parse_fixed_bytes(Some("41 C8"), 4).is_err());
}

#[test]
fn float_endian_converter_ieee754_breakdown_normal_and_edge_cases() {
    let f25 = FloatEndianConverter::analyze_float32(25.0);
    assert!(!f25.is_double);
    assert_eq!(f25.sign_bit, 0);
    assert_eq!(f25.raw_exponent, 131);
    assert_eq!(f25.unbiased_exponent, 4);
    assert_eq!(f25.raw_mantissa, 0x480000);
    assert_eq!(f25.sign_bits, "0");
    assert_eq!(f25.exponent_bits, "10000011");
    assert_eq!(f25.mantissa_bits, "10010000000000000000000");
    assert_eq!(f25.classification, "Normal");

    let f_pos_zero = FloatEndianConverter::analyze_float32(0.0);
    assert_eq!(f_pos_zero.classification, "Zero");
    assert_eq!(f_pos_zero.sign_bit, 0);

    let f_neg_zero = FloatEndianConverter::analyze_float32(-0.0);
    assert_eq!(f_neg_zero.classification, "Zero");
    assert_eq!(f_neg_zero.sign_bit, 1);

    // Smallest positive subnormal f32 (C# float.Epsilon == 1.401298e-45 == from_bits(1))
    let f_sub = FloatEndianConverter::analyze_float32(f32::from_bits(1));
    assert_eq!(f_sub.classification, "Subnormal");
    assert_eq!(f_sub.raw_exponent, 0);
    assert_eq!(f_sub.unbiased_exponent, -126);
    assert_eq!(f_sub.raw_mantissa, 1);

    assert_eq!(
        FloatEndianConverter::analyze_float32(f32::INFINITY).classification,
        "+Infinity"
    );
    assert_eq!(
        FloatEndianConverter::analyze_float32(f32::NEG_INFINITY).classification,
        "-Infinity"
    );
    assert_eq!(
        FloatEndianConverter::analyze_float32(f32::NAN).classification,
        "NaN"
    );

    let d_neg25 = FloatEndianConverter::analyze_double64(-25.0);
    assert!(d_neg25.is_double);
    assert_eq!(d_neg25.sign_bit, 1);
    assert_eq!(d_neg25.raw_exponent, 1027);
    assert_eq!(d_neg25.unbiased_exponent, 4);
    assert_eq!(d_neg25.sign_bits, "1");
    assert_eq!(d_neg25.exponent_bits, "10000000011");
    assert_eq!(d_neg25.mantissa_bits.len(), 52);
    assert!(d_neg25.mantissa_bits.starts_with("1001"));
    assert_eq!(d_neg25.classification, "Normal");

    // Smallest positive subnormal f64 (C# double.Epsilon == from_bits(1))
    let d_sub = FloatEndianConverter::analyze_double64(f64::from_bits(1));
    assert_eq!(d_sub.classification, "Subnormal");
    assert_eq!(d_sub.unbiased_exponent, -1022);
    assert_eq!(d_sub.raw_mantissa, 1);

    assert_eq!(
        FloatEndianConverter::analyze_double64(0.0).classification,
        "Zero"
    );
    assert_eq!(
        FloatEndianConverter::analyze_double64(f64::INFINITY).classification,
        "+Infinity"
    );
    assert_eq!(
        FloatEndianConverter::analyze_double64(f64::NEG_INFINITY).classification,
        "-Infinity"
    );
    assert_eq!(
        FloatEndianConverter::analyze_double64(f64::NAN).classification,
        "NaN"
    );
}

// ============================================================================
// CoreToolkitProtocolHwTests (31 cases)
// ============================================================================

// --- 1. TimestampRtcConverter (13 cases) ---

#[test]
fn timestamp_unix_seconds_roundtrip_hex32_and_64_and_iso() {
    let unix_sec = 1_713_162_600i64;
    let snap = TimestampRtcConverter::try_from_unix_seconds(unix_sec, true).unwrap();

    assert_eq!(snap.unix_seconds, unix_sec);
    assert_eq!(snap.unix_milliseconds, unix_sec * 1000);
    assert_eq!(snap.iso8601_utc, "2024-04-15T06:30:00Z");
    assert_eq!(snap.utc_time_text, "2024-04-15 06:30:00");
    assert!(snap.is_uint32_seconds_in_range);
    assert_eq!(snap.hex32_seconds_big_endian.as_deref(), Some("66 1C C9 68"));
    assert_eq!(
        snap.hex32_seconds_little_endian.as_deref(),
        Some("68 C9 1C 66")
    );
    assert_eq!(snap.hex64_seconds_big_endian, "00 00 00 00 66 1C C9 68");
    assert_eq!(snap.hex64_seconds_little_endian, "68 C9 1C 66 00 00 00 00");

    let from_be = TimestampRtcConverter::try_from_hex_str(
        Some("66 1C C9 68"),
        TimestampHexKind::UInt32SecondsBigEndian,
        false,
    )
    .unwrap();
    assert_eq!(from_be.unix_seconds, unix_sec);

    let from_le = TimestampRtcConverter::try_from_hex_str(
        Some("0x68, 0xC9, 0x1C, 0x66"),
        TimestampHexKind::UInt32SecondsLittleEndian,
        false,
    )
    .unwrap();
    assert_eq!(from_le.unix_seconds, unix_sec);

    let from_ms_be = TimestampRtcConverter::try_from_hex_str(
        Some(&snap.hex64_milliseconds_big_endian),
        TimestampHexKind::Int64MillisecondsBigEndian,
        false,
    )
    .unwrap();
    assert_eq!(from_ms_be.unix_milliseconds, snap.unix_milliseconds);

    let from_ms_le = TimestampRtcConverter::try_from_hex_str(
        Some(&snap.hex64_milliseconds_little_endian),
        TimestampHexKind::Int64MillisecondsLittleEndian,
        false,
    )
    .unwrap();
    assert_eq!(from_ms_le.unix_milliseconds, snap.unix_milliseconds);
}

#[test]
fn timestamp_tolerant_parsers_and_out_of_uint32_range() {
    let s1 = TimestampRtcConverter::try_from_unix_seconds_str(Some("1_713_162_600"), false).unwrap();
    assert_eq!(s1.unix_seconds, 1_713_162_600);

    let s2 = TimestampRtcConverter::try_from_unix_seconds_str(Some("0x661CC968"), false).unwrap();
    assert_eq!(s2.unix_seconds, 1_713_162_600);

    let s3 = TimestampRtcConverter::try_from_unix_milliseconds_str(Some("1713162600789"), false)
        .unwrap();
    assert_eq!(s3.iso8601_utc, "2024-04-15T06:30:00.789Z");

    let s4 = TimestampRtcConverter::try_from_datetime_text(
        Some("2024-04-15T14:30:00+08:00"),
        false,
        false,
    )
    .unwrap();
    assert_eq!(s4.unix_seconds, 1_713_162_600);

    let s5 = TimestampRtcConverter::try_from_datetime_text(
        Some("2024-04-15 06:30:00"),
        true,
        false,
    )
    .unwrap();
    assert_eq!(s5.unix_seconds, 1_713_162_600);

    let neg = TimestampRtcConverter::try_from_unix_seconds(-1, false).unwrap();
    assert!(!neg.is_uint32_seconds_in_range);
    assert!(neg.hex32_seconds_big_endian.is_none());
    assert_eq!(neg.hex64_seconds_big_endian, "FF FF FF FF FF FF FF FF");

    let now = TimestampRtcConverter::from_now(false);
    assert!(now.unix_seconds > 1_700_000_000);
}

#[test]
fn timestamp_bcd_rtc_six_and_seven_byte_and_ds1307_roundtrip() {
    let dto = DateTimeOffsetUtc::from_ymd_hms_offset(2024, 2, 29, 23, 59, 58, 0, 0).unwrap();
    let snap = TimestampRtcConverter::from_datetime_offset(dto, true, None);

    assert!(snap.is_bcd_rtc_in_range);
    assert_eq!(snap.bcd6_hex.as_deref(), Some("24 02 29 23 59 58"));
    assert_eq!(snap.bcd7_hex.as_deref(), Some("24 02 29 04 23 59 58"));
    assert_eq!(snap.bcd7_ds1307_hex.as_deref(), Some("58 59 23 05 29 02 24"));
    let bd = snap.bcd_breakdown.as_ref().expect("bcd breakdown");
    assert_eq!(bd.iso_day_of_week, 4);
    assert_eq!(bd.ds1307_day_of_week, 5);
    assert_eq!(bd.day_of_week_zh, "周四");

    let r6 = TimestampRtcConverter::try_from_bcd_str(
        Some("24 02 29 23 59 58"),
        RtcBcdLayout::SixByteYmdHms,
        true,
    )
    .unwrap();
    assert_eq!(r6.unix_seconds, dto.unix_seconds());

    let r7 = TimestampRtcConverter::try_from_bcd_str(
        Some("24 02 29 04 23 59 58"),
        RtcBcdLayout::SevenByteYmdDowHms,
        true,
    )
    .unwrap();
    assert!(r7.warning_message.is_none());
    assert_eq!(r7.unix_seconds, dto.unix_seconds());

    let r_ds = TimestampRtcConverter::try_from_bcd_str(
        Some("58 59 23 05 29 02 24"),
        RtcBcdLayout::SevenByteDs1307,
        true,
    )
    .unwrap();
    assert!(r_ds.warning_message.is_none());
    assert_eq!(r_ds.unix_seconds, dto.unix_seconds());

    let r_warn = TimestampRtcConverter::try_from_bcd_str(
        Some("24 02 29 01 23 59 58"),
        RtcBcdLayout::SevenByteYmdDowHms,
        true,
    )
    .unwrap();
    assert!(r_warn
        .warning_message
        .as_deref()
        .unwrap()
        .contains("不一致"));
}

macro_rules! bcd_invalid_test {
    ($name:ident, $hex:expr, $layout:expr, $kw:expr) => {
        #[test]
        fn $name() {
            let err = TimestampRtcConverter::try_from_bcd_str(Some($hex), $layout, false)
                .expect_err("invalid BCD should fail");
            assert!(
                err.contains($kw),
                "expected error containing '{}', got '{}'",
                $kw,
                err
            );
        }
    };
}

bcd_invalid_test!(
    timestamp_bcd_invalid_1,
    "2A 04 15 12 30 00",
    RtcBcdLayout::SixByteYmdHms,
    "BCD"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_2,
    "26 A1 15 12 30 00",
    RtcBcdLayout::SixByteYmdHms,
    "BCD"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_3,
    "26 13 15 12 30 00",
    RtcBcdLayout::SixByteYmdHms,
    "月份"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_4,
    "26 02 29 12 30 00",
    RtcBcdLayout::SixByteYmdHms,
    "日期"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_5,
    "26 04 15 24 00 00",
    RtcBcdLayout::SixByteYmdHms,
    "小时"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_6,
    "26 04 15 12 60 00",
    RtcBcdLayout::SixByteYmdHms,
    "分钟"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_7,
    "26 04 15 12 30 60",
    RtcBcdLayout::SixByteYmdHms,
    "秒数"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_8,
    "26 04 15 00 12 30 00",
    RtcBcdLayout::SevenByteYmdDowHms,
    "星期"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_9,
    "26 04 15 08 12 30 00",
    RtcBcdLayout::SevenByteYmdDowHms,
    "星期"
);
bcd_invalid_test!(
    timestamp_bcd_invalid_10,
    "26 04 15 12 30",
    RtcBcdLayout::SixByteYmdHms,
    "6 字节"
);

// --- 2. AsciiTableData (2 cases) ---

#[test]
fn ascii_table_completeness_and_key_entries() {
    let all = AsciiTableData::all();
    assert_eq!(all.len(), 128);
    assert_eq!(AsciiTableData::controls().len(), 33);
    assert_eq!(AsciiTableData::printables().len(), 95);

    for (i, e) in all.iter().enumerate() {
        assert_eq!(e.code, i as u8);
        assert_eq!(e.dec, i.to_string());
        assert_eq!(e.hex, format!("0x{i:02X}"));
        assert_eq!(e.bin.len(), 8);
        assert!(!e.symbol.trim().is_empty());
        assert!(!e.description_zh.trim().is_empty());
    }

    assert_eq!(all[0x00].symbol, "NUL");
    assert_eq!(all[0x00].c_escape, r"\0");
    assert!(all[0x00].is_control);

    assert_eq!(all[0x02].symbol, "STX");
    assert!(all[0x02].description_zh.contains("正文开始"));

    assert_eq!(all[0x0A].symbol, "LF");
    assert_eq!(all[0x0A].c_escape, r"\n");

    assert_eq!(all[0x0D].symbol, "CR");
    assert_eq!(all[0x0D].c_escape, r"\r");
    assert!(all[0x0D].description_zh.contains("回车"));

    assert_eq!(all[0x1B].symbol, "ESC");
    assert_eq!(all[0x1B].c_escape, r"\x1B");

    assert_eq!(all[0x20].symbol, "SP");
    assert!(!all[0x20].is_control);

    assert_eq!(all[0x41].symbol, "A");
    assert_eq!(all[0x7F].symbol, "DEL");
    assert!(all[0x7F].is_control);
}

#[test]
fn ascii_table_filter_supports_all_dimensions() {
    assert_eq!(AsciiTableData::filter(None, AsciiFilterMode::All).len(), 128);
    assert_eq!(
        AsciiTableData::filter(Some(""), AsciiFilterMode::ControlOnly).len(),
        33
    );
    assert_eq!(
        AsciiTableData::filter(None, AsciiFilterMode::PrintableOnly).len(),
        95
    );

    assert!(AsciiTableData::filter(Some("0x0D"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x0D));
    assert!(AsciiTableData::filter(Some("0xD"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x0D));
    assert!(AsciiTableData::filter(Some("0D"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x0D));
    assert!(AsciiTableData::filter(Some(r"\r"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x0D));
    assert!(AsciiTableData::filter(Some("回车"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x0D));
    assert!(
        AsciiTableData::filter(Some("13"), AsciiFilterMode::ControlOnly)
            .iter()
            .any(|e| e.code == 0x0D)
    );
    assert!(AsciiTableData::filter(Some("ESC"), AsciiFilterMode::All)
        .iter()
        .any(|e| e.code == 0x1B));

    let sp = AsciiTableData::filter(Some(" "), AsciiFilterMode::PrintableOnly);
    assert_eq!(sp.len(), 1);
    assert_eq!(sp[0].code, 0x20);
    assert!(AsciiTableData::filter(Some(" "), AsciiFilterMode::ControlOnly).is_empty());
}

// --- 3. ModbusHelper (4 cases) ---

#[test]
fn modbus_rtu_known_vector_build_and_decode() {
    let build = ModbusHelper::build_read(
        ModbusTransport::Rtu,
        1,
        ModbusFunctionCode::ReadHoldingRegisters,
        0x0000,
        10,
        1,
    );
    assert!(build.is_success);
    assert_eq!(build.frame_hex, "01 03 00 00 00 0A C5 CD");
    assert_eq!(build.crc_hex.as_deref(), Some("C5 CD"));
    assert!(build.mbap_header_hex.is_none());

    let decoded = ModbusHelper::decode_frame(&build.frame, ModbusTransport::Rtu);
    assert!(decoded.is_valid);
    assert_eq!(decoded.crc_valid, Some(true));
    assert_eq!(decoded.expected_crc_hex.as_deref(), Some("C5 CD"));
    assert_eq!(decoded.actual_crc_hex.as_deref(), Some("C5 CD"));
    assert_eq!(decoded.slave_id, 1);
    assert_eq!(decoded.function_code, 0x03);
    assert!(!decoded.is_exception);
    assert!(decoded.direction_hint.contains("请求"));
}

#[test]
fn modbus_rtu_bad_crc_and_exception_frame() {
    let bad = ModbusHelper::decode_frame_hex(Some("01 03 00 00 00 0A C5 CE"), ModbusTransport::Rtu);
    assert!(!bad.is_valid);
    assert_eq!(bad.crc_valid, Some(false));
    assert_eq!(bad.expected_crc_hex.as_deref(), Some("C5 CD"));
    assert_eq!(bad.actual_crc_hex.as_deref(), Some("C5 CE"));
    assert!(bad.error_message.as_deref().unwrap().contains("CRC-16"));

    let ex = ModbusHelper::decode_frame_hex(Some("01 83 02 C0 F1"), ModbusTransport::Rtu);
    assert!(ex.is_valid);
    assert_eq!(ex.crc_valid, Some(true));
    assert!(ex.is_exception);
    assert_eq!(ex.function_code, 0x03);
    assert_eq!(ex.exception_code, Some(0x02));
    assert!(ex
        .exception_name_zh
        .as_deref()
        .unwrap()
        .contains("非法数据地址"));

    for code in 0x01u8..=0x0B {
        let desc = ModbusHelper::exception_name_zh(code);
        assert!(!desc.starts_with("未知异常码"));
    }
}

#[test]
fn modbus_all_function_codes_rtu_and_tcp_roundtrip() {
    for fc in [
        ModbusFunctionCode::ReadCoils,
        ModbusFunctionCode::ReadDiscreteInputs,
        ModbusFunctionCode::ReadInputRegisters,
    ] {
        let rtu = ModbusHelper::build_read(ModbusTransport::Rtu, 2, fc, 0x0010, 8, 1);
        assert!(rtu.is_success);
        let dec_rtu = ModbusHelper::decode_frame(&rtu.frame, ModbusTransport::Rtu);
        assert!(dec_rtu.is_valid);
        assert_eq!(dec_rtu.function_code, fc as u8);

        let tcp = ModbusHelper::build_read(ModbusTransport::Tcp, 2, fc, 0x0010, 8, 0x1234);
        assert!(tcp.is_success);
        assert_eq!(
            tcp.mbap_header_hex.as_deref(),
            Some("12 34 00 00 00 06 02")
        );
        let dec_tcp = ModbusHelper::decode_frame(&tcp.frame, ModbusTransport::Tcp);
        assert!(dec_tcp.is_valid);
        assert!(dec_tcp.crc_valid.is_none());
    }

    let w5_on = ModbusHelper::build_write_single_coil(ModbusTransport::Rtu, 1, 0x0005, true, 1);
    assert!(w5_on.is_success);
    assert!(w5_on.frame_hex.starts_with("01 05 00 05 FF 00"));
    assert!(ModbusHelper::decode_frame(&w5_on.frame, ModbusTransport::Rtu).is_valid);

    let w5_off = ModbusHelper::build_write_single_coil(ModbusTransport::Tcp, 1, 0x0005, false, 7);
    assert!(w5_off.is_success);
    assert_eq!(w5_off.frame_hex, "00 07 00 00 00 06 01 05 00 05 00 00");
    assert!(ModbusHelper::decode_frame(&w5_off.frame, ModbusTransport::Tcp).is_valid);

    let w6 = ModbusHelper::build_write_single_register(ModbusTransport::Rtu, 1, 0x0100, 0x1234, 1);
    assert!(w6.is_success);
    assert!(ModbusHelper::decode_frame(&w6.frame, ModbusTransport::Rtu).is_valid);

    let coils = [
        true, false, true, true, false, true, false, false, true, true,
    ];
    let w15 = ModbusHelper::build_write_multiple_coils(ModbusTransport::Rtu, 1, 0x0013, &coils, 1);
    assert!(w15.is_success);
    assert!(w15.frame_hex.starts_with("01 0F 00 13 00 0A 02 2D 03"));
    let dec15 = ModbusHelper::decode_frame(&w15.frame, ModbusTransport::Rtu);
    assert!(dec15.is_valid);
    assert!(dec15.direction_hint.contains("请求"));

    let regs = [0x000Au16, 0x0102];
    let w16 = ModbusHelper::build_write_multiple_registers(
        ModbusTransport::Tcp,
        1,
        0x0001,
        &regs,
        0x0002,
    );
    assert!(w16.is_success);
    assert_eq!(
        w16.frame_hex,
        "00 02 00 00 00 0B 01 10 00 01 00 02 04 00 0A 01 02"
    );
    let dec16 = ModbusHelper::decode_frame(&w16.frame, ModbusTransport::Tcp);
    assert!(dec16.is_valid);
    assert!(dec16.direction_hint.contains("请求"));

    let resp_tcp = ModbusHelper::decode_frame_hex(
        Some("00 01 00 00 00 07 01 03 04 00 0A FF FE"),
        ModbusTransport::Tcp,
    );
    assert!(resp_tcp.is_valid);
    assert!(resp_tcp.direction_hint.contains("响应"));
    assert!(resp_tcp
        .fields
        .iter()
        .any(|f| f.value_description.contains("-2")));
}

#[test]
fn modbus_validation_and_value_parsers() {
    assert!(!ModbusHelper::build_read(
        ModbusTransport::Rtu,
        248,
        ModbusFunctionCode::ReadHoldingRegisters,
        0,
        1,
        1
    )
    .is_success);
    assert!(!ModbusHelper::build_read(
        ModbusTransport::Rtu,
        1,
        ModbusFunctionCode::ReadHoldingRegisters,
        0,
        126,
        1
    )
    .is_success);
    assert!(!ModbusHelper::build_read(
        ModbusTransport::Rtu,
        1,
        ModbusFunctionCode::ReadCoils,
        0,
        2001,
        1
    )
    .is_success);
    assert!(
        !ModbusHelper::build_write_multiple_registers(ModbusTransport::Rtu, 1, 0, &[], 1)
            .is_success
    );

    let bad_tcp = ModbusHelper::decode_frame_hex(
        Some("00 01 00 00 00 09 01 03 00 00 00 0A"),
        ModbusTransport::Tcp,
    );
    assert!(!bad_tcp.is_valid);
    assert!(bad_tcp
        .error_message
        .as_deref()
        .unwrap()
        .contains("MBAP 长度"));

    let parsed_regs = ModbusHelper::try_parse_register_values(Some("100, 0x00FF 65535")).unwrap();
    assert_eq!(parsed_regs, vec![100, 255, 65535]);

    let bits_compact = ModbusHelper::try_parse_coil_values(Some("10110")).unwrap();
    assert_eq!(bits_compact, vec![true, false, true, true, false]);

    let bits_tokens = ModbusHelper::try_parse_coil_values(Some("on, 0, true, OFF")).unwrap();
    assert_eq!(bits_tokens, vec![true, false, true, false]);
}

// --- 4. UartTimingCalculator (3 cases) ---

#[test]
fn uart_timing_115200_8n1_applies_high_baud_modbus_fixed_rule() {
    let spec = UartFrameSpec {
        baud_rate: 115_200.0,
        data_bits: 8,
        parity: UartParityMode::None,
        stop_bits: 1.0,
        frame_bytes: 16,
    };
    let r = UartTimingCalculator::try_calculate_timing(&spec).unwrap();

    assert_approx(r.bits_per_byte, 10.0, 6);
    assert_approx(r.bit_duration_us, 1_000_000.0 / 115_200.0, 6);
    assert_approx(r.byte_duration_us, 10_000_000.0 / 115_200.0, 6);
    assert_approx(r.frame_duration_ms, 16.0 * r.byte_duration_us / 1000.0, 6);
    assert_approx(r.max_bytes_per_second, 11_520.0, 6);
    assert_approx(r.max_effective_payload_bps, 92_160.0, 6);

    assert!(r.uses_fixed_high_baud_modbus_timing);
    assert_approx(r.recommended_modbus_t15_us, 750.0, 6);
    assert_approx(r.recommended_modbus_t35_us, 1750.0, 6);
    assert_approx(r.theoretical_t15_us, 1.5 * r.byte_duration_us, 6);
    assert_approx(r.theoretical_t35_us, 3.5 * r.byte_duration_us, 6);
    assert!(r.suggested_rx_timeout_ms >= 5);
}

#[test]
fn uart_timing_9600_8e1_uses_theoretical_t15_and_t35() {
    let spec = UartFrameSpec {
        baud_rate: 9_600.0,
        data_bits: 8,
        parity: UartParityMode::Even,
        stop_bits: 1.0,
        frame_bytes: 8,
    };
    let r = UartTimingCalculator::try_calculate_timing(&spec).unwrap();

    assert_approx(r.bits_per_byte, 11.0, 6);
    assert!(!r.uses_fixed_high_baud_modbus_timing);
    assert_approx(r.recommended_modbus_t15_us, r.theoretical_t15_us, 6);
    assert_approx(r.recommended_modbus_t35_us, r.theoretical_t35_us, 6);
    assert!(r.recommended_modbus_t35_us >= 4010.0 && r.recommended_modbus_t35_us <= 4011.0);
}

#[test]
fn uart_timing_mcu_baud_72mhz_and_16mhz_115200() {
    let stm32 = UartTimingCalculator::try_evaluate_mcu_baud(72_000_000.0, 115_200.0, 16).unwrap();
    assert_approx(stm32.ideal_divider, 39.0625, 6);
    assert_eq!(stm32.integer_divider, 39);
    assert_approx(stm32.actual_baud_rate, 72_000_000.0 / (16.0 * 39.0), 4);
    assert!(stm32.error_percent >= 0.15 && stm32.error_percent <= 0.17);
    assert!(stm32.is_safe);
    assert_eq!(stm32.brr_mantissa, 39);
    assert_eq!(stm32.brr_fraction, 1);
    assert_eq!(stm32.brr_register_hex(), "0x0271");

    let avr16 = UartTimingCalculator::try_evaluate_mcu_baud(16_000_000.0, 115_200.0, 16).unwrap();
    assert_eq!(avr16.integer_divider, 9);
    assert!(avr16.error_percent >= -3.60 && avr16.error_percent <= -3.50);
    assert!(!avr16.is_safe);

    assert!(UartTimingCalculator::try_evaluate_mcu_baud(72_000_000.0, 115_200.0, 12).is_err());
}

// --- 5. HardwareNetworkConverter (9 cases) ---

macro_rules! rgb565_primary_test {
    ($name:ident, $r:expr, $g:expr, $b:expr, $exp565:expr, $be:expr, $le:expr, $hex888:expr) => {
        #[test]
        fn $name() {
            assert_eq!(HardwareNetworkConverter::rgb888_to_rgb565($r, $g, $b), $exp565);
            assert_eq!(HardwareNetworkConverter::rgb565_to_rgb888($exp565), ($r, $g, $b));

            let res = HardwareNetworkConverter::from_rgb888($r, $g, $b);
            assert_eq!(res.value565, $exp565);
            assert_eq!(res.hex565, format!("0x{:04X}", $exp565));
            assert_eq!(res.big_endian_bytes_hex, $be);
            assert_eq!(res.little_endian_bytes_hex, $le);
            assert_eq!(res.c_macro, format!("RGB565({}, {}, {})", $r, $g, $b));
            assert_eq!(res.expanded_rgb888_hex, $hex888);
            assert!(!res.has_quantization_loss);
        }
    };
}

rgb565_primary_test!(
    rgb565_primary_red,
    255,
    0,
    0,
    0xF800,
    "F8 00",
    "00 F8",
    "#FF0000"
);
rgb565_primary_test!(
    rgb565_primary_green,
    0,
    255,
    0,
    0x07E0,
    "07 E0",
    "E0 07",
    "#00FF00"
);
rgb565_primary_test!(
    rgb565_primary_blue,
    0,
    0,
    255,
    0x001F,
    "00 1F",
    "1F 00",
    "#0000FF"
);
rgb565_primary_test!(
    rgb565_primary_white,
    255,
    255,
    255,
    0xFFFF,
    "FF FF",
    "FF FF",
    "#FFFFFF"
);
rgb565_primary_test!(
    rgb565_primary_black,
    0,
    0,
    0,
    0x0000,
    "00 00",
    "00 00",
    "#000000"
);

#[test]
fn rgb565_arbitrary_color_parsers_and_quantization_loss() {
    let c1 = HardwareNetworkConverter::try_parse_rgb888(Some("#123456")).unwrap();
    assert_eq!(c1.value565, 0x11AA);
    assert!(c1.has_quantization_loss);

    let c2 = HardwareNetworkConverter::try_parse_rgb888(Some("18, 52, 86")).unwrap();
    assert_eq!(c2.value565, c1.value565);

    let c3 = HardwareNetworkConverter::try_parse_rgb565(Some("0x11AA"), false).unwrap();
    assert_eq!(c3.value565, 0x11AA);
    assert!(!c3.has_quantization_loss);

    let c4 = HardwareNetworkConverter::try_parse_rgb565(Some("AA 11"), true).unwrap();
    assert_eq!(c4.value565, 0x11AA);

    let c5 = HardwareNetworkConverter::try_parse_color_auto(Some("F8 00")).unwrap();
    assert_eq!(c5.value565, 0xF800);
}

#[test]
fn adc_12bit_3v3_and_voltage_divider() {
    let full = HardwareNetworkConverter::try_adc_from_raw(12, 3.3, 4095, None, None).unwrap();
    assert_eq!(full.max_code, 4095);
    assert_eq!(full.raw_hex, "0xFFF");
    assert_approx(full.pin_voltage_v, 3.3, 6);
    assert_approx(full.lsb_mv, 3300.0 / 4095.0, 6);
    assert!(!full.has_divider);
    assert!(full.input_voltage_v.is_none());

    let div = HardwareNetworkConverter::try_adc_from_input_voltage(
        12,
        3.3,
        5.0,
        10_000.0,
        10_000.0,
    )
    .unwrap();
    assert!(div.has_divider);
    assert_approx(div.divider_ratio.unwrap(), 0.5, 6);
    assert_approx(div.pin_voltage_v, 2.5, 6);
    assert_approx(div.input_voltage_v.unwrap(), 5.0, 6);
    assert_approx(div.max_input_voltage_v.unwrap(), 6.6, 6);
    assert_approx(div.divider_current_ma.unwrap(), 0.25, 6);
    assert_approx(div.divider_current_ua.unwrap(), 250.0, 4);
    assert_eq!(div.raw_code, 3102);

    let from_pin = HardwareNetworkConverter::try_adc_from_pin_voltage(
        12,
        3.3,
        1.65,
        Some(10_000.0),
        Some(10_000.0),
    )
    .unwrap();
    assert_approx(from_pin.input_voltage_v.unwrap(), 3.3, 6);
    assert_eq!(from_pin.raw_code, 2048);

    assert!(HardwareNetworkConverter::try_adc_from_raw(12, 3.3, 4096, None, None).is_err());
    assert!(
        HardwareNetworkConverter::try_adc_from_raw(12, 3.3, 100, Some(0.0), Some(10_000.0))
            .is_err()
    );
    assert!(HardwareNetworkConverter::try_adc_from_pin_voltage(12, 3.3, 3.5, None, None).is_err());
    assert!(
        HardwareNetworkConverter::try_adc_from_input_voltage(12, 3.3, 7.0, 10_000.0, 10_000.0)
            .is_err()
    );
}

#[test]
fn ipv4_cidr_24_31_32_0_and_reverse_parsers() {
    let r24 = HardwareNetworkConverter::try_analyze_ipv4(Some("192.168.1.100"), 24).unwrap();
    assert_eq!(r24.big_endian_hex, "C0 A8 01 64");
    assert_eq!(r24.little_endian_hex, "64 01 A8 C0");
    assert_eq!(r24.uint32_big_endian, 0xC0A8_0164);
    assert_eq!(r24.uint32_big_endian_hex, "0xC0A80164");
    assert_eq!(r24.uint32_little_endian, 0x6401_A8C0);
    assert_eq!(r24.uint32_little_endian_hex, "0x6401A8C0");
    assert_eq!(r24.subnet_mask, "255.255.255.0");
    assert_eq!(r24.wildcard_mask, "0.0.0.255");
    assert_eq!(r24.network_address, "192.168.1.0");
    assert_eq!(r24.broadcast_address, "192.168.1.255");
    assert_eq!(r24.first_host, "192.168.1.1");
    assert_eq!(r24.last_host, "192.168.1.254");
    assert_eq!(r24.usable_host_count, 254);

    let r31 = HardwareNetworkConverter::try_analyze_ipv4(Some("10.0.0.1"), 31).unwrap();
    assert_eq!(r31.subnet_mask, "255.255.255.254");
    assert_eq!(r31.network_address, "10.0.0.0");
    assert_eq!(r31.broadcast_address, "10.0.0.1");
    assert_eq!(r31.first_host, "10.0.0.0");
    assert_eq!(r31.last_host, "10.0.0.1");
    assert_eq!(r31.usable_host_count, 2);

    let r32 = HardwareNetworkConverter::try_analyze_ipv4(Some("10.0.0.5"), 32).unwrap();
    assert_eq!(r32.subnet_mask, "255.255.255.255");
    assert_eq!(r32.first_host, "10.0.0.5");
    assert_eq!(r32.last_host, "10.0.0.5");
    assert_eq!(r32.usable_host_count, 1);

    let r0 = HardwareNetworkConverter::try_analyze_ipv4(Some("192.168.1.1"), 0).unwrap();
    assert_eq!(r0.subnet_mask, "0.0.0.0");
    assert_eq!(r0.wildcard_mask, "255.255.255.255");
    assert_eq!(r0.network_address, "0.0.0.0");
    assert_eq!(r0.broadcast_address, "255.255.255.255");
    assert_eq!(r0.first_host, "0.0.0.1");
    assert_eq!(r0.last_host, "255.255.255.254");
    assert_eq!(r0.usable_host_count, 4_294_967_294);

    assert_eq!(
        HardwareNetworkConverter::try_ipv4_from_hex_or_u32(Some("C0 A8 01 64"), false, 24)
            .unwrap()
            .ip_address,
        "192.168.1.100"
    );
    assert_eq!(
        HardwareNetworkConverter::try_ipv4_from_hex_or_u32(Some("64 01 A8 C0"), true, 24)
            .unwrap()
            .ip_address,
        "192.168.1.100"
    );
    assert_eq!(
        HardwareNetworkConverter::try_ipv4_from_hex_or_u32(Some("0xC0A80164"), false, 24)
            .unwrap()
            .ip_address,
        "192.168.1.100"
    );
    assert_eq!(
        HardwareNetworkConverter::try_ipv4_from_hex_or_u32(Some("3232235876"), false, 24)
            .unwrap()
            .ip_address,
        "192.168.1.100"
    );
    assert_eq!(
        HardwareNetworkConverter::try_ipv4_from_hex_or_u32(Some("1677830336"), true, 24)
            .unwrap()
            .ip_address,
        "192.168.1.100"
    );
}

#[test]
fn mac_address_formats_and_flags() {
    let laa = HardwareNetworkConverter::try_convert_mac(Some(
        "const uint8_t mac[6] = { 0x02, 0x11, 0x22, 0x33, 0x44, 0x55 };",
    ))
    .unwrap();
    assert_eq!(laa.colon_format, "02:11:22:33:44:55");
    assert_eq!(laa.dash_format, "02-11-22-33-44-55");
    assert_eq!(laa.dot_format, "0211.2233.4455");
    assert_eq!(laa.spaced_hex, "02 11 22 33 44 55");
    assert_eq!(laa.compact_hex, "021122334455");
    assert_eq!(laa.c_array, "{ 0x02, 0x11, 0x22, 0x33, 0x44, 0x55 }");
    assert!(!laa.is_multicast);
    assert!(!laa.is_broadcast);
    assert!(laa.is_locally_administered);
    assert!(laa.transmission_type_zh.contains("单播"));
    assert!(laa.administration_type_zh.contains("本地"));

    let mcast = HardwareNetworkConverter::try_convert_mac(Some("0100.5e00.00fb")).unwrap();
    assert_eq!(mcast.colon_format, "01:00:5E:00:00:FB");
    assert!(mcast.is_multicast);
    assert!(!mcast.is_broadcast);
    assert!(!mcast.is_locally_administered);

    let bcast = HardwareNetworkConverter::try_convert_mac(Some("ff-ff-ff-ff-ff-ff")).unwrap();
    assert!(bcast.is_broadcast);
    assert!(bcast.is_multicast);
    assert!(bcast.transmission_type_zh.contains("广播"));

    let err = HardwareNetworkConverter::try_convert_mac(Some("AA:BB:CC:DD:EE")).unwrap_err();
    assert!(err.contains("6 个字节"));
}
