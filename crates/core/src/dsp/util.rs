//! Small allocation-free helpers shared by the DSP blocks.

use std::f32::consts::PI;

/// Deterministic 64-bit generator (SplitMix64). Cheap, seedable, no global
/// state and no wall-clock entropy.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    #[inline]
    pub fn uniform(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in `[-1, 1)`.
    #[inline]
    pub fn bipolar(&mut self) -> f32 {
        self.uniform() * 2.0 - 1.0
    }
}

/// Smooth random signal: cosine-interpolated value noise in `[-1, 1]`.
/// Advanced at control rate; never jumps.
#[derive(Clone, Debug)]
pub struct SmoothNoise {
    a: f32,
    b: f32,
    phase: f32,
    rng: Rng,
}

impl SmoothNoise {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let a = rng.bipolar();
        let b = rng.bipolar();
        SmoothNoise { a, b, phase: 0.0, rng }
    }

    /// Replaces the generator for future segments; the current segment keeps
    /// interpolating so the output stays continuous.
    pub fn reseed(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
    }

    /// Advances by `inc` segments (clamped to one segment per call).
    #[inline]
    pub fn next(&mut self, inc: f32) -> f32 {
        self.phase += inc.clamp(0.0, 1.0);
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            self.a = self.b;
            self.b = self.rng.bipolar();
        }
        let t = 0.5 - 0.5 * (PI * self.phase).cos();
        self.a + (self.b - self.a) * t
    }
}

/// Linear per-sample ramp that lands exactly on its target.
#[derive(Clone, Copy, Debug)]
pub struct Ramp {
    cur: f32,
    target: f32,
    step: f32,
    left: u32,
    len: u32,
}

impl Ramp {
    pub fn new(value: f32, len_samples: u32) -> Self {
        Ramp { cur: value, target: value, step: 0.0, left: 0, len: len_samples.max(1) }
    }

    #[inline]
    pub fn set(&mut self, target: f32) {
        if target != self.target {
            self.target = target;
            self.left = self.len;
            self.step = (target - self.cur) / self.len as f32;
        }
    }

    /// Jumps to `value` with no ramp.
    #[inline]
    pub fn snap(&mut self, value: f32) {
        self.cur = value;
        self.target = value;
        self.left = 0;
        self.step = 0.0;
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            if self.left == 0 {
                self.cur = self.target;
            } else {
                self.cur += self.step;
            }
        }
        self.cur
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.cur
    }

    #[inline]
    pub fn target(&self) -> f32 {
        self.target
    }

    #[inline]
    pub fn is_settled(&self) -> bool {
        self.left == 0
    }
}

/// Control-rate smoother: one-pole approach with a minimum step, so it
/// reaches its target exactly and in bounded time ("settled" is a real
/// state, not an asymptote).
#[derive(Clone, Copy, Debug)]
pub struct Slew {
    cur: f32,
    target: f32,
    coef: f32,
    min_step: f32,
}

impl Slew {
    /// `coef` is the per-tick blend factor in `(0, 1]`; `min_step` is the
    /// smallest change per tick (in the value's own units).
    pub fn new(value: f32, coef: f32, min_step: f32) -> Self {
        Slew { cur: value, target: value, coef: coef.clamp(1e-6, 1.0), min_step: min_step.max(1.0e-9) }
    }

    #[inline]
    pub fn set(&mut self, target: f32) {
        self.target = target;
    }

    #[inline]
    pub fn snap(&mut self, value: f32) {
        self.cur = value;
        self.target = value;
    }

    /// Advances one control tick. Returns `true` while still moving.
    #[inline]
    pub fn tick(&mut self) -> bool {
        if self.cur == self.target {
            return false;
        }
        let d = self.target - self.cur;
        let step = d * self.coef;
        if d.abs() <= self.min_step {
            self.cur = self.target;
        } else if step.abs() < self.min_step {
            self.cur += self.min_step.copysign(d);
        } else {
            self.cur += step;
        }
        true
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.cur
    }

    #[inline]
    pub fn target(&self) -> f32 {
        self.target
    }
}

/// Per-tick coefficient for a one-pole smoother with time constant `ms`
/// evaluated every `tick` samples.
pub fn slew_coef(ms: f32, tick: usize, sample_rate: f32) -> f32 {
    if ms <= 0.0 {
        return 1.0;
    }
    let tau = ms * 0.001 * sample_rate / tick as f32;
    1.0 - (-1.0 / tau.max(1e-3)).exp()
}

/// Size of [`HannTable`] (plus one guard entry).
pub const HANN_SIZE: usize = 1024;

/// `sin^2(pi * p)` lookup with linear interpolation, `p` in `[0, 1]`.
#[derive(Clone, Debug)]
pub struct HannTable(Box<[f32]>);

impl Default for HannTable {
    fn default() -> Self {
        Self::new()
    }
}

impl HannTable {
    pub fn new() -> Self {
        let t: Vec<f32> = (0..=HANN_SIZE + 1)
            .map(|i| {
                let p = (i as f64 / HANN_SIZE as f64).min(1.0);
                let s = (std::f64::consts::PI * p).sin();
                (s * s) as f32
            })
            .collect();
        HannTable(t.into_boxed_slice())
    }

    #[inline]
    pub fn get(&self, p: f32) -> f32 {
        let x = p.clamp(0.0, 1.0) * HANN_SIZE as f32;
        let i = x as usize;
        let f = x - i as f32;
        let a = self.0[i];
        let b = self.0[i + 1];
        a + (b - a) * f
    }
}

/// Replaces NaN/Inf with zero.
#[inline]
pub fn finite_or_zero(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

/// Flushes denormal-range values to zero so decaying feedback paths never
/// enter slow subnormal arithmetic.
#[inline]
pub fn undenormal(x: f32) -> f32 {
    if x.abs() < 1.0e-20 {
        0.0
    } else {
        x
    }
}

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10.0f32.powf(db * 0.05)
}

#[inline]
pub fn gain_to_db(g: f32) -> f32 {
    20.0 * g.max(1.0e-12).log10()
}

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// MIDI note number to Hz (A4 = 69 = 440 Hz).
#[inline]
pub fn midi_to_hz(note: f32) -> f32 {
    440.0 * 2.0f32.powf((note - 69.0) / 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_deterministic_and_bounded() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let mut c = Rng::new(8);
        let mut differs = false;
        for _ in 0..1000 {
            let x = a.uniform();
            assert_eq!(x, b.uniform());
            assert!((0.0..1.0).contains(&x));
            differs |= x != c.uniform();
        }
        assert!(differs);
    }

    #[test]
    fn ramp_lands_exactly() {
        let mut r = Ramp::new(0.0, 7);
        r.set(1.0);
        let mut last = 0.0;
        for _ in 0..7 {
            let v = r.next();
            assert!(v >= last);
            last = v;
        }
        assert_eq!(last, 1.0);
        assert!(r.is_settled());
        r.set(0.0);
        for _ in 0..7 {
            r.next();
        }
        assert_eq!(r.value(), 0.0);
    }

    #[test]
    fn slew_settles_exactly() {
        let mut s = Slew::new(0.0, 0.2, 1.0e-4);
        s.set(1.0);
        let mut ticks = 0;
        while s.tick() {
            ticks += 1;
            assert!(ticks < 100, "settling must be bounded");
        }
        assert_eq!(s.value(), 1.0);
    }

    #[test]
    fn smooth_noise_is_continuous_and_bounded() {
        let mut n = SmoothNoise::new(3);
        let mut prev = n.next(0.0);
        for _ in 0..10_000 {
            let v = n.next(0.01);
            assert!((-1.0..=1.0).contains(&v));
            assert!((v - prev).abs() < 0.05);
            prev = v;
        }
    }

    #[test]
    fn hann_pairs_sum_to_one() {
        let h = HannTable::new();
        for i in 0..=200 {
            let p = i as f32 / 400.0;
            let s = h.get(p) + h.get(p + 0.5);
            assert!((s - 1.0).abs() < 1e-4, "{p} {s}");
        }
        assert_eq!(h.get(0.0), 0.0);
        assert!(h.get(1.0).abs() < 1e-6);
    }
}
