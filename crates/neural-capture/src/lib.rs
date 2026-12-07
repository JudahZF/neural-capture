//! Parse and run Quad Cortex neural captures.
//!
//! - [`Capture`] reads a decrypted `captureProto.Capture` message and checks it.
//! - [`Processor`] runs a capture on 48 kHz audio, one sample at a time, without
//!   allocation.
//!
//! The format and the signal chain come from the stock firmware; see `docs/`. The
//! 2× resampling filter is this crate's own design, so output is close to the
//! device but not bit-exact.

mod dsp;
mod format;

pub use dsp::{Processor, ProcessorError, SAMPLE_RATE};
pub use format::{Capture, FormatError, Layer, RawCapture, RawLayer};
