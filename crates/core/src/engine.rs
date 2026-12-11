//! The Event Horizon audio engine.
//!
//! Real-time contract: [`Engine::new`] allocates and plans everything.
//! After that, [`Engine::process`], [`Engine::set_param`],
//! [`Engine::restore`] and [`Engine::reset`] never allocate, free, lock,
//! block, log or panic, and do a bounded amount of work per sample.
//!
//! Signal flow per sample (see `docs/ARCHITECTURE.md` for the diagram):
//!
//! 1. Sanitize input; the dry path is the untouched (finite) input.
//! 2. Wet send -> DC reject -> pre-delay -> 4 allpasses per side.
//! 3. Read all 16 tank lines (gravity dual-head, transition crossfade),
//!    in-loop allpass, four-band decay, DC reject.
//! 4. Stereo taps from the line outputs.
//! 5. Normalized Hadamard per tank, Givens rotation across tanks, orthogonal
//!    stereo injection.
//! 6. Replacement transforms on fixed tank coordinates: pitch, grains,
//!    resonators, entropy fold. Each replaces part of a coordinate with a
//!    bounded operator of that coordinate; none adds a parallel loop.
//! 7. Loop limiter, soft bound, write all lines.
//! 8. Wet: cut filters -> spectral layer blend -> width -> trim -> ceiling.
//! 9. Mix and bypass crossfade.
//!
//! Coefficients are recomputed on a fixed control cadence derived from the
//! absolute sample counter, never from the host block position, so the
//! output does not depend on how the host partitions its blocks.

use crate::dsp::delay::{Allpass, Ring};
use crate::dsp::filters::{one_pole_coef, BandCoefs, BandDecay, BandGains, OnePole, Svf, SvfCoefs};
use crate::dsp::grains::{GrainCloud, GrainCtl, MAX_RATE_HZ};
use crate::dsp::pitch::{PitchCtl, PitchShifter};
use crate::dsp::resonator::{ResonatorBank, ResonatorCtl};
use crate::dsp::safety::{tank_clip, LoopLimiter, WetLimiter};
use crate::dsp::spectral::{FreezeState, Spectral, SpectralCtl};
use crate::dsp::util::{db_to_gain, slew_coef, HannTable, Ramp, Rng, Slew, SmoothNoise};
use crate::modes::{ModeProfile, MODES};
use crate::params::{ParamId, ParamValues, PARAM_COUNT};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

/// Number of tank delay lines (two tanks of eight).
pub const LINES: usize = 16;
/// Lowest accepted sample rate. The engine is tuned and measured for
/// 44.1 to 192 kHz; outside that range it stays bounded and finite (tested)
/// but its character is not tuned.
pub const MIN_SAMPLE_RATE: f64 = 1_000.0;
/// Highest accepted sample rate.
pub const MAX_SAMPLE_RATE: f64 = 768_000.0;
/// Largest accepted host block size.
pub const MAX_BLOCK: usize = 1 << 20;

/// Nominal line delays in milliseconds at Size 1.0 (tank A, then tank B).
pub const BASE_MS: [f32; LINES] = [29.7, 37.1, 41.9, 53.3, 61.7, 71.9, 83.9, 97.1, 31.3, 43.7, 47.9, 59.9, 67.1, 79.7, 89.3, 109.1];
/// In-loop allpass lengths in milliseconds.
const AP_MS: [f32; LINES] = [5.3, 7.9, 6.1, 9.7, 11.3, 8.3, 13.1, 10.1, 5.9, 8.9, 6.7, 10.7, 12.1, 7.3, 13.9, 9.1];
/// Input diffuser lengths in milliseconds (left, right).
const DIFF_MS: [[f32; 4]; 2] = [[4.77, 3.59, 12.73, 9.31], [5.11, 3.87, 11.97, 9.83]];
/// Longest line delay including modulation, in seconds.
pub const MAX_LINE_S: f32 = 0.79;
/// Longest pre-delay in seconds.
const MAX_PREDELAY_S: f32 = 0.25;
/// Half range of the gravity read-head sweep in seconds.
const GRAVITY_SWEEP_S: f32 = 0.012;
/// Crossfade when a gravity read head wraps from one end of its sweep to
/// the other, in seconds.
const GRAVITY_XFADE_S: f32 = 0.03;
/// Read-head speed of the gravity sweep at |gravity| = 1 (samples/sample).
const GRAVITY_SPEED: f64 = 0.012;
/// Fastest allowed drift of a line delay in samples per sample.
const MAX_DELAY_SLEW: f64 = 0.25;
/// Relative delay jump that triggers a read-head crossfade instead of a glide.
const JUMP_RATIO: f64 = 0.06;
/// Read-head crossfade length in seconds.
const XFADE_S: f32 = 0.06;
/// Mode profile morph time in seconds.
const PROFILE_MORPH_S: f32 = 0.08;
/// Freeze blend fade in seconds.
const FREEZE_FADE_S: f32 = 0.08;
/// Bypass crossfade in seconds.
const BYPASS_FADE_S: f32 = 0.02;
/// Input clamp of the wet send.
const SEND_LIMIT: f32 = 8.0;
/// Loop limiter threshold (per-line RMS).
const LOOP_THRESHOLD: f32 = 1.4;
/// Wet ceiling (linear).
pub const WET_CEILING: f32 = 0.98;
/// Fixed wet make-up gain. The unit-norm stereo projection of 16 lines is
/// quiet by construction; this brings a sustained source to roughly its dry
/// loudness at the default decay with the default trim.
const WET_MAKEUP: f32 = 2.0;
/// Reference decay of the level compensation below.
const MAKEUP_REF_DECAY_S: f32 = 12.0;
/// Headroom factors of the replacement branches.
const PITCH_BUDGET: f32 = 0.92;
const GRAIN_BUDGET: f32 = 0.95;
const RES_BUDGET: f32 = 0.95;
/// Gain of the direct resonator tap at Resonance 100 %. The bank passes
/// only a few narrow bands of a tank coordinate, so its output is far
/// quieter than the coordinate; this brings it up beside the tank.
const RES_TAP_GAIN: f32 = 5.0;

/// Tank coordinates owned by each replacement transform.
const PITCH_LINES: [usize; 4] = [0, 1, 8, 9];
const GRAIN_LINES: [usize; 4] = [2, 3, 10, 11];
const GRAIN_SRC: [usize; 2] = [2, 10];
const RES_LINES: [usize; 4] = [4, 5, 12, 13];
const FOLD_LINES: [usize; 4] = [6, 7, 14, 15];

const INJ_L: [f32; LINES] = [1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0];
const TAP_L: [f32; LINES] = [1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0, -1.0, 1.0];

/// Right injection sign: left sign times an alternating pattern, which makes
/// the two vectors orthogonal within each tank.
#[inline]
fn inj_r(i: usize) -> f32 {
    if i & 1 == 0 {
        INJ_L[i]
    } else {
        -INJ_L[i]
    }
}

/// Right tap sign: left sign times a `++--` pattern.
#[inline]
fn tap_r(i: usize) -> f32 {
    if i & 2 == 0 {
        TAP_L[i]
    } else {
        -TAP_L[i]
    }
}

/// What the host prepared the plugin for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrepareSpec {
    pub sample_rate: f64,
    /// Largest block the host will pass (informational; any block length up
    /// to [`MAX_BLOCK`] is processed).
    pub max_block: usize,
}

/// Why a [`PrepareSpec`] was refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrepareError {
    UnsupportedSampleRate(f64),
    UnsupportedBlockSize(usize),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::UnsupportedSampleRate(r) => {
                write!(f, "unsupported sample rate {r} Hz (supported: {MIN_SAMPLE_RATE}..={MAX_SAMPLE_RATE})")
            }
            PrepareError::UnsupportedBlockSize(b) => {
                write!(f, "unsupported block size {b} (supported: 1..={MAX_BLOCK})")
            }
        }
    }
}

impl std::error::Error for PrepareError {}

/// Tail length as the engine knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    /// Freeze is on, armed or releasing: sound may continue indefinitely.
    Infinite,
    /// Conservative estimate in samples.
    Samples(u64),
}

/// User-visible freeze status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FreezeStatus {
    /// Freeze off, live tail.
    Live = 0,
    /// Freeze on, waiting for the first non-silent wet frame.
    Armed = 1,
    /// Freeze on, capturing the next frame.
    Capturing = 2,
    /// Holding a captured spectrum.
    Frozen = 3,
    /// Freeze off, held layer fading back to the live tail.
    Releasing = 4,
}

impl FreezeStatus {
    pub fn from_u8(v: u8) -> FreezeStatus {
        match v {
            1 => FreezeStatus::Armed,
            2 => FreezeStatus::Capturing,
            3 => FreezeStatus::Frozen,
            4 => FreezeStatus::Releasing,
            _ => FreezeStatus::Live,
        }
    }
}

/// Real measurements gathered while processing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    /// Peak of the final output since the last [`Engine::take_meter`].
    pub peak_l: f32,
    pub peak_r: f32,
    /// Smallest wet-ceiling gain since the last take (`1.0` = no reduction).
    pub wet_gain_min: f32,
    /// Smallest loop-limiter gain since the last take.
    pub loop_gain_min: f32,
    /// Grains currently sounding.
    pub grains: u32,
    /// Grain starts skipped because the pool was full (total).
    pub grains_skipped: u32,
    /// Emergency resets caused by a non-finite tank value (total).
    pub poison_resets: u32,
    pub freeze: FreezeStatus,
    /// Largest magnitude the tank bound was asked to pass since the last
    /// take, and the largest it let through into the tank (by construction
    /// never above the tank ceiling). Not shown in the editor; they make
    /// the tank bound observable to tests.
    pub tank_drive: f32,
    pub tank_peak: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Meter {
            peak_l: 0.0,
            peak_r: 0.0,
            wet_gain_min: 1.0,
            loop_gain_min: 1.0,
            grains: 0,
            grains_skipped: 0,
            poison_resets: 0,
            freeze: FreezeStatus::Live,
            tank_drive: 0.0,
            tank_peak: 0.0,
        }
    }
}

#[derive(Debug)]
struct Line {
    ring: Ring,
    ap: Allpass,
    band: BandDecay,
    dc: OnePole,
    gains: BandGains,
    /// Current (modulated) delay in samples.
    d: f64,
    d_inc: f64,
    /// Delay of the outgoing read head during a transition.
    d_old: f64,
    /// Unmodulated delay the line is gliding or has jumped to.
    base: f64,
    /// Gravity sweep: phase in `[0, 1)`, phase increment per sample, half
    /// range in samples, wrap crossfade progress (`1` = idle) and the offset
    /// of the outgoing head in units of the half range.
    gp: f64,
    g_inc: f64,
    g_r: f32,
    g_x: f32,
    g_jump: f32,
    lfo_phase: f32,
    noise: SmoothNoise,
}

/// The complete audio engine for one plugin instance.
#[derive(Debug)]
pub struct Engine {
    fs: f32,
    spec: PrepareSpec,
    ctrl: usize,
    counter: u64,
    values: ParamValues,
    slews: [Slew; PARAM_COUNT],
    mode: usize,
    profile: ModeProfile,
    profile_ticks_left: u32,
    profile_ticks: u32,
    profile_coef: f32,
    force_update: bool,
    hann: HannTable,

    // Input section.
    in_dc: [OnePole; 2],
    in_dc_coef: f32,
    pre: [Ring; 2],
    pre_d: Ramp,
    diff: [[Allpass; 4]; 2],
    diff_g: Ramp,
    send: Ramp,

    // Tank.
    lines: [Line; LINES],
    band_coefs: BandCoefs,
    loop_dc_coef: f32,
    ap_g: Ramp,
    xfade: f32,
    xfade_inc: f32,
    grav_r_max: f32,
    grav_x_inc: f32,
    rot_c: [f32; 8],
    rot_s: [f32; 8],
    rot_c_inc: [f32; 8],
    rot_s_inc: [f32; 8],
    rot_phase: [f32; 8],
    rot_noise: [SmoothNoise; 8],
    limiter: LoopLimiter,

    // Transforms.
    pitch: [PitchShifter; 4],
    pitch_ctl: PitchCtl,
    pitch_noise: SmoothNoise,
    alpha_p: Ramp,
    grains: GrainCloud,
    grain_ctl: GrainCtl,
    alpha_g: Ramp,
    grain_tap: Ramp,
    res: ResonatorBank,
    res_ctl: ResonatorCtl,
    res_active: bool,
    res_drive: f32,
    alpha_r: Ramp,
    res_tap: Ramp,
    alpha_e: Ramp,
    fold_k: f32,

    // Wet output.
    pan_a: Ramp,
    pan_b: Ramp,
    low_cut: [Svf; 2],
    high_cut: [Svf; 2],
    low_coefs: SvfCoefs,
    high_coefs: SvfCoefs,
    spectral: Spectral,
    spec_ctl: SpectralCtl,
    freeze_mix: f32,
    tank_g: Ramp,
    spec_g: Ramp,
    width: Ramp,
    motion_phase: f32,
    trim: Ramp,
    wet_lim: WetLimiter,
    dry_g: Ramp,
    wet_g: Ramp,
    bypass: Ramp,

    // Bookkeeping.
    meter: Meter,
    quiet_run: u64,
    /// Length of silence (input, wet output and tank) after which nothing
    /// audible can still be inside any buffer: see [`Engine::is_quiet`].
    quiet_after: u64,
    poison_resets: u32,
}

/// Normalized fast Hadamard transform of eight values (`H8 / sqrt(8)`).
#[inline]
fn hadamard8(v: &mut [f32]) {
    debug_assert_eq!(v.len(), 8);
    let (a0, a1, a2, a3) = (v[0] + v[1], v[0] - v[1], v[2] + v[3], v[2] - v[3]);
    let (a4, a5, a6, a7) = (v[4] + v[5], v[4] - v[5], v[6] + v[7], v[6] - v[7]);
    let (b0, b1, b2, b3) = (a0 + a2, a1 + a3, a0 - a2, a1 - a3);
    let (b4, b5, b6, b7) = (a4 + a6, a5 + a7, a4 - a6, a5 - a7);
    const S: f32 = 0.353_553_38;
    v[0] = (b0 + b4) * S;
    v[1] = (b1 + b5) * S;
    v[2] = (b2 + b6) * S;
    v[3] = (b3 + b7) * S;
    v[4] = (b0 - b4) * S;
    v[5] = (b1 - b5) * S;
    v[6] = (b2 - b6) * S;
    v[7] = (b3 - b7) * S;
}

/// Contraction with a fold-back shape: `|f(x)| <= |x|`, peak at `1/k`.
#[inline]
fn fold(x: f32, k: f32) -> f32 {
    let kx = k * x;
    x / (1.0 + kx * kx)
}

/// Contraction saturator used ahead of the resonators.
#[inline]
fn soft(x: f32, drive: f32) -> f32 {
    x / (1.0 + (drive * x).abs())
}

fn control_interval(sample_rate: f32) -> usize {
    if sample_rate <= 50_000.0 {
        16
    } else if sample_rate <= 100_000.0 {
        32
    } else if sample_rate <= 200_000.0 {
        64
    } else {
        128
    }
}

fn seed_mix(seed: u32, stream: u64) -> u64 {
    (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ stream.wrapping_mul(0xD6E8_FEB8_6659_FD93)
}

impl Engine {
    /// Validates `spec`, allocates every buffer and plans the transforms.
    /// Call off the audio thread.
    pub fn new(spec: PrepareSpec, values: &ParamValues) -> Result<Engine, PrepareError> {
        if !(spec.sample_rate.is_finite() && (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&spec.sample_rate)) {
            return Err(PrepareError::UnsupportedSampleRate(spec.sample_rate));
        }
        if spec.max_block == 0 || spec.max_block > MAX_BLOCK {
            return Err(PrepareError::UnsupportedBlockSize(spec.max_block));
        }
        let fs = spec.sample_rate as f32;
        let ctrl = control_interval(fs);
        let seed = values.plain(ParamId::Seed) as u32;
        let grav_r_max = GRAVITY_SWEEP_S * fs;
        let line_cap = (MAX_LINE_S * fs + 3.5 * grav_r_max) as usize + 16;
        let lines: [Line; LINES] = std::array::from_fn(|i| Line {
            ring: Ring::new(line_cap),
            ap: {
                let mut ap = Allpass::new((AP_MS[i] * 0.001 * fs) as usize + 2);
                ap.set_delay((AP_MS[i] * 0.001 * fs).round() as usize);
                ap
            },
            band: BandDecay::default(),
            dc: OnePole::default(),
            gains: BandGains::default(),
            d: 64.0,
            d_inc: 0.0,
            d_old: 64.0,
            base: 64.0,
            gp: 0.5,
            g_inc: 0.0,
            g_r: 0.0,
            g_x: 1.0,
            g_jump: 0.0,
            lfo_phase: 0.0,
            noise: SmoothNoise::new(seed_mix(seed, 100 + i as u64)),
        });
        let diff: [[Allpass; 4]; 2] = std::array::from_fn(|c| {
            std::array::from_fn(|k| {
                let n = (DIFF_MS[c][k] * 0.001 * fs).round() as usize;
                let mut ap = Allpass::new(n + 2);
                ap.set_delay(n);
                ap
            })
        });
        let slews: [Slew; PARAM_COUNT] = std::array::from_fn(|i| {
            let id = ParamId::ALL[i];
            let d = id.desc();
            // Each value settles exactly within a bounded time: the last
            // 0.01 % of its range is covered in fixed steps.
            Slew::new(values.plain(id) as f32, slew_coef(d.smoothing_ms, ctrl, fs), ((d.max - d.min) * 1.0e-4) as f32)
        });
        let pre_cap = (MAX_PREDELAY_S * fs) as usize + 16;
        let ramp = |v: f32| Ramp::new(v, ctrl as u32);
        let mut e = Engine {
            fs,
            spec,
            ctrl,
            counter: 0,
            values: *values,
            slews,
            mode: 0,
            profile: MODES[0],
            profile_ticks_left: 0,
            profile_ticks: ((PROFILE_MORPH_S * fs) as usize / ctrl).max(1) as u32 * 4,
            profile_coef: slew_coef(PROFILE_MORPH_S * 1000.0 * 0.35, ctrl, fs),
            force_update: true,
            hann: HannTable::new(),
            in_dc: [OnePole::default(); 2],
            in_dc_coef: one_pole_coef(10.0, fs),
            pre: [Ring::new(pre_cap), Ring::new(pre_cap)],
            pre_d: ramp(0.0),
            diff,
            diff_g: ramp(0.0),
            send: Ramp::new(1.0, ((BYPASS_FADE_S * fs) as u32).max(1)),
            lines,
            band_coefs: BandCoefs::new(fs),
            loop_dc_coef: one_pole_coef(6.0, fs),
            ap_g: ramp(0.0),
            xfade: 1.0,
            xfade_inc: 1.0 / (XFADE_S * fs),
            grav_r_max,
            grav_x_inc: 1.0 / (GRAVITY_XFADE_S * fs),
            rot_c: [1.0; 8],
            rot_s: [0.0; 8],
            rot_c_inc: [0.0; 8],
            rot_s_inc: [0.0; 8],
            rot_phase: [0.0; 8],
            rot_noise: std::array::from_fn(|k| SmoothNoise::new(seed_mix(seed, 200 + k as u64))),
            limiter: LoopLimiter::new(fs, LOOP_THRESHOLD),
            pitch: std::array::from_fn(|k| PitchShifter::new(fs, k as f64 * 0.25 + 0.07)),
            pitch_ctl: PitchCtl::new(12.0, 0.06, fs),
            pitch_noise: SmoothNoise::new(seed_mix(seed, 300)),
            alpha_p: ramp(0.0),
            grains: GrainCloud::new(fs, seed_mix(seed, 400)),
            grain_ctl: GrainCtl::default(),
            alpha_g: ramp(0.0),
            grain_tap: ramp(0.0),
            res: ResonatorBank::default(),
            res_ctl: ResonatorCtl::new(48.0, 0.0, 0.0, 0.3, fs),
            res_active: false,
            res_drive: 1.0,
            alpha_r: ramp(0.0),
            res_tap: ramp(0.0),
            alpha_e: ramp(0.0),
            fold_k: 0.5,
            pan_a: ramp(1.0),
            pan_b: ramp(1.0),
            low_cut: [Svf::default(); 2],
            high_cut: [Svf::default(); 2],
            low_coefs: SvfCoefs::default(),
            high_coefs: SvfCoefs::default(),
            spectral: Spectral::new(fs, seed_mix(seed, 500)),
            spec_ctl: SpectralCtl::default(),
            freeze_mix: 0.0,
            tank_g: ramp(1.0),
            spec_g: ramp(0.0),
            width: ramp(1.0),
            motion_phase: 0.0,
            trim: ramp(0.5),
            wet_lim: WetLimiter::new(fs, WET_CEILING),
            dry_g: ramp(1.0),
            wet_g: ramp(0.0),
            bypass: Ramp::new(0.0, ((BYPASS_FADE_S * fs) as u32).max(1)),
            meter: Meter::default(),
            quiet_run: 0,
            quiet_after: 0,
            poison_resets: 0,
        };
        // Sound can wait in the pre-delay, travel through a tank line, sit in
        // the grain history or a shifter window, or be between spectral
        // frames before it shows up in the tank or the output again. Only a
        // silence longer than all of these together proves that nothing is
        // left to come out.
        e.quiet_after =
            (pre_cap + line_cap + crate::dsp::grains::history_samples(fs) + crate::dsp::pitch::window_samples(fs) + 4 * e.spectral.frame())
                as u64;
        e.reset();
        Ok(e)
    }

    /// The spec this engine was prepared for.
    pub fn spec(&self) -> PrepareSpec {
        self.spec
    }

    /// Current parameter targets (normalized).
    pub fn values(&self) -> &ParamValues {
        &self.values
    }

    /// Bytes of audio memory preallocated by this instance.
    pub fn memory_bytes(&self) -> usize {
        let lines: usize = self.lines.iter().map(|l| l.ring.bytes() + l.ap.bytes()).sum();
        let diff: usize = self.diff.iter().flatten().map(|a| a.bytes()).sum();
        let pitch: usize = self.pitch.iter().map(|p| p.bytes()).sum();
        lines
            + diff
            + pitch
            + self.pre[0].bytes()
            + self.pre[1].bytes()
            + self.grains.bytes()
            + self.spectral.bytes()
            + std::mem::size_of::<Engine>()
    }

    /// Algorithmic latency of the dry/direct path in samples. Always zero:
    /// every delay in this engine is an intentional wet reflection.
    pub const fn latency_samples(&self) -> u32 {
        0
    }

    /// Spectral frame and hop (for capture-latency tests and documentation).
    pub fn spectral_frame(&self) -> (usize, usize) {
        (self.spectral.frame(), self.spectral.hop())
    }

    /// Silences every buffer and restarts all deterministic generators from
    /// the current seed. Parameters are kept and snap to their targets.
    /// Bounded and allocation-free. If Freeze is on, the engine comes back
    /// *armed* (nothing is held after a reset).
    pub fn reset(&mut self) {
        self.clear_audio();
        self.counter = 0;
        self.reseed();
        for (i, s) in self.slews.iter_mut().enumerate() {
            s.snap(self.values.plain(ParamId::ALL[i]) as f32);
        }
        self.mode = self.values.plain(ParamId::Mode) as usize;
        self.profile = MODES[self.mode];
        self.profile_ticks_left = 0;
        let freeze_on = self.values.get(ParamId::Freeze) >= 0.5;
        if freeze_on {
            self.spectral.arm();
        } else {
            self.spectral.release();
        }
        self.freeze_mix = if freeze_on { 1.0 } else { 0.0 };
        let byp = if self.values.get(ParamId::Bypass) >= 0.5 { 1.0 } else { 0.0 };
        self.bypass.snap(byp);
        self.send.snap(1.0 - byp);
        self.motion_phase = 0.0;
        self.rot_phase = [0.0; 8];
        for (i, l) in self.lines.iter_mut().enumerate() {
            l.lfo_phase = (i as f32 * 0.618_034).fract();
            // Mid sweep: zero offset, so an idle Gravity leaves the tank's
            // delays exactly at their nominal lengths.
            l.gp = 0.5;
            l.g_x = 1.0;
            l.g_jump = 0.0;
        }
        // Establish every coefficient and snap every ramp so the first
        // sample after a reset already runs at settled values.
        self.xfade = 1.0;
        self.force_update = true;
        self.control_tick(true);
        self.meter = Meter::default();
        self.quiet_run = 0;
    }

    fn clear_audio(&mut self) {
        for l in self.lines.iter_mut() {
            l.ring.clear();
            l.ap.clear();
            l.band.clear();
            l.dc.clear();
        }
        for d in self.diff.iter_mut().flatten() {
            d.clear();
        }
        self.pre[0].clear();
        self.pre[1].clear();
        self.in_dc = [OnePole::default(); 2];
        for p in self.pitch.iter_mut() {
            p.clear();
        }
        self.grains.clear();
        self.res.clear();
        self.low_cut = [Svf::default(); 2];
        self.high_cut = [Svf::default(); 2];
        self.spectral.clear();
        self.limiter.clear();
        self.wet_lim.clear();
    }

    fn reseed(&mut self) {
        let seed = self.values.plain(ParamId::Seed) as u32;
        for (i, l) in self.lines.iter_mut().enumerate() {
            l.noise = SmoothNoise::new(seed_mix(seed, 100 + i as u64));
        }
        for (k, n) in self.rot_noise.iter_mut().enumerate() {
            *n = SmoothNoise::new(seed_mix(seed, 200 + k as u64));
        }
        self.pitch_noise = SmoothNoise::new(seed_mix(seed, 300));
        self.grains.reseed(seed_mix(seed, 400));
        self.spectral.reseed(seed_mix(seed, 500));
    }

    /// Reseeds future randomness without touching audible state.
    fn reseed_future(&mut self) {
        let seed = self.values.plain(ParamId::Seed) as u32;
        for (i, l) in self.lines.iter_mut().enumerate() {
            l.noise.reseed(seed_mix(seed, 100 + i as u64));
        }
        for (k, n) in self.rot_noise.iter_mut().enumerate() {
            n.reseed(seed_mix(seed, 200 + k as u64));
        }
        self.pitch_noise.reseed(seed_mix(seed, 300));
        self.grains.reseed(seed_mix(seed, 400));
        self.spectral.reseed(seed_mix(seed, 500));
    }

    /// Applies one parameter change (normalized). Takes effect from the next
    /// processed sample. NaN/Inf are ignored; out-of-range values are
    /// clamped; stepped values are rounded. A Freeze rising edge requests a
    /// capture; repeating the same value does nothing.
    pub fn set_param(&mut self, id: ParamId, normalized: f64) {
        let Some(n) = id.desc().sanitize(normalized) else {
            return;
        };
        let old = self.values.get(id);
        if n == old {
            return;
        }
        self.values.0[id.index()] = n;
        let plain = id.desc().to_plain(n) as f32;
        self.slews[id.index()].set(plain);
        match id {
            ParamId::Freeze => {
                if n >= 0.5 {
                    self.spectral.request_capture();
                } else {
                    self.spectral.release();
                }
            }
            ParamId::Mode => {
                self.mode = plain as usize;
                self.profile_ticks_left = self.profile_ticks;
            }
            ParamId::Seed => self.reseed_future(),
            ParamId::Bypass => {
                let b = if n >= 0.5 { 1.0 } else { 0.0 };
                self.bypass.set(b);
                self.send.set(1.0 - b);
            }
            _ => {}
        }
    }

    /// Applies a complete restored state (session or preset load). Unlike
    /// [`set_param`](Self::set_param) a Freeze value that turns on here does
    /// not capture: the engine becomes *armed* and waits for real wet
    /// signal. A Freeze that was already holding stays held.
    pub fn restore(&mut self, values: &ParamValues) {
        for id in ParamId::ALL {
            if id == ParamId::Freeze {
                let new_on = values.get(id) >= 0.5;
                let old_on = self.values.get(id) >= 0.5;
                self.values.0[id.index()] = if new_on { 1.0 } else { 0.0 };
                self.slews[id.index()].set(if new_on { 1.0 } else { 0.0 });
                if new_on && !old_on {
                    self.spectral.arm();
                } else if !new_on && old_on {
                    self.spectral.release();
                }
            } else {
                self.set_param(id, values.get(id));
            }
        }
    }

    /// User-visible freeze status.
    pub fn freeze_status(&self) -> FreezeStatus {
        match self.spectral.state() {
            FreezeState::Armed => FreezeStatus::Armed,
            FreezeState::Capturing => FreezeStatus::Capturing,
            FreezeState::Frozen => FreezeStatus::Frozen,
            FreezeState::Live => {
                if self.freeze_mix > 0.0 {
                    FreezeStatus::Releasing
                } else {
                    FreezeStatus::Live
                }
            }
        }
    }

    /// Number of spectral captures so far (diagnostic).
    pub fn freeze_captures(&self) -> u64 {
        self.spectral.captures()
    }

    /// Conservative tail estimate. Infinite while Freeze is on, armed or
    /// still releasing; otherwise derived from the longest band decay, the
    /// pre-delay and the spectral smear.
    pub fn tail(&self) -> Tail {
        if self.freeze_status() != FreezeStatus::Live {
            return Tail::Infinite;
        }
        tail_estimate(&self.values, self.fs as f64)
    }

    /// `true` once the input, the wet output and the tank have been silent
    /// for longer than every internal buffer is long and Freeze is off:
    /// nothing can come out any more, so the host may stop calling `process`.
    pub fn is_quiet(&self) -> bool {
        self.freeze_status() == FreezeStatus::Live && self.quiet_run > self.quiet_after
    }

    /// Returns the measurements gathered since the previous call and starts
    /// a new measurement window.
    pub fn take_meter(&mut self) -> Meter {
        let mut m = self.meter;
        m.grains = self.grains.active();
        m.grains_skipped = self.grains.skipped();
        m.poison_resets = self.poison_resets;
        m.freeze = self.freeze_status();
        self.meter = Meter::default();
        m
    }

    /// Absolute sample position since the last reset.
    pub fn position(&self) -> u64 {
        self.counter
    }

    #[inline]
    fn sv(&self, id: ParamId) -> f32 {
        self.slews[id.index()].value()
    }

    /// Control-rate update. `snap` makes every ramp jump to its new target
    /// (used by `reset`).
    fn control_tick(&mut self, snap: bool) {
        let fs = self.fs;
        let ctrl = self.ctrl;
        let dt = ctrl as f32 / fs;
        let mut moving = self.force_update;
        self.force_update = false;
        for s in self.slews.iter_mut() {
            moving |= s.tick();
        }
        if self.profile_ticks_left > 0 {
            self.profile_ticks_left -= 1;
            if self.profile_ticks_left == 0 {
                self.profile = MODES[self.mode];
            } else {
                let target = MODES[self.mode];
                self.profile.blend_toward(&target, self.profile_coef);
            }
            moving = true;
        }
        let pr = self.profile;
        let target_pr = &MODES[self.mode];

        let evo = self.sv(ParamId::Evolution) * 0.01;
        let chaos = self.sv(ParamId::Chaos) * 0.01;
        let rate = self.sv(ParamId::ModRate);
        let entropy = (self.sv(ParamId::Entropy) * 0.01 * pr.entropy_scale).clamp(0.0, 1.0);
        let density = self.sv(ParamId::Density) * 0.01;

        // ---- Tank delays -------------------------------------------------
        let size_target = self.slews[ParamId::Size.index()].target();
        let max_line = (MAX_LINE_S * fs) as f64;
        let mut targets = [0.0f64; LINES];
        let mut jump = 0.0f64;
        for (i, t) in targets.iter_mut().enumerate() {
            let scale = if i < 8 { target_pr.size_a } else { target_pr.size_b };
            *t = ((BASE_MS[i] * 0.001 * fs * size_target * scale) as f64).clamp(32.0, max_line * 0.985);
            let cur = self.lines[i].base;
            jump = jump.max((*t - cur).abs() / cur.max(1.0));
        }
        let mut started = false;
        if snap {
            for (i, l) in self.lines.iter_mut().enumerate() {
                l.base = targets[i];
            }
        } else if self.xfade >= 1.0 && jump > JUMP_RATIO {
            for (i, l) in self.lines.iter_mut().enumerate() {
                l.d_old = l.d;
                l.base = targets[i];
            }
            self.xfade = 0.0;
            started = true;
            moving = true;
        } else if jump > 0.0 {
            let step = MAX_DELAY_SLEW * 0.8 * ctrl as f64;
            for (i, l) in self.lines.iter_mut().enumerate() {
                l.base += (targets[i] - l.base).clamp(-step, step);
            }
            moving = true;
        }
        // Motion is specified as a peak pitch deviation (cents), so it is
        // equally audible on short and long lines and at any LFO rate; the
        // excursion is capped at 3 % of the line so very slow LFOs stay small.
        let cents_to_speed = std::f32::consts::LN_2 / 1200.0;
        let lfo_speed = pr.mod_depth * evo * 6.0 * cents_to_speed;
        let noise_speed = (pr.mod_depth * chaos * 8.0 + entropy * 4.0) * cents_to_speed;
        for (i, l) in self.lines.iter_mut().enumerate() {
            let lfo_rate = rate * pr.mod_rate * (1.0 + 0.11 * i as f32);
            l.lfo_phase = (l.lfo_phase + lfo_rate * dt).fract();
            let ph = TAU * l.lfo_phase;
            let lfo = (ph + pr.mod_asym * 0.8 * ph.sin()).sin();
            let seg_rate = rate * 4.0 * (1.0 + 0.07 * i as f32);
            let n = l.noise.next(seg_rate * dt);
            let cap = 0.03 * l.base as f32;
            let lfo_amp = (lfo_speed * fs / (TAU * lfo_rate.max(1.0e-3))).min(cap);
            let noise_amp = (noise_speed * fs / (4.0 * seg_rate.max(1.0e-3))).min(cap);
            let m = (lfo_amp * lfo + noise_amp * n) / l.base as f32;
            let want = (l.base * (1.0 + m as f64)).clamp(16.0, max_line);
            if snap || started {
                l.d = want;
                l.d_inc = 0.0;
            } else {
                l.d_inc = ((want - l.d) / ctrl as f64).clamp(-MAX_DELAY_SLEW, MAX_DELAY_SLEW);
            }
        }

        // ---- Gravity -------------------------------------------------------
        // One read head per line sweeps slowly across a fixed range, which
        // shifts the pitch of everything passing through by the same small
        // ratio on every traversal. When a head reaches the end of its range
        // it crossfades to the other end. The ranges differ per line so the
        // wraps never line up.
        let gravity = (self.sv(ParamId::Gravity) * 0.01 + pr.gravity_bias).clamp(-1.0, 1.0);
        for (i, l) in self.lines.iter_mut().enumerate() {
            let spread = 0.75 + 0.5 * (i as f32 * 0.618_034).fract();
            l.g_r = (self.grav_r_max * spread).min(0.4 * l.base as f32);
            l.g_inc = gravity as f64 * GRAVITY_SPEED / (2.0 * l.g_r.max(1.0) as f64);
        }

        // ---- Loop gains --------------------------------------------------
        if moving {
            let t60 = (self.sv(ParamId::Decay) * pr.decay_scale).max(0.05);
            let tilt = [pr.tilt_low, pr.tilt_low_mid, pr.tilt_high_mid, pr.tilt_high];
            let ids = [ParamId::BandLow, ParamId::BandLowMid, ParamId::BandHighMid, ParamId::BandHigh];
            let ent = [1.0, 1.0, 1.0 - 0.4 * entropy, 1.0 - 0.75 * entropy];
            let mut rel = [0.0f32; 4];
            for b in 0..4 {
                rel[b] = (self.sv(ids[b]) * 0.01 * tilt[b] * ent[b]).clamp(0.03, 1.5);
            }
            for l in self.lines.iter_mut() {
                let len = l.base as f32 + l.ap.delay() as f32 + l.g_r * (1.0 - 2.0 * l.gp as f32);
                let k = -6.907_755 * len / (t60 * fs);
                let g = [
                    (k / rel[0]).exp().min(0.99995),
                    (k / rel[1]).exp().min(0.99995),
                    (k / rel[2]).exp().min(0.99995),
                    (k / rel[3]).exp().min(0.99995),
                ];
                l.gains = BandGains::from_band_gains(g, &self.band_coefs);
            }
            self.low_coefs = SvfCoefs::new(self.sv(ParamId::LowCut), std::f32::consts::FRAC_1_SQRT_2, fs);
            self.high_coefs = SvfCoefs::new(self.sv(ParamId::HighCut), std::f32::consts::FRAC_1_SQRT_2, fs);
        }

        // ---- Diffusion, dispersion, rotation ------------------------------
        let diff_g = (self.sv(ParamId::Diffusion) * 0.01 * 0.7 * pr.diffusion_scale).clamp(0.0, 0.75);
        let ap_g = ((0.25 + 0.45 * density) * (0.4 + 0.6 * pr.dispersion) + 0.1 * entropy).clamp(0.0, 0.72);
        let coupling = self.sv(ParamId::Coupling) * 0.01 * pr.coupling_scale;
        for k in 0..8 {
            self.rot_phase[k] = (self.rot_phase[k] + rate * pr.rotation_rate * (0.37 + 0.09 * k as f32) * (0.25 + evo) * dt).fract();
            let n = self.rot_noise[k].next(rate * 2.0 * (1.0 + 0.13 * k as f32) * dt);
            let theta = (coupling * FRAC_PI_4 * (1.0 + pr.rotation_depth * evo * (TAU * self.rot_phase[k]).sin() + 0.6 * chaos * n))
                .clamp(0.0, FRAC_PI_2);
            let (s, c) = theta.sin_cos();
            if snap {
                self.rot_c[k] = c;
                self.rot_s[k] = s;
                self.rot_c_inc[k] = 0.0;
                self.rot_s_inc[k] = 0.0;
            } else {
                self.rot_c_inc[k] = (c - self.rot_c[k]) / ctrl as f32;
                self.rot_s_inc[k] = (s - self.rot_s[k]) / ctrl as f32;
            }
        }

        // ---- Pitch ---------------------------------------------------------
        let shimmer = self.sv(ParamId::Shimmer) * 0.01;
        let pn = self.pitch_noise.next(rate * 3.0 * dt);
        if moving || chaos > 0.0 {
            let st = self.sv(ParamId::Interval) + 0.3 * chaos * pn;
            self.pitch_ctl = PitchCtl::new(st, pr.pitch_window_s, fs);
        }
        let alpha_p = (shimmer * pr.shimmer_scale).min(1.0) * PITCH_BUDGET;

        // ---- Grains and time warp -----------------------------------------
        let tw = (self.sv(ParamId::TimeWarp) * 0.01 * pr.warp_scale).clamp(-1.0, 1.0);
        let ga = self.sv(ParamId::GrainAmount) * 0.01;
        let activity = ga.max(0.8 * tw.abs()).clamp(0.0, 1.0);
        let rev = self.sv(ParamId::Reverse) * 0.01;
        let mut dur = self.sv(ParamId::GrainSize) * 0.001 * pr.grain_dur;
        if tw > 0.0 {
            dur *= 1.0 + 2.0 * tw;
        } else {
            dur *= 1.0 + 0.5 * tw;
        }
        self.grain_ctl = GrainCtl {
            rate_hz: if activity > 0.0 {
                ((2.0 + 78.0 * density * density) * pr.grain_rate * (0.35 + 0.65 * activity)).min(MAX_RATE_HZ)
            } else {
                0.0
            },
            dur_s: dur,
            jitter: (pr.grain_jitter * (0.5 + chaos)).clamp(0.0, 1.0),
            reverse: 1.0 - (1.0 - rev) * (1.0 - pr.grain_reverse_bias) * (1.0 - (-tw).max(0.0)),
            lookback_s: pr.grain_lookback_s + 0.3 * tw.max(0.0),
            speed: if tw > 0.0 { 1.0 / (1.0 + tw) } else { 1.0 },
            alt_speed: 2.0f32.powf(self.sv(ParamId::Interval) / 12.0),
            alt_prob: shimmer * 0.6,
            detune: chaos * 0.04,
            skew: pr.grain_skew + ((if tw < 0.0 { 0.8 } else { 0.65 }) - pr.grain_skew) * tw.abs(),
            cross: pr.grain_cross,
            spread: 1.0,
        };
        let alpha_g = (activity * pr.grain_loop).min(1.0) * GRAIN_BUDGET;
        // Time Warp is a wet-side gesture as much as a loop one: its swells
        // are tapped straight to the output so they are heard at once.
        let grain_tap = (ga * pr.grain_tap + 0.9 * tw.abs()).min(1.5);

        // ---- Resonators ----------------------------------------------------
        let resonance = self.sv(ParamId::Resonance) * 0.01;
        if resonance > 0.0 || self.alpha_r.value() > 0.0 {
            if moving || !self.res_active {
                let root = (self.sv(ParamId::Root) + 12.0 * pr.res_octave).max(12.0);
                let inh = self.sv(ParamId::Inharmonicity) * 0.01;
                self.res_ctl = ResonatorCtl::new(root, inh, pr.res_alien, 0.3, fs);
                self.res_drive = 0.25 + 1.5 * resonance;
            }
            self.res_active = true;
        } else if self.res_active {
            self.res_active = false;
            self.res.clear();
        }
        let alpha_r = resonance * RES_BUDGET;
        let res_tap = resonance * RES_TAP_GAIN * pr.res_tap;

        // ---- Entropy -------------------------------------------------------
        self.fold_k = 0.5 + 3.0 * entropy;

        // ---- Spectral layer and freeze --------------------------------------
        let blur = self.sv(ParamId::Blur) * 0.01;
        if moving {
            let tau = smear_seconds(blur, pr.smear_scale);
            let hop = self.spectral.hop() as f32;
            let ids = [ParamId::BandLow, ParamId::BandLowMid, ParamId::BandHighMid, ParamId::BandHigh];
            for b in 0..4 {
                let rel = (self.sv(ids[b]) * 0.01).clamp(0.1, 1.0);
                self.spec_ctl.retain[b] = (-hop / (tau * rel * fs)).exp();
            }
            self.spec_ctl.jitter = 0.02 * blur.min(0.01) * 100.0 + 0.3 * blur;
        }
        let freeze_on = self.spectral.state() != FreezeState::Live;
        let fstep = dt / FREEZE_FADE_S;
        self.freeze_mix = if freeze_on { (self.freeze_mix + fstep).min(1.0) } else { (self.freeze_mix - fstep).max(0.0) };
        if snap {
            self.freeze_mix = if freeze_on { 1.0 } else { 0.0 };
        }
        let s = (self.sv(ParamId::Spectral) * 0.01 + pr.spectral_floor).clamp(0.0, 1.0);
        let s_eff = s + self.freeze_mix * (0.5 + 0.5 * s - s);
        let (spec_g, tank_g) = if s_eff <= 0.0 {
            (0.0, 1.0)
        } else if s_eff >= 1.0 {
            (1.0, 0.0)
        } else {
            (s_eff * FRAC_PI_2).sin_cos()
        };

        // ---- Output stage ----------------------------------------------------
        self.motion_phase = (self.motion_phase + rate * 0.33 * dt).fract();
        let motion = 1.0 - pr.stereo_motion * (0.3 + 0.7 * evo) * (0.5 - 0.5 * (TAU * self.motion_phase).cos());
        let width = (self.sv(ParamId::Width) * 0.01 * pr.width_scale * motion).clamp(0.0, 2.0);
        let phi = FRAC_PI_4 * (1.0 - pr.tank_pan.clamp(0.0, 1.0));
        let (pan_b, pan_a) = phi.sin_cos();
        // Steady-state tank level grows with the square root of the decay
        // time; compensating half of that (fourth root) keeps long decays
        // from swamping the mix without making short ones thin.
        let t_eff = (self.sv(ParamId::Decay) * pr.decay_scale).clamp(0.3, 120.0);
        let comp = (MAKEUP_REF_DECAY_S / t_eff).powf(0.25);
        let trim = db_to_gain(self.sv(ParamId::Output)) * WET_MAKEUP * comp;
        let mix = self.sv(ParamId::Mix) * 0.01;
        let (wet_g, dry_g) = if mix <= 0.0 {
            (0.0, 1.0)
        } else if mix >= 1.0 {
            (1.0, 0.0)
        } else {
            (mix * FRAC_PI_2).sin_cos()
        };
        let pre_d = (self.sv(ParamId::Predelay) * 0.001 * fs).round();

        let set = |r: &mut Ramp, v: f32| {
            if snap {
                r.snap(v)
            } else {
                r.set(v)
            }
        };
        set(&mut self.diff_g, diff_g);
        set(&mut self.ap_g, ap_g);
        set(&mut self.alpha_p, alpha_p);
        set(&mut self.alpha_g, alpha_g);
        set(&mut self.grain_tap, grain_tap);
        set(&mut self.alpha_r, alpha_r);
        set(&mut self.res_tap, res_tap);
        set(&mut self.alpha_e, entropy);
        set(&mut self.tank_g, tank_g);
        set(&mut self.spec_g, spec_g);
        set(&mut self.width, width);
        set(&mut self.pan_a, pan_a * std::f32::consts::SQRT_2);
        set(&mut self.pan_b, pan_b * std::f32::consts::SQRT_2);
        set(&mut self.trim, trim);
        set(&mut self.dry_g, dry_g);
        set(&mut self.wet_g, wet_g);
        set(&mut self.pre_d, pre_d);
    }

    /// Reads one line at nominal delay `d` through its gravity read head.
    #[inline]
    fn read_line(line: &Line, d: f64) -> f32 {
        let r = line.g_r as f64;
        let off = r * (1.0 - 2.0 * line.gp);
        let y = line.ring.read_cubic(d + off);
        if line.g_x < 1.0 {
            let old = line.ring.read_cubic(d + off + line.g_jump as f64 * r);
            old + (y - old) * line.g_x
        } else {
            y
        }
    }

    /// Processes audio in place. `left` and `right` must have equal length.
    /// Any block length is accepted; the result does not depend on how a
    /// stream is split into calls.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            if self.counter.is_multiple_of(self.ctrl as u64) {
                self.control_tick(false);
            }
            self.counter += 1;
            let (l, r) = self.tick(left[i], right[i]);
            left[i] = l;
            right[i] = r;
        }
    }

    #[inline]
    fn tick(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        // ---- Input -----------------------------------------------------------
        let dry_l = if in_l.is_finite() { in_l } else { 0.0 };
        let dry_r = if in_r.is_finite() { in_r } else { 0.0 };
        let send = self.send.next();
        // Subnormal input would drag the whole wet path into slow subnormal
        // arithmetic; it is inaudible, so it does not enter the wet path.
        // (The dry path keeps it: Mix 0 is the exact input.)
        let wet_in = |x: f32| if x.abs() < 1.0e-20 { 0.0 } else { x.clamp(-SEND_LIMIT, SEND_LIMIT) };
        let xl = self.in_dc[0].hp(wet_in(dry_l) * send, self.in_dc_coef);
        let xr = self.in_dc[1].hp(wet_in(dry_r) * send, self.in_dc_coef);
        self.pre[0].write(xl);
        self.pre[1].write(xr);
        let pd = self.pre_d.next() as f64 + 1.0;
        let mut dl = self.pre[0].read_linear(pd);
        let mut dr = self.pre[1].read_linear(pd);
        let dg = self.diff_g.next();
        for k in 0..4 {
            dl = self.diff[0][k].process(dl, dg);
            dr = self.diff[1][k].process(dr, dg);
        }

        // ---- Read all lines --------------------------------------------------
        let ap_g = self.ap_g.next();
        let in_transition = self.xfade < 1.0;
        let xf = self.xfade;
        let mut u = [0.0f32; LINES];
        let gx_inc = self.grav_x_inc;
        for (i, line) in self.lines.iter_mut().enumerate() {
            let mut y = Self::read_line(line, line.d);
            if in_transition {
                let old = Self::read_line(line, line.d_old);
                y = old + (y - old) * xf;
            }
            if line.g_inc != 0.0 {
                line.gp += line.g_inc;
                if line.gp >= 1.0 {
                    line.gp -= 1.0;
                    line.g_jump = -2.0;
                    line.g_x = 0.0;
                } else if line.gp < 0.0 {
                    line.gp += 1.0;
                    line.g_jump = 2.0;
                    line.g_x = 0.0;
                }
            }
            if line.g_x < 1.0 {
                line.g_x = (line.g_x + gx_inc).min(1.0);
            }
            line.d += line.d_inc;
            y = line.ap.process(y, ap_g);
            y = line.band.process(y, &line.gains, &self.band_coefs);
            u[i] = line.dc.hp(y, self.loop_dc_coef);
        }
        if in_transition {
            self.xfade = (self.xfade + self.xfade_inc).min(1.0);
        }

        // ---- Stereo taps (before mixing) -------------------------------------
        let (mut a_l, mut a_r, mut b_l, mut b_r) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for i in 0..8 {
            a_l += TAP_L[i] * u[i];
            a_r += tap_r(i) * u[i];
            b_l += TAP_L[i + 8] * u[i + 8];
            b_r += tap_r(i + 8) * u[i + 8];
        }
        let pan_a = self.pan_a.next();
        let pan_b = self.pan_b.next();
        let mut wl = 0.25 * (pan_a * a_l + pan_b * b_l);
        let mut wr = 0.25 * (pan_b * a_r + pan_a * b_r);

        // ---- Orthogonal mixing -------------------------------------------------
        {
            let (a, b) = u.split_at_mut(8);
            hadamard8(a);
            hadamard8(b);
            for k in 0..8 {
                self.rot_c[k] += self.rot_c_inc[k];
                self.rot_s[k] += self.rot_s_inc[k];
                let (c, s) = (self.rot_c[k], self.rot_s[k]);
                let (x, y) = (a[k], b[k]);
                a[k] = c * x - s * y;
                b[k] = s * x + c * y;
            }
        }
        for (i, v) in u.iter_mut().enumerate() {
            *v += 0.25 * (INJ_L[i] * dl + inj_r(i) * dr);
        }

        // ---- Replacement transforms --------------------------------------------
        let alpha_p = self.alpha_p.next();
        if alpha_p > 0.0 {
            for (k, &i) in PITCH_LINES.iter().enumerate() {
                let t = u[i];
                let s = self.pitch[k].process(t, &self.pitch_ctl, &self.hann);
                u[i] = t + alpha_p * (s - t);
            }
        } else {
            for (k, &i) in PITCH_LINES.iter().enumerate() {
                // Keep the history current so the shifter fades in cleanly.
                let _ = self.pitch[k].process(u[i], &self.pitch_ctl, &self.hann);
            }
        }

        let alpha_g = self.alpha_g.next();
        let grain_tap = self.grain_tap.next();
        let g = self.grains.process(u[GRAIN_SRC[0]], u[GRAIN_SRC[1]], &self.grain_ctl, &self.hann);
        if alpha_g > 0.0 {
            for (k, &i) in GRAIN_LINES.iter().enumerate() {
                u[i] += alpha_g * (g.bus[k] - u[i]);
            }
        }
        wl += grain_tap * g.tap_l;
        wr += grain_tap * g.tap_r;

        let alpha_r = self.alpha_r.next();
        let res_tap = self.res_tap.next();
        if self.res_active {
            let mut ring = [0.0f32; 4];
            for (k, &i) in RES_LINES.iter().enumerate() {
                let t = u[i];
                let y = self.res.process(k, soft(t, self.res_drive), &self.res_ctl);
                u[i] = t + alpha_r * (y - t);
                ring[k] = y;
            }
            // The ringing partials are also tapped straight to the wet
            // output (outside the loop), so the tuning is heard at once
            // instead of emerging over seconds.
            wl += res_tap * (ring[0] + ring[3]);
            wr += res_tap * (ring[1] + ring[2]);
        }

        let alpha_e = self.alpha_e.next();
        if alpha_e > 0.0 {
            for &i in FOLD_LINES.iter() {
                let t = u[i];
                u[i] = t + alpha_e * (fold(t, self.fold_k) - t);
            }
        }

        // ---- Safety and write ----------------------------------------------------
        let mut ms = 0.0f32;
        for v in u.iter() {
            ms += v * v;
        }
        let gr = self.limiter.process(ms * (1.0 / LINES as f32));
        let mut poisoned = false;
        for (line, v) in self.lines.iter_mut().zip(u.iter()) {
            let drive = *v * gr;
            let w = tank_clip(drive);
            if w.is_finite() {
                self.meter.tank_drive = self.meter.tank_drive.max(drive.abs());
                self.meter.tank_peak = self.meter.tank_peak.max(w.abs());
                line.ring.write(if w.abs() < 1.0e-20 { 0.0 } else { w });
            } else {
                line.ring.write(0.0);
                poisoned = true;
            }
        }

        // ---- Wet output ------------------------------------------------------------
        wl = self.low_cut[0].hp(wl, &self.low_coefs);
        wr = self.low_cut[1].hp(wr, &self.low_coefs);
        wl = self.high_cut[0].lp(wl, &self.high_coefs);
        wr = self.high_cut[1].lp(wr, &self.high_coefs);
        let (sl, sr) = self.spectral.process(wl, wr, &self.spec_ctl);
        let tank_g = self.tank_g.next();
        let spec_g = self.spec_g.next();
        wl = wl * tank_g + sl * spec_g;
        wr = wr * tank_g + sr * spec_g;
        let width = self.width.next();
        let mid = 0.5 * (wl + wr);
        let side = 0.5 * (wl - wr) * width;
        let trim = self.trim.next();
        wl = (mid + side) * trim;
        wr = (mid - side) * trim;
        if !(wl.is_finite() && wr.is_finite()) {
            wl = 0.0;
            wr = 0.0;
            poisoned = true;
        }
        let lim = self.wet_lim.process(wl.abs().max(wr.abs()));
        wl *= lim;
        wr *= lim;

        if poisoned {
            // A non-finite value reached the tank or the wet path. This is a
            // defect, never a normal state: clear everything (bounded) and
            // report it through the meter.
            self.clear_audio();
            self.poison_resets = self.poison_resets.wrapping_add(1);
            wl = 0.0;
            wr = 0.0;
        }

        // ---- Mix and bypass -----------------------------------------------------------
        let dry_g = self.dry_g.next();
        let wet_g = self.wet_g.next();
        let byp = self.bypass.next();
        let (out_l, out_r) = if byp >= 1.0 {
            (dry_l, dry_r)
        } else {
            let ml = dry_l * dry_g + wl * wet_g;
            let mr = dry_r * dry_g + wr * wet_g;
            if byp <= 0.0 {
                (ml, mr)
            } else {
                (ml + (dry_l - ml) * byp, mr + (dry_r - mr) * byp)
            }
        };

        // ---- Bookkeeping ------------------------------------------------------------------
        self.meter.peak_l = self.meter.peak_l.max(out_l.abs());
        self.meter.peak_r = self.meter.peak_r.max(out_r.abs());
        self.meter.wet_gain_min = self.meter.wet_gain_min.min(lim);
        self.meter.loop_gain_min = self.meter.loop_gain_min.min(gr);
        if wl.abs() + wr.abs() + dry_l.abs() + dry_r.abs() < 1.0e-7 && ms < 1.0e-13 {
            self.quiet_run += 1;
        } else {
            self.quiet_run = 0;
        }
        (out_l, out_r)
    }
}

/// Tail estimate from parameter values alone, for hosts that ask before
/// the plugin is activated. Infinite when Freeze is on.
pub fn tail_estimate(values: &ParamValues, sample_rate: f64) -> Tail {
    if values.get(ParamId::Freeze) >= 0.5 {
        return Tail::Infinite;
    }
    let pr = &MODES[(values.plain(ParamId::Mode) as usize).min(MODES.len() - 1)];
    let tilt = pr.tilt_low.max(pr.tilt_low_mid).max(pr.tilt_high_mid).max(pr.tilt_high);
    let band = [ParamId::BandLow, ParamId::BandLowMid, ParamId::BandHighMid, ParamId::BandHigh]
        .iter()
        .map(|b| values.plain(*b) as f32 / 100.0)
        .fold(0.03f32, f32::max);
    let t60 = values.plain(ParamId::Decay) as f32 * pr.decay_scale * (band * tilt).clamp(0.03, 1.5);
    let smear = smear_seconds(values.plain(ParamId::Blur) as f32 / 100.0, pr.smear_scale);
    let secs = values.plain(ParamId::Predelay) as f32 * 0.001 + t60 * 1.5 + smear * 7.0 + 2.0;
    Tail::Samples((secs as f64 * sample_rate) as u64)
}

/// Spectral smear time in seconds for a blur amount in `0..=1`.
fn smear_seconds(blur: f32, scale: f32) -> f32 {
    (0.06 * 100.0f32.powf(blur.clamp(0.0, 1.0)) * scale.max(0.05)).min(30.0)
}

/// Deterministic helper for tests and tools: white noise in `[-1, 1)`.
pub fn test_noise(seed: u64, n: usize) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    (0..n).map(|_| rng.bipolar()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hadamard_is_orthonormal() {
        for k in 0..8 {
            let mut v = [0.0f32; 8];
            v[k] = 1.0;
            hadamard8(&mut v);
            let e: f32 = v.iter().map(|x| x * x).sum();
            assert!((e - 1.0).abs() < 1e-5);
            hadamard8(&mut v);
            for (j, x) in v.iter().enumerate() {
                assert!((x - if j == k { 1.0 } else { 0.0 }).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn injection_and_tap_vectors_are_orthogonal_per_tank() {
        for base in [0usize, 8] {
            let (mut inj, mut tap) = (0.0, 0.0);
            for i in base..base + 8 {
                inj += INJ_L[i] * inj_r(i);
                tap += TAP_L[i] * tap_r(i);
            }
            assert_eq!(inj, 0.0);
            assert_eq!(tap, 0.0);
        }
    }

    #[test]
    fn contractions_never_amplify() {
        for k in 0..2000 {
            let x = (k as f32 - 1000.0) * 0.01;
            for p in [0.5f32, 1.0, 3.5] {
                assert!(fold(x, p).abs() <= x.abs() + 1e-7);
                assert!(soft(x, p).abs() <= x.abs() + 1e-7);
            }
        }
    }

    #[test]
    fn rejects_unsupported_specs() {
        let v = ParamValues::default();
        for sr in [0.0, 500.0, 999.9, 768_000.5, 1.0e9, f64::NAN, f64::INFINITY, -48_000.0] {
            assert!(matches!(
                Engine::new(PrepareSpec { sample_rate: sr, max_block: 256 }, &v),
                Err(PrepareError::UnsupportedSampleRate(_))
            ));
        }
        for mb in [0usize, MAX_BLOCK + 1] {
            assert!(matches!(
                Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: mb }, &v),
                Err(PrepareError::UnsupportedBlockSize(_))
            ));
        }
        assert!(Engine::new(PrepareSpec { sample_rate: 44_100.0, max_block: 1 }, &v).is_ok());
    }
}
