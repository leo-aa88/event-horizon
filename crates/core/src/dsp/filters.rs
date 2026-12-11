//! Topology-preserving (trapezoidal) filters. They stay stable under
//! per-tick coefficient changes and never have poles outside the unit
//! circle for any finite positive cutoff.

use super::util::undenormal;
use std::f32::consts::PI;

/// Highest cutoff as a fraction of the sample rate.
pub const MAX_CUTOFF_RATIO: f32 = 0.45;

/// `G = g / (1 + g)` with `g = tan(pi fc / fs)`, cutoff clamped below Nyquist.
#[inline]
pub fn one_pole_coef(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let fc = cutoff_hz.max(1.0).min(sample_rate * MAX_CUTOFF_RATIO);
    let g = (PI * fc / sample_rate).tan();
    g / (1.0 + g)
}

/// One-pole low-pass state (TPT form).
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    s: f32,
}

impl OnePole {
    #[inline]
    pub fn lp(&mut self, x: f32, coef: f32) -> f32 {
        let v = (x - self.s) * coef;
        let y = v + self.s;
        self.s = undenormal(y + v);
        y
    }

    /// Complementary high-pass (`x - lp`), magnitude never above unity.
    #[inline]
    pub fn hp(&mut self, x: f32, coef: f32) -> f32 {
        x - self.lp(x, coef)
    }

    pub fn clear(&mut self) {
        self.s = 0.0;
    }
}

/// Crossover frequencies of the four decay bands.
pub const BAND_EDGES_HZ: [f32; 3] = [250.0, 1000.0, 4000.0];

/// Number of probe frequencies used to bound the shelf cascade.
const PROBES: usize = 32;

/// Shared coefficients of the band-decay shelves.
#[derive(Clone, Copy, Debug, Default)]
pub struct BandCoefs {
    /// One-pole coefficients at 4 kHz, 1 kHz and 250 Hz (in that order).
    pub g: [f32; 3],
    /// Squared normalized frequency of each probe relative to each edge.
    probe: [[f32; 3]; PROBES],
}

impl BandCoefs {
    pub fn new(sample_rate: f32) -> Self {
        let edges = [BAND_EDGES_HZ[2], BAND_EDGES_HZ[1], BAND_EDGES_HZ[0]];
        let warp = |f: f32| (PI * f.min(sample_rate * MAX_CUTOFF_RATIO) / sample_rate).tan();
        let mut probe = [[0.0; 3]; PROBES];
        for (j, row) in probe.iter_mut().enumerate() {
            let f = 20.0 * 1000.0f32.powf(j as f32 / (PROBES - 1) as f32);
            for (k, e) in edges.iter().enumerate() {
                let om = warp(f) / warp(*e);
                row[k] = om * om;
            }
        }
        BandCoefs {
            g: [
                one_pole_coef(edges[0], sample_rate),
                one_pole_coef(edges[1], sample_rate),
                one_pole_coef(edges[2], sample_rate),
            ],
            probe,
        }
    }
}

/// Per-line gains of the band-decay filter: the top-band gain and three
/// low-shelf ratios.
#[derive(Clone, Copy, Debug)]
pub struct BandGains {
    pub top: f32,
    /// Shelf DC ratios at 4 kHz, 1 kHz, 250 Hz, each stored as `ratio - 1`.
    pub r: [f32; 3],
}

impl Default for BandGains {
    fn default() -> Self {
        BandGains {
            top: 0.0,
            r: [0.0; 3],
        }
    }
}

impl BandGains {
    /// Builds the cascade from per-band loop gains `[low, low_mid, high_mid,
    /// high]`, each in `(0, 1)`.
    ///
    /// For monotonic band gains the cascade magnitude lies between the
    /// smallest and largest gain by construction. Non-monotonic settings can
    /// overshoot the largest gain by a fraction of a percent, so the cascade
    /// is probed and scaled down until it cannot exceed it: the filter is
    /// attenuation-only in every case.
    pub fn from_band_gains(g: [f32; 4], coefs: &BandCoefs) -> Self {
        let g = [
            g[0].max(1e-6),
            g[1].max(1e-6),
            g[2].max(1e-6),
            g[3].max(1e-6),
        ];
        let mut out = BandGains {
            top: g[3],
            r: [g[2] / g[3] - 1.0, g[1] / g[2] - 1.0, g[0] / g[1] - 1.0],
        };
        let monotonic = (g[0] >= g[1] && g[1] >= g[2] && g[2] >= g[3])
            || (g[0] <= g[1] && g[1] <= g[2] && g[2] <= g[3]);
        if !monotonic {
            let max = g[0].max(g[1]).max(g[2]).max(g[3]);
            let mut worst = 0.0f32;
            for row in coefs.probe.iter() {
                let mut m2 = out.top * out.top;
                for k in 0..3 {
                    let r = out.r[k] + 1.0;
                    m2 *= (row[k] + r * r) / (row[k] + 1.0);
                }
                worst = worst.max(m2);
            }
            // The true peak can sit between probes. The gap error grows with
            // the spread of the gains, so the margin does too: it vanishes
            // for nearly equal gains (long decays keep their RT60) and
            // reaches 0.5 % for extreme spreads.
            let min = g[0].min(g[1]).min(g[2]).min(g[3]);
            let limit = max * (1.0 - 0.005 * (max / min).ln().min(1.0));
            if worst > limit * limit {
                out.top *= limit / worst.sqrt();
            }
        }
        out
    }
}

/// Four-band frequency-dependent attenuation: three cascaded first-order low
/// shelves. Attenuation only; never a boost above the largest band gain.
#[derive(Clone, Copy, Debug, Default)]
pub struct BandDecay {
    s: [OnePole; 3],
}

impl BandDecay {
    #[inline]
    pub fn process(&mut self, x: f32, gains: &BandGains, coefs: &BandCoefs) -> f32 {
        let mut y = x * gains.top;
        y += gains.r[0] * self.s[0].lp(y, coefs.g[0]);
        y += gains.r[1] * self.s[1].lp(y, coefs.g[1]);
        y += gains.r[2] * self.s[2].lp(y, coefs.g[2]);
        y
    }

    pub fn clear(&mut self) {
        self.s = [OnePole::default(); 3];
    }
}

/// State-variable filter coefficients (TPT / Zavalishin form).
#[derive(Clone, Copy, Debug)]
pub struct SvfCoefs {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
}

impl Default for SvfCoefs {
    fn default() -> Self {
        SvfCoefs::new(1000.0, std::f32::consts::FRAC_1_SQRT_2, 48_000.0)
    }
}

impl SvfCoefs {
    /// `q` is the resonance quality (`0.7071` is Butterworth).
    pub fn new(cutoff_hz: f32, q: f32, sample_rate: f32) -> Self {
        let fc = cutoff_hz.max(5.0).min(sample_rate * MAX_CUTOFF_RATIO);
        let g = (PI * fc / sample_rate).tan();
        let k = 1.0 / q.max(0.05);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        SvfCoefs { a1, a2, a3, k }
    }
}

/// State-variable filter state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// Returns `(low, band, high)`.
    #[inline]
    pub fn process(&mut self, x: f32, c: &SvfCoefs) -> (f32, f32, f32) {
        let v3 = x - self.ic2;
        let v1 = c.a1 * self.ic1 + c.a2 * v3;
        let v2 = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = undenormal(2.0 * v1 - self.ic1);
        self.ic2 = undenormal(2.0 * v2 - self.ic2);
        let high = x - c.k * v1 - v2;
        (v2, v1, high)
    }

    #[inline]
    pub fn lp(&mut self, x: f32, c: &SvfCoefs) -> f32 {
        self.process(x, c).0
    }

    #[inline]
    pub fn hp(&mut self, x: f32, c: &SvfCoefs) -> f32 {
        self.process(x, c).2
    }

    /// Band-pass normalized to unity gain at the centre frequency.
    #[inline]
    pub fn bp_unity(&mut self, x: f32, c: &SvfCoefs) -> f32 {
        self.process(x, c).1 * c.k
    }

    pub fn clear(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::util::Rng;

    /// Steady-state gain of a filter closure at `freq`.
    pub(crate) fn gain_at(freq: f32, fs: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        let n = (fs * 0.5) as usize;
        let mut peak = 0.0f32;
        for i in 0..n {
            let x = (2.0 * PI * freq * i as f32 / fs).sin();
            let y = f(x);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn band_decay_hits_band_gains_and_never_boosts() {
        let fs = 48_000.0;
        let coefs = BandCoefs::new(fs);
        let gains = BandGains::from_band_gains([0.5, 0.9, 0.7, 0.3], &coefs);
        let mut f = BandDecay::default();
        let low = gain_at(30.0, fs, |x| f.process(x, &gains, &coefs));
        f.clear();
        let high = gain_at(18_000.0, fs, |x| f.process(x, &gains, &coefs));
        assert!((low - 0.5).abs() < 0.04, "{low}");
        assert!((high - 0.3).abs() < 0.04, "{high}");
        for freq in [
            60.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
        ] {
            f.clear();
            let g = gain_at(freq, fs, |x| f.process(x, &gains, &coefs));
            assert!((0.3 - 1e-3..=0.9 + 1e-3).contains(&g), "{freq} {g}");
        }
    }

    #[test]
    fn band_decay_is_bounded_for_random_gains() {
        let fs = 48_000.0;
        let coefs = BandCoefs::new(fs);
        let mut rng = Rng::new(11);
        for _ in 0..400 {
            // Alternate wide spreads with the narrow spreads of long decays.
            let (lo, span) = if rng.uniform() < 0.5 {
                (0.05, 0.94)
            } else {
                (0.97, 0.0299)
            };
            let g = [
                lo + span * rng.uniform(),
                lo + span * rng.uniform(),
                lo + span * rng.uniform(),
                lo + span * rng.uniform(),
            ];
            let max = g.iter().cloned().fold(0.0f32, f32::max);
            let gains = BandGains::from_band_gains(g, &coefs);
            // Analytic magnitude of the cascade on a log grid.
            for k in 0..2000 {
                let freq = 10.0 * (2200.0f32).powf(k as f32 / 1999.0);
                let mut mag = gains.top;
                for (i, edge) in [4000.0f32, 1000.0, 250.0].iter().enumerate() {
                    let om = (PI * freq / fs).tan() / (PI * edge / fs).tan();
                    let r = gains.r[i] + 1.0;
                    mag *= ((om * om + r * r) / (om * om + 1.0)).sqrt();
                }
                assert!(mag <= max * 1.00002, "g={g:?} f={freq} mag={mag} max={max}");
            }
        }
    }

    #[test]
    fn svf_lowpass_highpass_and_bandpass() {
        let fs = 48_000.0;
        let c = SvfCoefs::new(1000.0, std::f32::consts::FRAC_1_SQRT_2, fs);
        let mut s = Svf::default();
        assert!((gain_at(50.0, fs, |x| s.lp(x, &c)) - 1.0).abs() < 0.01);
        s.clear();
        assert!(gain_at(10_000.0, fs, |x| s.lp(x, &c)) < 0.02);
        s.clear();
        assert!(gain_at(50.0, fs, |x| s.hp(x, &c)) < 0.01);
        s.clear();
        assert!((gain_at(10_000.0, fs, |x| s.hp(x, &c)) - 1.0).abs() < 0.02);
        let r = SvfCoefs::new(440.0, 40.0, fs);
        s.clear();
        let peak = gain_at(440.0, fs, |x| s.bp_unity(x, &r));
        assert!((peak - 1.0).abs() < 0.05, "{peak}");
        s.clear();
        assert!(gain_at(880.0, fs, |x| s.bp_unity(x, &r)) < 0.05);
    }

    #[test]
    fn filters_survive_extreme_cutoffs() {
        for fs in [22_050.0f32, 48_000.0, 384_000.0] {
            for fc in [0.0f32, 1.0, 20_000.0, 1.0e9, f32::NAN] {
                let c = SvfCoefs::new(fc, std::f32::consts::FRAC_1_SQRT_2, fs);
                let g = one_pole_coef(fc, fs);
                let mut s = Svf::default();
                let mut o = OnePole::default();
                let mut rng = Rng::new(5);
                for _ in 0..2000 {
                    let x = rng.bipolar();
                    assert!(s.lp(x, &c).abs() < 8.0);
                    // Above a quarter of the sample rate the pole is negative, so
                    // the step response rings; it stays well bounded.
                    assert!(o.lp(x, g).abs() <= 2.0);
                }
            }
        }
    }
}
