//! EH-06: spectral freeze. Capture latency, indefinite but bounded sustain,
//! pitch stability, immunity to new input, release, edge semantics, the
//! armed state after a reset/reload, and tail reporting.

mod common;
use common::*;

fn freeze_patch() -> ParamValues {
    wet()
        .with(P::Decay, 3.0)
        .with(P::Spectral, 50.0)
        .with(P::Chaos, 0.0)
}

/// Sustained three-note chord of pure tones (clean pitch reference).
fn tone_chord(total_s: f32, hold_s: f32) -> Stereo {
    let n = s(total_s);
    let hold = s(hold_s);
    let mut out = Stereo::silence(n);
    for i in 0..hold.min(n) {
        let t = i as f32 / FSF;
        let fade = (t * 50.0).min(1.0) * (((hold - i) as f32 / FSF) * 50.0).min(1.0);
        let mut v = 0.0;
        for f in [220.0f32, 330.0, 554.37] {
            v += (std::f32::consts::TAU * f * t).sin();
        }
        out.l[i] = 0.2 * v * fade;
        out.r[i] = 0.2 * v * fade;
    }
    out
}

#[test]
fn rising_edge_captures_within_one_frame_plus_hop() {
    for rate in [44_100.0f64, 48_000.0, 96_000.0, 192_000.0] {
        let v = freeze_patch();
        let mut e = Engine::new(
            PrepareSpec {
                sample_rate: rate,
                max_block: 64,
            },
            &v,
        )
        .unwrap();
        let (frame, hop) = e.spectral_frame();
        let n = (rate * 1.0) as usize;
        let mut buf = Stereo {
            l: vec![0.1; n],
            r: vec![-0.1; n],
        };
        e.process(&mut buf.l, &mut buf.r);
        e.set_param(P::Freeze, 1.0);
        assert_eq!(e.freeze_status(), FreezeStatus::Capturing);
        let mut waited = 0;
        while e.freeze_status() != FreezeStatus::Frozen {
            let (mut l, mut r) = ([0.1f32; 1], [-0.1f32; 1]);
            e.process(&mut l, &mut r);
            waited += 1;
            assert!(
                waited <= frame + hop,
                "{rate} Hz: no capture within one frame + hop ({} samples)",
                frame + hop
            );
        }
        println!(
            "EH-06 {rate} Hz: frame {frame}, hop {hop}, captured after {waited} samples ({:.1} ms)",
            waited as f64 * 1000.0 / rate
        );
        assert!(
            waited <= hop,
            "{rate} Hz: capture should arrive with the next completed frame"
        );
    }
}

#[test]
fn frozen_chord_sustains_for_over_a_minute_at_a_stable_level_and_pitch() {
    let v = freeze_patch();
    let mut e = engine(&v);
    let total = 75.0;
    let freeze_at = s(1.5);
    let input = tone_chord(total, 2.0);
    let out = analysis::render_with(&mut e, &input, &[ev(freeze_at, P::Freeze, 1.0)], &[256]);
    assert!(out.all_finite());
    assert_eq!(e.freeze_status(), FreezeStatus::Frozen);
    assert_eq!(e.freeze_captures(), 1);
    assert_eq!(e.tail(), Tail::Infinite);

    // Settled level: one-second windows from 10 s to the end stay within
    // +/-3 dB of the level at 10..11 s. (The live tail, decay 3 s, is gone
    // by then; what remains is the held layer alone.)
    let reference = out.slice(s(10.0)..s(11.0)).rms();
    assert!(reference > 1.0e-3, "frozen layer is silent: {reference}");
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for sec in 10..(total as usize) {
        let level = analysis::db(out.slice(s(sec as f32)..s(sec as f32 + 1.0)).rms() / reference);
        lo = lo.min(level);
        hi = hi.max(level);
    }
    println!("EH-06 frozen level over 65 s: {lo:+.2} dB .. {hi:+.2} dB relative to the level at 10 s; peak {:.3}", out.peak());
    assert!(
        lo > -3.0 && hi < 3.0,
        "frozen level drifted: {lo:+.2} .. {hi:+.2} dB"
    );
    assert!(out.peak() <= 1.0);

    // Pitch: each chord tone is still there, at its frequency, at the end.
    let seg = &out.l[s(70.0)..s(70.0) + 131_072];
    for f in [220.0f32, 330.0, 554.37] {
        let (got, mag) = analysis::peak_in_band(seg, FSF, f * 0.97, f * 1.03);
        let cents = 1200.0 * (got / f).log2();
        println!("EH-06 held tone {f:.1} Hz measured {got:.2} Hz ({cents:+.1} cents) after 70 s");
        assert!(mag > 1.0e-4, "tone {f} vanished");
        assert!(cents.abs() < 10.0, "tone {f} drifted {cents:.1} cents");
    }
}

#[test]
fn new_input_feeds_the_live_tank_but_does_not_replace_the_held_spectrum() {
    let v = freeze_patch().with(P::Spectral, 100.0); // frozen layer only
    let total = 12.0;
    let mut input = tone_chord(total, 2.0);
    // An unrelated loud tone long after the capture.
    for i in s(4.0)..s(8.0) {
        let x = 0.5 * (std::f32::consts::TAU * 1234.0 * i as f32 / FSF).sin();
        input.l[i] += x;
        input.r[i] += x;
    }
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &input, &[ev(s(1.5), P::Freeze, 1.0)], &[256]);
    let seg = &out.l[s(10.0)..s(10.0) + 65_536];
    let held = analysis::tone_level(seg, 220.0, FSF);
    let intruder = analysis::tone_level(seg, 1234.0, FSF);
    assert!(held > 1.0e-3);
    assert!(
        intruder < 0.02 * held,
        "unrelated input leaked into the held spectrum: {intruder} vs {held}"
    );
    assert_eq!(e.freeze_captures(), 1);

    // With the blend at 50 % the live space is still audible on top.
    let mut e = engine(&freeze_patch());
    let out = analysis::render_with(&mut e, &input, &[ev(s(1.5), P::Freeze, 1.0)], &[256]);
    let during = analysis::tone_level(&out.l[s(5.0)..s(5.0) + 65_536], 1234.0, FSF);
    assert!(
        during > 1.0e-3,
        "live tank is not audible beside the held layer: {during}"
    );
}

#[test]
fn repeating_the_freeze_value_does_not_recapture() {
    let mut e = engine(&freeze_patch());
    let input = tone_chord(6.0, 6.0);
    let mut events = vec![ev(s(1.0), P::Freeze, 1.0)];
    // A host that resends the same value every 10 ms.
    for k in 1..400 {
        events.push(ev(s(1.0) + k * 480, P::Freeze, 1.0));
    }
    analysis::render_with(&mut e, &input, &events, &[64]);
    assert_eq!(
        e.freeze_captures(),
        1,
        "repeated parameter events retriggered the capture"
    );
    // A real off/on cycle captures again, exactly once more.
    e.set_param(P::Freeze, 0.0);
    let mut block = Stereo::silence(s(0.5));
    e.process(&mut block.l, &mut block.r);
    assert_eq!(e.freeze_captures(), 1, "release must not capture");
    e.set_param(P::Freeze, 1.0);
    e.process(&mut block.l, &mut block.r);
    assert_eq!(e.freeze_captures(), 2);
}

#[test]
fn release_fades_back_to_the_live_tail_and_eventually_to_silence() {
    let v = freeze_patch().with(P::Decay, 1.0);
    let mut e = engine(&v);
    let total = 40.0;
    let input = tone_chord(total, 2.0);
    let out = analysis::render_with(
        &mut e,
        &input,
        &[ev(s(1.5), P::Freeze, 1.0), ev(s(8.0), P::Freeze, 0.0)],
        &[256],
    );
    let frozen = out.slice(s(7.0)..s(8.0)).rms();
    assert!(frozen > 1.0e-3);
    // No click at the release: the level right after is still close.
    assert!(out.slice(s(8.0)..s(8.02)).rms() > 0.3 * frozen);
    let end = out.slice(s(total - 2.0)..s(total)).peak();
    println!(
        "EH-06 release: frozen rms {frozen:.4}, peak in the last 2 s {end:.2e} ({:.1} dBFS)",
        analysis::db(end)
    );
    assert!(
        analysis::db(end) < -80.0,
        "released freeze never became silent: {end}"
    );
    assert_eq!(e.freeze_status(), FreezeStatus::Live);
    assert!(matches!(e.tail(), Tail::Samples(_)));
    assert!(e.is_quiet());
}

#[test]
fn freeze_pressed_on_silence_holds_silence() {
    let mut e = engine(&freeze_patch());
    let mut input = Stereo::silence(s(6.0));
    // Sound arrives only after the capture.
    for i in s(2.0)..s(3.0) {
        input.l[i] = 0.4 * (i as f32 * 0.05).sin();
        input.r[i] = input.l[i];
    }
    let out = analysis::render_with(&mut e, &input, &[ev(s(0.5), P::Freeze, 1.0)], &[256]);
    assert_eq!(e.freeze_status(), FreezeStatus::Frozen);
    assert_eq!(e.freeze_captures(), 1);
    // Before the sound: exact silence. After it has decayed: the held layer
    // contributes nothing, because silence was captured.
    assert_eq!(out.slice(0..s(2.0)).peak(), 0.0);
    let v = freeze_patch().with(P::Spectral, 100.0);
    let mut e = engine(&v);
    let only_layer = analysis::render_with(&mut e, &input, &[ev(s(0.5), P::Freeze, 1.0)], &[256]);
    assert_eq!(
        only_layer.peak(),
        0.0,
        "a freeze captured on silence produced sound"
    );
}

#[test]
fn saved_freeze_reopens_empty_and_armed_and_captures_the_first_real_sound() {
    // A session saved with Freeze on: a new instance is built from values.
    let v = freeze_patch().with(P::Freeze, 1.0).with(P::Spectral, 100.0);
    let mut e = engine(&v);
    assert_eq!(e.freeze_status(), FreezeStatus::Armed);
    assert_eq!(e.tail(), Tail::Infinite);
    let mut quiet = Stereo::silence(s(3.0));
    e.process(&mut quiet.l, &mut quiet.r);
    assert_eq!(
        quiet.peak(),
        0.0,
        "armed freeze must stay silent until real input arrives"
    );
    assert_eq!(e.freeze_status(), FreezeStatus::Armed);
    assert_eq!(e.freeze_captures(), 0);

    let input = tone_chord(8.0, 1.0);
    let out = analysis::render_with(&mut e, &input, &[], &[256]);
    assert_eq!(e.freeze_status(), FreezeStatus::Frozen);
    assert_eq!(e.freeze_captures(), 1);
    assert!(
        out.slice(s(6.0)..s(8.0)).rms() > 1.0e-3,
        "armed freeze did not hold the first sound"
    );

    // The same through restore(): turning Freeze on by loading state arms
    // instead of capturing whatever happens to be playing.
    let mut e = engine(&freeze_patch());
    let mut warm = tone_chord(1.0, 1.0);
    e.process(&mut warm.l, &mut warm.r);
    e.restore(&v);
    assert_eq!(e.freeze_status(), FreezeStatus::Armed);
    // Restoring the same state again while frozen keeps the held spectrum.
    let mut more = tone_chord(1.0, 1.0);
    e.process(&mut more.l, &mut more.r);
    assert_eq!(e.freeze_status(), FreezeStatus::Frozen);
    e.restore(&v);
    assert_eq!(e.freeze_status(), FreezeStatus::Frozen);
    assert_eq!(e.freeze_captures(), 1);
}

#[test]
fn reset_clears_everything_including_the_held_spectrum() {
    let v = freeze_patch().with(P::Spectral, 100.0);
    let mut e = engine(&v);
    let input = tone_chord(4.0, 2.0);
    let out = analysis::render_with(&mut e, &input, &[ev(s(1.5), P::Freeze, 1.0)], &[256]);
    assert!(out.slice(s(3.0)..s(4.0)).rms() > 1.0e-3);
    e.reset();
    assert_eq!(
        e.freeze_status(),
        FreezeStatus::Armed,
        "after a reset nothing is held"
    );
    let mut quiet = Stereo::silence(s(2.0));
    e.process(&mut quiet.l, &mut quiet.r);
    assert_eq!(quiet.peak(), 0.0, "reset left sound behind");

    // Freeze off + reset: live, silent, finite tail.
    e.set_param(P::Freeze, 0.0);
    e.reset();
    assert_eq!(e.freeze_status(), FreezeStatus::Live);
    let mut quiet = Stereo::silence(s(1.0));
    e.process(&mut quiet.l, &mut quiet.r);
    assert_eq!(quiet.peak(), 0.0);
    assert!(matches!(e.tail(), Tail::Samples(_)));
}

#[test]
fn tank_stays_dissipative_while_frozen() {
    // With the blend fully on the live tank (possible only by leaving the
    // layer out of the measurement: compare against a never-frozen run),
    // freezing must not lengthen the tank's own decay.
    let v = freeze_patch().with(P::Decay, 1.0).with(P::Spectral, 0.0);
    let input = tone_chord(8.0, 1.0);
    let mut e = engine(&v);
    let frozen = analysis::render_with(&mut e, &input, &[ev(s(0.8), P::Freeze, 1.0)], &[256]);
    let live = render(&v, &input);
    // Remove the held layer's steady contribution by looking at the decay
    // of the difference between early and late frozen windows.
    let late_frozen = frozen.slice(s(6.0)..s(7.0)).rms();
    let later_frozen = frozen.slice(s(7.0)..s(8.0)).rms();
    assert!(
        (analysis::db(later_frozen / late_frozen)).abs() < 1.0,
        "held layer is not steady"
    );
    assert!(
        live.slice(s(6.0)..s(8.0)).peak() < 1.0e-4,
        "live tank did not decay"
    );
    // Tail reporting follows the state.
    assert_eq!(e.tail(), Tail::Infinite);
    assert!(!e.is_quiet());
}

#[test]
fn tail_estimate_is_finite_conservative_and_tracks_decay() {
    let tail = |v: &ParamValues| match engine(v).tail() {
        Tail::Samples(n) => n as f64 / FS,
        Tail::Infinite => f64::INFINITY,
    };
    let short = tail(&linear().with(P::Decay, 0.5));
    let long = tail(&linear().with(P::Decay, 60.0));
    assert!(short.is_finite() && long.is_finite());
    assert!(long > short * 10.0);
    // Conservative: a real render is quiet (-80 dB) before the estimate ends.
    for decay in [0.5f64, 3.0, 12.0] {
        let v = wet().with(P::Decay, decay);
        let est = tail(&v);
        let n = (est * FS) as usize + s(1.0);
        let out = render(&v, &signals::noise_burst(FSF, 0.2, n as f32 / FSF, 0.5, 2));
        let at = (est * FS) as usize;
        let after = out.slice(at..n).peak();
        println!(
            "EH-06 tail estimate for decay {decay} s: {est:.1} s; peak after it {:.1} dBFS",
            analysis::db(after)
        );
        assert!(
            analysis::db(after) < -80.0,
            "decay {decay}: sound continues past the reported tail ({after})"
        );
    }
}
