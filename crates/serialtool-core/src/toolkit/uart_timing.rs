//! UART byte/frame timing, throughput, Modbus RTU T1.5/T3.5 timeouts, and MCU baud error / STM32 BRR calculator.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/UartTimingCalculator.cs`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UartParityMode {
    None = 0,
    Odd = 1,
    Even = 2,
    Mark = 3,
    Space = 4,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UartFrameSpec {
    pub baud_rate: f64,
    pub data_bits: i32,
    pub parity: UartParityMode,
    pub stop_bits: f64,
    pub frame_bytes: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UartTimingResult {
    pub bits_per_byte: f64,
    pub bit_duration_us: f64,
    pub byte_duration_us: f64,
    pub frame_duration_ms: f64,
    pub max_bytes_per_second: f64,
    pub max_effective_payload_bps: f64,
    pub theoretical_t15_us: f64,
    pub theoretical_t35_us: f64,
    pub recommended_modbus_t15_us: f64,
    pub recommended_modbus_t35_us: f64,
    pub uses_fixed_high_baud_modbus_timing: bool,
    pub suggested_rx_timeout_ms: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McuBaudResult {
    pub ideal_divider: f64,
    pub integer_divider: i32,
    pub actual_baud_rate: f64,
    pub error_percent: f64,
    pub is_safe: bool,
    pub rating_zh: &'static str,
    pub brr_mantissa: i32,
    pub brr_fraction: i32,
}

impl McuBaudResult {
    #[must_use]
    pub fn brr_register_value(&self) -> u32 {
        ((self.brr_mantissa as u32) << 4) | ((self.brr_fraction as u32) & 0x0F)
    }

    #[must_use]
    pub fn brr_register_hex(&self) -> String {
        format!("0x{:04X}", self.brr_register_value())
    }
}

pub struct UartTimingCalculator;

impl UartTimingCalculator {
    pub const FIXED_HIGH_BAUD_MODBUS_T15_US: f64 = 750.0;
    pub const FIXED_HIGH_BAUD_MODBUS_T35_US: f64 = 1750.0;
    pub const SAFE_BAUD_ERROR_PERCENT_LIMIT: f64 = 2.0;

    pub fn try_calculate_timing(spec: &UartFrameSpec) -> Result<UartTimingResult, String> {
        if !spec.baud_rate.is_finite() || spec.baud_rate <= 0.0 || spec.baud_rate > 100_000_000.0 {
            return Err("波特率须大于 0 且不超过 100 Mbps".to_owned());
        }
        if !(5..=8).contains(&spec.data_bits) {
            return Err(format!("数据位 {} 非法（仅支持 5、6、7 或 8 位）", spec.data_bits));
        }
        if !is_valid_stop_bits(spec.stop_bits) {
            return Err(format!("停止位 {} 非法（仅支持 1、1.5 或 2 位）", spec.stop_bits));
        }
        if !(1..=10_000_000).contains(&spec.frame_bytes) {
            return Err(format!(
                "帧长度 {} 字节超出范围（允许 1 ~ 10,000,000）",
                spec.frame_bytes
            ));
        }

        let parity_bits = if spec.parity == UartParityMode::None { 0.0 } else { 1.0 };
        let bits_per_byte = 1.0 + f64::from(spec.data_bits) + parity_bits + spec.stop_bits;
        let bit_us = 1_000_000.0 / spec.baud_rate;
        let byte_us = bits_per_byte * bit_us;
        let frame_ms = byte_us * f64::from(spec.frame_bytes) / 1000.0;
        let max_bytes_per_sec = spec.baud_rate / bits_per_byte;
        let max_payload_bps = max_bytes_per_sec * f64::from(spec.data_bits);

        let theoretical_t15_us = 1.5 * byte_us;
        let theoretical_t35_us = 3.5 * byte_us;
        let uses_fixed = spec.baud_rate > 19_200.0;
        let recommended_t15_us = if uses_fixed {
            Self::FIXED_HIGH_BAUD_MODBUS_T15_US
        } else {
            theoretical_t15_us
        };
        let recommended_t35_us = if uses_fixed {
            Self::FIXED_HIGH_BAUD_MODBUS_T35_US
        } else {
            theoretical_t35_us
        };
        let suggested_rx_timeout_ms = 5.max((recommended_t35_us / 1000.0 * 1.25).ceil() as i32);

        Ok(UartTimingResult {
            bits_per_byte,
            bit_duration_us: bit_us,
            byte_duration_us: byte_us,
            frame_duration_ms: frame_ms,
            max_bytes_per_second: max_bytes_per_sec,
            max_effective_payload_bps: max_payload_bps,
            theoretical_t15_us,
            theoretical_t35_us,
            recommended_modbus_t15_us: recommended_t15_us,
            recommended_modbus_t35_us: recommended_t35_us,
            uses_fixed_high_baud_modbus_timing: uses_fixed,
            suggested_rx_timeout_ms,
        })
    }

    pub fn try_evaluate_mcu_baud(
        peripheral_clock_hz: f64,
        target_baud_rate: f64,
        oversampling: i32,
    ) -> Result<McuBaudResult, String> {
        if !peripheral_clock_hz.is_finite() || peripheral_clock_hz <= 0.0 {
            return Err("外设时钟频率须大于 0 Hz".to_owned());
        }
        if !target_baud_rate.is_finite() || target_baud_rate <= 0.0 {
            return Err("目标波特率须大于 0 bps".to_owned());
        }
        if !matches!(oversampling, 16 | 8) {
            return Err(format!("过采样倍率 {oversampling} 非法（仅支持 16x 或 8x）"));
        }

        let ideal_divider = peripheral_clock_hz / (f64::from(oversampling) * target_baud_rate);
        if !ideal_divider.is_finite() || ideal_divider > f64::from(i32::MAX) / 16.0 {
            return Err("分频系数超出计算范围，请检查外设时钟与目标波特率单位".to_owned());
        }

        let int_div = 1.max(ideal_divider.round() as i32);
        let actual_baud = peripheral_clock_hz / (f64::from(oversampling) * f64::from(int_div));
        let error_percent = (actual_baud - target_baud_rate) / target_baud_rate * 100.0;
        let abs_err = error_percent.abs();
        let is_safe = abs_err <= Self::SAFE_BAUD_ERROR_PERCENT_LIMIT;

        let rating_zh = if abs_err <= 0.5 {
            "极佳 (≤0.5%，高精度匹配)"
        } else if abs_err <= 1.5 {
            "良好 (≤1.5%，通信稳定)"
        } else if abs_err <= 2.0 {
            "安全临界 (≤2.0%，可用)"
        } else if abs_err <= 3.5 {
            "误差偏大 (>2.0%，存在误码风险)"
        } else {
            "误差超标 (>3.5%，通信不可靠)"
        };

        let total_sub_ticks =
            oversampling.max((ideal_divider * f64::from(oversampling)).round() as i32);
        let brr_mantissa = total_sub_ticks / oversampling;
        let brr_fraction = total_sub_ticks % oversampling;

        Ok(McuBaudResult {
            ideal_divider,
            integer_divider: int_div,
            actual_baud_rate: actual_baud,
            error_percent,
            is_safe,
            rating_zh,
            brr_mantissa,
            brr_fraction,
        })
    }
}

fn is_valid_stop_bits(s: f64) -> bool {
    (s - 1.0).abs() < 1e-9 || (s - 1.5).abs() < 1e-9 || (s - 2.0).abs() < 1e-9
}
