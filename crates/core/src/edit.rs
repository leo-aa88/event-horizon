//! Plugin-local edit model: gestures, presets, Mutate, four-corner Morph and
//! bounded Undo/Redo.
//!
//! The model lives on the non-real-time side. Every change it makes to a
//! parameter goes out through a [`ParamSink`] as `begin / set / end`, which
//! each plugin adapter turns into that format's standard host automation
//! gesture. The model never touches audio state.
//!
//! # Conflict policy with the host
//!
//! Local history records only actions made in the plugin editor. Incoming
//! host automation and host state restores are *not* recorded. When the host
//! changes a parameter, that parameter is removed from every history entry
//! ([`EditModel::host_changed`]); a full restore clears the history
//! ([`EditModel::host_restored`]). Undo therefore can never write an old
//! value over a newer value that came from the host.

use crate::dsp::util::Rng;
use crate::params::{Kind, ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use crate::presets::FactoryPreset;
use crate::state::{PluginState, Preset, CORNERS};
use std::collections::VecDeque;

/// Maximum number of undo entries kept.
pub const HISTORY_LIMIT: usize = 64;

/// Receiver of parameter edits made by the plugin editor.
pub trait ParamSink {
    /// The user (or a semantic action) starts changing `id`.
    fn begin(&mut self, id: ParamId);
    /// New normalized value of `id`.
    fn set(&mut self, id: ParamId, normalized: f64);
    /// The change of `id` is complete.
    fn end(&mut self, id: ParamId);
}

/// A sink that records what it was told (tests, and adapters that batch).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordingSink {
    pub events: Vec<SinkEvent>,
}

/// One recorded sink call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SinkEvent {
    Begin(ParamId),
    Set(ParamId, f64),
    End(ParamId),
}

impl ParamSink for RecordingSink {
    fn begin(&mut self, id: ParamId) {
        self.events.push(SinkEvent::Begin(id));
    }
    fn set(&mut self, id: ParamId, normalized: f64) {
        self.events.push(SinkEvent::Set(id, normalized));
    }
    fn end(&mut self, id: ParamId) {
        self.events.push(SinkEvent::End(id));
    }
}

impl RecordingSink {
    /// `true` if every `Set` lies between a `Begin` and an `End` of the same
    /// parameter and every gesture is closed.
    pub fn is_well_formed(&self) -> bool {
        let mut open = [false; PARAM_COUNT];
        for e in &self.events {
            match *e {
                SinkEvent::Begin(id) => {
                    if open[id.index()] {
                        return false;
                    }
                    open[id.index()] = true;
                }
                SinkEvent::Set(id, v) => {
                    if !open[id.index()] || !v.is_finite() {
                        return false;
                    }
                }
                SinkEvent::End(id) => {
                    if !open[id.index()] {
                        return false;
                    }
                    open[id.index()] = false;
                }
            }
        }
        open.iter().all(|o| !o)
    }

    /// Parameters that received at least one `Set`.
    pub fn touched(&self) -> Vec<ParamId> {
        let mut out = Vec::new();
        for e in &self.events {
            if let SinkEvent::Set(id, _) = e {
                if !out.contains(id) {
                    out.push(*id);
                }
            }
        }
        out
    }
}

/// One undoable action.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub label: String,
    /// `(parameter, value before, value after)`.
    pub changes: Vec<(ParamId, f64, f64)>,
}

/// Result of an undo or redo request.
#[derive(Clone, Debug, PartialEq)]
pub enum UndoOutcome {
    /// Nothing to undo/redo.
    Empty,
    /// The action was applied; `skipped` parameters were left alone because
    /// their current value no longer matched the entry.
    Applied { label: String, applied: usize, skipped: usize },
}

#[derive(Clone, Debug)]
struct OpenGesture {
    label: String,
    before: Vec<(ParamId, f64)>,
}

/// The editor-side model of one plugin instance.
#[derive(Clone, Debug)]
pub struct EditModel {
    state: PluginState,
    undo: VecDeque<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    gesture: Option<OpenGesture>,
    /// Parameters whose gesture the host was told had begun and that lost
    /// their gesture to a host restore: the host is still owed an `end`.
    orphans: Vec<ParamId>,
}

impl Default for EditModel {
    fn default() -> Self {
        Self::new(PluginState::default())
    }
}

impl EditModel {
    pub fn new(state: PluginState) -> Self {
        EditModel { state, undo: VecDeque::new(), redo: Vec::new(), gesture: None, orphans: Vec::new() }
    }

    /// The persisted state (parameters as the editor knows them, locks,
    /// corners, mutation settings).
    pub fn state(&self) -> &PluginState {
        &self.state
    }

    pub fn params(&self) -> &ParamValues {
        &self.state.params
    }

    pub fn value(&self, id: ParamId) -> f64 {
        self.state.params.get(id)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }

    fn push_history(&mut self, entry: HistoryEntry) {
        if entry.changes.is_empty() {
            return;
        }
        self.redo.clear();
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
    }

    // ---- Gestures (knob drags, XY drags) ----------------------------------

    /// Starts a gesture over `ids`. A gesture already open is closed first.
    pub fn begin_gesture(&mut self, label: &str, ids: &[ParamId], sink: &mut dyn ParamSink) {
        self.settle_gestures(sink);
        if self.gesture.is_some() {
            self.end_gesture(sink);
        }
        let mut before = Vec::with_capacity(ids.len());
        for id in ids {
            if !before.iter().any(|(b, _)| b == id) {
                before.push((*id, self.state.params.get(*id)));
                sink.begin(*id);
            }
        }
        self.gesture = Some(OpenGesture { label: label.to_owned(), before });
    }

    /// Sets a parameter inside the open gesture. Ignored for parameters that
    /// are not part of it, and for NaN/Inf.
    pub fn gesture_set(&mut self, id: ParamId, normalized: f64, sink: &mut dyn ParamSink) {
        let Some(g) = &self.gesture else { return };
        if !g.before.iter().any(|(b, _)| *b == id) {
            return;
        }
        let Some(n) = id.desc().sanitize(normalized) else {
            return;
        };
        if n != self.state.params.get(id) {
            self.state.params.0[id.index()] = n;
            sink.set(id, n);
        }
    }

    /// Ends the open gesture and records one undo entry if anything changed.
    pub fn end_gesture(&mut self, sink: &mut dyn ParamSink) {
        self.settle_gestures(sink);
        let Some(g) = self.gesture.take() else { return };
        let mut changes = Vec::new();
        for (id, before) in g.before {
            sink.end(id);
            let after = self.state.params.get(id);
            if after != before {
                changes.push((id, before, after));
            }
        }
        self.push_history(HistoryEntry { label: g.label, changes });
    }

    pub fn gesture_open(&self) -> bool {
        self.gesture.is_some()
    }

    /// Drops the open gesture without an undo entry, remembering that the
    /// host is still owed an `end` for each of its parameters.
    fn orphan_gesture(&mut self) {
        if let Some(g) = self.gesture.take() {
            for (id, _) in g.before {
                if !self.orphans.contains(&id) {
                    self.orphans.push(id);
                }
            }
        }
    }

    /// `true` while the host is owed gesture ends (see [`settle_gestures`](Self::settle_gestures)).
    pub fn gestures_owed(&self) -> bool {
        !self.orphans.is_empty()
    }

    /// Sends the gesture ends the host is still owed after a host restore
    /// interrupted a drag. The editor calls this every frame.
    pub fn settle_gestures(&mut self, sink: &mut dyn ParamSink) {
        for id in self.orphans.drain(..) {
            sink.end(id);
        }
    }

    /// The editor is going away: ends whatever gesture is open at the host
    /// (a drag in progress still counts as one undoable edit).
    pub fn editor_closing(&mut self, sink: &mut dyn ParamSink) {
        self.end_gesture(sink);
        self.settle_gestures(sink);
    }

    /// One complete single-parameter edit (click, toggle, typed value).
    pub fn set_param(&mut self, label: &str, id: ParamId, normalized: f64, sink: &mut dyn ParamSink) {
        self.begin_gesture(label, &[id], sink);
        self.gesture_set(id, normalized, sink);
        self.end_gesture(sink);
    }

    /// Applies `target` to every parameter accepted by `include` as one
    /// action: one gesture per changed parameter, one undo entry.
    fn apply_set(&mut self, label: &str, target: &ParamValues, include: impl Fn(ParamId) -> bool, sink: &mut dyn ParamSink) -> usize {
        if self.gesture.is_some() {
            self.end_gesture(sink);
        }
        let mut changes = Vec::new();
        for id in ParamId::ALL {
            if !include(id) {
                continue;
            }
            let Some(n) = id.desc().sanitize(target.get(id)) else {
                continue;
            };
            let before = self.state.params.get(id);
            if n != before {
                sink.begin(id);
                sink.set(id, n);
                sink.end(id);
                self.state.params.0[id.index()] = n;
                changes.push((id, before, n));
            }
        }
        let n = changes.len();
        self.push_history(HistoryEntry { label: label.to_owned(), changes });
        n
    }

    // ---- Presets -----------------------------------------------------------

    /// Loads a factory preset as one undoable action. Bypass is the host's
    /// business and is left alone; Freeze is switched off (presets never
    /// capture on their own). Returns the number of parameters changed.
    pub fn load_factory(&mut self, preset: &FactoryPreset, sink: &mut dyn ParamSink) -> usize {
        let v = preset.values();
        self.apply_set(&format!("Preset: {}", preset.name), &v, |id| id != ParamId::Bypass, sink)
    }

    /// Applies an imported preset: parameters as one undoable action (Bypass
    /// kept, Freeze off), plus the preset's locks, corners, morph position
    /// and mutation settings.
    pub fn load_preset(&mut self, preset: &Preset, sink: &mut dyn ParamSink) -> usize {
        let mut v = preset.state.params;
        v.set_plain(ParamId::Freeze, 0.0);
        let n = self.apply_set(&format!("Preset: {}", preset.name), &v, |id| id != ParamId::Bypass, sink);
        self.state.locks = preset.state.locks;
        self.state.corners = preset.state.corners;
        self.state.xy = preset.state.xy;
        self.state.mutation_seed = preset.state.mutation_seed;
        self.state.mutation_counter = preset.state.mutation_counter;
        self.state.mutation_intensity = preset.state.mutation_intensity;
        n
    }

    /// Current sound as an exportable preset (Freeze and Bypass stored off).
    pub fn to_preset(&self, name: &str, description: &str, author: &str) -> Preset {
        let mut state = self.state.clone();
        state.params.set_plain(ParamId::Freeze, 0.0);
        state.params.set_plain(ParamId::Bypass, 0.0);
        // Never write a document the reader would refuse: texts are cut to
        // the limits the format allows.
        let cut = |text: &str, max: usize| text.chars().take(max).collect::<String>();
        Preset {
            name: cut(name, crate::state::MAX_NAME_CHARS),
            description: cut(description, crate::state::MAX_DESCRIPTION_CHARS),
            author: cut(author, crate::state::MAX_NAME_CHARS),
            state,
        }
    }

    // ---- Locks ---------------------------------------------------------------

    pub fn is_locked(&self, id: ParamId) -> bool {
        self.state.locks[id.index()]
    }

    /// Bypass stays locked: it belongs to the host.
    pub fn set_lock(&mut self, id: ParamId, locked: bool) {
        if id != ParamId::Bypass {
            self.state.locks[id.index()] = locked;
        }
    }

    // ---- Mutate ----------------------------------------------------------------

    pub fn set_mutation_intensity(&mut self, intensity: f64) {
        if intensity.is_finite() {
            self.state.mutation_intensity = intensity.clamp(0.0, 1.0);
        }
    }

    pub fn set_mutation_seed(&mut self, seed: u32) {
        self.state.mutation_seed = seed;
        self.state.mutation_counter = 0;
    }

    /// The parameter set the next [`mutate`](Self::mutate) would produce.
    /// Pure: depends only on current values, locks, seed, counter and
    /// intensity.
    pub fn mutation_preview(&self) -> ParamValues {
        let intensity = self.state.mutation_intensity;
        let mut out = self.state.params;
        if intensity <= 0.0 {
            return out;
        }
        let mut rng = Rng::new(((self.state.mutation_seed as u64) << 32) | self.state.mutation_counter as u64);
        // Low intensity nudges, high intensity explores: the reach grows
        // faster than linearly.
        let reach = 0.5 * intensity.powf(1.5);
        for d in DESCRIPTORS.iter() {
            // Draw the same randoms whether or not the parameter is locked,
            // so locking one control never reshuffles the others.
            let tri = (rng.bipolar() as f64 + rng.bipolar() as f64) * 0.5;
            let pick = rng.uniform() as f64;
            let chance = rng.uniform() as f64;
            if self.state.locks[d.id.index()] || d.is_bypass {
                continue;
            }
            let cur = out.get(d.id);
            let next = match d.kind {
                Kind::Linear | Kind::Log => (cur + reach * 2.0 * tri).clamp(0.0, 1.0),
                Kind::Enum => {
                    // Only high intensities change the algorithm.
                    if intensity > 0.5 && chance < (intensity - 0.5) * 1.2 {
                        (pick * (d.max - d.min + 1.0)).floor().min(d.max - d.min) / (d.max - d.min)
                    } else {
                        cur
                    }
                }
                Kind::Int => {
                    let span = d.max - d.min;
                    let step = (tri * reach * 2.0 * span.min(24.0)).round();
                    ((cur * span + step) / span).clamp(0.0, 1.0)
                }
                Kind::Bool => {
                    if chance < 0.15 * intensity {
                        1.0 - cur
                    } else {
                        cur
                    }
                }
            };
            out.set(d.id, next);
        }
        out
    }

    /// Mutates every unlocked parameter. Deterministic for a given seed,
    /// counter, intensity, lock set and starting values. Intensity zero is a
    /// strict no-op (no change, no history entry, counter untouched).
    /// Returns the number of parameters changed.
    pub fn mutate(&mut self, sink: &mut dyn ParamSink) -> usize {
        if self.state.mutation_intensity <= 0.0 {
            return 0;
        }
        let target = self.mutation_preview();
        self.state.mutation_counter = self.state.mutation_counter.wrapping_add(1);
        let locks = self.state.locks;
        self.apply_set("Mutate", &target, |id| !locks[id.index()], sink)
    }

    // ---- Morph -------------------------------------------------------------------

    /// Stores the current sound in corner `index` (0..4 = A..D).
    pub fn capture_corner(&mut self, index: usize) {
        if index < CORNERS {
            self.state.corners[index] = Some(self.state.params);
        }
    }

    /// Stores the current sound in all four corners.
    pub fn capture_all_corners(&mut self) {
        for i in 0..CORNERS {
            self.capture_corner(i);
        }
    }

    pub fn clear_corner(&mut self, index: usize) {
        if index < CORNERS {
            self.state.corners[index] = None;
        }
    }

    pub fn corner_assigned(&self, index: usize) -> bool {
        self.state.corners.get(index).map(|c| c.is_some()).unwrap_or(false)
    }

    /// The pad works only when all four corners hold a snapshot; an empty
    /// corner is never silently replaced by something else.
    pub fn morph_ready(&self) -> bool {
        self.state.corners.iter().all(|c| c.is_some())
    }

    /// Bilinear weights of corners A (0,0), B (1,0), C (0,1), D (1,1).
    pub fn morph_weights(x: f64, y: f64) -> [f64; CORNERS] {
        let x = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.5 };
        let y = if y.is_finite() { y.clamp(0.0, 1.0) } else { 0.5 };
        [(1.0 - x) * (1.0 - y), x * (1.0 - y), (1.0 - x) * y, x * y]
    }

    /// Parameter values at pad position `(x, y)`, or `None` until all four
    /// corners are assigned. Locked parameters keep their current value.
    /// Continuous parameters interpolate bilinearly; stepped parameters take
    /// the value of the heaviest corner (ties resolve A, B, C, D).
    pub fn morph_values(&self, x: f64, y: f64) -> Option<ParamValues> {
        let corners: Vec<&ParamValues> = self.state.corners.iter().filter_map(|c| c.as_ref()).collect();
        if corners.len() != CORNERS {
            return None;
        }
        let w = Self::morph_weights(x, y);
        let mut out = self.state.params;
        for d in DESCRIPTORS.iter() {
            if self.state.locks[d.id.index()] || d.is_bypass {
                continue;
            }
            let v = if d.is_stepped() {
                let mut best = 0;
                for k in 1..CORNERS {
                    if w[k] > w[best] {
                        best = k;
                    }
                }
                corners[best].get(d.id)
            } else {
                (0..CORNERS).map(|k| w[k] * corners[k].get(d.id)).sum::<f64>()
            };
            out.set(d.id, v);
        }
        Some(out)
    }

    /// Parameters a morph drag can change (unlocked, not bypass).
    pub fn morph_targets(&self) -> Vec<ParamId> {
        DESCRIPTORS.iter().filter(|d| !self.state.locks[d.id.index()] && !d.is_bypass).map(|d| d.id).collect()
    }

    /// Starts a pad drag. Returns `false` (and does nothing) until all four
    /// corners are assigned.
    pub fn morph_begin(&mut self, sink: &mut dyn ParamSink) -> bool {
        if !self.morph_ready() {
            return false;
        }
        let ids = self.morph_targets();
        self.begin_gesture("Morph", &ids, sink);
        true
    }

    /// Moves the pad during a drag: emits constituent parameter edits.
    pub fn morph_drag(&mut self, x: f64, y: f64, sink: &mut dyn ParamSink) {
        if self.gesture.is_none() {
            return;
        }
        let Some(target) = self.morph_values(x, y) else {
            return;
        };
        // A non-finite position (a degenerate pad rectangle) keeps the old one.
        let axis = |v: f64, old: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { old };
        self.state.xy = (axis(x, self.state.xy.0), axis(y, self.state.xy.1));
        for id in ParamId::ALL {
            self.gesture_set(id, target.get(id), sink);
        }
    }

    /// Releases the pad: closes all gestures, one undo entry.
    pub fn morph_end(&mut self, sink: &mut dyn ParamSink) {
        self.end_gesture(sink);
    }

    // ---- Undo / redo ------------------------------------------------------------------

    fn replay(&mut self, entry: &HistoryEntry, forward: bool, sink: &mut dyn ParamSink) -> (usize, usize) {
        let (mut applied, mut skipped) = (0, 0);
        for (id, before, after) in &entry.changes {
            let (expect, target) = if forward { (*before, *after) } else { (*after, *before) };
            // Defensive: `host_changed` already strips stale parameters, but
            // a value that is not where this entry left it is never
            // overwritten.
            if (self.state.params.get(*id) - expect).abs() > 1e-9 {
                skipped += 1;
                continue;
            }
            sink.begin(*id);
            sink.set(*id, target);
            sink.end(*id);
            self.state.params.0[id.index()] = target;
            applied += 1;
        }
        (applied, skipped)
    }

    pub fn undo(&mut self, sink: &mut dyn ParamSink) -> UndoOutcome {
        if self.gesture.is_some() {
            self.end_gesture(sink);
        }
        let Some(entry) = self.undo.pop_back() else {
            return UndoOutcome::Empty;
        };
        let (applied, skipped) = self.replay(&entry, false, sink);
        let label = entry.label.clone();
        self.redo.push(entry);
        UndoOutcome::Applied { label, applied, skipped }
    }

    pub fn redo(&mut self, sink: &mut dyn ParamSink) -> UndoOutcome {
        if self.gesture.is_some() {
            self.end_gesture(sink);
        }
        let Some(entry) = self.redo.pop() else {
            return UndoOutcome::Empty;
        };
        let (applied, skipped) = self.replay(&entry, true, sink);
        let label = entry.label.clone();
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
        UndoOutcome::Applied { label, applied, skipped }
    }

    // ---- Host-originated changes ----------------------------------------------------------

    /// The host changed one parameter (automation, generic UI, controller).
    /// Updates the read-out, emits nothing back, and removes the parameter
    /// from local history so a later undo cannot fight the host.
    pub fn host_changed(&mut self, id: ParamId, normalized: f64) {
        let Some(n) = id.desc().sanitize(normalized) else {
            return;
        };
        self.state.params.0[id.index()] = n;
        if let Some(g) = &mut self.gesture {
            // The host took over this parameter mid-gesture: stop tracking
            // it so the gesture does not record a bogus change.
            for (gid, before) in g.before.iter_mut() {
                if *gid == id {
                    *before = n;
                }
            }
        }
        for e in self.undo.iter_mut() {
            e.changes.retain(|(cid, _, _)| *cid != id);
        }
        self.undo.retain(|e| !e.changes.is_empty());
        for e in self.redo.iter_mut() {
            e.changes.retain(|(cid, _, _)| *cid != id);
        }
        self.redo.retain(|e| !e.changes.is_empty());
    }

    /// The host restored a complete state (session load, host undo, preset
    /// handled by the host). Replaces everything and clears local history.
    pub fn host_restored(&mut self, state: PluginState) {
        self.orphan_gesture();
        self.state = state;
        self.undo.clear();
        self.redo.clear();
    }

    /// The host restored parameter values only (VST3 component state).
    /// Locks, corners and mutation settings are kept; history is cleared.
    pub fn host_restored_params(&mut self, params: &ParamValues) {
        self.orphan_gesture();
        self.state.params = *params;
        self.undo.clear();
        self.redo.clear();
    }

    /// Editor preference.
    pub fn set_advanced(&mut self, open: bool) {
        self.state.advanced = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::FACTORY;
    use ParamId as P;

    fn model() -> (EditModel, RecordingSink) {
        (EditModel::default(), RecordingSink::default())
    }

    #[test]
    fn single_edit_emits_one_gesture_and_one_undo_entry() {
        let (mut m, mut s) = model();
        let before = m.value(P::Decay);
        m.set_param("Decay", P::Decay, 0.9, &mut s);
        assert_eq!(s.events, vec![SinkEvent::Begin(P::Decay), SinkEvent::Set(P::Decay, 0.9), SinkEvent::End(P::Decay)]);
        assert_eq!(m.undo_len(), 1);
        // A no-change edit opens and closes a gesture but records nothing.
        m.set_param("Decay", P::Decay, 0.9, &mut s);
        assert_eq!(m.undo_len(), 1);
        assert!(s.is_well_formed());
        s.events.clear();
        assert_eq!(m.undo(&mut s), UndoOutcome::Applied { label: "Decay".into(), applied: 1, skipped: 0 });
        assert_eq!(m.value(P::Decay), before);
        assert_eq!(s.events[1], SinkEvent::Set(P::Decay, before));
        assert!(m.can_redo());
        m.redo(&mut s);
        assert_eq!(m.value(P::Decay), 0.9);
        assert!(s.is_well_formed());
        assert_eq!(m.undo(&mut RecordingSink::default()), UndoOutcome::Applied { label: "Decay".into(), applied: 1, skipped: 0 });
        assert_eq!(m.undo(&mut s), UndoOutcome::Empty);
    }

    #[test]
    fn drag_is_one_entry_and_nan_is_ignored() {
        let (mut m, mut s) = model();
        let start = m.value(P::Size);
        m.begin_gesture("Size", &[P::Size], &mut s);
        for k in 1..=20 {
            m.gesture_set(P::Size, start + k as f64 * 0.01, &mut s);
        }
        m.gesture_set(P::Size, f64::NAN, &mut s);
        m.gesture_set(P::Decay, 0.1, &mut s); // not part of the gesture
        m.end_gesture(&mut s);
        assert_eq!(m.undo_len(), 1);
        assert!(s.is_well_formed());
        assert_eq!(s.touched(), vec![P::Size]);
        assert_eq!(s.events.iter().filter(|e| matches!(e, SinkEvent::Set(..))).count(), 20);
        m.undo(&mut s);
        assert_eq!(m.value(P::Size), start);
    }

    #[test]
    fn history_is_bounded() {
        let (mut m, mut s) = model();
        for k in 0..(HISTORY_LIMIT + 30) {
            m.set_param("Mix", P::Mix, (k % 100) as f64 / 100.0 + 0.001, &mut s);
        }
        assert_eq!(m.undo_len(), HISTORY_LIMIT);
        let mut n = 0;
        while m.undo(&mut s) != UndoOutcome::Empty {
            n += 1;
        }
        assert_eq!(n, HISTORY_LIMIT);
    }

    #[test]
    fn factory_preset_is_one_action_reporting_every_change() {
        let (mut m, mut s) = model();
        m.set_param("Bypass", P::Bypass, 1.0, &mut s);
        m.set_param("Freeze", P::Freeze, 1.0, &mut s);
        s.events.clear();
        let before = *m.params();
        let preset = &FACTORY[3]; // Dying Star
        let changed = m.load_factory(preset, &mut s);
        assert!(s.is_well_formed());
        let want = preset.values();
        let mut expect_changed = Vec::new();
        for id in P::ALL {
            if id == P::Bypass {
                assert_eq!(m.value(id), 1.0, "bypass is the host's and must not be touched");
                continue;
            }
            assert_eq!(m.value(id), want.get(id), "{:?}", id);
            if want.get(id) != before.get(id) {
                expect_changed.push(id);
            }
        }
        assert_eq!(m.value(P::Freeze), 0.0);
        assert_eq!(s.touched(), expect_changed);
        assert_eq!(changed, expect_changed.len());
        let len = m.undo_len();
        m.undo(&mut s);
        assert_eq!(*m.params(), before);
        assert_eq!(m.undo_len(), len - 1);
    }

    #[test]
    fn mutate_is_deterministic_and_respects_locks() {
        let (mut a, mut sa) = model();
        let (mut b, mut sb) = model();
        a.set_mutation_intensity(0.6);
        b.set_mutation_intensity(0.6);
        for _ in 0..5 {
            assert_eq!(a.mutation_preview(), b.mutation_preview());
            let before = *a.params();
            let n = a.mutate(&mut sa);
            b.mutate(&mut sb);
            assert_eq!(a.params(), b.params());
            assert!(n > 5, "{n}");
            for d in DESCRIPTORS.iter() {
                if d.locked_by_default {
                    assert_eq!(a.value(d.id), before.get(d.id), "locked {} moved", d.key);
                }
            }
        }
        assert!(sa.is_well_formed());
        assert_eq!(a.state().mutation_counter, 5);
        assert_eq!(a.undo_len(), 5);
        for id in sa.touched() {
            assert!(!id.desc().locked_by_default);
        }
        // A different seed explores differently.
        let (mut c, mut sc) = model();
        c.set_mutation_intensity(0.6);
        c.set_mutation_seed(99);
        c.mutate(&mut sc);
        let (mut d, mut sd) = model();
        d.set_mutation_intensity(0.6);
        d.mutate(&mut sd);
        assert_ne!(c.params(), d.params());
    }

    #[test]
    fn mutate_zero_is_a_strict_noop_and_low_is_a_nudge() {
        let (mut m, mut s) = model();
        m.set_mutation_intensity(0.0);
        let before = m.state().clone();
        assert_eq!(m.mutate(&mut s), 0);
        assert_eq!(*m.state(), before);
        assert!(s.events.is_empty());
        assert!(!m.can_undo());

        let dist = |intensity: f64| {
            let (mut m, mut s) = model();
            m.set_mutation_intensity(intensity);
            let before = *m.params();
            m.mutate(&mut s);
            let mode_changed = m.value(P::Mode) != before.get(P::Mode);
            let d: f64 = P::ALL.iter().map(|id| (m.value(*id) - before.get(*id)).abs()).sum();
            (d, mode_changed)
        };
        let (low, low_mode) = dist(0.1);
        let (high, _) = dist(1.0);
        assert!(low > 0.0 && low < 0.6, "{low}");
        assert!(high > low * 5.0, "{high} vs {low}");
        assert!(!low_mode, "low intensity must not change the algorithm");
        // At full intensity the algorithm changes for at least one seed.
        let any_mode = (0..20).any(|seed| {
            let (mut m, mut s) = model();
            m.set_mutation_intensity(1.0);
            m.set_mutation_seed(seed);
            let before = m.value(P::Mode);
            m.mutate(&mut s);
            m.value(P::Mode) != before
        });
        assert!(any_mode);
    }

    #[test]
    fn unlocking_lets_mutate_move_a_protected_control_without_reshuffling_others() {
        let run = |unlock: bool| {
            let (mut m, mut s) = model();
            m.set_mutation_intensity(0.7);
            if unlock {
                m.set_lock(P::Mix, false);
            }
            m.mutate(&mut s);
            *m.params()
        };
        let (locked, unlocked) = (run(false), run(true));
        assert_ne!(locked.get(P::Mix), unlocked.get(P::Mix));
        for id in P::ALL {
            if id != P::Mix {
                assert_eq!(locked.get(id), unlocked.get(id), "{:?}", id);
            }
        }
        // Bypass can never be unlocked.
        let (mut m, _) = model();
        m.set_lock(P::Bypass, false);
        assert!(m.is_locked(P::Bypass));
    }

    #[test]
    fn morph_needs_all_corners_and_reproduces_them_exactly() {
        let (mut m, mut s) = model();
        assert!(!m.morph_ready());
        assert!(!m.morph_begin(&mut s));
        assert!(s.events.is_empty());
        assert_eq!(m.morph_values(0.5, 0.5), None);

        let corner_presets = [&FACTORY[0], &FACTORY[2], &FACTORY[4], &FACTORY[8]];
        for (i, p) in corner_presets.iter().enumerate() {
            m.load_factory(p, &mut s);
            m.capture_corner(i);
            assert_eq!(m.morph_ready(), i == 3);
        }
        s.events.clear();
        let locks = m.state().locks;
        for (i, (x, y)) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].iter().enumerate() {
            let v = m.morph_values(*x, *y).unwrap();
            let want = corner_presets[i].values();
            for id in P::ALL {
                if locks[id.index()] {
                    assert_eq!(v.get(id), m.value(id), "locked {:?} must not morph", id);
                } else {
                    assert_eq!(v.get(id), want.get(id), "corner {i} {:?}", id);
                }
            }
        }
    }

    #[test]
    fn morph_midpoint_interpolates_and_stepped_values_follow_the_heaviest_corner() {
        let (mut m, mut s) = model();
        let mut set_corner = |m: &mut EditModel, i: usize, decay: f64, mode: f64| {
            m.set_param("d", P::Decay, decay, &mut s);
            m.set_param("m", P::Mode, mode / 9.0, &mut s);
            m.capture_corner(i);
        };
        set_corner(&mut m, 0, 0.0, 1.0);
        set_corner(&mut m, 1, 1.0, 2.0);
        set_corner(&mut m, 2, 0.2, 3.0);
        set_corner(&mut m, 3, 0.6, 4.0);
        let mid = m.morph_values(0.5, 0.5).unwrap();
        assert!((mid.get(P::Decay) - 0.45).abs() < 1e-12);
        assert_eq!(mid.plain(P::Mode), 1.0, "exact tie resolves to corner A");
        assert_eq!(m.morph_values(0.6, 0.4).unwrap().plain(P::Mode), 2.0);
        assert_eq!(m.morph_values(0.4, 0.6).unwrap().plain(P::Mode), 3.0);
        assert_eq!(m.morph_values(0.6, 0.6).unwrap().plain(P::Mode), 4.0);
        let w = EditModel::morph_weights(0.25, 0.75);
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert_eq!(EditModel::morph_weights(f64::NAN, 2.0), [0.0, 0.0, 0.5, 0.5]);
    }

    #[test]
    fn morph_drag_emits_constituent_gestures_and_one_undo_entry() {
        let (mut m, mut s) = model();
        for (i, p) in [&FACTORY[0], &FACTORY[2], &FACTORY[4], &FACTORY[8]].iter().enumerate() {
            m.load_factory(p, &mut s);
            m.capture_corner(i);
        }
        let start = *m.params();
        let undo_before = m.undo_len();
        s.events.clear();
        assert!(m.morph_begin(&mut s));
        for k in 0..=10 {
            m.morph_drag(k as f64 / 10.0, 0.3, &mut s);
        }
        assert!(!s.is_well_formed(), "gestures stay open during the drag");
        m.morph_end(&mut s);
        assert!(s.is_well_formed());
        assert_eq!(m.undo_len(), undo_before + 1);
        assert_eq!(m.state().xy, (1.0, 0.3));
        let touched = s.touched();
        assert!(touched.len() > 5);
        for id in &touched {
            assert!(!m.is_locked(*id), "{:?} is locked", id);
        }
        // Begin/End are emitted for every target, Set only for those that moved.
        let begins = s.events.iter().filter(|e| matches!(e, SinkEvent::Begin(_))).count();
        assert_eq!(begins, m.morph_targets().len());
        assert_eq!(*m.params(), m.morph_values(1.0, 0.3).unwrap());
        m.undo(&mut s);
        assert_eq!(*m.params(), start);
    }

    #[test]
    fn host_automation_updates_readout_without_feedback_and_invalidates_history() {
        let (mut m, mut s) = model();
        m.set_param("Decay", P::Decay, 0.9, &mut s);
        m.set_param("Mix", P::Mix, 0.7, &mut s);
        m.load_factory(&FACTORY[1], &mut s);
        let entries = m.undo_len();
        s.events.clear();

        m.host_changed(P::Decay, 0.33);
        assert!(s.events.is_empty(), "host changes must not echo gestures back");
        assert_eq!(m.value(P::Decay), 0.33);
        // The pure Decay entry is gone; the others no longer mention Decay.
        assert_eq!(m.undo_len(), entries - 1);
        while m.undo(&mut s) != UndoOutcome::Empty {}
        assert_eq!(m.value(P::Decay), 0.33, "undo wrote an old value over host automation");
        assert!(!s.touched().contains(&P::Decay));
        // Redo is clean too.
        while m.redo(&mut s) != UndoOutcome::Empty {}
        assert_eq!(m.value(P::Decay), 0.33);
        assert!(!s.touched().contains(&P::Decay));
    }

    #[test]
    fn host_change_during_a_drag_does_not_record_a_bogus_entry() {
        let (mut m, mut s) = model();
        m.begin_gesture("Size", &[P::Size], &mut s);
        m.gesture_set(P::Size, 0.8, &mut s);
        m.host_changed(P::Size, 0.1);
        m.end_gesture(&mut s);
        assert_eq!(m.value(P::Size), 0.1);
        assert!(!m.can_undo());
        assert!(s.is_well_formed());
    }

    #[test]
    fn host_restore_replaces_everything_and_clears_history() {
        let (mut m, mut s) = model();
        m.set_param("Decay", P::Decay, 0.9, &mut s);
        m.capture_all_corners();
        let mut st = PluginState::default();
        st.params.set(P::Decay, 0.12);
        st.mutation_seed = 77;
        m.host_restored(st.clone());
        assert_eq!(*m.state(), st);
        assert!(!m.can_undo() && !m.can_redo());
        assert_eq!(m.undo(&mut s), UndoOutcome::Empty);

        m.set_param("Mix", P::Mix, 0.9, &mut s);
        m.capture_corner(1);
        let p = ParamValues::default().with(P::Decay, 3.0);
        m.host_restored_params(&p);
        assert_eq!(*m.params(), p);
        assert!(m.corner_assigned(1), "component state must not drop controller-owned data");
        assert!(!m.can_undo());
    }

    #[test]
    fn imported_preset_applies_model_data_and_never_engages_freeze() {
        let (mut src, mut s) = model();
        src.load_factory(&FACTORY[5], &mut s);
        src.capture_all_corners();
        src.set_lock(P::Decay, true);
        src.set_mutation_seed(4242);
        src.set_param("Freeze", P::Freeze, 1.0, &mut s);
        let preset = src.to_preset("Mine", "", "me");
        assert_eq!(preset.state.params.plain(P::Freeze), 0.0);
        let bytes = preset.to_bytes();

        let (mut dst, mut sd) = model();
        dst.set_param("Bypass", P::Bypass, 1.0, &mut sd);
        let loaded = Preset::from_bytes(&bytes).unwrap();
        dst.load_preset(&loaded, &mut sd);
        assert!(sd.is_well_formed());
        assert_eq!(dst.value(P::Freeze), 0.0);
        assert_eq!(dst.value(P::Bypass), 1.0);
        assert_eq!(dst.value(P::GrainAmount), src.value(P::GrainAmount));
        assert!(dst.morph_ready());
        assert!(dst.is_locked(P::Decay));
        assert_eq!(dst.state().mutation_seed, 4242);
    }
}
