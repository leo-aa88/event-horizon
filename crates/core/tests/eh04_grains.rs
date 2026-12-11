//! EH-04: granular reverse and time smearing inside the engine, bounded
//! pool, deterministic seeding.

mod common;
use common::*;
use eh_core::dsp::grains::MAX_GRAINS;

/// Train of percussive bursts: instant attack, exponential decay. Its
/// envelope is strongly asymmetric in time.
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

/// Skewness of the envelope derivative. Positive: fast rises and slow
/// falls (forward percussive). Negative: slow rises and fast falls
/// (reversed percussive).
fn attack_skew(x: &[f32]) -> f32 {
    let win = (0.004 * FSF) as usize;
    let env: Vec<f32> = x.chunks(win).map(analysis::rms).collect();
    let d: Vec<f64> = env.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m2 = d.iter().map(|v| v * v).sum::<f64>() / d.len() as f64;
    let m3 = d.iter().map(|v| v * v * v).sum::<f64>() / d.len() as f64;
    (m3 / m2.powf(1.5)) as f32
}

fn grainy() -> ParamValues {
    linear()
        .with(P::Decay, 0.3)
        .with(P::Diffusion, 0.0)
        .with(P::Density, 70.0)
        .with(P::GrainAmount, 100.0)
        .with(P::GrainSize, 140.0)
}

#[test]
fn reverse_grains_turn_a_percussive_envelope_around() {
    let input = percussive_train(4.0);
    let dry_skew = attack_skew(&input.l);
    let forward = render(&grainy().with(P::Reverse, 0.0), &input);
    let reverse = render(&grainy().with(P::Reverse, 100.0), &input);
    let (f, r) = (
        attack_skew(&forward.l[..s(3.0)]),
        attack_skew(&reverse.l[..s(3.0)]),
    );
    println!("EH-04 attack skew: dry {dry_skew:.2}, forward grains {f:.2}, reverse grains {r:.2}");
    assert!(dry_skew > 1.0, "fixture is not asymmetric: {dry_skew}");
    assert!(f > 0.5, "forward grains lost the percussive shape: {f}");
    assert!(
        r < f - 1.0,
        "reverse grains did not turn the envelope around: {r} vs {f}"
    );
    assert!(forward.max_diff(&reverse) > 0.01);
}

#[test]
fn grain_amount_zero_is_exactly_the_plain_tank() {
    let input = chord(2.0);
    let a = render(
        &linear().with(P::GrainSize, 30.0).with(P::Reverse, 100.0),
        &input,
    );
    let b = render(&linear(), &input);
    assert_same(
        &a,
        &b,
        "grain controls changed the sound with Granular at 0",
    );
}

#[test]
fn pool_never_exceeds_32_grains_at_maximum_settings() {
    for mode in [3usize, 5, 6] {
        let v = maxed(mode)
            .with(P::GrainSize, 250.0)
            .with(P::TimeWarp, 100.0);
        let mut e = engine(&v);
        let input = signals::noise_burst(FSF, 6.0, 6.0, 0.5, 4);
        let mut peak = 0;
        let mut out = input.clone();
        for (l, r) in out.l.chunks_mut(64).zip(out.r.chunks_mut(64)) {
            e.process(l, r);
            peak = peak.max(e.take_meter().grains);
        }
        println!("EH-04 mode {mode}: peak simultaneous grains {peak} (pool {MAX_GRAINS})");
        assert!(peak as usize <= MAX_GRAINS);
        assert!(peak >= 8, "cloud never became dense");
        assert!(out.all_finite());
    }
}

/// Time (seconds) by which half of the energy has arrived.
fn energy_centroid_s(x: &Stereo) -> f32 {
    let (mut num, mut den) = (0.0f64, 0.0f64);
    for (i, (a, b)) in x.l.iter().zip(x.r.iter()).enumerate() {
        let e = (*a as f64).powi(2) + (*b as f64).powi(2);
        num += e * i as f64;
        den += e;
    }
    (num / den / FS) as f32
}

#[test]
fn time_warp_reshapes_the_envelope_in_both_directions() {
    // Positive: stretched replays and slow swelling move energy later.
    let input = signals::transient(FSF, 4.0, 0.8, 5);
    let base = linear().with(P::Decay, 1.5).with(P::Density, 60.0);
    let neutral = render(&base, &input);
    let positive = render(&base.with(P::TimeWarp, 100.0), &input);
    let win = s(0.05);
    let (en, epos) = (envelope(&neutral, win), envelope(&positive, win));
    let dist = |a: &[f32], b: &[f32]| {
        let (na, nb) = (analysis::rms(a), analysis::rms(b));
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| (x / na - y / nb).abs())
            .sum::<f32>()
            / a.len() as f32
    };
    let dp = dist(&en, &epos);
    let (cn, cpos) = (energy_centroid_s(&neutral), energy_centroid_s(&positive));
    println!(
        "EH-04 time warp +100: energy centroid {cn:.3} s -> {cpos:.3} s, envelope distance {dp:.3}"
    );
    assert!(dp > 0.05, "positive time warp did not change the envelope");
    assert!(
        cpos > cn + 0.05,
        "positive time warp did not delay/stretch the energy"
    );

    // Negative: reverse micro-swells. Reversal is only identifiable on
    // material that is asymmetric in time, so use the percussive train and
    // measure the attack/decay asymmetry of the envelope.
    let train = percussive_train(4.0);
    let short = linear()
        .with(P::Decay, 0.5)
        .with(P::Diffusion, 0.0)
        .with(P::Density, 60.0);
    let n0 = render(&short, &train);
    let neg = render(&short.with(P::TimeWarp, -100.0), &train);
    let pos = render(&short.with(P::TimeWarp, 100.0), &train);
    let (k0, kneg, kpos) = (
        attack_skew(&n0.l[..s(3.0)]),
        attack_skew(&neg.l[..s(3.0)]),
        attack_skew(&pos.l[..s(3.0)]),
    );
    println!("EH-04 time warp attack skew on a percussive train: neutral {k0:.2}, -100 {kneg:.2}, +100 {kpos:.2}");
    assert!(
        k0 > 0.0,
        "neutral should still lean forward (fast attack, slow decay): {k0}"
    );
    assert!(
        kneg < -1.0 && kneg < k0 - 2.0,
        "negative time warp did not add reverse swells: skew {kneg} vs {k0}"
    );
    assert!(
        kpos > k0,
        "positive time warp should not reverse: {kpos} vs {k0}"
    );
    assert!(
        neg.max_diff(&pos) > 0.01,
        "the two directions sound the same"
    );

    // Same number of samples out as in, no latency: the dry path is untouched.
    assert_eq!(neutral.len(), input.len());
    let dry = render(&base.with(P::TimeWarp, 100.0).with(P::Mix, 0.0), &input);
    assert_same(&dry, &input, "dry path under time warp");
}

#[test]
fn time_warp_zero_and_granular_zero_spawn_nothing() {
    let mut e = engine(&linear());
    let mut out = chord(2.0);
    e.process(&mut out.l, &mut out.r);
    assert_eq!(e.take_meter().grains, 0);
}

fn stochastic() -> ParamValues {
    wet()
        .with(P::Mode, 3.0)
        .with(P::GrainAmount, 70.0)
        .with(P::Chaos, 60.0)
        .with(P::Blur, 40.0)
        .with(P::Spectral, 40.0)
}

#[test]
fn same_seed_state_and_events_are_bit_identical() {
    let input = chord(3.0);
    let events = [
        ev(s(0.4), P::Reverse, 80.0),
        ev(s(0.9), P::Mode, 5.0),
        ev(s(1.3), P::Seed, 4242.0),
        ev(s(1.9), P::TimeWarp, -60.0),
    ];
    let run = || {
        let mut e = engine(&stochastic());
        analysis::render_with(&mut e, &input, &events, &[256])
    };
    let (a, b) = (run(), run());
    assert_same(&a, &b, "two identical runs");
    // And again after a reset of the same instance.
    let mut e = engine(&stochastic());
    let first = analysis::render_with(&mut e, &input, &[], &[256]);
    e.reset();
    let second = analysis::render_with(&mut e, &input, &[], &[256]);
    assert_same(
        &first,
        &second,
        "reset did not restore a deterministic start",
    );
}

#[test]
fn a_different_seed_changes_stochastic_paths_only() {
    let input = chord(3.0);
    let a = render(&stochastic().with(P::Seed, 1.0), &input);
    let b = render(&stochastic().with(P::Seed, 2.0), &input);
    assert!(
        a.max_diff(&b) > 1.0e-3,
        "seed had no effect on an active stochastic path"
    );
    // With every stochastic path inactive the seed must not matter at all.
    let quiet = linear()
        .with(P::Shimmer, 40.0)
        .with(P::Gravity, -30.0)
        .with(P::Evolution, 50.0)
        .with(P::Resonance, 30.0);
    let c = render(&quiet.with(P::Seed, 1.0), &input);
    let d = render(&quiet.with(P::Seed, 65_535.0), &input);
    assert_same(&c, &d, "seed changed a deterministic path");
}

#[test]
fn seed_change_does_not_clear_the_tail() {
    let input = chord(3.0);
    let mut e = engine(&stochastic());
    let out = analysis::render_with(&mut e, &input, &[ev(s(1.5), P::Seed, 9.0)], &[256]);
    let before = out.slice(s(1.4)..s(1.5)).rms();
    let after = out.slice(s(1.5)..s(1.6)).rms();
    assert!(
        after > 0.5 * before,
        "tail dropped at the seed change: {before} -> {after}"
    );
    // No click either: the step across the event is no larger than nearby steps.
    let step = (out.l[s(1.5)] - out.l[s(1.5) - 1]).abs();
    let typical = out.l[s(1.4)..s(1.5)]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(step <= typical * 1.5 + 1e-6, "{step} vs {typical}");
}
