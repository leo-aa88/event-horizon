//! Regression tests for the VST3 defects found by the adversarial review of
//! 2026-12-11 (docs/verification/review-2026-12-11.md). Each test failed
//! before its fix. The labels V1 … V3 are the review's own.
#![allow(clippy::unnecessary_cast)]
#![allow(non_snake_case)]

use eh_core::edit::EditModel;
use eh_core::params::ParamId;
use eh_core::state::PluginState;
use eh_editor::PortSink;
use event_horizon_vst3::{editor_port, Controller, Processor};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::mpsc;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper};

struct MemStream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}
impl Class for MemStream {
    type Interfaces = (IBStream,);
}
impl IBStreamTrait for MemStream {
    unsafe fn read(&self, buffer: *mut c_void, numBytes: int32, numBytesRead: *mut int32) -> tresult {
        let data = self.data.borrow();
        let n = (numBytes.max(0) as usize).min(data.len() - self.pos.get());
        // SAFETY: the host contract gives `numBytes` writable bytes at `buffer`; `n` is at most that and at most what is left.
        unsafe { std::ptr::copy_nonoverlapping(data[self.pos.get()..].as_ptr(), buffer as *mut u8, n) };
        self.pos.set(self.pos.get() + n);
        if !numBytesRead.is_null() {
            // SAFETY: non-null out-pointer supplied by the caller.
            unsafe { *numBytesRead = n as int32 };
        }
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, numBytes: int32, numBytesWritten: *mut int32) -> tresult {
        let n = numBytes.max(0) as usize;
        // SAFETY: the caller gives `numBytes` readable bytes at `buffer`.
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n) };
        self.data.borrow_mut().extend_from_slice(src);
        if !numBytesWritten.is_null() {
            // SAFETY: non-null out-pointer supplied by the caller.
            unsafe { *numBytesWritten = n as int32 };
        }
        kResultOk
    }
    unsafe fn seek(&self, _pos: int64, _mode: int32, _result: *mut int64) -> tresult {
        kNotImplemented
    }
    unsafe fn tell(&self, _pos: *mut int64) -> tresult {
        kNotImplemented
    }
}

fn get_state(f: impl FnOnce(*mut IBStream) -> tresult) -> Vec<u8> {
    let w = ComWrapper::new(MemStream { data: RefCell::new(Vec::new()), pos: Cell::new(0) });
    let p = w.to_com_ptr::<IBStream>().unwrap();
    assert_eq!(f(p.as_ptr()), kResultOk);
    let bytes = w.data.borrow().clone();
    bytes
}

struct Queue {
    id: u32,
    points: Vec<(i32, f64)>,
}
impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.points.len() as int32
    }
    unsafe fn getPoint(&self, index: int32, sampleOffset: *mut int32, value: *mut ParamValue) -> tresult {
        match self.points.get(index as usize) {
            Some((o, v)) => {
                // SAFETY: both out-pointers are valid locals of the plugin.
                unsafe {
                    *sampleOffset = *o;
                    *value = *v;
                }
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addPoint(&self, _sampleOffset: int32, _value: ParamValue, _index: *mut int32) -> tresult {
        kNotImplemented
    }
}

struct Changes {
    queues: Vec<ComPtr<IParamValueQueue>>,
}
impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}
impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.queues.len() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.queues.get(index as usize).map(|q| q.as_ptr()).unwrap_or(std::ptr::null_mut())
    }
    unsafe fn addParameterData(&self, _id: *const ParamID, _index: *mut int32) -> *mut IParamValueQueue {
        std::ptr::null_mut()
    }
}

fn queue(id: ParamId, points: Vec<(i32, f64)>) -> ComPtr<IParamValueQueue> {
    ComWrapper::new(Queue { id: id.id(), points }).to_com_ptr::<IParamValueQueue>().unwrap()
}

struct Plugin {
    obj: ComWrapper<Processor>,
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
}

fn active_processor(max_block: i32) -> Plugin {
    let obj = ComWrapper::new(Processor::new());
    let component = obj.to_com_ptr::<IComponent>().unwrap();
    let processor = obj.to_com_ptr::<IAudioProcessor>().unwrap();
    // SAFETY: documented calls on freshly created, valid interfaces with valid arguments.
    unsafe {
        assert_eq!(component.initialize(std::ptr::null_mut()), kResultOk);
        let (mut i, mut o) = (SpeakerArr::kStereo, SpeakerArr::kStereo);
        assert_eq!(processor.setBusArrangements(&mut i, 1, &mut o, 1), kResultTrue);
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max_block,
            sampleRate: 48_000.0,
        };
        assert_eq!(processor.setupProcessing(&mut setup), kResultOk);
        assert_eq!(component.setActive(1), kResultOk);
        assert_eq!(processor.setProcessing(1), kResultOk);
    }
    Plugin { obj, component, processor }
}

fn state_of(p: &Plugin) -> PluginState {
    // SAFETY: valid component and stream.
    PluginState::from_bytes(&get_state(|s| unsafe { p.component.getState(s) })).unwrap()
}

#[allow(clippy::too_many_arguments)]
fn process_raw(
    p: &Plugin,
    n: i32,
    num_inputs: i32,
    in_ptrs: *mut *mut f32,
    out_ptrs: *mut *mut f32,
    changes: Option<&ComPtr<IParameterChanges>>,
) -> (tresult, u64) {
    let mut input = AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: in_ptrs } };
    let mut output = AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs } };
    let mut data = ProcessData {
        processMode: ProcessModes_::kRealtime as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: n,
        numInputs: num_inputs,
        numOutputs: 1,
        inputs: if num_inputs > 0 { &mut input } else { std::ptr::null_mut() },
        outputs: &mut output,
        inputParameterChanges: changes.map(|c| c.as_ptr()).unwrap_or(std::ptr::null_mut()),
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: std::ptr::null_mut(),
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    };
    // SAFETY: `data` and everything it points to outlive the call.
    let r = unsafe { p.processor.process(&mut data) };
    (r, output.silenceFlags)
}

/// V1: "More than 4096 automation points in one VST3 block: the final value
/// of every parameter is still applied" (ADR 0002). It is not: a parameter
/// whose queue comes after the buffer is full steals the slot that holds the
/// final value of another parameter.
#[test]
fn automation_overflow_keeps_the_final_value_of_every_parameter() {
    let p = active_processor(1024);
    let n = 1024usize;
    let (mut il, mut ir) = (vec![0.0f32; n], vec![0.0f32; n]);
    let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut in_ptrs = [il.as_mut_ptr(), ir.as_mut_ptr()];
    let mut out_ptrs = [ol.as_mut_ptr(), or.as_mut_ptr()];

    // Size: a dense ramp of 5000 points (ascending offsets) ending at 0.9.
    let size_final = 0.9;
    let mut size_points: Vec<(i32, f64)> = (0..5000).map(|k| ((k * 1024 / 5000) as i32, 0.1 + 0.0001 * k as f64)).collect();
    size_points.push((1023, size_final));
    // Three more parameters, one point each, all after the buffer is full.
    let (decay, width, chaos) = (0.123, 0.456, 0.789);
    let changes = ComWrapper::new(Changes {
        queues: vec![
            queue(ParamId::Size, size_points),
            queue(ParamId::Decay, vec![(1023, decay)]),
            queue(ParamId::Width, vec![(1023, width)]),
            queue(ParamId::Chaos, vec![(1023, chaos)]),
        ],
    })
    .to_com_ptr::<IParameterChanges>()
    .unwrap();
    let before = state_of(&p);
    let (r, _) = process_raw(&p, n as i32, 1, in_ptrs.as_mut_ptr(), out_ptrs.as_mut_ptr(), Some(&changes));
    assert_eq!(r, kResultOk);
    assert_eq!(p.obj.automation_overflows(), 1);
    let after = state_of(&p);
    let show = |id: ParamId, want: f64| {
        let got = after.params.get(id);
        println!(
            "V1 {:?}: before {:.6} wanted final {:.6} got {:.6} {}",
            id,
            before.params.get(id),
            want,
            got,
            if (got - want).abs() < 1e-12 { "ok" } else { "LOST" }
        );
        (got - want).abs() < 1e-12
    };
    let ok = [show(ParamId::Size, size_final), show(ParamId::Decay, decay), show(ParamId::Width, width), show(ParamId::Chaos, chaos)];
    assert!(ok.iter().all(|x| *x), "final values lost in an overflowed block: {ok:?}");
}

/// V2: a host that passes no input bus (or null input channel pointers) but
/// a valid output bus gets an untouched output buffer, and the block's
/// parameter changes vanish.
#[test]
fn a_missing_input_bus_is_silence_in_and_keeps_automation() {
    let mut failures = Vec::new();
    for case in ["numInputs = 0", "null input channel array", "null input channel pointer"] {
        let p = active_processor(256);
        let n = 256usize;
        let (mut il, mut ir) = (vec![0.0f32; n], vec![0.0f32; n]);
        // What a host buffer may contain before the plugin writes it.
        let (mut ol, mut or) = (vec![0.77f32; n], vec![-0.77f32; n]);
        let mut in_ptrs: [*mut f32; 2] = [il.as_mut_ptr(), ir.as_mut_ptr()];
        let mut out_ptrs = [ol.as_mut_ptr(), or.as_mut_ptr()];
        let changes =
            ComWrapper::new(Changes { queues: vec![queue(ParamId::Decay, vec![(0, 0.9)])] }).to_com_ptr::<IParameterChanges>().unwrap();
        let (r, flags) = match case {
            "numInputs = 0" => process_raw(&p, n as i32, 0, std::ptr::null_mut(), out_ptrs.as_mut_ptr(), Some(&changes)),
            "null input channel array" => process_raw(&p, n as i32, 1, std::ptr::null_mut(), out_ptrs.as_mut_ptr(), Some(&changes)),
            _ => {
                in_ptrs[1] = std::ptr::null_mut();
                process_raw(&p, n as i32, 1, in_ptrs.as_mut_ptr(), out_ptrs.as_mut_ptr(), Some(&changes))
            }
        };
        let decay = state_of(&p).params.get(ParamId::Decay);
        let untouched = ol.iter().all(|v| *v == 0.77) && or.iter().all(|v| *v == -0.77);
        println!("V2 [{case}]: result {r}, silenceFlags {flags:#b}, output untouched (stale host data) = {untouched}, Decay after the block = {decay:.4} (sent 0.9)");
        assert_eq!(r, kResultOk);
        if untouched && flags != 0b11 {
            failures.push(format!("[{case}] kResultOk, but stale data left in the output and silence not flagged"));
        }
        // No input is silence in, and a fresh instance turns silence into
        // exact silence: nothing of what the host buffer held may survive,
        // neither untouched nor processed as if it were input.
        let peak = ol.iter().chain(or.iter()).fold(0.0f32, |m, v| m.max(v.abs()));
        if peak != 0.0 {
            failures.push(format!("[{case}] the output is not the response to silence (peak {peak})"));
        }
        if (decay - 0.9).abs() > 1e-12 {
            failures.push(format!("[{case}] the block's parameter change was dropped (Decay {decay:.4}, sent 0.9)"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

struct ReentrantHandler {
    controller: RefCell<Option<ComPtr<IEditController>>>,
    done: mpsc::Sender<&'static str>,
}
impl Class for ReentrantHandler {
    type Interfaces = (IComponentHandler,);
}
impl IComponentHandlerTrait for ReentrantHandler {
    unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn performEdit(&self, _id: ParamID, _v: ParamValue) -> tresult {
        kResultOk
    }
    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        // A host that snapshots the controller state for its undo history
        // when a gesture ends.
        let _ = self.done.send("endEdit entered");
        if let Some(c) = self.controller.borrow().as_ref() {
            // SAFETY: valid controller and stream.
            let _ = get_state(|s| unsafe { c.getState(s) });
        }
        let _ = self.done.send("getState returned");
        kResultOk
    }
    unsafe fn restartComponent(&self, _flags: int32) -> tresult {
        kResultOk
    }
}

/// V3: the editor frame holds the edit-model mutex while it calls the host
/// (`EditorUi::draw` locks `model` for the whole frame and calls
/// `port.begin/set/end`; without a run loop the VST3 port calls
/// `IComponentHandler` synchronously). A host that re-enters
/// `IEditController::getState` from `endEdit` dead-locks on that mutex.
#[test]
fn a_host_that_reenters_the_controller_from_end_edit_does_not_deadlock() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let controller_obj = ComWrapper::new(Controller::new());
        let controller = controller_obj.to_com_ptr::<IEditController>().unwrap();
        let handler_obj = ComWrapper::new(ReentrantHandler { controller: RefCell::new(Some(controller.clone())), done: tx.clone() });
        let handler = handler_obj.to_com_ptr::<IComponentHandler>().unwrap();
        // SAFETY: valid handler pointer.
        assert_eq!(unsafe { controller.setComponentHandler(handler.as_ptr()) }, kResultOk);
        let port = editor_port(controller_obj.shared());
        let model: std::sync::Arc<std::sync::Mutex<EditModel>> = controller_obj.shared().model.clone();
        // Exactly what `EditorUi::draw` does for a click on a control.
        let mut guard = model.lock().unwrap();
        guard.set_param("Freeze", ParamId::Freeze, 1.0, &mut PortSink(port.as_ref()));
        drop(guard);
        // The window does this after every frame, with no lock held.
        port.frame_done();
        let _ = tx.send("frame finished");
    });
    let mut seen = Vec::new();
    while let Ok(m) = rx.recv_timeout(std::time::Duration::from_secs(5)) {
        seen.push(m);
        if m == "frame finished" {
            break;
        }
    }
    println!("V3 progress: {seen:?}");
    assert!(seen.contains(&"frame finished"), "editor frame never finished: stuck after {seen:?}");
    assert!(
        seen.contains(&"endEdit entered") && seen.contains(&"getState returned"),
        "the host never got its re-entrant call through: {seen:?}"
    );
}
