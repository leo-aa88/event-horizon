//! A minimal X11 "host window" for editor embedding tests: a mapped
//! top-level window plus the queries needed to observe a plugin's child.
#![allow(dead_code)]

use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, MapState, WindowClass};
use x11rb::rust_connection::RustConnection;

pub struct X11Host {
    conn: RustConnection,
    pub window: u32,
}

/// `true` when the environment demands a display (CI): a missing display
/// is then a failure instead of a skip.
pub fn display_required() -> bool {
    std::env::var_os("EH_REQUIRE_DISPLAY").is_some()
}

impl X11Host {
    /// Opens the display and maps a top-level window. `None` when there is
    /// no X server to talk to.
    pub fn open(width: u16, height: u16) -> Option<X11Host> {
        let (conn, screen_num) = match x11rb::connect(None) {
            Ok(c) => c,
            Err(e) => {
                assert!(!display_required(), "EH_REQUIRE_DISPLAY is set but no X display is available: {e}");
                return None;
            }
        };
        let screen = &conn.setup().roots[screen_num];
        let window = conn.generate_id().ok()?;
        let aux = CreateWindowAux::new()
            .background_pixel(screen.black_pixel)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_NOTIFY);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            screen.root,
            40,
            40,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .ok()?;
        conn.map_window(window).ok()?;
        conn.flush().ok()?;
        Some(X11Host { conn, window })
    }

    /// Direct children of the host window.
    pub fn children(&self) -> Vec<u32> {
        self.conn.query_tree(self.window).ok().and_then(|c| c.reply().ok()).map(|r| r.children).unwrap_or_default()
    }

    /// Size of a window in pixels.
    pub fn size(&self, window: u32) -> Option<(u16, u16)> {
        let g = self.conn.get_geometry(window).ok()?.reply().ok()?;
        Some((g.width, g.height))
    }

    pub fn is_viewable(&self, window: u32) -> bool {
        self.conn
            .get_window_attributes(window)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|a| a.map_state == MapState::VIEWABLE)
            .unwrap_or(false)
    }

    /// Resizes the host window itself (as a host does before telling the
    /// plugin about the new size).
    pub fn resize(&self, width: u16, height: u16) {
        use x11rb::protocol::xproto::ConfigureWindowAux;
        let _ = self.conn.configure_window(self.window, &ConfigureWindowAux::new().width(width as u32).height(height as u32));
        let _ = self.conn.flush();
    }

    /// Calls `pump` (the host's main-thread servicing of the plugin) until
    /// `done` holds or the timeout expires.
    pub fn wait(&self, timeout: Duration, mut pump: impl FnMut(), done: impl Fn(&X11Host) -> bool) -> bool {
        let start = Instant::now();
        loop {
            pump();
            let _ = self.conn.flush();
            if done(self) {
                return true;
            }
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

impl Drop for X11Host {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.flush();
    }
}
