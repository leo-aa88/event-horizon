//! Canonical parameter schema.
//!
//! This table is the single source of truth for both plugin formats and the
//! editor. IDs and keys are stable and append-only: never renumber, never
//! reuse, never change a range or default of a released entry.
//!
//! Every parameter is stored and transported as a normalized `f64` in
//! `[0, 1]`. CLAP exposes the *plain* (physical) value, VST3 exposes the
//! normalized value; both conversions go through [`ParamDesc`].

/// Number of parameters in schema version 1.
pub const PARAM_COUNT: usize = 35;

/// Number of algorithm modes (stable enum values `0..=9`).
pub const MODE_COUNT: usize = 10;

/// Stable parameter identifiers. The discriminant is the public ID used by
/// both ABIs; `index()` is `id - 1`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParamId {
    Mode = 1,
    Size = 2,
    Decay = 3,
    Predelay = 4,
    Diffusion = 5,
    Mix = 6,
    Width = 7,
    Gravity = 8,
    Shimmer = 9,
    Interval = 10,
    Chaos = 11,
    Entropy = 12,
    TimeWarp = 13,
    Evolution = 14,
    Density = 15,
    Coupling = 16,
    ModRate = 17,
    GrainAmount = 18,
    GrainSize = 19,
    Reverse = 20,
    Resonance = 21,
    Root = 22,
    Inharmonicity = 23,
    Freeze = 24,
    Spectral = 25,
    Blur = 26,
    LowCut = 27,
    HighCut = 28,
    Output = 29,
    BandLow = 30,
    BandLowMid = 31,
    BandHighMid = 32,
    BandHigh = 33,
    Seed = 34,
    Bypass = 35,
}

impl ParamId {
    /// All parameters in ID order.
    pub const ALL: [ParamId; PARAM_COUNT] = [
        ParamId::Mode,
        ParamId::Size,
        ParamId::Decay,
        ParamId::Predelay,
        ParamId::Diffusion,
        ParamId::Mix,
        ParamId::Width,
        ParamId::Gravity,
        ParamId::Shimmer,
        ParamId::Interval,
        ParamId::Chaos,
        ParamId::Entropy,
        ParamId::TimeWarp,
        ParamId::Evolution,
        ParamId::Density,
        ParamId::Coupling,
        ParamId::ModRate,
        ParamId::GrainAmount,
        ParamId::GrainSize,
        ParamId::Reverse,
        ParamId::Resonance,
        ParamId::Root,
        ParamId::Inharmonicity,
        ParamId::Freeze,
        ParamId::Spectral,
        ParamId::Blur,
        ParamId::LowCut,
        ParamId::HighCut,
        ParamId::Output,
        ParamId::BandLow,
        ParamId::BandLowMid,
        ParamId::BandHighMid,
        ParamId::BandHigh,
        ParamId::Seed,
        ParamId::Bypass,
    ];

    /// Public stable ID (1-based).
    #[inline]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Dense array index (`id - 1`).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize - 1
    }

    /// Looks a parameter up by its public ID.
    #[inline]
    pub fn from_id(id: u32) -> Option<ParamId> {
        if (1..=PARAM_COUNT as u32).contains(&id) {
            Some(Self::ALL[id as usize - 1])
        } else {
            None
        }
    }

    /// Looks a parameter up by dense index.
    #[inline]
    pub fn from_index(index: usize) -> Option<ParamId> {
        Self::ALL.get(index).copied()
    }

    /// Looks a parameter up by its stable key.
    pub fn from_key(key: &str) -> Option<ParamId> {
        DESCRIPTORS.iter().find(|d| d.key == key).map(|d| d.id)
    }

    /// The descriptor of this parameter.
    #[inline]
    pub fn desc(self) -> &'static ParamDesc {
        &DESCRIPTORS[self.index()]
    }
}

/// Value domain of a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Continuous, linear mapping.
    Linear,
    /// Continuous, logarithmic mapping (`min > 0`).
    Log,
    /// Integer steps between `min` and `max` inclusive.
    Int,
    /// Enumeration `0..=max` with named values.
    Enum,
    /// Boolean (`0` or `1`).
    Bool,
}

/// Where a control lives in the plugin editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Always-visible macro controls.
    Simple,
    /// Advanced disclosure: space shaping.
    Space,
    /// Advanced disclosure: pitch and motion.
    Motion,
    /// Advanced disclosure: granular.
    Grain,
    /// Advanced disclosure: resonance.
    Resonance,
    /// Advanced disclosure: spectral.
    Spectral,
    /// Advanced disclosure: filters, bands, output.
    Tone,
    /// Standard host bypass, not drawn as a knob.
    Host,
}

/// One row of the canonical schema.
#[derive(Clone, Copy, Debug)]
pub struct ParamDesc {
    pub id: ParamId,
    /// Stable machine key used in state and preset files.
    pub key: &'static str,
    /// Human label.
    pub label: &'static str,
    pub kind: Kind,
    /// Physical minimum.
    pub min: f64,
    /// Physical maximum.
    pub max: f64,
    /// Physical default.
    pub default: f64,
    /// Physical unit suffix (may be empty).
    pub unit: &'static str,
    /// Nominal smoothing time in milliseconds (0 for values that are applied
    /// through a dedicated transition such as mode or freeze).
    pub smoothing_ms: f32,
    /// Host may automate this parameter.
    pub automatable: bool,
    /// This is the standard host bypass parameter.
    pub is_bypass: bool,
    /// Locked against Mutate/Morph unless the user unlocks it.
    pub locked_by_default: bool,
    pub group: Group,
    pub tooltip: &'static str,
}

/// Mode names, indexed by stable enum value.
pub const MODE_NAMES: [&str; MODE_COUNT] = [
    "Nebula",
    "Event Horizon",
    "Ascension",
    "Quantum Foam",
    "Dark Matter",
    "Wormhole",
    "Hyperspace",
    "Parallel Universe",
    "Singularity",
    "Alien Cathedral",
];

#[allow(clippy::too_many_arguments)]
const fn p(
    id: ParamId,
    key: &'static str,
    label: &'static str,
    kind: Kind,
    min: f64,
    max: f64,
    default: f64,
    unit: &'static str,
    smoothing_ms: f32,
    group: Group,
    tooltip: &'static str,
) -> ParamDesc {
    ParamDesc {
        id,
        key,
        label,
        kind,
        min,
        max,
        default,
        unit,
        smoothing_ms,
        automatable: true,
        is_bypass: false,
        locked_by_default: false,
        group,
        tooltip,
    }
}

const fn locked(mut d: ParamDesc) -> ParamDesc {
    d.locked_by_default = true;
    d
}

const fn bypass(mut d: ParamDesc) -> ParamDesc {
    d.is_bypass = true;
    d.locked_by_default = true;
    d
}

use Group as G;
use Kind as K;
use ParamId as P;

/// The canonical descriptor table, in ID order.
#[rustfmt::skip]
pub static DESCRIPTORS: [ParamDesc; PARAM_COUNT] = [
    p(P::Mode, "mode", "Space", K::Enum, 0.0, 9.0, 0.0, "", 0.0, G::Simple,
      "Algorithm: routing profile, tank proportions and transform character."),
    p(P::Size, "size", "Size", K::Linear, 0.5, 4.0, 1.6, "x", 40.0, G::Simple,
      "Scales every tank delay. Large moves crossfade; small moves glide."),
    p(P::Decay, "decay", "Decay", K::Log, 0.3, 120.0, 12.0, "s", 40.0, G::Simple,
      "Nominal RT60. Transforming modes and the safety limiter may shorten extreme tails."),
    p(P::Predelay, "predelay", "Pre-delay", K::Linear, 0.0, 250.0, 20.0, "ms", 50.0, G::Space,
      "Delay before the wet signal starts. Never delays the dry signal."),
    p(P::Diffusion, "diffusion", "Diffusion", K::Linear, 0.0, 100.0, 85.0, "%", 30.0, G::Space,
      "Input smearing before the tanks."),
    locked(p(P::Mix, "mix", "Mix", K::Linear, 0.0, 100.0, 35.0, "%", 20.0, G::Simple,
      "0 % is exact dry, 100 % is wet only. Use 100 % on a send bus.")),
    p(P::Width, "width", "Width", K::Linear, 0.0, 150.0, 100.0, "%", 20.0, G::Simple,
      "Stereo width of the wet signal. 0 % is mono."),
    p(P::Gravity, "gravity", "Gravity", K::Linear, -100.0, 100.0, 0.0, "%", 50.0, G::Simple,
      "Slow recursive pitch drift of the whole tail: negative sinks, positive rises."),
    p(P::Shimmer, "shimmer", "Shimmer", K::Linear, 0.0, 100.0, 15.0, "%", 30.0, G::Simple,
      "Amount of in-loop pitch shifting. Each trip round the tank shifts again."),
    locked(p(P::Interval, "interval", "Pitch interval", K::Linear, -24.0, 24.0, 12.0, "st", 50.0, G::Motion,
      "Shimmer interval in semitones, continuous (cents allowed).")),
    p(P::Chaos, "chaos", "Chaos", K::Linear, 0.0, 100.0, 15.0, "%", 40.0, G::Simple,
      "Seeded random excursions of pitch, grains and tank rotation."),
    p(P::Entropy, "entropy", "Entropy", K::Linear, 0.0, 100.0, 10.0, "%", 40.0, G::Simple,
      "Progressive loss per pass: darkening, blur and bounded folding."),
    p(P::TimeWarp, "time_warp", "Time Warp", K::Linear, -100.0, 100.0, 0.0, "%", 50.0, G::Simple,
      "Negative: reverse micro-swells. Positive: stretched replays and slow swelling."),
    p(P::Evolution, "evolution", "Evolution", K::Linear, 0.0, 100.0, 25.0, "%", 40.0, G::Simple,
      "Depth and speed of slow topology and stereo movement."),
    p(P::Density, "density", "Density", K::Linear, 0.0, 100.0, 65.0, "%", 40.0, G::Space,
      "Reflection density inside the tanks and grain start rate."),
    p(P::Coupling, "coupling", "Coupling", K::Linear, 0.0, 100.0, 45.0, "%", 40.0, G::Space,
      "How strongly the two tanks rotate into each other. 0 % is two separate spaces."),
    p(P::ModRate, "mod_rate", "Motion rate", K::Log, 0.01, 5.0, 0.15, "Hz", 50.0, G::Motion,
      "Base rate of the internal motion oscillators."),
    p(P::GrainAmount, "grain_amount", "Granular", K::Linear, 0.0, 100.0, 0.0, "%", 30.0, G::Grain,
      "Share of the tank that is replaced by grains each pass."),
    p(P::GrainSize, "grain_size", "Grain size", K::Log, 10.0, 250.0, 80.0, "ms", 50.0, G::Grain,
      "Grain duration."),
    p(P::Reverse, "reverse", "Reverse", K::Linear, 0.0, 100.0, 0.0, "%", 30.0, G::Grain,
      "Probability that a grain plays buffered audio backwards."),
    p(P::Resonance, "resonance", "Resonance", K::Linear, 0.0, 100.0, 0.0, "%", 30.0, G::Resonance,
      "Tuned resonators inside the tank. 0 % is completely off."),
    locked(p(P::Root, "root", "Resonance note", K::Int, 24.0, 96.0, 48.0, "", 30.0, G::Resonance,
      "Root note of the resonators (MIDI note number). Automatable.")),
    p(P::Inharmonicity, "inharmonicity", "Inharmonicity", K::Linear, 0.0, 100.0, 0.0, "%", 40.0, G::Resonance,
      "Moves resonator partials from harmonic to inharmonic ratios."),
    locked(p(P::Freeze, "freeze", "Freeze", K::Bool, 0.0, 1.0, 0.0, "", 0.0, G::Simple,
      "Captures the wet spectrum and holds it indefinitely.")),
    p(P::Spectral, "spectral", "Spectral blend", K::Linear, 0.0, 100.0, 15.0, "%", 30.0, G::Spectral,
      "Blend between the tank and the spectral (smeared or frozen) layer."),
    p(P::Blur, "blur", "Spectral blur", K::Linear, 0.0, 100.0, 10.0, "%", 40.0, G::Spectral,
      "Smear time and phase diffusion of the spectral layer."),
    p(P::LowCut, "low_cut", "Low cut", K::Log, 20.0, 1000.0, 60.0, "Hz", 40.0, G::Tone,
      "High-pass on the wet signal."),
    p(P::HighCut, "high_cut", "High cut", K::Log, 500.0, 20000.0, 10000.0, "Hz", 40.0, G::Tone,
      "Low-pass on the wet signal (kept below Nyquist)."),
    locked(p(P::Output, "output", "Wet trim", K::Linear, -24.0, 0.0, -6.0, "dB", 20.0, G::Tone,
      "Level of the wet signal before the mix.")),
    p(P::BandLow, "band_low", "Low decay", K::Linear, 0.0, 100.0, 75.0, "%", 40.0, G::Tone,
      "Decay of the band below 250 Hz relative to Decay."),
    p(P::BandLowMid, "band_low_mid", "Low-mid decay", K::Linear, 0.0, 100.0, 100.0, "%", 40.0, G::Tone,
      "Decay of the 250 Hz to 1 kHz band relative to Decay."),
    p(P::BandHighMid, "band_high_mid", "High-mid decay", K::Linear, 0.0, 100.0, 85.0, "%", 40.0, G::Tone,
      "Decay of the 1 kHz to 4 kHz band relative to Decay."),
    p(P::BandHigh, "band_high", "High decay", K::Linear, 0.0, 100.0, 55.0, "%", 40.0, G::Tone,
      "Decay of the band above 4 kHz relative to Decay."),
    locked(p(P::Seed, "seed", "Seed", K::Int, 0.0, 65535.0, 1337.0, "", 0.0, G::Motion,
      "Seed of all internal randomness. Same seed, same input, same result.")),
    bypass(p(P::Bypass, "bypass", "Bypass", K::Bool, 0.0, 1.0, 0.0, "", 20.0, G::Host,
      "Crossfades to the exact dry signal while the tail keeps running inside.")),
];

impl ParamDesc {
    /// `true` for stepped (non-continuous) parameters.
    #[inline]
    pub fn is_stepped(&self) -> bool {
        matches!(self.kind, Kind::Int | Kind::Enum | Kind::Bool)
    }

    /// Number of discrete steps minus one (`0` for continuous parameters).
    #[inline]
    pub fn step_count(&self) -> u32 {
        if self.is_stepped() {
            (self.max - self.min).round() as u32
        } else {
            0
        }
    }

    /// Normalized default.
    #[inline]
    pub fn default_normalized(&self) -> f64 {
        self.to_normalized(self.default)
    }

    /// Converts a normalized value to the physical domain. The input is
    /// clamped; stepped parameters round to the nearest step.
    pub fn to_plain(&self, normalized: f64) -> f64 {
        let n = if normalized.is_finite() { normalized.clamp(0.0, 1.0) } else { 0.0 };
        match self.kind {
            Kind::Linear => round_sig(self.min + n * (self.max - self.min)),
            Kind::Log => round_sig(self.min * (self.max / self.min).powf(n)),
            Kind::Int | Kind::Enum | Kind::Bool => (self.min + n * (self.max - self.min)).round().clamp(self.min, self.max),
        }
    }

    /// Converts a physical value to normalized. Finite out-of-range values
    /// are clamped; stepped parameters round to the nearest step.
    pub fn to_normalized(&self, plain: f64) -> f64 {
        let v = if plain.is_finite() { plain.clamp(self.min, self.max) } else { self.default };
        match self.kind {
            Kind::Linear => (v - self.min) / (self.max - self.min),
            Kind::Log => (v / self.min).ln() / (self.max / self.min).ln(),
            Kind::Int | Kind::Enum | Kind::Bool => (v.round() - self.min) / (self.max - self.min),
        }
    }

    /// Canonicalizes an incoming normalized value: `None` for NaN/Inf
    /// (ignored), clamped to `[0, 1]`, stepped values snapped to the nearest
    /// step so both ABIs and the editor round identically.
    pub fn sanitize(&self, normalized: f64) -> Option<f64> {
        if !normalized.is_finite() {
            return None;
        }
        let n = normalized.clamp(0.0, 1.0);
        if self.is_stepped() {
            let steps = self.max - self.min;
            Some((n * steps).round() / steps)
        } else {
            Some(n)
        }
    }

    /// Canonicalizes an incoming plain value (CLAP boundary) and returns the
    /// normalized value, or `None` for NaN/Inf.
    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {
        if !plain.is_finite() {
            return None;
        }
        Some(self.to_normalized(plain))
    }

    /// Formats a physical value for display. Allocates; never call on the
    /// audio thread.
    pub fn format_plain(&self, plain: f64) -> String {
        match self.id {
            ParamId::Mode => {
                let i = (plain.round().clamp(0.0, 9.0)) as usize;
                MODE_NAMES[i].to_string()
            }
            ParamId::Root => {
                let n = plain.round().clamp(self.min, self.max) as i32;
                format!("{} ({})", note_name(n), n)
            }
            ParamId::Freeze | ParamId::Bypass => {
                if plain >= 0.5 {
                    "On".to_string()
                } else {
                    "Off".to_string()
                }
            }
            ParamId::Seed => format!("{}", plain.round() as i64),
            ParamId::Interval => format!("{:+.2} st", plain),
            ParamId::Decay => format!("{:.2} s", plain),
            ParamId::Size => format!("{:.2} x", plain),
            ParamId::ModRate => format!("{:.3} Hz", plain),
            ParamId::LowCut | ParamId::HighCut => format!("{:.0} Hz", plain),
            ParamId::Output => format!("{:.1} dB", plain),
            ParamId::Predelay | ParamId::GrainSize => format!("{:.1} ms", plain),
            _ => format!("{:.1} {}", plain, self.unit),
        }
    }

    /// Formats a normalized value for display.
    pub fn format_normalized(&self, normalized: f64) -> String {
        self.format_plain(self.to_plain(normalized))
    }

    /// Parses display text back to a physical value. Accepts a leading
    /// number with any unit suffix, mode names, and `on`/`off`.
    pub fn parse_plain(&self, text: &str) -> Option<f64> {
        let t = text.trim();
        if t.is_empty() || t.len() > 64 {
            return None;
        }
        match self.id {
            ParamId::Mode => {
                if let Some(i) = MODE_NAMES.iter().position(|m| m.eq_ignore_ascii_case(t)) {
                    return Some(i as f64);
                }
            }
            ParamId::Freeze | ParamId::Bypass => {
                if t.eq_ignore_ascii_case("on") {
                    return Some(1.0);
                }
                if t.eq_ignore_ascii_case("off") {
                    return Some(0.0);
                }
            }
            ParamId::Root => {
                // "C3 (48)" form: prefer the number in parentheses.
                if let (Some(a), Some(b)) = (t.find('('), t.find(')')) {
                    if a < b {
                        if let Ok(v) = t[a + 1..b].trim().parse::<f64>() {
                            return finite_clamped(v, self);
                        }
                    }
                }
            }
            _ => {}
        }
        let end = t
            .char_indices()
            .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || ((*c == '-' || *c == '+') && *i == 0) || *c == 'e' || *c == 'E'))
            .map(|(i, _)| i)
            .unwrap_or(t.len());
        let v: f64 = t[..end].parse().ok()?;
        finite_clamped(v, self)
    }
}

/// Rounds to 12 significant decimal digits. The normalized <-> plain
/// conversions go through `ln`/`powf`, which leaves errors in the last
/// bits; rounding makes a plain value that a host sets (say 12.0 s) read
/// back as exactly that value. No allocation.
#[inline]
fn round_sig(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let digits = 12 - v.abs().log10().ceil() as i32;
    let scale = 10f64.powi(digits.clamp(-20, 20));
    (v * scale).round() / scale
}

fn finite_clamped(v: f64, d: &ParamDesc) -> Option<f64> {
    if !v.is_finite() {
        return None;
    }
    let c = v.clamp(d.min, d.max);
    Some(if d.is_stepped() { c.round() } else { c })
}

/// Note name for a MIDI note number (C3 = 48, matching the default root).
pub fn note_name(note: i32) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let n = note.clamp(0, 127);
    format!("{}{}", NAMES[(n % 12) as usize], n / 12 - 1)
}

/// A full set of normalized parameter values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamValues(pub [f64; PARAM_COUNT]);

impl Default for ParamValues {
    fn default() -> Self {
        let mut v = [0.0; PARAM_COUNT];
        for d in DESCRIPTORS.iter() {
            v[d.id.index()] = d.default_normalized();
        }
        ParamValues(v)
    }
}

impl ParamValues {
    /// Normalized value.
    #[inline]
    pub fn get(&self, id: ParamId) -> f64 {
        self.0[id.index()]
    }

    /// Physical value.
    #[inline]
    pub fn plain(&self, id: ParamId) -> f64 {
        id.desc().to_plain(self.0[id.index()])
    }

    /// Sets a normalized value through [`ParamDesc::sanitize`]. Returns
    /// `false` (and changes nothing) for NaN/Inf.
    #[inline]
    pub fn set(&mut self, id: ParamId, normalized: f64) -> bool {
        match id.desc().sanitize(normalized) {
            Some(n) => {
                self.0[id.index()] = n;
                true
            }
            None => false,
        }
    }

    /// Sets a physical value (clamped). Returns `false` for NaN/Inf.
    #[inline]
    pub fn set_plain(&mut self, id: ParamId, plain: f64) -> bool {
        match id.desc().sanitize_plain(plain) {
            Some(n) => {
                self.0[id.index()] = n;
                true
            }
            None => false,
        }
    }

    /// Builder-style physical setter used by presets and tests.
    pub fn with(mut self, id: ParamId, plain: f64) -> Self {
        self.set_plain(id, plain);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_in_id_order_with_unique_keys() {
        for (i, d) in DESCRIPTORS.iter().enumerate() {
            assert_eq!(d.id.index(), i);
            assert_eq!(d.id.id(), i as u32 + 1);
            assert_eq!(ParamId::from_id(d.id.id()), Some(d.id));
            assert_eq!(ParamId::from_key(d.key), Some(d.id));
            assert!(d.min < d.max);
            assert!(d.default >= d.min && d.default <= d.max);
            if d.kind == Kind::Log {
                assert!(d.min > 0.0);
            }
        }
        let mut keys: Vec<_> = DESCRIPTORS.iter().map(|d| d.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), PARAM_COUNT);
        assert_eq!(ParamId::from_id(0), None);
        assert_eq!(ParamId::from_id(36), None);
        assert_eq!(DESCRIPTORS.iter().filter(|d| d.is_bypass).count(), 1);
    }

    /// Snapshot of the stable contract (EH-10): any change here is a
    /// breaking change to saved sessions and automation.
    #[test]
    fn stable_schema_snapshot() {
        let snapshot: Vec<String> =
            DESCRIPTORS.iter().map(|d| format!("{}:{}:{}:{}:{}", d.id.id(), d.key, d.min, d.max, d.default)).collect();
        let expected = [
            "1:mode:0:9:0",
            "2:size:0.5:4:1.6",
            "3:decay:0.3:120:12",
            "4:predelay:0:250:20",
            "5:diffusion:0:100:85",
            "6:mix:0:100:35",
            "7:width:0:150:100",
            "8:gravity:-100:100:0",
            "9:shimmer:0:100:15",
            "10:interval:-24:24:12",
            "11:chaos:0:100:15",
            "12:entropy:0:100:10",
            "13:time_warp:-100:100:0",
            "14:evolution:0:100:25",
            "15:density:0:100:65",
            "16:coupling:0:100:45",
            "17:mod_rate:0.01:5:0.15",
            "18:grain_amount:0:100:0",
            "19:grain_size:10:250:80",
            "20:reverse:0:100:0",
            "21:resonance:0:100:0",
            "22:root:24:96:48",
            "23:inharmonicity:0:100:0",
            "24:freeze:0:1:0",
            "25:spectral:0:100:15",
            "26:blur:0:100:10",
            "27:low_cut:20:1000:60",
            "28:high_cut:500:20000:10000",
            "29:output:-24:0:-6",
            "30:band_low:0:100:75",
            "31:band_low_mid:0:100:100",
            "32:band_high_mid:0:100:85",
            "33:band_high:0:100:55",
            "34:seed:0:65535:1337",
            "35:bypass:0:1:0",
        ];
        assert_eq!(snapshot, expected);
        assert_eq!(MODE_NAMES[0], "Nebula");
        assert_eq!(MODE_NAMES[9], "Alien Cathedral");
    }

    #[test]
    fn conversions_roundtrip_and_clamp() {
        for d in DESCRIPTORS.iter() {
            for k in 0..=20 {
                let n = k as f64 / 20.0;
                let plain = d.to_plain(n);
                assert!(plain >= d.min - 1e-9 && plain <= d.max + 1e-9, "{}", d.key);
                let back = d.to_normalized(plain);
                if d.is_stepped() {
                    assert_eq!(d.to_plain(back), plain, "{}", d.key);
                } else {
                    assert!((back - n).abs() < 1e-9, "{} {} {}", d.key, back, n);
                }
            }
            assert_eq!(d.to_plain(-3.0), d.min);
            assert_eq!(d.to_plain(7.0), d.max);
            assert_eq!(d.to_normalized(f64::MAX), 1.0);
            assert_eq!(d.to_normalized(f64::MIN), 0.0);
            assert_eq!(d.sanitize(f64::NAN), None);
            assert_eq!(d.sanitize(f64::INFINITY), None);
            assert_eq!(d.sanitize_plain(f64::NAN), None);
            assert_eq!(d.sanitize(2.0), Some(1.0));
            let dn = d.default_normalized();
            assert!((d.to_plain(dn) - d.default).abs() < 1e-9, "{}", d.key);
        }
    }

    #[test]
    fn plain_values_a_host_sets_read_back_exactly() {
        for d in DESCRIPTORS.iter() {
            let mut probes = vec![d.min, d.max, d.default];
            for k in 0..=40 {
                // "Round" numbers a person or a host would type.
                let v = d.min + (d.max - d.min) * k as f64 / 40.0;
                probes.push((v * 100.0).round() / 100.0);
                probes.push(v.round());
            }
            for v in probes {
                if v < d.min || v > d.max {
                    continue;
                }
                let want = if d.is_stepped() { v.round() } else { v };
                let got = d.to_plain(d.to_normalized(v));
                assert_eq!(got, want, "{}: set {v}", d.key);
            }
        }
    }

    #[test]
    fn seed_and_root_are_exact_integers() {
        let seed = ParamId::Seed.desc();
        for s in [0u32, 1, 1337, 32768, 65534, 65535] {
            let n = seed.to_normalized(s as f64);
            assert_eq!(seed.to_plain(n), s as f64);
            // Survives an f32 round trip too (VST3 hosts may truncate).
            assert_eq!(seed.to_plain(n as f32 as f64), s as f64);
        }
        let root = ParamId::Root.desc();
        for r in 24..=96 {
            assert_eq!(root.to_plain(root.to_normalized(r as f64)), r as f64);
        }
        assert_eq!(root.step_count(), 72);
        assert_eq!(ParamId::Mode.desc().step_count(), 9);
        assert_eq!(ParamId::Freeze.desc().step_count(), 1);
        assert_eq!(ParamId::Size.desc().step_count(), 0);
    }

    #[test]
    fn enums_round_consistently() {
        let mode = ParamId::Mode.desc();
        assert_eq!(mode.sanitize(0.5), Some(5.0 / 9.0)); // 4.5 rounds half away from zero
        assert_eq!(mode.to_plain(0.5), 5.0);
        assert_eq!(mode.to_plain(0.49), 4.0);
        let b = ParamId::Freeze.desc();
        assert_eq!(b.to_plain(0.49), 0.0);
        assert_eq!(b.to_plain(0.5), 1.0);
    }

    #[test]
    fn text_roundtrip() {
        for d in DESCRIPTORS.iter() {
            for k in 0..=10 {
                let plain = d.to_plain(k as f64 / 10.0);
                let text = d.format_plain(plain);
                let parsed = d.parse_plain(&text).unwrap_or_else(|| panic!("{} {:?}", d.key, text));
                let tol = (d.max - d.min) * 0.01 + 1e-9;
                assert!((parsed - plain).abs() <= tol, "{} {:?} {} {}", d.key, text, parsed, plain);
            }
            assert_eq!(d.parse_plain(""), None);
            assert_eq!(d.parse_plain("nonsense"), None);
        }
        assert_eq!(ParamId::Mode.desc().parse_plain("wormhole"), Some(5.0));
        assert_eq!(ParamId::Root.desc().format_plain(48.0), "C3 (48)");
        assert_eq!(ParamId::Decay.desc().parse_plain("1e400"), None);
    }
}
