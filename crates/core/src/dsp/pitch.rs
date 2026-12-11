//! In-loop pitch shifter: two read heads sweeping a private delay ring with
//! complementary `sin^2` windows (weights always sum to one, so the output
//! never exceeds the peak of its input). A fourth-order low-pass in front of
//! the ring bounds aliasing when the heads read faster than real time.

use super::delay::Ring;
use super::filters::{Svf, SvfCoefs};
use super::util::HannTable;

/// Longest supported sweep window in seconds.
pub const MAX_WINDOW_S: f32 = 0.1;
/// Shortest supported sweep window in seconds.
pub const MIN_WINDOW_S: f32 = 0.02;
/// Fixed minimum delay of the heads in samples.
const MIN_DELAY: f64 = 3.0;

/// Control-rate settings shared by all shifter instances.
#[derive(Clone, Copy, Debug)]
pub struct PitchCtl {
    /// Signed phase increment per sample: `(1 - ratio) / window_samples`.
    pub phase_inc: f64,
    /// Sweep window length in samples.
    pub window: f32,
    /// Anti-alias low-pass coefficients.
    pub lp: SvfCoefs,
}

impl PitchCtl {
    /// `semitones` may be fractional; `window_s` is clamped to the supported
    /// range.
    pub fn new(semitones: f32, window_s: f32, sample_rate: f32) -> Self {
        let st = if semitones.is_finite() {
            semitones.clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let ratio = 2.0f64.powf(st as f64 / 12.0);
        let w = window_s.max(MIN_WINDOW_S).min(MAX_WINDOW_S) * sample_rate;
        let cutoff = (0.42 * sample_rate / ratio.max(1.0) as f32).min(18_000.0);
        PitchCtl {
            phase_inc: (1.0 - ratio) / w as f64,
            window: w,
            lp: SvfCoefs::new(cutoff, std::f32::consts::FRAC_1_SQRT_2, sample_rate),
        }
    }
}

/// One shifter voice.
#[derive(Clone, Debug)]
pub struct PitchShifter {
    ring: Ring,
    lp: [Svf; 2],
    phase: f64,
    start_phase: f64,
}

impl PitchShifter {
    /// Allocates for the longest window at `sample_rate`. `phase` staggers
    /// voices so their window seams do not coincide.
    pub fn new(sample_rate: f32, phase: f64) -> Self {
        let cap = (MAX_WINDOW_S * sample_rate) as usize + 16;
        let start_phase = phase.rem_euclid(1.0);
        PitchShifter {
            ring: Ring::new(cap),
            lp: [Svf::default(); 2],
            phase: start_phase,
            start_phase,
        }
    }

    pub fn bytes(&self) -> usize {
        self.ring.bytes()
    }

    pub fn clear(&mut self) {
        self.ring.clear();
        self.lp = [Svf::default(); 2];
        self.phase = self.start_phase;
    }

    /// Feeds `x` and returns the shifted signal.
    #[inline]
    pub fn process(&mut self, x: f32, ctl: &PitchCtl, hann: &HannTable) -> f32 {
        let y = self.lp[0].lp(x, &ctl.lp);
        let y = self.lp[1].lp(y, &ctl.lp);
        self.ring.write(y);

        let mut p = self.phase + ctl.phase_inc;
        p -= p.floor();
        self.phase = p;
        let p1 = p as f32;
        let mut p2 = p1 + 0.5;
        if p2 >= 1.0 {
            p2 -= 1.0;
        }
        let w = ctl.window as f64;
        let a = self.ring.read_cubic(MIN_DELAY + w * p1 as f64);
        let b = self.ring.read_cubic(MIN_DELAY + w * p2 as f64);
        a * hann.get(p1) + b * hann.get(p2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// Dominant frequency by counting positive zero crossings.
    fn zero_cross_hz(x: &[f32], fs: f32) -> f32 {
        let mut n = 0;
        for w in x.windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                n += 1;
            }
        }
        n as f32 * fs / x.len() as f32
    }

    fn run(semitones: f32, freq: f32) -> Vec<f32> {
        let fs = 48_000.0;
        let ctl = PitchCtl::new(semitones, 0.06, fs);
        let hann = HannTable::new();
        let mut s = PitchShifter::new(fs, 0.0);
        (0..96_000)
            .map(|n| s.process((2.0 * PI * freq * n as f32 / fs).sin(), &ctl, &hann))
            .skip(9600)
            .collect()
    }

    #[test]
    fn shifts_up_down_and_fractionally() {
        let fs = 48_000.0;
        for (st, f) in [
            (12.0f32, 440.0f32),
            (-12.0, 880.0),
            (7.0, 440.0),
            (-5.5, 660.0),
            (0.0, 500.0),
        ] {
            let out = run(st, f);
            let want = f * 2.0f32.powf(st / 12.0);
            let got = zero_cross_hz(&out, fs);
            let cents = 1200.0 * (got / want).log2();
            assert!(
                cents.abs() < 30.0,
                "st={st} want={want} got={got} cents={cents}"
            );
        }
    }

    #[test]
    fn output_peak_never_exceeds_input_peak() {
        for st in [-24.0f32, -12.0, -0.3, 0.0, 0.3, 7.0, 12.0, 24.0] {
            let out = run(st, 1000.0);
            let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak <= 1.02, "st={st} peak={peak}");
            assert!(peak > 0.3, "st={st} peak={peak}");
        }
    }

    #[test]
    fn hostile_control_values_stay_finite() {
        let fs = 48_000.0;
        let hann = HannTable::new();
        let mut s = PitchShifter::new(fs, 0.3);
        for (st, win) in [
            (f32::NAN, 0.05),
            (1.0e9, 0.0),
            (-1.0e9, 9.0),
            (24.0, f32::NAN),
        ] {
            let ctl = PitchCtl::new(st, win, fs);
            for n in 0..5000 {
                let y = s.process(if n % 7 == 0 { 1.0 } else { -1.0 }, &ctl, &hann);
                assert!(y.is_finite() && y.abs() < 4.0);
            }
        }
    }
}
