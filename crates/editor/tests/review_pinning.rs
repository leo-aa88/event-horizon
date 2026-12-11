//! Regression test for the review of 2026-12-11 (label P1): the Linux
//! `RTLD_NODELETE` pinning in `window.rs` must not pin libraries the host
//! loads while the editor merely exists.
//! Needs an X display; run with `LIBGL_ALWAYS_SOFTWARE=1` under WSL.
#![cfg(target_os = "linux")]

use eh_core::edit::EditModel;
use eh_core::params::ParamValues;
use eh_editor::{EditorWindow, HostHooks, LoopbackPort, ParentWindow};
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "../../../test-support/host_window.rs"]
mod host_window;
use host_window::HostWindow;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}
const RTLD_LAZY: c_int = 0x0001;
const RTLD_NOLOAD: c_int = 0x0004;

/// `true` if the library is currently mapped in this process.
fn is_loaded(name: &CString) -> bool {
    // SAFETY: RTLD_NOLOAD only looks the library up; the extra reference it
    // returns is released at once.
    unsafe {
        let h = dlopen(name.as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
        if h.is_null() {
            false
        } else {
            dlclose(h);
            true
        }
    }
}

#[test]
fn a_library_the_host_loads_while_the_editor_is_hidden_can_still_be_unloaded() {
    let Some(host) = HostWindow::open(640, 480) else {
        println!("NOT RUN: no display");
        return;
    };
    // An unrelated library standing in for "another plugin the host loads":
    // small glibc helper libraries nobody in this process uses.
    let victim = ["libBrokenLocale.so.1", "libanl.so.1", "libutil.so.1", "libbz2.so.1.0"]
        .iter()
        .map(|n| CString::new(*n).unwrap())
        .find(|n| {
            if is_loaded(n) {
                return false;
            }
            // SAFETY: plain dlopen/dlclose of a system library.
            unsafe {
                let h = dlopen(n.as_ptr(), RTLD_LAZY);
                if h.is_null() {
                    return false;
                }
                dlclose(h);
            }
            true
        })
        .expect("no candidate library available");
    // Control: before any editor exists the library unloads normally.
    assert!(!is_loaded(&victim), "control: {victim:?} should unload when closed");

    let port = Arc::new(LoopbackPort::new(&ParamValues::default(), false));
    let model = Arc::new(Mutex::new(EditModel::default()));
    let hooks = HostHooks { call_main_thread: Some(Box::new(|| {})), request_resize: None, destroyed: None };
    // CLAP order: the window is created hidden (`gui.set_parent`), shown later.
    let window =
        EditorWindow::open(ParentWindow::X11(host.id() as u32), (640, 480), false, None, port, model, hooks).expect("editor window");

    // Meanwhile the host (any thread) loads something of its own ...
    // SAFETY: plain dlopen of a system library.
    let handle = unsafe { dlopen(victim.as_ptr(), RTLD_LAZY) };
    assert!(!handle.is_null());

    window.show().expect("show");
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        window.host_main_thread_callback();
        host.pump_os();
        std::thread::sleep(Duration::from_millis(10));
    }
    // ... and later unloads it again.
    // SAFETY: closing the handle obtained above.
    unsafe { dlclose(handle) };
    let still = is_loaded(&victim);
    println!("P1: {victim:?} still mapped after the host closed its only handle: {still}");
    window.close();
    assert!(!still, "{victim:?} was pinned (RTLD_NODELETE) by the editor although the graphics stack never loaded it");
}
