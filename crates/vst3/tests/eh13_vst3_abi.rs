//! EH-01/08/09/10/13 at the VST3 ABI: the built module is loaded with
//! `dlopen`, its factory is obtained from the exported `GetPluginFactory`,
//! and the processor and controller are driven through their COM
//! interfaces by a small host written in this file.
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![allow(non_snake_case)]

use eh_core::edit::{EditModel, RecordingSink};
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use eh_core::state::PluginState;
use event_horizon_vst3::{CONTROLLER_CID, PROCESSOR_CID, SUBCATEGORIES};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper, Interface};

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

const FS: f64 = 48_000.0;

// ---- Host-side objects ------------------------------------------------------

/// In-memory `IBStream`.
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
        // SAFETY: the plugin passes a buffer of at least `numBytes` bytes.
        unsafe { std::ptr::copy_nonoverlapping(data[self.pos.get()..].as_ptr(), buffer as *mut u8, n) };
        self.pos.set(self.pos.get() + n);
        if !numBytesRead.is_null() {
            // SAFETY: checked for null.
            unsafe { *numBytesRead = n as int32 };
        }
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, numBytes: int32, numBytesWritten: *mut int32) -> tresult {
        let n = numBytes.max(0) as usize;
        // SAFETY: the plugin passes a buffer of `numBytes` readable bytes.
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n) };
        self.data.borrow_mut().extend_from_slice(src);
        if !numBytesWritten.is_null() {
            // SAFETY: checked for null.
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

fn stream(bytes: &[u8]) -> (ComWrapper<MemStream>, ComPtr<IBStream>) {
    let w = ComWrapper::new(MemStream { data: RefCell::new(bytes.to_vec()), pos: Cell::new(0) });
    let p = w.to_com_ptr::<IBStream>().unwrap();
    (w, p)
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
                // SAFETY: the plugin passes valid out-pointers.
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
        // Like rawDAWg: output parameter changes are not accepted.
        std::ptr::null_mut()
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
    unsafe fn performEdit(&self, id: ParamID, valueNormalized: ParamValue) -> tresult {
        self.log.lock().unwrap().push(format!("perform {id} {valueNormalized:.6}"));
        kResultOk
    }
    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.log.lock().unwrap().push(format!("end {id}"));
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        self.log.lock().unwrap().push(format!("restart {flags}"));
        kResultOk
    }
}

// ---- Loading ------------------------------------------------------------------

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) {
        "event_horizon_vst3.dll"
    } else if cfg!(target_os = "macos") {
        "libevent_horizon_vst3.dylib"
    } else {
        "libevent_horizon_vst3.so"
    };
    let path = exe.parent().unwrap().join(name);
    assert!(path.is_file(), "plugin module not found at {}", path.display());
    path
}

struct Module {
    factory: ComPtr<IPluginFactory>,
    _lib: libloading::Library,
}

fn load_module() -> Module {
    // SAFETY: loads this repository's own freshly built VST3 module and
    // calls its documented entry points with the documented signatures.
    unsafe {
        let lib = libloading::Library::new(library_path()).expect("module must load");
        #[cfg(target_os = "linux")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> =
                lib.get(b"ModuleEntry\0").expect("ModuleEntry export");
            // rawDAWg passes NULL here; the module must not depend on the handle.
            assert!(entry(std::ptr::null_mut()));
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ModuleExit\0").expect("ModuleExit export");
        }
        #[cfg(target_os = "windows")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"InitDll\0").expect("InitDll export");
            assert!(entry());
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ExitDll\0").expect("ExitDll export");
        }
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
            lib.get(b"GetPluginFactory\0").expect("GetPluginFactory export");
        let factory = ComPtr::from_raw(get()).expect("factory");
        Module { factory, _lib: lib }
    }
}

fn iid<I: Interface>() -> FIDString {
    std::ptr::from_ref(&I::IID).cast()
}

fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid class and interface IDs and a valid out-pointer.
    let r = unsafe { factory.createInstance(cid.as_ptr(), iid::<I>(), &mut obj) };
    if r != kResultOk {
        return None;
    }
    // SAFETY: on success `obj` is an owned reference to the requested interface.
    unsafe { ComPtr::from_raw(obj as *mut I) }
}

fn cstr(buf: &[c_char]) -> String {
    // SAFETY: the plugin NUL-terminates every fixed string it fills.
    unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap().to_owned()
}

fn wstr(buf: &[TChar]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end]).unwrap()
}

struct Plugin {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: ComPtr<IEditController>,
}

fn instantiate(module: &Module) -> Plugin {
    let component = create::<IComponent>(&module.factory, &PROCESSOR_CID).expect("processor instance");
    let processor = component.cast::<IAudioProcessor>().expect("IAudioProcessor");
    // The host asks the component which controller class to create.
    let mut cid: TUID = [0; 16];
    // SAFETY: valid out-pointer.
    assert_eq!(unsafe { component.getControllerClassId(&mut cid) }, kResultOk);
    assert_eq!(cid, CONTROLLER_CID);
    let controller = create::<IEditController>(&module.factory, &cid).expect("controller instance");
    // SAFETY: plain lifecycle calls with a null host context.
    unsafe {
        assert_eq!(component.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
    }
    Plugin { component, processor, controller }
}

/// The activation sequence rawDAWg uses.
fn activate(p: &Plugin, rate: f64, max_block: i32) -> tresult {
    // SAFETY: valid pointers to locals; documented call order.
    unsafe {
        let (mut i, mut o) = (SpeakerArr::kStereo, SpeakerArr::kStereo);
        if p.processor.setBusArrangements(&mut i, 1, &mut o, 1) != kResultTrue {
            return kResultFalse;
        }
        if p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32) != kResultOk {
            return kResultFalse;
        }
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max_block,
            sampleRate: rate,
        };
        let r = p.processor.setupProcessing(&mut setup);
        if r != kResultOk {
            return r;
        }
        assert_eq!(p.component.activateBus(MediaTypes_::kAudio as i32, BusDirections_::kInput as i32, 0, 1), kResultOk);
        assert_eq!(p.component.activateBus(MediaTypes_::kAudio as i32, BusDirections_::kOutput as i32, 0, 1), kResultOk);
        let r = p.component.setActive(1);
        if r != kResultOk {
            return r;
        }
        // rawDAWg requires exactly kResultOk here.
        assert_eq!(p.processor.setProcessing(1), kResultOk);
        kResultOk
    }
}

fn deactivate(p: &Plugin) {
    // SAFETY: plain lifecycle calls.
    unsafe {
        p.processor.setProcessing(0);
        assert_eq!(p.component.setActive(0), kResultOk);
    }
}

#[derive(Clone, Copy)]
struct Ev {
    at: usize,
    id: ParamId,
    plain: f64,
}

/// Calls `IAudioProcessor::process` once.
fn process_block(
    proc_: &ComPtr<IAudioProcessor>,
    il: &mut [f32],
    ir: &mut [f32],
    ol: *mut f32,
    or: *mut f32,
    changes: Option<&ComPtr<IParameterChanges>>,
) -> tresult {
    let n = il.len();
    let mut in_ptrs = [il.as_mut_ptr(), ir.as_mut_ptr()];
    let mut out_ptrs = [ol, or];
    let mut input =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: in_ptrs.as_mut_ptr() } };
    let mut output =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() } };
    let mut data = ProcessData {
        processMode: ProcessModes_::kRealtime as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: n as i32,
        numInputs: 1,
        numOutputs: 1,
        inputs: &mut input,
        outputs: &mut output,
        inputParameterChanges: changes.map(|c| c.as_ptr()).unwrap_or(std::ptr::null_mut()),
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: std::ptr::null_mut(),
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    };
    // SAFETY: every pointer in `data` refers to a live local for the call.
    unsafe { proc_.process(&mut data) }
}

/// Renders a stream in blocks, delivering each event in the block that
/// contains it as a parameter queue point at its sample offset.
fn run(p: &Plugin, input: &[Vec<f32>; 2], events: &[Ev], blocks: &[usize], in_place: bool) -> [Vec<f32>; 2] {
    let n = input[0].len();
    let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
    let mut pos = 0;
    let mut b = 0;
    let mut next = 0;
    while pos < n {
        let len = blocks[b % blocks.len()].min(n - pos);
        b += 1;
        // One queue per parameter, points in ascending order.
        let mut per_param: Vec<(u32, Vec<(i32, f64)>)> = Vec::new();
        while next < events.len() && events[next].at < pos + len {
            let e = events[next];
            let norm = e.id.desc().to_normalized(e.plain);
            match per_param.iter_mut().find(|(id, _)| *id == e.id.id()) {
                Some((_, pts)) => pts.push(((e.at - pos) as i32, norm)),
                None => per_param.push((e.id.id(), vec![((e.at - pos) as i32, norm)])),
            }
            next += 1;
        }
        let queues: Vec<ComPtr<IParamValueQueue>> = per_param
            .into_iter()
            .map(|(id, points)| ComWrapper::new(Queue { id, points }).to_com_ptr::<IParamValueQueue>().unwrap())
            .collect();
        let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
        let (ol, or) = out.split_at_mut(1);
        let r = if in_place {
            ol[0][pos..pos + len].copy_from_slice(&input[0][pos..pos + len]);
            or[0][pos..pos + len].copy_from_slice(&input[1][pos..pos + len]);
            let (lp, rp) = (ol[0][pos..].as_mut_ptr(), or[0][pos..].as_mut_ptr());
            // SAFETY: in-place processing: input and output are the same buffers.
            let (il, ir) = unsafe { (std::slice::from_raw_parts_mut(lp, len), std::slice::from_raw_parts_mut(rp, len)) };
            process_block(&p.processor, il, ir, lp, rp, Some(&changes))
        } else {
            let (mut il, mut ir) = (input[0][pos..pos + len].to_vec(), input[1][pos..pos + len].to_vec());
            process_block(&p.processor, &mut il, &mut ir, ol[0][pos..].as_mut_ptr(), or[0][pos..].as_mut_ptr(), Some(&changes))
        };
        assert_eq!(r, kResultOk, "process must return kResultOk");
        pos += len;
    }
    out
}

fn reference(values: &ParamValues, input: &[Vec<f32>; 2], events: &[Ev]) -> [Vec<f32>; 2] {
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 4096 }, values).unwrap();
    let mut out = input.clone();
    let mut pos = 0;
    for ev in events.iter().chain(std::iter::once(&Ev { at: input[0].len(), id: ParamId::Mix, plain: f64::NAN })) {
        let (l, r) = out.split_at_mut(1);
        e.process(&mut l[0][pos..ev.at], &mut r[0][pos..ev.at]);
        pos = ev.at;
        if ev.plain.is_finite() {
            e.set_param(ev.id, ev.id.desc().to_normalized(ev.plain));
        }
    }
    out
}

fn test_input(n: usize) -> [Vec<f32>; 2] {
    let shape =
        |seed| eh_core::engine::test_noise(seed, n).iter().enumerate().map(|(i, v)| if i < n / 3 { v * 0.4 } else { 0.0 }).collect();
    [shape(11), shape(12)]
}

fn max_diff(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]) -> f32 {
    let d = |x: &[f32], y: &[f32]| x.iter().zip(y).fold(0.0f32, |m, (p, q)| m.max((p - q).abs()));
    d(&a[0], &b[0]).max(d(&a[1], &b[1]))
}

fn peak(a: &[Vec<f32>; 2]) -> f32 {
    a.iter().flat_map(|c| c.iter()).fold(0.0f32, |m, v| m.max(v.abs()))
}

fn get_state(f: impl FnOnce(*mut IBStream) -> tresult) -> Vec<u8> {
    let (w, p) = stream(&[]);
    assert_eq!(f(p.as_ptr()), kResultOk);
    let bytes = w.data.borrow().clone();
    bytes
}

// ---- Tests ----------------------------------------------------------------------

#[test]
fn factory_exposes_two_stable_classes_with_the_documented_identity() {
    let m = load_module();
    // SAFETY: valid out-pointers to zeroed plain structs.
    unsafe {
        let mut info: PFactoryInfo = std::mem::zeroed();
        assert_eq!(m.factory.getFactoryInfo(&mut info), kResultOk);
        assert_eq!(cstr(&info.vendor), eh_core::VENDOR);
        assert_eq!(m.factory.countClasses(), 2);
        let mut seen = Vec::new();
        for i in 0..2 {
            let mut c: PClassInfo = std::mem::zeroed();
            assert_eq!(m.factory.getClassInfo(i, &mut c), kResultOk);
            assert_eq!(cstr(&c.name), "Event Horizon");
            seen.push((c.cid, cstr(&c.category)));
        }
        assert_eq!(seen[0], (PROCESSOR_CID, "Audio Module Class".to_owned()));
        assert_eq!(seen[1], (CONTROLLER_CID, "Component Controller Class".to_owned()));
        let mut c: PClassInfo = std::mem::zeroed();
        assert_ne!(m.factory.getClassInfo(2, &mut c), kResultOk);

        let f2 = m.factory.cast::<IPluginFactory2>().expect("IPluginFactory2");
        let mut c2: PClassInfo2 = std::mem::zeroed();
        assert_eq!(f2.getClassInfo2(0, &mut c2), kResultOk);
        assert_eq!(cstr(&c2.subCategories), SUBCATEGORIES);
        assert_eq!(cstr(&c2.subCategories), "Fx|Reverb");
        assert_eq!(cstr(&c2.vendor), eh_core::VENDOR);
        assert_eq!(cstr(&c2.version), eh_core::VERSION);
    }
    // The IDs are fixed, distinct, and not from rawDAWg's own ID scheme
    // (which starts every class ID with 0x7A57D4A6).
    assert_ne!(PROCESSOR_CID, CONTROLLER_CID);
    let first_word = |t: &TUID| u32::from_be_bytes([t[0] as u8, t[1] as u8, t[2] as u8, t[3] as u8]);
    let le_word = |t: &TUID| u32::from_le_bytes([t[0] as u8, t[1] as u8, t[2] as u8, t[3] as u8]);
    for cid in [&PROCESSOR_CID, &CONTROLLER_CID] {
        assert_ne!(first_word(cid), 0x7A57_D4A6);
        assert_ne!(le_word(cid), 0x7A57_D4A6);
    }
    assert_eq!(PROCESSOR_CID, vst3::uid(0x00414361, 0x6AAF28E0, 0xB1A796E7, 0x250F1D1B));
    assert_eq!(CONTROLLER_CID, vst3::uid(0x637F70B6, 0x675F1420, 0x4F65D500, 0xEEF03D78));
    // An unknown class is refused.
    let unknown: TUID = [0x55; 16];
    assert!(create::<IComponent>(&m.factory, &unknown).is_none());
}

#[test]
fn buses_are_one_stereo_pair_and_other_layouts_are_refused() {
    let m = load_module();
    let p = instantiate(&m);
    // SAFETY: valid pointers to locals.
    unsafe {
        assert_eq!(p.component.getBusCount(MediaTypes_::kAudio as i32, BusDirections_::kInput as i32), 1);
        assert_eq!(p.component.getBusCount(MediaTypes_::kAudio as i32, BusDirections_::kOutput as i32), 1);
        assert_eq!(p.component.getBusCount(MediaTypes_::kEvent as i32, BusDirections_::kInput as i32), 0);
        for dir in [BusDirections_::kInput, BusDirections_::kOutput] {
            let mut bus: BusInfo = std::mem::zeroed();
            assert_eq!(p.component.getBusInfo(MediaTypes_::kAudio as i32, dir as i32, 0, &mut bus), kResultOk);
            assert_eq!(bus.channelCount, 2);
            assert_eq!(bus.busType, BusTypes_::kMain as i32);
            assert_ne!(bus.flags & BusInfo_::BusFlags_::kDefaultActive as u32, 0);
            assert_ne!(p.component.getBusInfo(MediaTypes_::kAudio as i32, dir as i32, 1, &mut bus), kResultOk);
            let mut arr: SpeakerArrangement = 0;
            assert_eq!(p.processor.getBusArrangement(dir as i32, 0, &mut arr), kResultOk);
            assert_eq!(arr, SpeakerArr::kStereo);
        }
        let try_layout = |i: SpeakerArrangement, o: SpeakerArrangement| {
            let (mut i, mut o) = (i, o);
            p.processor.setBusArrangements(&mut i, 1, &mut o, 1)
        };
        assert_eq!(try_layout(SpeakerArr::kStereo, SpeakerArr::kStereo), kResultTrue);
        assert_eq!(try_layout(SpeakerArr::kMono, SpeakerArr::kStereo), kResultFalse);
        assert_eq!(try_layout(SpeakerArr::kStereo, SpeakerArr::kMono), kResultFalse);
        assert_eq!(try_layout(SpeakerArr::k51, SpeakerArr::k51), kResultFalse);
        let mut two = [SpeakerArr::kStereo, SpeakerArr::kStereo];
        let mut one = [SpeakerArr::kStereo];
        assert_eq!(
            p.processor.setBusArrangements(two.as_mut_ptr(), 2, one.as_mut_ptr(), 1),
            kResultFalse,
            "a side-chain bus must be refused"
        );

        assert_eq!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32), kResultTrue);
        assert_eq!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample64 as i32), kResultFalse);
        let mut setup64 = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample64 as i32,
            maxSamplesPerBlock: 512,
            sampleRate: 48_000.0,
        };
        assert_eq!(p.processor.setupProcessing(&mut setup64), kResultFalse, "64-bit processing must be refused, not misprocessed");
        assert_eq!(p.processor.getLatencySamples(), 0);
    }
    for rate in [500.0, 1_000_000.0, 0.0] {
        assert_ne!(activate(&p, rate, 512), kResultOk, "sample rate {rate} was accepted");
    }
    for rate in [8_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0, 384_000.0] {
        assert_eq!(activate(&p, rate, 8192), kResultOk, "sample rate {rate}");
        deactivate(&p);
    }
}

#[test]
fn controller_parameters_match_the_schema() {
    let m = load_module();
    let p = instantiate(&m);
    // SAFETY: valid pointers to locals.
    unsafe {
        assert_eq!(p.controller.getParameterCount() as usize, PARAM_COUNT);
        let mut bypass = 0;
        for (i, d) in DESCRIPTORS.iter().enumerate() {
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(p.controller.getParameterInfo(i as i32, &mut info), kResultOk);
            assert_eq!(info.id, d.id.id(), "{}", d.key);
            assert_eq!(wstr(&info.title), d.label);
            assert_eq!(info.stepCount as u32, d.step_count(), "{}", d.key);
            assert!((info.defaultNormalizedValue - d.default_normalized()).abs() < 1e-12);
            assert_ne!(info.flags & ParameterInfo_::ParameterFlags_::kCanAutomate as i32, 0, "{}", d.key);
            if info.flags & ParameterInfo_::ParameterFlags_::kIsBypass as i32 != 0 {
                bypass += 1;
                assert_eq!(d.id, ParamId::Bypass);
            }
            assert!((p.controller.getParamNormalized(info.id) - d.default_normalized()).abs() < 1e-12);
            assert!((p.controller.normalizedParamToPlain(info.id, d.default_normalized()) - d.default).abs() < 1e-9);
            assert!((p.controller.plainParamToNormalized(info.id, d.default) - d.default_normalized()).abs() < 1e-12);
            let mut text: String128 = [0; 128];
            assert_eq!(p.controller.getParamStringByValue(info.id, d.default_normalized(), &mut text), kResultOk);
            assert_eq!(wstr(&text), d.format_plain(d.default), "{}", d.key);
            let mut back = -1.0;
            assert_eq!(p.controller.getParamValueByString(info.id, text.as_mut_ptr(), &mut back), kResultOk, "{}", d.key);
            assert!((back - d.default_normalized()).abs() < 0.01, "{} {back}", d.key);
        }
        assert_eq!(bypass, 1);
        let mut info: ParameterInfo = std::mem::zeroed();
        assert_ne!(p.controller.getParameterInfo(PARAM_COUNT as i32, &mut info), kResultOk);
        assert_ne!(p.controller.getParameterInfo(-1, &mut info), kResultOk);
        // Host-side changes are sanitized like everywhere else.
        assert_eq!(p.controller.setParamNormalized(ParamId::Mode.id(), 0.52), kResultOk);
        assert!((p.controller.getParamNormalized(ParamId::Mode.id()) - 5.0 / 9.0).abs() < 1e-12);
        assert_ne!(p.controller.setParamNormalized(ParamId::Decay.id(), f64::NAN), kResultOk);
        assert_ne!(p.controller.setParamNormalized(9999, 0.5), kResultOk);
    }
}

#[test]
fn audio_and_sample_accurate_automation_match_the_engine_for_any_block_size() {
    let m = load_module();
    let input = test_input(48_000);
    let events = [
        Ev { at: 100, id: ParamId::Decay, plain: 3.0 },
        Ev { at: 4_096, id: ParamId::Mode, plain: 2.0 },
        Ev { at: 4_097, id: ParamId::Shimmer, plain: 70.0 },
        Ev { at: 12_345, id: ParamId::Freeze, plain: 1.0 },
        Ev { at: 20_000, id: ParamId::Mix, plain: 0.0 },
        Ev { at: 20_050, id: ParamId::Decay, plain: 9.0 },
        Ev { at: 30_001, id: ParamId::Mix, plain: 80.0 },
        Ev { at: 40_000, id: ParamId::Freeze, plain: 0.0 },
    ];
    let expected = reference(&ParamValues::default(), &input, &events);
    assert!(peak(&expected) > 0.01);
    for (blocks, in_place) in [(&[256usize][..], false), (&[256], true), (&[1], false), (&[17], true), (&[64, 1024, 3, 511], false)] {
        let p = instantiate(&m);
        assert_eq!(activate(&p, FS, 1024), kResultOk);
        let out = run(&p, &input, &events, blocks, in_place);
        let diff = max_diff(&out, &expected);
        println!("EH-13 VST3 blocks {blocks:?} in_place={in_place}: max abs difference to the engine reference {diff:e}");
        assert!(diff <= 1.0e-5, "blocks {blocks:?} in_place={in_place}: {diff}");
        deactivate(&p);
    }
}

#[test]
fn tail_follows_decay_and_freeze() {
    let m = load_module();
    let p = instantiate(&m);
    // SAFETY: plain query.
    let before_activation = unsafe { p.processor.getTailSamples() };
    assert!(
        before_activation > 48_000 && before_activation != kInfiniteTail,
        "hosts that ask before activation must get the real estimate, got {before_activation}"
    );
    assert_eq!(activate(&p, FS, 512), kResultOk);
    // SAFETY: plain query.
    let tail = || unsafe { p.processor.getTailSamples() };
    let finite = tail();
    assert!(finite > 48_000 && finite < 60 * 48_000, "default tail {finite}");
    assert_ne!(finite, kInfiniteTail);
    let input = test_input(24_000);
    run(&p, &input, &[Ev { at: 5_000, id: ParamId::Freeze, plain: 1.0 }], &[512], false);
    assert_eq!(tail(), kInfiniteTail, "frozen: the tail is infinite");
    let silence = [vec![0.0f32; 48_000 * 8], vec![0.0f32; 48_000 * 8]];
    let out = run(&p, &silence, &[], &[512], false);
    let n = out[0].len();
    assert!(peak(&[out[0][n - 48_000..].to_vec(), out[1][n - 48_000..].to_vec()]) > 1.0e-4, "held layer is silent");
    run(&p, &[vec![0.0; 9_600], vec![0.0; 9_600]], &[Ev { at: 10, id: ParamId::Freeze, plain: 0.0 }], &[512], false);
    assert_ne!(tail(), kInfiniteTail, "released: the tail is finite again");
    deactivate(&p);
}

#[test]
fn bypass_parameter_crossfades_to_exact_dry() {
    let m = load_module();
    let p = instantiate(&m);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let noise = eh_core::engine::test_noise(3, 48_000);
    let input = [noise.clone(), noise.iter().map(|v| -v).collect()];
    let out = run(&p, &input, &[Ev { at: 12_000, id: ParamId::Bypass, plain: 1.0 }], &[256], false);
    assert_ne!(out[0][6_000], input[0][6_000]);
    for i in 14_000..48_000 {
        assert_eq!((out[0][i], out[1][i]), (input[0][i], input[1][i]), "sample {i} is not dry while bypassed");
    }
    deactivate(&p);
}

#[test]
fn component_and_controller_state_use_the_canonical_document() {
    let m = load_module();
    let a = instantiate(&m);
    assert_eq!(activate(&a, FS, 512), kResultOk);
    let events = [
        Ev { at: 0, id: ParamId::Mode, plain: 9.0 },
        Ev { at: 1, id: ParamId::Decay, plain: 33.0 },
        Ev { at: 2, id: ParamId::Seed, plain: 4242.0 },
        Ev { at: 3, id: ParamId::Root, plain: 45.0 },
        Ev { at: 4, id: ParamId::Mix, plain: 100.0 },
    ];
    run(&a, &test_input(4_800), &events, &[512], false);
    deactivate(&a);
    // SAFETY: the stream pointers are valid for each call.
    let component_state = get_state(|s| unsafe { a.component.getState(s) });
    let parsed = PluginState::from_bytes(&component_state).expect("component state is the canonical document");
    assert_eq!(parsed.params.plain(ParamId::Seed), 4242.0);
    assert_eq!(parsed.params.plain(ParamId::Mode), 9.0);
    assert!(component_state.len() < 32 * 1024);

    // The host hands the component state to the controller (rawDAWg order).
    let b = instantiate(&m);
    // SAFETY: the stream pointers are valid for each call.
    unsafe {
        let (_w, s) = stream(&component_state);
        assert_eq!(b.component.setState(s.as_ptr()), kResultOk);
        let (_w, s) = stream(&component_state);
        assert_eq!(b.controller.setComponentState(s.as_ptr()), kResultOk);
        for d in DESCRIPTORS.iter() {
            assert!((b.controller.getParamNormalized(d.id.id()) - parsed.params.get(d.id)).abs() < 1e-12, "{}", d.key);
        }
    }
    // Controller-owned data round-trips through the controller state.
    let mut model = EditModel::new(parsed.clone());
    model.capture_all_corners();
    model.set_lock(ParamId::Decay, true);
    model.set_mutation_seed(777);
    let mut sink = RecordingSink::default();
    model.set_mutation_intensity(0.5);
    model.mutate(&mut sink);
    let mut controller_doc = model.state().clone();
    controller_doc.params = ParamValues::default(); // must be ignored in favour of the component's values
                                                    // SAFETY: the stream pointers are valid for each call.
    let saved = unsafe {
        let (_w, s) = stream(&controller_doc.to_bytes());
        assert_eq!(b.controller.setState(s.as_ptr()), kResultOk);
        get_state(|s| b.controller.getState(s))
    };
    let back = PluginState::from_bytes(&saved).unwrap();
    assert_eq!(back.locks, controller_doc.locks);
    assert_eq!(back.corners, controller_doc.corners);
    assert_eq!((back.mutation_seed, back.mutation_counter), (777, 1));
    assert_eq!(back.params, parsed.params, "controller state must not override the component's parameter values");

    // The restored component renders exactly what the engine renders.
    let input = test_input(24_000);
    assert_eq!(activate(&b, FS, 512), kResultOk);
    let out = run(&b, &input, &[], &[512], false);
    assert!(max_diff(&out, &reference(&parsed.params, &input, &[])) <= 1.0e-5);
    deactivate(&b);

    // Malformed, wrong-type and wrong-version documents are refused by both
    // halves and change nothing.
    let text = String::from_utf8(component_state.clone()).unwrap();
    let rejects: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"junk".to_vec(),
        text.replace("\"version\": 1", "\"version\": 3").into_bytes(),
        text.replace("event-horizon-state", "event-horizon-preset").into_bytes(),
        text.replace(eh_core::CLAP_ID, "com.other.plugin").into_bytes(),
        component_state[..component_state.len() / 2].to_vec(),
        vec![b' '; eh_core::state::MAX_STATE_BYTES + 100],
    ];
    for (i, r) in rejects.iter().enumerate() {
        // SAFETY: the stream pointers are valid for each call.
        unsafe {
            let (_w, s) = stream(r);
            assert_ne!(b.component.setState(s.as_ptr()), kResultOk, "component accepted malformed state {i}");
            let (_w, s) = stream(r);
            assert_ne!(b.controller.setComponentState(s.as_ptr()), kResultOk, "controller accepted malformed component state {i}");
            let (_w, s) = stream(r);
            assert_ne!(b.controller.setState(s.as_ptr()), kResultOk, "controller accepted malformed state {i}");
            assert_eq!(get_state(|s| b.component.getState(s)), component_state, "malformed state {i} changed the component");
            assert_eq!(get_state(|s| b.controller.getState(s)), saved, "malformed state {i} changed the controller");
        }
    }
}

#[test]
fn saved_freeze_reopens_armed_and_state_loaded_while_active_applies() {
    let m = load_module();
    let frozen = PluginState {
        params: ParamValues::default().with(ParamId::Freeze, 1.0).with(ParamId::Spectral, 100.0).with(ParamId::Mix, 100.0),
        ..Default::default()
    };
    let p = instantiate(&m);
    // SAFETY: the stream pointer is valid for the call.
    unsafe {
        let (_w, s) = stream(&frozen.to_bytes());
        assert_eq!(p.component.setState(s.as_ptr()), kResultOk);
    }
    assert_eq!(activate(&p, FS, 512), kResultOk);
    // SAFETY: plain query.
    assert_eq!(unsafe { p.processor.getTailSamples() }, kInfiniteTail, "armed: tail is infinite");
    let silence = [vec![0.0f32; 48_000], vec![0.0f32; 48_000]];
    assert_eq!(peak(&run(&p, &silence, &[], &[512], false)), 0.0, "armed freeze made sound from silence");
    run(&p, &test_input(48_000), &[], &[512], false);
    let held = run(&p, &[vec![0.0f32; 96_000 * 4], vec![0.0f32; 96_000 * 4]], &[], &[512], false);
    let n = held[0].len();
    assert!(peak(&[held[0][n - 48_000..].to_vec(), held[1][n - 48_000..].to_vec()]) > 1.0e-4, "armed freeze did not hold the first sound");

    // A different state restored while active reaches the running engine.
    let dry = PluginState { params: ParamValues::default().with(ParamId::Mix, 0.0), ..Default::default() };
    // SAFETY: the stream pointer is valid for the call.
    unsafe {
        let (_w, s) = stream(&dry.to_bytes());
        assert_eq!(p.component.setState(s.as_ptr()), kResultOk);
    }
    let noise = eh_core::engine::test_noise(8, 24_000);
    let input = [noise.clone(), noise];
    let out = run(&p, &input, &[], &[256], false);
    for i in 12_000..24_000 {
        assert_eq!(out[0][i], input[0][i], "restored Mix 0 did not reach the engine");
    }
    deactivate(&p);
}

#[test]
fn editor_edits_become_host_gestures_and_telemetry_needs_the_connection() {
    use event_horizon_vst3::{editor_port, Controller, Processor};
    // The same classes, constructed in this binary so the test can reach
    // the editor port.
    let controller_obj = ComWrapper::new(Controller::new());
    let controller = controller_obj.to_com_ptr::<IEditController>().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let handler = ComWrapper::new(Handler { log: log.clone() }).to_com_ptr::<IComponentHandler>().unwrap();
    // SAFETY: valid handler pointer.
    assert_eq!(unsafe { controller.setComponentHandler(handler.as_ptr()) }, kResultOk);
    let port = editor_port(controller_obj.shared());

    port.begin(ParamId::Decay);
    port.set(ParamId::Decay, 0.25);
    port.set(ParamId::Decay, 0.75);
    port.end(ParamId::Decay);
    let id = ParamId::Decay.id();
    // Nothing reaches the host while the editor is still inside its frame
    // (it holds its model lock there); the frame's end delivers everything.
    assert!(log.lock().unwrap().is_empty(), "the host was called from inside the editor's frame");
    port.frame_done();
    assert_eq!(
        *log.lock().unwrap(),
        vec![format!("begin {id}"), format!("perform {id} 0.250000"), format!("perform {id} 0.750000"), format!("end {id}")],
        "the host must see beginEdit / performEdit / endEdit in order"
    );
    // The controller's own value follows at once.
    // SAFETY: plain query.
    assert_eq!(unsafe { controller.getParamNormalized(id) }, 0.75);

    // Host automation is not echoed back as an edit.
    log.lock().unwrap().clear();
    // SAFETY: plain call.
    assert_eq!(unsafe { controller.setParamNormalized(ParamId::Mix.id(), 0.9) }, kResultOk);
    assert_eq!(port.param(ParamId::Mix), 0.9);
    assert!(log.lock().unwrap().is_empty(), "host automation was echoed back to the host");

    // No connection: the editor is told there is no telemetry.
    assert!(port.meter().is_none(), "meter data without a processor link would be invented");

    // Connect the two halves the way a host does.
    let processor_obj = ComWrapper::new(Processor::new());
    let component = processor_obj.to_com_ptr::<IComponent>().unwrap();
    let processor = processor_obj.to_com_ptr::<IAudioProcessor>().unwrap();
    let pc = processor_obj.to_com_ptr::<IConnectionPoint>().unwrap();
    let cc = controller_obj.to_com_ptr::<IConnectionPoint>().unwrap();
    // SAFETY: valid connection points.
    unsafe {
        assert_eq!(pc.connect(cc.as_ptr()), kResultOk);
        assert_eq!(cc.connect(pc.as_ptr()), kResultOk);
    }
    let (_, seq0) = port.meter().expect("linked: telemetry available");
    let plugin = Plugin { component, processor, controller: controller.clone() };
    assert_eq!(activate(&plugin, FS, 512), kResultOk);
    let noise = eh_core::engine::test_noise(5, 4_800);
    run(&plugin, &[noise.clone(), noise], &[Ev { at: 0, id: ParamId::Mix, plain: 100.0 }], &[512], false);
    let (meter, seq1) = port.meter().unwrap();
    assert!(seq1 > seq0, "the processor did not publish");
    assert!(meter.peak_l > 0.0 && meter.peak_l <= 1.0, "peak {}", meter.peak_l);
    deactivate(&plugin);

    // A second controller is not linked to this processor.
    let other = ComWrapper::new(Controller::new());
    assert!(editor_port(other.shared()).meter().is_none(), "telemetry leaked to another instance");
    // SAFETY: valid connection points.
    unsafe { cc.disconnect(pc.as_ptr()) };
    assert!(port.meter().is_none(), "telemetry survived the disconnect");
}

#[test]
fn processing_does_not_allocate_and_overloaded_automation_keeps_final_values() {
    use event_horizon_vst3::Processor;
    let obj = ComWrapper::new(Processor::new());
    let plugin = Plugin {
        component: obj.to_com_ptr::<IComponent>().unwrap(),
        processor: obj.to_com_ptr::<IAudioProcessor>().unwrap(),
        controller: ComWrapper::new(event_horizon_vst3::Controller::new()).to_com_ptr::<IEditController>().unwrap(),
    };
    assert_eq!(activate(&plugin, FS, 1024), kResultOk);
    let n = 1024;
    let noise = eh_core::engine::test_noise(1, n);
    let (mut il, mut ir) = (noise.clone(), noise);
    let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);

    let maxed = [
        (ParamId::GrainAmount, 100.0),
        (ParamId::Shimmer, 100.0),
        (ParamId::Resonance, 100.0),
        (ParamId::Gravity, 100.0),
        (ParamId::TimeWarp, 100.0),
        (ParamId::Chaos, 100.0),
        (ParamId::Density, 100.0),
    ];
    let queue =
        |id: ParamId, points: Vec<(i32, f64)>| ComWrapper::new(Queue { id: id.id(), points }).to_com_ptr::<IParamValueQueue>().unwrap();
    let first = ComWrapper::new(Changes {
        queues: maxed.iter().map(|(id, plain)| queue(*id, vec![(0, id.desc().to_normalized(*plain))])).collect(),
    })
    .to_com_ptr::<IParameterChanges>()
    .unwrap();
    let switching: Vec<ComPtr<IParameterChanges>> = (0..10)
        .map(|k| {
            ComWrapper::new(Changes {
                queues: vec![queue(ParamId::Mode, vec![(17, k as f64 / 9.0)]), queue(ParamId::Freeze, vec![(300, (k % 2) as f64)])],
            })
            .to_com_ptr::<IParameterChanges>()
            .unwrap()
        })
        .collect();

    let mut total = alloc_guard::HeapUse::NONE;
    for block in 0..200 {
        let changes = if block == 0 {
            Some(&first)
        } else if block % 20 == 5 {
            Some(&switching[block / 20])
        } else {
            None
        };
        let (r, heap) =
            alloc_guard::guarded(|| process_block(&plugin.processor, &mut il, &mut ir, ol.as_mut_ptr(), or.as_mut_ptr(), changes));
        assert_eq!(r, kResultOk);
        total = alloc_guard::HeapUse { allocs: total.allocs + heap.allocs, frees: total.frees + heap.frees };
    }
    assert_eq!(total, alloc_guard::HeapUse::NONE, "process allocated or freed on the audio thread");
    assert!(ol.iter().any(|v| *v != 0.0));

    // Far more points than the plugin buffers: the final value of every
    // parameter still lands, and the overload is counted, not hidden.
    assert_eq!(obj.automation_overflows(), 0);
    let flood: Vec<(i32, f64)> = (0..6000).map(|k| ((k % 1024) as i32, (k % 100) as f64 / 100.0)).collect();
    let mut sorted = flood.clone();
    sorted.sort_by_key(|p| p.0);
    let last_decay = 0.123;
    let changes = ComWrapper::new(Changes { queues: vec![queue(ParamId::Size, sorted), queue(ParamId::Decay, vec![(1023, last_decay)])] })
        .to_com_ptr::<IParameterChanges>()
        .unwrap();
    assert_eq!(process_block(&plugin.processor, &mut il, &mut ir, ol.as_mut_ptr(), or.as_mut_ptr(), Some(&changes)), kResultOk);
    assert_eq!(obj.automation_overflows(), 1, "an overloaded block must be counted");
    // SAFETY: the stream pointer is valid for the call.
    let state = PluginState::from_bytes(&get_state(|s| unsafe { plugin.component.getState(s) })).unwrap();
    assert!((state.params.get(ParamId::Decay) - last_decay).abs() < 1e-12, "final value of an overflowed block was lost");
    deactivate(&plugin);
}

#[test]
fn process_tolerates_parameter_only_and_odd_calls() {
    let m = load_module();
    let p = instantiate(&m);
    assert_eq!(activate(&p, FS, 512), kResultOk);
    // A flush-style call: no audio buffers, only parameter changes.
    let q = ComWrapper::new(Queue { id: ParamId::Decay.id(), points: vec![(0, 0.9)] }).to_com_ptr::<IParamValueQueue>().unwrap();
    let changes = ComWrapper::new(Changes { queues: vec![q] }).to_com_ptr::<IParameterChanges>().unwrap();
    let mut data = ProcessData {
        processMode: 0,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: 0,
        numInputs: 0,
        numOutputs: 0,
        inputs: std::ptr::null_mut(),
        outputs: std::ptr::null_mut(),
        inputParameterChanges: changes.as_ptr(),
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: std::ptr::null_mut(),
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    };
    // SAFETY: `data` is valid for the call; null buffers are allowed with zero samples.
    unsafe {
        assert_eq!(p.processor.process(&mut data), kResultOk);
        let state = PluginState::from_bytes(&get_state(|s| p.component.getState(s))).unwrap();
        assert!((state.params.get(ParamId::Decay) - 0.9).abs() < 1e-12, "parameter-only process call was ignored");
        // 64-bit data is refused explicitly.
        data.symbolicSampleSize = SymbolicSampleSizes_::kSample64 as i32;
        assert_ne!(p.processor.process(&mut data), kResultOk);
        assert_ne!(p.processor.process(std::ptr::null_mut()), kResultOk);
    }
    deactivate(&p);
    // Processing while inactive is a harmless no-op.
    let (mut il, mut ir) = (vec![0.5f32; 64], vec![0.5f32; 64]);
    let (mut ol, mut or) = (vec![0.0f32; 64], vec![0.0f32; 64]);
    assert_eq!(process_block(&p.processor, &mut il, &mut ir, ol.as_mut_ptr(), or.as_mut_ptr(), None), kResultOk);
}
