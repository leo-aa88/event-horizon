//! EH-13 (GUI): the VST3 editor view embedded in a real X11 parent window
//! through `IPlugView`, with a host `IPlugFrame` that offers `IRunLoop`.
//!
//! Needs an X display. Without one the test reports NOT RUN and returns;
//! with `EH_REQUIRE_DISPLAY` set it fails.
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![cfg(target_os = "linux")]
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use vst3::Steinberg::Linux::{IEventHandler, IRunLoop, IRunLoopTrait, ITimerHandler, ITimerHandlerTrait, TimerInterval};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

#[path = "../../../test-support/x11_host.rs"]
mod x11_host;
use x11_host::X11Host;

/// Host frame: accepts resize requests and offers a run loop whose timers
/// the test fires by hand (as a host's UI loop would).
struct Frame {
    timers: RefCell<Vec<ComPtr<ITimerHandler>>>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Class for Frame {
    type Interfaces = (IPlugFrame, IRunLoop);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, _view: *mut IPlugView, _newSize: *mut ViewRect) -> tresult {
        self.log.lock().unwrap().push("resizeView".into());
        kResultOk
    }
}

impl IRunLoopTrait for Frame {
    unsafe fn registerEventHandler(&self, _handler: *mut IEventHandler, _fd: i32) -> tresult {
        kNotImplemented
    }
    unsafe fn unregisterEventHandler(&self, _handler: *mut IEventHandler) -> tresult {
        kNotImplemented
    }
    unsafe fn registerTimer(&self, handler: *mut ITimerHandler, milliseconds: TimerInterval) -> tresult {
        // SAFETY: the plugin passes a valid handler; the host keeps a reference.
        let Some(h) = (unsafe { ComRef::from_raw(handler) }) else { return kInvalidArgument };
        self.timers.borrow_mut().push(h.to_com_ptr());
        self.log.lock().unwrap().push(format!("registerTimer {milliseconds}"));
        kResultOk
    }
    unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
        let before = self.timers.borrow().len();
        self.timers.borrow_mut().retain(|t| t.as_ptr() != handler);
        self.log.lock().unwrap().push("unregisterTimer".into());
        if self.timers.borrow().len() < before {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

struct Handler {
    log: Arc<Mutex<Vec<String>>>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.log.lock().unwrap().push(format!("begin {id}"));
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, _valueNormalized: ParamValue) -> tresult {
        self.log.lock().unwrap().push(format!("perform {id}"));
        kResultOk
    }
    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.log.lock().unwrap().push(format!("end {id}"));
        kResultOk
    }
    unsafe fn restartComponent(&self, _flags: int32) -> tresult {
        kResultOk
    }
}

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().join("libevent_horizon_vst3.so");
    assert!(path.is_file(), "plugin module not found at {}", path.display());
    path
}

const WAIT: Duration = Duration::from_secs(8);
const X11: &[u8] = b"X11EmbedWindowID\0";

#[test]
fn view_embeds_resizes_and_tears_down_in_an_x11_parent() {
    let Some(host) = X11Host::open(640, 480) else {
        println!("NOT RUN: no X display available (set EH_REQUIRE_DISPLAY to make this a failure)");
        return;
    };
    // SAFETY: loads this repository's own freshly built VST3 module and
    // calls its documented entry points.
    let (lib, factory) = unsafe {
        let lib = libloading::Library::new(library_path()).expect("module must load");
        let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> = lib.get(b"ModuleEntry\0").unwrap();
        assert!(entry(std::ptr::null_mut()));
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> = lib.get(b"GetPluginFactory\0").unwrap();
        let factory = ComPtr::from_raw(get()).expect("factory");
        (lib, factory)
    };
    let mut obj: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid IDs and out-pointer; on success `obj` is an owned reference.
    let controller = unsafe {
        let iid = std::ptr::from_ref(&IEditController::IID).cast();
        assert_eq!(factory.createInstance(event_horizon_vst3::CONTROLLER_CID.as_ptr(), iid, &mut obj), kResultOk);
        ComPtr::from_raw(obj as *mut IEditController).unwrap()
    };
    let log = Arc::new(Mutex::new(Vec::new()));
    let handler = ComWrapper::new(Handler { log: log.clone() }).to_com_ptr::<IComponentHandler>().unwrap();
    let frame_obj = ComWrapper::new(Frame { timers: RefCell::new(Vec::new()), log: log.clone() });
    let frame = frame_obj.to_com_ptr::<IPlugFrame>().unwrap();
    // The host's UI loop: fire every registered timer.
    let pump = || {
        let timers: Vec<ComPtr<ITimerHandler>> = frame_obj.timers.borrow().clone();
        for t in timers {
            // SAFETY: valid timer handlers registered by the plugin.
            unsafe { t.onTimer() };
        }
    };

    // SAFETY: all calls follow the IPlugView contract with valid pointers.
    unsafe {
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
        assert!(controller.createView(c"not-an-editor".as_ptr()).is_null(), "only the editor view exists");

        for round in 0..3 {
            let view = ComPtr::from_raw(controller.createView(c"editor".as_ptr())).expect("createView editor");
            assert_eq!(view.isPlatformTypeSupported(X11.as_ptr().cast()), kResultTrue);
            assert_eq!(view.isPlatformTypeSupported(c"HWND".as_ptr()), kResultFalse);
            assert_eq!(view.isPlatformTypeSupported(c"NSView".as_ptr()), kResultFalse);
            assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
            let mut rect = ViewRect { left: 0, top: 0, right: 0, bottom: 0 };
            assert_eq!(view.getSize(&mut rect), kResultOk);
            assert_eq!((rect.right - rect.left, rect.bottom - rect.top), (640, 480), "initial size");
            assert_eq!(view.canResize(), kResultTrue);
            let mut small = ViewRect { left: 0, top: 0, right: 50, bottom: 50 };
            assert_eq!(view.checkSizeConstraint(&mut small), kResultOk);
            assert_eq!((small.right, small.bottom), (420, 320), "minimum size");

            // Wrong platform type or null parent: refused, nothing created.
            assert_ne!(view.attached(host.window as usize as *mut c_void, c"HWND".as_ptr()), kResultOk);
            assert_ne!(view.attached(std::ptr::null_mut(), X11.as_ptr().cast()), kResultOk);
            assert!(host.children().is_empty());

            assert_eq!(view.attached(host.window as usize as *mut c_void, X11.as_ptr().cast()), kResultOk);
            assert!(log.lock().unwrap().iter().any(|l| l == "registerTimer 30"), "the view did not use the host run loop");
            assert_ne!(view.attached(host.window as usize as *mut c_void, X11.as_ptr().cast()), kResultOk, "double attach must fail");
            let appeared = host.wait(WAIT, &pump, |h| h.children().iter().any(|c| h.is_viewable(*c) && h.size(*c) == Some((640, 480))));
            assert!(appeared, "round {round}: no mapped 640x480 child in the host window");
            let child = host.children()[0];

            host.resize(900, 700);
            let mut bigger = ViewRect { left: 0, top: 0, right: 900, bottom: 700 };
            assert_eq!(view.onSize(&mut bigger), kResultOk);
            assert!(
                host.wait(WAIT, &pump, |h| h.size(child) == Some((900, 700))),
                "round {round}: child did not follow onSize: {:?}",
                host.size(child)
            );
            assert_eq!(view.getSize(&mut rect), kResultOk);
            assert_eq!((rect.right, rect.bottom), (900, 700));

            host.wait(Duration::from_millis(300), &pump, |_| false);
            assert_eq!(view.removed(), kResultOk);
            assert!(log.lock().unwrap().iter().any(|l| l == "unregisterTimer"), "the timer was not unregistered");
            assert!(frame_obj.timers.borrow().is_empty());
            assert!(host.wait(WAIT, &pump, |h| h.children().is_empty()), "round {round}: child window survived removed()");
            assert_eq!(view.setFrame(std::ptr::null_mut()), kResultOk);
            drop(view);
            host.resize(640, 480);
            log.lock().unwrap().clear();
            println!("EH-13 VST3 GUI round {round}: attached, resized to 900x700, removed");
        }

        // Releasing the view while attached closes the editor too.
        let view = ComPtr::from_raw(controller.createView(c"editor".as_ptr())).unwrap();
        assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
        assert_eq!(view.attached(host.window as usize as *mut c_void, X11.as_ptr().cast()), kResultOk);
        assert!(host.wait(WAIT, &pump, |h| !h.children().is_empty()));
        drop(view);
        assert!(host.wait(WAIT, &pump, |h| h.children().is_empty()), "child window survived the release of the view");
        println!("EH-13 VST3 GUI: view released while attached; child window removed");
        assert_eq!(controller.terminate(), kResultOk);
    }
    drop(controller);
    drop(factory);
    drop(lib);
}
