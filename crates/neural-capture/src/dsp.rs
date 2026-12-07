//! Run a capture on audio. The chain follows the stock V1 path recovered in
//! `tetrad-capture`; see `docs/model.md` for sources and the parts that differ.
//!
//! ```text
//! 48 kHz: high-pass → normalized pre FIR → ×2 up
//! 96 kHz: × pre_gain → ADAA network → × post_gain − baseline
//! 48 kHz: ×2 down → post FIR → high-pass
//! ```

use std::f32::consts::PI;

use crate::{Capture, FormatError, Layer};

/// The only rate the stock high-pass and resampler support.
pub const SAMPLE_RATE: f32 = 48_000.0;

/// Taps of this crate's own 2× resampling filter. The stock filter also has 32 taps,
/// but its values are not recovered.
const RESAMPLER_TAPS: usize = 32;

/// Stock ADAA threshold (bits `0x38d1b717`).
const ADAA_EPSILON: f32 = 1e-4;

/// Stock pre-filter normalization epsilon (bits `0x358637bd`).
const NORMALIZE_EPSILON: f32 = 1e-6;

/// Stock cubic coefficient of the clip antiderivative (bits `0xbdaaaaab`).
const CLIP_INTEGRAL_CUBIC: f32 = -1.0 / 12.0;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ProcessorError {
    #[error(transparent)]
    Invalid(#[from] FormatError),
    #[error("capture sample rate is {0} Hz; only 48000 Hz is supported")]
    SampleRate(f32),
    #[error("high-pass frequency {frequency} Hz with bandwidth {bandwidth} is out of range")]
    HighPass { frequency: f32, bandwidth: f32 },
    #[error("the pre-filter energy is not finite, so it cannot be normalized")]
    PreFilterEnergy,
    #[error("the network's zero-input values are not finite")]
    NetworkOverflow,
}

/// The stock activation: a soft clip, `x (1 - |x| / 4)` on `[-2, 2]`, ±1 outside.
fn clip(x: f32) -> f32 {
    let c = x.clamp(-2.0, 2.0);
    c * (1.0 - c.abs() / 4.0)
}

/// Antiderivative of [`clip`].
fn clip_integral(x: f32) -> f32 {
    let m = x.abs();
    let b = m.min(2.0);
    m + b * ((CLIP_INTEGRAL_CUBIC * b + 0.5) * b - 1.0)
}

/// First-order antiderivative anti-aliasing of [`clip`]. `previous` is the last raw
/// pre-activation of this neuron.
fn adaa(x: f32, previous: &mut f32) -> f32 {
    let difference = x - *previous;
    let y = if difference.abs() <= ADAA_EPSILON {
        clip((x + *previous) / 2.0)
    } else if difference.is_finite() {
        (clip_integral(x) - clip_integral(*previous)) / difference
    } else {
        // Finite operands near ±f32::MAX can overflow the subtraction; widen.
        let rise = f64::from(clip_integral(x)) - f64::from(clip_integral(*previous));
        (rise / (f64::from(x) - f64::from(*previous))) as f32
    };
    *previous = x;
    y
}

/// Direct-form FIR, `taps[0]` on the newest sample, summed from the last tap down as
/// stock does. A doubled ring buffer keeps the history as one contiguous slice.
struct Fir {
    taps: Box<[f32]>,
    history: Box<[f32]>,
    pos: usize,
}

impl Fir {
    fn new(taps: impl Into<Box<[f32]>>) -> Self {
        let taps = taps.into();
        let history = vec![0.0; 2 * taps.len()].into();
        Self {
            taps,
            history,
            pos: 0,
        }
    }

    fn push(&mut self, x: f32) {
        let n = self.taps.len();
        if n > 0 {
            self.history[self.pos] = x;
            self.history[self.pos + n] = x;
            self.pos = (self.pos + 1) % n;
        }
    }

    fn tick(&mut self, x: f32) -> f32 {
        self.push(x);
        let n = self.taps.len();
        // Oldest to newest; the newest sample is last.
        let window = &self.history[self.pos..self.pos + n];
        self.taps
            .iter()
            .zip(window.iter().rev())
            .rev()
            .map(|(t, h)| t * h)
            .sum()
    }
}

/// Stock biquad high-pass in transposed direct form II. The bandwidth equals `1 / Q`
/// (derived from the coefficient formula; tetrad calls it a multiplier).
struct HighPass {
    b: [f32; 3],
    a: [f32; 2],
    state: [f32; 2],
}

impl HighPass {
    fn new(frequency: f32, bandwidth: f32) -> Result<Self, ProcessorError> {
        if frequency < 1.0 {
            return Ok(Self {
                b: [1.0, 0.0, 0.0],
                a: [0.0; 2],
                state: [0.0; 2],
            });
        }
        if frequency >= SAMPLE_RATE / 2.0 || bandwidth <= 0.0 {
            return Err(ProcessorError::HighPass {
                frequency,
                bandwidth,
            });
        }
        let g = (PI * frequency / SAMPLE_RATE).tan();
        let g2 = g * g;
        let v = g * bandwidth;
        let d = 1.0 / (g2 + (1.0 + v));
        let a = [2.0 * d * (g2 - 1.0), d * (g2 + (1.0 - v))];
        // The f32 coefficients must not put a pole outside the unit circle. Below
        // about 2.64 Hz, rounding can do so. A pole exactly at z = 1 is allowed: the
        // double zero there cancels it. The check runs in f64 so it does not round.
        let [a1, a2] = a.map(f64::from);
        let stable = a2.abs() < 1.0 && -a1 <= 1.0 + a2 && a1 < 1.0 + a2;
        if !d.is_finite() || d == 0.0 || !stable {
            return Err(ProcessorError::HighPass {
                frequency,
                bandwidth,
            });
        }
        Ok(Self {
            b: [d, -2.0 * d, d],
            a,
            state: [0.0; 2],
        })
    }

    fn tick(&mut self, x: f32) -> f32 {
        let [s1, s2] = self.state;
        let y = self.b[0] * x + s1;
        self.state = [
            self.b[1] * x + s2 - self.a[0] * y,
            self.b[2] * x - self.a[1] * y,
        ];
        y
    }
}

/// Windowed-sinc low-pass at a quarter of the 96 kHz rate (24 kHz), Blackman window,
/// unity DC gain. This is this crate's own design, not the stock table.
fn resampler_taps() -> [f32; RESAMPLER_TAPS] {
    let center = (RESAMPLER_TAPS - 1) as f32 / 2.0;
    let mut taps: [f32; RESAMPLER_TAPS] = std::array::from_fn(|n| {
        let t = n as f32 - center;
        let sinc = (0.5 * PI * t).sin() / (PI * t);
        let phase = 2.0 * PI * n as f32 / (RESAMPLER_TAPS - 1) as f32;
        sinc * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos())
    });
    let sum: f32 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps
}

/// A dense network with ADAA on every neuron, evaluated without allocation.
struct Network {
    layers: Box<[Layer]>,
    /// Last raw pre-activation of each neuron, layer by layer.
    previous: Box<[Box<[f32]>]>,
    pre_gain: f32,
    post_gain: f32,
    /// `post_gain * clip(zero-input output pre-activation)`, so silence maps to zero.
    baseline: f32,
    a: Box<[f32]>,
    b: Box<[f32]>,
}

/// Stock summation order: the bias is added after the first product.
fn affine(layer: &Layer, input: &[f32], output: &mut [f32]) {
    for (o, out) in output[..layer.outputs].iter_mut().enumerate() {
        let row = &layer.weights[o * layer.inputs..(o + 1) * layer.inputs];
        let first = row[0] * input[0] + layer.biases[o];
        *out = row[1..]
            .iter()
            .zip(&input[1..])
            .fold(first, |acc, (w, x)| acc + w * x);
    }
}

impl Network {
    fn new(capture: &Capture) -> Result<Self, ProcessorError> {
        let width = capture.layer_sizes().max().unwrap_or(1);
        let (mut a, mut b) = (vec![0.0; width], vec![0.0; width]);
        // Seed each neuron with its zero-input pre-activation. The zero-input pass
        // uses the plain clip, not ADAA.
        let previous: Box<[Box<[f32]>]> = capture
            .layers
            .iter()
            .map(|layer| {
                affine(layer, &a, &mut b);
                let seeds: Box<[f32]> = b[..layer.outputs].into();
                for (next, &raw) in a.iter_mut().zip(&seeds) {
                    *next = clip(raw);
                }
                seeds
            })
            .collect();
        let zero_output = previous.last().map_or(0.0, |seeds| seeds[0]);
        let baseline = capture.post_gain * clip(zero_output);
        if !previous.iter().flatten().all(|s| s.is_finite()) || !baseline.is_finite() {
            return Err(ProcessorError::NetworkOverflow);
        }
        Ok(Self {
            layers: capture.layers.clone().into(),
            previous,
            pre_gain: capture.pre_gain,
            post_gain: capture.post_gain,
            baseline,
            a: a.into(),
            b: b.into(),
        })
    }

    fn tick(&mut self, x: f32) -> f32 {
        let (mut input, mut output) = (&mut self.a, &mut self.b);
        input[0] = self.pre_gain * x;
        for (layer, previous) in self.layers.iter().zip(self.previous.iter_mut()) {
            affine(layer, input, output);
            for (raw, prev) in output.iter_mut().zip(previous.iter_mut()) {
                *raw = adaa(*raw, prev);
            }
            std::mem::swap(&mut input, &mut output);
        }
        self.post_gain * input[0] - self.baseline
    }
}

/// 2× interpolation and decimation with one 32-tap filter `h`, as two polyphase
/// branches up and a full filter down.
struct Resampler {
    up_even: Fir,
    up_odd: Fir,
    down: Fir,
}

impl Resampler {
    fn new() -> Self {
        let taps = resampler_taps();
        // Each branch is doubled to keep unity gain.
        let branch = |phase: usize| -> Vec<f32> {
            taps.iter()
                .skip(phase)
                .step_by(2)
                .map(|t| 2.0 * t)
                .collect()
        };
        Self {
            up_even: Fir::new(branch(0)),
            up_odd: Fir::new(branch(1)),
            down: Fir::new(taps),
        }
    }

    /// The two 96 kHz samples for one 48 kHz input.
    fn up(&mut self, x: f32) -> (f32, f32) {
        (self.up_even.tick(x), self.up_odd.tick(x))
    }

    /// Keep the filtered even sample and only store the odd one, as stock does
    /// (tetrad `decimate_block`).
    fn down(&mut self, even: f32, odd: f32) -> f32 {
        let y = self.down.tick(even);
        self.down.push(odd);
        y
    }
}

/// Runs one capture on a mono 48 kHz signal. Allocates only in [`Processor::new`].
pub struct Processor {
    input_high_pass: HighPass,
    pre_filter: Fir,
    resampler: Resampler,
    network: Network,
    post_filter: Fir,
    output_high_pass: HighPass,
}

impl Processor {
    pub fn new(capture: &Capture) -> Result<Self, ProcessorError> {
        capture.validate()?;
        if capture.sample_rate != SAMPLE_RATE {
            return Err(ProcessorError::SampleRate(capture.sample_rate));
        }
        let high_pass = || HighPass::new(capture.high_pass_frequency, capture.high_pass_bandwidth);
        let energy: f32 = capture.pre_filter.iter().map(|t| t * t).sum();
        let scale = 1.0 / (energy.sqrt() + NORMALIZE_EPSILON);
        if !energy.is_finite() {
            return Err(ProcessorError::PreFilterEnergy);
        }
        Ok(Self {
            input_high_pass: high_pass()?,
            pre_filter: Fir::new(
                capture
                    .pre_filter
                    .iter()
                    .map(|t| t * scale)
                    .collect::<Vec<_>>(),
            ),
            resampler: Resampler::new(),
            network: Network::new(capture)?,
            post_filter: Fir::new(capture.post_filter.clone()),
            output_high_pass: high_pass()?,
        })
    }

    /// Process one sample. The input must be finite: a NaN or infinity stays in the
    /// filter and network state and makes every later output NaN.
    pub fn tick(&mut self, x: f32) -> f32 {
        let x = self.pre_filter.tick(self.input_high_pass.tick(x));
        let (even, odd) = self.resampler.up(x);
        let (even, odd) = (self.network.tick(even), self.network.tick(odd));
        let y = self.resampler.down(even, odd);
        self.output_high_pass.tick(self.post_filter.tick(y))
    }

    /// Process a block in place, without allocation.
    pub fn process(&mut self, block: &mut [f32]) {
        for sample in block {
            *sample = self.tick(*sample);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::tests::sample;

    #[test]
    fn fir_impulse_response_is_its_taps() {
        let mut fir = Fir::new(vec![0.5, -1.0, 0.25, 2.0]);
        let response = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(|x| fir.tick(x));
        assert_eq!(response, [0.5, -1.0, 0.25, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn adaa_is_the_mean_of_clip_over_the_step() {
        let mut previous = 0.0;
        // The integral of x - x^2/4 over [0, 1] is 1/2 - 1/12.
        assert!((adaa(1.0, &mut previous) - 5.0 / 12.0).abs() < 1e-6);
        assert_eq!(previous, 1.0);
        // A step below the threshold uses the clip of the midpoint.
        assert_eq!(adaa(1.0, &mut previous), clip(1.0));
    }

    /// Values from `tetrad-capture`'s `high_pass_threshold_slots_and_bandwidth_multiplier_are_recovered`.
    #[test]
    fn high_pass_matches_recovered_coefficients() {
        for (bandwidth, d, a2) in [
            (1.0, 1.0 / 3.0, 1.0 / 3.0),
            (2.0, 0.25, 0.0),
            (4.0, 1.0 / 6.0, -1.0 / 3.0),
        ] {
            let hp = HighPass::new(12_000.0, bandwidth).unwrap();
            for (actual, expected) in hp.b.iter().chain(&hp.a).zip([d, -2.0 * d, d, 0.0, a2]) {
                assert!((actual - expected).abs() < 2e-7, "{actual} != {expected}");
            }
        }
        assert_eq!(HighPass::new(0.0, 2.0).unwrap().b, [1.0, 0.0, 0.0]);
        for frequency in [1.005, 2.0, 20.0] {
            assert!(HighPass::new(frequency, 2.0).is_ok(), "{frequency}");
        }
        // f32 rounding puts a pole at about 1.00015 here.
        assert!(HighPass::new(1.002, 2.0).is_err());
    }

    #[test]
    fn network_matches_hand_calculation_and_maps_silence_to_zero() {
        let capture = Capture::try_from(sample()).unwrap();
        let mut network = Network::new(&capture).unwrap();
        assert_eq!(network.tick(0.0), 0.0);

        // Hold the input. Each layer settles one tick after the layer before it; then
        // every pre-activation repeats, so ADAA equals the clip.
        let x = 0.3;
        for _ in 0..3 {
            network.tick(x);
        }
        let h1 = [clip(2.0 * x), clip(-2.0 * x + 0.1)];
        let h2 = [clip(h1[0] + 2.0 * h1[1]), clip(3.0 * h1[0] + 4.0 * h1[1])];
        let z1 = [clip(0.0), clip(0.1)];
        let zero =
            clip(0.5 * clip(z1[0] + 2.0 * z1[1]) - 0.5 * clip(3.0 * z1[0] + 4.0 * z1[1]) + 0.2);
        let expected = 0.5 * clip(0.5 * h2[0] - 0.5 * h2[1] + 0.2) - 0.5 * zero;
        assert!((network.tick(x) - expected).abs() < 1e-6);
    }

    /// Guards the decimation phase: with the even sample kept, the round trip of a
    /// symmetric 32-tap filter is symmetric about 15.5 samples, with unity DC gain.
    #[test]
    fn resampler_round_trip_is_centered_on_15_5_samples() {
        let mut resampler = Resampler::new();
        let response: Vec<f32> = (0..48)
            .map(|n| {
                let (even, odd) = resampler.up(if n == 0 { 1.0 } else { 0.0 });
                resampler.down(even, odd)
            })
            .collect();
        let gain: f32 = response.iter().sum();
        let centroid = response
            .iter()
            .enumerate()
            .map(|(k, r)| k as f32 * r)
            .sum::<f32>()
            / gain;
        assert!((gain - 1.0).abs() < 1e-5, "{gain}");
        assert!((centroid - 15.5).abs() < 1e-4, "{centroid}");
        assert!((response[15] - response[16]).abs() < 1e-6);
    }
}
