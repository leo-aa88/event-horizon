//! Embedding the editor in a host-provided native parent window.

use crate::port::HostPort;
use crate::ui::EditorUi;
use baseview::dpi::{LogicalSize, PhysicalSize, Size};
use baseview::host::{Host, HostCallbacks, HostMainThreadCaller};
use baseview::{HandlerError, Window, WindowSize};
use egui_baseview::{EguiWindow, EguiWindowSettings};
use eh_core::edit::EditModel;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::num::{NonZeroIsize, NonZeroU32};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A native parent window supplied by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentWindow {
    /// X11 window ID (also what XWayland provides).
    X11(u32),
    /// Win32 `HWND`.
    Win32(isize),
}

impl HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = match *self {
            ParentWindow::X11(id) => {
                let id = NonZeroU32::new(id).ok_or(HandleError::Unavailable)?;
                RawWindowHandle::Xcb(raw_window_handle::XcbWindowHandle::new(id))
            }
            ParentWindow::Win32(hwnd) => {
                let hwnd = NonZeroIsize::new(hwnd).ok_or(HandleError::Unavailable)?;
                RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(hwnd))
            }
        };
        // SAFETY: the handle is a plain identifier supplied by the host for
        // the duration of the editor; the host keeps the parent alive until
        // it has closed the editor (CLAP `gui.destroy`, VST3 `removed`).
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl ParentWindow {
    /// `true` if this kind of parent can be embedded into on this OS.
    pub fn is_supported(&self) -> bool {
        match self {
            ParentWindow::X11(id) => cfg!(target_os = "linux") && *id != 0,
            ParentWindow::Win32(h) => cfg!(target_os = "windows") && *h != 0,
        }
    }
}

/// Callbacks from the editor window to the plugin adapter.
#[derive(Default)]
pub struct HostHooks {
    /// The window (on X11: its own thread) needs
    /// [`EditorWindow::host_main_thread_callback`] to be called on the
    /// host's main thread soon.
    pub call_main_thread: Option<Box<dyn FnMut() + Send>>,
    /// The editor wants a new size (physical pixels). Return `false` if the
    /// host refused.
    pub request_resize: Option<Box<dyn FnMut(u32, u32) -> bool>>,
    /// The window was destroyed from outside the plugin's control.
    pub destroyed: Option<Box<dyn FnMut()>>,
}

struct MainThread(Box<dyn FnMut() + Send>);

impl HostMainThreadCaller for MainThread {
    fn call_main_thread(&mut self) {
        (self.0)();
    }
}

struct Callbacks {
    resize: Option<Box<dyn FnMut(u32, u32) -> bool>>,
    destroyed: Option<Box<dyn FnMut()>>,
}

impl HostCallbacks for Callbacks {
    fn request_resize(&mut self, new_size: WindowSize) -> Result<(), HandlerError> {
        match &mut self.resize {
            Some(f) => {
                if f(new_size.physical.width, new_size.physical.height) {
                    Ok(())
                } else {
                    Err(HandlerError::from_boxed("host refused the resize".into()))
                }
            }
            None => Ok(()),
        }
    }

    fn destroyed(&mut self) {
        if let Some(f) = &mut self.destroyed {
            f();
        }
    }
}

struct App {
    ui: EditorUi,
    port: Arc<dyn HostPort>,
    model: Arc<Mutex<EditModel>>,
}

impl egui_baseview::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut egui_baseview::Frame) {
        self.ui.draw(ui, self.port.as_ref(), &self.model);
        // Meters and host-driven read-outs keep moving without input.
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// An open editor window. Not `Send`: it lives on the thread that opened it
/// (the host's main thread).
pub struct EditorWindow {
    window: Option<Window>,
}

impl EditorWindow {
    /// Creates the editor as a child of `parent`. `size` is in physical
    /// pixels. The window is shown immediately when `visible` is set;
    /// otherwise call [`show`](Self::show).
    pub fn open(
        parent: ParentWindow,
        size: (u32, u32),
        visible: bool,
        fallback_scale: Option<f64>,
        port: Arc<dyn HostPort>,
        model: Arc<Mutex<EditModel>>,
        hooks: HostHooks,
    ) -> Result<EditorWindow, String> {
        if !parent.is_supported() {
            return Err("this kind of parent window is not supported on this platform".into());
        }
        let settings = EguiWindowSettings::new()
            .with_title(eh_core::PRODUCT_NAME)
            .with_size(Size::Physical(PhysicalSize::new(size.0.max(1), size.1.max(1))))
            .with_min_size(Some(Size::Logical(LogicalSize::new(crate::MIN_SIZE.0 as f64, crate::MIN_SIZE.1 as f64))))
            .with_resizable(true)
            .with_parent(&parent)
            .with_fallback_scale_factor(fallback_scale);
        let mut host = Host::new();
        if let Some(f) = hooks.call_main_thread {
            host = host.with_main_thread(MainThread(f));
        }
        host = host.with_callbacks(Callbacks { resize: hooks.request_resize, destroyed: hooks.destroyed });
        let app = App { ui: EditorUi::new(), port, model };
        let window = EguiWindow::create_with_host(settings, app, Some(host)).map_err(|e| e.to_string())?;
        if visible {
            window.show().map_err(|e| e.to_string())?;
        }
        Ok(EditorWindow { window: Some(window) })
    }

    fn win(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    /// Current size in physical pixels.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.win().map(|w| {
            let s = w.size();
            (s.physical.width, s.physical.height)
        })
    }

    /// Scale factor the window is drawn at.
    pub fn scale(&self) -> f64 {
        self.win().map(|w| w.size().scale_factor).unwrap_or(1.0)
    }

    /// Host-driven resize (physical pixels).
    pub fn resize(&self, width: u32, height: u32) -> Result<(), String> {
        match self.win() {
            Some(w) => w.resize(Size::Physical(PhysicalSize::new(width.max(1), height.max(1)))).map_err(|e| e.to_string()),
            None => Err("editor is closed".into()),
        }
    }

    pub fn show(&self) -> Result<(), String> {
        self.win().ok_or("editor is closed")?.show().map_err(|e| e.to_string())
    }

    pub fn hide(&self) -> Result<(), String> {
        self.win().ok_or("editor is closed")?.hide().map_err(|e| e.to_string())
    }

    pub fn is_open(&self) -> bool {
        self.win().map(|w| w.is_open()).unwrap_or(false)
    }

    /// Runs window work that must happen on the host's main thread (X11).
    pub fn host_main_thread_callback(&self) {
        if let Some(w) = self.win() {
            w.host_main_thread_callback();
        }
    }

    /// Closes the window and releases every resource tied to it.
    pub fn close(mut self) {
        if let Some(w) = self.window.take() {
            w.close();
        }
    }
}

impl Drop for EditorWindow {
    fn drop(&mut self) {
        if let Some(w) = self.window.take() {
            w.close();
        }
    }
}
