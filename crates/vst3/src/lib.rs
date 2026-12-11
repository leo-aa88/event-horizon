//! Event Horizon as a VST3 plugin.
//!
//! Two classes, as VST3 intends: an audio [`Processor`] component and an
//! edit [`Controller`]. They never share mutable state directly:
//!
//! * parameter edits made in the editor go to the host through
//!   `IComponentHandler::beginEdit / performEdit / endEdit`, and reach the
//!   processor as sample-accurate `IParameterChanges`;
//! * the component state and the controller state are the same canonical
//!   document (`eh_core::state`); the processor is authoritative for
//!   parameter values, the controller for locks, morph corners and mutation
//!   settings;
//! * real meter data reaches the editor through a link the two halves set
//!   up over `IConnectionPoint`. If the host does not connect them, the
//!   editor says the meters are unavailable; it never shows invented data.

#![allow(non_snake_case)]
// The generated VST3 bindings use different integer types for the same
// constants on Windows and Linux; casts that are redundant on one platform
// are required on the other.
#![allow(clippy::unnecessary_cast)]

mod util;

use eh_core::edit::EditModel;
use eh_core::engine::{Engine, Meter, PrepareSpec, Tail};
use eh_core::params::{Kind, ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use eh_core::rt::{EditEvent, EditKind, RestoreMailbox, SharedMeter, SharedParams};
use eh_core::state::{PluginState, MAX_STATE_BYTES};
use eh_editor::{EditorWindow, HostHooks, HostPort, ParentWindow};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use util::{copy_cstring, copy_wstring, cstr_eq, read_stream, read_wstring, write_stream, TryCell};
use vst3::Steinberg::Linux::IRunLoopTrait;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{uid, Class, ComPtr, ComRef, ComWrapper};

/// Processor class ID. Generated once (random 128 bits), recorded in
/// `docs/adr/0001-scope-and-architecture.md`. Never change, never reuse.
pub const PROCESSOR_CID: TUID = uid(0x00414361, 0x6AAF28E0, 0xB1A796E7, 0x250F1D1B);
/// Controller class ID. Same rules as [`PROCESSOR_CID`].
pub const CONTROLLER_CID: TUID = uid(0x637F70B6, 0x675F1420, 0x4F65D500, 0xEEF03D78);

/// Sub-categories shown to hosts.
pub const SUBCATEGORIES: &str = "Fx|Reverb";
/// Capacity of the per-block automation point buffer.
const MAX_POINTS: usize = 4096;
/// Period of the UI-thread service timer on Linux, in milliseconds.
const TIMER_MS: u64 = 30;
const LINK_MESSAGE: &str = "EventHorizon.Link";
const LINK_TOKEN: &[u8] = b"token\0";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn param_from_vst(id: ParamID) -> Option<ParamId> {
    ParamId::from_id(id)
}

// ---------------------------------------------------------------------------
// Processor <-> controller telemetry link
// ---------------------------------------------------------------------------

/// What the processor shares with the controller of the same instance.
#[derive(Default)]
pub struct ProcLink {
    pub meter: SharedMeter,
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static LINKS: Mutex<Vec<(u64, Weak<ProcLink>)>> = Mutex::new(Vec::new());

fn register_link(link: &Arc<ProcLink>) -> u64 {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let mut links = lock(&LINKS);
    links.retain(|(_, w)| w.strong_count() > 0);
    links.push((token, Arc::downgrade(link)));
    token
}

fn find_link(token: u64) -> Option<Arc<ProcLink>> {
    lock(&LINKS).iter().find(|(t, _)| *t == token).and_then(|(_, w)| w.upgrade())
}

/// Attribute list that carries one integer.
struct Attributes {
    token: Cell<i64>,
}

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: *const c_char, value: int64) -> tresult {
        // SAFETY: `id` is a NUL-terminated string per the interface contract.
        if unsafe { cstr_eq(id, "token") } {
            self.token.set(value);
            kResultOk
        } else {
            kResultFalse
        }
    }
    unsafe fn getInt(&self, id: *const c_char, value: *mut int64) -> tresult {
        // SAFETY: `id` is a NUL-terminated string per the interface contract.
        if value.is_null() || !unsafe { cstr_eq(id, "token") } {
            return kResultFalse;
        }
        // SAFETY: `value` was checked for null and is a valid out-pointer.
        unsafe { *value = self.token.get() };
        kResultOk
    }
    unsafe fn setFloat(&self, _id: *const c_char, _value: f64) -> tresult {
        kNotImplemented
    }
    unsafe fn getFloat(&self, _id: *const c_char, _value: *mut f64) -> tresult {
        kNotImplemented
    }
    unsafe fn setString(&self, _id: *const c_char, _string: *const TChar) -> tresult {
        kNotImplemented
    }
    unsafe fn getString(&self, _id: *const c_char, _string: *mut TChar, _size: uint32) -> tresult {
        kNotImplemented
    }
    unsafe fn setBinary(&self, _id: *const c_char, _data: *const c_void, _size: uint32) -> tresult {
        kNotImplemented
    }
    unsafe fn getBinary(&self, _id: *const c_char, _data: *mut *const c_void, _size: *mut uint32) -> tresult {
        kNotImplemented
    }
}

/// Plugin-owned message, so linking does not depend on the host providing
/// an `IMessage` factory.
struct LinkMessage {
    id: std::ffi::CString,
    attributes: ComPtr<IAttributeList>,
}

impl Class for LinkMessage {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for LinkMessage {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.as_ptr()
    }
    unsafe fn setMessageID(&self, _id: FIDString) {}
    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_ptr()
    }
}

// ---------------------------------------------------------------------------
// Processor
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Point {
    /// Sample offset, then arrival order: unique, so sorting is stable.
    key: u64,
    id: u8,
    value: f64,
}

struct Audio {
    engine: Option<Engine>,
    points: Box<[Point]>,
    restore_seen: u32,
}

#[derive(Clone, Copy)]
struct Setup {
    sample_rate: f64,
    max_block: usize,
    active: bool,
}

/// The audio component.
pub struct Processor {
    params: SharedParams,
    mailbox: RestoreMailbox,
    audio: TryCell<Audio>,
    setup: Mutex<Setup>,
    link: Arc<ProcLink>,
    token: u64,
    /// Tail in samples as last computed on the audio thread.
    tail: AtomicU32,
    /// Lock-free mirrors of the setup for `getTailSamples`, which a host may
    /// call from any thread.
    is_active: AtomicBool,
    rate_bits: AtomicU64,
    /// Blocks in which more automation points arrived than fit (the final
    /// value of every parameter is still applied).
    overflows: AtomicU32,
}

impl Class for Processor {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint, IProcessContextRequirements);
}

fn tail_to_vst(tail: Tail) -> u32 {
    match tail {
        Tail::Infinite => kInfiniteTail,
        Tail::Samples(n) => n.min(kInfiniteTail as u64 - 1) as u32,
    }
}

impl Processor {
    pub fn new() -> Processor {
        let link = Arc::new(ProcLink::default());
        let token = register_link(&link);
        Processor {
            params: SharedParams::default(),
            mailbox: RestoreMailbox::default(),
            audio: TryCell::new(Audio { engine: None, points: vec![Point::default(); MAX_POINTS].into_boxed_slice(), restore_seen: 0 }),
            setup: Mutex::new(Setup { sample_rate: 48_000.0, max_block: 1024, active: false }),
            link,
            token,
            tail: AtomicU32::new(0),
            is_active: AtomicBool::new(false),
            rate_bits: AtomicU64::new(48_000f64.to_bits()),
            overflows: AtomicU32::new(0),
        }
    }
}

impl Default for Processor {
    fn default() -> Self {
        Self::new()
    }
}

impl IPluginBaseTrait for Processor {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        self.audio.lock().engine = None;
        kResultOk
    }
}

fn fill_bus(bus: &mut BusInfo, name: &str, direction: BusDirections) {
    bus.mediaType = MediaTypes_::kAudio as MediaType;
    bus.direction = direction as BusDirection;
    bus.channelCount = 2;
    copy_wstring(name, &mut bus.name);
    bus.busType = BusTypes_::kMain as BusType;
    bus.flags = BusInfo_::BusFlags_::kDefaultActive as u32;
}

impl IComponentTrait for Processor {
    unsafe fn getControllerClassId(&self, classId: *mut TUID) -> tresult {
        if classId.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; the host passes a valid `TUID` out-pointer.
        unsafe { *classId = CONTROLLER_CID };
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, mediaType: MediaType, dir: BusDirection) -> int32 {
        let is_audio = mediaType as MediaTypes == MediaTypes_::kAudio;
        let known_dir = dir as BusDirections == BusDirections_::kInput || dir as BusDirections == BusDirections_::kOutput;
        if is_audio && known_dir {
            1
        } else {
            0
        }
    }

    unsafe fn getBusInfo(&self, mediaType: MediaType, dir: BusDirection, index: int32, bus: *mut BusInfo) -> tresult {
        if bus.is_null() || index != 0 || mediaType as MediaTypes != MediaTypes_::kAudio {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; the host passes a valid `BusInfo` out-pointer.
        let bus = unsafe { &mut *bus };
        match dir as BusDirections {
            BusDirections_::kInput => fill_bus(bus, "Input", BusDirections_::kInput),
            BusDirections_::kOutput => fill_bus(bus, "Output", BusDirections_::kOutput),
            _ => return kInvalidArgument,
        }
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _inInfo: *mut RoutingInfo, _outInfo: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, mediaType: MediaType, _dir: BusDirection, index: int32, _state: TBool) -> tresult {
        if mediaType as MediaTypes == MediaTypes_::kAudio && index == 0 {
            kResultOk
        } else {
            kInvalidArgument
        }
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        let mut setup = lock(&self.setup);
        let mut audio = self.audio.lock();
        if state != 0 {
            let spec = PrepareSpec { sample_rate: setup.sample_rate, max_block: setup.max_block.max(1) };
            // Everything is allocated here, off the audio thread.
            match Engine::new(spec, &self.params.snapshot()) {
                Ok(engine) => {
                    // Anything restored before activation is already in the snapshot.
                    let _ = self.mailbox.take(&mut audio.restore_seen);
                    self.tail.store(tail_to_vst(engine.tail()), Ordering::Release);
                    audio.engine = Some(engine);
                    setup.active = true;
                    self.is_active.store(true, Ordering::Release);
                    kResultOk
                }
                Err(_) => {
                    audio.engine = None;
                    setup.active = false;
                    self.is_active.store(false, Ordering::Release);
                    kResultFalse
                }
            }
        } else {
            audio.engine = None;
            setup.active = false;
            self.is_active.store(false, Ordering::Release);
            kResultOk
        }
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: the host passes a valid stream for the duration of the call.
        let Some(bytes) = (unsafe { read_stream(state, MAX_STATE_BYTES) }) else { return kResultFalse };
        // Validate completely first; on any error nothing changes.
        let Ok(parsed) = PluginState::from_bytes(&bytes) else { return kResultFalse };
        let _setup = lock(&self.setup);
        self.params.set_all_from_host(&parsed.params);
        self.mailbox.post(&parsed.params);
        kResultOk
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let doc = PluginState { params: self.params.snapshot(), ..PluginState::default() };
        // SAFETY: the host passes a valid stream for the duration of the call.
        if unsafe { write_stream(state, &doc.to_bytes()) } {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

impl Processor {
    /// Gathers every automation point of this block into the preallocated
    /// buffer, ordered by sample offset (ties keep arrival order).
    ///
    /// # Safety
    /// `changes` must be null or a valid `IParameterChanges`.
    ///
    /// When a block carries more points than `points` holds, the points that
    /// do not fit lose their position but not their effect: the last value
    /// of each such parameter is returned in `finals` and applied at the end
    /// of the block.
    unsafe fn collect_points(
        &self,
        changes: *mut IParameterChanges,
        frames: usize,
        points: &mut [Point],
        finals: &mut [Option<f64>; PARAM_COUNT],
    ) -> usize {
        // SAFETY: the caller guarantees the pointer is null or valid.
        let Some(changes) = (unsafe { ComRef::from_raw(changes) }) else { return 0 };
        let mut n = 0usize;
        let mut overflow = false;
        // SAFETY: plain query on a valid interface.
        let queues = unsafe { changes.getParameterCount() }.max(0);
        for q in 0..queues {
            // SAFETY: index is within the count just returned; the result may be null.
            let Some(queue) = (unsafe { ComRef::from_raw(changes.getParameterData(q)) }) else { continue };
            // SAFETY: plain queries on a valid interface.
            let (raw_id, count) = unsafe { (queue.getParameterId(), queue.getPointCount().max(0)) };
            let Some(id) = param_from_vst(raw_id) else { continue };
            for p in 0..count {
                let (mut offset, mut value) = (0i32, 0f64);
                // SAFETY: index within the count; both out-pointers are valid locals.
                if unsafe { queue.getPoint(p, &mut offset, &mut value) } != kResultOk {
                    continue;
                }
                let at = (offset.max(0) as usize).min(frames) as u64;
                let point = Point { key: (at << 32) | n as u64, id: id.id() as u8, value };
                if n < points.len() {
                    points[n] = point;
                    n += 1;
                } else {
                    // Out of room. Points of one parameter arrive in time
                    // order, so the last one seen here is its final value.
                    overflow = true;
                    finals[id.index()] = Some(value);
                }
            }
        }
        if overflow {
            self.overflows.fetch_add(1, Ordering::Relaxed);
        }
        // Keys are unique, so an unstable (allocation-free) sort is stable.
        points[..n].sort_unstable_by_key(|p| p.key);
        n
    }

    fn apply_point(&self, engine: &mut Engine, p: &Point) {
        if let Some(id) = ParamId::from_id(p.id as u32) {
            self.apply_value(engine, id, p.value);
        }
    }

    fn apply_value(&self, engine: &mut Engine, id: ParamId, value: f64) {
        if let Some(n) = id.desc().sanitize(value) {
            engine.set_param(id, n);
            self.params.set_from_host(id, n);
        }
    }

    /// Applies the final values of parameters whose points did not all fit.
    fn apply_finals(&self, engine: &mut Engine, finals: &[Option<f64>; PARAM_COUNT]) {
        for (id, value) in ParamId::ALL.iter().zip(finals.iter()) {
            if let Some(value) = value {
                self.apply_value(engine, *id, *value);
            }
        }
    }

    /// Automation points dropped to their final value because a block
    /// carried more than the buffer holds.
    pub fn automation_overflows(&self) -> u32 {
        self.overflows.load(Ordering::Relaxed)
    }
}

impl IAudioProcessorTrait for Processor {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        numIns: int32,
        outputs: *mut SpeakerArrangement,
        numOuts: int32,
    ) -> tresult {
        if numIns != 1 || numOuts != 1 || inputs.is_null() || outputs.is_null() {
            return kResultFalse;
        }
        // SAFETY: both pointers were checked and point to one element each.
        let (i, o) = unsafe { (*inputs, *outputs) };
        if i == SpeakerArr::kStereo && o == SpeakerArr::kStereo {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn getBusArrangement(&self, dir: BusDirection, index: int32, arr: *mut SpeakerArrangement) -> tresult {
        let known = dir as BusDirections == BusDirections_::kInput || dir as BusDirections == BusDirections_::kOutput;
        if arr.is_null() || index != 0 || !known {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        unsafe { *arr = SpeakerArr::kStereo };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, symbolicSampleSize: int32) -> tresult {
        if symbolicSampleSize as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn getLatencySamples(&self) -> uint32 {
        // The dry path has no latency; every delay is a wet reflection.
        0
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        if setup.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; the host passes a valid `ProcessSetup`.
        let s = unsafe { &*setup };
        if s.symbolicSampleSize as SymbolicSampleSizes != SymbolicSampleSizes_::kSample32 {
            return kResultFalse;
        }
        let spec = PrepareSpec { sample_rate: s.sampleRate, max_block: s.maxSamplesPerBlock.max(1) as usize };
        if !(eh_core::engine::MIN_SAMPLE_RATE..=eh_core::engine::MAX_SAMPLE_RATE).contains(&spec.sample_rate)
            || spec.max_block > eh_core::engine::MAX_BLOCK
        {
            return kResultFalse;
        }
        let mut mine = lock(&self.setup);
        mine.sample_rate = spec.sample_rate;
        mine.max_block = spec.max_block;
        self.rate_bits.store(spec.sample_rate.to_bits(), Ordering::Release);
        kResultOk
    }

    unsafe fn setProcessing(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        if data.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid for the duration of the call.
        let data = unsafe { &mut *data };
        if data.symbolicSampleSize as SymbolicSampleSizes != SymbolicSampleSizes_::kSample32 {
            return kInvalidArgument;
        }
        // Never wait on the audio thread. If the UI thread holds the engine
        // (a host calling setActive during process) this block is skipped.
        let Some(mut audio) = self.audio.try_lock() else { return kResultOk };
        let audio = &mut *audio;
        let Some(engine) = audio.engine.as_mut() else { return kResultOk };

        if let Some(values) = self.mailbox.take(&mut audio.restore_seen) {
            engine.restore(&values);
        }
        let frames = data.numSamples.max(0) as usize;
        let mut finals: [Option<f64>; PARAM_COUNT] = [None; PARAM_COUNT];
        // SAFETY: `inputParameterChanges` is null or valid during the call.
        let count = unsafe { self.collect_points(data.inputParameterChanges, frames, &mut audio.points, &mut finals) };
        let points = &audio.points[..count];

        // The two output channels, if the host gave usable ones.
        let outputs = if frames > 0 && data.numOutputs >= 1 && !data.outputs.is_null() {
            // SAFETY: the array has at least one element (checked above).
            let output = unsafe { &*data.outputs };
            // SAFETY: the 32-bit union member is the active one (sample size checked).
            let out_ch = unsafe { output.__field0.channelBuffers32 };
            if output.numChannels == 2 && !out_ch.is_null() {
                // SAFETY: the array holds `numChannels` (two) channel pointers.
                let (ol, or) = unsafe { (*out_ch, *out_ch.add(1)) };
                (!ol.is_null() && !or.is_null() && ol != or).then_some((ol, or))
            } else {
                None
            }
        } else {
            None
        };
        // No audio to produce: this call only carries parameter changes.
        let Some((ol, or)) = outputs else {
            for p in points {
                self.apply_point(engine, p);
            }
            self.apply_finals(engine, &finals);
            self.tail.store(tail_to_vst(engine.tail()), Ordering::Release);
            return kResultOk;
        };
        // The two input channels, if any. A host may deliver no input bus or
        // null channel pointers (an inactive or silent input): that is
        // silence in, and the tail and the automation still have to be
        // processed into the output.
        let inputs = if data.numInputs >= 1 && !data.inputs.is_null() {
            // SAFETY: the array has at least one element (checked above).
            let input = unsafe { &*data.inputs };
            // SAFETY: the 32-bit union member is the active one (sample size checked).
            let in_ch = unsafe { input.__field0.channelBuffers32 };
            if input.numChannels == 2 && !in_ch.is_null() {
                // SAFETY: the array holds `numChannels` (two) channel pointers.
                let (il, ir) = unsafe { (*in_ch, *in_ch.add(1)) };
                (!il.is_null() && !ir.is_null()).then_some((il, ir))
            } else {
                None
            }
        } else {
            None
        };
        // Copy input to output unless the host processes in place, then work
        // on the output buffers only.
        // SAFETY: each channel pointer addresses `numSamples` samples; `copy`
        // allows overlap; the two output channels are distinct buffers.
        let (left, right) = unsafe {
            match inputs {
                Some((il, ir)) => {
                    if il != ol {
                        std::ptr::copy(il, ol, frames);
                    }
                    if ir != or {
                        std::ptr::copy(ir, or, frames);
                    }
                }
                None => {
                    std::ptr::write_bytes(ol, 0, frames);
                    std::ptr::write_bytes(or, 0, frames);
                }
            }
            (std::slice::from_raw_parts_mut(ol, frames), std::slice::from_raw_parts_mut(or, frames))
        };

        let mut cursor = 0usize;
        for p in points {
            let at = (p.key >> 32) as usize;
            if at > cursor {
                engine.process(&mut left[cursor..at], &mut right[cursor..at]);
                cursor = at;
            }
            self.apply_point(engine, p);
        }
        if cursor < frames {
            engine.process(&mut left[cursor..frames], &mut right[cursor..frames]);
        }
        self.apply_finals(engine, &finals);

        self.link.meter.publish(&engine.take_meter());
        self.tail.store(tail_to_vst(engine.tail()), Ordering::Release);
        // SAFETY: `outputs` was checked non-null with at least one element.
        unsafe { (*data.outputs).silenceFlags = if engine.is_quiet() { 0b11 } else { 0 } };
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        if self.is_active.load(Ordering::Acquire) {
            self.tail.load(Ordering::Acquire)
        } else {
            // Not activated yet: answer from the parameter values.
            let rate = f64::from_bits(self.rate_bits.load(Ordering::Acquire));
            tail_to_vst(eh_core::engine::tail_estimate(&self.params.snapshot(), rate))
        }
    }
}

impl IProcessContextRequirementsTrait for Processor {
    unsafe fn getProcessContextRequirements(&self) -> uint32 {
        0
    }
}

impl IConnectionPointTrait for Processor {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        // SAFETY: the host passes null or a valid connection point.
        let Some(other) = (unsafe { ComRef::from_raw(other) }) else { return kInvalidArgument };
        // Tell the controller which processor it belongs to.
        let attributes = ComWrapper::new(Attributes { token: Cell::new(self.token as i64) });
        let Some(attributes) = attributes.to_com_ptr::<IAttributeList>() else { return kResultOk };
        let id = std::ffi::CString::new(LINK_MESSAGE).unwrap_or_default();
        let message = ComWrapper::new(LinkMessage { id, attributes });
        if let Some(message) = message.to_com_ptr::<IMessage>() {
            // SAFETY: `message` is a valid `IMessage` for the duration of the call.
            unsafe { other.notify(message.as_ptr()) };
        }
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------

/// Host handler pointer that may be used from the editor thread when the
/// host offers no run loop to defer to (see `Port`).
struct Handler(ComPtr<IComponentHandler>);

// SAFETY: the pointer is only used to call `IComponentHandler` methods and
// is released on the UI thread; when a host run loop exists all calls are
// made on the UI thread. Without one (a host that violates the VST3 Linux
// requirement) calls are made from the editor thread, which is the only
// option left and is documented as an accepted limitation.
unsafe impl Send for Handler {}

/// State shared by the controller, its view and the editor port.
pub struct ControllerShared {
    pub params: SharedParams,
    pub model: Arc<Mutex<EditModel>>,
    handler: Mutex<Option<Handler>>,
    edits: Mutex<VecDeque<EditEvent>>,
    link: Mutex<Option<Arc<ProcLink>>>,
    /// `true` while a UI-thread timer drains `edits`; otherwise the port
    /// calls the handler directly.
    deferred: AtomicBool,
    dirty: AtomicBool,
    window_wants_main_thread: AtomicBool,
}

impl ControllerShared {
    fn new() -> ControllerShared {
        ControllerShared {
            params: SharedParams::default(),
            model: Arc::new(Mutex::new(EditModel::default())),
            handler: Mutex::new(None),
            edits: Mutex::new(VecDeque::new()),
            link: Mutex::new(None),
            deferred: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            window_wants_main_thread: AtomicBool::new(false),
        }
    }

    fn send(&self, e: EditEvent) {
        let guard = lock(&self.handler);
        let Some(Handler(handler)) = guard.as_ref() else { return };
        let id = e.id.id();
        // SAFETY: `handler` is a valid `IComponentHandler` kept alive by the
        // `ComPtr`; the methods take plain values.
        unsafe {
            match e.kind {
                EditKind::Begin => handler.beginEdit(id),
                EditKind::Value => handler.performEdit(id, e.value),
                EditKind::End => handler.endEdit(id),
            };
        }
    }

    /// Delivers queued editor edits to the host. UI thread.
    pub fn drain_edits(&self) {
        loop {
            let next = lock(&self.edits).pop_front();
            match next {
                Some(e) => self.send(e),
                None => break,
            }
        }
        if self.dirty.swap(false, Ordering::AcqRel) {
            let guard = lock(&self.handler);
            if let Some(Handler(handler)) = guard.as_ref() {
                if let Some(h2) = handler.cast::<IComponentHandler2>() {
                    // SAFETY: valid interface obtained from the host handler.
                    unsafe { h2.setDirty(1) };
                }
            }
        }
    }

    /// Queues an editor edit for the host. Never calls the host: the editor
    /// holds its model lock while it reports edits, and a host may call
    /// straight back into the controller (`getState`, `setState`) from its
    /// handler. Delivery happens in [`drain_edits`](Self::drain_edits).
    fn submit(&self, e: EditEvent) {
        lock(&self.edits).push_back(e);
    }
}

struct Port(Arc<ControllerShared>);

impl HostPort for Port {
    fn param(&self, id: ParamId) -> f64 {
        self.0.params.get(id)
    }
    fn begin(&self, id: ParamId) {
        self.0.submit(EditEvent { kind: EditKind::Begin, id, value: 0.0, epoch: 0 });
    }
    fn set(&self, id: ParamId, normalized: f64) {
        self.0.params.set_from_editor(id, normalized);
        self.0.submit(EditEvent { kind: EditKind::Value, id, value: normalized, epoch: 0 });
    }
    fn end(&self, id: ParamId) {
        self.0.submit(EditEvent { kind: EditKind::End, id, value: 0.0, epoch: 0 });
    }
    fn meter(&self) -> Option<(Meter, u32)> {
        lock(&self.0.link).as_ref().map(|l| l.meter.take())
    }
    fn state_changed(&self) {
        self.0.dirty.store(true, Ordering::Release);
    }
    fn frame_done(&self) {
        // With a run-loop timer the UI thread delivers the queued edits.
        // Without one (Windows, where this is the UI thread; a Linux host
        // without `IRunLoop`) they are delivered here, after the editor has
        // released its locks.
        if !self.0.deferred.load(Ordering::Acquire) {
            self.0.drain_edits();
        }
    }
}

/// The editor port of a controller (what the editor window is given).
#[doc(hidden)]
pub fn editor_port(shared: &Arc<ControllerShared>) -> Arc<dyn HostPort> {
    Arc::new(Port(shared.clone()))
}

/// The edit controller.
pub struct Controller {
    shared: Arc<ControllerShared>,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint);
}

impl Controller {
    pub fn new() -> Controller {
        Controller { shared: Arc::new(ControllerShared::new()) }
    }

    #[doc(hidden)]
    pub fn shared(&self) -> &Arc<ControllerShared> {
        &self.shared
    }
}

impl Default for Controller {
    fn default() -> Self {
        Self::new()
    }
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        *lock(&self.shared.handler) = None;
        *lock(&self.shared.link) = None;
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: the host passes a valid stream for the duration of the call.
        let Some(bytes) = (unsafe { read_stream(state, MAX_STATE_BYTES) }) else { return kResultFalse };
        let Ok(parsed) = PluginState::from_bytes(&bytes) else { return kResultFalse };
        // Parameter values come from the component; controller-owned data
        // (locks, corners, mutation) is left as it is.
        self.shared.params.set_all_from_host(&parsed.params);
        lock(&self.shared.model).host_restored_params(&parsed.params);
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: the host passes a valid stream for the duration of the call.
        let Some(bytes) = (unsafe { read_stream(state, MAX_STATE_BYTES) }) else { return kResultFalse };
        let Ok(mut parsed) = PluginState::from_bytes(&bytes) else { return kResultFalse };
        // The component is authoritative for parameter values.
        parsed.params = self.shared.params.snapshot();
        lock(&self.shared.model).host_restored(parsed);
        kResultOk
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let mut doc = lock(&self.shared.model).state().clone();
        doc.params = self.shared.params.snapshot();
        // SAFETY: the host passes a valid stream for the duration of the call.
        if unsafe { write_stream(state, &doc.to_bytes()) } {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getParameterCount(&self) -> int32 {
        PARAM_COUNT as int32
    }

    unsafe fn getParameterInfo(&self, paramIndex: int32, info: *mut ParameterInfo) -> tresult {
        let Some(d) = usize::try_from(paramIndex).ok().and_then(|i| DESCRIPTORS.get(i)) else { return kInvalidArgument };
        if info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        let info = unsafe { &mut *info };
        info.id = d.id.id();
        copy_wstring(d.label, &mut info.title);
        copy_wstring(d.label, &mut info.shortTitle);
        copy_wstring(d.unit, &mut info.units);
        info.stepCount = d.step_count() as int32;
        info.defaultNormalizedValue = d.default_normalized();
        info.unitId = kRootUnitId;
        let mut flags = ParameterInfo_::ParameterFlags_::kCanAutomate as int32;
        if d.is_bypass {
            flags |= ParameterInfo_::ParameterFlags_::kIsBypass as int32;
        }
        if d.kind == Kind::Enum {
            flags |= ParameterInfo_::ParameterFlags_::kIsList as int32;
        }
        info.flags = flags;
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, id: ParamID, valueNormalized: ParamValue, string: *mut String128) -> tresult {
        let Some(pid) = param_from_vst(id) else { return kInvalidArgument };
        if string.is_null() || !valueNormalized.is_finite() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        copy_wstring(&pid.desc().format_normalized(valueNormalized), unsafe { &mut *string });
        kResultOk
    }

    unsafe fn getParamValueByString(&self, id: ParamID, string: *mut TChar, valueNormalized: *mut ParamValue) -> tresult {
        let Some(pid) = param_from_vst(id) else { return kInvalidArgument };
        if valueNormalized.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: the host passes a NUL-terminated UTF-16 string (or null).
        let Some(text) = (unsafe { read_wstring(string, 256) }) else { return kInvalidArgument };
        match pid.desc().parse_plain(&text) {
            Some(plain) => {
                // SAFETY: checked for null; valid out-pointer from the host.
                unsafe { *valueNormalized = pid.desc().to_normalized(plain) };
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn normalizedParamToPlain(&self, id: ParamID, valueNormalized: ParamValue) -> ParamValue {
        param_from_vst(id).map(|p| p.desc().to_plain(valueNormalized)).unwrap_or(valueNormalized)
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plainValue: ParamValue) -> ParamValue {
        param_from_vst(id).map(|p| p.desc().to_normalized(plainValue)).unwrap_or(plainValue)
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        param_from_vst(id).map(|p| self.shared.params.get(p)).unwrap_or(0.0)
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        let Some(pid) = param_from_vst(id) else { return kInvalidArgument };
        match pid.desc().sanitize(value) {
            Some(n) => {
                // A change from the host: the editor follows it and drops
                // the parameter from its local undo history.
                self.shared.params.set_from_host(pid, n);
                kResultOk
            }
            None => kInvalidArgument,
        }
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        // SAFETY: the host passes null or a valid handler.
        let handler = unsafe { ComRef::from_raw(handler) }.map(|h| Handler(h.to_com_ptr()));
        *lock(&self.shared.handler) = handler;
        kResultOk
    }

    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        // SAFETY: `name` is null or a NUL-terminated string.
        if !unsafe { cstr_eq(name, "editor") } {
            return std::ptr::null_mut();
        }
        let view = ComWrapper::new(View::new(self.shared.clone()));
        view.to_com_ptr::<IPlugView>().map(|p| p.into_raw()).unwrap_or(std::ptr::null_mut())
    }
}

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        *lock(&self.shared.link) = None;
        kResultOk
    }

    unsafe fn notify(&self, message: *mut IMessage) -> tresult {
        // SAFETY: the host (or the peer) passes null or a valid message.
        let Some(message) = (unsafe { ComRef::from_raw(message) }) else { return kInvalidArgument };
        // SAFETY: plain queries on a valid message; the ID is NUL-terminated.
        let is_link = unsafe { cstr_eq(message.getMessageID(), LINK_MESSAGE) };
        if !is_link {
            return kResultFalse;
        }
        // SAFETY: the attribute list belongs to the message and outlives this call.
        let Some(attrs) = (unsafe { ComRef::from_raw(message.getAttributes()) }) else { return kResultFalse };
        let mut token: int64 = 0;
        // SAFETY: valid NUL-terminated key and a valid out-pointer.
        if unsafe { attrs.getInt(LINK_TOKEN.as_ptr() as *const c_char, &mut token) } != kResultOk {
            return kResultFalse;
        }
        *lock(&self.shared.link) = find_link(token as u64);
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Editor view
// ---------------------------------------------------------------------------

/// Runs UI-thread work for a view from the host's run loop (Linux).
struct Tick {
    shared: Arc<ControllerShared>,
    window: Arc<Mutex<Option<WindowSlot>>>,
}

/// The window lives on the UI thread; the slot is only touched there.
struct WindowSlot(EditorWindow);

// SAFETY: `EditorWindow` is created, used and dropped only on the host's UI
// thread (`attached`, `removed`, `onSize`, the run-loop timer). The mutex
// exists so the type can be shared with the timer object, not to move the
// window between threads.
unsafe impl Send for WindowSlot {}

impl Class for Tick {
    type Interfaces = (Linux::ITimerHandler,);
}

impl Linux::ITimerHandlerTrait for Tick {
    unsafe fn onTimer(&self) {
        if self.shared.window_wants_main_thread.swap(false, Ordering::AcqRel) {
            if let Some(slot) = lock(&self.window).as_ref() {
                slot.0.host_main_thread_callback();
            }
        }
        self.shared.drain_edits();
    }
}

struct View {
    shared: Arc<ControllerShared>,
    window: Arc<Mutex<Option<WindowSlot>>>,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    timer: RefCell<Option<(ComPtr<Linux::IRunLoop>, ComPtr<Linux::ITimerHandler>)>>,
    /// Physical size in pixels.
    size: Cell<(i32, i32)>,
    scale: Cell<f64>,
}

impl Class for View {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

impl View {
    fn new(shared: Arc<ControllerShared>) -> View {
        View {
            shared,
            window: Arc::new(Mutex::new(None)),
            frame: RefCell::new(None),
            timer: RefCell::new(None),
            size: Cell::new((eh_editor::INITIAL_SIZE.0 as i32, eh_editor::INITIAL_SIZE.1 as i32)),
            scale: Cell::new(1.0),
        }
    }

    fn limits(&self) -> ((i32, i32), (i32, i32)) {
        let s = self.scale.get();
        let px = |v: u32| (v as f64 * s).round() as i32;
        ((px(eh_editor::MIN_SIZE.0), px(eh_editor::MIN_SIZE.1)), (px(eh_editor::MAX_SIZE.0), px(eh_editor::MAX_SIZE.1)))
    }

    fn stop_timer(&self) {
        if let Some((run_loop, handler)) = self.timer.borrow_mut().take() {
            // SAFETY: both are valid interfaces; the handler was registered
            // with this run loop.
            unsafe { run_loop.unregisterTimer(handler.as_ptr()) };
        }
        self.shared.deferred.store(false, Ordering::Release);
    }

    fn close(&self) {
        self.stop_timer();
        let slot = lock(&self.window).take();
        if let Some(WindowSlot(w)) = slot {
            w.close();
        }
        // Anything the editor queued just before closing still reaches the host.
        self.shared.drain_edits();
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.close();
    }
}

fn platform_type() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("X11EmbedWindowID")
    } else if cfg!(target_os = "windows") {
        Some("HWND")
    } else {
        None
    }
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, r#type: FIDString) -> tresult {
        let Some(expected) = platform_type() else { return kResultFalse };
        // SAFETY: `type` is null or a NUL-terminated string.
        if unsafe { cstr_eq(r#type, expected) } {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn attached(&self, parent: *mut c_void, r#type: FIDString) -> tresult {
        // SAFETY: forwarded pointer; the callee only compares the string.
        if unsafe { self.isPlatformTypeSupported(r#type) } != kResultTrue || parent.is_null() {
            return kResultFalse;
        }
        if lock(&self.window).is_some() {
            return kResultFalse;
        }
        let parent =
            if cfg!(target_os = "windows") { ParentWindow::Win32(parent as isize) } else { ParentWindow::X11(parent as usize as u32) };

        // On Linux the editor draws on its own thread: defer host calls to
        // the host's run loop when it offers one.
        if cfg!(target_os = "linux") {
            let run_loop = self.frame.borrow().as_ref().and_then(|f| f.cast::<Linux::IRunLoop>());
            if let Some(run_loop) = run_loop {
                let tick = ComWrapper::new(Tick { shared: self.shared.clone(), window: self.window.clone() });
                if let Some(handler) = tick.to_com_ptr::<Linux::ITimerHandler>() {
                    // SAFETY: valid run loop and handler; the handler stays
                    // alive (held in `self.timer`) until it is unregistered.
                    if unsafe { run_loop.registerTimer(handler.as_ptr(), TIMER_MS) } == kResultOk {
                        self.shared.deferred.store(true, Ordering::Release);
                        *self.timer.borrow_mut() = Some((run_loop, handler));
                    }
                }
            }
        }

        let wake = self.shared.clone();
        let hooks = HostHooks {
            call_main_thread: Some(Box::new(move || wake.window_wants_main_thread.store(true, Ordering::Release))),
            request_resize: None,
            destroyed: None,
        };
        let (w, h) = self.size.get();
        let opened = EditorWindow::open(
            parent,
            (w.max(1) as u32, h.max(1) as u32),
            true,
            Some(self.scale.get()),
            Arc::new(Port(self.shared.clone())),
            self.shared.model.clone(),
            hooks,
        );
        match opened {
            Ok(window) => {
                *lock(&self.window) = Some(WindowSlot(window));
                kResultOk
            }
            Err(_) => {
                self.stop_timer();
                kResultFalse
            }
        }
    }

    unsafe fn removed(&self) -> tresult {
        self.close();
        kResultOk
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyDown(&self, _key: char16, _keyCode: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyUp(&self, _key: char16, _keyCode: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        if size.is_null() {
            return kInvalidArgument;
        }
        let (w, h) = lock(&self.window).as_ref().and_then(|s| s.0.size()).map(|(w, h)| (w as i32, h as i32)).unwrap_or(self.size.get());
        // SAFETY: checked for null; valid out-pointer from the host.
        unsafe { *size = ViewRect { left: 0, top: 0, right: w, bottom: h } };
        kResultOk
    }

    unsafe fn onSize(&self, newSize: *mut ViewRect) -> tresult {
        if newSize.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; the host passes a valid rectangle.
        let r = unsafe { *newSize };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return kInvalidArgument;
        }
        self.size.set((w, h));
        if let Some(slot) = lock(&self.window).as_ref() {
            if slot.0.resize(w as u32, h as u32).is_err() {
                return kResultFalse;
            }
        }
        kResultOk
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        // SAFETY: the host passes null or a valid frame.
        *self.frame.borrow_mut() = unsafe { ComRef::from_raw(frame) }.map(|f| f.to_com_ptr());
        kResultOk
    }

    unsafe fn canResize(&self) -> tresult {
        kResultTrue
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        if rect.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; the host passes a valid rectangle.
        let r = unsafe { &mut *rect };
        let (min, max) = self.limits();
        r.right = r.left + (r.right - r.left).clamp(min.0, max.0);
        r.bottom = r.top + (r.bottom - r.top).clamp(min.1, max.1);
        kResultOk
    }
}

impl IPlugViewContentScaleSupportTrait for View {
    unsafe fn setContentScaleFactor(&self, factor: IPlugViewContentScaleSupport_::ScaleFactor) -> tresult {
        if !(factor.is_finite() && (0.25..=8.0).contains(&factor)) {
            return kInvalidArgument;
        }
        let old = self.scale.replace(factor as f64);
        if lock(&self.window).is_none() {
            // Keep the default logical size at the new scale.
            let (w, h) = self.size.get();
            let k = factor as f64 / old;
            self.size.set(((w as f64 * k).round() as i32, (h as f64 * k).round() as i32));
        }
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Factory and module entry points
// ---------------------------------------------------------------------------

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

const CLASS_PROCESSOR: &str = "Audio Module Class";
const CLASS_CONTROLLER: &str = "Component Controller Class";

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        let info = unsafe { &mut *info };
        copy_cstring(eh_core::VENDOR, &mut info.vendor);
        copy_cstring(eh_core::URL, &mut info.url);
        copy_cstring("", &mut info.email);
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as int32;
        kResultOk
    }

    unsafe fn countClasses(&self) -> int32 {
        2
    }

    unsafe fn getClassInfo(&self, index: int32, info: *mut PClassInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        let info = unsafe { &mut *info };
        let (cid, category) = match index {
            0 => (PROCESSOR_CID, CLASS_PROCESSOR),
            1 => (CONTROLLER_CID, CLASS_CONTROLLER),
            _ => return kInvalidArgument,
        };
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(category, &mut info.category);
        copy_cstring(eh_core::PRODUCT_NAME, &mut info.name);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `cid` points to a 16-byte class ID per the interface contract.
        let cid = unsafe { *(cid as *const TUID) };
        let unknown = if cid == PROCESSOR_CID {
            ComWrapper::new(Processor::new()).to_com_ptr::<FUnknown>()
        } else if cid == CONTROLLER_CID {
            ComWrapper::new(Controller::new()).to_com_ptr::<FUnknown>()
        } else {
            None
        };
        match unknown {
            Some(unknown) => {
                let ptr = unknown.as_ptr();
                // SAFETY: `ptr` is a valid COM object; `iid` points to a
                // 16-byte interface ID and `obj` is a valid out-pointer.
                unsafe { ((*(*ptr).vtbl).queryInterface)(ptr, iid as *mut TUID, obj) }
            }
            None => {
                // SAFETY: checked for null above.
                unsafe { *obj = std::ptr::null_mut() };
                kInvalidArgument
            }
        }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: int32, info: *mut PClassInfo2) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: checked for null; valid out-pointer from the host.
        let info = unsafe { &mut *info };
        let (cid, category, sub) = match index {
            0 => (PROCESSOR_CID, CLASS_PROCESSOR, SUBCATEGORIES),
            1 => (CONTROLLER_CID, CLASS_CONTROLLER, ""),
            _ => return kInvalidArgument,
        };
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(category, &mut info.category);
        copy_cstring(eh_core::PRODUCT_NAME, &mut info.name);
        info.classFlags = 0;
        copy_cstring(sub, &mut info.subCategories);
        copy_cstring(eh_core::VENDOR, &mut info.vendor);
        copy_cstring(eh_core::VERSION, &mut info.version);
        copy_cstring("VST 3.8.0", &mut info.sdkVersion);
        kResultOk
    }
}

/// Standard VST3 factory entry point.
#[no_mangle]
pub extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map(|p| p.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Linux module entry point.
#[cfg(target_os = "linux")]
#[no_mangle]
pub extern "system" fn ModuleEntry(_library_handle: *mut c_void) -> bool {
    true
}

/// Linux module exit point.
#[cfg(target_os = "linux")]
#[no_mangle]
pub extern "system" fn ModuleExit() -> bool {
    true
}

/// Windows module entry point.
#[cfg(target_os = "windows")]
#[no_mangle]
pub extern "system" fn InitDll() -> bool {
    true
}

/// Windows module exit point.
#[cfg(target_os = "windows")]
#[no_mangle]
pub extern "system" fn ExitDll() -> bool {
    true
}

/// Helper for tests and tools: parameter values a controller currently holds.
#[doc(hidden)]
pub fn controller_values(shared: &ControllerShared) -> ParamValues {
    shared.params.snapshot()
}
