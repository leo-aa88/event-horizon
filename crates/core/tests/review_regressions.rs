//! Regression tests for the defects found by the adversarial review of
//! 2026-12-11 (docs/verification/review-2026-12-11.md). Each test failed
//! before its fix. The labels R1 … R9 are the review's own.
mod common;
use common::*;
use eh_core::edit::{EditModel, RecordingSink};
use eh_core::state::{PluginState, Preset};

/// R1: `is_quiet()` (CLAP `ProcessStatus::Sleep`, VST3 silence flags) turns
/// true while a transient is still inside the pre-delay line.
#[test]
fn quiet_is_not_reported_while_sound_is_still_in_the_predelay() {
    let v = wet().with(P::Predelay, 250.0).with(P::Decay, 2.0);
    let mut e = engine(&v);
    // A 10 ms burst, then silence.
    let n_burst = s(0.010);
    let mut l: Vec<f32> = eh_core::engine::test_noise(1, n_burst).iter().map(|x| x * 0.5).collect();
    let mut r = l.clone();
    e.process(&mut l, &mut r);
    let mut first_quiet = None;
    let mut peak_after_quiet = 0.0f32;
    let mut pos = n_burst;
    for _ in 0..200 {
        let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        e.process(&mut l, &mut r);
        pos += 256;
        if let Some(_q) = first_quiet {
            for x in l.iter().chain(r.iter()) {
                peak_after_quiet = peak_after_quiet.max(x.abs());
            }
        } else if e.is_quiet() {
            first_quiet = Some(pos);
        }
    }
    println!(
        "R1: first is_quiet() at sample {first_quiet:?} ({:?} ms); peak of the output AFTER that: {peak_after_quiet}",
        first_quiet.map(|p| p as f32 / 48.0)
    );
    assert!(
        first_quiet.is_none() || peak_after_quiet < 1.0e-6,
        "engine said 'quiet, host may stop calling process' at sample {first_quiet:?} but then produced peak {peak_after_quiet}"
    );
}

/// R1b: same thing with grains replaying buffered history after the tank died.
#[test]
fn quiet_is_not_reported_while_grains_still_hold_history() {
    let v = wet()
        .with(P::Mode, 5.0)
        .with(P::Predelay, 0.0)
        .with(P::Decay, 0.3)
        .with(P::BandLow, 0.0)
        .with(P::BandLowMid, 0.0)
        .with(P::BandHighMid, 0.0)
        .with(P::BandHigh, 0.0)
        .with(P::GrainAmount, 100.0)
        .with(P::Density, 0.0)
        .with(P::GrainSize, 250.0)
        .with(P::Spectral, 0.0)
        .with(P::Reverse, 100.0);
    for seed in [1u32, 2, 3, 7, 1337] {
        let v = v.with(P::Seed, seed as f64);
        let mut e = engine(&v);
        let n_burst = s(0.05);
        let mut l: Vec<f32> = eh_core::engine::test_noise(1, n_burst).iter().map(|x| x * 0.5).collect();
        let mut r = l.clone();
        e.process(&mut l, &mut r);
        let mut first_quiet = None;
        let mut peak_after_quiet = 0.0f32;
        let mut pos = n_burst;
        for _ in 0..1500 {
            let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
            e.process(&mut l, &mut r);
            pos += 256;
            if first_quiet.is_some() {
                for x in l.iter().chain(r.iter()) {
                    peak_after_quiet = peak_after_quiet.max(x.abs());
                }
            } else if e.is_quiet() {
                first_quiet = Some(pos);
            }
        }
        println!("R1b seed {seed}: first quiet {first_quiet:?}, peak after {peak_after_quiet}");
        assert!(first_quiet.is_none() || peak_after_quiet < 1.0e-6, "seed {seed}: quiet at {first_quiet:?}, then peak {peak_after_quiet}");
    }
}

/// R2: the supported sample-rate range is the one ADR 0002 documents
/// (1 kHz … 768 kHz); anything outside is refused explicitly.
#[test]
fn sample_rate_limits_match_the_documented_range() {
    for sr in [1_000.0, 8_000.0, 22_050.0, 384_000.0, 768_000.0] {
        assert!(Engine::new(PrepareSpec { sample_rate: sr, max_block: 256 }, &ParamValues::default()).is_ok(), "{sr} Hz must be accepted");
    }
    for sr in [0.0, 999.0, 768_001.0, 1.0e9, f64::NAN, f64::INFINITY] {
        assert!(Engine::new(PrepareSpec { sample_rate: sr, max_block: 256 }, &ParamValues::default()).is_err(), "{sr} Hz must be refused");
    }
}

/// R3: a host state restore during an open editor gesture drops the gesture
/// without ever sending `end`.
#[test]
fn host_restore_during_a_gesture_still_ends_it_at_the_host() {
    let mut m = EditModel::default();
    let mut sink = RecordingSink::default();
    m.begin_gesture("Decay", &[P::Decay], &mut sink);
    m.gesture_set(P::Decay, 0.9, &mut sink);
    // Host loads a state (CLAP state.load / VST3 setState / setComponentState).
    m.host_restored(PluginState::default());
    // The user releases the mouse: the UI calls end_gesture.
    m.end_gesture(&mut sink);
    println!("R3 events: {:?}", sink.events);
    assert!(sink.is_well_formed(), "begin without end: {:?}", sink.events);
}

#[test]
fn host_restore_during_a_morph_still_ends_every_gesture() {
    let mut m = EditModel::default();
    let mut sink = RecordingSink::default();
    m.capture_all_corners();
    assert!(m.morph_begin(&mut sink));
    m.host_restored_params(&ParamValues::default());
    m.morph_end(&mut sink);
    let begins = sink.events.iter().filter(|e| matches!(e, eh_core::edit::SinkEvent::Begin(_))).count();
    let ends = sink.events.iter().filter(|e| matches!(e, eh_core::edit::SinkEvent::End(_))).count();
    println!("R3b: {begins} begins, {ends} ends");
    assert_eq!(begins, ends);
}

/// R4: fuzz low / odd sample rates with everything maxed.
#[test]
fn extreme_rates_stay_finite_bounded_and_unpoisoned() {
    for sr in [1_000.0f64, 1_234.5, 2_000.0, 4_000.0, 8_000.0, 22_050.0, 705_600.0, 768_000.0] {
        for mode in [0usize, 3, 5, 9] {
            let v = maxed(mode).with(P::LowCut, 1000.0).with(P::Root, 96.0);
            let mut e = Engine::new(PrepareSpec { sample_rate: sr, max_block: 512 }, &v).unwrap();
            let n = (sr * 1.5) as usize;
            let mut l = eh_core::engine::test_noise(5, n);
            let mut r = eh_core::engine::test_noise(6, n);
            let mut peak = 0.0f32;
            for (cl, cr) in l.chunks_mut(333).zip(r.chunks_mut(333)) {
                e.process(cl, cr);
                for x in cl.iter().chain(cr.iter()) {
                    assert!(x.is_finite());
                    peak = peak.max(x.abs());
                }
            }
            let m = e.take_meter();
            println!("R4: sr {sr} mode {mode}: peak {peak}, poison {}", m.poison_resets);
            assert!(peak <= 0.9801, "sr {sr} mode {mode}: wet peak {peak}");
            assert_eq!(m.poison_resets, 0, "sr {sr} mode {mode}");
        }
    }
}

/// R5: reset() gives the same render as a fresh engine.
#[test]
fn reset_equals_a_fresh_engine_in_every_mode() {
    for mode in 0..10usize {
        let v = maxed(mode).with(P::Freeze, 0.0);
        let input = chord(1.0);
        let fresh = render(&v, &input);
        let mut e = engine(&v);
        // Dirty every piece of state first.
        let mut l = eh_core::engine::test_noise(3, 48_000);
        let mut r = eh_core::engine::test_noise(4, 48_000);
        e.set_param(P::Freeze, 1.0);
        e.process(&mut l, &mut r);
        e.set_param(P::Freeze, 0.0);
        e.set_param(P::Size, 0.0);
        e.process(&mut l[..5000], &mut r[..5000]);
        e.set_param(P::Size, v.get(P::Size));
        e.process(&mut l[..77], &mut r[..77]);
        e.reset();
        let mut out = input.clone();
        e.process(&mut out.l, &mut out.r);
        let d = out.max_diff(&fresh);
        println!("R5 mode {mode}: max diff after reset vs fresh {d:e}");
        assert!(d == 0.0, "mode {mode}: reset() left state behind: {d}");
    }
}

/// R6: parse time of a legal-size document with many unique keys.
#[test]
fn a_document_with_very_many_keys_parses_quickly() {
    let mut body = String::from(r#"{"format":"event-horizon-state","plugin":"com.leo-aa88.event-horizon","version":1,"x":{"#);
    let mut i = 0u32;
    while body.len() < 256 * 1024 - 16 {
        if i > 0 {
            body.push(',');
        }
        body.push_str(&format!("\"{:x}\":0", i));
        i += 1;
    }
    body.push_str("}}");
    assert!(body.len() <= 256 * 1024);
    let t = std::time::Instant::now();
    let r = PluginState::from_bytes(body.as_bytes());
    let dt = t.elapsed();
    println!("R6: {} keys, {} bytes, parse ok={} in {:?}", i, body.len(), r.is_ok(), dt);
    assert!(dt.as_millis() < 1000, "a 256 KiB state takes {dt:?} to load on the host main thread");
}

/// R7: a preset whose name is longer than the reader's limit can be created
/// by the model and serialized, but never read back.
#[test]
fn a_preset_with_a_long_name_can_be_read_back() {
    let m = EditModel::default();
    let p = m.to_preset(&"n".repeat(129), "", "");
    let bytes = p.to_bytes();
    let back = Preset::from_bytes(&bytes);
    println!("R7: {:?}", back.as_ref().err());
    assert!(back.is_ok(), "a preset the plugin wrote itself is rejected on load: {:?}", back.err());
}

/// R8: `Engine::tail()` is documented as a conservative estimate and the
/// repository's own test requires "a real render is quiet (-80 dB) before
/// the estimate ends". Probe transforming patches.
#[test]
fn tail_estimate_is_conservative_for_transforming_patches() {
    let patches: Vec<(&str, ParamValues)> = vec![
        (
            "Wormhole grains+warp",
            wet()
                .with(P::Mode, 5.0)
                .with(P::Decay, 6.0)
                .with(P::GrainAmount, 100.0)
                .with(P::TimeWarp, 100.0)
                .with(P::GrainSize, 250.0)
                .with(P::Density, 100.0),
        ),
        (
            "Quantum Foam grains",
            wet().with(P::Mode, 3.0).with(P::Decay, 6.0).with(P::GrainAmount, 100.0).with(P::GrainSize, 250.0).with(P::Density, 100.0),
        ),
        ("Nebula grains+warp", wet().with(P::Decay, 6.0).with(P::GrainAmount, 100.0).with(P::TimeWarp, 100.0).with(P::GrainSize, 250.0)),
        ("Nebula shimmer -24", wet().with(P::Decay, 6.0).with(P::Shimmer, 100.0).with(P::Interval, -24.0)),
        ("Dark Matter resonance", wet().with(P::Mode, 4.0).with(P::Decay, 6.0).with(P::Resonance, 100.0).with(P::Root, 24.0)),
        ("Hyperspace warp", wet().with(P::Mode, 6.0).with(P::Decay, 6.0).with(P::TimeWarp, 100.0)),
        (
            "Short decay grains+warp",
            wet().with(P::Mode, 5.0).with(P::Decay, 0.3).with(P::GrainAmount, 100.0).with(P::TimeWarp, 100.0).with(P::GrainSize, 250.0),
        ),
        ("Short decay Nebula warp", wet().with(P::Decay, 0.3).with(P::TimeWarp, 100.0).with(P::GrainSize, 250.0)),
        ("Singularity blur 100 spectral 100", wet().with(P::Mode, 8.0).with(P::Decay, 1.0).with(P::Blur, 100.0).with(P::Spectral, 100.0)),
        (
            "Nebula blur 100 bands 100",
            wet()
                .with(P::Decay, 1.0)
                .with(P::Blur, 100.0)
                .with(P::Spectral, 100.0)
                .with(P::BandLow, 100.0)
                .with(P::BandLowMid, 100.0)
                .with(P::BandHighMid, 100.0)
                .with(P::BandHigh, 100.0),
        ),
        (
            "Ascension gravity+shimmer",
            wet().with(P::Mode, 2.0).with(P::Decay, 3.0).with(P::Gravity, -100.0).with(P::Shimmer, 100.0).with(P::Interval, -12.0),
        ),
        (
            "Short decay, low bands 0",
            wet()
                .with(P::Decay, 0.3)
                .with(P::BandLow, 0.0)
                .with(P::BandLowMid, 0.0)
                .with(P::BandHighMid, 0.0)
                .with(P::BandHigh, 0.0)
                .with(P::GrainAmount, 100.0)
                .with(P::GrainSize, 250.0)
                .with(P::TimeWarp, 100.0),
        ),
    ];
    let mut bad = Vec::new();
    for (name, v) in patches {
        let est = match engine(&v).tail() {
            Tail::Samples(n) => n as usize,
            Tail::Infinite => panic!(),
        };
        let burst = s(0.2);
        let n = burst + est + s(4.0);
        let out = render(&v, &signals::noise_burst(FSF, 0.2, n as f32 / FSF, 0.5, 2));
        // The tail is counted from the end of the input.
        let n = out.len();
        let after = out.slice((burst + est).min(n - 1)..n).peak();
        let db = analysis::db(after);
        println!("R8 {name}: reported tail {:.2} s; peak AFTER input end + tail: {:.1} dBFS", est as f32 / FSF, db);
        if db >= -80.0 {
            bad.push(format!("{name}: {db:.1} dBFS after the reported tail of {:.2} s", est as f32 / FSF));
        }
    }
    assert!(bad.is_empty(), "sound continues past the reported tail: {bad:#?}");
}

/// R9: a non-finite pad position is stored in the state and makes the
/// plugin write a document it then refuses to read.
#[test]
fn a_nonfinite_morph_position_never_reaches_the_saved_state() {
    let mut m = EditModel::default();
    let mut sink = RecordingSink::default();
    m.capture_all_corners();
    assert!(m.morph_begin(&mut sink));
    m.morph_drag(f64::NAN, 0.5, &mut sink);
    m.morph_end(&mut sink);
    let bytes = m.state().to_bytes();
    let back = PluginState::from_bytes(&bytes);
    println!("R9: xy = {:?}; reload: {:?}", m.state().xy, back.as_ref().err());
    assert!(back.is_ok(), "the plugin's own saved state is rejected: {:?}", back.err());
}
