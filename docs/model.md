# Signal model

`Processor` (`crates/neural-capture/src/dsp.rs`) runs the stock V1 capture path that was recovered from the DSP code in [`tetrad-capture`](https://github.com/JudahZF/tetrad/tree/49d2c11b7dca62c97c093b253008c8233a5a58f7/crates/tetrad-capture/src) (below: "tetrad"). It leaves out the user controls, uses its own resampling filter, and works in host `f32`. It is not bit-exact. How close it is to the device has not been measured. See [the session check](#check-against-a-capture-session).

## Chain

```text
48 kHz  x → high-pass → normalized pre FIR → ×2 interpolate
96 kHz    → × α → ADAA network → × β − baseline
48 kHz    → ×2 decimate → post FIR → high-pass → y
```

Stage order is from tetrad `pipeline.rs` (`process_block_inner`, and the doc comment on `V1PartialSignalPathReference`).

| Stage | What it does | Source |
| --- | --- | --- |
| High-pass | Biquad, transposed direct form II. `g = tan(π f / 48000)`, `d = 1 / (g² + (1 + g·bw))`, `b = [d, −2d, d]`, `a1 = 2d(g² − 1)`, `a2 = d(g² + (1 − g·bw))`. Off below 1 Hz. The same filter runs at the input and the output. | tetrad `filters.rs`, `filters/processing.rs`, `pipeline.rs` `new` |
| Pre FIR | 512 taps, `taps[0]` on the newest sample, scaled by `1 / (√Σt² + 1e-6)`. All 431 captures start near unit energy. Summed in `f32` as the crate and tetrad do, Σt² is 0.9999988 to 1.0000010, so the scale is 0.9999986 to 0.9999996: a change of about one part per million. | tetrad `filters.rs` `normalize_v1_prefilter_reference` |
| Resampling | ×2 up before the network and ×2 down after it, both with one symmetric 32-tap filter (16 stored coefficients). Decimation keeps the even 96 kHz sample. | tetrad `resampling.rs` |
| Network | `α·x` into dense layers. Each neuron sums `w₀x₀ + b`, then the other products. Every neuron, including the output, applies ADAA of `clip(x) = c(1 − |c|/4)`, `c = clamp(x, ±2)`. If the step is ≤ 1e-4, ADAA uses `clip` of the midpoint. | tetrad `reference.rs`, `network.rs` |
| Network state | Each neuron's ADAA history starts at its zero-input pre-activation. The zero-input pass uses plain `clip`. | tetrad `network.rs` `NeuralCore::new` |
| Output | `β · y − β · clip(zero-input output pre-activation)`, so silence maps to zero | tetrad `network.rs` `process_inner` |
| Post FIR | 2048 taps, used as stored | tetrad `filters.rs` |

## Where this crate differs from the device, or may differ

| Item | Detail |
| --- | --- |
| Resampling filter | The stock 32-tap table is not recovered. This crate uses its own: a Blackman-windowed sinc with its cutoff at 24 kHz on the 96 kHz rate, unity DC gain. Its measured round trip: 0 dB to 15 kHz, −0.24 dB at 18 kHz, −1.5 dB at 20 kHz, −5.9 dB at 22 kHz. A 20 kHz tone leaves an image at 28 kHz, 21 dB down, at the network input. The stock response is not known. The delay is the same for any symmetric 32-tap filter: 15.5 samples at 48 kHz for the pair. |
| Gains α and β | This crate uses the stored values directly, as tetrad's mathematical reference does. Stock rebuilds both through log/exp controls. tetrad states that bit equality is not proved (`network.rs`, `SerializedMathematicalGainsCore`). |
| Weight order | Output-major, as tetrad `v1.rs` reads it. The private RE notes behind tetrad mark the serialized slot mapping as inferred, not confirmed. For a 1-2-2-1 network this affects only the middle 2×2 layer. |
| Arithmetic | Host `f32` with Rust division. Stock uses SHARC arithmetic, and `RECIPS` with Newton refinement for the ADAA quotient. tetrad marks this as unverified (`reference.rs`, `AdaaClip::process`). |
| User controls | The stock path also has an input gain, three tone filters and an output gain. This crate leaves them out. In tetrad's recovered laws, a normalized value of 0.5 gives unity gain for the gains (`reference.rs` `gain_target`) and the tones (`tones.rs`). Which values the device sends by default is not verified. |
| High-pass range | This crate refuses a high-pass whose `f32` coefficients put a pole outside the unit circle. Rounding causes this only for some settings below about 2.64 Hz (scanned 1 to 200 Hz in 0.0005 Hz steps, bandwidths 0.25 to 8). tetrad accepts them. All captures seen use 0 (off) or 20 Hz. |
| Sample rate | Only 48 kHz. The stock high-pass and resampler are fixed at 48 kHz. |
| Lengths | This crate accepts any filter lengths and any network from 1 to 1 value. In tetrad, the runtime record parser requires 512 and 2048 taps (`v1.rs` `parse_prefix`), and the neural core requires 1-2-2-1 (`v1.rs` `network_parameters`). All captures seen use these. |

## Check against a capture session

The QC keeps the recordings from its last capture session. ZenUI names the stock stimuli `/opt/neuraldsp/sharc_binaries/input.bin` (training, 1 007 616 samples) and `refine.bin` (refiner, 1 276 929 samples). The recordings of the amp's response are `/Captures/input_capture.bin` and `/Captures/refiner_capture.bin` on the user data partition (`/media/p4` on the device, per tetrad `session.rs`).

One QC backup held one such session. The file times in the backup are 2024-07-17 17:58 and 17:59 UTC. It also held one capture made on that unit, `Tubes`, with a metadata date of 18:20 UTC the same day. The capture was most likely trained on this session, but nothing in the files links them directly.

What this checks: the render against the amp's own recording. It does not check against the QC's playback of the capture.

Method: render each stimulus through `Tubes` with `nc render`, then run `nc compare <recording> <render>`. ESR is `Σ(ref − est)² / Σref²`. Results (2026-12-07):

| Input | Lag | Correlation | ESR as is | Best gain | ESR at best gain |
| --- | --- | --- | --- | --- | --- |
| `input.bin` through `Tubes` | −7 | −0.907 | 3.84 | −0.883 | **0.201** |
| `refine.bin` through `Tubes` | −7 | −0.862 | 3.70 | −0.869 | **0.255** |
| `input.bin` itself (baseline) | +248 | +0.359 | 3.15 | +0.186 | 0.882 |

A negative lag means the render is late.

What this shows:

- **Level:** the RMS levels match (training: render 0.0228, recording 0.0225; refiner: 0.0584 and 0.0588). This supports the level of the whole chain, including α and β. The pre-FIR scaling changes this capture by about one part per million, so the test says nothing about it.
- **Shape:** after a sign flip and a gain fit, the render accounts for about 80% of the recording's energy. A copy of the stimulus accounts for about 12%.
- **Post-FIR direction:** with the post taps reversed, ESR at best gain rises from 0.201 to 0.529.
- **Polarity is inverted against this recording.** The render correlates at −0.907, and the best positive peak is +0.469 at lag +148. The recovered parts of the stock math have no sign flip. The stock resampling table and the user controls are not recovered or not modelled, so they are not ruled out. The cause may also be in the recording path or the trainer. This crate does not add a flip. **Open question.**
- **Delay:** the render is about 7 samples late. Without resampling, it is 7 samples early. The resampler pair has a group delay of 15.5 samples, and any symmetric 32-tap filter, including the stock one, has the same group delay. For small signals, each ADAA layer adds about half a sample at its own rate. The table still shapes the response, so it can move the correlation peak: in a scratch run, a 4.8 kHz cutoff in place of 24 kHz moved it from −7 to −8. The cause of the offset is not known. **Open question.**
- **Weak evidence for the network details.** With `tanh` in place of the clip, ESR at best gain is 0.204. Without ADAA it is 0.199, against 0.201 with it. This test cannot tell these apart. The recovered DSP code is the source for them, not this test.

The variant runs used a scratch copy of the crate, not shipped code.

## Next steps

1. Play a known signal through a capture on the QC itself, with no other blocks, and record it. Compare that with `nc render` to settle polarity, delay and the resampler.
2. Recover the stock 32-tap resampling table.
3. Speed: a 21 s file renders in 1.2 to 1.6 s on one core of a Ryzen 5 9600X (about 13× to 17× real time), with direct-form FIRs. The measurements on 2026-12-07 varied with machine load. If more speed is needed, use FFT convolution for the 2048-tap post FIR first.
