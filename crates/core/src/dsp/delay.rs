//! Power-of-two ring buffer with fractional reads.
//!
//! Delay convention: `read(1)` returns the most recently written sample.
//! All reads clamp to the allocated capacity, so no parameter combination
//! can index outside the buffer or read data that has not been written.

/// Preallocated delay ring. Never resized after construction.
#[derive(Clone, Debug)]
pub struct Ring {
    buf: Box<[f32]>,
    mask: usize,
    w: usize,
}

impl Ring {
    /// Allocates a ring able to delay by at least `max_delay` samples with
    /// interpolation guard room.
    pub fn new(max_delay: usize) -> Self {
        let len = (max_delay + 8).next_power_of_two();
        Ring {
            buf: vec![0.0; len].into_boxed_slice(),
            mask: len - 1,
            w: 0,
        }
    }

    /// Largest delay (in samples) that cubic reads may request.
    #[inline]
    pub fn max_delay(&self) -> usize {
        self.buf.len() - 4
    }

    /// Bytes of audio memory held.
    pub fn bytes(&self) -> usize {
        self.buf.len() * std::mem::size_of::<f32>()
    }

    /// Clears the contents. Bounded by the allocated length; no allocation.
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }

    #[inline]
    pub fn write(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w = (self.w + 1) & self.mask;
    }

    /// Integer-delay read (`delay >= 1`).
    #[inline]
    pub fn read(&self, delay: usize) -> f32 {
        let d = delay.clamp(1, self.buf.len() - 1);
        self.buf[self.w.wrapping_sub(d) & self.mask]
    }

    /// Linear-interpolated read.
    #[inline]
    pub fn read_linear(&self, delay: f64) -> f32 {
        // `max`/`min` (not `clamp`) so a NaN delay falls back to the minimum.
        let d = delay.max(1.0).min((self.buf.len() - 2) as f64);
        let di = d as usize;
        let fr = (d - di as f64) as f32;
        let i0 = self.w.wrapping_sub(di) & self.mask;
        let i1 = i0.wrapping_sub(1) & self.mask;
        let a = self.buf[i0];
        let b = self.buf[i1];
        a + (b - a) * fr
    }

    /// Third-order Lagrange read. The fractional position always lies in the
    /// central interval of the four taps, where the interpolator's magnitude
    /// response does not exceed unity, so it is safe inside feedback loops.
    #[inline]
    pub fn read_cubic(&self, delay: f64) -> f32 {
        let d = delay.max(2.0).min(self.max_delay() as f64);
        let di = d as usize;
        let fr = (d - di as f64) as f32;
        let i0 = self.w.wrapping_sub(di) & self.mask; // position 0
        let xm1 = self.buf[(i0 + 1) & self.mask]; // one sample newer
        let x0 = self.buf[i0];
        let x1 = self.buf[i0.wrapping_sub(1) & self.mask];
        let x2 = self.buf[i0.wrapping_sub(2) & self.mask];
        let f = fr;
        let fm1 = f - 1.0;
        let fm2 = f - 2.0;
        let fp1 = f + 1.0;
        let hm1 = -f * fm1 * fm2 * (1.0 / 6.0);
        let h0 = fp1 * fm1 * fm2 * 0.5;
        let h1 = -fp1 * f * fm2 * 0.5;
        let h2 = fp1 * f * fm1 * (1.0 / 6.0);
        xm1 * hm1 + x0 * h0 + x1 * h1 + x2 * h2
    }
}

/// Schroeder allpass with an integer delay and a variable coefficient.
#[derive(Clone, Debug)]
pub struct Allpass {
    ring: Ring,
    delay: usize,
}

impl Allpass {
    pub fn new(max_delay: usize) -> Self {
        Allpass {
            ring: Ring::new(max_delay.max(2)),
            delay: max_delay.max(1),
        }
    }

    /// Sets the delay length in samples (clamped to the allocation).
    pub fn set_delay(&mut self, delay: usize) {
        self.delay = delay.clamp(1, self.ring.max_delay());
    }

    pub fn delay(&self) -> usize {
        self.delay
    }

    pub fn clear(&mut self) {
        self.ring.clear();
    }

    pub fn bytes(&self) -> usize {
        self.ring.bytes()
    }

    /// `y[n] = -g x[n] + x[n-M] + g y[n-M]`, `|g| < 1`.
    #[inline]
    pub fn process(&mut self, x: f32, g: f32) -> f32 {
        let z = self.ring.read(self.delay);
        let w = x + g * z;
        self.ring.write(crate::dsp::util::undenormal(w));
        z - g * w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_delay_is_exact() {
        let mut r = Ring::new(100);
        for n in 0..300 {
            r.write(n as f32);
            assert_eq!(r.read(1), n as f32);
            if n >= 50 {
                assert_eq!(r.read(51), (n - 50) as f32);
                assert!((r.read_cubic(51.0) - (n - 50) as f32).abs() < 1e-3);
                assert!((r.read_linear(51.0) - (n - 50) as f32).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn fractional_reads_interpolate_a_ramp() {
        let mut r = Ring::new(64);
        for n in 0..200 {
            r.write(n as f32 * 0.5);
        }
        // Last written value is 99.5 at delay 1; a ramp is reproduced exactly
        // by both interpolators.
        for k in 0..40 {
            let d = 3.0 + k as f64 * 0.137;
            let expect = 99.5 - (d as f32 - 1.0) * 0.5;
            assert!((r.read_cubic(d) - expect).abs() < 1e-3, "{d}");
            assert!((r.read_linear(d) - expect).abs() < 1e-3, "{d}");
        }
    }

    #[test]
    fn reads_clamp_instead_of_wrapping_into_new_data() {
        let mut r = Ring::new(16);
        for n in 0..1000 {
            r.write(n as f32);
        }
        let far = r.read_cubic(1.0e12);
        assert!(far.is_finite());
        assert!(r.read(usize::MAX).is_finite());
        assert!(r.read_cubic(-5.0).is_finite());
        assert!(r.read_linear(f64::NAN).is_finite());
    }

    #[test]
    fn cubic_magnitude_never_exceeds_unity() {
        // Probe the interpolator's frequency response for several fractions.
        for k in 0..=20 {
            let fr = k as f32 / 20.0;
            let h = {
                let f = fr;
                [
                    -f * (f - 1.0) * (f - 2.0) / 6.0,
                    (f + 1.0) * (f - 1.0) * (f - 2.0) / 2.0,
                    -(f + 1.0) * f * (f - 2.0) / 2.0,
                    (f + 1.0) * f * (f - 1.0) / 6.0,
                ]
            };
            for w in 0..=256 {
                let om = std::f32::consts::PI * w as f32 / 256.0;
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (i, c) in h.iter().enumerate() {
                    re += c * (om * i as f32).cos();
                    im -= c * (om * i as f32).sin();
                }
                let mag = (re * re + im * im).sqrt();
                assert!(mag <= 1.0 + 1e-5, "fr={fr} w={w} mag={mag}");
            }
        }
    }

    #[test]
    fn allpass_preserves_energy() {
        let mut ap = Allpass::new(37);
        let mut e_in = 0.0f64;
        let mut e_out = 0.0f64;
        let mut rng = crate::dsp::util::Rng::new(1);
        for n in 0..40_000 {
            let x = if n < 4000 { rng.bipolar() } else { 0.0 };
            let y = ap.process(x, 0.6);
            e_in += (x * x) as f64;
            e_out += (y * y) as f64;
        }
        assert!((e_out / e_in - 1.0).abs() < 1e-3, "{}", e_out / e_in);
    }
}
