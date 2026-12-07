# Signal model

## Current hypothesis

```text
x → × input_gain (6) → input FIR (4) → MLP 1-2-2-1 (10) → output FIR (5) → × output_gain (7) → y
```

The numbers are protobuf tags from `docs/format.md`. `Processor` in `crates/neural-capture/src/dsp.rs` implements this chain.

## Open questions

`ChainConfig` holds each choice that is not yet known, so you can test each option with `nc render`.

| Question | Options in code | Default |
| --- | --- | --- |
| Hidden-layer activation | `tanh`, `relu`, `sigmoid` | `tanh` |
| Weight order in each layer | `output-major`, `input-major` | `output-major` |
| Where the gains go | fixed: input gain before the input FIR | — |
| Meaning of fields 11 and 12 | not used | — |
| Fixed scale or DC terms on the device | none | — |

## How to confirm

1. **Ground truth from the device.** Play a known signal through a capture block on the QC and record the result. The best source is the USB audio interface with a capture as the only block. Use a sine sweep and a few levels of noise.
2. **Compare.** Render the same input with `nc render` for each `ChainConfig` and measure the error against the device output. The right model gives an error near the device's noise floor.
3. **Read the code.** Search the SHARC code that the capture block runs (`QC/research/device/`) for the evaluation loop. Look for a 2048-tap convolution and a small `tanh` or lookup table. This settles the activation and the weight order.

Until step 1 or 3 is done, treat rendered audio as "plausible", not "matches the QC".

## Smoke test (2026-12-07)

- All 431 captures decode and pass the size checks.
- `nc render` on a 21 s capture-session DI file through `JTM 45 100X J 4`: no NaN, peak 0.26 → 0.34, RMS 0.022 → 0.064. Output is bounded and louder, so the chain is not broken. The test does not prove that the output is correct.
- Speed: 21 s of audio in 0.97 s on one core (about 21× real time) with a direct-form FIR. That is fast enough for real time. An FFT convolution for the 2048-tap filter is the first optimization if it is needed.
