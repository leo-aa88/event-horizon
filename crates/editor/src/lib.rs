//! Event Horizon's shared native editor.
//!
//! One implementation serves both plugin formats. The editor never touches
//! audio-owned state: it reads parameter values and real meter data through
//! a [`HostPort`] and sends every edit back through it as
//! `begin / set / end`, which each adapter turns into that format's standard
//! host automation gesture.
//!
//! The window is a child of the host-provided parent (Win32 `HWND`, or an
//! X11 window on Linux, which is also what XWayland exposes). No top-level
//! application event loop is started: on Windows the child is driven by the
//! host's message pump; on X11 `baseview` services the child window's own
//! connection.

pub mod library;
pub mod port;
pub mod theme;
pub mod ui;
pub mod window;

pub use port::{HostPort, LoopbackPort, PortSink};
pub use ui::EditorUi;
pub use window::{EditorWindow, HostHooks, ParentWindow};

/// The editor of an instance is going away (the host closed or destroyed
/// it), possibly in the middle of a drag: ends whatever gesture is open so
/// the host is not left waiting, then lets the adapter deliver it.
pub fn editor_closing(port: &dyn HostPort, model: &std::sync::Mutex<eh_core::edit::EditModel>) {
    let mut guard = match model.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.editor_closing(&mut PortSink(port));
    drop(guard);
    port.frame_done();
}

/// Initial logical size of the editor.
pub const INITIAL_SIZE: (u32, u32) = (640, 480);
/// Smallest logical size the layout is designed for.
pub const MIN_SIZE: (u32, u32) = (420, 320);
/// Largest logical size offered to hosts.
pub const MAX_SIZE: (u32, u32) = (1600, 1200);

/// Clamps a requested logical size to the supported range.
pub fn clamp_size(width: u32, height: u32) -> (u32, u32) {
    (width.clamp(MIN_SIZE.0, MAX_SIZE.0), height.clamp(MIN_SIZE.1, MAX_SIZE.1))
}
