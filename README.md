# neural-capture

Docs and a Rust library to parse and run Quad Cortex V1 neural captures on a computer.

> Status: the format comes from the protobuf schema in the stock firmware, checked against 431 real captures. The signal chain follows the DSP math recovered in [tetrad](https://github.com/JudahZF/tetrad), with this crate's own resampling filter. One check exists, against an amp recording from a capture session. There the render matches the level, but its polarity is inverted, and after alignment, a sign flip and a gain fit, its ESR is 0.20. Accuracy against the QC itself is not measured. See [`docs/model.md`](docs/model.md).

## Layout

| Path | What it is |
| --- | --- |
| `docs/format.md` | The decrypted capture format, field by field, with sources |
| `docs/capture.proto` | The `captureProto.Capture` schema from the firmware |
| `docs/model.md` | The signal chain, where it differs from the device, and test results |
| `crates/neural-capture` | Library: `Capture` (parse and check) and `Processor` (48 kHz, no allocation after setup) |
| `crates/nc-cli` | `nc` tool: `inspect`, `render` and `compare` |

## Get captures

This repo reads **decrypted** captures. It does not decrypt them. Use a separate tool to pull and decrypt captures from your own QC. Capture files are user data or third-party data, so this repo does not include them. `.gitignore` blocks `*.capture.pb`, `*.cns`, `*.wav` and `*.bin`, but not the `.json` metadata files.

## Use

```sh
cargo run --release --bin nc -- inspect path/to/*.capture.pb
cargo run --release --bin nc -- render capture.capture.pb di.wav out.wav   # mono, 48 kHz
cargo run --release --bin nc -- compare recording.wav out.wav             # lag, correlation, ESR
```

```rust
use neural_capture::{Capture, Processor};

let capture = Capture::decode(&std::fs::read("amp.capture.pb")?)?;
let mut processor = Processor::new(&capture)?;
processor.process(&mut block); // &mut [f32] at 48 kHz; no allocation
```

## License

MIT or Apache-2.0, at your option. The DSP math is ported from [tetrad](https://github.com/JudahZF/tetrad) (GPL-3.0-or-later) by its author, who releases it here under these licenses.
