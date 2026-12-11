//! The editor's only connection to the plugin: a thread-safe control and
//! state port implemented by each adapter.

use eh_core::edit::{ParamSink, SinkEvent};
use eh_core::engine::Meter;
use eh_core::params::{ParamId, ParamValues};
use eh_core::rt::{SharedMeter, SharedParams};
use std::sync::Mutex;

/// What the editor may ask of the plugin it belongs to.
///
/// Every method may be called from the editor's UI thread, which on X11 is
/// not the host's main thread, so implementations must be thread-safe and
/// must only *enqueue* work that has thread requirements (host callbacks,
/// audio-thread delivery).
pub trait HostPort: Send + Sync {
    /// Current normalized value as the plugin knows it, including changes
    /// that came from host automation.
    fn param(&self, id: ParamId) -> f64;
    /// The user starts changing `id` in the editor.
    fn begin(&self, id: ParamId);
    /// New value from the editor.
    fn set(&self, id: ParamId, normalized: f64);
    /// The change is complete.
    fn end(&self, id: ParamId);
    /// Real measurements from the audio thread and their publish counter,
    /// or `None` when this plugin instance has no telemetry path to the
    /// editor. The editor shows "unavailable" in that case; it never invents
    /// meter data.
    fn meter(&self) -> Option<(Meter, u32)>;
    /// Non-parameter state changed (locks, corners, mutation settings): the
    /// host should consider the session modified.
    fn state_changed(&self);
    /// The editor finished a frame and holds no lock any more. An adapter
    /// that has to call the host from the editor's thread does it here, never
    /// from inside `begin`/`set`/`end`/`state_changed`: those are called
    /// while the edit model is locked, and a host may call straight back
    /// into the plugin from its own callback.
    fn frame_done(&self) {}
}

/// Adapts a [`HostPort`] to the edit model's sink.
pub struct PortSink<'a>(pub &'a dyn HostPort);

impl ParamSink for PortSink<'_> {
    fn begin(&mut self, id: ParamId) {
        self.0.begin(id);
    }
    fn set(&mut self, id: ParamId, normalized: f64) {
        self.0.set(id, normalized);
    }
    fn end(&mut self, id: ParamId) {
        self.0.end(id);
    }
}

/// In-memory port: values live in a [`SharedParams`], gestures are recorded.
/// Used by the editor's own tests and as the reference behaviour for the
/// adapters' ports.
#[derive(Debug, Default)]
pub struct LoopbackPort {
    pub params: SharedParams,
    pub meter: Option<SharedMeter>,
    pub events: Mutex<Vec<SinkEvent>>,
    pub dirty: std::sync::atomic::AtomicU32,
}

impl LoopbackPort {
    pub fn new(values: &ParamValues, with_meter: bool) -> Self {
        LoopbackPort {
            params: SharedParams::new(values),
            meter: with_meter.then(SharedMeter::default),
            events: Mutex::new(Vec::new()),
            dirty: Default::default(),
        }
    }

    /// Recorded gesture stream (cleared by the call).
    pub fn take_events(&self) -> Vec<SinkEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    /// Simulates a change that comes from the host.
    pub fn host_sets(&self, id: ParamId, normalized: f64) {
        self.params.set_from_host(id, normalized);
    }
}

impl HostPort for LoopbackPort {
    fn param(&self, id: ParamId) -> f64 {
        self.params.get(id)
    }
    fn begin(&self, id: ParamId) {
        self.events.lock().unwrap().push(SinkEvent::Begin(id));
    }
    fn set(&self, id: ParamId, normalized: f64) {
        self.params.set_from_editor(id, normalized);
        self.events.lock().unwrap().push(SinkEvent::Set(id, normalized));
    }
    fn end(&self, id: ParamId) {
        self.events.lock().unwrap().push(SinkEvent::End(id));
    }
    fn meter(&self) -> Option<(Meter, u32)> {
        self.meter.as_ref().map(|m| m.take())
    }
    fn state_changed(&self) {
        self.dirty.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}
