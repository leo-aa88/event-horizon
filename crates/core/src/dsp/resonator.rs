//! Tuned resonator bank: six unity-peak band-pass sections per channel on
//! partials of a root note. Used as a *replacement* operator inside the
//! tank, so off-partial content is absorbed and partials ring at the tank's
//! own decay; it never adds gain.

use super::filters::{Svf, SvfCoefs};
use super::util::midi_to_hz;

/// Partials per channel.
pub const PARTIALS: usize = 6;
/// Channels (two tank coordinates per tank).
pub const CHANNELS: usize = 4;

/// Harmonic series.
pub const HARMONIC: [f32; PARTIALS] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
/// Stretched (stiff-string/bell-like) series used by most modes.
pub const STRETCHED: [f32; PARTIALS] = [1.0, 2.09, 3.28, 4.59, 6.03, 7.62];
/// "Impossible architecture" series of the Alien Cathedral mode.
pub const ALIEN: [f32; PARTIALS] = [1.0, 1.414, 2.17, 3.31, 4.53, 5.87];

/// Worst-case summed magnitude of the bank is kept below this.
const BANK_SCALE: f32 = 0.8;

/// Control-rate tuning of the bank.
#[derive(Clone, Copy, Debug)]
pub struct ResonatorCtl {
    coefs: [SvfCoefs; PARTIALS],
    gains: [f32; PARTIALS],
    /// Partial frequencies in Hz (for tests and the editor read-out).
    pub freqs: [f32; PARTIALS],
}

impl ResonatorCtl {
    /// * `root_note`: MIDI note (fractional allowed while gliding).
    /// * `inharmonicity`: `0` harmonic .. `1` fully inharmonic.
    /// * `alien`: `0` stretched series .. `1` alien series as the
    ///   inharmonic target.
    /// * `spread`: `0..=1`, lowers Q (wider partials).
    pub fn new(
        root_note: f32,
        inharmonicity: f32,
        alien: f32,
        spread: f32,
        sample_rate: f32,
    ) -> Self {
        let f0 = midi_to_hz(if root_note.is_finite() {
            root_note.clamp(0.0, 127.0)
        } else {
            48.0
        });
        let inh = if inharmonicity.is_finite() {
            inharmonicity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let al = if alien.is_finite() {
            alien.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = 60.0 - 40.0 * spread.max(0.0).min(1.0);
        let mut coefs = [SvfCoefs::default(); PARTIALS];
        let mut gains = [0.0; PARTIALS];
        let mut freqs = [0.0; PARTIALS];
        for k in 0..PARTIALS {
            let target = STRETCHED[k] * (ALIEN[k] / STRETCHED[k]).powf(al);
            let ratio = HARMONIC[k] * (target / HARMONIC[k]).powf(inh);
            let f = f0 * ratio;
            freqs[k] = f;
            if f < sample_rate * 0.42 {
                coefs[k] = SvfCoefs::new(f, q, sample_rate);
                gains[k] = BANK_SCALE / (1.0 + 0.12 * k as f32);
            }
        }
        ResonatorCtl {
            coefs,
            gains,
            freqs,
        }
    }
}

/// Resonator state for both channels.
#[derive(Clone, Copy, Debug, Default)]
pub struct ResonatorBank {
    s: [[Svf; PARTIALS]; CHANNELS],
}

impl ResonatorBank {
    pub fn clear(&mut self) {
        self.s = [[Svf::default(); PARTIALS]; CHANNELS];
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32, ctl: &ResonatorCtl) -> f32 {
        let mut y = 0.0;
        for k in 0..PARTIALS {
            y += ctl.gains[k] * self.s[ch][k].bp_unity(x, &ctl.coefs[k]);
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn gain_at(freq: f32, ctl: &ResonatorCtl, fs: f32) -> f32 {
        let mut b = ResonatorBank::default();
        let n = fs as usize;
        let mut peak = 0.0f32;
        for i in 0..n {
            let y = b.process(0, (2.0 * PI * freq * i as f32 / fs).sin(), ctl);
            if i > n * 3 / 4 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn partials_follow_root_and_ratio_sets() {
        let fs = 48_000.0;
        let h = ResonatorCtl::new(57.0, 0.0, 0.0, 0.0, fs);
        for k in 0..PARTIALS {
            assert!((h.freqs[k] - 220.0 * (k + 1) as f32).abs() < 0.1);
        }
        let a = ResonatorCtl::new(57.0, 1.0, 1.0, 0.0, fs);
        for k in 0..PARTIALS {
            assert!((a.freqs[k] - 220.0 * ALIEN[k]).abs() < 0.2);
        }
        let s = ResonatorCtl::new(69.0, 1.0, 0.0, 0.0, fs);
        assert!((s.freqs[1] - 440.0 * 2.09).abs() < 0.5);
    }

    #[test]
    fn rings_on_partials_and_rejects_between_them() {
        let fs = 48_000.0;
        let ctl = ResonatorCtl::new(57.0, 0.0, 0.0, 0.0, fs);
        let on = gain_at(220.0, &ctl, fs);
        let off = gain_at(220.0 * 1.5, &ctl, fs);
        assert!(on > 0.6 && on <= 1.0, "{on}");
        assert!(off < 0.15, "{off}");
    }

    #[test]
    fn bank_never_exceeds_unity_gain() {
        let fs = 48_000.0;
        for (root, inh, alien, spread) in [
            (24.0, 0.0, 0.0, 1.0),
            (48.0, 1.0, 1.0, 1.0),
            (60.0, 0.5, 0.5, 0.0),
            (96.0, 1.0, 0.0, 1.0),
        ] {
            let ctl = ResonatorCtl::new(root, inh, alien, spread, fs);
            for k in 0..PARTIALS {
                for off in [0.97f32, 1.0, 1.03] {
                    let f = ctl.freqs[k] * off;
                    if f < fs * 0.4 {
                        let g = gain_at(f, &ctl, fs);
                        assert!(g <= 1.0, "root={root} k={k} f={f} g={g}");
                    }
                }
            }
        }
    }

    #[test]
    fn high_roots_mute_partials_above_nyquist() {
        let ctl = ResonatorCtl::new(96.0, 1.0, 0.0, 0.0, 22_050.0);
        assert!(ctl.gains.contains(&0.0));
        let mut b = ResonatorBank::default();
        for n in 0..5000 {
            assert!(b
                .process(1, if n % 2 == 0 { 1.0 } else { -1.0 }, &ctl)
                .is_finite());
        }
    }
}
