//! Wet-side spectral layer: a stereo STFT that either *smears* the live wet
//! signal (magnitudes follow the input with a per-band time constant) or
//! *freezes* it (magnitudes held, phases keep advancing at the measured
//! per-bin rate).
//!
//! The layer sits outside the recursive tank, so its cost is bounded by one
//! forward and one inverse transform per channel per hop and it can never
//! feed energy back. A frozen spectrum has fixed magnitudes: it sounds
//! indefinitely at a stable level without any feedback gain.
//!
//! Phase handling uses unit phasors instead of angles: the per-hop advance
//! of a bin is `X[k] * conj(X_prev[k])` normalized, which is exactly the
//! measured phase increment over one hop (no unwrapping needed because
//! synthesis uses the same hop). A frozen sinusoid therefore keeps its pitch
//! instead of buzzing at the frame rate.
//!
//! Phases are *locked to spectral peaks*: every bin is assigned to the
//! nearest magnitude peak and rotates (and diffuses) exactly like that peak.
//! Relative phases inside a peak's lobe therefore never change, so a held
//! partial keeps its level forever instead of slowly cancelling itself, and
//! phase diffusion (blur) becomes a gentle random frequency wander of whole
//! partials rather than a loss of level.

use super::filters::BAND_EDGES_HZ;
use super::util::Rng;
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

type C = Complex<f32>;

/// Mean-square level above which an armed freeze starts listening (about
/// -70 dBFS).
pub const ARMED_THRESHOLD_MS: f32 = 1.0e-7;
/// Once an armed freeze hears sound it captures at the first frame whose
/// energy has stopped rising (the body of the sound, not its first
/// milliseconds), or after this many frames at the latest.
pub const ARMED_MAX_WAIT_FRAMES: u32 = 64;

/// Capture state of the spectral layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreezeState {
    /// Tracking the live wet signal.
    Live,
    /// Freeze is on but nothing is held: waits for the first non-silent wet
    /// frame (state after a reset or a session reload with Freeze saved on).
    Armed,
    /// A rising edge was seen: the next completed frame is captured as is,
    /// silence included.
    Capturing,
    /// Holding a captured spectrum.
    Frozen,
}

/// Control-rate settings.
#[derive(Clone, Copy, Debug)]
pub struct SpectralCtl {
    /// Per-band magnitude retention per hop (`0` follows instantly, values
    /// near `1` smear for seconds). Order: low, low-mid, high-mid, high.
    pub retain: [f32; 4],
    /// Phase diffusion per hop, `0..=0.5`.
    pub jitter: f32,
}

impl Default for SpectralCtl {
    fn default() -> Self {
        SpectralCtl { retain: [0.5; 4], jitter: 0.0 }
    }
}

struct Channel {
    input: Box<[f32]>,
    ola: Box<[f32]>,
    mag: Box<[f32]>,
    z: Box<[C]>,
    rot: Box<[C]>,
    prev: Box<[C]>,
    /// Index of the peak bin each bin is locked to.
    region: Box<[u16]>,
}

impl Channel {
    fn new(n: usize) -> Self {
        let bins = n / 2 + 1;
        let mut c = Channel {
            input: vec![0.0; n].into_boxed_slice(),
            ola: vec![0.0; n].into_boxed_slice(),
            mag: vec![0.0; bins].into_boxed_slice(),
            z: vec![C::new(1.0, 0.0); bins].into_boxed_slice(),
            rot: vec![C::new(1.0, 0.0); bins].into_boxed_slice(),
            prev: vec![C::new(0.0, 0.0); bins].into_boxed_slice(),
            region: (0..bins).map(|k| k as u16).collect(),
        };
        c.clear();
        c
    }

    fn clear(&mut self) {
        self.input.fill(0.0);
        self.ola.fill(0.0);
        self.mag.fill(0.0);
        self.prev.fill(C::new(0.0, 0.0));
        for (k, (z, r)) in self.z.iter_mut().zip(self.rot.iter_mut()).enumerate() {
            *z = C::new(1.0, 0.0);
            *r = default_rot(k);
        }
        for (k, r) in self.region.iter_mut().enumerate() {
            *r = k as u16;
        }
    }
}

/// Assigns every bin to its nearest magnitude peak: regions are split at the
/// minimum between two neighbouring peaks. One pass, no allocation.
fn assign_regions(mag: &[f32], region: &mut [u16]) {
    let n = mag.len();
    let mut peak: Option<usize> = None;
    let mut start = 0usize;
    let mut valley = 0usize;
    for k in 0..n {
        let left = if k > 0 { mag[k - 1] } else { -1.0 };
        let right = if k + 1 < n { mag[k + 1] } else { -1.0 };
        let is_peak = mag[k] > 0.0 && mag[k] >= left && mag[k] > right;
        if let Some(q) = peak {
            if mag[k] < mag[valley] {
                valley = k;
            }
            if is_peak {
                for r in region[start..valley].iter_mut() {
                    *r = q as u16;
                }
                start = valley;
                peak = Some(k);
                valley = k;
            }
        } else if is_peak {
            peak = Some(k);
            valley = k;
        }
    }
    match peak {
        Some(q) => {
            for r in region[start..].iter_mut() {
                *r = q as u16;
            }
        }
        None => {
            for (k, r) in region.iter_mut().enumerate() {
                *r = k as u16;
            }
        }
    }
}

/// Nominal per-hop advance of bin `k` for a hop of a quarter frame.
#[inline]
fn default_rot(k: usize) -> C {
    match k & 3 {
        0 => C::new(1.0, 0.0),
        1 => C::new(0.0, 1.0),
        2 => C::new(-1.0, 0.0),
        _ => C::new(0.0, -1.0),
    }
}

/// The spectral layer.
pub struct Spectral {
    n: usize,
    hop: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    window: Box<[f32]>,
    band_of_bin: Box<[u8]>,
    time: Box<[f32]>,
    spec: Box<[C]>,
    scratch_f: Box<[C]>,
    scratch_i: Box<[C]>,
    /// Per-peak phase diffusion of the current hop.
    jit: Box<[f32]>,
    ch: [Channel; 2],
    pos: usize,
    hop_count: usize,
    state: FreezeState,
    rng: Rng,
    frames: u64,
    captures: u64,
    /// Per-channel capture request and hold flags. The two channels run
    /// their frames half a hop apart (see `process`).
    ch_capture: [bool; 2],
    ch_frozen: [bool; 2],
    armed_prev: f32,
    armed_wait: u32,
}

impl std::fmt::Debug for Spectral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spectral").field("n", &self.n).field("hop", &self.hop).field("state", &self.state).finish()
    }
}

/// Frame length used at `sample_rate` (2048 at 44.1/48 kHz, scaled by
/// powers of two so time and frequency resolution stay comparable).
pub fn frame_len(sample_rate: f32) -> usize {
    if sample_rate <= 50_000.0 {
        2048
    } else if sample_rate <= 100_000.0 {
        4096
    } else if sample_rate <= 200_000.0 {
        8192
    } else {
        16_384
    }
}

impl Spectral {
    /// Plans transforms and allocates every buffer. Call off the audio
    /// thread only.
    pub fn new(sample_rate: f32, seed: u64) -> Self {
        let n = frame_len(sample_rate);
        let hop = n / 4;
        let bins = n / 2 + 1;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let window: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect();
        let band_of_bin: Vec<u8> = (0..bins)
            .map(|k| {
                let f = k as f32 * sample_rate / n as f32;
                if f < BAND_EDGES_HZ[0] {
                    0
                } else if f < BAND_EDGES_HZ[1] {
                    1
                } else if f < BAND_EDGES_HZ[2] {
                    2
                } else {
                    3
                }
            })
            .collect();
        let scratch_f = vec![C::new(0.0, 0.0); fft.get_scratch_len()].into_boxed_slice();
        let scratch_i = vec![C::new(0.0, 0.0); ifft.get_scratch_len()].into_boxed_slice();
        Spectral {
            n,
            hop,
            fft,
            ifft,
            window: window.into_boxed_slice(),
            band_of_bin: band_of_bin.into_boxed_slice(),
            time: vec![0.0; n].into_boxed_slice(),
            spec: vec![C::new(0.0, 0.0); bins].into_boxed_slice(),
            scratch_f,
            scratch_i,
            jit: vec![0.0; bins].into_boxed_slice(),
            ch: [Channel::new(n), Channel::new(n)],
            pos: 0,
            hop_count: 0,
            state: FreezeState::Live,
            rng: Rng::new(seed),
            frames: 0,
            captures: 0,
            armed_prev: 0.0,
            armed_wait: 0,
            ch_capture: [false; 2],
            ch_frozen: [false; 2],
        }
    }

    /// Frame length in samples.
    pub fn frame(&self) -> usize {
        self.n
    }

    /// Hop in samples.
    pub fn hop(&self) -> usize {
        self.hop
    }

    /// Approximate heap bytes held.
    pub fn bytes(&self) -> usize {
        let bins = self.n / 2 + 1;
        let per_ch = self.n * 8 + bins * (4 + 3 * 8);
        2 * per_ch + self.n * 8 + bins * 9 + (self.scratch_f.len() + self.scratch_i.len()) * 8
    }

    pub fn state(&self) -> FreezeState {
        self.state
    }

    /// Completed analysis frames since construction or `clear`.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Number of captures performed (diagnostic; proves an edge captures
    /// exactly once).
    pub fn captures(&self) -> u64 {
        self.captures
    }

    /// Rising edge: capture the next completed frame, whatever it holds.
    pub fn request_capture(&mut self) {
        self.state = FreezeState::Capturing;
    }

    /// Freeze is on but there is nothing to hold yet: capture the first
    /// non-silent frame.
    pub fn arm(&mut self) {
        self.state = FreezeState::Armed;
        self.armed_prev = 0.0;
        self.armed_wait = 0;
        self.ch_capture = [false; 2];
        self.ch_frozen = [false; 2];
    }

    /// Back to live tracking. The held spectrum decays with the smear time.
    pub fn release(&mut self) {
        self.state = FreezeState::Live;
        self.ch_capture = [false; 2];
        self.ch_frozen = [false; 2];
    }

    /// Silences every buffer and forgets any held spectrum. Keeps the
    /// current freeze state, except that `Frozen` becomes `Armed` (there is
    /// nothing left to hold).
    pub fn clear(&mut self) {
        for c in self.ch.iter_mut() {
            c.clear();
        }
        self.pos = 0;
        self.hop_count = 0;
        self.frames = 0;
        self.armed_prev = 0.0;
        self.armed_wait = 0;
        self.ch_capture = [false; 2];
        self.ch_frozen = [false; 2];
        if matches!(self.state, FreezeState::Frozen | FreezeState::Capturing) {
            self.state = FreezeState::Armed;
        }
    }

    /// Reseeds the phase-diffusion generator for future hops.
    pub fn reseed(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
    }

    /// Feeds one stereo wet sample and returns one sample of the layer.
    #[inline]
    pub fn process(&mut self, l: f32, r: f32, ctl: &SpectralCtl) -> (f32, f32) {
        let p = self.pos;
        self.ch[0].input[p] = l;
        self.ch[1].input[p] = r;
        let out = (self.ch[0].ola[p], self.ch[1].ola[p]);
        self.ch[0].ola[p] = 0.0;
        self.ch[1].ola[p] = 0.0;
        self.pos = if p + 1 == self.n { 0 } else { p + 1 };
        self.hop_count += 1;
        // The two channels run their frames half a hop apart, so the cost of
        // a frame (two transforms and the per-bin work) is never paid for
        // both channels inside the same small host block.
        if self.hop_count == self.hop {
            self.hop_count = 0;
            self.decide();
            self.channel_step(0, ctl);
            self.frames += 1;
        } else if self.hop_count == self.hop / 2 {
            self.channel_step(1, ctl);
        }
        out
    }

    /// Decides, once per hop, whether the coming frames capture. Both
    /// channels then capture at their next frame.
    fn decide(&mut self) {
        let n = self.n;
        let capture = match self.state {
            FreezeState::Capturing => true,
            FreezeState::Armed => {
                let mut e = 0.0f32;
                for c in self.ch.iter() {
                    for v in c.input.iter() {
                        e += v * v;
                    }
                }
                let e = e / (2 * n) as f32;
                if e > ARMED_THRESHOLD_MS {
                    // Sound has arrived: take the first frame whose energy
                    // has stopped rising, or give up waiting.
                    self.armed_wait += 1;
                    let settled = self.armed_wait > 1 && e <= self.armed_prev * 1.02;
                    self.armed_prev = e;
                    settled || self.armed_wait >= ARMED_MAX_WAIT_FRAMES
                } else {
                    self.armed_prev = 0.0;
                    self.armed_wait = 0;
                    false
                }
            }
            _ => false,
        };
        if capture {
            self.ch_capture = [true; 2];
            self.state = FreezeState::Frozen;
            self.captures += 1;
        }
    }

    /// One analysis/synthesis frame of one channel.
    fn channel_step(&mut self, index: usize, ctl: &SpectralCtl) {
        let n = self.n;
        let pos = self.pos; // oldest sample
        let bins = n / 2 + 1;
        let capture = self.ch_capture[index];
        let frozen = self.ch_frozen[index] && !capture;
        let jitter = if ctl.jitter.is_finite() { ctl.jitter.clamp(0.0, 0.5) } else { 0.0 };
        let mut retain = [0.0f32; 4];
        for (dst, src) in retain.iter_mut().zip(ctl.retain.iter()) {
            *dst = if src.is_finite() { src.clamp(0.0, 0.99995) } else { 0.0 };
        }

        let scale = 1.0 / (n as f32 * 1.5);
        {
            let c = &mut self.ch[index];
            // Analysis.
            let (head, tail) = c.input.split_at(pos);
            let split = tail.len();
            for (i, v) in tail.iter().enumerate() {
                self.time[i] = v * self.window[i];
            }
            for (i, v) in head.iter().enumerate() {
                self.time[split + i] = v * self.window[split + i];
            }
            // Lengths are fixed at construction, so this cannot fail.
            let _ = self.fft.process_with_scratch(&mut self.time, &mut self.spec, &mut self.scratch_f);

            if capture {
                for k in 0..bins {
                    let x = self.spec[k];
                    let m = (x.re * x.re + x.im * x.im).sqrt();
                    c.mag[k] = m;
                    c.z[k] = if m > 1.0e-12 { C::new(x.re / m, x.im / m) } else { C::new(1.0, 0.0) };
                    let pr = c.prev[k];
                    let d = C::new(x.re * pr.re + x.im * pr.im, x.im * pr.re - x.re * pr.im);
                    let dm = (d.re * d.re + d.im * d.im).sqrt();
                    c.rot[k] = if dm > 1.0e-18 { C::new(d.re / dm, d.im / dm) } else { default_rot(k) };
                }
            } else if !frozen {
                for k in 0..bins {
                    let x = self.spec[k];
                    let m = (x.re * x.re + x.im * x.im).sqrt();
                    let keep = retain[self.band_of_bin[k] as usize];
                    c.mag[k] = m + (c.mag[k] - m) * keep;
                    let pr = c.prev[k];
                    let d = C::new(x.re * pr.re + x.im * pr.im, x.im * pr.re - x.re * pr.im);
                    let dm = (d.re * d.re + d.im * d.im).sqrt();
                    if dm > 1.0e-14 {
                        c.rot[k] = C::new(d.re / dm, d.im / dm);
                    }
                }
            }
            c.prev.copy_from_slice(&self.spec);

            // Lock every bin to its spectral peak. A held spectrum keeps the
            // map from its capture; the live layer follows the smeared
            // magnitudes.
            if capture || !frozen {
                assign_regions(&c.mag, &mut c.region);
            }
            if jitter > 0.0 {
                for k in 0..bins {
                    if c.region[k] as usize == k {
                        self.jit[k] = jitter * self.rng.bipolar();
                    }
                }
            }

            // Synthesis from held or smeared magnitudes and running phasors.
            // Pass 1: emit this frame and advance the peak bins.
            for k in 0..bins {
                let z = c.z[k];
                let m = c.mag[k];
                self.spec[k] = C::new(z.re * m, z.im * m);
                if c.region[k] as usize != k {
                    continue;
                }
                let r = c.rot[k];
                let mut re = z.re * r.re - z.im * r.im;
                let mut im = z.re * r.im + z.im * r.re;
                if jitter > 0.0 {
                    let d = self.jit[k];
                    let (a, b) = (re - im * d, im + re * d);
                    re = a;
                    im = b;
                }
                let s = 1.5 - 0.5 * (re * re + im * im);
                c.z[k] = C::new(re * s, im * s);
            }
            // Pass 2: every other bin follows its peak. While tracking live
            // input it takes the relative phase measured in this frame (so a
            // partial's lobe stays coherent); a held spectrum, or a bin the
            // input no longer excites, keeps its relative phase by rotating
            // exactly like its peak.
            let live = !frozen && !capture;
            for k in 0..bins {
                let p = c.region[k] as usize;
                if p == k {
                    continue;
                }
                let zp = c.z[p];
                let mut done = false;
                if live {
                    let (x, xp) = (c.prev[k], c.prev[p]);
                    let d = C::new(x.re * xp.re + x.im * xp.im, x.im * xp.re - x.re * xp.im);
                    let dm = (d.re * d.re + d.im * d.im).sqrt();
                    if dm > 1.0e-14 {
                        let rel = C::new(d.re / dm, d.im / dm);
                        c.z[k] = C::new(zp.re * rel.re - zp.im * rel.im, zp.re * rel.im + zp.im * rel.re);
                        done = true;
                    }
                }
                if !done {
                    let z = c.z[k];
                    let r = c.rot[p];
                    let mut re = z.re * r.re - z.im * r.im;
                    let mut im = z.re * r.im + z.im * r.re;
                    if jitter > 0.0 {
                        let d = self.jit[p];
                        let (a, b) = (re - im * d, im + re * d);
                        re = a;
                        im = b;
                    }
                    let s = 1.5 - 0.5 * (re * re + im * im);
                    c.z[k] = C::new(re * s, im * s);
                }
            }
            self.spec[0].im = 0.0;
            self.spec[bins - 1].im = 0.0;
            let _ = self.ifft.process_with_scratch(&mut self.spec, &mut self.time, &mut self.scratch_i);

            let (head, tail) = c.ola.split_at_mut(pos);
            for (i, o) in tail.iter_mut().enumerate() {
                *o += self.time[i] * self.window[i] * scale;
            }
            for (i, o) in head.iter_mut().enumerate() {
                *o += self.time[split + i] * self.window[split + i] * scale;
            }
        }
        if capture {
            self.ch_capture[index] = false;
            self.ch_frozen[index] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| (v * v) as f64).sum::<f64>() / x.len() as f64).sqrt() as f32
    }

    fn zero_cross_hz(x: &[f32], fs: f32) -> f32 {
        let n = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        n as f32 * fs / x.len() as f32
    }

    #[test]
    fn regions_split_at_the_valley_between_peaks() {
        let mag = [0.1f32, 0.5, 1.0, 0.4, 0.05, 0.3, 0.9, 0.2, 0.1, 0.0];
        let mut region = [0u16; 10];
        assign_regions(&mag, &mut region);
        assert_eq!(region, [2, 2, 2, 2, 6, 6, 6, 6, 6, 6]);
        let mut flat = [7u16; 4];
        assign_regions(&[0.0; 4], &mut flat);
        assert_eq!(flat, [0, 1, 2, 3]);
        let mut one = [9u16; 5];
        assign_regions(&[0.0, 0.0, 1.0, 0.0, 0.0], &mut one);
        assert_eq!(one, [2; 5]);
    }

    #[test]
    fn frame_sizes_scale_with_rate() {
        assert_eq!(frame_len(44_100.0), 2048);
        assert_eq!(frame_len(48_000.0), 2048);
        assert_eq!(frame_len(96_000.0), 4096);
        assert_eq!(frame_len(192_000.0), 8192);
        assert_eq!(frame_len(384_000.0), 16_384);
        let s = Spectral::new(48_000.0, 0);
        assert_eq!((s.frame(), s.hop()), (2048, 512));
    }

    #[test]
    fn freeze_holds_pitch_and_level_then_ignores_new_input() {
        let fs = 48_000.0;
        let mut s = Spectral::new(fs, 1);
        let ctl = SpectralCtl { retain: [0.5; 4], jitter: 0.0 };
        let tone = |n: usize, f: f32| 0.5 * (2.0 * PI * f * n as f32 / fs).sin();
        for n in 0..24_000 {
            s.process(tone(n, 660.0), tone(n, 660.0), &ctl);
        }
        s.request_capture();
        assert_eq!(s.state(), FreezeState::Capturing);
        let mut waited = 0;
        while s.state() != FreezeState::Frozen {
            let n = 24_000 + waited;
            s.process(tone(n, 660.0), tone(n, 660.0), &ctl);
            waited += 1;
            assert!(waited <= s.hop(), "capture took longer than one hop");
        }
        assert_eq!(s.captures(), 1);
        // Feed a loud unrelated tone for 20 s: the held layer must not move.
        let mut early = Vec::new();
        let mut late = Vec::new();
        let total = 20 * 48_000;
        for n in 0..total {
            let (l, r) = s.process(tone(n, 1234.0), -tone(n, 1234.0), &ctl);
            assert!(l.is_finite() && r.is_finite());
            if (8192..8192 + 48_000).contains(&n) {
                early.push(l);
            }
            if n >= total - 48_000 {
                late.push(l);
            }
        }
        let (a, b) = (rms(&early), rms(&late));
        assert!(a > 0.2 && a < 0.5, "frozen level {a}");
        assert!((20.0 * (b / a).log10()).abs() < 1.0, "{a} {b}");
        let f = zero_cross_hz(&late, fs);
        assert!((1200.0 * (f / 660.0).log2()).abs() < 20.0, "{f}");
        assert_eq!(s.captures(), 1);
    }

    #[test]
    fn frozen_level_is_stable_under_phase_diffusion() {
        let fs = 48_000.0;
        let mut s = Spectral::new(fs, 3);
        let ctl = SpectralCtl { retain: [0.5; 4], jitter: 0.32 };
        let mut rng = Rng::new(9);
        let sig = |n: usize, rng: &mut Rng| {
            0.3 * (2.0 * PI * 440.0 * n as f32 / fs).sin() + 0.2 * (2.0 * PI * 1870.0 * n as f32 / fs).sin() + 0.05 * rng.bipolar()
        };
        for n in 0..24_000 {
            let x = sig(n, &mut rng);
            s.process(x, x, &ctl);
        }
        s.request_capture();
        let mut levels = Vec::new();
        let mut acc = Vec::new();
        for _ in 0..(40 * 48_000) {
            let (l, _) = s.process(0.0, 0.0, &ctl);
            acc.push(l);
            if acc.len() == 48_000 {
                levels.push(rms(&acc));
                acc.clear();
            }
        }
        let reference = levels[2];
        for (i, l) in levels.iter().enumerate().skip(2) {
            let d = 20.0 * (l / reference).log10();
            assert!(d.abs() < 1.5, "second {i}: {d:+.2} dB");
        }
    }

    #[test]
    fn capture_on_silence_holds_silence_and_armed_waits_for_sound() {
        let fs = 48_000.0;
        let ctl = SpectralCtl::default();
        let mut s = Spectral::new(fs, 1);
        s.request_capture();
        for _ in 0..4096 {
            s.process(0.0, 0.0, &ctl);
        }
        assert_eq!(s.state(), FreezeState::Frozen);
        for n in 0..48_000 {
            let (l, r) = s.process((n as f32 * 0.1).sin(), 0.3, &ctl);
            assert_eq!((l, r), (0.0, 0.0));
        }

        let mut s = Spectral::new(fs, 1);
        s.arm();
        for _ in 0..48_000 {
            let (l, r) = s.process(0.0, 0.0, &ctl);
            assert_eq!((l, r), (0.0, 0.0));
        }
        assert_eq!(s.state(), FreezeState::Armed);
        for n in 0..8192 {
            s.process(0.4 * (n as f32 * 0.05).sin(), 0.0, &ctl);
        }
        assert_eq!(s.state(), FreezeState::Frozen);
        assert_eq!(s.captures(), 1);
    }

    #[test]
    fn release_decays_and_clear_silences_and_rearms() {
        let fs = 48_000.0;
        let ctl = SpectralCtl { retain: [0.6; 4], jitter: 0.1 };
        let mut s = Spectral::new(fs, 1);
        for n in 0..24_000 {
            s.process((n as f32 * 0.07).sin(), (n as f32 * 0.05).sin(), &ctl);
        }
        s.request_capture();
        for n in 0..4096 {
            s.process((n as f32 * 0.07).sin(), (n as f32 * 0.05).sin(), &ctl);
        }
        assert_eq!(s.state(), FreezeState::Frozen);
        s.release();
        let mut tail = 0.0f32;
        for n in 0..96_000 {
            let (l, _) = s.process(0.0, 0.0, &ctl);
            if n > 72_000 {
                tail = tail.max(l.abs());
            }
        }
        assert!(tail < 1.0e-4, "{tail}");

        s.request_capture();
        for n in 0..4096 {
            s.process((n as f32 * 0.07).sin(), 0.0, &ctl);
        }
        assert_eq!(s.state(), FreezeState::Frozen);
        s.clear();
        assert_eq!(s.state(), FreezeState::Armed);
        for _ in 0..8192 {
            assert_eq!(s.process(0.0, 0.0, &ctl), (0.0, 0.0));
        }
    }

    #[test]
    fn live_layer_follows_input_level_and_stereo() {
        let fs = 48_000.0;
        let ctl = SpectralCtl { retain: [0.3; 4], jitter: 0.0 };
        let mut s = Spectral::new(fs, 1);
        let mut l = Vec::new();
        let mut r = Vec::new();
        for n in 0..96_000 {
            let x = 0.5 * (2.0 * PI * 440.0 * n as f32 / fs).sin();
            let (a, b) = s.process(x, 0.0, &ctl);
            if n > 48_000 {
                l.push(a);
                r.push(b);
            }
        }
        let level = rms(&l);
        assert!((20.0 * (level / 0.3536).log10()).abs() < 1.5, "{level}");
        assert!(rms(&r) < 1.0e-4);
    }

    #[test]
    fn hostile_control_is_sanitized() {
        let mut s = Spectral::new(48_000.0, 1);
        let ctl = SpectralCtl { retain: [f32::NAN, 5.0, -3.0, f32::INFINITY], jitter: f32::NAN };
        for n in 0..20_000 {
            let (l, r) = s.process((n as f32 * 0.3).sin(), 1.0, &ctl);
            assert!(l.is_finite() && r.is_finite() && l.abs() < 8.0 && r.abs() < 8.0);
        }
    }
}
