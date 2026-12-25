//! Modbus RTU / TCP frame builder, CRC-16/MBAP verifier, and field-level decoder.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/ModbusHelper.cs`.

use crate::checksum::{self, ChecksumAlgorithm};
use crate::hex;
use crate::toolkit::hardware_net::try_parse_toolkit_hex_bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModbusTransport {
    Rtu = 0,
    Tcp = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ModbusFunctionCode {
    ReadCoils = 0x01,
    ReadDiscreteInputs = 0x02,
    ReadHoldingRegisters = 0x03,
    ReadInputRegisters = 0x04,
    WriteSingleCoil = 0x05,
    WriteSingleRegister = 0x06,
    WriteMultipleCoils = 0x0F,
    WriteMultipleRegisters = 0x10,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModbusFieldItem {
    pub name: String,
    pub raw_hex: String,
    pub value_description: String,
}

impl ModbusFieldItem {
    fn new(name: impl Into<String>, raw_hex: impl Into<String>, desc: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            raw_hex: raw_hex.into(),
            value_description: desc.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModbusBuildRequest {
    pub transport: ModbusTransport,
    pub slave_id: u8,
    pub function_code: ModbusFunctionCode,
    pub start_address: u16,
    pub quantity: u16,
    pub single_value: u16,
    pub single_coil_on: bool,
    pub coil_values: Vec<bool>,
    pub register_values: Vec<u16>,
    pub transaction_id: u16,
}

impl Default for ModbusBuildRequest {
    fn default() -> Self {
        Self {
            transport: ModbusTransport::Rtu,
            slave_id: 1,
            function_code: ModbusFunctionCode::ReadHoldingRegisters,
            start_address: 0,
            quantity: 1,
            single_value: 0,
            single_coil_on: false,
            coil_values: Vec::new(),
            register_values: Vec::new(),
            transaction_id: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModbusBuildResult {
    pub is_success: bool,
    pub frame: Vec<u8>,
    pub frame_hex: String,
    pub crc_hex: Option<String>,
    pub mbap_header_hex: Option<String>,
    pub fields: Vec<ModbusFieldItem>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModbusDecodeResult {
    pub is_valid: bool,
    pub crc_valid: Option<bool>,
    pub expected_crc_hex: Option<String>,
    pub actual_crc_hex: Option<String>,
    pub slave_id: u8,
    pub function_code: u8,
    pub function_name_zh: String,
    pub is_exception: bool,
    pub exception_code: Option<u8>,
    pub exception_name_zh: Option<String>,
    pub direction_hint: String,
    pub fields: Vec<ModbusFieldItem>,
    pub error_message: Option<String>,
}

pub struct ModbusHelper;

impl ModbusHelper {
    #[must_use]
    pub fn function_name_zh(fc: u8) -> String {
        match fc {
            0x01 => "读线圈 (Read Coils)".to_owned(),
            0x02 => "读离散输入 (Read Discrete Inputs)".to_owned(),
            0x03 => "读保持寄存器 (Read Holding Registers)".to_owned(),
            0x04 => "读输入寄存器 (Read Input Registers)".to_owned(),
            0x05 => "写单个线圈 (Write Single Coil)".to_owned(),
            0x06 => "写单个寄存器 (Write Single Register)".to_owned(),
            0x07 => "读异常状态 (Read Exception Status)".to_owned(),
            0x08 => "诊断 (Diagnostics)".to_owned(),
            0x0B => "获取通信事件计数器".to_owned(),
            0x0C => "获取通信事件记录".to_owned(),
            0x0F => "写多个线圈 (Write Multiple Coils)".to_owned(),
            0x10 => "写多个寄存器 (Write Multiple Registers)".to_owned(),
            0x11 => "报告从站 ID (Report Server ID)".to_owned(),
            0x14 => "读文件记录".to_owned(),
            0x15 => "写文件记录".to_owned(),
            0x16 => "屏蔽写寄存器 (Mask Write Register)".to_owned(),
            0x17 => "读写多个寄存器 (Read/Write Multiple Registers)".to_owned(),
            0x2B => "封装接口传输 (MEI)".to_owned(),
            _ => format!("扩展/未知功能码 (0x{fc:02X})"),
        }
    }

    #[must_use]
    pub fn exception_name_zh(code: u8) -> String {
        match code {
            0x01 => "非法功能码 (Illegal Function)".to_owned(),
            0x02 => "非法数据地址 (Illegal Data Address)".to_owned(),
            0x03 => "非法数据值 (Illegal Data Value)".to_owned(),
            0x04 => "从站设备故障 (Server Device Failure)".to_owned(),
            0x05 => "已确认处理中 (Acknowledge)".to_owned(),
            0x06 => "从站设备忙 (Server Device Busy)".to_owned(),
            0x07 => "否定确认 (Negative Acknowledge)".to_owned(),
            0x08 => "存储奇偶校验错误 (Memory Parity Error)".to_owned(),
            0x09 => "保留异常码 (Reserved)".to_owned(),
            0x0A => "网关路径不可用 (Gateway Path Unavailable)".to_owned(),
            0x0B => "网关目标设备无响应 (Gateway Target Device Failed to Respond)".to_owned(),
            _ => format!("未知异常码 (0x{code:02X})"),
        }
    }

    pub fn try_parse_u16_token(text: Option<&str>) -> Result<u16, String> {
        let Some(raw) = text else {
            return Err("数值不能为空".to_owned());
        };
        let token = raw.trim();
        if token.is_empty() {
            return Err("数值不能为空".to_owned());
        }
        if let Some(hex_part) = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
        {
            return u16::from_str_radix(hex_part, 16)
                .map_err(|_| format!("十六进制数值 \"{token}\" 无效或超出 0x0000~0xFFFF 范围"));
        }
        token
            .parse::<u16>()
            .map_err(|_| format!("数值 \"{token}\" 无效或超出 0~65535 范围"))
    }

    pub fn try_parse_register_values(text: Option<&str>) -> Result<Vec<u16>, String> {
        let Some(raw) = text else {
            return Err("请输入至少 1 个寄存器写入值（支持十进制或 0x 十六进制，以逗号或空格分隔）".to_owned());
        };
        let tokens: Vec<&str> = raw
            .split([' ', ',', ';', '\t', '\r', '\n', '，', '；'])
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Err("请输入至少 1 个寄存器写入值".to_owned());
        }
        let mut out = Vec::with_capacity(tokens.len());
        for (i, t) in tokens.iter().enumerate() {
            let v = Self::try_parse_u16_token(Some(t))
                .map_err(|e| format!("第 {} 个寄存器值无效：{e}", i + 1))?;
            out.push(v);
        }
        Ok(out)
    }

    pub fn try_parse_coil_values(text: Option<&str>) -> Result<Vec<bool>, String> {
        let Some(raw) = text else {
            return Err("请输入至少 1 个线圈状态（如 1 0 1 1 或 1011）".to_owned());
        };
        let tokens: Vec<&str> = raw
            .trim()
            .split([' ', ',', ';', '\t', '\r', '\n', '，', '；'])
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Err("请输入至少 1 个线圈状态（如 1 0 1 1 或 1011）".to_owned());
        }
        if tokens.len() == 1
            && tokens[0].len() > 1
            && tokens[0].bytes().all(|b| b == b'0' || b == b'1')
        {
            return Ok(tokens[0].bytes().map(|b| b == b'1').collect());
        }

        let mut out = Vec::with_capacity(tokens.len());
        for (i, &t) in tokens.iter().enumerate() {
            if t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("on") {
                out.push(true);
            } else if t == "0" || t.eq_ignore_ascii_case("false") || t.eq_ignore_ascii_case("off") {
                out.push(false);
            } else {
                return Err(format!(
                    "第 {} 个线圈值 \"{t}\" 无效（请使用 1/0、ON/OFF 或 true/false）",
                    i + 1
                ));
            }
        }
        Ok(out)
    }

    #[must_use]
    pub fn build_frame(req: &ModbusBuildRequest) -> ModbusBuildResult {
        if req.transport == ModbusTransport::Rtu && req.slave_id > 247 {
            return build_error(&format!(
                "从站地址 {} 超出 Modbus RTU 合法范围（0~247，0 为广播地址）",
                req.slave_id
            ));
        }

        let mut pdu_fields = Vec::with_capacity(8);
        let pdu: Vec<u8> = match req.function_code {
            ModbusFunctionCode::ReadCoils | ModbusFunctionCode::ReadDiscreteInputs => {
                if req.quantity < 1 || req.quantity > 2000 {
                    return build_error(&format!(
                        "读取数量 {} 超出范围（功能码 0x{:02X} 允许 1~2000）",
                        req.quantity, req.function_code as u8
                    ));
                }
                let mut p = vec![req.function_code as u8, 0, 0, 0, 0];
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&req.quantity.to_be_bytes());
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    format!("{:02X}", p[0]),
                    format!("0x{:02X} {}", p[0], Self::function_name_zh(p[0])),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "起始地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "读取数量",
                    hex::encode(&p[3..5]),
                    format!("{} (0x{:04X})", req.quantity, req.quantity),
                ));
                p
            }
            ModbusFunctionCode::ReadHoldingRegisters | ModbusFunctionCode::ReadInputRegisters => {
                if req.quantity < 1 || req.quantity > 125 {
                    return build_error(&format!(
                        "读取寄存器数量 {} 超出范围（功能码 0x{:02X} 允许 1~125）",
                        req.quantity, req.function_code as u8
                    ));
                }
                let mut p = vec![req.function_code as u8, 0, 0, 0, 0];
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&req.quantity.to_be_bytes());
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    format!("{:02X}", p[0]),
                    format!("0x{:02X} {}", p[0], Self::function_name_zh(p[0])),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "起始地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "寄存器数量",
                    hex::encode(&p[3..5]),
                    format!("{} 个寄存器 (0x{:04X})", req.quantity, req.quantity),
                ));
                p
            }
            ModbusFunctionCode::WriteSingleCoil => {
                let word: u16 = if req.single_coil_on { 0xFF00 } else { 0x0000 };
                let mut p = vec![0x05, 0, 0, 0, 0];
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&word.to_be_bytes());
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    "05",
                    format!("0x05 {}", Self::function_name_zh(0x05)),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "线圈地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "写入状态",
                    hex::encode(&p[3..5]),
                    if req.single_coil_on {
                        "0xFF00 (ON / 闭合)"
                    } else {
                        "0x0000 (OFF / 断开)"
                    },
                ));
                p
            }
            ModbusFunctionCode::WriteSingleRegister => {
                let mut p = vec![0x06, 0, 0, 0, 0];
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&req.single_value.to_be_bytes());
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    "06",
                    format!("0x06 {}", Self::function_name_zh(0x06)),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "寄存器地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "写入值",
                    hex::encode(&p[3..5]),
                    format!(
                        "0x{:04X} (无符号 {} / 有符号 {})",
                        req.single_value, req.single_value, req.single_value as i16
                    ),
                ));
                p
            }
            ModbusFunctionCode::WriteMultipleCoils => {
                let coils = &req.coil_values;
                if coils.is_empty() {
                    return build_error("写多个线圈（0x0F）须至少提供 1 个线圈状态");
                }
                if coils.len() > 1968 {
                    return build_error(&format!(
                        "写入线圈数量 {} 超出范围（功能码 0x0F 允许 1~1968）",
                        coils.len()
                    ));
                }
                let qty = coils.len() as u16;
                let byte_count = coils.len().div_ceil(8) as u8;
                let mut p = vec![0u8; 6 + usize::from(byte_count)];
                p[0] = 0x0F;
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&qty.to_be_bytes());
                p[5] = byte_count;
                for (i, &c) in coils.iter().enumerate() {
                    if c {
                        p[6 + i / 8] |= 1u8 << (i % 8);
                    }
                }
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    "0F",
                    format!("0x0F {}", Self::function_name_zh(0x0F)),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "起始地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "线圈数量",
                    hex::encode(&p[3..5]),
                    format!("{qty} 个线圈"),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "字节数",
                    format!("{byte_count:02X}"),
                    format!("{byte_count} 字节"),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "线圈数据",
                    hex::encode(&p[6..]),
                    format_coil_bits_summary(&p[6..], usize::from(qty)),
                ));
                p
            }
            ModbusFunctionCode::WriteMultipleRegisters => {
                let regs = &req.register_values;
                if regs.is_empty() {
                    return build_error("写多个寄存器（0x10）须至少提供 1 个寄存器值");
                }
                if regs.len() > 123 {
                    return build_error(&format!(
                        "写入寄存器数量 {} 超出范围（功能码 0x10 允许 1~123）",
                        regs.len()
                    ));
                }
                let qty = regs.len() as u16;
                let byte_count = (regs.len() * 2) as u8;
                let mut p = vec![0u8; 6 + usize::from(byte_count)];
                p[0] = 0x10;
                p[1..3].copy_from_slice(&req.start_address.to_be_bytes());
                p[3..5].copy_from_slice(&qty.to_be_bytes());
                p[5] = byte_count;
                for (i, &v) in regs.iter().enumerate() {
                    p[6 + i * 2..8 + i * 2].copy_from_slice(&v.to_be_bytes());
                }
                pdu_fields.push(ModbusFieldItem::new(
                    "功能码 (FC)",
                    "10",
                    format!("0x10 {}", Self::function_name_zh(0x10)),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "起始地址",
                    hex::encode(&p[1..3]),
                    format!("0x{:04X} ({})", req.start_address, req.start_address),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "寄存器数量",
                    hex::encode(&p[3..5]),
                    format!("{qty} 个寄存器"),
                ));
                pdu_fields.push(ModbusFieldItem::new(
                    "字节数",
                    format!("{byte_count:02X}"),
                    format!("{byte_count} 字节"),
                ));
                for (i, &v) in regs.iter().enumerate() {
                    let addr = req.start_address.wrapping_add(i as u16);
                    pdu_fields.push(ModbusFieldItem::new(
                        format!("寄存器[{i}] (地址 0x{addr:04X})"),
                        hex::encode(&p[6 + i * 2..8 + i * 2]),
                        format!("0x{v:04X} (无符号 {v} / 有符号 {})", v as i16),
                    ));
                }
                p
            }
        };

        let mut fields = Vec::with_capacity(pdu_fields.len() + 5);
        if req.transport == ModbusTransport::Rtu {
            let mut frame = vec![0u8; 1 + pdu.len() + 2];
            frame[0] = req.slave_id;
            frame[1..1 + pdu.len()].copy_from_slice(&pdu);
            let split = 1 + pdu.len();
            let mut crc_buf = [0u8; 2];
            checksum::compute_into(ChecksumAlgorithm::Crc16Modbus, &frame[..split], &mut crc_buf);
            frame[split..split + 2].copy_from_slice(&crc_buf);

            let crc_hex = hex::encode(&crc_buf);
            let crc_val = u16::from_le_bytes(crc_buf);
            fields.push(ModbusFieldItem::new(
                "从站地址 (Slave ID)",
                format!("{:02X}", req.slave_id),
                if req.slave_id == 0 {
                    "0 (广播地址)".to_owned()
                } else {
                    format!("{} (0x{:02X})", req.slave_id, req.slave_id)
                },
            ));
            fields.extend(pdu_fields);
            fields.push(ModbusFieldItem::new(
                "CRC-16/Modbus (小端)",
                crc_hex.clone(),
                format!("线序 {crc_hex}（校验值 0x{crc_val:04X}）"),
            ));

            ModbusBuildResult {
                is_success: true,
                frame_hex: hex::encode(&frame),
                frame,
                crc_hex: Some(crc_hex),
                mbap_header_hex: None,
                fields,
                error_message: None,
            }
        } else {
            let mbap_len = (1 + pdu.len()) as u16;
            let mut frame = vec![0u8; 7 + pdu.len()];
            frame[0..2].copy_from_slice(&req.transaction_id.to_be_bytes());
            frame[2..4].copy_from_slice(&0u16.to_be_bytes());
            frame[4..6].copy_from_slice(&mbap_len.to_be_bytes());
            frame[6] = req.slave_id;
            frame[7..].copy_from_slice(&pdu);

            let mbap_hex = hex::encode(&frame[..7]);
            fields.push(ModbusFieldItem::new(
                "事务标识 (Transaction ID)",
                hex::encode(&frame[0..2]),
                format!("0x{:04X} ({})", req.transaction_id, req.transaction_id),
            ));
            fields.push(ModbusFieldItem::new(
                "协议标识 (Protocol ID)",
                "00 00",
                "0x0000 (Modbus TCP)",
            ));
            fields.push(ModbusFieldItem::new(
                "后续长度 (Length)",
                hex::encode(&frame[4..6]),
                format!("{mbap_len} 字节（含 Unit ID 与 PDU）"),
            ));
            fields.push(ModbusFieldItem::new(
                "单元标识 (Unit ID)",
                format!("{:02X}", req.slave_id),
                format!("{} (0x{:02X})", req.slave_id, req.slave_id),
            ));
            fields.extend(pdu_fields);

            ModbusBuildResult {
                is_success: true,
                frame_hex: hex::encode(&frame),
                frame,
                crc_hex: None,
                mbap_header_hex: Some(mbap_hex),
                fields,
                error_message: None,
            }
        }
    }

    #[must_use]
    pub fn build_read(
        transport: ModbusTransport,
        slave_id: u8,
        function_code: ModbusFunctionCode,
        start_address: u16,
        quantity: u16,
        transaction_id: u16,
    ) -> ModbusBuildResult {
        Self::build_frame(&ModbusBuildRequest {
            transport,
            slave_id,
            function_code,
            start_address,
            quantity,
            transaction_id,
            ..Default::default()
        })
    }

    #[must_use]
    pub fn build_write_single_coil(
        transport: ModbusTransport,
        slave_id: u8,
        address: u16,
        on: bool,
        transaction_id: u16,
    ) -> ModbusBuildResult {
        Self::build_frame(&ModbusBuildRequest {
            transport,
            slave_id,
            function_code: ModbusFunctionCode::WriteSingleCoil,
            start_address: address,
            single_coil_on: on,
            transaction_id,
            ..Default::default()
        })
    }

    #[must_use]
    pub fn build_write_single_register(
        transport: ModbusTransport,
        slave_id: u8,
        address: u16,
        value: u16,
        transaction_id: u16,
    ) -> ModbusBuildResult {
        Self::build_frame(&ModbusBuildRequest {
            transport,
            slave_id,
            function_code: ModbusFunctionCode::WriteSingleRegister,
            start_address: address,
            single_value: value,
            transaction_id,
            ..Default::default()
        })
    }

    #[must_use]
    pub fn build_write_multiple_coils(
        transport: ModbusTransport,
        slave_id: u8,
        start_address: u16,
        coils: &[bool],
        transaction_id: u16,
    ) -> ModbusBuildResult {
        Self::build_frame(&ModbusBuildRequest {
            transport,
            slave_id,
            function_code: ModbusFunctionCode::WriteMultipleCoils,
            start_address,
            coil_values: coils.to_vec(),
            transaction_id,
            ..Default::default()
        })
    }

    #[must_use]
    pub fn build_write_multiple_registers(
        transport: ModbusTransport,
        slave_id: u8,
        start_address: u16,
        registers: &[u16],
        transaction_id: u16,
    ) -> ModbusBuildResult {
        Self::build_frame(&ModbusBuildRequest {
            transport,
            slave_id,
            function_code: ModbusFunctionCode::WriteMultipleRegisters,
            start_address,
            register_values: registers.to_vec(),
            transaction_id,
            ..Default::default()
        })
    }

    #[must_use]
    pub fn decode_frame_hex(hex_text: Option<&str>, transport: ModbusTransport) -> ModbusDecodeResult {
        let bytes = match try_parse_toolkit_hex_bytes(hex_text, false, false) {
            Ok(b) => b,
            Err(err) => {
                return ModbusDecodeResult {
                    is_valid: false,
                    crc_valid: None,
                    expected_crc_hex: None,
                    actual_crc_hex: None,
                    slave_id: 0,
                    function_code: 0,
                    function_name_zh: "—".to_owned(),
                    is_exception: false,
                    exception_code: None,
                    exception_name_zh: None,
                    direction_hint: "无效输入".to_owned(),
                    fields: Vec::new(),
                    error_message: Some(err),
                };
            }
        };
        if bytes.is_empty() {
            return ModbusDecodeResult {
                is_valid: false,
                crc_valid: None,
                expected_crc_hex: None,
                actual_crc_hex: None,
                slave_id: 0,
                function_code: 0,
                function_name_zh: "—".to_owned(),
                is_exception: false,
                exception_code: None,
                exception_name_zh: None,
                direction_hint: "空帧".to_owned(),
                fields: Vec::new(),
                error_message: Some("请输入待解析的 Modbus 帧 HEX 数据".to_owned()),
            };
        }
        Self::decode_frame(&bytes, transport)
    }

    #[must_use]
    pub fn decode_frame(frame: &[u8], transport: ModbusTransport) -> ModbusDecodeResult {
        let mut fields = Vec::with_capacity(10);
        let mut errors = Vec::new();
        let mut crc_valid = None;
        let mut expected_crc_hex = None;
        let mut actual_crc_hex = None;

        let (slave_id, pdu) = if transport == ModbusTransport::Rtu {
            if frame.len() < 4 {
                let fc = frame.get(1).copied().unwrap_or(0);
                return ModbusDecodeResult {
                    is_valid: false,
                    crc_valid: Some(false),
                    expected_crc_hex: None,
                    actual_crc_hex: None,
                    slave_id: frame.first().copied().unwrap_or(0),
                    function_code: fc,
                    function_name_zh: if frame.len() > 1 {
                        Self::function_name_zh(fc & 0x7F)
                    } else {
                        "—".to_owned()
                    },
                    is_exception: frame.len() > 1 && (fc & 0x80) != 0,
                    exception_code: None,
                    exception_name_zh: None,
                    direction_hint: "帧不完整".to_owned(),
                    fields: Vec::new(),
                    error_message: Some(format!(
                        "Modbus RTU 帧长度不足（至少需要 4 字节，当前 {} 字节）",
                        frame.len()
                    )),
                };
            }

            let split = frame.len() - 2;
            let mut expect = [0u8; 2];
            checksum::compute_into(ChecksumAlgorithm::Crc16Modbus, &frame[..split], &mut expect);
            let actual = &frame[split..];
            let exp_hex = hex::encode(&expect);
            let act_hex = hex::encode(actual);
            let ok = actual == expect;
            if !ok {
                errors.push(format!("CRC-16 校验失败：实际 {act_hex}，期望 {exp_hex}"));
            }
            crc_valid = Some(ok);
            expected_crc_hex = Some(exp_hex);
            actual_crc_hex = Some(act_hex);

            let sid = frame[0];
            if sid > 247 {
                errors.push(format!("从站地址 {sid} 超出 RTU 规范范围（0~247）"));
            }
            fields.push(ModbusFieldItem::new(
                "从站地址 (Slave ID)",
                format!("{sid:02X}"),
                if sid == 0 {
                    "0 (广播地址)".to_owned()
                } else {
                    format!("{sid} (0x{sid:02X})")
                },
            ));
            (sid, &frame[1..split])
        } else {
            if frame.len() < 8 {
                return ModbusDecodeResult {
                    is_valid: false,
                    crc_valid: None,
                    expected_crc_hex: None,
                    actual_crc_hex: None,
                    slave_id: frame.get(6).copied().unwrap_or(0),
                    function_code: frame.get(7).copied().unwrap_or(0),
                    function_name_zh: "—".to_owned(),
                    is_exception: false,
                    exception_code: None,
                    exception_name_zh: None,
                    direction_hint: "帧不完整".to_owned(),
                    fields: Vec::new(),
                    error_message: Some(format!(
                        "Modbus TCP 帧长度不足（至少需要 8 字节，当前 {} 字节）",
                        frame.len()
                    )),
                };
            }
            let trans_id = u16::from_be_bytes([frame[0], frame[1]]);
            let proto_id = u16::from_be_bytes([frame[2], frame[3]]);
            let mbap_len = u16::from_be_bytes([frame[4], frame[5]]);
            let sid = frame[6];

            fields.push(ModbusFieldItem::new(
                "事务标识 (Transaction ID)",
                hex::encode(&frame[0..2]),
                format!("0x{trans_id:04X} ({trans_id})"),
            ));
            fields.push(ModbusFieldItem::new(
                "协议标识 (Protocol ID)",
                hex::encode(&frame[2..4]),
                if proto_id == 0 {
                    "0x0000 (Modbus TCP)".to_owned()
                } else {
                    format!("0x{proto_id:04X}（非法，应为 0x0000）")
                },
            ));
            fields.push(ModbusFieldItem::new(
                "后续长度 (Length)",
                hex::encode(&frame[4..6]),
                format!("{mbap_len} 字节（实际后续 {} 字节）", frame.len() - 6),
            ));
            fields.push(ModbusFieldItem::new(
                "单元标识 (Unit ID)",
                format!("{sid:02X}"),
                format!("{sid} (0x{sid:02X})"),
            ));

            if proto_id != 0 {
                errors.push(format!("MBAP 协议标识应为 0x0000，当前为 0x{proto_id:04X}"));
            }
            if usize::from(mbap_len) != frame.len() - 6 {
                errors.push(format!(
                    "MBAP 长度字段不匹配：头部声明 {mbap_len} 字节，实际后续为 {} 字节",
                    frame.len() - 6
                ));
            }
            (sid, &frame[7..])
        };

        let raw_fc = pdu[0];
        let is_exception = (raw_fc & 0x80) != 0;
        let base_fc = raw_fc & 0x7F;
        let fc_name = Self::function_name_zh(base_fc);
        let mut exception_code = None;
        let mut exception_name = None;

        let direction_hint = if is_exception {
            fields.push(ModbusFieldItem::new(
                "异常功能码",
                format!("{raw_fc:02X}"),
                format!("0x{raw_fc:02X}（原功能码 0x{base_fc:02X} {fc_name} | 0x80）"),
            ));
            if pdu.len() != 2 {
                errors.push(format!("异常响应 PDU 长度应为 2 字节，当前为 {} 字节", pdu.len()));
            }
            if pdu.len() > 1 {
                let ec = pdu[1];
                let en = Self::exception_name_zh(ec);
                fields.push(ModbusFieldItem::new(
                    "异常码",
                    format!("{ec:02X}"),
                    format!("0x{ec:02X} {en}"),
                ));
                exception_code = Some(ec);
                exception_name = Some(en);
            }
            "异常响应 (Exception)".to_owned()
        } else {
            fields.push(ModbusFieldItem::new(
                "功能码 (FC)",
                format!("{raw_fc:02X}"),
                format!("0x{raw_fc:02X} {fc_name}"),
            ));
            decode_normal_pdu(raw_fc, pdu, &mut fields, &mut errors)
        };

        if transport == ModbusTransport::Rtu
            && let (Some(act), Some(exp)) = (&actual_crc_hex, &expected_crc_hex)
        {
            let actual_val = u16::from_le_bytes([frame[frame.len() - 2], frame[frame.len() - 1]]);
            fields.push(ModbusFieldItem::new(
                "CRC-16/Modbus (小端)",
                act.clone(),
                if crc_valid == Some(true) {
                    format!("校验通过（线序 {act}，值 0x{actual_val:04X}）")
                } else {
                    format!("校验失败（实际 {act}，期望 {exp}）")
                },
            ));
        }

        let error_message = if errors.is_empty() {
            None
        } else {
            Some(errors.join("；"))
        };

        ModbusDecodeResult {
            is_valid: error_message.is_none(),
            crc_valid,
            expected_crc_hex,
            actual_crc_hex,
            slave_id,
            function_code: base_fc,
            function_name_zh: fc_name,
            is_exception,
            exception_code,
            exception_name_zh: exception_name,
            direction_hint,
            fields,
            error_message,
        }
    }
}

fn decode_normal_pdu(
    fc: u8,
    pdu: &[u8],
    fields: &mut Vec<ModbusFieldItem>,
    errors: &mut Vec<String>,
) -> String {
    match fc {
        0x01 | 0x02 => {
            let looks_req = pdu.len() == 5;
            let looks_resp = pdu.len() >= 3 && pdu[1] >= 1 && usize::from(pdu[1]) == pdu.len() - 2;
            if looks_req {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                if (1..=2000).contains(&qty) {
                    fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                    fields.push(ModbusFieldItem::new("读取数量", hex::encode(&pdu[3..5]), format!("{qty} (0x{qty:04X})")));
                    return if looks_resp {
                        "请求 (Request，注：长度亦符合 3 字节响应)".to_owned()
                    } else {
                        "请求 (Request)".to_owned()
                    };
                }
                if !looks_resp {
                    fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                    fields.push(ModbusFieldItem::new("读取数量", hex::encode(&pdu[3..5]), format!("{qty}（超出 1~2000）")));
                    errors.push(format!("读位数量 {qty} 超出合法范围（1~2000）"));
                    return "请求 (Request)".to_owned();
                }
            }
            if looks_resp {
                let bc = pdu[1];
                let data = &pdu[2..];
                fields.push(ModbusFieldItem::new("字节数", format!("{bc:02X}"), format!("{bc} 字节（最多 {} 位）", usize::from(bc) * 8)));
                fields.push(ModbusFieldItem::new("位状态数据", hex::encode(data), format_coil_bits_summary(data, usize::from(bc) * 8)));
                return "响应 (Response)".to_owned();
            }
            if pdu.len() > 1 {
                fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
            }
            errors.push(format!("功能码 0x{:02X} PDU 长度（{} 字节）与请求/响应格式不匹配", pdu[0], pdu.len()));
            "格式异常".to_owned()
        }
        0x03 | 0x04 => {
            if pdu.len() == 5 {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                fields.push(ModbusFieldItem::new("寄存器数量", hex::encode(&pdu[3..5]), format!("{qty} 个寄存器 (0x{qty:04X})")));
                if !(1..=125).contains(&qty) {
                    errors.push(format!("读寄存器数量 {qty} 超出合法范围（1~125）"));
                }
                return "请求 (Request)".to_owned();
            }
            if pdu.len() >= 4 && pdu[1] >= 2 && (pdu[1] & 1) == 0 && pdu.len() == 2 + usize::from(pdu[1]) {
                let bc = pdu[1];
                let reg_count = usize::from(bc) / 2;
                fields.push(ModbusFieldItem::new("字节数", format!("{bc:02X}"), format!("{bc} 字节（{reg_count} 个寄存器）")));
                for i in 0..reg_count {
                    let slice = &pdu[2 + i * 2..4 + i * 2];
                    let val = u16::from_be_bytes([slice[0], slice[1]]);
                    fields.push(ModbusFieldItem::new(
                        format!("寄存器[{i}]"),
                        hex::encode(slice),
                        format!("0x{val:04X} (无符号 {val} / 有符号 {})", val as i16),
                    ));
                }
                return "响应 (Response)".to_owned();
            }
            if pdu.len() > 1 {
                fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
            }
            errors.push(format!("功能码 0x{:02X} PDU 长度（{} 字节）或字节计数字段不合法", pdu[0], pdu.len()));
            "格式异常".to_owned()
        }
        0x05 => {
            if pdu.len() != 5 {
                if pdu.len() > 1 {
                    fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
                }
                errors.push(format!("写单线圈（0x05）PDU 长度应为 5 字节，当前为 {} 字节", pdu.len()));
                return "格式异常".to_owned();
            }
            let addr = u16::from_be_bytes([pdu[1], pdu[2]]);
            let val = u16::from_be_bytes([pdu[3], pdu[4]]);
            fields.push(ModbusFieldItem::new("线圈地址", hex::encode(&pdu[1..3]), format!("0x{addr:04X} ({addr})")));
            match val {
                0xFF00 => fields.push(ModbusFieldItem::new("线圈值", "FF 00", "0xFF00 (ON / 闭合)")),
                0x0000 => fields.push(ModbusFieldItem::new("线圈值", "00 00", "0x0000 (OFF / 断开)")),
                _ => {
                    fields.push(ModbusFieldItem::new("线圈值", hex::encode(&pdu[3..5]), format!("0x{val:04X}（非法，仅允许 0xFF00 或 0x0000）")));
                    errors.push(format!("写单线圈值 0x{val:04X} 非法（仅允许 0xFF00 或 0x0000）"));
                }
            }
            "请求 / 响应 (回显帧)".to_owned()
        }
        0x06 => {
            if pdu.len() != 5 {
                if pdu.len() > 1 {
                    fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
                }
                errors.push(format!("写单寄存器（0x06）PDU 长度应为 5 字节，当前为 {} 字节", pdu.len()));
                return "格式异常".to_owned();
            }
            let addr = u16::from_be_bytes([pdu[1], pdu[2]]);
            let val = u16::from_be_bytes([pdu[3], pdu[4]]);
            fields.push(ModbusFieldItem::new("寄存器地址", hex::encode(&pdu[1..3]), format!("0x{addr:04X} ({addr})")));
            fields.push(ModbusFieldItem::new("寄存器值", hex::encode(&pdu[3..5]), format!("0x{val:04X} (无符号 {val} / 有符号 {})", val as i16)));
            "请求 / 响应 (回显帧)".to_owned()
        }
        0x0F => {
            if pdu.len() == 5 {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                fields.push(ModbusFieldItem::new("写入数量", hex::encode(&pdu[3..5]), format!("{qty} 个线圈")));
                if !(1..=1968).contains(&qty) {
                    errors.push(format!("写入线圈数量 {qty} 超出范围（1~1968）"));
                }
                return "响应 (Response)".to_owned();
            }
            if pdu.len() >= 7 {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                let bc = pdu[5];
                let expected_bytes = usize::from(qty).div_ceil(8);
                fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                fields.push(ModbusFieldItem::new("线圈数量", hex::encode(&pdu[3..5]), format!("{qty} 个线圈")));
                fields.push(ModbusFieldItem::new("字节数", format!("{bc:02X}"), format!("{bc} 字节")));
                let shown_bits = usize::from(qty).min((pdu.len() - 6) * 8);
                fields.push(ModbusFieldItem::new("线圈数据", hex::encode(&pdu[6..]), format_coil_bits_summary(&pdu[6..], shown_bits)));
                if !(1..=1968).contains(&qty) {
                    errors.push(format!("写入线圈数量 {qty} 超出范围（1~1968）"));
                }
                if usize::from(bc) != expected_bytes || pdu.len() != 6 + usize::from(bc) {
                    errors.push(format!(
                        "写多线圈字节数不匹配：声明 {bc} 字节，理论需 {expected_bytes} 字节，实际载荷 {} 字节",
                        pdu.len() - 6
                    ));
                }
                return "请求 (Request)".to_owned();
            }
            if pdu.len() > 1 {
                fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
            }
            errors.push(format!("写多线圈（0x0F）PDU 长度（{} 字节）不合法", pdu.len()));
            "格式异常".to_owned()
        }
        0x10 => {
            if pdu.len() == 5 {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                fields.push(ModbusFieldItem::new("写入数量", hex::encode(&pdu[3..5]), format!("{qty} 个寄存器")));
                if !(1..=123).contains(&qty) {
                    errors.push(format!("写入寄存器数量 {qty} 超出范围（1~123）"));
                }
                return "响应 (Response)".to_owned();
            }
            if pdu.len() >= 8 {
                let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
                let bc = pdu[5];
                let expected_bytes = usize::from(qty) * 2;
                fields.push(ModbusFieldItem::new("起始地址", hex::encode(&pdu[1..3]), format!("0x{start:04X} ({start})")));
                fields.push(ModbusFieldItem::new("寄存器数量", hex::encode(&pdu[3..5]), format!("{qty} 个寄存器")));
                fields.push(ModbusFieldItem::new("字节数", format!("{bc:02X}"), format!("{bc} 字节")));
                let avail_regs = (pdu.len() - 6) / 2;
                for i in 0..avail_regs {
                    let slice = &pdu[6 + i * 2..8 + i * 2];
                    let val = u16::from_be_bytes([slice[0], slice[1]]);
                    let addr = start.wrapping_add(i as u16);
                    fields.push(ModbusFieldItem::new(
                        format!("寄存器[{i}] (地址 0x{addr:04X})"),
                        hex::encode(slice),
                        format!("0x{val:04X} (无符号 {val} / 有符号 {})", val as i16),
                    ));
                }
                if !(1..=123).contains(&qty) {
                    errors.push(format!("写入寄存器数量 {qty} 超出范围（1~123）"));
                }
                if usize::from(bc) != expected_bytes || pdu.len() != 6 + usize::from(bc) {
                    errors.push(format!(
                        "写多寄存器字节数不匹配：声明 {bc} 字节，理论需 {expected_bytes} 字节，实际载荷 {} 字节",
                        pdu.len() - 6
                    ));
                }
                return "请求 (Request)".to_owned();
            }
            if pdu.len() > 1 {
                fields.push(ModbusFieldItem::new("原始载荷", hex::encode(&pdu[1..]), format!("{} 字节", pdu.len() - 1)));
            }
            errors.push(format!("写多寄存器（0x10）PDU 长度（{} 字节）不合法", pdu.len()));
            "格式异常".to_owned()
        }
        _ => {
            if pdu.len() > 1 {
                fields.push(ModbusFieldItem::new("数据载荷", hex::encode(&pdu[1..]), format!("{} 字节原始数据", pdu.len() - 1)));
            }
            "通用 / 扩展帧".to_owned()
        }
    }
}

fn format_coil_bits_summary(data: &[u8], bit_count: usize) -> String {
    if bit_count == 0 || data.is_empty() {
        return "无位数据".to_owned();
    }
    let shown = bit_count.min(32);
    let mut sb = String::from("LSB→MSB: ");
    for i in 0..shown {
        if i > 0 && i % 8 == 0 {
            sb.push(' ');
        }
        let bit = (data[i / 8] >> (i % 8)) & 1;
        sb.push(if bit == 1 { '1' } else { '0' });
    }
    if bit_count > shown {
        sb.push_str(&format!(" ...（共 {bit_count} 位）"));
    }
    sb
}

fn build_error(msg: &str) -> ModbusBuildResult {
    ModbusBuildResult {
        is_success: false,
        frame: Vec::new(),
        frame_hex: String::new(),
        crc_hex: None,
        mbap_header_hex: None,
        fields: Vec::new(),
        error_message: Some(msg.to_owned()),
    }
}
