//! The decrypted capture file: one `captureProto.Capture` message. See `docs/format.md`.

use prost::Message;

/// `captureProto.Capture`, with the field names and numbers of the descriptor in
/// ZenUI (proto3). Absent singular fields decode as zero, as proto3 requires.
#[derive(Clone, PartialEq, Message)]
pub struct RawCapture {
    #[prost(float, tag = "1")]
    pub sample_rate: f32,
    #[prost(uint32, tag = "2")]
    pub pre_filter_length: u32,
    #[prost(uint32, tag = "3")]
    pub post_filter_length: u32,
    #[prost(float, repeated, tag = "4")]
    pub pre_filter_coefficients: Vec<f32>,
    #[prost(float, repeated, tag = "5")]
    pub post_filter_coefficients: Vec<f32>,
    #[prost(float, tag = "6")]
    pub constant_pre_gain: f32,
    #[prost(float, tag = "7")]
    pub constant_post_gain: f32,
    #[prost(uint32, tag = "8")]
    pub number_of_layers: u32,
    #[prost(uint32, repeated, tag = "9")]
    pub layer_sizes: Vec<u32>,
    #[prost(message, repeated, tag = "10")]
    pub weights_and_biases: Vec<RawLayer>,
    #[prost(float, tag = "11")]
    pub high_pass_frequency: f32,
    #[prost(float, tag = "12")]
    pub high_pass_bandwidth: f32,
}

/// `captureProto.layerWeightsAndBiases`.
#[derive(Clone, PartialEq, Message)]
pub struct RawLayer {
    #[prost(float, repeated, tag = "1")]
    pub weights: Vec<f32>,
    #[prost(float, repeated, tag = "2")]
    pub biases: Vec<f32>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum FormatError {
    #[error("not a capture protobuf: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("{field}: expected {expected} values, found {found}")]
    Length {
        field: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("layers (inputs, outputs) {0:?} do not chain from one value to one value")]
    Shape(Vec<(usize, usize)>),
    #[error("{0} is not finite")]
    NonFinite(&'static str),
}

/// One dense layer. `weights[o * inputs + i]` connects input `i` to output `o`.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub inputs: usize,
    pub outputs: usize,
    pub weights: Vec<f32>,
    pub biases: Vec<f32>,
}

/// A decoded capture. [`Capture::decode`] returns only captures that pass
/// [`Capture::validate`]; check again after you change the fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub sample_rate: f32,
    pub pre_filter: Vec<f32>,
    pub post_filter: Vec<f32>,
    /// α: multiplies the network input.
    pub pre_gain: f32,
    /// β: multiplies the network output.
    pub post_gain: f32,
    pub layers: Vec<Layer>,
    /// Below 1 Hz (including absent, which decodes as 0) the high-pass is off.
    pub high_pass_frequency: f32,
    pub high_pass_bandwidth: f32,
}

impl Capture {
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        RawCapture::decode(bytes)?.try_into()
    }

    pub fn layer_sizes(&self) -> impl Iterator<Item = usize> + '_ {
        self.layers
            .first()
            .map(|l| l.inputs)
            .into_iter()
            .chain(self.layers.iter().map(|l| l.outputs))
    }

    fn shape_error(&self) -> FormatError {
        FormatError::Shape(self.layers.iter().map(|l| (l.inputs, l.outputs)).collect())
    }

    /// Check that the layers chain from one input to one output with nonzero
    /// widths, that every tensor has its size, and that every value is finite.
    /// Filter lengths are not restricted; stock requires 512 and 2048.
    pub fn validate(&self) -> Result<(), FormatError> {
        let shape_ok = !self.layers.is_empty()
            && self.layers.first().is_some_and(|l| l.inputs == 1)
            && self.layers.last().is_some_and(|l| l.outputs == 1)
            && self.layers.iter().all(|l| l.inputs > 0 && l.outputs > 0)
            && self.layers.windows(2).all(|w| w[0].outputs == w[1].inputs);
        if !shape_ok {
            return Err(self.shape_error());
        }
        for layer in &self.layers {
            let expected = layer
                .inputs
                .checked_mul(layer.outputs)
                .ok_or_else(|| self.shape_error())?;
            check_len("weights", expected, layer.weights.len())?;
            check_len("biases", layer.outputs, layer.biases.len())?;
            check_finite(
                "weights_and_biases",
                layer.weights.iter().chain(&layer.biases),
            )?;
        }
        check_finite("pre_filter_coefficients", &self.pre_filter)?;
        check_finite("post_filter_coefficients", &self.post_filter)?;
        check_finite(
            "scalar field",
            &[
                self.sample_rate,
                self.pre_gain,
                self.post_gain,
                self.high_pass_frequency,
                self.high_pass_bandwidth,
            ],
        )
    }
}

fn check_len(field: &'static str, expected: usize, found: usize) -> Result<(), FormatError> {
    if expected == found {
        Ok(())
    } else {
        Err(FormatError::Length {
            field,
            expected,
            found,
        })
    }
}

fn check_finite<'a>(
    field: &'static str,
    values: impl IntoIterator<Item = &'a f32>,
) -> Result<(), FormatError> {
    if values.into_iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(FormatError::NonFinite(field))
    }
}

impl TryFrom<RawCapture> for Capture {
    type Error = FormatError;

    fn try_from(raw: RawCapture) -> Result<Self, FormatError> {
        check_len(
            "pre_filter_coefficients",
            raw.pre_filter_length as usize,
            raw.pre_filter_coefficients.len(),
        )?;
        check_len(
            "post_filter_coefficients",
            raw.post_filter_length as usize,
            raw.post_filter_coefficients.len(),
        )?;
        let layer_count = raw.number_of_layers as usize;
        check_len(
            "weights_and_biases",
            layer_count,
            raw.weights_and_biases.len(),
        )?;
        check_len(
            "layer_sizes",
            layer_count.saturating_add(1),
            raw.layer_sizes.len(),
        )?;

        let layers = raw
            .layer_sizes
            .windows(2)
            .zip(raw.weights_and_biases)
            .map(|(pair, layer)| Layer {
                inputs: pair[0] as usize,
                outputs: pair[1] as usize,
                weights: layer.weights,
                biases: layer.biases,
            })
            .collect();
        let capture = Self {
            sample_rate: raw.sample_rate,
            pre_filter: raw.pre_filter_coefficients,
            post_filter: raw.post_filter_coefficients,
            pre_gain: raw.constant_pre_gain,
            post_gain: raw.constant_post_gain,
            layers,
            high_pass_frequency: raw.high_pass_frequency,
            high_pass_bandwidth: raw.high_pass_bandwidth,
        };
        capture.validate()?;
        Ok(capture)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small capture with the same network shape as real ones (1-2-2-1).
    pub(crate) fn sample() -> RawCapture {
        RawCapture {
            sample_rate: 48_000.0,
            pre_filter_length: 2,
            post_filter_length: 3,
            pre_filter_coefficients: vec![1.0, 0.5],
            post_filter_coefficients: vec![1.0, 0.0, -0.25],
            constant_pre_gain: 2.0,
            constant_post_gain: 0.5,
            number_of_layers: 3,
            layer_sizes: vec![1, 2, 2, 1],
            weights_and_biases: vec![
                RawLayer {
                    weights: vec![1.0, -1.0],
                    biases: vec![0.0, 0.1],
                },
                RawLayer {
                    weights: vec![1.0, 2.0, 3.0, 4.0],
                    biases: vec![0.0, 0.0],
                },
                RawLayer {
                    weights: vec![0.5, -0.5],
                    biases: vec![0.2],
                },
            ],
            high_pass_frequency: 0.0,
            high_pass_bandwidth: 2.0,
        }
    }

    #[test]
    fn decodes_wire_bytes() {
        let capture = Capture::decode(&sample().encode_to_vec()).unwrap();
        assert_eq!(capture.sample_rate, 48_000.0);
        assert_eq!(capture.post_filter, [1.0, 0.0, -0.25]);
        assert!(capture.layer_sizes().eq([1, 2, 2, 1]));
    }

    #[test]
    fn rejects_inconsistent_sizes() {
        let mut raw = sample();
        raw.weights_and_biases[1].weights.pop();
        assert!(matches!(
            Capture::try_from(raw),
            Err(FormatError::Length {
                field: "weights",
                expected: 4,
                found: 3
            })
        ));

        let mut raw = sample();
        raw.number_of_layers = 0;
        raw.layer_sizes = vec![1];
        raw.weights_and_biases.clear();
        assert_eq!(Capture::try_from(raw), Err(FormatError::Shape(vec![])));
    }
}
