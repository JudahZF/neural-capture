# Signal model

`Processor` (`crates/neural-capture/src/dsp.rs`) runs the stock V1 capture path that was recovered from the DSP code in [`tetrad-capture`](https://github.com/JudahZF/tetrad/tree/49d2c11b7dca62c97c093b253008c8233a5a58f7/crates/tetrad-capture/src) (below: "tetrad"). It leaves out the user controls and works in host `f32`, so it is close to the device but not bit-exact.

## Chain

```text
48 kHz  x → high-pass → pre FIR (unit energy) → ×2 interpolate
96 kHz    → × α → ADAA network → × β − baseline
48 kHz    → ×2 decimate → post FIR → high-pass → y
```

Stage order is from tetrad `pipeline.rs` (`process_block_inner`, path doc comment).

| Stage | What it does | Source |
| --- | --- | --- |
| High-pass | Biquad, transposed direct form II. `g = tan(π f / 48000)`, `d = 1 / (g² + 1 + g·bw)`, `b = [d, −2d, d]`, `a1 = 2d(g² − 1)`, `a2 = d(g² + 1 − g·bw)`. Off below 1 Hz. The same filter runs at the input and the output. | tetrad `filters.rs`, `filters/processing.rs` |
| Pre FIR | 512 taps, `taps[0]` on the newest sample, scaled by `1 / (√Σt² + 1e-6)` | tetrad `filters.rs` `normalize_v1_prefilter_reference` |
| Resampling | ×2 up before the network and ×2 down after it, both with one symmetric 32-tap filter (16 stored coefficients) | tetrad `resampling.rs` |
| Network | `α·x` into dense layers. Each neuron sums `w₀x₀ + b`, then the other products. Every neuron, including the output, applies ADAA of `clip(x) = c(1 − |c|/4)`, `c = clamp(x, ±2)`. If the step is ≤ 1e-4, ADAA uses `clip` of the midpoint. | tetrad `reference.rs`, `network.rs` |
| Network state | Each neuron's ADAA history starts at its zero-input pre-activation. The zero-input pass uses plain `clip`. | tetrad `network.rs` `NeuralCore::new` |
| Output | `β · y − β · clip(zero-input output pre-activation)`, so silence maps to zero | tetrad `network.rs` `process_inner` |
| Post FIR | 2048 taps, used as stored | tetrad `filters.rs` |

## Where this crate differs from the device

| Difference | Why | Effect |
| --- | --- | --- |
| Resampling filter | The stock 32-tap table is not recovered. This crate uses its own: a Blackman-windowed sinc at 24 kHz (on the 96 kHz rate), unity DC gain. | Small changes near 24 kHz and in delay; see the delay below. |
| Arithmetic | Host `f32` with Rust division. Stock uses SHARC arithmetic, and `RECIPS` plus Newton steps for the ADAA quotient (tetrad notes). | Not bit-exact |
| User controls | The stock path also has an input gain, three tone filters and an output gain. They are not in this crate. | Matches the device with those controls at their neutral settings only, which is not verified |
| Sample rate | Only 48 kHz. The stock high-pass and resampler are fixed at 48 kHz. | Resample the input first |

## Check against a real capture session

The QC keeps the recordings from its last capture session. The stock stimuli are `input.bin` (training, 1 007 616 samples) and `refine.bin` (refiner, 1 276 929 samples) in `/opt/neuraldsp/sharc_binaries`. The recordings are the amp's response to them. The backup in the QC workspace has one session, recorded on 2024-07-17 at 17:59 UTC, and the capture `Tubes` by `JudahMusic`, dated 18:20 UTC that day. The capture was most likely trained on this session, but nothing in the files links them directly.

Method: render each stimulus through `Tubes` with `nc render`, then run `nc compare <recording> <render>`. ESR is `Σ(ref − est)² / Σref²`. Results (2026-12-07):

| Stimulus | Lag | Correlation | ESR as is | Best gain | ESR at best gain |
| --- | --- | --- | --- | --- | --- |
| `input.bin` through `Tubes` | −7 | −0.910 | 3.84 | −0.885 | **0.197** |
| `refine.bin` through `Tubes` | −7 | −0.863 | 3.70 | −0.871 | **0.252** |
| `input.bin` itself (baseline) | +248 | +0.360 | 3.15 | +0.186 | 0.882 |

What this shows:

- **Level:** the RMS levels match (training: render 0.0228, recording 0.0225; refiner: 0.0584 and 0.0588). This supports the gains, the pre-FIR normalization and the baseline.
- **Shape:** after a sign flip, the render explains about 80% of the recording's energy. A copy of the stimulus explains about 12%.
- **Post-FIR direction:** with the post taps reversed, ESR rises from 0.197 to 0.531.
- **Polarity is inverted.** The render correlates at −0.91, and the best positive peak is only +0.47 at lag +149. The recovered stock math has no sign flip, so the cause is outside it: the recording path, the trainer, or the device output. This crate does not add a flip. **Open question.**
- **Delay:** the render is 7 samples late. Without resampling it is 7 samples early. This crate's resampler pair adds 15.5 samples. If the trainer aligned the recording with the stock path, the stock pair adds about 7. **Open question.**
- **Weak evidence for the network details.** With `tanh`, ESR is 0.203. Without ADAA it is 0.197 (0.1974 vs 0.1967). Without pre-FIR normalization it does not change, because the taps of `Tubes` already have unit energy. This test cannot tell these apart. The recovered DSP code is the source for them, not this test.

These variant runs used a scratch copy of the crate, not shipped code.

## Next steps

1. Record a known signal through a capture on the QC itself, with no other blocks. Compare that with `nc render` to settle polarity, delay and the resampler.
2. Recover the stock 32-tap resampling table.
3. Speed: a 21 s file renders in 1.04 s on one core of a Ryzen 5 9600X (about 20× real time), with direct-form FIRs. If more speed is needed, use FFT convolution for the 2048-tap post FIR first.
