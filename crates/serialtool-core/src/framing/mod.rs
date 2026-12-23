//! Protocol framing engine, template tester, timeout assembler, terminal break tracker,
//! UART 8N1 waveform decoder, field plot evaluator, CSV chart exporter, and auto-reply matcher.

pub mod auto_reply;
pub mod chart_export;
pub mod field_plot;
pub mod parser;
pub mod template;
pub mod terminal_break;
pub mod tester;
pub mod timeout_assembler;
pub mod uart_wave;

pub use auto_reply::{AutoReplyMatcher, AutoReplyRule};
pub use chart_export::{ChartExport, FieldSeriesSnapshot};
pub use field_plot::{FieldPlotConfig, FieldPlotEvaluator};
pub use parser::{FrameParser, MultiFrameParser, ParsedFrame};
pub use template::{FrameField, FrameTemplate, PayloadSubField, TemplateValidationError};
pub use terminal_break::{TerminalBreakDecision, TerminalFrameBreakTracker};
pub use tester::{DecodedSubField, FrameTestResult, FrameTestSegment, FrameTester};
pub use timeout_assembler::{FramingChunk, RxPacket, RxTimeoutAssembler};
pub use uart_wave::{DecodedByte, UartByteAnnotation, UartWaveDecoder, WaveEdge, WaveEdgePoint};
