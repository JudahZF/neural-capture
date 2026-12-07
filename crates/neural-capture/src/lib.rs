//! Parse and run Quad Cortex neural captures.
//!
//! - [`Capture`] reads a decrypted `captureProto.Capture` message and checks it.
//! - [`Processor`] runs a capture on 48 kHz audio, one sample at a time, without
//!   allocation.
//!
//! The format comes from the stock firmware and the signal chain from DSP math
//! recovered from it. The 2× resampling filter is this crate's own design. Output is
//! not bit-exact, and its accuracy against the device is not measured; see `docs/`.

mod dsp;
mod format;

pub use dsp::{Processor, ProcessorError, SAMPLE_RATE};
pub use format::{Capture, FormatError, Layer, RawCapture, RawLayer};
