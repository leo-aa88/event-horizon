//! Offline measurement helpers shared by the acceptance tests and the
//! developer tools. Nothing here runs on the audio thread.

use crate::dsp::util::Rng;
use crate::engine::{Engine, PrepareSpec};
use crate::params::{ParamId, ParamValues};
use realfft::RealFftPlanner;

/// Root mean square.
pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt() as f32
}

/// Absolute peak.
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Linear gain to decibels (floored at -240 dB).
pub fn db(x: f32) -> f32 {
    20.0 * x.max(1.0e-12).log10()
}

/// `true` if every sample is finite.
pub fn all_finite(x: &[f32]) -> bool {
    x.iter().all(|v| v.is_finite())
}

/// Normalized cross-correlation at lag zero, in `[-1, 1]`.
pub fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (mut ab, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        ab += a[i] as f64 * b[i] as f64;
        aa += a[i] as f64 * a[i] as f64;
        bb += b[i] as f64 * b[i] as f64;
    }
    if aa <= 0.0 || bb <= 0.0 {
        0.0
    } else {
        (ab / (aa * bb).sqrt()) as f32
    }
}

/// Magnitude of a single frequency (Goertzel), normalized so a full-scale
/// sine of that frequency returns about `1.0`.
pub fn tone_level(x: &[f32], freq: f32, sample_rate: f32) -> f32 {
    let n = x.len();
    if n == 0 {
        return 0.0;
    }
    let w = 2.0 * std::f64::consts::PI * freq as f64 / sample_rate as f64;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        // Hann window to keep leakage from neighbours low.
        let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos();
        let ph = w * i as f64;
        re += *v as f64 * h * ph.cos();
        im -= *v as f64 * h * ph.sin();
    }
    (4.0 * (re * re + im * im).sqrt() / n as f64) as f32
}

/// Hann-windowed magnitude spectrum of the first power-of-two samples of
/// `x` (zero padded if shorter than 1024). Returns `(bin_hz, magnitudes)`.
pub fn spectrum(x: &[f32], sample_rate: f32) -> (f32, Vec<f32>) {
    let n = x.len().max(1024).next_power_of_two();
    let n = if n > x.len() && x.len() >= 1024 {
        n / 2
    } else {
        n
    };
    let mut buf = vec![0.0f32; n];
    let take = x.len().min(n);
    for i in 0..take {
        let h = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / take as f32).cos();
        buf[i] = x[i] * h;
    }
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n);
    let mut out = fft.make_output_vec();
    fft.process(&mut buf, &mut out).expect("fft lengths match");
    let scale = 4.0 / take as f32;
    (
        sample_rate / n as f32,
        out.iter().map(|c| c.norm() * scale).collect(),
    )
}

/// Frequency (Hz) of the strongest spectral peak inside `[lo, hi]`, refined
/// by parabolic interpolation, and its magnitude.
pub fn peak_in_band(x: &[f32], sample_rate: f32, lo: f32, hi: f32) -> (f32, f32) {
    let (bin, mag) = spectrum(x, sample_rate);
    let a = ((lo / bin).floor() as usize).max(1);
    let b = ((hi / bin).ceil() as usize).min(mag.len().saturating_sub(2));
    let mut best = a;
    for k in a..=b.max(a) {
        if mag[k] > mag[best] {
            best = k;
        }
    }
    let (l, c, r) = (
        mag[best - 1].max(1e-20).ln(),
        mag[best].max(1e-20).ln(),
        mag[best + 1].max(1e-20).ln(),
    );
    let denom = l - 2.0 * c + r;
    let off = if denom.abs() > 1e-12 {
        0.5 * (l - r) / denom
    } else {
        0.0
    };
    ((best as f32 + off.clamp(-0.5, 0.5)) * bin, mag[best])
}

/// Energy (sum of squared magnitudes) of the spectrum inside `[lo, hi]`.
pub fn band_energy(x: &[f32], sample_rate: f32, lo: f32, hi: f32) -> f32 {
    let (bin, mag) = spectrum(x, sample_rate);
    let a = (lo / bin).floor() as usize;
    let b = ((hi / bin).ceil() as usize).min(mag.len() - 1);
    mag[a.min(b)..=b].iter().map(|m| m * m).sum()
}

/// Spectral centroid in Hz.
pub fn centroid(x: &[f32], sample_rate: f32) -> f32 {
    band_centroid(x, sample_rate, 0.0, sample_rate * 0.5)
}

/// Power-weighted mean frequency inside `[lo, hi]`. For a tone produced by
/// an overlap-add pitch shifter (a tight cluster of sidebands around the
/// shifted frequency) this is the perceived pitch; the single strongest bin
/// can sit one sideband away from it.
pub fn band_centroid(x: &[f32], sample_rate: f32, lo: f32, hi: f32) -> f32 {
    let (bin, mag) = spectrum(x, sample_rate);
    let a = (lo / bin).ceil() as usize;
    let b = ((hi / bin).floor() as usize).min(mag.len() - 1);
    let (mut num, mut den) = (0.0f64, 0.0f64);
    for (k, m) in mag.iter().enumerate().take(b + 1).skip(a) {
        let p = (*m as f64) * (*m as f64);
        num += p * k as f64 * bin as f64;
        den += p;
    }
    if den > 0.0 {
        (num / den) as f32
    } else {
        0.0
    }
}

/// RT60 in seconds from Schroeder backward integration of an impulse
/// response, fitted between `-5 dB` and `-25 dB` (T20 extrapolated).
/// Returns `None` if the response never decays that far.
pub fn rt60(ir: &[f32], sample_rate: f32) -> Option<f32> {
    let mut edc = vec![0.0f64; ir.len()];
    let mut acc = 0.0f64;
    for i in (0..ir.len()).rev() {
        acc += ir[i] as f64 * ir[i] as f64;
        edc[i] = acc;
    }
    let total = edc.first().copied().unwrap_or(0.0);
    if total <= 0.0 {
        return None;
    }
    let level = |i: usize| 10.0 * (edc[i] / total).max(1e-30).log10();
    let t5 = (0..ir.len()).find(|&i| level(i) <= -5.0)?;
    let t25 = (t5..ir.len()).find(|&i| level(i) <= -25.0)?;
    if t25 <= t5 {
        return None;
    }
    // Least-squares line through the decay segment.
    let n = (t25 - t5) as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let step = ((t25 - t5) / 2000).max(1);
    let mut count = 0.0;
    for i in (t5..t25).step_by(step) {
        let x = i as f64 / sample_rate as f64;
        let y = level(i);
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
        count += 1.0;
    }
    let _ = n;
    let slope = (count * sxy - sx * sy) / (count * sxx - sx * sx);
    if slope >= 0.0 {
        return None;
    }
    Some((-60.0 / slope) as f32)
}

/// Stereo buffer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stereo {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
}

impl Stereo {
    pub fn silence(n: usize) -> Self {
        Stereo {
            l: vec![0.0; n],
            r: vec![0.0; n],
        }
    }

    pub fn len(&self) -> usize {
        self.l.len()
    }

    pub fn is_empty(&self) -> bool {
        self.l.is_empty()
    }

    /// Slice of both channels.
    pub fn slice(&self, range: std::ops::Range<usize>) -> Stereo {
        Stereo {
            l: self.l[range.clone()].to_vec(),
            r: self.r[range].to_vec(),
        }
    }

    pub fn peak(&self) -> f32 {
        peak(&self.l).max(peak(&self.r))
    }

    pub fn rms(&self) -> f32 {
        ((rms(&self.l).powi(2) + rms(&self.r).powi(2)) * 0.5).sqrt()
    }

    pub fn all_finite(&self) -> bool {
        all_finite(&self.l) && all_finite(&self.r)
    }

    /// Largest absolute sample difference to another buffer.
    pub fn max_diff(&self, other: &Stereo) -> f32 {
        let d = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b.iter())
                .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
        };
        d(&self.l, &other.l).max(d(&self.r, &other.r))
    }
}

/// A parameter change at an absolute sample position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedEvent {
    pub at: usize,
    pub id: ParamId,
    /// Normalized value.
    pub value: f64,
}

/// Renders `input` through `engine`, splitting the stream into blocks of the
/// given sizes (cycled) and applying each event at its exact sample.
/// Events must be sorted by `at`.
pub fn render_with(
    engine: &mut Engine,
    input: &Stereo,
    events: &[TimedEvent],
    blocks: &[usize],
) -> Stereo {
    let mut out = input.clone();
    let n = out.len();
    let mut pos = 0;
    let mut ev = 0;
    let mut b = 0;
    while pos < n {
        let block = blocks[b % blocks.len()].max(1).min(n - pos);
        b += 1;
        let end = pos + block;
        let mut cur = pos;
        while cur < end {
            while ev < events.len() && events[ev].at <= cur {
                engine.set_param(events[ev].id, events[ev].value);
                ev += 1;
            }
            let next = if ev < events.len() {
                events[ev].at.min(end)
            } else {
                end
            };
            let (l, r) = (&mut out.l[cur..next], &mut out.r[cur..next]);
            engine.process(l, r);
            cur = next;
        }
        pos = end;
    }
    out
}

/// Convenience: fresh engine at `sample_rate`, one block size, no events.
pub fn render(values: &ParamValues, sample_rate: f64, input: &Stereo) -> Stereo {
    let mut e = Engine::new(
        PrepareSpec {
            sample_rate,
            max_block: 1024,
        },
        values,
    )
    .expect("valid spec");
    render_with(&mut e, input, &[], &[256])
}

/// Unit impulse on the chosen channels followed by silence.
pub fn impulse(n: usize, left: f32, right: f32) -> Stereo {
    let mut s = Stereo::silence(n);
    if n > 0 {
        s.l[0] = left;
        s.r[0] = right;
    }
    s
}

/// Deterministic test signals (all peak-normalized to `level`).
pub mod signals {
    use super::*;
    use std::f32::consts::TAU;

    /// Sine burst with a short raised-cosine fade at both ends, then silence.
    pub fn sine_burst(
        freq: f32,
        sample_rate: f32,
        burst_s: f32,
        total_s: f32,
        level: f32,
    ) -> Stereo {
        let n = (total_s * sample_rate) as usize;
        let b = ((burst_s * sample_rate) as usize).min(n);
        let fade = ((0.005 * sample_rate) as usize).max(1);
        let mut s = Stereo::silence(n);
        for i in 0..b {
            let mut g = level;
            if i < fade {
                g *= 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / fade as f32).cos();
            }
            if b - i <= fade {
                g *= 0.5 - 0.5 * (std::f32::consts::PI * (b - i) as f32 / fade as f32).cos();
            }
            let v = g * (TAU * freq * i as f32 / sample_rate).sin();
            s.l[i] = v;
            s.r[i] = v;
        }
        s
    }

    /// Band-limited-ish sawtooth chord (naive saws through a one-pole
    /// low-pass), slightly different voicing per side, then silence.
    pub fn synth_chord(
        notes: &[f32],
        sample_rate: f32,
        hold_s: f32,
        total_s: f32,
        level: f32,
    ) -> Stereo {
        let n = (total_s * sample_rate) as usize;
        let hold = ((hold_s * sample_rate) as usize).min(n);
        let attack = (0.02 * sample_rate) as usize;
        let release = (0.15 * sample_rate) as usize;
        let mut s = Stereo::silence(n);
        let mut lp = [0.0f32; 2];
        let k = 1.0 - (-TAU * 3500.0 / sample_rate).exp();
        for i in 0..(hold + release).min(n) {
            let env = if i < attack {
                i as f32 / attack as f32
            } else if i < hold {
                1.0
            } else {
                1.0 - (i - hold) as f32 / release as f32
            };
            for (c, side) in lp.iter_mut().enumerate() {
                let mut v = 0.0;
                for (j, note) in notes.iter().enumerate() {
                    let f = 440.0
                        * 2.0f32.powf((note - 69.0) / 12.0)
                        * (1.0 + 0.0015 * (c as f32 - 0.5) * (j as f32 + 1.0));
                    let ph = (f * i as f32 / sample_rate).fract();
                    v += 2.0 * ph - 1.0;
                }
                v *= env / notes.len().max(1) as f32;
                *side += (v - *side) * k;
                if c == 0 {
                    s.l[i] = *side * level;
                } else {
                    s.r[i] = *side * level;
                }
            }
        }
        s
    }

    /// Decaying plucked tone (exponentially damped harmonics), mono.
    pub fn pluck(note: f32, sample_rate: f32, total_s: f32, level: f32) -> Stereo {
        let n = (total_s * sample_rate) as usize;
        let f = 440.0 * 2.0f32.powf((note - 69.0) / 12.0);
        let mut s = Stereo::silence(n);
        for i in 0..n.min((1.5 * sample_rate) as usize) {
            let t = i as f32 / sample_rate;
            let mut v = 0.0;
            for h in 1..=8 {
                v +=
                    (TAU * f * h as f32 * t).sin() * (-t * (3.0 + 2.5 * h as f32)).exp() / h as f32;
            }
            let v = v * level * 0.6 * (1.0 - (-t * 800.0).exp());
            s.l[i] = v;
            s.r[i] = v;
        }
        s
    }

    /// Short percussive transient: filtered noise burst with a fast decay.
    pub fn transient(sample_rate: f32, total_s: f32, level: f32, seed: u64) -> Stereo {
        let n = (total_s * sample_rate) as usize;
        let mut s = Stereo::silence(n);
        let mut rng = Rng::new(seed);
        for i in 0..n.min((0.08 * sample_rate) as usize) {
            let t = i as f32 / sample_rate;
            let env = (-t * 90.0).exp();
            s.l[i] = rng.bipolar() * env * level;
            s.r[i] = rng.bipolar() * env * level;
        }
        s
    }

    /// Stereo white noise for `burst_s`, then silence.
    pub fn noise_burst(
        sample_rate: f32,
        burst_s: f32,
        total_s: f32,
        level: f32,
        seed: u64,
    ) -> Stereo {
        let n = (total_s * sample_rate) as usize;
        let b = ((burst_s * sample_rate) as usize).min(n);
        let mut s = Stereo::silence(n);
        let mut rng = Rng::new(seed);
        for i in 0..b {
            s.l[i] = rng.bipolar() * level;
            s.r[i] = rng.bipolar() * level;
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rt60_of_a_known_exponential() {
        let fs = 48_000.0;
        let t60 = 1.5f32;
        let mut rng = Rng::new(1);
        let ir: Vec<f32> = (0..(fs as usize * 4))
            .map(|i| rng.bipolar() * 10.0f32.powf(-3.0 * i as f32 / (t60 * fs)))
            .collect();
        let got = rt60(&ir, fs).unwrap();
        assert!((got / t60 - 1.0).abs() < 0.05, "{got}");
        assert_eq!(rt60(&[0.0; 100], fs), None);
    }

    #[test]
    fn spectral_helpers_find_a_tone() {
        let fs = 48_000.0;
        let x: Vec<f32> = (0..32_768)
            .map(|i| 0.5 * (std::f32::consts::TAU * 1234.5 * i as f32 / fs).sin())
            .collect();
        let (f, m) = peak_in_band(&x, fs, 100.0, 10_000.0);
        assert!((f - 1234.5).abs() < 1.0, "{f}");
        assert!((m - 0.5).abs() < 0.05, "{m}");
        assert!((tone_level(&x, 1234.5, fs) - 0.5).abs() < 0.02);
        assert!(tone_level(&x, 3000.0, fs) < 1e-3);
        assert!((centroid(&x, fs) - 1234.5).abs() < 20.0);
    }
}
