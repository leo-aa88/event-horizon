//! EH-03: recursive pitch shifting. The shifter sits inside the feedback
//! loop, so each traversal shifts again: +12 st turns f into 2f and later
//! 4f. A shifter placed after the reverb could never produce 4f.

mod common;
use common::*;

fn shimmer(interval: f64, amount: f64) -> ParamValues {
    linear()
        .with(P::Decay, 10.0)
        .with(P::Shimmer, amount)
        .with(P::Interval, interval)
        .with(P::Size, 1.0)
}

/// Level of `freq` in consecutive windows.
fn track(out: &Stereo, freq: f32, win: usize) -> Vec<f32> {
    out.l
        .chunks(win)
        .filter(|c| c.len() == win)
        .map(|c| analysis::tone_level(c, freq, FSF))
        .collect()
}

fn first_above(levels: &[f32], threshold: f32) -> Option<usize> {
    levels.iter().position(|l| *l > threshold)
}

#[test]
fn octave_up_cascades_f_to_2f_then_4f() {
    let f = 440.0;
    let out = render(
        &shimmer(12.0, 100.0),
        &signals::sine_burst(f, FSF, 0.25, 5.0, 0.5),
    );
    let win = s(0.1);
    let (l1, l2, l4, l8) = (
        track(&out, f, win),
        track(&out, 2.0 * f, win),
        track(&out, 4.0 * f, win),
        track(&out, 8.0 * f, win),
    );
    let thr = 2.0e-4;
    let (t2, t4) = (
        first_above(&l2, thr).expect("no 2f"),
        first_above(&l4, thr).expect("no 4f"),
    );
    let t8 = first_above(&l8, thr).expect("no 8f");
    println!("EH-03 up: 2f first at window {t2}, 4f at {t4}, 8f at {t8}");
    assert!(
        t2 < t4 && t4 < t8,
        "octaves did not appear in order: 2f@{t2} 4f@{t4} 8f@{t8}"
    );
    // The balance keeps moving upward: recirculation, not a single shift.
    let ratio = |a: &[f32], b: &[f32], i: usize| b[i] / a[i].max(1e-9);
    assert!(
        ratio(&l1, &l2, 30) > 3.0 * ratio(&l1, &l2, 4),
        "2f/f did not grow"
    );
    assert!(
        ratio(&l2, &l4, 30) > 3.0 * ratio(&l2, &l4, 6),
        "4f/2f did not grow"
    );
}

#[test]
fn octave_down_cascades_f_to_half_then_quarter() {
    let f = 1760.0;
    let out = render(
        &shimmer(-12.0, 100.0),
        &signals::sine_burst(f, FSF, 0.25, 5.0, 0.5),
    );
    let win = s(0.1);
    let (l2, l4) = (track(&out, f / 2.0, win), track(&out, f / 4.0, win));
    let thr = 2.0e-4;
    let (t2, t4) = (
        first_above(&l2, thr).expect("no f/2"),
        first_above(&l4, thr).expect("no f/4"),
    );
    println!("EH-03 down: f/2 first at window {t2}, f/4 at {t4}");
    assert!(t2 < t4, "f/2@{t2} f/4@{t4}");
    // Nothing went up.
    let up = track(&out, 2.0 * f, win);
    assert!(
        up.iter()
            .all(|l| *l < 0.02 * l2.iter().cloned().fold(0.0, f32::max)),
        "energy appeared above the source"
    );
}

#[test]
fn shimmer_off_removes_the_cascade() {
    let f = 440.0;
    let input = signals::sine_burst(f, FSF, 0.25, 4.0, 0.5);
    let off = render(&shimmer(12.0, 0.0), &input);
    let on = render(&shimmer(12.0, 100.0), &input);
    let late = s(1.0)..s(4.0);
    let fundamental = analysis::tone_level(&off.l[late.clone()], f, FSF);
    assert!(fundamental > 1.0e-3);
    for h in [2.0, 4.0] {
        let lvl_off = analysis::tone_level(&off.l[late.clone()], h * f, FSF);
        let lvl_on = analysis::tone_level(&on.l[late.clone()], h * f, FSF);
        assert!(
            lvl_off < 1.0e-3 * fundamental,
            "{h}f present with Shimmer off: {lvl_off} vs {fundamental}"
        );
        assert!(
            lvl_on > 50.0 * lvl_off.max(1e-9),
            "{h}f not created by Shimmer: {lvl_on} vs {lvl_off}"
        );
    }
}

#[test]
fn fractional_intervals_land_within_30_cents() {
    let f = 880.0;
    // Intervals at least 1.5 st from the source so the shifted component is
    // isolated from it inside the +/-0.9 st analysis band.
    for st in [7.0f64, 3.5, -5.25, 12.0, -12.0, 1.5, -2.37, 16.9] {
        let out = render(
            &shimmer(st, 100.0).with(P::Decay, 6.0),
            &signals::sine_burst(f, FSF, 0.4, 2.5, 0.5),
        );
        let want = f * 2.0f32.powf(st as f32 / 12.0);
        let (lo, hi) = (
            want * 2.0f32.powf(-0.9 / 12.0),
            want * 2.0f32.powf(0.9 / 12.0),
        );
        let seg = &out.l[s(0.4)..s(0.4) + 65_536];
        // An overlap-add shifter produces a tight sideband cluster (spacing
        // |1 - ratio| / window, 8 to 17 Hz here). The 0.7 Hz analysis bins
        // resolve it, so the pitch is the cluster's power centroid; the
        // strongest single bin is reported for reference.
        let got = analysis::band_centroid(seg, FSF, lo, hi);
        let (peak, mag) = analysis::peak_in_band(seg, FSF, lo, hi);
        let cents = 1200.0 * (got / want).log2();
        println!(
            "EH-03 interval {st:+.2} st: wanted {want:.1} Hz, centroid {got:.1} Hz ({cents:+.1} cents), strongest bin {peak:.1} Hz"
        );
        assert!(mag > 1.0e-4, "interval {st}: no shifted component");
        assert!(cents.abs() < 30.0, "interval {st}: {cents:.1} cents off");
    }
}

#[test]
fn shimmer_amount_scales_the_shifted_share() {
    let f = 440.0;
    let input = signals::sine_burst(f, FSF, 0.25, 3.0, 0.5);
    let share = |amount: f64| {
        let out = render(&shimmer(12.0, amount), &input);
        let seg = &out.l[s(0.5)..s(1.5)];
        analysis::tone_level(seg, 2.0 * f, FSF) / analysis::tone_level(seg, f, FSF)
    };
    let (a, b, c) = (share(10.0), share(40.0), share(100.0));
    assert!(a > 0.0 && b > 2.0 * a && c > 1.5 * b, "{a} {b} {c}");
}
