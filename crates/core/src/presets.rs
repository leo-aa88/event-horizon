//! The thirteen factory presets.
//!
//! Each preset is a mode plus a few physical overrides on top of the
//! descriptor defaults. Freeze is always off in a factory preset: capturing
//! is something the player does on purpose.

use crate::params::{ParamId as P, ParamValues};

/// One factory preset.
#[derive(Clone, Copy, Debug)]
pub struct FactoryPreset {
    pub name: &'static str,
    pub description: &'static str,
    /// Stable mode value.
    pub mode: u8,
    /// Physical overrides.
    pub overrides: &'static [(P, f64)],
}

impl FactoryPreset {
    /// Full parameter set of this preset (defaults + mode + overrides).
    pub fn values(&self) -> ParamValues {
        let mut v = ParamValues::default().with(P::Mode, self.mode as f64);
        for (id, plain) in self.overrides {
            v.set_plain(*id, *plain);
        }
        v.set_plain(P::Freeze, 0.0);
        v.set_plain(P::Bypass, 0.0);
        v
    }
}

/// Factory presets in menu order.
pub static FACTORY: [FactoryPreset; 13] = [
    FactoryPreset {
        name: "Interstellar Void",
        description: "An enormous, slow, almost static space. Play one chord and wait.",
        mode: 0,
        overrides: &[
            (P::Decay, 45.0),
            (P::Size, 3.3),
            (P::Diffusion, 98.0),
            (P::Chaos, 10.0),
            (P::Mix, 55.0),
            (P::Shimmer, 8.0),
        ],
    },
    FactoryPreset {
        name: "Before Creation",
        description: "Dark, heavy and slowly sinking an octave at a time.",
        mode: 4,
        overrides: &[
            (P::Decay, 35.0),
            (P::HighCut, 2200.0),
            (P::Interval, -12.0),
            (P::Shimmer, 30.0),
            (P::Entropy, 45.0),
            (P::Mix, 55.0),
        ],
    },
    FactoryPreset {
        name: "The Ninth Heaven",
        description: "Bright octave cascades climbing out of every note.",
        mode: 2,
        overrides: &[
            (P::Decay, 30.0),
            (P::Interval, 12.0),
            (P::Shimmer, 55.0),
            (P::Spectral, 20.0),
            (P::Width, 125.0),
            (P::Mix, 50.0),
        ],
    },
    FactoryPreset {
        name: "Dying Star",
        description: "The tail collapses downward and inward as it fades.",
        mode: 1,
        overrides: &[
            (P::Decay, 26.0),
            (P::Interval, -12.0),
            (P::Shimmer, 60.0),
            (P::Gravity, -65.0),
            (P::HighCut, 4500.0),
            (P::Mix, 55.0),
        ],
    },
    FactoryPreset {
        name: "Extraterrestrial Ocean",
        description: "Restless, warped reflections that keep moving.",
        mode: 6,
        overrides: &[
            (P::Evolution, 60.0),
            (P::ModRate, 0.22),
            (P::Gravity, 40.0),
            (P::TimeWarp, 35.0),
            (P::Decay, 18.0),
        ],
    },
    FactoryPreset {
        name: "Beyond the Veil",
        description: "Reverse grains swell up before each sound recedes.",
        mode: 5,
        overrides: &[
            (P::Reverse, 85.0),
            (P::GrainAmount, 55.0),
            (P::GrainSize, 180.0),
            (P::TimeWarp, -70.0),
            (P::Mix, 55.0),
        ],
    },
    FactoryPreset {
        name: "Cosmic Microwave Background",
        description: "A dense cloud of tiny scattered particles.",
        mode: 3,
        overrides: &[
            (P::GrainAmount, 80.0),
            (P::Density, 90.0),
            (P::GrainSize, 22.0),
            (P::Chaos, 80.0),
            (P::Entropy, 55.0),
        ],
    },
    FactoryPreset {
        name: "Non-Euclidean Temple",
        description: "Inharmonic resonances ring on an A. Change Resonance note to retune it.",
        mode: 9,
        overrides: &[
            (P::Resonance, 55.0),
            (P::Inharmonicity, 85.0),
            (P::Root, 45.0),
            (P::Decay, 33.0),
            (P::Size, 2.8),
        ],
    },
    FactoryPreset {
        name: "Heat Death",
        description: "A very long tail that loses its highs and detail on every pass.",
        mode: 4,
        overrides: &[
            (P::Decay, 100.0),
            (P::Entropy, 65.0),
            (P::HighCut, 1600.0),
            (P::BandHigh, 12.0),
            (P::Mix, 60.0),
        ],
    },
    FactoryPreset {
        name: "Eternal Dawn",
        description: "Gentle rising fifths over a wide, clear space.",
        mode: 2,
        overrides: &[
            (P::Interval, 7.0),
            (P::Shimmer, 30.0),
            (P::Decay, 25.0),
            (P::Width, 110.0),
            (P::Mix, 42.0),
        ],
    },
    FactoryPreset {
        name: "Time Dilation",
        description: "A near and a far space, loosely coupled, with stretched replays.",
        mode: 7,
        overrides: &[
            (P::Size, 3.0),
            (P::Coupling, 24.0),
            (P::TimeWarp, 70.0),
            (P::Evolution, 55.0),
            (P::Decay, 38.0),
        ],
    },
    FactoryPreset {
        name: "The Universe Dreaming",
        description: "Spectral haze. Play a chord, then press Freeze to hold it.",
        mode: 8,
        overrides: &[
            (P::Spectral, 75.0),
            (P::Blur, 30.0),
            (P::Decay, 65.0),
            (P::Evolution, 35.0),
            (P::Mix, 60.0),
        ],
    },
    FactoryPreset {
        name: "Init / Safe Space",
        description: "A plain, short, clean starting point.",
        mode: 0,
        overrides: &[
            (P::Decay, 6.0),
            (P::Mix, 25.0),
            (P::Shimmer, 0.0),
            (P::Entropy, 0.0),
            (P::Spectral, 0.0),
            (P::Chaos, 0.0),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thirteen_unique_presets_with_freeze_off() {
        assert_eq!(FACTORY.len(), 13);
        for (i, a) in FACTORY.iter().enumerate() {
            assert!(!a.name.is_empty() && !a.description.is_empty());
            assert!((a.mode as usize) < crate::MODE_COUNT);
            let va = a.values();
            assert_eq!(va.plain(P::Freeze), 0.0);
            assert_eq!(va.plain(P::Bypass), 0.0);
            assert_eq!(va.plain(P::Mode), a.mode as f64);
            for (id, plain) in a.overrides {
                let d = id.desc();
                assert!(*plain >= d.min && *plain <= d.max, "{} {}", a.name, d.key);
                assert!(
                    (va.plain(*id) - *plain).abs() < 1e-6,
                    "{} {}",
                    a.name,
                    d.key
                );
            }
            for b in FACTORY.iter().skip(i + 1) {
                assert_ne!(a.name, b.name);
                assert_ne!(va, b.values(), "{} == {}", a.name, b.name);
            }
        }
    }

    /// The preset table is part of the documented product: pin the contract
    /// values from the design document.
    #[test]
    fn contract_values() {
        let by = |n: &str| FACTORY.iter().find(|p| p.name == n).unwrap().values();
        assert_eq!(by("Interstellar Void").plain(P::Decay).round(), 45.0);
        assert_eq!(by("Dying Star").plain(P::Interval), -12.0);
        assert_eq!(by("Dying Star").plain(P::Mode), 1.0);
        assert_eq!(by("Non-Euclidean Temple").plain(P::Root), 45.0);
        assert_eq!(by("Heat Death").plain(P::BandHigh), 12.0);
        assert_eq!(by("The Universe Dreaming").plain(P::Mode), 8.0);
        assert_eq!(by("Init / Safe Space").plain(P::Shimmer), 0.0);
        assert_eq!(by("Time Dilation").plain(P::Mode), 7.0);
        assert_eq!(by("Beyond the Veil").plain(P::Mode), 5.0);
        assert_eq!(by("Cosmic Microwave Background").plain(P::Mode), 3.0);
        assert_eq!(by("Extraterrestrial Ocean").plain(P::Mode), 6.0);
    }
}
