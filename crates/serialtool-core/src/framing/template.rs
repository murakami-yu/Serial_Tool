//! Protocol frame template schema, validation, default presets, and v1 migration.
//!
//! 1:1 port of `SerialTool.Core/Framing/FrameTemplate.cs`.
//! NOTE: `frame_templates.json` is the ONLY config file serialized in `camelCase`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::checksum::ChecksumAlgorithm;
use crate::framing::tester::FrameTester;
use crate::hex;

/// Template validation error.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct TemplateValidationError(pub String);

/// Payload embedded subfield definition (for live frame tester & physical quantity decoding).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PayloadSubField {
    pub name: String,
    /// Data type: `u8` / `i8` / `u16` / `i16` / `u32` / `i32` / `f32` / `ascii`.
    pub data_type: String,
    /// Start byte offset inside payload (`0`-based).
    pub offset: i32,
    /// Byte length for `ascii` type (`0` = read to end of payload).
    pub length: i32,
    /// Multi-byte numeric endianness (`true` = big-endian).
    pub big_endian: bool,
    /// Physical scale factor (`value = raw * scale`).
    pub scale: f64,
    /// Physical unit (e.g. `°C`, `V`, `%`).
    pub unit: String,
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for PayloadSubField {
    fn default() -> Self {
        Self {
            name: "field".to_owned(),
            data_type: "u16".to_owned(),
            offset: 0,
            length: 0,
            big_endian: true,
            scale: 1.0,
            unit: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl PayloadSubField {
    /// Fixed byte width occupied by this data type (`ascii` uses `length.max(0)`).
    #[must_use]
    pub fn byte_width(&self) -> usize {
        match self.data_type.as_str() {
            "u8" | "i8" => 1,
            "u16" | "i16" => 2,
            "u32" | "i32" | "f32" => 4,
            "ascii" => self.length.max(0) as usize,
            _ => 0,
        }
    }
}

/// Single field in a frame field chain (`header + fields + checksum + footer`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameField {
    /// Field kind: `addr` / `cmd` / `fixed` / `length` / `data`.
    pub kind: String,
    pub label: String,
    /// Byte size (`1..=4`) for `addr` / `cmd` / `fixed` / `length`.
    pub size: i32,
    /// Optional fixed match HEX for `addr` / `fixed` / `cmd`.
    pub match_hex: String,
    /// Byte order for `length` field (`true` = big-endian).
    pub big_endian: bool,
    /// Length scope: `payload` / `cmdAndPayload` / `total`.
    pub length_scope: String,
    /// Length offset compensation (`actual_scope = length_value + length_offset`).
    pub length_offset: i32,
    /// Fixed data length when `kind == "data"` without length field or footer scan.
    pub data_fixed_size: i32,
    /// Whether `data` length is delimited by scanning for footer.
    pub scan_to_footer: bool,
    /// Payload subfields.
    pub sub_fields: Vec<PayloadSubField>,
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for FrameField {
    fn default() -> Self {
        Self {
            kind: "data".to_owned(),
            label: String::new(),
            size: 0,
            match_hex: String::new(),
            big_endian: false,
            length_scope: "payload".to_owned(),
            length_offset: 0,
            data_fixed_size: 0,
            scan_to_footer: false,
            sub_fields: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// Protocol frame template (`frame_templates.json`, `camelCase`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameTemplate {
    pub name: String,
    /// Encoding format: `binary` / `ascii`.
    pub format: String,
    /// Framing mode: `length` / `fixed` / `footer` / `timeout`.
    pub framing_mode: String,
    pub default_big_endian: bool,
    pub timeout_ms: i32,
    /// Frame header HEX (at least 1 byte).
    pub header: String,
    /// Frame footer HEX (empty = none).
    pub footer: String,
    pub fields: Vec<FrameField>,
    /// Checksum algorithm: `none` / `xor` / `sum8` / `crc8` / `crc16Modbus` / `crc16Ccitt` / `crc32`.
    pub checksum: String,
    pub checksum_big_endian: bool,
    /// Checksum scope: `all` / `afterHeader` / `payload`.
    pub checksum_scope: String,
    pub max_frame_length: i32,
    pub sample_hex: String,
    pub enabled: bool,
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for FrameTemplate {
    fn default() -> Self {
        Self {
            name: "新协议".to_owned(),
            format: "binary".to_owned(),
            framing_mode: "length".to_owned(),
            default_big_endian: true,
            timeout_ms: 20,
            header: "AA 55".to_owned(),
            footer: String::new(),
            fields: Vec::new(),
            checksum: "crc16Modbus".to_owned(),
            checksum_big_endian: true,
            checksum_scope: "all".to_owned(),
            max_frame_length: 512,
            sample_hex: String::new(),
            enabled: true,
            extra: BTreeMap::new(),
        }
    }
}

impl FrameTemplate {
    /// Resolve `checksum` string to [`ChecksumAlgorithm`].
    #[must_use]
    pub fn checksum_alg(&self) -> ChecksumAlgorithm {
        match self.checksum.as_str() {
            "xor" => ChecksumAlgorithm::Xor,
            "sum8" => ChecksumAlgorithm::Sum8,
            "crc8" => ChecksumAlgorithm::Crc8,
            "crc16Modbus" => ChecksumAlgorithm::Crc16Modbus,
            "crc16Ccitt" => ChecksumAlgorithm::Crc16CcittFalse,
            "crc32" => ChecksumAlgorithm::Crc32,
            _ => ChecksumAlgorithm::None,
        }
    }

    /// Validate template consistency (1:1 with C# `FrameTemplate.Validate()`).
    pub fn validate(&self) -> Result<(), TemplateValidationError> {
        let Some(h) = hex::try_parse(Some(&self.header)) else {
            return Err(TemplateValidationError(
                "帧头必须至少 1 字节合法 HEX".to_owned(),
            ));
        };
        if h.is_empty() {
            return Err(TemplateValidationError(
                "帧头必须至少 1 字节合法 HEX".to_owned(),
            ));
        }
        if hex::try_parse(Some(&self.footer)).is_none() {
            return Err(TemplateValidationError("帧尾 HEX 非法".to_owned()));
        }
        if !self.format.is_empty() && !matches!(self.format.as_str(), "binary" | "ascii" | "bin") {
            return Err(TemplateValidationError(format!(
                "未知编码格式: {}",
                self.format
            )));
        }
        if !self.framing_mode.is_empty()
            && !matches!(
                self.framing_mode.as_str(),
                "length" | "fixed" | "footer" | "timeout"
            )
        {
            return Err(TemplateValidationError(format!(
                "未知定界模式: {}",
                self.framing_mode
            )));
        }
        if !self.checksum_scope.is_empty()
            && !matches!(
                self.checksum_scope.as_str(),
                "all" | "afterHeader" | "payload" | "withHeader" | "payloadOnly"
            )
        {
            return Err(TemplateValidationError(format!(
                "未知校验范围: {}",
                self.checksum_scope
            )));
        }
        if self.timeout_ms < 0 {
            return Err(TemplateValidationError("超时时间不能为负".to_owned()));
        }
        if self.fields.is_empty() {
            return Err(TemplateValidationError("字段链不能为空".to_owned()));
        }
        if self.fields.iter().filter(|f| f.kind == "length").count() > 1 {
            return Err(TemplateValidationError("长度域至多一个".to_owned()));
        }
        if self.fields.iter().filter(|f| f.kind == "data").count() > 1 {
            return Err(TemplateValidationError("数据域至多一个".to_owned()));
        }

        for f in &self.fields {
            if !matches!(f.kind.as_str(), "addr" | "cmd" | "fixed" | "length" | "data") {
                return Err(TemplateValidationError(format!("未知字段类型: {}", f.kind)));
            }
            if f.kind != "data" && !(1..=4).contains(&f.size) {
                return Err(TemplateValidationError(format!(
                    "{} 字段字节数需 1~4",
                    f.kind
                )));
            }
            if !f.match_hex.trim().is_empty() {
                let Some(mb) = hex::try_parse(Some(&f.match_hex)) else {
                    return Err(TemplateValidationError(format!(
                        "{} 固定匹配 HEX 非法",
                        f.kind
                    )));
                };
                if f.kind != "data" && mb.len() > f.size.max(0) as usize {
                    return Err(TemplateValidationError(format!(
                        "{} 固定匹配字节数超过字段宽度",
                        f.kind
                    )));
                }
            }
            if f.kind == "length"
                && !f.length_scope.is_empty()
                && !matches!(
                    f.length_scope.as_str(),
                    "payload" | "cmdAndPayload" | "total" | "cmdPayload" | "full"
                )
            {
                return Err(TemplateValidationError(format!(
                    "未知长度口径: {}",
                    f.length_scope
                )));
            }
            for sf in &f.sub_fields {
                if sf.offset < 0 {
                    return Err(TemplateValidationError(format!(
                        "子字段 {} 偏移不能为负",
                        sf.name
                    )));
                }
                if !matches!(
                    sf.data_type.as_str(),
                    "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "f32" | "ascii"
                ) {
                    return Err(TemplateValidationError(format!(
                        "子字段 {} 类型非法: {}",
                        sf.name, sf.data_type
                    )));
                }
            }
        }

        let data = self.fields.iter().find(|f| f.kind == "data");
        let has_length = self.fields.iter().any(|f| f.kind == "length");
        if self.framing_mode == "footer" && self.footer.trim().is_empty() {
            return Err(TemplateValidationError(
                "帧尾定界模式需要配置帧尾".to_owned(),
            ));
        }
        if let Some(d) = data {
            if d.scan_to_footer && self.footer.trim().is_empty() {
                return Err(TemplateValidationError(
                    "帧尾扫描模式需要配置帧尾".to_owned(),
                ));
            }
            if !has_length
                && !d.scan_to_footer
                && !matches!(self.framing_mode.as_str(), "footer" | "timeout")
                && d.data_fixed_size < 0
            {
                return Err(TemplateValidationError(
                    "无长度域时数据域需定长或扫描帧尾".to_owned(),
                ));
            }
        }
        if !(16..=4096).contains(&self.max_frame_length) {
            return Err(TemplateValidationError(
                "帧长上限需在 16~4096 之间".to_owned(),
            ));
        }

        Ok(())
    }

    /// 4 backward-compatible sample templates (v2).
    #[must_use]
    pub fn samples() -> Vec<Self> {
        let mut list = vec![
            Self {
                name: "Modbus 读请求(03) 定长".to_owned(),
                format: "binary".to_owned(),
                framing_mode: "fixed".to_owned(),
                default_big_endian: true,
                header: "01".to_owned(),
                fields: vec![
                    FrameField {
                        kind: "cmd".to_owned(),
                        label: "功能码".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "fixed".to_owned(),
                        label: "起址与数量".to_owned(),
                        size: 4,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "data".to_owned(),
                        label: "数据".to_owned(),
                        data_fixed_size: 0,
                        ..Default::default()
                    },
                ],
                checksum: "crc16Modbus".to_owned(),
                checksum_big_endian: true,
                checksum_scope: "all".to_owned(),
                ..Default::default()
            },
            Self {
                name: "Modbus 写请求(10) 长度域在帧中间".to_owned(),
                format: "binary".to_owned(),
                framing_mode: "length".to_owned(),
                default_big_endian: true,
                header: "01".to_owned(),
                fields: vec![
                    FrameField {
                        kind: "cmd".to_owned(),
                        label: "功能码".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "fixed".to_owned(),
                        label: "起址与数量".to_owned(),
                        size: 4,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "length".to_owned(),
                        label: "字节数".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "data".to_owned(),
                        label: "写入数据".to_owned(),
                        ..Default::default()
                    },
                ],
                checksum: "crc16Modbus".to_owned(),
                checksum_big_endian: true,
                checksum_scope: "all".to_owned(),
                ..Default::default()
            },
            Self {
                name: "Modbus 读响应(03) 长度域".to_owned(),
                format: "binary".to_owned(),
                framing_mode: "length".to_owned(),
                default_big_endian: true,
                header: "01".to_owned(),
                fields: vec![
                    FrameField {
                        kind: "cmd".to_owned(),
                        label: "功能码".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "length".to_owned(),
                        label: "字节数".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "data".to_owned(),
                        label: "寄存器数据".to_owned(),
                        sub_fields: vec![PayloadSubField {
                            name: "reg0".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 0,
                            big_endian: true,
                            scale: 0.1,
                            unit: "°C".to_owned(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
                checksum: "crc16Modbus".to_owned(),
                checksum_big_endian: true,
                checksum_scope: "all".to_owned(),
                ..Default::default()
            },
            Self {
                name: "EM 协议 帧尾扫描".to_owned(),
                format: "binary".to_owned(),
                framing_mode: "footer".to_owned(),
                default_big_endian: true,
                header: "EA".to_owned(),
                fields: vec![
                    FrameField {
                        kind: "fixed".to_owned(),
                        label: "源/目的地址".to_owned(),
                        size: 2,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "cmd".to_owned(),
                        label: "命令".to_owned(),
                        size: 1,
                        ..Default::default()
                    },
                    FrameField {
                        kind: "data".to_owned(),
                        label: "载荷".to_owned(),
                        scan_to_footer: true,
                        ..Default::default()
                    },
                ],
                checksum: "crc16Modbus".to_owned(),
                checksum_big_endian: true,
                checksum_scope: "all".to_owned(),
                footer: "ED".to_owned(),
                ..Default::default()
            },
        ];

        list[0].sample_hex = FrameTester::build_sample_hex(&list[0], Some(&[]), Some(&[0x03]));
        list[1].sample_hex =
            FrameTester::build_sample_hex(&list[1], Some(&[0xAA, 0xBB, 0xCC, 0xDD]), Some(&[0x10]));
        list[2].sample_hex =
            FrameTester::build_sample_hex(&list[2], Some(&[0x00, 0xFA]), Some(&[0x03]));
        list[3].sample_hex =
            FrameTester::build_sample_hex(&list[3], Some(&[0x11, 0x22, 0x33]), Some(&[0x05]));
        list
    }

    /// 5 curated default presets for Template Studio.
    #[must_use]
    pub fn default_presets() -> Vec<Self> {
        let mut modbus_read_resp = Self {
            name: "Modbus-RTU 读响应 (03)".to_owned(),
            enabled: true,
            format: "binary".to_owned(),
            framing_mode: "length".to_owned(),
            default_big_endian: true,
            timeout_ms: 20,
            header: "01".to_owned(),
            footer: String::new(),
            max_frame_length: 256,
            checksum: "crc16Modbus".to_owned(),
            checksum_big_endian: false,
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField {
                    kind: "cmd".to_owned(),
                    label: "功能码".to_owned(),
                    size: 1,
                    ..Default::default()
                },
                FrameField {
                    kind: "length".to_owned(),
                    label: "字节数".to_owned(),
                    size: 1,
                    big_endian: true,
                    length_scope: "payload".to_owned(),
                    length_offset: 0,
                    ..Default::default()
                },
                FrameField {
                    kind: "data".to_owned(),
                    label: "寄存器数据".to_owned(),
                    sub_fields: vec![
                        PayloadSubField {
                            name: "reg0".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 0,
                            big_endian: true,
                            scale: 0.1,
                            unit: "°C".to_owned(),
                            ..Default::default()
                        },
                        PayloadSubField {
                            name: "reg1".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 2,
                            big_endian: true,
                            scale: 0.01,
                            unit: "V".to_owned(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        modbus_read_resp.sample_hex = FrameTester::build_sample_hex(
            &modbus_read_resp,
            Some(&[0x00, 0xFA, 0x01, 0x2C]),
            Some(&[0x03]),
        );

        let mut modbus_read_req = Self {
            name: "Modbus-RTU 读请求 (03)".to_owned(),
            enabled: true,
            format: "binary".to_owned(),
            framing_mode: "fixed".to_owned(),
            default_big_endian: true,
            timeout_ms: 20,
            header: "01".to_owned(),
            footer: String::new(),
            max_frame_length: 64,
            checksum: "crc16Modbus".to_owned(),
            checksum_big_endian: false,
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField {
                    kind: "cmd".to_owned(),
                    label: "功能码".to_owned(),
                    size: 1,
                    ..Default::default()
                },
                FrameField {
                    kind: "data".to_owned(),
                    label: "寄存器区间".to_owned(),
                    data_fixed_size: 4,
                    sub_fields: vec![
                        PayloadSubField {
                            name: "startAddr".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 0,
                            big_endian: true,
                            scale: 1.0,
                            unit: String::new(),
                            ..Default::default()
                        },
                        PayloadSubField {
                            name: "regCount".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 2,
                            big_endian: true,
                            scale: 1.0,
                            unit: "reg".to_owned(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        modbus_read_req.sample_hex = FrameTester::build_sample_hex(
            &modbus_read_req,
            Some(&[0x00, 0x00, 0x00, 0x02]),
            Some(&[0x03]),
        );

        let mut aa55_telemetry = Self {
            name: "AA55 传感器遥测帧".to_owned(),
            enabled: true,
            format: "binary".to_owned(),
            framing_mode: "length".to_owned(),
            default_big_endian: true,
            timeout_ms: 20,
            header: "AA 55".to_owned(),
            footer: String::new(),
            max_frame_length: 128,
            checksum: "crc16Ccitt".to_owned(),
            checksum_big_endian: true,
            checksum_scope: "all".to_owned(),
            fields: vec![
                FrameField {
                    kind: "length".to_owned(),
                    label: "帧长".to_owned(),
                    size: 1,
                    big_endian: true,
                    length_scope: "cmdAndPayload".to_owned(),
                    length_offset: 0,
                    ..Default::default()
                },
                FrameField {
                    kind: "cmd".to_owned(),
                    label: "命令".to_owned(),
                    size: 1,
                    ..Default::default()
                },
                FrameField {
                    kind: "data".to_owned(),
                    label: "遥测载荷".to_owned(),
                    sub_fields: vec![
                        PayloadSubField {
                            name: "temp".to_owned(),
                            data_type: "i16".to_owned(),
                            offset: 0,
                            big_endian: true,
                            scale: 0.01,
                            unit: "°C".to_owned(),
                            ..Default::default()
                        },
                        PayloadSubField {
                            name: "humi".to_owned(),
                            data_type: "u8".to_owned(),
                            offset: 2,
                            big_endian: true,
                            scale: 0.5,
                            unit: "%".to_owned(),
                            ..Default::default()
                        },
                        PayloadSubField {
                            name: "vbat".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 3,
                            big_endian: true,
                            scale: 0.001,
                            unit: "V".to_owned(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        aa55_telemetry.sample_hex = FrameTester::build_sample_hex(
            &aa55_telemetry,
            Some(&[0x09, 0xE3, 0x74, 0x0E, 0x7E]),
            Some(&[0x81]),
        );

        let mut em_footer = Self {
            name: "EM 帧尾定界协议".to_owned(),
            enabled: false,
            format: "binary".to_owned(),
            framing_mode: "footer".to_owned(),
            default_big_endian: false,
            timeout_ms: 20,
            header: "EA".to_owned(),
            footer: "ED".to_owned(),
            max_frame_length: 256,
            checksum: "crc16Modbus".to_owned(),
            checksum_big_endian: false,
            checksum_scope: "afterHeader".to_owned(),
            fields: vec![
                FrameField {
                    kind: "addr".to_owned(),
                    label: "设备地址".to_owned(),
                    size: 1,
                    match_hex: "01".to_owned(),
                    ..Default::default()
                },
                FrameField {
                    kind: "cmd".to_owned(),
                    label: "命令".to_owned(),
                    size: 1,
                    ..Default::default()
                },
                FrameField {
                    kind: "data".to_owned(),
                    label: "载荷".to_owned(),
                    scan_to_footer: true,
                    sub_fields: vec![
                        PayloadSubField {
                            name: "status".to_owned(),
                            data_type: "u8".to_owned(),
                            offset: 0,
                            big_endian: false,
                            scale: 1.0,
                            unit: String::new(),
                            ..Default::default()
                        },
                        PayloadSubField {
                            name: "adc".to_owned(),
                            data_type: "u16".to_owned(),
                            offset: 1,
                            big_endian: false,
                            scale: 0.001,
                            unit: "V".to_owned(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        em_footer.sample_hex = FrameTester::build_sample_hex(
            &em_footer,
            Some(&[0x01, 0x7E, 0x0E]),
            Some(&[0x12]),
        );

        let mut nmea_ascii = Self {
            name: "NMEA / ASCII 行协议".to_owned(),
            enabled: false,
            format: "ascii".to_owned(),
            framing_mode: "footer".to_owned(),
            default_big_endian: true,
            timeout_ms: 30,
            header: "24".to_owned(),
            footer: "0D 0A".to_owned(),
            max_frame_length: 512,
            checksum: "xor".to_owned(),
            checksum_big_endian: true,
            checksum_scope: "afterHeader".to_owned(),
            fields: vec![FrameField {
                kind: "data".to_owned(),
                label: "ASCII 正文".to_owned(),
                scan_to_footer: true,
                sub_fields: vec![PayloadSubField {
                    name: "sentence".to_owned(),
                    data_type: "ascii".to_owned(),
                    offset: 0,
                    length: 0,
                    big_endian: true,
                    scale: 1.0,
                    unit: String::new(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        nmea_ascii.sample_hex =
            FrameTester::build_sample_hex(&nmea_ascii, Some(b"TEMP,25.31,58.2"), None);

        vec![
            modbus_read_resp,
            modbus_read_req,
            aa55_telemetry,
            em_footer,
            nmea_ascii,
        ]
    }

    /// Migrate a v1 template JSON object (with `lengthBytes` and without `fields`) to v2 field chain.
    #[must_use]
    pub fn migrate_v1(el: &serde_json::Value) -> Option<Self> {
        let obj = el.as_object()?;
        if obj.contains_key("fields") {
            return None;
        }
        if !obj.contains_key("lengthBytes") {
            return None;
        }

        let length_bytes = obj
            .get("lengthBytes")
            .and_then(|v| v.as_i64())
            .unwrap_or(1) as i32;
        let cmd_bytes = obj.get("cmdBytes").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
        let fixed_payload = obj
            .get("fixedPayloadLength")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let len_big = obj
            .get("lengthBigEndian")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let ck_big = obj
            .get("checksumBigEndian")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mut t = Self {
            name: obj
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("迁移")
                .to_owned(),
            header: obj
                .get("header")
                .and_then(|v| v.as_str())
                .unwrap_or("AA 55")
                .to_owned(),
            footer: obj
                .get("footer")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            checksum: obj
                .get("checksum")
                .and_then(|v| v.as_str())
                .unwrap_or("crc16Modbus")
                .to_owned(),
            checksum_big_endian: ck_big,
            max_frame_length: obj
                .get("maxFrameLength")
                .and_then(|v| v.as_i64())
                .unwrap_or(512) as i32,
            framing_mode: if length_bytes > 0 {
                "length".to_owned()
            } else {
                "fixed".to_owned()
            },
            ..Default::default()
        };

        if cmd_bytes > 0 {
            t.fields.push(FrameField {
                kind: "cmd".to_owned(),
                size: cmd_bytes,
                ..Default::default()
            });
        }
        if length_bytes > 0 {
            t.fields.push(FrameField {
                kind: "length".to_owned(),
                size: length_bytes,
                big_endian: len_big,
                ..Default::default()
            });
        }
        t.fields.push(if length_bytes > 0 {
            FrameField {
                kind: "data".to_owned(),
                ..Default::default()
            }
        } else {
            FrameField {
                kind: "data".to_owned(),
                data_fixed_size: fixed_payload,
                ..Default::default()
            }
        });
        Some(t)
    }
}
