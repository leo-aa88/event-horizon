//! Regression tests for the editor defects found by the adversarial review
//! of 2026-12-11 (docs/verification/review-2026-12-11.md). Each test failed
//! before its fix. The labels E1 … E3 are the review's own.
//! Same harness as `eh11_editor.rs`: the production `EditorUi::draw` driven
//! by real pointer input against the production edit model.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use eh_core::edit::{EditModel, SinkEvent};
use eh_core::params::{ParamId as P, ParamValues};
use eh_core::state::{PluginState, Preset};
use eh_editor::{library, EditorUi, LoopbackPort};
use std::sync::{Arc, Mutex};

struct Fixture {
    ui: EditorUi,
    port: Arc<LoopbackPort>,
    model: Arc<Mutex<EditModel>>,
}

fn fixture() -> Fixture {
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    Fixture {
        ui,
        port: Arc::new(LoopbackPort::new(&ParamValues::default(), true)),
        model: Arc::new(Mutex::new(EditModel::new(PluginState::default()))),
    }
}

fn harness(fx: Fixture) -> Harness<'static, Fixture> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 1400.0))
        .build_ui_state(|ui, fx: &mut Fixture| fx.ui.draw(ui, fx.port.as_ref(), &fx.model), fx);
    h.run();
    h
}

fn well_formed(events: &[SinkEvent]) -> bool {
    eh_core::edit::RecordingSink { events: events.to_vec() }.is_well_formed()
}

/// Press on the Decay slider and move, without releasing.
fn start_drag(h: &mut Harness<'_, Fixture>) -> (egui::Pos2, egui::Pos2) {
    let rect = h.get_by_role_and_label(Role::Slider, "Decay").rect();
    let from = rect.center();
    let to = from + egui::vec2(40.0, 0.0);
    h.hover_at(from);
    h.run();
    h.drag_at(from);
    h.run();
    for k in 1..=3 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run();
    }
    (from, to)
}

fn release(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run();
    h.remove_cursor();
    h.run();
}

/// E1: the host restores a state while the user is dragging a slider (what
/// CLAP `state.load` and VST3 `setState`/`setComponentState` do to the
/// shared model and parameter store). The host never gets the gesture end.
#[test]
fn host_restore_during_a_drag_ends_the_gesture_at_the_host() {
    let mut h = harness(fixture());
    let (from, to) = start_drag(&mut h);
    // The host's main thread: exactly the body of the CLAP `load`.
    let restored = PluginState { params: ParamValues::default().with(P::Mix, 80.0), ..Default::default() };
    h.state().model.lock().unwrap().host_restored(restored.clone());
    h.state().port.params.set_all_from_host(&restored.params);
    // The user keeps dragging and then lets go.
    for k in 4..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run();
    }
    release(&mut h, to);
    for _ in 0..5 {
        h.run();
    }
    let events = h.state().port.take_events();
    println!("E1 host-visible gesture stream: {events:?}");
    assert!(well_formed(&events), "the host saw a gesture begin without an end: {events:?}");
}

/// E2: the editor is closed while a slider is being dragged.
#[test]
fn closing_the_editor_during_a_drag_ends_the_gesture_at_the_host() {
    let fx = fixture();
    let (port, model) = (fx.port.clone(), fx.model.clone());
    let mut h = harness(fx);
    let _ = start_drag(&mut h);
    // The host closes the editor (CLAP gui.destroy / VST3 removed): the
    // window and its `EditorUi` are dropped; the model belongs to the plugin
    // instance and lives on.
    drop(h);
    // What the window does when it is torn down (`App::drop`).
    eh_editor::editor_closing(port.as_ref(), &model);
    let events = port.take_events();
    println!("E2 host-visible gesture stream: {events:?}; model still has an open gesture: {}", model.lock().unwrap().gesture_open());
    assert!(well_formed(&events), "the host saw a gesture begin without an end: {events:?}");
}

/// E3: "Save" accepts a name the loader will reject, so the file that was
/// just written (and listed) can never be loaded.
#[test]
fn a_saved_preset_with_a_long_name_loads_again() {
    let dir = std::env::temp_dir().join(format!("eh-review-long-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let model = EditModel::default();
    // `EditorUi::save` does exactly this with the text of the name field.
    let name = "A very long descriptive preset name ".repeat(4); // 144 characters
    let preset: Preset = model.to_preset(name.trim(), "", "");
    let path = library::save(&dir, &preset, false).expect("save succeeds");
    let listed = library::list(&dir);
    let loaded = library::load(&path);
    println!("E3: saved {} ({} listed); load -> {:?}", path.display(), listed.len(), loaded.as_ref().err().map(|e| e.to_string()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(loaded.is_ok(), "the preset file the editor just saved is rejected: {}", loaded.err().unwrap());
}
