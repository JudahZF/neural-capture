//! The decrypted capture file: a protobuf message. See `docs/format.md`.

use prost::Message;

/// The capture message as it is on the wire. Field names for tags 6, 7, 11 and 12
/// are guesses; see `docs/format.md`.
#[derive(Clone, PartialEq, Message)]
pub struct RawCapture {
    #[prost(float, optional, tag = "1")]
    pub sample_rate: Option<f32>,
    #[prost(uint32, optional, tag = "2")]
    pub input_filter_len: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    pub output_filter_len: Option<u32>,
    #[prost(float, repeated, tag = "4")]
    pub input_filter: Vec<f32>,
    #[prost(float, repeated, tag = "5")]
    pub output_filter: Vec<f32>,
    #[prost(float, optional, tag = "6")]
    pub input_gain: Option<f32>,
    #[prost(float, optional, tag = "7")]
    pub output_gain: Option<f32>,
    #[prost(uint32, optional, tag = "8")]
    pub layer_count: Option<u32>,
    #[prost(uint32, repeated, tag = "9")]
    pub widths: Vec<u32>,
    #[prost(message, repeated, tag = "10")]
    pub layers: Vec<RawLayer>,
    #[prost(float, optional, tag = "11")]
    pub unknown_11: Option<f32>,
    #[prost(float, optional, tag = "12")]
    pub unknown_12: Option<f32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RawLayer {
    #[prost(float, repeated, tag = "1")]
    pub weights: Vec<f32>,
    #[prost(float, repeated, tag = "2")]
    pub biases: Vec<f32>,
}

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("not a capture protobuf: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("missing field {0}")]
    Missing(u32),
    #[error("field {field}: expected {expected} values, found {found}")]
    Length {
        field: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("network must take and return one value; widths are {0:?}")]
    NotMono(Vec<u32>),
}

/// One dense layer. `weights` has `inputs * outputs` values; their order is set by
/// [`crate::WeightOrder`].
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub inputs: usize,
    pub outputs: usize,
    pub weights: Vec<f32>,
    pub biases: Vec<f32>,
}

/// A capture whose sizes are checked to agree with each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub sample_rate: f32,
    pub input_filter: Vec<f32>,
    pub output_filter: Vec<f32>,
    pub input_gain: f32,
    pub output_gain: f32,
    pub layers: Vec<Layer>,
    pub unknown_11: Option<f32>,
    pub unknown_12: Option<f32>,
}

impl Capture {
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        RawCapture::decode(bytes)?.try_into()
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

impl TryFrom<RawCapture> for Capture {
    type Error = FormatError;

    fn try_from(raw: RawCapture) -> Result<Self, FormatError> {
        let sample_rate = raw.sample_rate.ok_or(FormatError::Missing(1))?;
        let input_filter_len = raw.input_filter_len.ok_or(FormatError::Missing(2))?;
        let output_filter_len = raw.output_filter_len.ok_or(FormatError::Missing(3))?;
        check_len(
            "input_filter",
            input_filter_len as usize,
            raw.input_filter.len(),
        )?;
        check_len(
            "output_filter",
            output_filter_len as usize,
            raw.output_filter.len(),
        )?;

        let layer_count = raw.layer_count.ok_or(FormatError::Missing(8))? as usize;
        check_len("widths", layer_count + 1, raw.widths.len())?;
        check_len("layers", layer_count, raw.layers.len())?;
        if raw.widths.first() != Some(&1) || raw.widths.last() != Some(&1) {
            return Err(FormatError::NotMono(raw.widths));
        }

        let layers = raw
            .widths
            .windows(2)
            .zip(raw.layers)
            .map(|(pair, layer)| {
                let (inputs, outputs) = (pair[0] as usize, pair[1] as usize);
                check_len("weights", inputs * outputs, layer.weights.len())?;
                check_len("biases", outputs, layer.biases.len())?;
                Ok(Layer {
                    inputs,
                    outputs,
                    weights: layer.weights,
                    biases: layer.biases,
                })
            })
            .collect::<Result<_, FormatError>>()?;

        Ok(Self {
            sample_rate,
            input_filter: raw.input_filter,
            output_filter: raw.output_filter,
            input_gain: raw.input_gain.ok_or(FormatError::Missing(6))?,
            output_gain: raw.output_gain.ok_or(FormatError::Missing(7))?,
            layers,
            unknown_11: raw.unknown_11,
            unknown_12: raw.unknown_12,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small capture with the same shape as real ones (1-2-2-1 network).
    pub(crate) fn sample() -> RawCapture {
        RawCapture {
            sample_rate: Some(48_000.0),
            input_filter_len: Some(2),
            output_filter_len: Some(3),
            input_filter: vec![1.0, 0.5],
            output_filter: vec![1.0, 0.0, -0.25],
            input_gain: Some(2.0),
            output_gain: Some(0.5),
            layer_count: Some(3),
            widths: vec![1, 2, 2, 1],
            layers: vec![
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
            unknown_11: None,
            unknown_12: Some(2.0),
        }
    }

    #[test]
    fn decodes_wire_bytes() {
        let capture = Capture::decode(&sample().encode_to_vec()).unwrap();
        assert_eq!(capture.sample_rate, 48_000.0);
        assert_eq!(capture.output_filter, [1.0, 0.0, -0.25]);
        let shape: Vec<_> = capture
            .layers
            .iter()
            .map(|l| (l.inputs, l.outputs))
            .collect();
        assert_eq!(shape, [(1, 2), (2, 2), (2, 1)]);
    }

    #[test]
    fn rejects_inconsistent_sizes() {
        let mut raw = sample();
        raw.layers[1].weights.pop();
        assert!(matches!(
            Capture::try_from(raw),
            Err(FormatError::Length {
                field: "weights",
                expected: 4,
                found: 3
            })
        ));
    }
}
