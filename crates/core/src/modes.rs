//! The ten algorithm modes.
//!
//! A mode is a *routing profile*: relative tank proportions, band tilt,
//! coupling, motion shape and the way each transform responds. It is not a
//! preset: selecting a mode never overwrites user parameters. All fields are
//! continuous so the engine can morph between profiles; tank proportions
//! additionally trigger a read-head crossfade.
//!
//! Documented mode baselines (active even when the related amount is zero):
//! * Event Horizon and Ascension carry a small gravity bias (sinking/rising
//!   drift) because their identity is a pitch direction.
//! * Singularity adds a floor to the spectral blend.
//!
//! Every other transform is inactive at amount zero in every mode.

use crate::params::MODE_COUNT;

macro_rules! profile {
    ($( $(#[$doc:meta])* $name:ident ),* $(,)?) => {
        /// Routing profile of one mode.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct ModeProfile {
            $( $(#[$doc])* pub $name: f32, )*
        }

        impl ModeProfile {
            /// Moves every field a fraction `k` of the way to `target`.
            pub fn blend_toward(&mut self, target: &ModeProfile, k: f32) {
                $( self.$name += (target.$name - self.$name) * k; )*
            }
        }
    };
}

profile! {
    /// Tank A delay scale.
    size_a,
    /// Tank B delay scale.
    size_b,
    /// Multiplier on the nominal decay time.
    decay_scale,
    /// Relative decay of the low band.
    tilt_low,
    /// Relative decay of the low-mid band.
    tilt_low_mid,
    /// Relative decay of the high-mid band.
    tilt_high_mid,
    /// Relative decay of the high band.
    tilt_high,
    /// Multiplier on the Coupling parameter.
    coupling_scale,
    /// Rotation LFO rate relative to Motion rate.
    rotation_rate,
    /// Rotation angle swing driven by Evolution.
    rotation_depth,
    /// Delay modulation depth scale.
    mod_depth,
    /// Delay LFO rate relative to Motion rate.
    mod_rate,
    /// Delay LFO shape: 0 sine, 1 strongly skewed.
    mod_asym,
    /// Input diffusion coefficient scale.
    diffusion_scale,
    /// In-loop allpass (dispersion) amount, 0..1.
    dispersion,
    /// Multiplier on Shimmer.
    shimmer_scale,
    /// Pitch sweep window in seconds.
    pitch_window_s,
    /// Added to Gravity (documented baseline).
    gravity_bias,
    /// Multiplier on grain start rate.
    grain_rate,
    /// Multiplier on grain duration.
    grain_dur,
    /// Grain timing/duration/position jitter, 0..1.
    grain_jitter,
    /// Added to the Reverse probability once grains are active.
    grain_reverse_bias,
    /// Grain window attack position (0.5 symmetric).
    grain_skew,
    /// Probability a grain reads the opposite tank.
    grain_cross,
    /// Grain look-back in seconds.
    grain_lookback_s,
    /// Level of the direct grain tap in the wet output.
    grain_tap,
    /// Multiplier on the in-loop grain replacement.
    grain_loop,
    /// Multiplier on Time Warp.
    warp_scale,
    /// Inharmonic target series: 0 stretched, 1 alien.
    res_alien,
    /// Resonator root offset in octaves.
    res_octave,
    /// Level of the direct resonator tap in the wet output.
    res_tap,
    /// Multiplier on Entropy.
    entropy_scale,
    /// Added to the Spectral blend (documented baseline).
    spectral_floor,
    /// Multiplier on the spectral smear time.
    smear_scale,
    /// Multiplier on Width.
    width_scale,
    /// Depth of the slow inward stereo motion.
    stereo_motion,
    /// 0: both tanks feed both sides equally. 1: tank A left, tank B right.
    tank_pan,
}

const BASE: ModeProfile = ModeProfile {
    size_a: 1.0,
    size_b: 1.0,
    decay_scale: 1.0,
    tilt_low: 1.0,
    tilt_low_mid: 1.0,
    tilt_high_mid: 1.0,
    tilt_high: 1.0,
    coupling_scale: 1.0,
    rotation_rate: 1.0,
    rotation_depth: 0.5,
    mod_depth: 1.0,
    mod_rate: 1.0,
    mod_asym: 0.0,
    diffusion_scale: 1.0,
    dispersion: 0.45,
    shimmer_scale: 1.0,
    pitch_window_s: 0.06,
    gravity_bias: 0.0,
    grain_rate: 1.0,
    grain_dur: 1.0,
    grain_jitter: 0.4,
    grain_reverse_bias: 0.0,
    grain_skew: 0.5,
    grain_cross: 0.0,
    grain_lookback_s: 0.15,
    grain_tap: 0.5,
    grain_loop: 1.0,
    warp_scale: 1.0,
    res_alien: 0.0,
    res_octave: 0.0,
    res_tap: 1.0,
    entropy_scale: 1.0,
    spectral_floor: 0.0,
    smear_scale: 1.0,
    width_scale: 1.0,
    stereo_motion: 0.0,
    tank_pan: 0.0,
};

/// Profiles indexed by stable mode value.
pub static MODES: [ModeProfile; MODE_COUNT] = [
    // 0 Nebula: dense, slow, neutral.
    BASE,
    // 1 Event Horizon: sinking, dark, inward.
    ModeProfile {
        size_a: 1.15,
        size_b: 1.25,
        tilt_low: 1.1,
        tilt_high_mid: 0.7,
        tilt_high: 0.45,
        coupling_scale: 1.2,
        shimmer_scale: 1.5,
        pitch_window_s: 0.09,
        gravity_bias: -0.25,
        width_scale: 0.85,
        stereo_motion: 0.6,
        ..BASE
    },
    // 2 Ascension: rising, bright, wide.
    ModeProfile {
        size_a: 0.9,
        size_b: 1.0,
        tilt_low: 0.8,
        tilt_high_mid: 1.05,
        tilt_high: 0.9,
        shimmer_scale: 1.4,
        pitch_window_s: 0.055,
        gravity_bias: 0.2,
        width_scale: 1.25,
        ..BASE
    },
    // 3 Quantum Foam: short tanks, scattered particulate grains.
    ModeProfile {
        size_a: 0.55,
        size_b: 0.62,
        decay_scale: 0.8,
        mod_depth: 1.5,
        diffusion_scale: 0.7,
        grain_rate: 2.0,
        grain_dur: 0.35,
        grain_jitter: 1.0,
        grain_reverse_bias: 0.35,
        grain_cross: 0.5,
        grain_lookback_s: 0.1,
        grain_tap: 1.0,
        grain_loop: 1.5,
        ..BASE
    },
    // 4 Dark Matter: long, band-limited, low partials.
    ModeProfile {
        size_a: 1.5,
        size_b: 1.65,
        decay_scale: 1.25,
        tilt_low: 1.2,
        tilt_high_mid: 0.55,
        tilt_high: 0.22,
        rotation_rate: 0.5,
        dispersion: 0.7,
        shimmer_scale: 0.8,
        res_octave: -1.0,
        width_scale: 0.9,
        ..BASE
    },
    // 5 Wormhole: reverse grains, asymmetric windows, opposing reinjection.
    ModeProfile {
        size_a: 1.1,
        size_b: 1.3,
        grain_dur: 1.6,
        grain_reverse_bias: 0.6,
        grain_skew: 0.8,
        grain_cross: 1.0,
        grain_lookback_s: 0.3,
        grain_tap: 0.9,
        grain_loop: 1.3,
        warp_scale: 1.3,
        tank_pan: 0.4,
        ..BASE
    },
    // 6 Hyperspace: fast rotation, asymmetric delay motion, warp.
    ModeProfile {
        size_a: 0.85,
        size_b: 1.05,
        coupling_scale: 1.3,
        rotation_rate: 4.0,
        rotation_depth: 1.0,
        mod_depth: 3.0,
        mod_rate: 6.0,
        mod_asym: 1.0,
        warp_scale: 1.6,
        width_scale: 1.15,
        ..BASE
    },
    // 7 Parallel Universe: two unequal, loosely coupled depths.
    ModeProfile {
        size_a: 0.55,
        size_b: 1.8,
        coupling_scale: 0.6,
        rotation_rate: 1.5,
        tank_pan: 0.8,
        ..BASE
    },
    // 8 Singularity: spectral layer emphasized, very long smooth tail.
    ModeProfile {
        size_a: 1.4,
        size_b: 1.5,
        decay_scale: 1.6,
        tilt_high_mid: 0.9,
        tilt_high: 0.7,
        mod_depth: 0.6,
        dispersion: 0.8,
        spectral_floor: 0.4,
        smear_scale: 4.0,
        ..BASE
    },
    // 9 Alien Cathedral: inharmonic partials, dispersive, long.
    ModeProfile {
        size_a: 1.3,
        size_b: 1.45,
        decay_scale: 1.3,
        tilt_low: 0.9,
        tilt_high: 0.8,
        diffusion_scale: 1.2,
        dispersion: 1.0,
        res_alien: 1.0,
        ..BASE
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_distinct_and_bounded() {
        for (i, a) in MODES.iter().enumerate() {
            for b in MODES.iter().skip(i + 1) {
                assert_ne!(a, b);
            }
            assert!(a.size_a >= 0.5 && a.size_b <= 1.8);
            assert!(a.dispersion >= 0.0 && a.dispersion <= 1.0);
            assert!(a.pitch_window_s >= 0.02 && a.pitch_window_s <= 0.1);
            assert!(a.grain_lookback_s >= 0.08 && a.grain_lookback_s <= 0.5);
            assert!(a.gravity_bias.abs() <= 0.25);
        }
    }

    #[test]
    fn blend_reaches_target() {
        let mut p = MODES[0];
        for _ in 0..200 {
            p.blend_toward(&MODES[6], 0.1);
        }
        assert!((p.rotation_rate - MODES[6].rotation_rate).abs() < 1e-3);
        assert!((p.size_b - MODES[6].size_b).abs() < 1e-3);
    }
}
