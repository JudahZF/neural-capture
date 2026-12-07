# Capture file format

This page covers the **decrypted** V1 capture: one `captureProto.Capture` protobuf message. This repo does not decrypt. On the device, a capture is `Captures/<folder>/<hash>.cns`, encrypted with AES-128-CTR, with an encrypted `<hash>.json` metadata file beside it. `<hash>` is 64 hex digits.

## Sources

| Label | Source |
| --- | --- |
| **Descriptor** | The `FileDescriptorProto` for `Capture.proto`, embedded in the stock ZenUI binary at file offset `0x1209680`. Decode it with `protoc --decode=google.protobuf.FileDescriptorProto google/protobuf/descriptor.proto`. [`capture.proto`](capture.proto) is rebuilt from it. |
| **tetrad** | The recovered stock converter and DSP math in [`tetrad-capture`](https://github.com/JudahZF/tetrad/tree/49d2c11b7dca62c97c093b253008c8233a5a58f7/crates/tetrad-capture/src). `stored.rs` `v1_runtime_data` follows the ZenUI converter at VA `0x6ec290`. |
| **Data** | 431 decrypted captures from one QC backup (2026-10-16): 389 downloaded from Cortex Cloud and 42 in `My Captures` and `My Captures_legacy`. The captures themselves are not in this repo. |

## Message

Names and types are from the descriptor (proto3). Absent singular fields decode as zero. Repeated scalars are packed.

| # | Name | Type | Values in the data | Use (source) |
| --- | --- | --- | --- | --- |
| 1 | `sample_rate` | float | `48000.0` in all | Stock checks for about 48 kHz (tetrad) |
| 2 | `pre_filter_length` | uint32 | `512` in all | Count of field 4; stock requires 512 (tetrad) |
| 3 | `post_filter_length` | uint32 | `2048` in all | Count of field 5; stock requires 2048 (tetrad) |
| 4 | `pre_filter_coefficients` | repeated float | 512 values | FIR before the network, normalized to unit energy (tetrad) |
| 5 | `post_filter_coefficients` | repeated float | 2048 values | FIR after the network, used as stored (tetrad) |
| 6 | `constant_pre_gain` | float | 0.88 … 477, median 7.8 | α: multiplies the network input (tetrad) |
| 7 | `constant_post_gain` | float | 0.10 … 0.92, median 0.24 | β: multiplies the network output (tetrad) |
| 8 | `number_of_layers` | uint32 | `3` in all | Count of field 10 |
| 9 | `layer_sizes` | repeated uint32 | `[1, 2, 2, 1]` in all | Layer widths, `number_of_layers + 1` values |
| 10 | `weights_and_biases` | repeated message | 3 layers | See below |
| 11 | `high_pass_frequency` | float | absent (0) in 428; `20.0` in 3 | High-pass corner in Hz; below 1 Hz the filter is off (tetrad) |
| 12 | `high_pass_bandwidth` | float | `2.0` in all | High-pass bandwidth, `1 / Q` (tetrad) |

The 3 captures with a 20 Hz high-pass are downloaded `VX100` captures.

`layerWeightsAndBiases`:

| # | Name | Count | Order |
| --- | --- | --- | --- |
| 1 | `weights` | `inputs * outputs` | Output-major: `weights[o * inputs + i]` (tetrad, `v1.rs` `network_parameters`) |
| 2 | `biases` | `outputs` | |

## Runtime record

The stock converter turns the message into a flat little-endian record for the DSP: `sample_rate`, the two lengths, the pre then post coefficients, `constant_pre_gain`, `constant_post_gain`, `number_of_layers`, `layer_sizes`, then each layer's weights and biases, then `high_pass_frequency` and `high_pass_bandwidth` (tetrad, `stored.rs`). For a 1-2-2-1 network this is 2585 words, or 10340 bytes.

An older note in the QC workspace (`research/archive/2025-capture-decryption/docs/PROTOBUF_STRUCTURES.md`) describes this record as a "V2 flat payload". Its layout is right, but its names are not: its `scale` is `sample_rate`, its "magic" words `0x200` and `0x800` are the filter lengths 512 and 2048, its `reserved0/1` are the two constant gains, and its `trailer0/1` are the high-pass fields.

## Metadata

The encrypted `.json` beside each `.cns` decrypts to the metadata. Values in the data:

| Key | Values |
| --- | --- |
| `version` | `"1"` in all. Stock treats `"2"` as the NC2 format and anything else as V1 (tetrad, `stored.rs`). |
| `parametersBlockLength` | `"10340"` in all: the runtime record size above. |
| `hash` | Same as the `.cns` file name. It is not the SHA-256 of the encrypted `.cns` or of the decrypted message (checked). How it is made is not known. |
| `deviceType` | `amp_and_cab` 199, `amp_combo` 127, `pedal` 57, `default` 43, `amp_head` 5 |
| `instrumentType` | `guitar` 357, `instrument_not_set` 65, `bass` 7, `vocal` 2 |
| `gainType` | Integers 1–10 |
| `encryption` | `Local` in all |

This repo handles V1 only. No NC2 (`version` `"2"`) captures were in the data.
