//! Pure, platform-independent core engine for Serial Tool v1.9.0.
//!
//! Strictly zero OS / GUI / async-runtime dependencies.

pub mod config;
pub mod framing;
pub mod line_ending;

pub use config::{
    MirrorManifest, MirrorPackage, PeValidationResult, UiSettingsFile, UpdateSourceMode,
    sha256_hex_bytes, validate_pe64_header,
};
pub use framing::{
    AutoReplyRule, FramingChunk, RxTimeoutAssembler, UartByteAnnotation, UartWaveDecoder,
    WaveEdgePoint,
};
pub use line_ending::{HexParseError, TxLineEnding, build_tx_payload, format_hex, parse_hex};
