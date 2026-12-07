//! Parse and run Quad Cortex neural captures.
//!
//! - [`Capture`] reads a decrypted `.capture.pb` file and checks its shape.
//! - [`Processor`] runs a capture on audio, one sample at a time, without allocation.
//!
//! The file format is verified. How the device combines the parts is a hypothesis;
//! see `docs/model.md`. [`ChainConfig`] holds the choices that are not yet known, so
//! they can be tested against real recordings.

mod dsp;
mod format;

pub use dsp::{Activation, ChainConfig, Processor, WeightOrder};
pub use format::{Capture, FormatError, Layer, RawCapture, RawLayer};
