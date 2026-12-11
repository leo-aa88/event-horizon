//! EH-11: the shared editor, driven through real pointer and keyboard input
//! against the production edit model and a recording control port.
//!
//! The function under test is the one the embedded window runs every frame
//! (`EditorUi::draw`). Meter values shown in these tests come from a real
//! engine render, never from invented numbers.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use eh_core::edit::{EditModel, SinkEvent};
use eh_core::engine::{Engine, FreezeStatus, PrepareSpec};
use eh_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use eh_core::presets::FACTORY;
use eh_core::state::PluginState;
use eh_editor::{EditorUi, HostPort, LoopbackPort};
use std::sync::{Arc, Mutex};

struct Fixture {
    ui: EditorUi,
    port: Arc<LoopbackPort>,
    model: Arc<Mutex<EditModel>>,
}

impl Fixture {
    fn new(with_meter: bool) -> Fixture {
        let mut ui = EditorUi::new();
        ui.preset_dir = None;
        Fixture {
            ui,
            port: Arc::new(LoopbackPort::new(&ParamValues::default(), with_meter)),
            model: Arc::new(Mutex::new(EditModel::new(PluginState::default()))),
        }
    }
}

fn harness_sized(fx: Fixture, w: f32, h: f32) -> Harness<'static, Fixture> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .build_ui_state(|ui, fx: &mut Fixture| fx.ui.draw(ui, fx.port.as_ref(), &fx.model), fx);
    h.run();
    h
}

fn harness(fx: Fixture) -> Harness<'static, Fixture> {
    harness_sized(fx, 1100.0, 1400.0)
}

fn value(h: &Harness<'_, Fixture>, id: P) -> f64 {
    h.state().model.lock().unwrap().value(id)
}

fn well_formed(events: &[SinkEvent]) -> bool {
    eh_core::edit::RecordingSink { events: events.to_vec() }.is_well_formed()
}

fn sets(events: &[SinkEvent]) -> Vec<P> {
    eh_core::edit::RecordingSink { events: events.to_vec() }.touched()
}

/// Presses, moves and releases the primary button, running frames between.
fn drag(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.run();
    h.drag_at(from);
    h.run();
    for k in 1..=6 {
        let t = k as f32 / 6.0;
        h.hover_at(from + (to - from) * t);
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run();
    h.remove_cursor();
    h.run();
}

/// Picks a factory preset through the real combo box.
fn choose_preset(h: &mut Harness<'_, Fixture>, name: &str) {
    for _ in 0..3 {
        if h.query_by_label(name).is_some() {
            break;
        }
        h.get_by_role_and_label(Role::ComboBox, "Preset").click();
        h.run();
    }
    h.get_by_label(name).click();
    h.run();
}

fn open_advanced(h: &mut Harness<'_, Fixture>) {
    h.get_by_label("Advanced").click();
    h.run();
}

#[test]
fn simple_view_shows_the_macros_and_advanced_is_behind_a_disclosure() {
    let mut h = harness(Fixture::new(true));
    for id in eh_editor::ui::SIMPLE {
        h.get_by_role_and_label(Role::Slider, id.desc().label);
    }
    h.get_by_label("Freeze");
    h.get_by_label("MUTATE");
    h.get_by_label("Morph pad");
    h.get_by_label("Undo");
    // Advanced controls are not on screen until the section is opened.
    assert!(h.query_by_role_and_label(Role::Slider, "Grain size").is_none());
    assert!(h.query_by_role_and_label(Role::Slider, "High cut").is_none());
    open_advanced(&mut h);
    for d in DESCRIPTORS.iter().filter(|d| !d.is_bypass && d.id != P::Mode && d.id != P::Freeze) {
        h.get_by_role_and_label(Role::Slider, d.label);
    }
    assert!(h.state().model.lock().unwrap().state().advanced, "the disclosure state is part of the saved state");
    // Bypass belongs to the host and is not drawn as a control.
    assert!(h.query_by_role_and_label(Role::Slider, "Bypass").is_none());
}

#[test]
fn choosing_a_preset_is_one_undoable_action_reported_to_the_host() {
    let mut h = harness(Fixture::new(true));
    let before = *h.state().model.lock().unwrap().params();
    choose_preset(&mut h, "Dying Star");
    let preset = FACTORY.iter().find(|p| p.name == "Dying Star").unwrap().values();
    let events = h.state().port.take_events();
    assert!(well_formed(&events));
    let mut expect = Vec::new();
    for id in P::ALL {
        if id != P::Bypass && preset.get(id) != before.get(id) {
            expect.push(id);
        }
        if id != P::Bypass {
            assert_eq!(value(&h, id), preset.get(id), "{:?}", id);
            // The port (what the host sees) has the same value.
            assert_eq!(h.state().port.param(id), preset.get(id));
        }
    }
    assert_eq!(sets(&events), expect, "every changed parameter is reported, nothing else");
    assert_eq!(h.state().model.lock().unwrap().undo_len(), 1);

    h.get_by_label("Undo").click();
    h.run();
    assert_eq!(*h.state().model.lock().unwrap().params(), before);
    let undo_events = h.state().port.take_events();
    assert!(well_formed(&undo_events));
    assert_eq!(sets(&undo_events).len(), expect.len());
    h.get_by_label("Redo").click();
    h.run();
    assert_eq!(value(&h, P::Decay), preset.get(P::Decay));
}

#[test]
fn space_selector_changes_the_mode_through_a_gesture() {
    let mut h = harness(Fixture::new(true));
    h.get_by_role_and_label(Role::ComboBox, "Space").click();
    h.run();
    h.get_by_label("Wormhole").click();
    h.run();
    assert_eq!(h.state().model.lock().unwrap().params().plain(P::Mode), 5.0);
    let events = h.state().port.take_events();
    assert_eq!(events, vec![SinkEvent::Begin(P::Mode), SinkEvent::Set(P::Mode, 5.0 / 9.0), SinkEvent::End(P::Mode)]);
}

#[test]
fn dragging_a_slider_is_one_gesture_and_one_undo_step() {
    let mut h = harness(Fixture::new(true));
    let before = value(&h, P::Decay);
    let rect = h.get_by_role_and_label(Role::Slider, "Decay").rect();
    let from = egui::pos2(rect.left() + rect.width() * 0.3, rect.center().y);
    let to = egui::pos2(rect.left() + rect.width() * 0.9, rect.center().y);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events), "{events:?}");
    assert_eq!(events.first(), Some(&SinkEvent::Begin(P::Decay)));
    assert_eq!(events.last(), Some(&SinkEvent::End(P::Decay)));
    assert_eq!(events.iter().filter(|e| matches!(e, SinkEvent::Begin(_))).count(), 1, "one gesture for the whole drag");
    assert!(events.iter().filter(|e| matches!(e, SinkEvent::Set(..))).count() >= 3);
    assert_eq!(sets(&events), vec![P::Decay]);
    let after = value(&h, P::Decay);
    assert!(after > before + 0.1, "{before} -> {after}");
    assert_eq!(h.state().port.param(P::Decay), after);
    assert_eq!(h.state().model.lock().unwrap().undo_len(), 1);
    h.get_by_label("Undo").click();
    h.run();
    assert_eq!(value(&h, P::Decay), before);
}

#[test]
fn freeze_button_toggles_the_parameter_and_shows_the_true_engine_state() {
    let mut h = harness(Fixture::new(true));
    // No audio has run yet: the editor says so instead of guessing.
    h.get_by_label("Freeze: off (audio not running)");
    h.get_by_label("Meters: audio not running");

    h.get_by_role_and_label(Role::Button, "Freeze").click();
    h.run();
    assert_eq!(h.state().port.take_events(), vec![SinkEvent::Begin(P::Freeze), SinkEvent::Set(P::Freeze, 1.0), SinkEvent::End(P::Freeze)]);
    assert_eq!(value(&h, P::Freeze), 1.0);

    // Drive a real engine the way an adapter would and publish its meter.
    let values = h.state().port.params.snapshot().with(P::Freeze, 0.0);
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 512 }, &values).unwrap();
    let mut l = vec![0.25f32; 24_000];
    let mut r = vec![-0.25f32; 24_000];
    engine.process(&mut l, &mut r);
    engine.set_param(P::Freeze, 1.0);
    h.state().port.meter.as_ref().unwrap().publish(&engine.take_meter());
    h.run();
    h.get_by_label("Freeze: Capturing");
    let mut l = vec![0.25f32; 4096];
    let mut r = vec![-0.25f32; 4096];
    engine.process(&mut l, &mut r);
    assert_eq!(engine.freeze_status(), FreezeStatus::Frozen);
    h.state().port.meter.as_ref().unwrap().publish(&engine.take_meter());
    h.run();
    h.get_by_label("Freeze: Holding");

    // A reloaded session with Freeze on: armed, and the editor explains it.
    let mut armed = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 512 }, &values.with(P::Freeze, 1.0)).unwrap();
    let mut z = vec![0.0f32; 512];
    armed.process(&mut z.clone(), &mut z);
    h.state().port.meter.as_ref().unwrap().publish(&armed.take_meter());
    h.run();
    h.get_by_label("Freeze: Armed: waiting for sound");

    h.get_by_role_and_label(Role::Button, "Freeze").click();
    h.run();
    assert_eq!(value(&h, P::Freeze), 0.0);
}

#[test]
fn meters_show_real_engine_peaks_and_protection_and_go_stale_honestly() {
    let mut h = harness(Fixture::new(true));
    let values = ParamValues::default().with(P::Mix, 100.0).with(P::Output, 0.0).with(P::Decay, 120.0).with(P::Size, 0.5);
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 512 }, &values).unwrap();
    let noise = eh_core::engine::test_noise(4, 96_000);
    let (mut l, mut r) = (noise.clone(), noise);
    engine.process(&mut l, &mut r);
    let m = engine.take_meter();
    assert!(m.peak_l > 0.5 && m.wet_gain_min < 0.9, "fixture should be loud enough to engage protection: {m:?}");
    h.state().port.meter.as_ref().unwrap().publish(&m);
    h.run_steps(2);
    assert!(h.query_all_by_label_contains(" dB").count() >= 3, "left, right and protection read-outs expected");
    assert!(h.query_by_label_contains("Protection: -").is_some(), "protection gain reduction not shown");
    assert!(h.query_by_label_contains("Protection: 0.0").is_none());

    // No new publishes: after a while the meters say the audio is not running.
    h.run_steps(80);
    h.get_by_label("Meters: audio not running");

    // A host/format with no telemetry path at all: stated, not faked.
    let mut none = harness(Fixture::new(false));
    none.get_by_label("Meters unavailable in this host");
    none.get_by_label("Freeze: state not reported by this host");
    none.run();
}

#[test]
fn mutate_respects_zero_amount_and_individual_locks() {
    let mut h = harness(Fixture::new(true));
    h.state().model.lock().unwrap().set_mutation_intensity(0.0);
    h.run();
    h.get_by_label("MUTATE").click();
    h.run();
    assert!(h.state().port.take_events().is_empty(), "Mutate at 0 must do nothing");
    assert!(!h.state().model.lock().unwrap().can_undo());
    h.get_by_label_contains("Mutate changed nothing");

    h.state().model.lock().unwrap().set_mutation_intensity(0.7);
    // Lock Decay through its real checkbox; Size stays unlocked.
    h.get_by_role_and_label(Role::CheckBox, "Lock Decay").click();
    h.run();
    assert!(h.state().model.lock().unwrap().is_locked(P::Decay));
    let before = *h.state().model.lock().unwrap().params();
    h.get_by_label("MUTATE").click();
    h.run();
    let events = h.state().port.take_events();
    assert!(well_formed(&events));
    let touched = sets(&events);
    assert!(touched.len() > 5, "{touched:?}");
    assert!(touched.contains(&P::Size));
    for id in &touched {
        assert!(!h.state().model.lock().unwrap().is_locked(*id), "locked {:?} was mutated", id);
    }
    for id in [P::Decay, P::Mix, P::Output, P::Freeze, P::Bypass, P::Seed, P::Root, P::Interval] {
        assert_eq!(value(&h, id), before.get(id), "{:?} is protected", id);
    }
    assert_eq!(h.state().model.lock().unwrap().undo_len(), 1, "one undo step per Mutate");
    assert_eq!(h.state().model.lock().unwrap().state().mutation_counter, 1);
    assert!(h.state().port.dirty.load(std::sync::atomic::Ordering::Relaxed) > 0, "host was not told the state changed");

    // Unlock Mix through its checkbox: now Mutate may move it.
    h.get_by_role_and_label(Role::CheckBox, "Lock Mix").click();
    h.run();
    let mix_before = value(&h, P::Mix);
    for _ in 0..6 {
        h.get_by_label("MUTATE").click();
        h.run();
    }
    assert_ne!(value(&h, P::Mix), mix_before, "unlocked Mix never moved");
}

#[test]
fn morph_pad_is_disabled_until_all_corners_exist_then_interpolates() {
    let mut h = harness(Fixture::new(true));
    let pad = h.get_by_label("Morph pad").rect();
    drag(&mut h, pad.left_top() + egui::vec2(10.0, 10.0), pad.right_bottom() - egui::vec2(10.0, 10.0));
    assert!(h.state().port.take_events().is_empty(), "an unassigned pad must not edit anything");

    // Capture four different sounds with the real buttons.
    for (corner, preset) in [("A", "Interstellar Void"), ("B", "The Ninth Heaven"), ("C", "Extraterrestrial Ocean"), ("D", "Heat Death")] {
        choose_preset(&mut h, preset);
        h.get_by_label(format!("Capture corner {corner}").as_str()).click();
        h.run();
    }
    assert!(h.state().model.lock().unwrap().morph_ready());
    let _ = h.state().port.take_events();
    let undo_before = h.state().model.lock().unwrap().undo_len();

    // Drag from corner A to the exact centre.
    let pad = h.get_by_label("Morph pad").rect();
    drag(&mut h, pad.left_top() + egui::vec2(1.0, 1.0), pad.center());
    let events = h.state().port.take_events();
    assert!(well_formed(&events), "morph gestures must be closed on release");
    let targets = h.state().model.lock().unwrap().morph_targets();
    assert_eq!(events.iter().filter(|e| matches!(e, SinkEvent::Begin(_))).count(), targets.len());
    for id in sets(&events) {
        assert!(targets.contains(&id));
    }
    assert_eq!(h.state().model.lock().unwrap().undo_len(), undo_before + 1, "one undo step per drag");
    let (x, y) = h.state().model.lock().unwrap().state().xy;
    assert!((x - 0.5).abs() < 0.06 && (y - 0.5).abs() < 0.06, "pad position {x}, {y}");
    let mid = h.state().model.lock().unwrap().morph_values(x, y).unwrap();
    assert_eq!(*h.state().model.lock().unwrap().params(), mid);
    // Near the centre a continuous control is near the mean of the corners.
    let corner = |name: &str| FACTORY.iter().find(|p| p.name == name).unwrap().values().get(P::Decay);
    let (a, b, c, d) = (corner("Interstellar Void"), corner("The Ninth Heaven"), corner("Extraterrestrial Ocean"), corner("Heat Death"));
    let w = EditModel::morph_weights(x, y);
    let expect = w[0] * a + w[1] * b + w[2] * c + w[3] * d;
    assert!((value(&h, P::Decay) - expect).abs() < 1e-9);
    assert!((value(&h, P::Decay) - (a + b + c + d) / 4.0).abs() < 0.05);

    // A click in corner D lands on D's unlocked values.
    h.get_by_label("Morph pad").rect();
    let pad = h.get_by_label("Morph pad").rect();
    let d = pad.right_bottom() - egui::vec2(0.5, 0.5);
    drag(&mut h, d, d + egui::vec2(3.0, 3.0));
    let heat = FACTORY.iter().find(|p| p.name == "Heat Death").unwrap().values();
    assert!((value(&h, P::Decay) - heat.get(P::Decay)).abs() < 1e-9);
    assert_eq!(value(&h, P::Mode), heat.get(P::Mode));
    // Locked by default: Mix did not morph.
    assert_eq!(value(&h, P::Mix), heat.get(P::Mix), "Mix stays where the last preset left it");
}

#[test]
fn host_automation_updates_the_readout_without_feedback_and_strips_undo() {
    let mut h = harness(Fixture::new(true));
    let rect = h.get_by_role_and_label(Role::Slider, "Decay").rect();
    drag(&mut h, egui::pos2(rect.left() + 20.0, rect.center().y), egui::pos2(rect.right() - 20.0, rect.center().y));
    assert!(h.state().model.lock().unwrap().can_undo());
    let _ = h.state().port.take_events();

    // The host automates Decay.
    let target = P::Decay.desc().to_normalized(3.0);
    h.state().port.host_sets(P::Decay, target);
    h.run();
    assert_eq!(value(&h, P::Decay), target);
    h.get_by_label("3.00 s");
    assert!(h.state().port.take_events().is_empty(), "the editor echoed host automation back as a gesture");
    assert!(!h.state().model.lock().unwrap().can_undo(), "stale undo entry survived host automation");

    // Automation every frame: read-out follows, still nothing echoed.
    for k in 0..20 {
        h.state().port.host_sets(P::Mix, k as f64 / 20.0);
        h.run();
        assert_eq!(value(&h, P::Mix), k as f64 / 20.0);
    }
    assert!(h.state().port.take_events().is_empty());
}

#[test]
fn layout_survives_minimum_and_large_sizes_and_scaling() {
    for (w, hgt, ppp) in [(420.0, 320.0, 1.0), (640.0, 480.0, 1.0), (640.0, 480.0, 2.0), (1600.0, 1200.0, 1.0), (840.0, 640.0, 1.5)] {
        let mut h = Harness::builder()
            .with_size(egui::vec2(w, hgt))
            .with_pixels_per_point(ppp)
            .build_ui_state(|ui, fx: &mut Fixture| fx.ui.draw(ui, fx.port.as_ref(), &fx.model), Fixture::new(true));
        h.run();
        // The controls exist (inside a scroll area at small sizes) and work.
        h.get_by_role_and_label(Role::Button, "Freeze").click();
        h.run();
        assert_eq!(value(&h, P::Freeze), 1.0, "{w}x{hgt}@{ppp}");
        h.get_by_role_and_label(Role::Slider, "Size");
        // Host-driven resize while open.
        h.set_size(egui::vec2(hgt, w));
        h.run();
        h.get_by_label("MUTATE");
    }
}

#[test]
fn two_editors_never_edit_each_others_instance() {
    let mut a = harness(Fixture::new(true));
    let mut b = harness(Fixture::new(true));
    a.get_by_role_and_label(Role::Button, "Freeze").click();
    a.run();
    a.get_by_label("MUTATE").click();
    a.run();
    b.run();
    assert!(!a.state().port.take_events().is_empty());
    assert!(b.state().port.take_events().is_empty(), "instance B received edits made in A");
    assert_eq!(*b.state().model.lock().unwrap().params(), ParamValues::default());
    assert_eq!(b.state().port.params.snapshot(), ParamValues::default());
}

#[test]
fn preset_files_save_load_and_reject_through_the_ui() {
    let dir = std::env::temp_dir().join(format!("eh-editor-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = harness(fx);

    choose_preset(&mut h, "Beyond the Veil");
    let saved = *h.state().model.lock().unwrap().params();

    h.get_by_label("Preset files").click();
    h.run();
    h.get_by_label("No saved presets yet");
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Veil Copy");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let file = dir.join("Veil Copy.eventhorizonpreset");
    assert!(file.is_file(), "{}", h.state().ui.status);

    // Saving the same name again needs an explicit Overwrite.
    h.get_by_label("Save").click();
    h.run();
    h.get_by_label_contains("already exists");
    h.get_by_label("Overwrite");

    // Change the patch, then load the file back with the real button.
    choose_preset(&mut h, "Interstellar Void");
    assert_ne!(*h.state().model.lock().unwrap().params(), saved);
    let _ = h.state().port.take_events();
    h.get_by_label("Load Veil Copy").click();
    h.run();
    assert_eq!(*h.state().model.lock().unwrap().params(), saved);
    assert!(well_formed(&h.state().port.take_events()));

    // A wrong-type file leaves the patch untouched and says why.
    let bad = dir.join("Broken.eventhorizonpreset");
    std::fs::write(&bad, PluginState::default().to_bytes()).unwrap();
    h.state_mut().ui.status.clear();
    h.get_by_role_and_label(Role::TextInput, "Import file").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Import file").type_text(bad.to_str().unwrap());
    h.run();
    h.get_by_label("Import").click();
    h.run();
    assert_eq!(*h.state().model.lock().unwrap().params(), saved, "a rejected import changed the patch");
    assert!(h.state().ui.status.contains("not loaded"), "{}", h.state().ui.status);
    assert!(h.state().port.take_events().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_preset_and_every_space_can_be_chosen_from_the_real_menus() {
    let mut h = harness(Fixture::new(true));
    for p in FACTORY.iter() {
        choose_preset(&mut h, p.name);
        let want = p.values();
        for id in P::ALL {
            if id != P::Bypass {
                assert_eq!(value(&h, id), want.get(id), "{}: {:?}", p.name, id);
            }
        }
    }
    for (i, name) in eh_core::MODE_NAMES.iter().enumerate() {
        h.get_by_role_and_label(Role::ComboBox, "Space").click();
        h.run();
        // The current mode's name is also shown on the closed box: take the menu entry.
        let entries: Vec<_> = h.query_all_by_label(name).collect();
        entries.last().expect("mode entry").click();
        h.run();
        assert_eq!(h.state().model.lock().unwrap().params().plain(P::Mode), i as f64, "{name}");
        if h.query_by_label("Dark Matter").is_some() && i != 4 {
            // Close the menu if it is still open.
            h.key_press(egui::Key::Escape);
            h.run();
        }
    }
}
