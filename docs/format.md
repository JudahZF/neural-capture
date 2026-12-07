# Capture file format

This page covers the **decrypted** capture: the `.capture.pb` files that `qc-backup` writes. On the device, captures are `Captures/<folder>/<sha256>.cns`, encrypted with AES-128-CTR. `qc-backup` handles decryption, and this repo does not.

Status key: **verified** = checked against 431 real captures (QC backup of 2026-10-16: 428 downloads plus own captures). **Guess** = not yet proven.

## Message

The file is one protobuf message. All captures seen so far have the same shape.

| Tag | Wire type | Value in all 431 files | Meaning | Status |
| --- | --- | --- | --- | --- |
| 1 | float | `48000.0` | Sample rate (Hz) | Verified value; meaning is a strong guess |
| 2 | varint | `512` | Length of field 4 | Verified |
| 3 | varint | `2048` | Length of field 5 | Verified |
| 4 | packed float ×512 | varies | Input filter (FIR taps) | Guess |
| 5 | packed float ×2048 | varies | Output filter (FIR taps) | Guess |
| 6 | float | 0.88 … 477 (median 7.8) | Input gain | Guess |
| 7 | float | 0.10 … 0.92 (median 0.24) | Output gain | Guess |
| 8 | varint | `3` | Layer count `L` | Verified |
| 9 | packed varint ×(L+1) | `[1, 2, 2, 1]` | Layer widths | Verified |
| 10 | message ×L | see below | Dense layers | Verified shape |
| 11 | float | absent, or `20.0` in 3 files | Unknown | Unknown |
| 12 | float | `2.0` | Unknown (maybe a format or model version) | Unknown |

Layer message (tag 10):

| Tag | Wire type | Length | Meaning |
| --- | --- | --- | --- |
| 1 | packed float | `widths[i] * widths[i+1]` | Weights |
| 2 | packed float | `widths[i+1]` | Biases |

## Evidence for the filter guesses

- In both arrays, about 99% of the energy is in the first eighth of the taps (median over all files).
- The peak tap index is 0–32 for field 4 and 0–5 for field 5.

This looks like minimum-phase FIR impulse responses. A Wiener–Hammerstein model (linear filter → static nonlinearity → linear filter) is the common shape for captures of this size.

## Metadata

`qc-backup` writes the decrypted metadata to a `.json` file next to each capture. Useful keys: `name`, `authorName`, `deviceType` (`amp`, `pedal`, …), `gainType`, `instrumentType`, `hash` (SHA-256 of the encrypted `.cns`), `parametersBlockLength` (`.cns` size in bytes).

## Other sources

- `QC/research/archive/2025-capture-decryption/docs/PROTOBUF_STRUCTURES.md` describes a flat "V2" layout with the same parts (`A[512]`, `B[2048]`, `L`, `dims`, layers). Its field names are guesses from strings in the binary, and parts of it are wrong. Where it disagrees with this page, trust this page.
- The next step for the guesses is ZenUI and the SHARC DSP code. See `docs/model.md`.
