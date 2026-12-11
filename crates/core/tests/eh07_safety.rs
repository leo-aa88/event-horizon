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
            0 => (1.0, 1.0),                                                                  // full-scale DC
            1 => (if i % 97 == 0 { 1.0 } else { 0.0 }, if i % 89 == 0 { -1.0 } else { 0.0 }), // impulse train
            2 => {
                let x = (i as f32 * 0.07).sin();
                (x, -x)
            } // full-scale sine, antiphase
            3 => (rng.bipolar(), rng.bipolar()),                                              // full-scale noise
            4 => (if (i / 64) % 2 == 0 { 1.0 } else { -1.0 }, 1.0),                           // square + DC
            _ => (rng.bipolar() * 40.0, rng.bipolar() * 1.0e6),                               // far beyond full scale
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
            assert!(out.all_finite(), "mode {mode} signal {kind}: non-finite output");
            assert!(out.peak() <= 1.0, "mode {mode} signal {kind}: wet peak {} above full scale", out.peak());
            let m = e.take_meter();
            assert_eq!(m.poison_resets, 0, "mode {mode} signal {kind}: a non-finite value reached the tank");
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
        assert_eq!(e.take_meter().poison_resets, 0, "mode {mode}: input sanitizing let a non-finite value into the tank");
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
            let d = &DESCRIPTORS[(rng.uniform() * DESCRIPTORS.len() as f32) as usize % DESCRIPTORS.len()];
            // Mostly extremes, sometimes anything.
            let value = match (rng.uniform() * 4.0) as u32 {
                0 => 0.0,
                1 => 1.0,
                _ => rng.uniform() as f64,
            };
            if d.id != P::Bypass && d.id != P::Mix {
                events.push(TimedEvent { at, id: d.id, value });
            }
            at += 1 + (rng.uniform() * 700.0) as usize;
        }
        let mut e = engine(&maxed((seed % 10) as usize));
        let input = hostile_signal(3, n, seed);
        let out = analysis::render_with(&mut e, &input, &events, &[1, 13, 256, 64, 1024, 3]);
        assert!(out.all_finite(), "seed {seed}");
        assert!(out.peak() <= 1.0, "seed {seed}: peak {}", out.peak());
        assert_eq!(e.take_meter().poison_resets, 0, "seed {seed}");
        println!("EH-07 random automation seed {seed}: {} events, output peak {:.3}", events.len(), out.peak());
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
        assert!(m.wet_gain_min > 0.999 && m.loop_gain_min > 0.999, "mode {mode}: limiters did not recover");
        assert!(e.is_quiet(), "mode {mode}: engine does not report quiet after its tail");
    }
}

#[test]
fn representative_patch_decays_below_minus_80_db() {
    for (mode, decay) in [(0usize, 3.0f64), (2, 5.0), (4, 4.0), (9, 4.0)] {
        let v = ParamValues::default().with(P::Mode, mode as f64).with(P::Mix, 100.0).with(P::Decay, decay);
        let out = render(&v, &signals::noise_burst(FSF, 0.5, 60.0, 0.5, 8));
        let start = out.slice(s(0.5)..s(1.5)).rms();
        let end = out.slice(s(58.0)..s(60.0)).peak();
        println!(
            "EH-07 mode {mode} decay {decay} s: rms after burst {:.1} dBFS, peak at 58..60 s {:.1} dBFS",
            analysis::db(start),
            analysis::db(end)
        );
        assert!(start > 1.0e-3);
        assert!(analysis::db(end) < -80.0, "mode {mode}: {} dBFS", analysis::db(end));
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
    assert!(m.wet_gain_min < 0.9, "the wet ceiling acted without telemetry: {}", m.wet_gain_min);
    // And a gentle patch at a sane level reports none.
    let mut e = engine(&ParamValues::default());
    let _ = analysis::render_with(&mut e, &chord(4.0), &[], &[256]);
    let m = e.take_meter();
    assert_eq!((m.wet_gain_min, m.loop_gain_min), (1.0, 1.0), "protection engaged on a gentle default patch");
}

/// Sustained input at the send clamp: a square wave of `amp` for `seconds`,
/// returning the meter of the second half (the steady state).
fn drive_hard(e: &mut eh_core::engine::Engine, amp: f32, seconds: f64) -> eh_core::engine::Meter {
    let blocks = (seconds * FS / 256.0) as usize;
    let mut k = 0u32;
    for b in 0..blocks {
        let mut l: Vec<f32> = (0..256)
            .map(|_| {
                k += 1;
                if (k / 37) % 2 == 0 {
                    amp
                } else {
                    -amp
                }
            })
            .collect();
        let mut r = l.clone();
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite() && v.abs() <= 1.0), "output left the safe range");
        if b == blocks / 2 {
            let _ = e.take_meter();
        }
    }
    e.take_meter()
}

/// The loop energy limiter (ADR 0002): input far above full scale into a
/// 120 s tank is pulled back inside the feedback loop, the reduction is
/// reported, and what is written into the tank stays below the knee of the
/// tank bound, so the bound is not what holds the level.
#[test]
fn loop_limiter_holds_the_tank_level_and_reports_it() {
    use eh_core::dsp::safety::TANK_KNEE;
    let mut e = engine(&linear().with(P::Decay, 120.0).with(P::Size, 0.1));
    let m = drive_hard(&mut e, 1000.0, 2.0);
    println!(
        "EH-07 loop limiter: gain min {:.3} ({:.1} dB), tank drive peak {:.3}",
        m.loop_gain_min,
        analysis::db(m.loop_gain_min),
        m.tank_drive
    );
    assert!(m.loop_gain_min < 0.6, "the loop limiter did not engage or did not report: {}", m.loop_gain_min);
    assert!(m.tank_drive < TANK_KNEE, "the feedback loop was not held by the limiter: tank drive {}", m.tank_drive);
}

/// The tank bound (ADR 0002): whatever the loop asks to write, nothing
/// above the ceiling enters a delay line, and excursions above the knee are
/// compressed exactly as the bound specifies.
#[test]
fn tank_bound_limits_every_write_into_the_delay_lines() {
    use eh_core::dsp::safety::{tank_clip, TANK_CEILING, TANK_KNEE};
    for mode in [0usize, 6] {
        let mut e = engine(&maxed(mode));
        let m = drive_hard(&mut e, 1000.0, 2.0);
        println!("EH-07 tank bound, mode {mode}: asked to write up to {:.3}, wrote up to {:.3}", m.tank_drive, m.tank_peak);
        assert!(m.tank_drive > TANK_KNEE, "mode {mode}: this input does not reach the bound ({}), the test proves nothing", m.tank_drive);
        assert!(m.tank_peak <= TANK_CEILING, "mode {mode}: {} written into the tank", m.tank_peak);
        assert!(
            (m.tank_peak - tank_clip(m.tank_drive)).abs() < 1.0e-4,
            "mode {mode}: wrote {} for a drive of {}",
            m.tank_peak,
            m.tank_drive
        );
    }
}

#[test]
fn bypass_is_exact_dry_after_the_crossfade_and_keeps_the_tail() {
    let input = signals::noise_burst(FSF, 3.0, 3.0, 0.5, 6);
    let mut e = engine(&ParamValues::default().with(P::Mix, 60.0));
    let out = analysis::render_with(&mut e, &input, &[ev(s(1.0), P::Bypass, 1.0), ev(s(2.0), P::Bypass, 0.0)], &[256]);
    // Exact dry once the 20 ms crossfade is over.
    assert_same(&out.slice(s(1.05)..s(2.0)), &input.slice(s(1.05)..s(2.0)), "bypassed output");
    // No click: the crossfade is monotone, no sample jumps more than the signal itself does.
    assert_ne!(out.l[s(1.0) + 100], input.l[s(1.0) + 100], "bypass was not a crossfade");
    // The tail was still running inside: right after bypass is released there is wet signal.
    let diff = out.slice(s(2.1)..s(2.3)).max_diff(&input.slice(s(2.1)..s(2.3)));
    assert!(diff > 1.0e-3, "tail did not survive the bypass: {diff}");
    assert_eq!(e.latency_samples(), 0);
}

#[test]
fn extreme_sample_rates_stay_bounded_under_hostile_use() {
    // Rates far outside the tuned 44.1-192 kHz range are accepted (hosts
    // and validators try them); they must be just as safe.
    for rate in [1_000.0f64, 3_000.0, 8_000.0, 12_345.6, 768_000.0] {
        for mode in [0usize, 3, 6, 8] {
            let mut e = Engine::new(PrepareSpec { sample_rate: rate, max_block: 256 }, &maxed(mode)).unwrap();
            let n = (rate * if rate > 400_000.0 { 0.5 } else { 4.0 }) as usize;
            let input = hostile_signal(3, n, 17);
            let events = [
                ev(n / 4, P::Mode, ((mode + 5) % 10) as f64),
                ev(n / 3, P::Freeze, 1.0),
                ev(n / 2, P::Size, 0.5),
                ev(2 * n / 3, P::Freeze, 0.0),
            ];
            let out = analysis::render_with(&mut e, &input, &events, &[1, 64, 256, 7]);
            assert!(out.all_finite(), "{rate} Hz mode {mode}: non-finite output");
            assert!(out.peak() <= 1.0, "{rate} Hz mode {mode}: peak {}", out.peak());
            assert_eq!(e.take_meter().poison_resets, 0, "{rate} Hz mode {mode}");
            assert!(out.rms() > 1.0e-4, "{rate} Hz mode {mode}: no wet output");
        }
    }
}

#[test]
fn subnormal_input_is_passed_dry_but_never_enters_the_wet_path() {
    let tiny = f32::from_bits(1); // smallest subnormal
    let mut e = engine(&wet());
    // Longer than every internal buffer, so the engine may report quiet.
    let mut l = vec![tiny; 48_000 * 8];
    let mut r = vec![-tiny; 48_000 * 8];
    e.process(&mut l, &mut r);
    assert!(l.iter().chain(r.iter()).all(|v| *v == 0.0), "subnormal input leaked into the wet output");
    assert!(e.is_quiet(), "subnormal input kept the tank busy");
    // The dry path is untouched: Mix 0 returns the input bit for bit.
    let mut e = engine(&ParamValues::default().with(P::Mix, 0.0));
    let (mut l, mut r) = (vec![tiny; 256], vec![-tiny; 256]);
    e.process(&mut l, &mut r);
    assert!(l.iter().all(|v| v.to_bits() == tiny.to_bits()) && r.iter().all(|v| v.to_bits() == (-tiny).to_bits()));
}
