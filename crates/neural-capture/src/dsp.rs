//! Run a capture on audio. The signal chain is a hypothesis; see `docs/model.md`.
//!
//! ```text
//! x → × input_gain → input FIR → MLP → output FIR → × output_gain → y
//! ```

use crate::{Capture, Layer};

/// The nonlinearity on hidden layers. The output layer is always linear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activation {
    #[default]
    Tanh,
    Relu,
    Sigmoid,
}

impl Activation {
    fn apply(self, x: f32) -> f32 {
        match self {
            Self::Tanh => x.tanh(),
            Self::Relu => x.max(0.0),
            Self::Sigmoid => 1.0 / (1.0 + (-x).exp()),
        }
    }
}

/// How a layer's flat weight list maps to its matrix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeightOrder {
    /// `weights[o * inputs + i]`: one row per output.
    #[default]
    OutputMajor,
    /// `weights[i * outputs + o]`: one row per input.
    InputMajor,
}

/// The parts of the signal chain that are not yet confirmed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChainConfig {
    pub activation: Activation,
    pub weight_order: WeightOrder,
}

/// Direct-form FIR filter over a doubled ring buffer, so the history is always one
/// contiguous slice.
struct Fir {
    taps: Box<[f32]>,
    history: Box<[f32]>,
    pos: usize,
}

impl Fir {
    fn new(taps: &[f32]) -> Self {
        Self {
            taps: taps.into(),
            history: vec![0.0; 2 * taps.len()].into(),
            pos: 0,
        }
    }

    fn tick(&mut self, x: f32) -> f32 {
        let n = self.taps.len();
        if n == 0 {
            return 0.0;
        }
        self.history[self.pos] = x;
        self.history[self.pos + n] = x;
        // Oldest to newest; the newest sample is at the end.
        let window = &self.history[self.pos + 1..=self.pos + n];
        self.pos = (self.pos + 1) % n;
        self.taps
            .iter()
            .zip(window.iter().rev())
            .map(|(t, h)| t * h)
            .sum()
    }
}

/// A small dense network from one input to one output. Two scratch buffers hold
/// the activations, so evaluation does not allocate.
struct Mlp {
    layers: Box<[Layer]>,
    config: ChainConfig,
    a: Box<[f32]>,
    b: Box<[f32]>,
}

impl Mlp {
    fn new(layers: &[Layer], config: ChainConfig) -> Self {
        let width = layers
            .iter()
            .map(|l| l.inputs.max(l.outputs))
            .max()
            .unwrap_or(1);
        Self {
            layers: layers.into(),
            config,
            a: vec![0.0; width].into(),
            b: vec![0.0; width].into(),
        }
    }

    fn eval(&mut self, x: f32) -> f32 {
        let (mut input, mut output) = (&mut self.a, &mut self.b);
        input[0] = x;
        let last = self.layers.len().saturating_sub(1);
        for (index, layer) in self.layers.iter().enumerate() {
            for o in 0..layer.outputs {
                let sum = (0..layer.inputs).fold(layer.biases[o], |acc, i| {
                    let w = match self.config.weight_order {
                        WeightOrder::OutputMajor => layer.weights[o * layer.inputs + i],
                        WeightOrder::InputMajor => layer.weights[i * layer.outputs + o],
                    };
                    acc + w * input[i]
                });
                output[o] = if index == last {
                    sum
                } else {
                    self.config.activation.apply(sum)
                };
            }
            std::mem::swap(&mut input, &mut output);
        }
        input[0]
    }
}

/// Runs one capture on a mono signal at the capture's sample rate.
pub struct Processor {
    input_gain: f32,
    output_gain: f32,
    input_fir: Fir,
    mlp: Mlp,
    output_fir: Fir,
}

impl Processor {
    pub fn new(capture: &Capture, config: ChainConfig) -> Self {
        Self {
            input_gain: capture.input_gain,
            output_gain: capture.output_gain,
            input_fir: Fir::new(&capture.input_filter),
            mlp: Mlp::new(&capture.layers, config),
            output_fir: Fir::new(&capture.output_filter),
        }
    }

    pub fn tick(&mut self, x: f32) -> f32 {
        let filtered = self.input_fir.tick(x * self.input_gain);
        self.output_fir.tick(self.mlp.eval(filtered)) * self.output_gain
    }

    /// Process a block in place. Safe to call from a real-time audio thread.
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
        let taps = [0.5, -1.0, 0.25, 2.0];
        let mut fir = Fir::new(&taps);
        let response: Vec<_> = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(|x| fir.tick(x)).into();
        assert_eq!(response, [0.5, -1.0, 0.25, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn mlp_matches_hand_calculation() {
        let capture = Capture::try_from(sample()).unwrap();
        let x = 0.3_f32;
        // widths 1-2-2-1, output-major weights, tanh on hidden layers.
        let h1 = [(1.0 * x).tanh(), (0.1 - x).tanh()];
        let h2 = [
            (h1[0] + 2.0 * h1[1]).tanh(),
            (3.0 * h1[0] + 4.0 * h1[1]).tanh(),
        ];
        let expected = 0.5 * h2[0] - 0.5 * h2[1] + 0.2;

        let mut mlp = Mlp::new(&capture.layers, ChainConfig::default());
        assert!((mlp.eval(x) - expected).abs() < 1e-6);
    }
}
