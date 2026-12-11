//! EH-13 (GUI): the CLAP editor embedded in a real X11 parent window:
//! API negotiation, create, parent, show, resize, hide, destroy, repeated
//! open/close and teardown with the editor open.
//!
//! Needs an X display (a real one, XWayland or Xvfb). Without one the test
//! reports NOT RUN and returns; with `EH_REQUIRE_DISPLAY` set it fails.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`
#![cfg(target_os = "linux")]

use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, HostGui, HostGuiImpl, PluginGui, Window};
use clack_host::prelude::*;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[path = "../../../test-support/x11_host.rs"]
mod x11_host;
use x11_host::X11Host;

#[derive(Default)]
struct Counters {
    callbacks: AtomicU32,
    resize_requests: AtomicU32,
}

struct Shared(Arc<Counters>);

impl<'a> SharedHandler<'a> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}

impl HostGuiImpl for Shared {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, _new_size: GuiSize) -> Result<(), HostError> {
        self.0.resize_requests.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn closed(&self, _was_destroyed: bool) {}
}

struct Main;
impl<'a> MainThreadHandler<'a> for Main {}

struct GuiHost;

impl HostHandlers for GuiHost {
    type Shared<'a> = Shared;
    type MainThread<'a> = Main;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder.register::<HostGui>();
    }
}

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().join("libevent_horizon_clap.so");
    assert!(path.is_file(), "plugin library not found at {}", path.display());
    path
}

const WAIT: Duration = Duration::from_secs(8);

#[test]
fn editor_embeds_resizes_and_tears_down_in_an_x11_parent() {
    let Some(host) = X11Host::open(640, 480) else {
        println!("NOT RUN: no X display available (set EH_REQUIRE_DISPLAY to make this a failure)");
        return;
    };
    // SAFETY: loads this repository's own freshly built CLAP library.
    let entry = unsafe { PluginEntry::load(library_path()) }.expect("clap_entry");
    let counters = Arc::new(Counters::default());
    let info = HostInfo::new("eh-gui-test", "event-horizon", "https://example.invalid", "0").unwrap();
    let id = CString::new(eh_core::CLAP_ID).unwrap();
    let c = counters.clone();
    let mut plugin = PluginInstance::<GuiHost>::new(move |_| Shared(c), |_| Main, &entry, &id, &info).expect("create plugin");

    let gui = plugin.plugin_handle().get_extension::<PluginGui>().expect("gui extension");
    let x11 = GuiConfiguration { api_type: GuiApiType::X11, is_floating: false };
    {
        let mut h = plugin.plugin_handle();
        assert!(gui.is_api_supported(&mut h, x11), "embedded X11 must be supported on Linux");
        assert!(
            !gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::X11, is_floating: true }),
            "floating is not offered"
        );
        assert!(
            !gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::WAYLAND, is_floating: false }),
            "native Wayland embedding is not offered"
        );
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::WIN32, is_floating: false }));
        assert_eq!(gui.get_preferred_api(&mut h).map(|c| (c.api_type, c.is_floating)), Some((GuiApiType::X11, false)));
        // Not created yet: nothing to size, parent or show.
        assert!(gui.get_size(&mut h).is_none());
        assert!(gui.show(&mut h).is_err());
    }

    // The host services main-thread callbacks the plugin asked for.
    let pump = |plugin: &mut PluginInstance<GuiHost>, counters: &Counters| {
        if counters.callbacks.swap(0, Ordering::Relaxed) > 0 {
            plugin.call_on_main_thread_callback();
        }
    };

    for round in 0..3 {
        let mut h = plugin.plugin_handle();
        gui.create(&mut h, x11).expect("gui.create");
        assert!(gui.create(&mut h, x11).is_err(), "double create must fail");
        gui.set_scale(&mut h, 1.0).expect("set_scale");
        assert_eq!(gui.get_size(&mut h), Some(GuiSize { width: 640, height: 480 }), "initial size");
        assert!(gui.can_resize(&mut h));
        assert_eq!(gui.adjust_size(&mut h, GuiSize { width: 100, height: 100 }), Some(GuiSize { width: 420, height: 320 }), "minimum size");
        assert_eq!(gui.adjust_size(&mut h, GuiSize { width: 900, height: 700 }), Some(GuiSize { width: 900, height: 700 }));
        // SAFETY: the X11 window outlives the plugin's use of it (destroyed after gui.destroy).
        unsafe { gui.set_parent(&mut h, Window::from_x11_handle(host.window as _)) }.expect("set_parent");
        gui.show(&mut h).expect("show");

        // A real child window appears inside the host window, mapped, at the editor size.
        let appeared = host.wait(
            WAIT,
            || pump(&mut plugin, &counters),
            |hst| hst.children().iter().any(|c| hst.is_viewable(*c) && hst.size(*c) == Some((640, 480))),
        );
        assert!(
            appeared,
            "round {round}: no mapped 640x480 child in the host window (children: {:?})",
            host.children().iter().map(|c| (host.size(*c), host.is_viewable(*c))).collect::<Vec<_>>()
        );
        let child = host.children()[0];

        // Host-driven resize.
        host.resize(800, 600);
        let mut h = plugin.plugin_handle();
        gui.set_size(&mut h, GuiSize { width: 800, height: 600 }).expect("set_size");
        assert!(gui.set_size(&mut h, GuiSize { width: 10, height: 10 }).is_err(), "a size below the minimum must be refused");
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.size(child) == Some((800, 600))),
            "round {round}: child did not follow the resize: {:?}",
            host.size(child)
        );
        let mut h = plugin.plugin_handle();
        assert_eq!(gui.get_size(&mut h), Some(GuiSize { width: 800, height: 600 }));

        // Hide and show again.
        gui.hide(&mut h).expect("hide");
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| !hst.is_viewable(child)),
            "round {round}: child still visible after hide"
        );
        let mut h = plugin.plugin_handle();
        gui.show(&mut h).expect("show again");
        assert!(host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.is_viewable(child)), "round {round}: child did not come back");

        // Let it draw a few frames, then destroy: the child is gone.
        host.wait(Duration::from_millis(300), || pump(&mut plugin, &counters), |_| false);
        let mut h = plugin.plugin_handle();
        gui.destroy(&mut h);
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.children().is_empty()),
            "round {round}: child window survived gui.destroy"
        );
        host.resize(640, 480);
        println!("EH-13 CLAP GUI round {round}: embedded, resized to 800x600, hidden, shown, destroyed");
    }

    // Teardown with the editor still open: destroying the plugin closes it.
    let mut h = plugin.plugin_handle();
    gui.create(&mut h, x11).unwrap();
    // SAFETY: as above.
    unsafe { gui.set_parent(&mut h, Window::from_x11_handle(host.window as _)) }.unwrap();
    gui.show(&mut h).unwrap();
    assert!(host.wait(WAIT, || pump(&mut plugin, &counters), |hst| !hst.children().is_empty()));
    drop(plugin);
    assert!(host.wait(WAIT, || {}, |hst| hst.children().is_empty()), "child window survived plugin destruction");
    println!("EH-13 CLAP GUI: plugin destroyed with the editor open; child window removed");
}
