//! EH-08: the output depends on the absolute sample stream and event
//! positions only, never on how the host cuts it into blocks.

mod common;
use common::*;

fn stream() -> (ParamValues, Stereo, Vec<TimedEvent>) {
    let v = ParamValues::default()
        .with(P::Mix, 70.0)
        .with(P::GrainAmount, 50.0)
        .with(P::Chaos, 60.0)
        .with(P::Resonance, 40.0)
        .with(P::Gravity, 30.0)
        .with(P::Spectral, 40.0)
        .with(P::Blur, 40.0);
    let input = chord(4.0);
    // Events on block edges of several sizes, one sample either side of
    // them, and at arbitrary positions; includes Freeze, mode and seed.
    let events = vec![
        ev(1, P::Decay, 20.0),
        ev(255, P::Shimmer, 60.0),
        ev(256, P::Size, 2.5),
        ev(257, P::Interval, -7.3),
        ev(1024, P::Mode, 2.0),
        ev(4097, P::Predelay, 80.0),
        ev(s(0.5) + 17, P::Seed, 777.0),
        ev(s(0.8), P::Mode, 5.0),
        ev(s(0.8), P::Reverse, 90.0), // two events on the same sample
        ev(s(1.1) + 3, P::Freeze, 1.0),
        ev(s(1.6) + 511, P::Mode, 8.0),
        ev(s(2.0), P::TimeWarp, -80.0),
        ev(s(2.2) + 1, P::Freeze, 0.0),
        ev(s(2.5), P::Mode, 6.0),
        ev(s(2.9) + 63, P::Mix, 35.0),
        ev(s(3.3), P::Bypass, 1.0),
        ev(s(3.6) + 129, P::Bypass, 0.0),
    ];
    (v, input, events)
}

#[test]
fn output_is_identical_for_every_block_partition() {
    let (v, input, events) = stream();
    let run = |blocks: &[usize]| {
        let mut e = engine(&v);
        analysis::render_with(&mut e, &input, &events, blocks)
    };
    let reference = run(&[256]);
    assert!(reference.all_finite() && reference.rms() > 1.0e-3);
    let partitions: [(&str, &[usize]); 7] = [
        ("1", &[1]),
        ("17", &[17]),
        ("64", &[64]),
        ("128", &[128]),
        ("1024", &[1024]),
        (
            "irregular",
            &[1, 3, 7, 250, 31, 1024, 2, 513, 64, 5, 4096, 19],
        ),
        ("whole stream", &[usize::MAX / 2]),
    ];
    for (name, blocks) in partitions {
        let out = run(blocks);
        let diff = out.max_diff(&reference);
        println!("EH-08 partition {name}: max abs difference {diff:e}");
        assert!(
            diff <= 1.0e-5,
            "partition {name}: max abs difference {diff}"
        );
    }
}

#[test]
fn a_parameter_change_has_no_effect_before_its_sample() {
    let (v, input, _) = stream();
    for (at, id, plain) in [
        (s(0.7) + 5, P::Mix, 0.0),
        (s(1.0) + 301, P::Decay, 0.3),
        (s(0.5) + 1, P::Mode, 6.0),
        (s(1.2) + 77, P::Freeze, 1.0),
    ] {
        for blocks in [&[256usize][..], &[1024], &[7, 300]] {
            let mut a = engine(&v);
            let mut b = engine(&v);
            let plain_run = analysis::render_with(&mut a, &input, &[], blocks);
            let with_event = analysis::render_with(&mut b, &input, &[ev(at, id, plain)], blocks);
            assert_same(
                &plain_run.slice(0..at),
                &with_event.slice(0..at),
                "output before the event",
            );
            let after = plain_run
                .slice(at..input.len())
                .max_diff(&with_event.slice(at..input.len()));
            assert!(after > 1.0e-4, "{:?} at {at} had no effect afterwards", id);
        }
    }
}

#[test]
fn events_on_the_same_sample_apply_in_order() {
    let v = wet();
    let input = chord(1.0);
    let at = s(0.25);
    let mut a = engine(&v);
    let mut b = engine(&v);
    let last_wins = analysis::render_with(
        &mut a,
        &input,
        &[ev(at, P::Decay, 0.3), ev(at, P::Decay, 60.0)],
        &[256],
    );
    let only_last = analysis::render_with(&mut b, &input, &[ev(at, P::Decay, 60.0)], &[256]);
    assert_same(&last_wins, &only_last, "equal-frame event order");
}

/// Largest sample-to-sample step.
fn max_step(x: &Stereo) -> f32 {
    let d = |v: &[f32]| {
        v.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    };
    d(&x.l).max(d(&x.r))
}

#[test]
fn rapid_mode_and_size_switching_makes_no_spikes() {
    // Sustained chord; reference is the same patch left alone.
    let v = wet().with(P::Decay, 6.0);
    let input = signals::synth_chord(&[48.0, 55.0, 64.0], FSF, 6.0, 6.0, 0.5);
    let reference = render(&v, &input);
    let (ref_peak, ref_step) = (reference.peak(), max_step(&reference));

    let mut events = Vec::new();
    let mut k = 0usize;
    let mut at = s(0.5);
    while at < s(5.5) {
        events.push(ev(at, P::Mode, (k % 10) as f64));
        if k % 3 == 0 {
            events.push(ev(at + 7, P::Size, [0.5, 4.0, 1.6, 2.7][k % 4]));
        }
        k += 1;
        // From every 5 ms up to every 60 ms.
        at += s(0.005) + (k * 37 % 2640);
    }
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &input, &events, &[64]);
    let (peak, step) = (out.peak(), max_step(&out));
    println!(
        "EH-08 rapid switching ({} events): peak {peak:.3} (reference {ref_peak:.3}), largest step {step:.4} (reference {ref_step:.4})",
        events.len()
    );
    assert!(out.all_finite());
    assert!(
        peak <= ref_peak * 2.0,
        "switching spike: {peak} vs reference {ref_peak}"
    );
    assert!(
        step <= ref_step * 3.0,
        "switching click: {step} vs reference {ref_step}"
    );
    assert_eq!(e.take_meter().poison_resets, 0);
}

#[test]
fn mode_change_keeps_the_existing_tail() {
    let v = wet().with(P::Decay, 8.0);
    let input = chord(4.0);
    for target in [1.0, 3.0, 7.0, 9.0] {
        let mut e = engine(&v);
        let out = analysis::render_with(&mut e, &input, &[ev(s(2.0), P::Mode, target)], &[256]);
        let before = out.slice(s(1.8)..s(2.0)).rms();
        let after = out.slice(s(2.1)..s(2.3)).rms();
        assert!(
            after > 0.25 * before,
            "mode {target}: tail dropped from {before} to {after}"
        );
    }
}
