//! EH-05: the ten modes differ in measurable signal behaviour, not just in
//! level: tank proportions, spectral balance, decay, stereo image, pitch
//! direction, motion, grain behaviour and resonator ratios.

mod common;
use common::*;
use eh_core::dsp::resonator::{ALIEN, STRETCHED};
use eh_core::{MODE_COUNT, MODE_NAMES};

#[derive(Clone, Copy, Debug)]
struct Features {
    /// First wet arrival of an impulse, left and right, in ms.
    onset_l_ms: f32,
    onset_r_ms: f32,
    /// Spectral centroid of the chord tail in Hz.
    centroid: f32,
    /// Level drop from 1..2 s to 3..4 s of the chord tail in dB.
    drop_db: f32,
    /// Side/mid energy ratio of the tail in dB.
    side_db: f32,
    /// Pitch drift of a sine tail between 0.5 s and 3 s in cents.
    drift_cents: f32,
    /// Spectral spread (standard deviation, cents) of a sine tail: motion.
    spread_cents: f32,
    /// Attack skew with Granular at 60 % and Reverse at 0.
    grain_skew: f32,
    /// Mean simultaneous grains with Granular at 60 %.
    grain_count: f32,
    /// Early (first 150 ms) left/right energy balance of an impulse in dB.
    early_lr_db: f32,
    /// Alien-series minus stretched-series partial energy (dB), Resonance 80 %.
    alien_db: f32,
    /// Level of the resonator fundamental an octave below the root vs at the root (dB).
    low_root_db: f32,
}

fn onset_ms(x: &[f32]) -> f32 {
    x.iter()
        .position(|v| v.abs() > 1.0e-7)
        .map(|i| i as f32 * 1000.0 / FSF)
        .unwrap_or(f32::NAN)
}

fn attack_skew(x: &[f32]) -> f32 {
    let win = (0.004 * FSF) as usize;
    let env: Vec<f32> = x.chunks(win).map(analysis::rms).collect();
    let d: Vec<f64> = env.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m2 = d.iter().map(|v| v * v).sum::<f64>() / d.len() as f64;
    let m3 = d.iter().map(|v| v * v * v).sum::<f64>() / d.len() as f64;
    (m3 / m2.powf(1.5)) as f32
}

fn percussive_train(total_s: f32) -> Stereo {
    let n = s(total_s);
    let period = s(0.3);
    let mut out = Stereo::silence(n);
    for i in 0..s(total_s - 1.0) {
        let t = (i % period) as f32 / FSF;
        let v = 0.6 * (-t * 45.0).exp() * (std::f32::consts::TAU * 900.0 * t).sin();
        out.l[i] = v;
        out.r[i] = v;
    }
    out
}

fn measure(mode: usize) -> Features {
    let base = wet().with(P::Mode, mode as f64).with(P::Chaos, 0.0);

    let ir = render(
        &base.with(P::Predelay, 0.0).with(P::Diffusion, 0.0),
        &analysis::impulse(s(1.0), 1.0, 1.0),
    );

    let tail = render(&base, &chord(4.5));
    let late = tail.slice(s(2.0)..s(4.0));
    let mid: Vec<f32> = late
        .l
        .iter()
        .zip(late.r.iter())
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    let side: Vec<f32> = late
        .l
        .iter()
        .zip(late.r.iter())
        .map(|(a, b)| 0.5 * (a - b))
        .collect();

    // Pitch direction and motion: a pure tone, Shimmer off so only the
    // mode's own drift and modulation move it.
    let tone = render(
        &base
            .with(P::Shimmer, 0.0)
            .with(P::Decay, 20.0)
            .with(P::Evolution, 60.0),
        &signals::sine_burst(660.0, FSF, 0.5, 4.0, 0.5),
    );
    let band = |seg: &[f32]| analysis::band_centroid(seg, FSF, 660.0 * 0.84, 660.0 * 1.19);
    let early_f = band(&tone.l[s(0.5)..s(0.5) + 32_768]);
    let late_seg = &tone.l[s(3.0)..s(3.0) + 32_768];
    let late_f = band(late_seg);
    let spread = {
        let (bin, mag) = analysis::spectrum(late_seg, FSF);
        let (mut num, mut den) = (0.0f64, 0.0f64);
        for (k, m) in mag.iter().enumerate() {
            let f = k as f32 * bin;
            if f > 660.0 * 0.84 && f < 660.0 * 1.19 {
                let c = 1200.0 * (f / late_f).log2() as f64;
                num += (*m as f64).powi(2) * c * c;
                den += (*m as f64).powi(2);
            }
        }
        (num / den.max(1e-30)).sqrt() as f32
    };

    let grainy = base
        .with(P::GrainAmount, 60.0)
        .with(P::Reverse, 0.0)
        .with(P::Decay, 0.4)
        .with(P::Diffusion, 0.0)
        .with(P::Shimmer, 0.0);
    let mut e = engine(&grainy);
    let mut g = percussive_train(4.0);
    let mut grains = 0.0f32;
    let mut blocks = 0.0f32;
    for (l, r) in g.l.chunks_mut(256).zip(g.r.chunks_mut(256)) {
        e.process(l, r);
        grains += e.take_meter().grains as f32;
        blocks += 1.0;
    }

    let res = render(
        &base
            .with(P::Resonance, 80.0)
            .with(P::Inharmonicity, 100.0)
            .with(P::Root, 57.0)
            .with(P::Shimmer, 0.0)
            .with(P::Decay, 6.0),
        &signals::noise_burst(FSF, 0.3, 4.0, 0.5, 21),
    );
    // Both sides, right after the burst, where the resonators ring clearly.
    let seg_l = &res.l[s(0.4)..s(0.4) + 65_536];
    let seg_r = &res.r[s(0.4)..s(0.4) + 65_536];
    let f0 = 220.0f32;
    let e_at = |f: f32| {
        (analysis::band_energy(seg_l, FSF, f * 0.988, f * 1.012)
            + analysis::band_energy(seg_r, FSF, f * 0.988, f * 1.012))
        .max(1e-30)
    };
    // Partials that exist in one inharmonic series and not in the other.
    let alien: f32 = e_at(f0 * ALIEN[1]) + e_at(f0 * ALIEN[2]);
    let stretched: f32 = e_at(f0 * STRETCHED[1]) + e_at(f0 * STRETCHED[5]);
    let e_early = |x: &[f32]| x[..s(0.15)].iter().map(|v| v * v).sum::<f32>().max(1e-30);

    Features {
        onset_l_ms: onset_ms(&ir.l),
        onset_r_ms: onset_ms(&ir.r),
        centroid: analysis::centroid(&late.l, FSF),
        drop_db: analysis::db(tail.slice(s(3.0)..s(4.0)).rms() / tail.slice(s(1.0)..s(2.0)).rms()),
        side_db: analysis::db(analysis::rms(&side) / analysis::rms(&mid)),
        drift_cents: 1200.0 * (late_f / early_f).log2(),
        spread_cents: spread,
        grain_skew: attack_skew(&g.l[..s(3.0)]),
        grain_count: grains / blocks,
        early_lr_db: 10.0 * (e_early(&ir.l) / e_early(&ir.r)).log10(),
        alien_db: 10.0 * (alien / stretched).log10(),
        low_root_db: 10.0 * (e_at(f0 * 0.5) / e_at(f0)).log10(),
    }
}

/// Largest absolute difference of every feature between two modes, in
/// units of a "clearly different" step for that feature.
fn distances(a: &Features, b: &Features) -> Vec<(&'static str, f32)> {
    vec![
        ("onset", (a.onset_l_ms - b.onset_l_ms).abs() / 5.0),
        ("centroid", (a.centroid / b.centroid).log2().abs() / 0.25),
        ("decay", (a.drop_db - b.drop_db).abs() / 2.5),
        ("width", (a.side_db - b.side_db).abs() / 2.0),
        ("pitch drift", (a.drift_cents - b.drift_cents).abs() / 40.0),
        ("motion", (a.spread_cents - b.spread_cents).abs() / 12.0),
        ("grain direction", (a.grain_skew - b.grain_skew).abs() / 1.0),
        ("grain density", (a.grain_count - b.grain_count).abs() / 0.4),
        ("tank balance", (a.early_lr_db - b.early_lr_db).abs() / 3.0),
        ("partial series", (a.alien_db - b.alien_db).abs() / 6.0),
        (
            "resonator octave",
            (a.low_root_db - b.low_root_db).abs() / 8.0,
        ),
    ]
}

#[test]
fn modes_have_distinct_measurable_identities() {
    let f: Vec<Features> = (0..MODE_COUNT).map(measure).collect();
    println!("EH-05 mode features:");
    println!("  {:18} onsetL onsetR centroid  drop   side  drift spread gskew gcount earlyLR alien lowroot", "mode");
    for (i, m) in f.iter().enumerate() {
        println!(
            "  {:18} {:6.1} {:6.1} {:8.0} {:6.1} {:6.1} {:6.1} {:6.1} {:5.2} {:6.2} {:7.1} {:5.1} {:7.1}",
            MODE_NAMES[i], m.onset_l_ms, m.onset_r_ms, m.centroid, m.drop_db, m.side_db, m.drift_cents, m.spread_cents, m.grain_skew, m.grain_count, m.early_lr_db, m.alien_db, m.low_root_db
        );
    }

    // Every pair of modes differs clearly in at least two gain-independent
    // features.
    for a in 0..MODE_COUNT {
        for b in (a + 1)..MODE_COUNT {
            let d = distances(&f[a], &f[b]);
            let clear: Vec<&str> = d
                .iter()
                .filter(|(_, v)| *v > 1.0)
                .map(|(n, _)| *n)
                .collect();
            assert!(
                clear.len() >= 2,
                "{} vs {}: only {:?} differ clearly ({:?})",
                MODE_NAMES[a],
                MODE_NAMES[b],
                clear,
                d
            );
        }
    }

    // And each mode shows the identity its description promises.
    let others = |me: usize| (0..MODE_COUNT).filter(move |m| *m != me);
    // Event Horizon sinks, Ascension rises, nothing else drifts.
    assert!(
        f[1].drift_cents < -40.0,
        "Event Horizon does not sink: {}",
        f[1].drift_cents
    );
    assert!(
        f[2].drift_cents > 40.0,
        "Ascension does not rise: {}",
        f[2].drift_cents
    );
    for m in others(1).filter(|m| *m != 2) {
        assert!(
            f[m].drift_cents.abs() < 30.0,
            "{} drifts by {} cents",
            MODE_NAMES[m],
            f[m].drift_cents
        );
    }
    assert!(
        f[1].centroid < 0.9 * f[2].centroid,
        "Event Horizon is not darker than Ascension"
    );
    assert!(
        f[2].side_db > f[1].side_db + 2.0,
        "Ascension is not wider than Event Horizon"
    );
    // Quantum Foam: the shortest tanks, short scattered grains with random direction.
    for m in others(3) {
        assert!(
            f[3].onset_l_ms <= f[m].onset_l_ms + 0.1,
            "Quantum Foam is not the smallest space"
        );
    }
    assert!(
        f[3].grain_count < f[0].grain_count - 0.3,
        "Quantum Foam grains are not shorter"
    );
    assert!(
        f[3].grain_skew < f[0].grain_skew - 1.0,
        "Quantum Foam grains are not direction-scattered"
    );
    // Dark Matter: the largest and darkest sustained space, partials an octave down.
    for m in others(4) {
        assert!(
            f[4].onset_l_ms >= f[m].onset_l_ms - 0.1,
            "Dark Matter is not the largest space"
        );
        assert!(
            f[4].low_root_db > f[m].low_root_db + 8.0,
            "Dark Matter partials are not an octave lower than {}",
            MODE_NAMES[m]
        );
    }
    assert!(f[4].centroid < 0.8 * f[0].centroid);
    // Wormhole: reverse grains even with Reverse at 0, the densest overlap.
    for m in others(5) {
        assert!(
            f[5].grain_skew < f[m].grain_skew - 0.5,
            "Wormhole is not the most reversed (vs {})",
            MODE_NAMES[m]
        );
        assert!(f[5].grain_count > f[m].grain_count + 0.5);
    }
    assert!(f[5].grain_skew < -1.0);
    // Hyperspace: by far the most motion.
    for m in others(6) {
        assert!(
            f[6].spread_cents > 1.5 * f[m].spread_cents,
            "Hyperspace does not move more than {}",
            MODE_NAMES[m]
        );
    }
    // Parallel Universe: two unequal tanks heard on opposite sides.
    assert!(f[7].early_lr_db > 6.0);
    for m in others(7) {
        assert!(
            f[m].early_lr_db.abs() < 3.0,
            "{} has unbalanced tanks",
            MODE_NAMES[m]
        );
    }
    // Singularity: the slowest decay (spectral layer on top of a long tank).
    for m in others(8) {
        assert!(
            f[8].drop_db > f[m].drop_db + 1.0,
            "Singularity does not out-sustain {}",
            MODE_NAMES[m]
        );
    }
    assert!(f[8].drop_db > f[0].drop_db + 5.0);
    // Alien Cathedral: the alien partial series.
    for m in others(9) {
        assert!(
            f[9].alien_db > f[m].alien_db + 4.0,
            "Alien Cathedral does not use its own partial series (vs {})",
            MODE_NAMES[m]
        );
    }
}

/// Power spectrum averaged over both channels and several noise seeds. A
/// single reverb tail has random narrow modes a few dB high; averaging
/// removes them and leaves what the patch itself does.
struct AvgSpectrum {
    bin: f32,
    power: Vec<f32>,
}

impl AvgSpectrum {
    fn of(v: &ParamValues) -> AvgSpectrum {
        let mut power: Vec<f32> = Vec::new();
        let mut bin = 0.0;
        for seed in [33u64, 34, 35, 36, 37, 38] {
            let out = render(v, &signals::noise_burst(FSF, 0.5, 3.0, 0.5, seed));
            for ch in [&out.l, &out.r] {
                let (b, mag) = analysis::spectrum(&ch[s(0.3)..s(0.3) + 65_536], FSF);
                bin = b;
                if power.is_empty() {
                    power = vec![0.0; mag.len()];
                }
                for (p, m) in power.iter_mut().zip(mag.iter()) {
                    *p += m * m;
                }
            }
        }
        AvgSpectrum { bin, power }
    }

    fn band(&self, lo: f32, hi: f32) -> f32 {
        let a = (lo / self.bin).floor() as usize;
        let b = ((hi / self.bin).ceil() as usize).min(self.power.len() - 1);
        self.power[a..=b].iter().sum::<f32>().max(1e-30)
    }

    /// Frequency of the strongest bin in `[lo, hi]`.
    fn peak_hz(&self, lo: f32, hi: f32) -> f32 {
        let a = (lo / self.bin).floor() as usize;
        let b = ((hi / self.bin).ceil() as usize).min(self.power.len() - 1);
        let mut best = a;
        for k in a..=b {
            if self.power[k] > self.power[best] {
                best = k;
            }
        }
        best as f32 * self.bin
    }

    /// Prominence (dB) of the level at `f` over the mean of two neighbours
    /// a quarter tone or more away on each side.
    fn prominence(&self, f: f32) -> f32 {
        let at = |x: f32| self.band(x * 0.992, x * 1.008);
        10.0 * (at(f) / (0.5 * (at(f * 0.93) + at(f * 1.07)))).log10()
    }
}

#[test]
fn resonator_peaks_sit_on_the_root_and_its_partials_and_follow_the_root() {
    let patch = |root: f64, inharm: f64, mode: f64| {
        wet()
            .with(P::Mode, mode)
            .with(P::Resonance, 80.0)
            .with(P::Root, root)
            .with(P::Inharmonicity, inharm)
            .with(P::Shimmer, 0.0)
            .with(P::Chaos, 0.0)
            .with(P::Decay, 4.0)
    };
    let hz = |note: f32| 440.0 * 2.0f32.powf((note - 69.0) / 12.0);

    // Harmonic series on A3 (220 Hz).
    let a3 = AvgSpectrum::of(&patch(57.0, 0.0, 0.0));
    for k in 1..=5 {
        let f = hz(57.0) * k as f32;
        let peak = a3.peak_hz(f * 0.97, f * 1.03);
        let cents = 1200.0 * (peak / f).log2();
        let prom = a3.prominence(f);
        println!("EH-05 resonator root A3 partial {k}: expected {f:.1} Hz, peak {peak:.1} Hz ({cents:+.1} cents), prominence {prom:.1} dB");
        assert!(cents.abs() < 25.0, "partial {k} is {cents:.1} cents off");
        assert!(prom > 6.0, "partial {k} does not stand out: {prom:.1} dB");
    }
    // Move the root up a minor third: the peaks move with it.
    let c4 = AvgSpectrum::of(&patch(60.0, 0.0, 0.0));
    for k in 1..=3 {
        let (new_f, old_f) = (hz(60.0) * k as f32, hz(57.0) * k as f32);
        let (on_new, off_new) = (c4.prominence(new_f), a3.prominence(new_f));
        let (on_old, off_old) = (a3.prominence(old_f), c4.prominence(old_f));
        println!("EH-05 retune A3 -> C4, partial {k}: at new pitch {off_new:.1} -> {on_new:.1} dB, at old pitch {on_old:.1} -> {off_old:.1} dB");
        assert!(
            on_new > 6.0 && on_new > off_new + 6.0,
            "partial {k} did not appear at the new root"
        );
        assert!(
            off_old < 3.0 && off_old < on_old - 6.0,
            "partial {k} still rings at the old root"
        );
    }
    // Alien Cathedral at full inharmonicity uses its own ratios.
    let alien = AvgSpectrum::of(&patch(57.0, 100.0, 9.0));
    for ratio in [ALIEN[1], ALIEN[2], ALIEN[3]] {
        let f = hz(57.0) * ratio;
        let (prom, without) = (alien.prominence(f), a3.prominence(f));
        println!("EH-05 Alien Cathedral partial x{ratio}: prominence {prom:.1} dB (harmonic patch at the same frequency: {without:.1} dB)");
        assert!(
            prom > 6.0 && prom > without + 6.0,
            "alien partial x{ratio} missing: {prom:.1} dB"
        );
    }
    assert!(
        alien.prominence(hz(57.0) * 3.0) < 3.0,
        "harmonic partial still present at full inharmonicity"
    );
    // Resonance 0 is completely off.
    let noise = signals::noise_burst(FSF, 0.5, 3.0, 0.5, 33);
    let off = render(&patch(57.0, 0.0, 0.0).with(P::Resonance, 0.0), &noise);
    let plain = render(&patch(81.0, 100.0, 0.0).with(P::Resonance, 0.0), &noise);
    assert_same(&off, &plain, "resonator controls with Resonance at 0");
}
