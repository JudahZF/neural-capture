//! `nc`: inspect decrypted Quad Cortex captures and render audio through them.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use neural_capture::{Activation, Capture, ChainConfig, Processor, WeightOrder};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the structure of one or more `.capture.pb` files.
    Inspect { files: Vec<PathBuf> },
    /// Run a mono WAV file through a capture and write a 32-bit float WAV file.
    Render {
        capture: PathBuf,
        input: PathBuf,
        output: PathBuf,
        #[arg(long, value_enum, default_value_t = ActivationArg::Tanh)]
        activation: ActivationArg,
        #[arg(long, value_enum, default_value_t = WeightOrderArg::OutputMajor)]
        weight_order: WeightOrderArg,
    },
}

// Local mirrors keep clap out of the library.
#[derive(Clone, Copy, ValueEnum)]
enum ActivationArg {
    Tanh,
    Relu,
    Sigmoid,
}

#[derive(Clone, Copy, ValueEnum)]
enum WeightOrderArg {
    OutputMajor,
    InputMajor,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Inspect { files } => files.iter().try_for_each(|path| inspect(path)),
        Command::Render {
            capture,
            input,
            output,
            activation,
            weight_order,
        } => {
            let config = ChainConfig {
                activation: match activation {
                    ActivationArg::Tanh => Activation::Tanh,
                    ActivationArg::Relu => Activation::Relu,
                    ActivationArg::Sigmoid => Activation::Sigmoid,
                },
                weight_order: match weight_order {
                    WeightOrderArg::OutputMajor => WeightOrder::OutputMajor,
                    WeightOrderArg::InputMajor => WeightOrder::InputMajor,
                },
            };
            render(&capture, &input, &output, config)
        }
    }
}

fn load(path: &Path) -> Result<Capture> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Capture::decode(&bytes).with_context(|| format!("decode {}", path.display()))
}

fn inspect(path: &Path) -> Result<()> {
    let c = load(path)?;
    let widths: Vec<_> = c
        .layers
        .first()
        .map(|l| l.inputs)
        .into_iter()
        .chain(c.layers.iter().map(|l| l.outputs))
        .collect();
    println!("{}", path.display());
    println!("  sample rate   {} Hz", c.sample_rate);
    println!(
        "  filters       in {} taps, out {} taps",
        c.input_filter.len(),
        c.output_filter.len()
    );
    println!("  gains         in {}, out {}", c.input_gain, c.output_gain);
    println!("  network       {widths:?}");
    println!(
        "  unknown       11={:?} 12={:?}",
        c.unknown_11, c.unknown_12
    );
    Ok(())
}

fn render(capture: &Path, input: &Path, output: &Path, config: ChainConfig) -> Result<()> {
    let capture = load(capture)?;
    let mut reader =
        hound::WavReader::open(input).with_context(|| format!("open {}", input.display()))?;
    let spec = reader.spec();
    ensure!(
        spec.channels == 1,
        "input must be mono; it has {} channels",
        spec.channels
    );
    ensure!(
        spec.sample_rate as f32 == capture.sample_rate,
        "input is {} Hz but the capture is {} Hz; resample first",
        spec.sample_rate,
        capture.sample_rate
    );

    let mut samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    Processor::new(&capture, config).process(&mut samples);

    let out_spec = hound::WavSpec {
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
        ..spec
    };
    let mut writer = hound::WavWriter::create(output, out_spec)
        .with_context(|| format!("create {}", output.display()))?;
    samples.iter().try_for_each(|&s| writer.write_sample(s))?;
    writer.finalize()?;
    Ok(())
}
