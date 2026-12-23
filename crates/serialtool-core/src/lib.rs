//! Pure, platform-independent core engine for Serial Tool v1.9.0.
//!
//! Strictly zero OS / GUI / async-runtime dependencies.

pub mod checksum;
pub mod config;
pub mod diagnostics;
pub mod framing;
pub mod hex;
pub mod line_ending;
pub mod rx_filter;
pub mod rx_search;
pub mod text_decode;
pub mod toolkit;
pub mod updating;

pub use config::{
    MirrorManifest, MirrorPackage, PeValidationResult, UiSettingsFile, UpdateSourceMode,
    sha256_hex_bytes, validate_pe64_header,
};
pub use framing::{
    AutoReplyRule, FramingChunk, RxTimeoutAssembler, UartByteAnnotation, UartWaveDecoder,
    WaveEdgePoint,
};
pub use line_ending::{HexParseError, TxLineEnding, build_tx_payload, format_hex, parse_hex};
