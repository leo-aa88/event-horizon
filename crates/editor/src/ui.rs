//! The editor's widgets and behaviour, independent of any window system.
//!
//! [`EditorUi::draw`] is a plain egui function: the embedded window calls it
//! every frame, and the tests drive the very same function with real pointer
//! and keyboard input.

use crate::library::{self, LibraryError};
use crate::port::{HostPort, PortSink};
use crate::theme;
use egui::{Color32, Rect, Sense, Stroke, Vec2};
use eh_core::edit::{EditModel, UndoOutcome};
use eh_core::engine::{FreezeStatus, Meter};
use eh_core::params::{Group, ParamId, DESCRIPTORS, MODE_NAMES};
use eh_core::presets::FACTORY;
use std::path::PathBuf;
use std::sync::Mutex;

/// Frames without a new meter publish after which the meters are shown as
/// "audio not running" instead of a stale value.
const STALE_FRAMES: u32 = 45;

/// Macro controls of the simple view, in display order.
pub const SIMPLE: [ParamId; 10] = [
    ParamId::Size,
    ParamId::Decay,
    ParamId::Mix,
    ParamId::Width,
    ParamId::Gravity,
    ParamId::Shimmer,
    ParamId::Chaos,
    ParamId::Entropy,
    ParamId::TimeWarp,
    ParamId::Evolution,
];

const ADVANCED: [(Group, &str); 6] = [
    (Group::Space, "Space"),
    (Group::Motion, "Pitch and motion"),
    (Group::Grain, "Granular"),
    (Group::Resonance, "Resonance"),
    (Group::Spectral, "Spectral"),
    (Group::Tone, "Filters, bands, output"),
];

/// Editor view state. Holds nothing the plugin needs to persist.
#[derive(Debug)]
pub struct EditorUi {
    /// Parameter whose slider is being dragged.
    dragging: Option<ParamId>,
    morphing: bool,
    /// Last user-visible message (import errors, undo conflicts).
    pub status: String,
    /// Name of the last loaded preset.
    preset_name: String,
    library_open: bool,
    save_name: String,
    import_path: String,
    confirm_overwrite: bool,
    /// Folder for user presets (`None`: unavailable).
    pub preset_dir: Option<PathBuf>,
    listing: Vec<(String, PathBuf)>,
    meter: Meter,
    meter_seq: u32,
    meter_stale: u32,
    meter_seen: bool,
    hold_l: f32,
    hold_r: f32,
    hold_gr: f32,
    synced_once: bool,
}

impl Default for EditorUi {
    fn default() -> Self {
        Self::new()
    }
}

/// Decibels for a linear gain, floored at -90.
fn db(x: f32) -> f32 {
    (20.0 * x.max(1.0e-9).log10()).max(-90.0)
}

impl EditorUi {
    pub fn new() -> Self {
        EditorUi {
            dragging: None,
            morphing: false,
            status: String::new(),
            preset_name: String::new(),
            library_open: false,
            save_name: String::new(),
            import_path: String::new(),
            confirm_overwrite: false,
            preset_dir: library::user_preset_dir(),
            listing: Vec::new(),
            meter: Meter::default(),
            meter_seq: 0,
            meter_stale: 0,
            meter_seen: false,
            hold_l: 0.0,
            hold_r: 0.0,
            hold_gr: 1.0,
            synced_once: false,
        }
    }

    /// Brings the model's read-outs in line with the plugin's real values.
    /// A value that differs from what the editor last set came from the
    /// host: the read-out follows it, nothing is echoed back, and the
    /// parameter is dropped from local undo history.
    fn sync_from_host(&mut self, port: &dyn HostPort, model: &mut EditModel) {
        for d in DESCRIPTORS.iter() {
            let host = port.param(d.id);
            if (host - model.value(d.id)).abs() > 1.0e-9 {
                model.host_changed(d.id, host);
            }
        }
        self.synced_once = true;
    }

    fn poll_meter(&mut self, port: &dyn HostPort) -> Option<()> {
        let (m, seq) = port.meter()?;
        // The counter only moves when the audio thread publishes, so "live"
        // means a publish happened since the last frame that saw one.
        if seq != self.meter_seq {
            self.meter_seen = true;
            self.meter_seq = seq;
            self.meter_stale = 0;
            self.meter = m;
            self.hold_l = self.hold_l.max(m.peak_l);
            self.hold_r = self.hold_r.max(m.peak_r);
            self.hold_gr = self.hold_gr.min(m.wet_gain_min.min(m.loop_gain_min));
        } else {
            self.meter_stale = self.meter_stale.saturating_add(1);
        }
        // Visual ballistics only: the held values fall back towards the
        // latest real measurement.
        self.hold_l *= 0.93;
        self.hold_r *= 0.93;
        self.hold_gr += (1.0 - self.hold_gr) * 0.05;
        Some(())
    }

    /// Whether real, current audio telemetry is available.
    pub fn meter_live(&self) -> bool {
        self.meter_seen && self.meter_stale < STALE_FRAMES
    }

    /// Draws the whole editor.
    pub fn draw(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &Mutex<EditModel>) {
        theme::apply(ui.ctx());
        let mut guard = match model.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let model = &mut *guard;
        // A host restore that interrupted a drag left the host waiting for
        // the end of that gesture: send it before anything else.
        model.settle_gestures(&mut PortSink(port));
        self.sync_from_host(port, model);
        let telemetry = self.poll_meter(port).is_some();

        egui::Frame::new().fill(theme::BG).inner_margin(8.0).show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                self.header(ui, port, model);
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(330.0);
                        self.macros(ui, port, model);
                    });
                    ui.vertical(|ui| {
                        self.freeze_and_meters(ui, port, model, telemetry);
                        ui.add_space(4.0);
                        self.mutate(ui, port, model);
                        ui.add_space(4.0);
                        self.morph(ui, port, model);
                    });
                });
                ui.separator();
                self.advanced(ui, port, model);
                if self.library_open {
                    ui.separator();
                    self.library(ui, port, model);
                }
                if !self.status.is_empty() {
                    ui.separator();
                    ui.colored_label(theme::WARN, &self.status);
                }
            });
        });
    }

    fn header(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("EVENT HORIZON").strong().color(theme::ACCENT));

            // Preset chooser.
            let current = FACTORY.iter().find(|p| p.name == self.preset_name);
            let shown = if self.preset_name.is_empty() { "Choose a preset" } else { self.preset_name.as_str() };
            let mut picked = None;
            let preset_label = ui.label("Preset");
            egui::ComboBox::from_id_salt("preset")
                .selected_text(shown.to_owned())
                .width(190.0)
                .height(420.0)
                .show_ui(ui, |ui| {
                    for (i, p) in FACTORY.iter().enumerate() {
                        if ui.selectable_label(self.preset_name == p.name, p.name).on_hover_text(p.description).clicked() {
                            picked = Some(i);
                        }
                    }
                })
                .response
                .labelled_by(preset_label.id);
            if let Some(i) = picked {
                let p = &FACTORY[i];
                model.load_factory(p, &mut PortSink(port));
                self.preset_name = p.name.to_owned();
                self.status.clear();
            }
            if let Some(p) = current {
                ui.label(egui::RichText::new(p.description).color(theme::DIM).small());
            }

            // Space (mode) selector.
            let mode = model.params().plain(ParamId::Mode) as usize;
            let mut new_mode = None;
            let space_label = ui.label("Space");
            egui::ComboBox::from_id_salt("space")
                .selected_text(MODE_NAMES[mode.min(9)])
                .width(140.0)
                .height(360.0)
                .show_ui(ui, |ui| {
                    for (i, name) in MODE_NAMES.iter().enumerate() {
                        if ui.selectable_label(i == mode, *name).clicked() {
                            new_mode = Some(i);
                        }
                    }
                })
                .response
                .labelled_by(space_label.id);
            if let Some(i) = new_mode {
                model.set_param("Space", ParamId::Mode, i as f64 / 9.0, &mut PortSink(port));
            }

            let undo_tip = model.undo_label().map(|l| format!("Undo: {l}")).unwrap_or_else(|| "Nothing to undo".into());
            if ui.add_enabled(model.can_undo(), egui::Button::new("Undo")).on_hover_text(undo_tip).clicked() {
                let outcome = model.undo(&mut PortSink(port));
                self.report(outcome, "Undid");
            }
            let redo_tip = model.redo_label().map(|l| format!("Redo: {l}")).unwrap_or_else(|| "Nothing to redo".into());
            if ui.add_enabled(model.can_redo(), egui::Button::new("Redo")).on_hover_text(redo_tip).clicked() {
                let outcome = model.redo(&mut PortSink(port));
                self.report(outcome, "Redid");
            }
            if ui.selectable_label(self.library_open, "Preset files").clicked() {
                self.library_open = !self.library_open;
                if self.library_open {
                    self.refresh_listing();
                }
            }
        });
    }

    fn report(&mut self, outcome: UndoOutcome, verb: &str) {
        self.status = match outcome {
            UndoOutcome::Empty => String::new(),
            UndoOutcome::Applied { label, skipped: 0, .. } => format!("{verb}: {label}"),
            UndoOutcome::Applied { label, skipped, .. } => {
                format!("{verb}: {label} ({skipped} parameter(s) left alone: changed elsewhere since)")
            }
        };
    }

    /// One parameter row: lock, label, slider, value text.
    fn param_row(&mut self, ui: &mut egui::Ui, id: ParamId, port: &dyn HostPort, model: &mut EditModel) {
        let d = id.desc();
        ui.horizontal(|ui| {
            let mut locked = model.is_locked(id);
            let lock =
                ui.add(egui::Checkbox::without_text(&mut locked)).on_hover_text("Locked: Mutate and Morph leave this control alone.");
            lock.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, locked, format!("Lock {}", d.label)));
            if lock.changed() {
                model.set_lock(id, locked);
                port.state_changed();
            }

            ui.add_sized([92.0, 16.0], egui::Label::new(d.label).truncate()).on_hover_text(d.tooltip);

            let mut n = model.value(id);
            let mut slider = egui::Slider::new(&mut n, 0.0..=1.0).show_value(false);
            if d.is_stepped() {
                slider = slider.step_by(1.0 / d.step_count().max(1) as f64);
            }
            let resp = ui.add(slider).on_hover_text(d.tooltip);
            resp.widget_info(|| egui::WidgetInfo::slider(true, n, d.label));

            if resp.drag_started() {
                model.begin_gesture(d.label, &[id], &mut PortSink(port));
                self.dragging = Some(id);
            }
            if resp.changed() {
                if self.dragging == Some(id) {
                    model.gesture_set(id, n, &mut PortSink(port));
                } else {
                    // Click on the track or keyboard step: a complete edit.
                    model.set_param(d.label, id, n, &mut PortSink(port));
                }
            }
            if resp.drag_stopped() && self.dragging == Some(id) {
                model.end_gesture(&mut PortSink(port));
                self.dragging = None;
            }
            if resp.double_clicked() {
                model.set_param(d.label, id, d.default_normalized(), &mut PortSink(port));
            }

            ui.label(egui::RichText::new(d.format_normalized(model.value(id))).color(theme::COLD).monospace());
        });
    }

    fn macros(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        for id in SIMPLE {
            self.param_row(ui, id, port, model);
        }
    }

    fn freeze_and_meters(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel, telemetry: bool) {
        ui.horizontal(|ui| {
            let on = model.value(ParamId::Freeze) >= 0.5;
            let text = egui::RichText::new("FREEZE").strong().size(16.0);
            let button = egui::Button::new(text).selected(on).min_size(Vec2::new(96.0, 30.0));
            let resp = ui.add(button).on_hover_text(
                "Captures the wet spectrum and holds it indefinitely. A saved session reopens armed: it holds the first sound it hears.",
            );
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, "Freeze"));
            if resp.clicked() {
                model.set_param("Freeze", ParamId::Freeze, if on { 0.0 } else { 1.0 }, &mut PortSink(port));
            }
            let (text, colour) = if !telemetry {
                ("state not reported by this host".to_owned(), theme::DIM)
            } else if !self.meter_live() {
                (if on { "on (audio not running)" } else { "off (audio not running)" }.to_owned(), theme::DIM)
            } else {
                match self.meter.freeze {
                    FreezeStatus::Live => ("Live".to_owned(), theme::DIM),
                    FreezeStatus::Armed => ("Armed: waiting for sound".to_owned(), theme::WARN),
                    FreezeStatus::Capturing => ("Capturing".to_owned(), theme::WARN),
                    FreezeStatus::Frozen => ("Holding".to_owned(), theme::COLD),
                    FreezeStatus::Releasing => ("Releasing".to_owned(), theme::DIM),
                }
            };
            ui.label(egui::RichText::new(format!("Freeze: {text}")).color(colour));
        });

        // Real output meters.
        ui.horizontal(|ui| {
            if !telemetry {
                ui.label(egui::RichText::new("Meters unavailable in this host").color(theme::DIM));
                return;
            }
            if !self.meter_live() {
                ui.label(egui::RichText::new("Meters: audio not running").color(theme::DIM));
                return;
            }
            for (name, value) in [("L", self.hold_l), ("R", self.hold_r)] {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(96.0, 10.0), Sense::hover());
                let frac = ((db(value) + 60.0) / 60.0).clamp(0.0, 1.0);
                ui.painter().rect_filled(rect, 2.0, theme::RAISED);
                let mut fill = rect;
                fill.set_width(rect.width() * frac);
                let colour = if value >= 0.98 { theme::HOT } else { theme::COLD };
                ui.painter().rect_filled(fill, 2.0, colour);
                ui.label(egui::RichText::new(format!("{name} {:5.1} dB", db(value))).monospace().small());
            }
        });
        if telemetry && self.meter_live() {
            let gr = db(self.hold_gr);
            let colour = if gr < -0.5 { theme::WARN } else { theme::DIM };
            ui.label(
                egui::RichText::new(format!("Protection: {gr:.1} dB   Grains: {}", self.meter.grains)).color(colour).monospace().small(),
            )
            .on_hover_text("Gain reduction applied by the safety limiters. 0.0 dB means they are idle.");
        }
    }

    fn mutate(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new(egui::RichText::new("MUTATE").strong()).min_size(Vec2::new(80.0, 24.0)))
                .on_hover_text("Nudges every unlocked control. Same seed, same sequence. One Undo step.")
                .clicked()
            {
                let n = model.mutate(&mut PortSink(port));
                port.state_changed();
                self.status = if n == 0 { "Mutate changed nothing (amount is 0 or everything is locked)".into() } else { String::new() };
            }
            let mut intensity = model.state().mutation_intensity * 100.0;
            let resp = ui.add(egui::Slider::new(&mut intensity, 0.0..=100.0).suffix(" %").text("amount"));
            resp.widget_info(|| egui::WidgetInfo::slider(true, intensity, "Mutate amount"));
            if resp.changed() {
                model.set_mutation_intensity(intensity / 100.0);
                port.state_changed();
            }
        });
        ui.horizontal(|ui| {
            let mut seed = model.state().mutation_seed;
            let label = ui.label("mutation seed");
            if ui.add(egui::DragValue::new(&mut seed).range(0..=u32::MAX)).labelled_by(label.id).changed() {
                model.set_mutation_seed(seed);
                port.state_changed();
            }
            ui.label(egui::RichText::new(format!("step {}", model.state().mutation_counter)).color(theme::DIM));
        });
    }

    fn morph(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        ui.horizontal(|ui| {
            ui.label("Morph corners:");
            for (i, name) in ["A", "B", "C", "D"].iter().enumerate() {
                let assigned = model.corner_assigned(i);
                let resp = ui.add(egui::Button::new(*name).selected(assigned)).on_hover_text("Store the current sound in this corner.");
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, assigned, format!("Capture corner {name}")));
                if resp.clicked() {
                    model.capture_corner(i);
                    port.state_changed();
                }
            }
            if ui.button("All").on_hover_text("Store the current sound in all four corners.").clicked() {
                model.capture_all_corners();
                port.state_changed();
            }
        });

        let ready = model.morph_ready();
        let size = Vec2::new(170.0, 130.0);
        let (resp, painter) = ui.allocate_painter(size, if ready { Sense::click_and_drag() } else { Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, ready, "Morph pad"));
        let rect: Rect = resp.rect;
        painter.rect_filled(rect, 4.0, theme::PANEL);
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0, if ready { theme::ACCENT } else { theme::RAISED }), egui::StrokeKind::Inside);
        let font = egui::FontId::proportional(11.0);
        for (i, (name, align)) in [
            ("A", egui::Align2::LEFT_TOP),
            ("B", egui::Align2::RIGHT_TOP),
            ("C", egui::Align2::LEFT_BOTTOM),
            ("D", egui::Align2::RIGHT_BOTTOM),
        ]
        .iter()
        .enumerate()
        {
            let colour = if model.corner_assigned(i) { theme::TEXT } else { theme::DIM };
            painter.text(align.pos_in_rect(&rect.shrink(4.0)), *align, *name, font.clone(), colour);
        }
        if !ready {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Capture all four\ncorners to morph", font, theme::DIM);
            self.morphing = false;
            return;
        }
        let to_xy = |p: egui::Pos2| {
            (((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64, ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0) as f64)
        };
        if resp.drag_started() {
            self.morphing = model.morph_begin(&mut PortSink(port));
        }
        if self.morphing && resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_xy(p);
                model.morph_drag(x, y, &mut PortSink(port));
            }
        }
        if resp.drag_stopped() && self.morphing {
            model.morph_end(&mut PortSink(port));
            self.morphing = false;
            port.state_changed();
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_xy(p);
                if model.morph_begin(&mut PortSink(port)) {
                    model.morph_drag(x, y, &mut PortSink(port));
                    model.morph_end(&mut PortSink(port));
                    port.state_changed();
                }
            }
        }
        let (x, y) = model.state().xy;
        let dot = egui::pos2(rect.left() + rect.width() * x as f32, rect.top() + rect.height() * y as f32);
        painter.circle_filled(dot, 5.0, theme::ACCENT);
        painter.circle_stroke(dot, 5.0, Stroke::new(1.0, Color32::WHITE));
    }

    fn advanced(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        let open = model.state().advanced;
        let header = egui::CollapsingHeader::new("Advanced").open(Some(open)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (group, title) in ADVANCED {
                    ui.vertical(|ui| {
                        ui.set_max_width(330.0);
                        ui.label(egui::RichText::new(title).color(theme::ACCENT).strong());
                        for d in DESCRIPTORS.iter().filter(|d| d.group == group) {
                            self.param_row(ui, d.id, port, model);
                        }
                    });
                }
            });
        });
        if header.header_response.clicked() {
            model.set_advanced(!open);
            port.state_changed();
        }
    }

    fn refresh_listing(&mut self) {
        self.listing = self.preset_dir.as_deref().map(library::list).unwrap_or_default();
    }

    fn library(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, model: &mut EditModel) {
        ui.label(egui::RichText::new("Preset files").color(theme::ACCENT).strong());
        match &self.preset_dir {
            Some(d) => ui.label(egui::RichText::new(format!("Folder: {}", d.display())).color(theme::DIM).small()),
            None => ui.label(egui::RichText::new("No preset folder is available on this system").color(theme::WARN)),
        };
        ui.horizontal(|ui| {
            let label = ui.label("Save as");
            let edit = ui
                .add(
                    egui::TextEdit::singleline(&mut self.save_name)
                        .char_limit(eh_core::state::MAX_NAME_CHARS)
                        .desired_width(160.0)
                        .hint_text("preset name"),
                )
                .labelled_by(label.id);
            if edit.changed() {
                self.confirm_overwrite = false;
            }
            let label = if self.confirm_overwrite { "Overwrite" } else { "Save" };
            if ui.button(label).clicked() {
                self.save(model);
            }
        });
        ui.horizontal(|ui| {
            let label = ui.label("Import file");
            ui.add(egui::TextEdit::singleline(&mut self.import_path).desired_width(260.0).hint_text("path to a .eventhorizonpreset file"))
                .labelled_by(label.id);
            if ui.button("Import").clicked() {
                let path = PathBuf::from(self.import_path.trim());
                self.import(&path, port, model);
            }
        });
        let listing = self.listing.clone();
        if listing.is_empty() {
            ui.label(egui::RichText::new("No saved presets yet").color(theme::DIM));
        }
        for (name, path) in listing {
            ui.horizontal(|ui| {
                if ui.button(format!("Load {name}")).clicked() {
                    self.import(&path, port, model);
                }
            });
        }
    }

    fn save(&mut self, model: &mut EditModel) {
        let Some(dir) = self.preset_dir.clone() else {
            self.status = LibraryError::NoDirectory.to_string();
            return;
        };
        let preset = model.to_preset(self.save_name.trim(), "", "");
        match library::save(&dir, &preset, self.confirm_overwrite) {
            Ok(path) => {
                self.status = format!("Saved {}", path.display());
                self.preset_name = preset.name;
                self.confirm_overwrite = false;
                self.refresh_listing();
            }
            Err(LibraryError::Exists(path)) => {
                self.status = format!("{} already exists. Press Overwrite to replace it.", path.display());
                self.confirm_overwrite = true;
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Loads a preset file. On any error the current patch is untouched.
    fn import(&mut self, path: &std::path::Path, port: &dyn HostPort, model: &mut EditModel) {
        match library::load(path) {
            Ok(preset) => {
                model.load_preset(&preset, &mut PortSink(port));
                port.state_changed();
                self.preset_name = preset.name.clone();
                self.status = format!("Loaded {}", preset.name);
            }
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }
}
