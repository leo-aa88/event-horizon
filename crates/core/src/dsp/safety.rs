//! Protective gain stages. None of them is part of the sound design; they
//! exist so that no input or parameter combination can make the tank or the
//! wet output unbounded, and so that any reduction is reported, not hidden.

/// Soft bound applied to every tank write: identity below `KNEE`, then a
/// smooth saturation that can never exceed [`TANK_CEILING`].
pub const TANK_KNEE: f32 = 4.0;
pub const TANK_CEILING: f32 = 8.0;

#[inline]
pub fn tank_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= TANK_KNEE {
        x
    } else {
        let over = a - TANK_KNEE;
        let span = TANK_CEILING - TANK_KNEE;
        let y = TANK_KNEE + span * (over / (over + span));
        y.copysign(x)
    }
}

/// Loop energy limiter: tracks the mean square of the feedback vector and
/// returns a gain `<= 1` that pulls it back to the threshold. Fast attack,
/// slow recovery.
#[derive(Clone, Copy, Debug)]
pub struct LoopLimiter {
    env: f32,
    gain: f32,
    attack: f32,
    release: f32,
    recover: f32,
    threshold_sq: f32,
}

impl LoopLimiter {
    /// `threshold` is the per-line RMS above which reduction starts.
    pub fn new(sample_rate: f32, threshold: f32) -> Self {
        LoopLimiter {
            env: 0.0,
            gain: 1.0,
            attack: 1.0 - (-1.0 / (0.002 * sample_rate)).exp(),
            release: 1.0 - (-1.0 / (0.150 * sample_rate)).exp(),
            recover: 1.0 - (-1.0 / (0.300 * sample_rate)).exp(),
            threshold_sq: threshold * threshold,
        }
    }

    pub fn clear(&mut self) {
        self.env = 0.0;
        self.gain = 1.0;
    }

    /// `mean_sq` is the mean square of the current feedback vector.
    #[inline]
    pub fn process(&mut self, mean_sq: f32) -> f32 {
        let ms = if mean_sq.is_finite() { mean_sq } else { 1.0e12 };
        let c = if ms > self.env {
            self.attack
        } else {
            self.release
        };
        self.env += (ms - self.env) * c;
        let want = if self.env > self.threshold_sq {
            (self.threshold_sq / self.env).sqrt()
        } else {
            1.0
        };
        if want < self.gain {
            self.gain = want;
        } else {
            self.gain += (want - self.gain) * self.recover;
        }
        self.gain
    }

    /// Current gain (`1.0` means no reduction).
    #[inline]
    pub fn gain(&self) -> f32 {
        self.gain
    }
}

/// Wet output ceiling: instant-attack, smooth-release peak limiter. The
/// returned gain guarantees `|x * gain| <= ceiling` for the sample it was
/// computed from.
#[derive(Clone, Copy, Debug)]
pub struct WetLimiter {
    gain: f32,
    release: f32,
    ceiling: f32,
}

impl WetLimiter {
    pub fn new(sample_rate: f32, ceiling: f32) -> Self {
        WetLimiter {
            gain: 1.0,
            release: 1.0 - (-1.0 / (0.120 * sample_rate)).exp(),
            ceiling,
        }
    }

    pub fn clear(&mut self) {
        self.gain = 1.0;
    }

    #[inline]
    pub fn process(&mut self, peak: f32) -> f32 {
        self.gain += (1.0 - self.gain) * self.release;
        if peak * self.gain > self.ceiling {
            self.gain = self.ceiling / peak;
        }
        self.gain
    }

    #[inline]
    pub fn gain(&self) -> f32 {
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tank_clip_is_identity_below_knee_and_bounded_above() {
        for x in [-4.0f32, -1.0, 0.0, 0.5, 3.999, 4.0] {
            assert_eq!(tank_clip(x), x);
        }
        let mut prev = 4.0;
        for k in 1..2000 {
            let x = 4.0 + k as f32 * 10.0;
            let y = tank_clip(x);
            assert!(y >= prev && y < TANK_CEILING);
            assert_eq!(tank_clip(-x), -y);
            prev = y;
        }
        assert!(tank_clip(f32::MAX) <= TANK_CEILING);
        assert!(tank_clip(f32::INFINITY).is_nan() || tank_clip(f32::INFINITY) <= TANK_CEILING);
    }

    #[test]
    fn loop_limiter_reduces_and_recovers() {
        let fs = 48_000.0;
        let mut l = LoopLimiter::new(fs, 2.0);
        for _ in 0..48_000 {
            assert_eq!(l.process(1.0), 1.0);
        }
        let mut g = 1.0;
        for _ in 0..4800 {
            g = l.process(100.0);
        }
        assert!((g - 0.2).abs() < 0.02, "{g}");
        for _ in 0..(5 * 48_000) {
            g = l.process(0.0);
        }
        assert!(g > 0.999, "{g}");
        assert!(l.process(f32::NAN) < 1.0);
    }

    #[test]
    fn wet_limiter_never_lets_a_sample_over() {
        let mut l = WetLimiter::new(48_000.0, 0.98);
        let mut rng = crate::dsp::util::Rng::new(3);
        for n in 0..200_000 {
            let x = rng.bipolar() * if n % 5000 < 200 { 30.0 } else { 0.5 };
            let g = l.process(x.abs());
            assert!((x * g).abs() <= 0.98 + 1e-5);
            assert!(g > 0.0 && g <= 1.0);
        }
        for _ in 0..96_000 {
            l.process(0.1);
        }
        assert!(l.gain() > 0.999);
    }
}
