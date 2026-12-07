//! `nc`: inspect decrypted Quad Cortex captures, render audio through them, and
//! compare renders with recordings.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use neural_capture::{Capture, Processor, SAMPLE_RATE};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the structure of one or more `.capture.pb` files.
    Inspect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Run a mono 48 kHz WAV file through a capture and write a 32-bit float WAV file.
    Render {
        capture: PathBuf,
        input: PathBuf,
        output: PathBuf,
    },
    /// Align an estimate with a reference recording and print the error-to-signal ratio.
    Compare {
        reference: PathBuf,
        estimate: PathBuf,
        /// Largest lag to search, in samples.
        #[arg(long, default_value_t = 2000)]
        max_lag: usize,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Inspect { files } => files.iter().try_for_each(|path| inspect(path)),
        Command::Render {
            capture,
            input,
            output,
        } => render(&capture, &input, &output),
        Command::Compare {
            reference,
            estimate,
            max_lag,
        } => compare(&reference, &estimate, max_lag),
    }
}

fn load(path: &Path) -> Result<Capture> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Capture::decode(&bytes).with_context(|| format!("decode {}", path.display()))
}

fn inspect(path: &Path) -> Result<()> {
    let c = load(path)?;
    let sizes: Vec<_> = c.layer_sizes().collect();
    println!("{}", path.display());
    println!("  sample rate   {} Hz", c.sample_rate);
    println!(
        "  filters       pre {} taps, post {} taps",
        c.pre_filter.len(),
        c.post_filter.len()
    );
    println!("  gains         pre {}, post {}", c.pre_gain, c.post_gain);
    println!("  network       {sizes:?}");
    println!(
        "  high-pass     {} Hz, bandwidth {}",
        c.high_pass_frequency, c.high_pass_bandwidth
    );
    Ok(())
}

/// Read a mono 48 kHz WAV file as `f32`. Integer samples are scaled to [-1, 1].
fn read_wav(path: &Path) -> Result<(Vec<f32>, hound::WavSpec)> {
    // Read once, so pipes such as /dev/stdin work and the header check sees the
    // same bytes that hound decodes.
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let mut reader = hound::WavReader::new(std::io::Cursor::new(&bytes))
        .with_context(|| format!("open {}", path.display()))?;
    let spec = reader.spec();
    ensure!(
        spec.channels == 1,
        "{} must be mono; it has {} channels",
        path.display(),
        spec.channels
    );
    ensure!(
        spec.sample_rate as f32 == SAMPLE_RATE,
        "{} is {} Hz; resample it to 48000 Hz first",
        path.display(),
        spec.sample_rate
    );
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            // Hound 3.5 misreads integer samples stored in a wider container (for
            // example 24 valid bits in 4 bytes), so refuse them.
            let container_bits = 8 * block_align(&bytes).context(path.display().to_string())?;
            ensure!(
                container_bits == spec.bits_per_sample,
                "{} stores {}-bit samples in {}-bit containers; convert it to 32-bit float first",
                path.display(),
                spec.bits_per_sample,
                container_bits
            );
            ensure!(
                (1..=32).contains(&spec.bits_per_sample),
                "{} has an unsupported bit depth of {}",
                path.display(),
                spec.bits_per_sample
            );
            let scale = 1.0 / (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    ensure!(
        samples.iter().all(|x| x.is_finite()),
        "{} has non-finite samples",
        path.display()
    );
    Ok((samples, spec))
}

/// Bytes per mono frame (`nBlockAlign`) from the WAV `fmt ` chunk.
fn block_align(bytes: &[u8]) -> Result<u16> {
    let mut pos = 12;
    while let Some(header) = bytes.get(pos..pos + 8) {
        let size = u32::from_le_bytes(header[4..8].try_into()?) as usize;
        if &header[..4] == b"fmt " {
            let field = bytes.get(pos + 20..pos + 22).context("short fmt chunk")?;
            return Ok(u16::from_le_bytes(field.try_into()?));
        }
        pos = pos + 8 + size + size % 2;
    }
    anyhow::bail!("no fmt chunk")
}

fn render(capture: &Path, input: &Path, output: &Path) -> Result<()> {
    let mut processor = Processor::new(&load(capture)?)?;
    let (mut samples, spec) = read_wav(input)?;
    processor.process(&mut samples);
    ensure!(
        samples.iter().all(|x| x.is_finite()),
        "the render is not finite; the capture overflows on this input"
    );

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

/// The overlapping parts of `reference[n + lag]` and `estimate[n]`.
fn overlap<'a>(reference: &'a [f32], estimate: &'a [f32], lag: isize) -> (&'a [f32], &'a [f32]) {
    let (r, e) = if lag >= 0 {
        (
            &reference[lag.unsigned_abs().min(reference.len())..],
            estimate,
        )
    } else {
        (
            reference,
            &estimate[lag.unsigned_abs().min(estimate.len())..],
        )
    };
    let n = r.len().min(e.len());
    (&r[..n], &e[..n])
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| f64::from(x) * f64::from(y))
        .sum()
}

/// Pick the lag with the largest absolute correlation over the first 10 s of each
/// file, then report the error-to-signal ratio over the whole overlap, as is and
/// with the least-squares gain, which also absorbs a polarity flip. The correlation
/// is normalized by each file's energy in its 10 s window, so it stays in [-1, 1]
/// and lags with a short overlap score low.
fn compare(reference: &Path, estimate: &Path, max_lag: usize) -> Result<()> {
    let (reference, _) = read_wav(reference)?;
    let (estimate, _) = read_wav(estimate)?;
    let window = 10 * SAMPLE_RATE as usize;
    let (r_head, e_head) = (
        &reference[..reference.len().min(window)],
        &estimate[..estimate.len().min(window)],
    );
    let norm = (dot(r_head, r_head) * dot(e_head, e_head)).sqrt();
    ensure!(norm > 0.0, "a file is silent in its first 10 s");
    // Lags beyond the windows have no overlap, so bound the search before the cast.
    let max_lag = max_lag.min(r_head.len().max(e_head.len())) as isize;
    let (lag, corr) = (-max_lag..=max_lag)
        .map(|lag| {
            let (r, e) = overlap(r_head, e_head, lag);
            (lag, dot(r, e) / norm)
        })
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .context("no lag to search")?;
    ensure!(
        corr != 0.0,
        "no correlation in the first 10 s at any lag up to ±{max_lag}"
    );

    let (r, e) = overlap(&reference, &estimate, lag);
    let (signal, estimate_energy) = (dot(r, r), dot(e, e));
    ensure!(
        signal > 0.0 && estimate_energy > 0.0,
        "a file is silent where the files overlap at lag {lag:+}"
    );
    let esr = |gain: f64| {
        r.iter()
            .zip(e)
            .map(|(&x, &y)| (f64::from(x) - gain * f64::from(y)).powi(2))
            .sum::<f64>()
            / signal
    };
    let gain = dot(r, e) / estimate_energy;
    println!("lag            {lag:+} samples (estimate is late when negative)");
    println!("correlation    {corr:+.3}");
    println!("ESR            {:.4}", esr(1.0));
    println!("best gain      {gain:+.3}");
    println!("ESR at gain    {:.4}", esr(gain));
    Ok(())
}
