//! Shared fixtures for the acceptance tests. Every test renders the real
//! production engine; nothing here fakes audio.
#![allow(dead_code)]

pub use eh_core::analysis::{self, signals, Stereo, TimedEvent};
#[allow(unused_imports)]
pub use eh_core::engine::{Engine, FreezeStatus, PrepareSpec, Tail};
pub use eh_core::params::{ParamId as P, ParamValues};

pub const FS: f64 = 48_000.0;
pub const FSF: f32 = 48_000.0;

/// Seconds to samples at 48 kHz.
pub fn s(seconds: f32) -> usize {
    (seconds * FSF) as usize
}

pub fn engine(values: &ParamValues) -> Engine {
    Engine::new(
        PrepareSpec {
            sample_rate: FS,
            max_block: 1024,
        },
        values,
    )
    .expect("valid spec")
}

/// Defaults with a fully wet, untrimmed output.
pub fn wet() -> ParamValues {
    ParamValues::default()
        .with(P::Mix, 100.0)
        .with(P::Output, 0.0)
}

/// The calibrated stationary linear case: every transform off, flat bands,
/// no modulation, no spectral layer, cut filters wide open.
pub fn linear() -> ParamValues {
    wet()
        .with(P::Shimmer, 0.0)
        .with(P::Chaos, 0.0)
        .with(P::Entropy, 0.0)
        .with(P::Evolution, 0.0)
        .with(P::Gravity, 0.0)
        .with(P::Spectral, 0.0)
        .with(P::Blur, 0.0)
        .with(P::Predelay, 0.0)
        .with(P::BandLow, 100.0)
        .with(P::BandLowMid, 100.0)
        .with(P::BandHighMid, 100.0)
        .with(P::BandHigh, 100.0)
        .with(P::LowCut, 20.0)
        .with(P::HighCut, 20_000.0)
}

/// Everything turned up as far as it goes.
pub fn maxed(mode: usize) -> ParamValues {
    wet()
        .with(P::Mode, mode as f64)
        .with(P::Size, 4.0)
        .with(P::Decay, 120.0)
        .with(P::Diffusion, 100.0)
        .with(P::Width, 150.0)
        .with(P::Gravity, 100.0)
        .with(P::Shimmer, 100.0)
        .with(P::Interval, 24.0)
        .with(P::Chaos, 100.0)
        .with(P::Entropy, 100.0)
        .with(P::TimeWarp, 100.0)
        .with(P::Evolution, 100.0)
        .with(P::Density, 100.0)
        .with(P::Coupling, 100.0)
        .with(P::ModRate, 5.0)
        .with(P::GrainAmount, 100.0)
        .with(P::GrainSize, 250.0)
        .with(P::Reverse, 50.0)
        .with(P::Resonance, 100.0)
        .with(P::Inharmonicity, 100.0)
        .with(P::Spectral, 50.0)
        .with(P::Blur, 100.0)
        .with(P::LowCut, 20.0)
        .with(P::HighCut, 20_000.0)
        .with(P::BandLow, 100.0)
        .with(P::BandLowMid, 100.0)
        .with(P::BandHighMid, 100.0)
        .with(P::BandHigh, 100.0)
}

pub fn chord(total_s: f32) -> Stereo {
    signals::synth_chord(&[48.0, 55.0, 64.0, 67.0], FSF, 1.0, total_s, 0.5)
}

pub fn render(values: &ParamValues, input: &Stereo) -> Stereo {
    analysis::render(values, FS, input)
}

pub fn ev(at: usize, id: P, plain: f64) -> TimedEvent {
    TimedEvent {
        at,
        id,
        value: id.desc().to_normalized(plain),
    }
}

/// RMS envelope in consecutive windows of `win` samples (mid channel).
pub fn envelope(x: &Stereo, win: usize) -> Vec<f32> {
    let mid: Vec<f32> =
        x.l.iter()
            .zip(x.r.iter())
            .map(|(a, b)| 0.5 * (a + b))
            .collect();
    mid.chunks(win).map(analysis::rms).collect()
}

/// RMS envelope of one channel.
pub fn envelope_of(x: &[f32], win: usize) -> Vec<f32> {
    x.chunks(win).map(analysis::rms).collect()
}

/// Asserts two renders are bit-identical, reporting only the first
/// difference instead of dumping both buffers.
#[track_caller]
pub fn assert_same(a: &Stereo, b: &Stereo, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: lengths differ");
    for i in 0..a.len() {
        if a.l[i].to_bits() != b.l[i].to_bits() || a.r[i].to_bits() != b.r[i].to_bits() {
            panic!(
                "{what}: first difference at sample {i}: ({}, {}) vs ({}, {}); max abs diff {}",
                a.l[i],
                a.r[i],
                b.l[i],
                b.r[i],
                a.max_diff(b)
            );
        }
    }
}
