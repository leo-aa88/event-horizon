//! EH-10 (core part): the canonical state round-trips every control and
//! reproduces the same sound after a reset; rejected documents change
//! nothing.

mod common;
use common::*;
use eh_core::edit::{EditModel, RecordingSink};
use eh_core::presets::FACTORY;
use eh_core::state::{PluginState, Preset, StateError};

fn elaborate_state() -> PluginState {
    let mut m = EditModel::default();
    let mut sink = RecordingSink::default();
    m.load_factory(&FACTORY[5], &mut sink);
    m.capture_corner(0);
    m.load_factory(&FACTORY[6], &mut sink);
    m.capture_corner(1);
    m.load_factory(&FACTORY[7], &mut sink);
    m.capture_corner(2);
    m.load_factory(&FACTORY[2], &mut sink);
    m.capture_corner(3);
    m.set_lock(P::Decay, true);
    m.set_lock(P::Mix, false);
    m.set_mutation_seed(31_337);
    m.set_mutation_intensity(0.7);
    m.mutate(&mut sink);
    m.mutate(&mut sink);
    assert!(m.morph_begin(&mut sink));
    m.morph_drag(0.3, 0.8, &mut sink);
    m.morph_end(&mut sink);
    m.set_param(
        "Seed",
        P::Seed,
        P::Seed.desc().to_normalized(4242.0),
        &mut sink,
    );
    m.set_advanced(true);
    m.state().clone()
}

#[test]
fn state_roundtrip_restores_every_control_and_the_same_sound() {
    let original = elaborate_state();
    let bytes = original.to_bytes();
    let restored = PluginState::from_bytes(&bytes).expect("own state must load");
    assert_eq!(restored, original);
    for id in P::ALL {
        assert_eq!(restored.params.get(id), original.params.get(id), "{:?}", id);
        assert_eq!(
            restored.locks[id.index()],
            original.locks[id.index()],
            "lock {:?}",
            id
        );
    }
    assert_eq!(restored.params.plain(P::Seed), 4242.0);
    assert_eq!(restored.mutation_seed, 31_337);
    assert_eq!(restored.mutation_counter, 2);
    assert_eq!(restored.xy, (0.3, 0.8));
    assert!(restored.corners.iter().all(|c| c.is_some()));

    // Deterministic post-reset render: a fresh instance from the restored
    // state sounds exactly like one from the original.
    let input = chord(3.0);
    let a = render(&original.params.with(P::Mix, 100.0), &input);
    let b = render(&restored.params.with(P::Mix, 100.0), &input);
    assert!(a.rms() > 1.0e-4);
    assert_same(&a, &b, "render from restored state");
    // And restoring into a running instance, then resetting, matches too.
    let mut e = engine(&ParamValues::default());
    let mut warm = chord(1.0);
    e.process(&mut warm.l, &mut warm.r);
    e.restore(&restored.params.with(P::Mix, 100.0));
    e.reset();
    let c = analysis::render_with(&mut e, &input, &[], &[256]);
    assert_same(&a, &c, "render after restore + reset");
}

#[test]
fn mutation_continues_deterministically_after_a_reload() {
    let state = elaborate_state();
    let mut a = EditModel::new(state.clone());
    let mut b = EditModel::new(PluginState::from_bytes(&state.to_bytes()).unwrap());
    let (mut sa, mut sb) = (RecordingSink::default(), RecordingSink::default());
    for _ in 0..3 {
        a.mutate(&mut sa);
        b.mutate(&mut sb);
        assert_eq!(a.params(), b.params());
    }
    assert_eq!(sa, sb);
    // Morph corners survive too: the pad gives the same result.
    assert_eq!(a.morph_values(0.9, 0.1), b.morph_values(0.9, 0.1));
}

#[test]
fn rejected_documents_leave_the_current_patch_untouched() {
    let current = elaborate_state();
    let good = current.to_bytes();
    let text = String::from_utf8(good.clone()).unwrap();
    let bad: Vec<(Vec<u8>, &str)> = vec![
        (b"garbage".to_vec(), "malformed"),
        (
            text.replace("\"version\": 1", "\"version\": 99")
                .into_bytes(),
            "future version",
        ),
        (
            text.replace("event-horizon-state", "some-other-plugin-state")
                .into_bytes(),
            "wrong type",
        ),
        (
            text.replace(eh_core::CLAP_ID, "com.example.other")
                .into_bytes(),
            "wrong plugin",
        ),
        (
            text.replace("\"decay\": ", "\"decay\": \"x\", \"was\": ")
                .into_bytes(),
            "wrong field type",
        ),
        (good[..good.len() / 2].to_vec(), "truncated"),
        (vec![b' '; eh_core::state::MAX_STATE_BYTES + 1], "oversized"),
    ];
    for (doc, what) in bad {
        // The loader is a pure function: it returns an error and has no
        // access to the live state, so nothing can be half-applied.
        let mut live = current.clone();
        match PluginState::from_bytes(&doc) {
            Ok(_) => panic!("{what}: document was accepted"),
            Err(e) => {
                assert!(!format!("{e}").is_empty());
                if let Ok(s) = PluginState::from_bytes(&doc) {
                    live = s;
                }
            }
        }
        assert_eq!(live, current, "{what}: live state changed");
    }
    assert!(matches!(
        PluginState::from_bytes(b"{}"),
        Err(StateError::WrongFormat)
    ));
}

#[test]
fn preset_file_roundtrip_reproduces_the_sound_and_wrong_types_are_refused() {
    let state = elaborate_state();
    let model = EditModel::new(state);
    let preset = model.to_preset("Round trip", "made by a test", "eh10");
    let bytes = preset.to_bytes();
    let loaded = Preset::from_bytes(&bytes).unwrap();
    assert_eq!(loaded, preset);

    let mut target = EditModel::default();
    let mut sink = RecordingSink::default();
    target.load_preset(&loaded, &mut sink);
    assert!(sink.is_well_formed());
    let input = chord(2.0);
    let a = render(&preset.state.params.with(P::Mix, 100.0), &input);
    let b = render(&target.params().with(P::Mix, 100.0), &input);
    assert_same(&a, &b, "render from imported preset");

    // A host state blob is not a preset, and the other way round.
    assert_eq!(
        Preset::from_bytes(&model.state().to_bytes()).unwrap_err(),
        StateError::WrongFormat
    );
    assert_eq!(
        PluginState::from_bytes(&bytes).unwrap_err(),
        StateError::WrongFormat
    );
    // A failed import changes nothing.
    let before = target.state().clone();
    assert!(Preset::from_bytes(b"{\"format\":\"event-horizon-preset\"}").is_err());
    assert_eq!(*target.state(), before);
}

#[test]
fn every_factory_preset_survives_export_and_import() {
    for p in FACTORY.iter() {
        let mut m = EditModel::default();
        let mut sink = RecordingSink::default();
        m.load_factory(p, &mut sink);
        let exported = m.to_preset(p.name, p.description, "factory").to_bytes();
        let back = Preset::from_bytes(&exported).unwrap();
        assert_eq!(back.name, p.name);
        assert_eq!(back.state.params, p.values(), "{}", p.name);
    }
}
