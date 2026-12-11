//! Event Horizon developer tools.
//!
//! ```text
//! cargo xtask render   --preset "Dying Star" --input chord --seconds 12 --out out.wav
//! cargo xtask listen   --out artifacts/listening
//! cargo xtask bench    [--seconds 20] [--out docs/verification/bench.md]
//! cargo xtask soak     --minutes 30
//! cargo xtask package  [--target x86_64-pc-windows-msvc] [--out dist]
//! cargo xtask abi-smoke --clap <file> --vst3 <bundle-or-file>
//! cargo xtask install  --from dist/<package> [--clap-dir DIR] [--vst3-dir DIR]
//! ```
//!
//! Everything here renders the production engine or loads the real plugin
//! binaries; nothing is simulated.

mod abi;
mod bench;
mod listen;
mod package;

use eh_core::analysis::{self, signals, Stereo};
use eh_core::params::{ParamId, ParamValues};
use eh_core::presets::FACTORY;
use std::path::{Path, PathBuf};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Minimal `--key value` argument reader.
pub struct Args(Vec<String>);

impl Args {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().position(|a| a == key).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.0.iter().enumerate().filter(|(_, a)| *a == key).filter_map(|(i, _)| self.0.get(i + 1)).map(|s| s.as_str()).collect()
    }
    pub fn flag(&self, key: &str) -> bool {
        self.0.iter().any(|a| a == key)
    }
    pub fn num<T: std::str::FromStr>(&self, key: &str, default: T) -> T {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

/// Repository root (the directory that holds the workspace manifest).
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

/// Writes a 32-bit float stereo WAV exactly as rendered (no normalization,
/// no dither, no gain).
pub fn write_wav(path: &Path, audio: &Stereo, sample_rate: u32) -> Res<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let spec = hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec)?;
    for (l, r) in audio.l.iter().zip(audio.r.iter()) {
        w.write_sample(*l)?;
        w.write_sample(*r)?;
    }
    w.finalize()?;
    Ok(())
}

/// The deterministic test inputs used by `render` and `listen`.
pub fn input(name: &str, sample_rate: f32, seconds: f32) -> Res<Stereo> {
    Ok(match name {
        "chord" => signals::synth_chord(&[48.0, 55.0, 64.0, 67.0], sample_rate, 1.5, seconds, 0.5),
        "pluck" => signals::pluck(57.0, sample_rate, seconds, 0.7),
        "pad" => signals::synth_chord(&[45.0, 52.0, 57.0, 60.0, 64.0], sample_rate, (seconds * 0.5).min(6.0), seconds, 0.45),
        "transient" => signals::transient(sample_rate, seconds, 0.8, 7),
        "impulse" => analysis::impulse((seconds * sample_rate) as usize, 1.0, 1.0),
        "noise" => signals::noise_burst(sample_rate, 0.5, seconds, 0.4, 3),
        "silence" => Stereo::silence((seconds * sample_rate) as usize),
        other => return Err(format!("unknown input `{other}` (chord, pluck, pad, transient, impulse, noise, silence)").into()),
    })
}

fn values_from(args: &Args) -> Res<ParamValues> {
    let mut v = match args.get("--preset") {
        Some(name) => {
            FACTORY.iter().find(|p| p.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("unknown preset `{name}`"))?.values()
        }
        None => ParamValues::default(),
    };
    if let Some(mode) = args.get("--mode") {
        v.set_plain(ParamId::Mode, mode.parse()?);
    }
    for kv in args.all("--param") {
        let (k, val) = kv.split_once('=').ok_or("--param expects key=value (physical units)")?;
        let id = ParamId::from_key(k).ok_or_else(|| format!("unknown parameter key `{k}`"))?;
        v.set_plain(id, val.parse()?);
    }
    Ok(v)
}

fn render(args: &Args) -> Res<()> {
    let rate: f64 = args.num("--rate", 48_000.0);
    let seconds: f32 = args.num("--seconds", 10.0);
    let values = values_from(args)?;
    let dry = input(args.get("--input").unwrap_or("chord"), rate as f32, seconds)?;
    let wet = analysis::render(&values, rate, &dry);
    let out = PathBuf::from(args.get("--out").unwrap_or("render.wav"));
    write_wav(&out, &wet, rate as u32)?;
    println!("wrote {} ({:.1} s at {} Hz, peak {:.4}, rms {:.4})", out.display(), seconds, rate, wet.peak(), wet.rms());
    if let Some(dry_out) = args.get("--dry-out") {
        write_wav(Path::new(dry_out), &dry, rate as u32)?;
        println!("wrote {dry_out} (dry input)");
    }
    Ok(())
}

fn usage() {
    eprintln!("usage: cargo xtask <render|listen|bench|soak|package|abi-smoke|install> [options]\nsee xtask/src/main.rs for the options of each command");
}

fn main() {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        usage();
        std::process::exit(2);
    }
    let cmd = argv.remove(0);
    let args = Args(argv);
    let result = match cmd.as_str() {
        "render" => render(&args),
        "listen" => listen::run(&args),
        "bench" => bench::bench(&args),
        "soak" => bench::soak(&args),
        "package" => package::package(&args),
        "install" => package::install(&args),
        "abi-smoke" => abi::smoke(&args),
        _ => {
            usage();
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("xtask {cmd}: {e}");
        std::process::exit(1);
    }
}
