//! Embedded development toolkit (9 pure-logic modules ported 1:1 from `SerialTool.Core/Toolkit/`).

pub mod ascii_table;
pub mod bit_register;
pub mod checksum_calc;
pub mod encoding;
pub mod float_endian;
pub mod hardware_net;
pub mod modbus;
pub mod timestamp_rtc;
pub mod uart_timing;

pub use ascii_table::{AsciiEntry, AsciiFilterMode, AsciiTableData};
pub use bit_register::{BitFieldResult, BitRegisterModel, BitWidth};
pub use checksum_calc::{ChecksumCalculator, ChecksumPreset, ChecksumRowResult, CustomCrcParams};
pub use encoding::{EncodingConverter, HexOutputFormat, TextEncodingKind};
pub use float_endian::{
    ByteOrder2, ByteOrder4, ByteOrder8, Double64OrderResult, Float32OrderResult,
    FloatEndianConverter, Ieee754Breakdown, Int16OrderResult,
};
pub use hardware_net::{
    AdcCalculationResult, HardwareNetworkConverter, Ipv4AnalysisResult, MacAddressResult,
    Rgb565Result,
};
pub use modbus::{
    ModbusBuildRequest, ModbusBuildResult, ModbusDecodeResult, ModbusFieldItem, ModbusFunctionCode,
    ModbusHelper, ModbusTransport,
};
pub use timestamp_rtc::{
    DateTimeOffsetUtc, RtcBcdBreakdown, RtcBcdLayout, TimestampHexKind, TimestampRtcConverter,
    TimestampSnapshot,
};
pub use uart_timing::{
    McuBaudResult, UartFrameSpec, UartParityMode, UartTimingCalculator, UartTimingResult,
};
