//! Bounded granular cloud over a causal history of two tank projections.
//!
//! * A fixed pool of [`MAX_GRAINS`] grains in total; when it is exhausted a
//!   new start is skipped and counted, never queued.
//! * Grains only read audio that has already been written ("reverse" plays
//!   buffered past audio backwards, it does not predict the future). Start
//!   position and duration are fitted to the allocated history at spawn.
//! * The in-loop outputs are a convex combination of interpolated history
//!   samples: a bus is bounded by the peak of its (interpolated) source and
//!   never grows with the number of overlapping grains.

use super::delay::Ring;
use super::util::{HannTable, Rng};

/// Hard upper bound on simultaneously active grains.
pub const MAX_GRAINS: usize = 32;
/// Number of in-loop output buses (two per tank).
pub const GRAIN_BUSES: usize = 4;
/// Longest grain in seconds.
pub const MAX_GRAIN_S: f32 = 0.25;
/// Shortest grain in seconds.
pub const MIN_GRAIN_S: f32 = 0.010;
/// Largest start look-back in seconds.
pub const MAX_LOOKBACK_S: f32 = 0.5;
/// Smallest start look-back in seconds.
pub const MIN_LOOKBACK_S: f32 = 0.08;
/// Highest start rate in grains per second.
pub const MAX_RATE_HZ: f32 = 80.0;
/// Playback speed bounds.
pub const MIN_SPEED: f32 = 0.25;
pub const MAX_SPEED: f32 = 4.0;
/// History length in seconds: look-back plus the longest reverse traverse.
const HISTORY_S: f32 = MAX_LOOKBACK_S + MAX_GRAIN_S * (1.0 + MAX_SPEED);

/// Control-rate description of the cloud.
#[derive(Clone, Copy, Debug)]
pub struct GrainCtl {
    /// Starts per second (0 stops spawning; active grains finish).
    pub rate_hz: f32,
    /// Mean grain duration in seconds.
    pub dur_s: f32,
    /// Relative duration and timing jitter, `0..=1`.
    pub jitter: f32,
    /// Probability of a reverse grain, `0..=1`.
    pub reverse: f32,
    /// Mean look-back of the start position in seconds.
    pub lookback_s: f32,
    /// Base playback speed.
    pub speed: f32,
    /// Alternative (transposed) playback speed.
    pub alt_speed: f32,
    /// Probability of using `alt_speed`, `0..=1`.
    pub alt_prob: f32,
    /// Random detune depth in octaves.
    pub detune: f32,
    /// Window attack position in `(0, 1)`; `0.5` is a symmetric Hann.
    pub skew: f32,
    /// Probability that a grain reads the other tank's history, `0..=1`.
    pub cross: f32,
    /// Stereo spread of the direct tap, `0..=1`.
    pub spread: f32,
}

impl Default for GrainCtl {
    fn default() -> Self {
        GrainCtl {
            rate_hz: 0.0,
            dur_s: 0.08,
            jitter: 0.3,
            reverse: 0.0,
            lookback_s: 0.12,
            speed: 1.0,
            alt_speed: 1.0,
            alt_prob: 0.0,
            detune: 0.0,
            skew: 0.5,
            cross: 0.0,
            spread: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    active: bool,
    src: u8,
    bus: u8,
    /// Current read delay in samples behind the write head.
    delay: f64,
    /// Change of `delay` per sample.
    delay_inc: f64,
    phase: f32,
    phase_inc: f32,
    skew: f32,
    pan_l: f32,
    pan_r: f32,
}

/// Per-sample output of the cloud.
#[derive(Clone, Copy, Debug, Default)]
pub struct GrainOut {
    /// Convex in-loop buses: `[A0, A1, B0, B1]`.
    pub bus: [f32; GRAIN_BUSES],
    /// Power-normalized stereo tap for the wet output.
    pub tap_l: f32,
    pub tap_r: f32,
}

/// The grain engine.
#[derive(Clone, Debug)]
pub struct GrainCloud {
    hist: [Ring; 2],
    grains: [Grain; MAX_GRAINS],
    rng: Rng,
    sample_rate: f32,
    countdown: f32,
    next_bus: u8,
    active: u32,
    skipped: u32,
    spawned: u64,
}

impl GrainCloud {
    pub fn new(sample_rate: f32, seed: u64) -> Self {
        let cap = (HISTORY_S * sample_rate) as usize + 16;
        GrainCloud {
            hist: [Ring::new(cap), Ring::new(cap)],
            grains: [Grain::default(); MAX_GRAINS],
            rng: Rng::new(seed),
            sample_rate,
            countdown: 0.0,
            next_bus: 0,
            active: 0,
            skipped: 0,
            spawned: 0,
        }
    }

    pub fn bytes(&self) -> usize {
        self.hist[0].bytes() + self.hist[1].bytes()
    }

    /// Silences history and all grains.
    pub fn clear(&mut self) {
        self.hist[0].clear();
        self.hist[1].clear();
        self.grains = [Grain::default(); MAX_GRAINS];
        self.countdown = 0.0;
        self.next_bus = 0;
        self.active = 0;
    }

    /// Reseeds future spawns; running grains are untouched.
    pub fn reseed(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
    }

    /// Grains currently sounding.
    pub fn active(&self) -> u32 {
        self.active
    }

    /// Starts skipped because the pool was full.
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    /// Total grains started since construction.
    pub fn spawned(&self) -> u64 {
        self.spawned
    }

    fn spawn(&mut self, ctl: &GrainCtl) {
        let Some(slot) = self.grains.iter().position(|g| !g.active) else {
            self.skipped = self.skipped.wrapping_add(1);
            return;
        };
        let fs = self.sample_rate;
        let cap = self.hist[0].max_delay() as f64 - 4.0;
        let jitter = ctl.jitter.clamp(0.0, 1.0);

        let dur_s =
            (ctl.dur_s * (1.0 + 0.6 * jitter * self.rng.bipolar())).clamp(MIN_GRAIN_S, MAX_GRAIN_S);
        let mut dur = (dur_s * fs).max(16.0) as f64;
        let reverse = self.rng.uniform() < ctl.reverse;
        let base = if self.rng.uniform() < ctl.alt_prob {
            ctl.alt_speed
        } else {
            ctl.speed
        };
        let speed = (base * 2.0f32.powf(ctl.detune * self.rng.bipolar()))
            .clamp(MIN_SPEED, MAX_SPEED) as f64;
        let lookback = (ctl.lookback_s * (1.0 + 0.7 * jitter * self.rng.bipolar()))
            .clamp(MIN_LOOKBACK_S, MAX_LOOKBACK_S) as f64
            * fs as f64;

        // delay(t) = start + delay_inc * t must stay inside [3, cap].
        let delay_inc = if reverse { 1.0 + speed } else { 1.0 - speed };
        let mut start = lookback;
        if delay_inc < 0.0 {
            // Faster than real time forwards: begin far enough back that the
            // head never catches the write position.
            start = start.max(3.0 - delay_inc * dur);
        }
        start = start.clamp(3.0, cap);
        if delay_inc > 0.0 && start + delay_inc * dur > cap {
            dur = ((cap - start) / delay_inc).max(0.0);
        }
        if delay_inc < 0.0 && start + delay_inc * dur < 3.0 {
            dur = ((start - 3.0) / -delay_inc).max(0.0);
        }
        if dur < 16.0 {
            // No room for an audible grain: deterministic skip.
            self.skipped = self.skipped.wrapping_add(1);
            return;
        }

        let cross = self.rng.uniform() < ctl.cross;
        let bus = self.next_bus % GRAIN_BUSES as u8;
        self.next_bus = self.next_bus.wrapping_add(1);
        let tank = bus / 2;
        let src = if cross { 1 - tank } else { tank };
        let pan = 0.5 + 0.5 * ctl.spread.clamp(0.0, 1.0) * self.rng.bipolar();
        let ang = pan * std::f32::consts::FRAC_PI_2;
        self.grains[slot] = Grain {
            active: true,
            src,
            bus,
            delay: start,
            delay_inc,
            phase: 0.0,
            phase_inc: 1.0 / dur as f32,
            skew: ctl.skew.clamp(0.1, 0.9),
            pan_l: ang.cos(),
            pan_r: ang.sin(),
        };
        self.spawned += 1;
    }

    /// Writes one sample of each source and renders all active grains.
    #[inline]
    pub fn process(&mut self, in_a: f32, in_b: f32, ctl: &GrainCtl, hann: &HannTable) -> GrainOut {
        self.hist[0].write(in_a);
        self.hist[1].write(in_b);

        if ctl.rate_hz > 0.0 {
            self.countdown -= 1.0;
            if self.countdown <= 0.0 {
                self.spawn(ctl);
                let rate = ctl.rate_hz.min(MAX_RATE_HZ);
                let j = 1.0 + 0.9 * ctl.jitter.clamp(0.0, 1.0) * self.rng.bipolar();
                self.countdown +=
                    (self.sample_rate / rate * j).max(self.sample_rate / MAX_RATE_HZ * 0.5);
            }
        } else {
            self.countdown = 0.0;
        }

        let mut out = GrainOut::default();
        if self.active == 0 && !self.grains.iter().any(|g| g.active) {
            return out;
        }
        let mut wsum = [0.0f32; GRAIN_BUSES];
        let mut w2 = 0.0f32;
        let mut active = 0u32;
        for g in self.grains.iter_mut() {
            if !g.active {
                continue;
            }
            let p = g.phase;
            let warped = if p < g.skew {
                0.5 * p / g.skew
            } else {
                0.5 + 0.5 * (p - g.skew) / (1.0 - g.skew)
            };
            let w = hann.get(warped);
            let s = self.hist[g.src as usize].read_cubic(g.delay) * w;
            out.bus[g.bus as usize] += s;
            wsum[g.bus as usize] += w;
            out.tap_l += s * g.pan_l;
            out.tap_r += s * g.pan_r;
            w2 += w * w;
            g.delay += g.delay_inc;
            g.phase += g.phase_inc;
            if g.phase >= 1.0 {
                g.active = false;
            } else {
                active += 1;
            }
        }
        self.active = active;
        for (b, w) in out.bus.iter_mut().zip(wsum.iter()) {
            if *w > 1.0 {
                *b /= *w;
            }
        }
        if w2 > 1.0 {
            let n = 1.0 / w2.sqrt();
            out.tap_l *= n;
            out.tap_r *= n;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dense() -> GrainCtl {
        GrainCtl {
            rate_hz: MAX_RATE_HZ,
            dur_s: MAX_GRAIN_S,
            jitter: 1.0,
            reverse: 0.5,
            lookback_s: 0.3,
            speed: 1.0,
            alt_speed: 4.0,
            alt_prob: 0.5,
            detune: 1.0,
            skew: 0.5,
            cross: 0.5,
            spread: 1.0,
        }
    }

    #[test]
    fn pool_is_bounded_and_buses_are_convex() {
        let fs = 48_000.0;
        let hann = HannTable::new();
        let mut c = GrainCloud::new(fs, 9);
        let ctl = dense();
        let mut max_active = 0;
        let mut rng = Rng::new(2);
        for _ in 0..(fs as usize * 6) {
            let o = c.process(rng.bipolar(), rng.bipolar(), &ctl, &hann);
            max_active = max_active.max(c.active());
            for b in o.bus {
                // Convex weights; the only excess is cubic interpolation
                // overshoot on white noise.
                assert!(b.abs() <= 1.3, "{b}");
            }
            assert!(o.tap_l.is_finite() && o.tap_r.is_finite());
            assert!(o.tap_l.abs() <= 3.0 && o.tap_r.abs() <= 3.0);
        }
        assert!(max_active as usize <= MAX_GRAINS);
        assert!(max_active > 8, "cloud never got dense: {max_active}");
        assert!(c.spawned() > 300);
    }

    #[test]
    fn never_reads_unwritten_or_future_audio() {
        // The history is silent; after the impulse nothing may sound earlier
        // than physically possible, and before any input nothing at all.
        let fs = 48_000.0;
        let hann = HannTable::new();
        let mut c = GrainCloud::new(fs, 4);
        let ctl = dense();
        for _ in 0..(fs as usize) {
            let o = c.process(0.0, 0.0, &ctl, &hann);
            assert_eq!(o.bus, [0.0; 4]);
            assert_eq!((o.tap_l, o.tap_r), (0.0, 0.0));
        }
        // One impulse, then silence: output must stop once the impulse has
        // left the history (it cannot be regenerated from nothing).
        c.process(1.0, 1.0, &ctl, &hann);
        let horizon = (HISTORY_S * fs) as usize + 64;
        let mut last_nonzero = 0;
        for n in 0..horizon * 2 {
            let o = c.process(0.0, 0.0, &ctl, &hann);
            if o.bus.iter().any(|b| b.abs() > 0.0) {
                last_nonzero = n;
            }
        }
        assert!(last_nonzero > 0);
        assert!(last_nonzero <= horizon, "{last_nonzero} > {horizon}");
    }

    #[test]
    fn reverse_grain_plays_history_backwards() {
        let fs = 48_000.0;
        let hann = HannTable::new();
        let ctl = GrainCtl {
            rate_hz: 4.0,
            dur_s: 0.1,
            jitter: 0.0,
            reverse: 1.0,
            lookback_s: 0.1,
            ..GrainCtl::default()
        };
        let fwd = GrainCtl {
            reverse: 0.0,
            ..ctl
        };
        // A rising ramp in the history: with the window divided out, a
        // forward grain must rise and a reverse grain must fall.
        let slope = |ctl: &GrainCtl| {
            let mut c = GrainCloud::new(fs, 1);
            let mut rise = 0i32;
            let mut prev = None::<f32>;
            for n in 0..(fs as usize) {
                let x = n as f32 / fs;
                let pre = c
                    .grains
                    .iter()
                    .filter(|g| g.active)
                    .map(|g| g.phase)
                    .collect::<Vec<_>>();
                let o = c.process(x, x, ctl, &hann);
                match pre.as_slice() {
                    [p] if *p > 0.3 && *p < 0.7 => {
                        let raw = o.bus.iter().sum::<f32>() / hann.get(*p);
                        if let Some(q) = prev {
                            rise += if raw > q { 1 } else { -1 };
                        }
                        prev = Some(raw);
                    }
                    _ => prev = None,
                }
            }
            rise
        };
        assert!(slope(&fwd) > 1000, "{}", slope(&fwd));
        assert!(slope(&ctl) < -1000, "{}", slope(&ctl));
    }

    #[test]
    fn same_seed_same_cloud_different_seed_differs() {
        let fs = 48_000.0;
        let hann = HannTable::new();
        let ctl = dense();
        let render = |seed| {
            let mut c = GrainCloud::new(fs, seed);
            let mut rng = Rng::new(77);
            (0..20_000)
                .map(|_| c.process(rng.bipolar(), rng.bipolar(), &ctl, &hann).tap_l)
                .collect::<Vec<_>>()
        };
        assert_eq!(render(5), render(5));
        assert_ne!(render(5), render(6));
    }

    #[test]
    fn zero_rate_spawns_nothing() {
        let hann = HannTable::new();
        let mut c = GrainCloud::new(48_000.0, 1);
        let ctl = GrainCtl::default();
        for _ in 0..10_000 {
            let o = c.process(1.0, -1.0, &ctl, &hann);
            assert_eq!(o.bus, [0.0; 4]);
        }
        assert_eq!(c.spawned(), 0);
    }
}
