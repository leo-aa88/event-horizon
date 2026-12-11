//! EH-01: all ten modes and thirteen presets produce finite, non-zero wet
//! sound; Mix 0 is the exact dry signal; silence stays silent; Width 0 makes
//! the wet signal mono.

mod common;
use common::*;
use eh_core::presets::FACTORY;
use eh_core::{MODE_COUNT, MODE_NAMES};

fn check_audible(name: &str, values: &ParamValues) {
    let v = values.with(P::Mix, 100.0);
    for (what, input) in [
        ("impulse", analysis::impulse(s(3.0), 1.0, 1.0)),
        ("chord", chord(3.0)),
    ] {
        let out = render(&v, &input);
        assert!(out.all_finite(), "{name}/{what}: non-finite output");
        let late = out.slice(s(1.5)..s(3.0));
        assert!(
            late.rms() > 1.0e-5,
            "{name}/{what}: wet tail is silent ({})",
            late.rms()
        );
        assert!(
            analysis::rms(&late.l) > 1.0e-6 && analysis::rms(&late.r) > 1.0e-6,
            "{name}/{what}: one side is dead"
        );
        assert!(
            out.peak() <= 1.0,
            "{name}/{what}: wet peak {} above full scale",
            out.peak()
        );
    }
}

#[test]
fn all_ten_modes_render_finite_nonzero_wet() {
    for mode in 0..MODE_COUNT {
        check_audible(
            MODE_NAMES[mode],
            &ParamValues::default().with(P::Mode, mode as f64),
        );
    }
}

#[test]
fn all_thirteen_presets_render_finite_nonzero_wet() {
    assert_eq!(FACTORY.len(), 13);
    for p in FACTORY.iter() {
        check_audible(p.name, &p.values());
    }
}

#[test]
fn presets_sound_different_from_each_other() {
    let input = chord(4.0);
    let renders: Vec<Stereo> = FACTORY
        .iter()
        .map(|p| render(&p.values().with(P::Mix, 100.0), &input))
        .collect();
    for i in 0..renders.len() {
        for j in (i + 1)..renders.len() {
            let diff = renders[i].max_diff(&renders[j]);
            let level = renders[i].peak().max(renders[j].peak());
            assert!(
                diff > 0.05 * level,
                "{} and {} are nearly identical ({diff} vs {level})",
                FACTORY[i].name,
                FACTORY[j].name
            );
        }
    }
}

#[test]
fn mix_zero_is_the_exact_dry_signal() {
    let input = signals::noise_burst(FSF, 2.0, 2.0, 0.9, 7);
    // From a settled state the output is bit-identical to the input.
    for mode in 0..MODE_COUNT {
        let v = ParamValues::default()
            .with(P::Mode, mode as f64)
            .with(P::Mix, 0.0);
        let out = render(&v, &input);
        assert_eq!(out, input, "mode {mode}: Mix 0 is not the exact dry signal");
    }
    // After moving Mix to zero while running, it settles to exact dry.
    let v = ParamValues::default();
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &input, &[ev(s(0.5), P::Mix, 0.0)], &[256]);
    assert_ne!(
        out.slice(0..s(0.5)),
        input.slice(0..s(0.5)),
        "wet was not audible before the change"
    );
    assert_eq!(
        out.slice(s(1.0)..s(2.0)),
        input.slice(s(1.0)..s(2.0)),
        "Mix 0 did not settle to exact dry"
    );
}

#[test]
fn mix_zero_keeps_the_tail_running_inside() {
    // Feed a chord at Mix 0, then open the mix: the tail of the chord is there.
    let v = ParamValues::default().with(P::Mix, 0.0);
    let mut e = engine(&v);
    let out = analysis::render_with(&mut e, &chord(4.0), &[ev(s(2.0), P::Mix, 100.0)], &[256]);
    assert!(out.slice(s(2.5)..s(4.0)).rms() > 1.0e-4);
}

#[test]
fn silence_in_gives_exact_silence_out() {
    let silence = Stereo::silence(s(2.0));
    for mode in 0..MODE_COUNT {
        let out = render(&maxed(mode).with(P::Reverse, 100.0), &silence);
        assert_eq!(out, silence, "mode {mode} generated sound from silence");
    }
    for p in FACTORY.iter() {
        let out = render(&p.values(), &silence);
        assert_eq!(
            out, silence,
            "preset {} generated sound from silence",
            p.name
        );
    }
}

#[test]
fn width_zero_makes_the_wet_signal_mono() {
    let mut input = chord(3.0);
    // Make the input clearly stereo.
    for v in input.r.iter_mut() {
        *v *= -0.5;
    }
    for mode in 0..MODE_COUNT {
        let v = wet()
            .with(P::Mode, mode as f64)
            .with(P::Width, 0.0)
            .with(P::GrainAmount, 60.0)
            .with(P::Spectral, 50.0);
        let out = render(&v, &input);
        assert!(out.rms() > 1.0e-4);
        assert_eq!(out.l, out.r, "mode {mode}: wet L != R at Width 0");
    }
    // And a non-zero width is really stereo.
    let out = render(&wet(), &input);
    assert!(analysis::correlation(&out.l, &out.r).abs() < 0.9);
}
