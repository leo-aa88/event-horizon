//! EH-02: stereo behaviour, pre-delay timing, calibrated RT60 and
//! density/energy metrics.

mod common;
use common::*;

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64) * (*v as f64)).sum()
}

#[test]
fn one_sided_and_antiphase_input_fills_both_wet_sides() {
    let v = linear().with(P::Decay, 3.0);
    let n = s(3.0);
    let both = render(&v, &analysis::impulse(n, 1.0, 1.0));
    let reference = energy(&both.l) + energy(&both.r);
    for (name, l, r) in [
        ("left only", 1.0, 0.0),
        ("right only", 0.0, 1.0),
        ("antiphase", 1.0, -1.0),
    ] {
        let out = render(&v, &analysis::impulse(n, l, r));
        let (el, er) = (energy(&out.l), energy(&out.r));
        assert!(el > 0.0 && er > 0.0, "{name}: a wet side is empty");
        let balance = 10.0 * (el / er).log10();
        assert!(
            balance.abs() < 3.0,
            "{name}: wet sides unbalanced by {balance:.1} dB"
        );
        // Not a decorrelation trick that cancels in mono either.
        let mono: Vec<f32> = out
            .l
            .iter()
            .zip(out.r.iter())
            .map(|(a, b)| 0.5 * (a + b))
            .collect();
        assert!(
            energy(&mono) > 0.05 * (el + er),
            "{name}: wet cancels in mono"
        );
        let in_energy = (l * l + r * r) as f64 / 2.0;
        let rel = 10.0 * ((el + er) / in_energy / reference).log10();
        assert!(
            rel.abs() < 3.0,
            "{name}: wet energy {rel:.1} dB away from the in-phase case"
        );
        // A mono source must come back decorrelated, not as a centred copy.
        assert!(
            analysis::correlation(&out.l, &out.r).abs() < 0.5,
            "{name}: wet is not decorrelated"
        );
    }
}

fn onset(x: &Stereo) -> usize {
    x.l.iter()
        .zip(x.r.iter())
        .position(|(a, b)| a.abs() > 1.0e-9 || b.abs() > 1.0e-9)
        .expect("no wet onset")
}

#[test]
fn predelay_moves_the_wet_onset_by_the_requested_time_within_one_sample() {
    let base = linear().with(P::Diffusion, 0.0);
    for rate in [44_100.0f64, 48_000.0, 96_000.0] {
        let n = (rate * 1.2) as usize;
        let at = |ms: f64| {
            let out = analysis::render(
                &base.with(P::Predelay, ms),
                rate,
                &analysis::impulse(n, 1.0, 1.0),
            );
            onset(&out) as i64
        };
        let zero = at(0.0);
        for ms in [1.0, 20.0, 33.3, 100.0, 250.0] {
            let want = (ms * rate / 1000.0).round() as i64;
            let got = at(ms) - zero;
            assert!(
                (got - want).abs() <= 1,
                "{rate} Hz, {ms} ms: onset moved {got} samples, wanted {want}"
            );
        }
    }
}

#[test]
fn predelay_never_delays_the_dry_signal() {
    let input = signals::noise_burst(FSF, 0.5, 1.0, 0.5, 3);
    let v = ParamValues::default()
        .with(P::Predelay, 250.0)
        .with(P::Mix, 50.0);
    let out = render(&v, &input);
    // The first samples are dry only (the wet path has not arrived yet), at
    // the dry gain of a 50 % mix, with no latency at all.
    let g = (0.5f32 * std::f32::consts::FRAC_PI_2).cos();
    for i in 0..256 {
        assert!((out.l[i] - input.l[i] * g).abs() < 1.0e-6, "sample {i}");
    }
}

#[test]
fn rt60_matches_decay_within_20_percent_in_the_calibrated_linear_case() {
    let mut worst = 0.0f32;
    for rate in [44_100.0f64, 48_000.0, 96_000.0] {
        for decay in [0.5f64, 1.0, 2.0, 5.0, 12.0, 30.0] {
            for size in [0.5f64, 1.6, 4.0] {
                if rate != 48_000.0 && !(decay == 2.0 || decay == 12.0) {
                    continue;
                }
                let v = linear().with(P::Decay, decay).with(P::Size, size);
                let n = ((decay * 2.0 + 2.0) * rate) as usize;
                let out = analysis::render(&v, rate, &analysis::impulse(n, 1.0, 1.0));
                let got = analysis::rt60(&out.l, rate as f32).expect("decays");
                let err = got / decay as f32 - 1.0;
                worst = worst.max(err.abs());
                assert!(
                    err.abs() < 0.20,
                    "{rate} Hz decay {decay} size {size}: measured {got:.2} s ({:+.1} %)",
                    err * 100.0
                );
            }
        }
    }
    println!("EH-02 worst RT60 error: {:.1} %", worst * 100.0);
}

#[test]
fn band_controls_shorten_their_band_only() {
    // Halving the high band's relative decay must shorten the high-band
    // RT60 and leave the low-mid band alone.
    let band_rt = |v: &ParamValues, lo: f32, hi: f32| {
        let out = render(v, &analysis::impulse(s(8.0), 1.0, 1.0));
        // Band-limit with a crude FFT mask by measuring energy decay per window.
        let win = s(0.25);
        let e: Vec<f32> = out
            .l
            .chunks(win)
            .map(|c| analysis::band_energy(c, FSF, lo, hi).max(1e-30))
            .collect();
        // Slope in dB/s between 0.5 s and 3 s.
        let (a, b) = (e[2], e[12]);
        -60.0 / ((10.0 * (b / a).log10()) / 2.5)
    };
    let flat = linear().with(P::Decay, 4.0);
    let dark = flat.with(P::BandHigh, 25.0);
    let (flat_hi, dark_hi) = (
        band_rt(&flat, 6000.0, 12_000.0),
        band_rt(&dark, 6000.0, 12_000.0),
    );
    let (flat_mid, dark_mid) = (band_rt(&flat, 300.0, 800.0), band_rt(&dark, 300.0, 800.0));
    assert!(
        (flat_hi / 4.0 - 1.0).abs() < 0.3,
        "flat high band {flat_hi}"
    );
    assert!(
        dark_hi < 0.45 * flat_hi,
        "high band did not shorten: {dark_hi} vs {flat_hi}"
    );
    assert!(
        (dark_mid / flat_mid - 1.0).abs() < 0.15,
        "low-mid band moved: {dark_mid} vs {flat_mid}"
    );
}

/// Share of samples outside one standard deviation in a window: about 0.32
/// for a dense (Gaussian-like) response, near zero for sparse echoes.
fn echo_density(x: &[f32]) -> f32 {
    let sd = analysis::rms(x);
    if sd <= 0.0 {
        return 0.0;
    }
    x.iter().filter(|v| v.abs() > sd).count() as f32 / x.len() as f32
}

#[test]
fn response_becomes_dense_and_density_control_makes_it_denser_sooner() {
    // Input diffusion off, so the build-up measured here is the tank's own.
    let ir = |density: f64| {
        render(
            &linear()
                .with(P::Decay, 4.0)
                .with(P::Diffusion, 0.0)
                .with(P::Density, density),
            &analysis::impulse(s(2.0), 1.0, 1.0),
        )
    };
    let sparse = ir(0.0);
    let dense = ir(100.0);
    for (name, r) in [
        ("early", s(0.03)..s(0.13)),
        ("mid", s(0.13)..s(0.33)),
        ("late", s(1.0)..s(1.2)),
    ] {
        println!(
            "EH-02 echo density {name}: Density 0 -> {:.3}, Density 100 -> {:.3}",
            echo_density(&sparse.l[r.clone()]),
            echo_density(&dense.l[r])
        );
    }
    let early = s(0.03)..s(0.13);
    let late = s(1.0)..s(1.2);
    let (se, sl) = (
        echo_density(&sparse.l[early.clone()]),
        echo_density(&sparse.l[late.clone()]),
    );
    let (de, dl) = (echo_density(&dense.l[early]), echo_density(&dense.l[late]));
    assert!(
        sl > 0.25 && dl > 0.25,
        "late response is not dense: {sl} {dl}"
    );
    assert!(
        sl > se * 1.3,
        "density did not build up over time: {se} -> {sl}"
    );
    assert!(
        de > se * 1.3,
        "Density control did not increase early density: {de} vs {se}"
    );
}

#[test]
fn wet_energy_grows_with_decay_and_stays_finite() {
    let e = |decay: f64| {
        let out = render(
            &linear().with(P::Decay, decay),
            &signals::noise_burst(FSF, 0.5, 6.0, 0.25, 1),
        );
        energy(&out.l) + energy(&out.r)
    };
    let (a, b, c) = (e(0.5), e(3.0), e(30.0));
    assert!(a.is_finite() && c.is_finite());
    assert!(b > a * 1.5 && c > b * 1.2, "{a} {b} {c}");
}
