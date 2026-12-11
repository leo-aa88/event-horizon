//! EH-07: adversarial input and automation. Nothing may become non-finite,
//! unbounded or self-sustaining, and the engine must recover.

mod common;
use common::*;
use eh_core::dsp::util::Rng;
use eh_core::params::DESCRIPTORS;
use eh_core::MODE_COUNT;

fn hostile_signal(kind: usize, n: usize, seed: u64) -> Stereo {
    let mut rng = Rng::new(seed);
    let mut out = Stereo::silence(n);
    for i in 0..n {
        let (l, r) = match kind {
            0 => (1.0, 1.0), // full-scale DC
            1 => (
                if i % 97 == 0 { 1.0 } else { 0.0 },
                if i % 89 == 0 { -1.0 } else { 0.0 },
            ), // impulse train
            2 => {
                let x = (i as f32 * 0.07).sin();
                (x, -x)
            } // full-scale sine, antiphase
            3 => (rng.bipolar(), rng.bipolar()), // full-scale noise
            4 => (if (i / 64) % 2 == 0 { 1.0 } else { -1.0 }, 1.0), // square + DC
            _ => (rng.bipolar() * 40.0, rng.bipolar() * 1.0e6), // far beyond full scale
        };
        out.l[i] = l;
        out.r[i] = r;
    }
    out
}

#[test]
fn maximal_settings_stay_finite_and_below_the_wet_ceiling_in_every_mode() {
    for mode in 0..MODE_COUNT {
        for kind in 0..5 {
            let v = maxed(mode);
            let mut e = engine(&v);
            let input = hostile_signal(kind, s(6.0), 11 + kind as u64);
            let out = analysis::render_with(&mut e, &input, &[], &[256]);
            assert!(
                out.all_finite(),
                "mode {mode} signal {kind}: non-finite output"
            );
            assert!(
                out.peak() <= 1.0,
                "mode {mode} signal {kind}: wet peak {} above full scale",
                out.peak()
            );
            let m = e.take_meter();
            assert_eq!(
                m.poison_resets, 0,
                "mode {mode} signal {kind}: a non-finite value reached the tank"
            );
        }
    }
}

#[test]
fn far_out_of_range_input_is_contained() {
    let v = maxed(0);
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &hostile_signal(5, s(4.0), 3), &[], &[128]);
    assert!(out.all_finite());
    assert!(out.peak() <= 1.0, "{}", out.peak());
    assert_eq!(e.take_meter().poison_resets, 0);
}

#[test]
fn nonfinite_input_never_propagates() {
    for mode in [0usize, 3, 8] {
        let v = maxed(mode).with(P::Mix, 50.0);
        let mut e = engine(&v);
        let mut input = signals::noise_burst(FSF, 3.0, 3.0, 0.5, 9);
        for i in (0..input.len()).step_by(1013) {
            input.l[i] = f32::NAN;
            input.r[(i + 500) % s(3.0)] = f32::INFINITY;
            input.l[(i + 700) % s(3.0)] = f32::NEG_INFINITY;
        }
        let out = analysis::render_with(&mut e, &input, &[], &[256]);
        assert!(out.all_finite(), "mode {mode}: NaN/Inf reached the output");
        assert_eq!(
            e.take_meter().poison_resets,
            0,
            "mode {mode}: input sanitizing let a non-finite value into the tank"
        );
        // Still alive and still making sound afterwards.
        let after = analysis::render_with(&mut e, &chord(2.0), &[], &[256]);
        assert!(after.all_finite() && after.rms() > 1.0e-4);
    }
    // Dry path: a finite sample next to a NaN is untouched at Mix 0.
    let v = ParamValues::default().with(P::Mix, 0.0);
    let mut e = engine(&v);
    let (mut l, mut r) = (vec![0.25, f32::NAN, -0.5], vec![f32::INFINITY, 0.125, 0.75]);
    e.process(&mut l, &mut r);
    assert_eq!(l, vec![0.25, 0.0, -0.5]);
    assert_eq!(r, vec![0.0, 0.125, 0.75]);
}

#[test]
fn nonfinite_and_out_of_range_parameters_are_ignored_or_clamped() {
    let mut e = engine(&wet());
    let before = *e.values();
    for id in P::ALL {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            e.set_param(id, bad);
        }
    }
    assert_eq!(*e.values(), before, "NaN/Inf must be ignored");
    for id in P::ALL {
        e.set_param(id, 1.0e30);
        assert_eq!(e.values().get(id), 1.0);
        e.set_param(id, -1.0e30);
        assert_eq!(e.values().get(id), 0.0);
    }
    let out = analysis::render_with(&mut e, &chord(1.0), &[], &[256]);
    assert!(out.all_finite());
}

#[test]
fn randomized_automation_of_every_parameter_stays_bounded() {
    for seed in 0..4u64 {
        let mut rng = Rng::new(1000 + seed);
        let n = s(12.0);
        let mut events = Vec::new();
        let mut at = 0usize;
        while at < n {
            let d = &DESCRIPTORS
                [(rng.uniform() * DESCRIPTORS.len() as f32) as usize % DESCRIPTORS.len()];
            // Mostly extremes, sometimes anything.
            let value = match (rng.uniform() * 4.0) as u32 {
                0 => 0.0,
                1 => 1.0,
                _ => rng.uniform() as f64,
            };
            if d.id != P::Bypass && d.id != P::Mix {
                events.push(TimedEvent {
                    at,
                    id: d.id,
                    value,
                });
            }
            at += 1 + (rng.uniform() * 700.0) as usize;
        }
        let mut e = engine(&maxed((seed % 10) as usize));
        let input = hostile_signal(3, n, seed);
        let out = analysis::render_with(&mut e, &input, &events, &[1, 13, 256, 64, 1024, 3]);
        assert!(out.all_finite(), "seed {seed}");
        assert!(out.peak() <= 1.0, "seed {seed}: peak {}", out.peak());
        assert_eq!(e.take_meter().poison_resets, 0, "seed {seed}");
        println!(
            "EH-07 random automation seed {seed}: {} events, output peak {:.3}",
            events.len(),
            out.peak()
        );
    }
}

#[test]
fn no_self_sustain_after_hostile_use_and_the_limiters_recover() {
    for mode in 0..MODE_COUNT {
        // Finite-decay fixture: hostile material, then a sane patch and silence.
        let mut e = engine(&maxed(mode));
        let hot = analysis::render_with(&mut e, &hostile_signal(3, s(4.0), 5), &[], &[256]);
        assert!(hot.all_finite());
        e.restore(&wet().with(P::Mode, mode as f64).with(P::Decay, 2.0));
        let tail_s = match e.tail() {
            Tail::Samples(n) => n as f32 / FSF,
            Tail::Infinite => panic!("freeze is off: tail must be finite"),
        };
        // Changing the patch does not clear what is already in the tank
        // (it decays at the new rate); allow for the old 120 s material to
        // be absorbed, then require silence.
        let silence = Stereo::silence(s(tail_s.max(20.0) + 40.0));
        let out = analysis::render_with(&mut e, &silence, &[], &[512]);
        let end = out.slice(out.len() - s(2.0)..out.len()).peak();
        assert!(out.all_finite());
        assert!(
            analysis::db(end) < -80.0,
            "mode {mode}: still {:.1} dBFS after {:.0} s of silence",
            analysis::db(end),
            out.len() as f32 / FSF
        );
        // Measure the protection gains over a fresh window at the very end.
        let _ = e.take_meter();
        let mut last = Stereo::silence(s(1.0));
        e.process(&mut last.l, &mut last.r);
        let m = e.take_meter();
        assert!(
            m.wet_gain_min > 0.999 && m.loop_gain_min > 0.999,
            "mode {mode}: limiters did not recover"
        );
        assert!(
            e.is_quiet(),
            "mode {mode}: engine does not report quiet after its tail"
        );
    }
}

#[test]
fn representative_patch_decays_below_minus_80_db() {
    for (mode, decay) in [(0usize, 3.0f64), (2, 5.0), (4, 4.0), (9, 4.0)] {
        let v = ParamValues::default()
            .with(P::Mode, mode as f64)
            .with(P::Mix, 100.0)
            .with(P::Decay, decay);
        let out = render(&v, &signals::noise_burst(FSF, 0.5, 60.0, 0.5, 8));
        let start = out.slice(s(0.5)..s(1.5)).rms();
        let end = out.slice(s(58.0)..s(60.0)).peak();
        println!("EH-07 mode {mode} decay {decay} s: rms after burst {:.1} dBFS, peak at 58..60 s {:.1} dBFS", analysis::db(start), analysis::db(end));
        assert!(start > 1.0e-3);
        assert!(
            analysis::db(end) < -80.0,
            "mode {mode}: {} dBFS",
            analysis::db(end)
        );
    }
}

#[test]
fn protection_is_reported_not_hidden() {
    // Full-scale sustained input into a 120 s tank with no trim: the wet
    // signal would exceed full scale, so protection must act and say so.
    let v = linear().with(P::Decay, 120.0).with(P::Size, 0.5);
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &hostile_signal(3, s(6.0), 2), &[], &[256]);
    let m = e.take_meter();
    println!(
        "EH-07 hot input: output peak {:.3}, wet ceiling gain min {:.3} ({:.1} dB), loop limiter gain min {:.3} ({:.1} dB)",
        out.peak(),
        m.wet_gain_min,
        analysis::db(m.wet_gain_min),
        m.loop_gain_min,
        analysis::db(m.loop_gain_min)
    );
    assert!(out.peak() <= 1.0);
    assert!(
        m.wet_gain_min < 0.9,
        "the wet ceiling acted without telemetry: {}",
        m.wet_gain_min
    );
    // And a gentle patch at a sane level reports none.
    let mut e = engine(&ParamValues::default());
    let _ = analysis::render_with(&mut e, &chord(4.0), &[], &[256]);
    let m = e.take_meter();
    assert_eq!(
        (m.wet_gain_min, m.loop_gain_min),
        (1.0, 1.0),
        "protection engaged on a gentle default patch"
    );
}

#[test]
fn bypass_is_exact_dry_after_the_crossfade_and_keeps_the_tail() {
    let input = signals::noise_burst(FSF, 3.0, 3.0, 0.5, 6);
    let mut e = engine(&ParamValues::default().with(P::Mix, 60.0));
    let out = analysis::render_with(
        &mut e,
        &input,
        &[ev(s(1.0), P::Bypass, 1.0), ev(s(2.0), P::Bypass, 0.0)],
        &[256],
    );
    // Exact dry once the 20 ms crossfade is over.
    assert_same(
        &out.slice(s(1.05)..s(2.0)),
        &input.slice(s(1.05)..s(2.0)),
        "bypassed output",
    );
    // No click: the crossfade is monotone, no sample jumps more than the signal itself does.
    assert_ne!(
        out.l[s(1.0) + 100],
        input.l[s(1.0) + 100],
        "bypass was not a crossfade"
    );
    // The tail was still running inside: right after bypass is released there is wet signal.
    let diff = out
        .slice(s(2.1)..s(2.3))
        .max_diff(&input.slice(s(2.1)..s(2.3)));
    assert!(diff > 1.0e-3, "tail did not survive the bypass: {diff}");
    assert_eq!(e.latency_samples(), 0);
}
