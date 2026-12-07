# neural-capture

Docs and a Rust library to parse and run Quad Cortex neural captures on a computer.

> Status: the file format is verified against 431 real captures. The signal chain is a hypothesis that is not yet matched against device output. See [`docs/model.md`](docs/model.md).

## Layout

| Path | What it is |
| --- | --- |
| `docs/format.md` | The decrypted `.capture.pb` format, field by field, with status |
| `docs/model.md` | The signal model, open questions, and how to confirm them |
| `crates/neural-capture` | Library: `Capture` (parse and check) and `Processor` (real-time, no allocation) |
| `crates/nc-cli` | `nc` tool: `inspect` and `render` |

## Get captures

This repo reads **decrypted** captures. Use [`qc-backup`](../qc-backup) to pull and decrypt them from your own QC. Capture files are user data or third-party data, so this repo does not include them and `.gitignore` blocks them.

## Use

```sh
cargo run --release --bin nc -- inspect path/to/*.capture.pb
cargo run --release --bin nc -- render capture.capture.pb di.wav out.wav   # mono, 48 kHz
```

```rust
use neural_capture::{Capture, ChainConfig, Processor};

let capture = Capture::decode(&std::fs::read("amp.capture.pb")?)?;
let mut processor = Processor::new(&capture, ChainConfig::default());
processor.process(&mut block); // &mut [f32], safe for an audio thread
```

## License

MIT or Apache-2.0, at your option.
