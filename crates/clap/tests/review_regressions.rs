//! Regression tests for the CLAP defects found by the adversarial review of
//! 2026-12-11 (docs/verification/review-2026-12-11.md). Each test failed
//! before its fix. The labels K1 … K4 are the review's own.
//! The plugin is hosted in-process through its real `clap_entry` with
//! clack-host; `Core` (the instance's shared state) is reached through
//! clack's own `PluginWrapper` so the editor port of that very instance can
//! be used, exactly as the editor window uses it.
#![allow(clippy::unnecessary_mut_passed)]

use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamRescanFlags, PluginParams,
};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_extensions::tail::{HostTail, HostTailImpl};
use clack_host::events::event_types::ParamValueEvent;
use clack_host::events::io::EventBuffer;
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::{ParamId, ParamValues, PARAM_COUNT};
use eh_core::state::PluginState as EhState;
use event_horizon_clap::{drain_editor, editor_port, Core, EventHorizon};
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Counters {
    callbacks: AtomicU32,
    flushes: AtomicU32,
    process_requests: AtomicU32,
    restarts: AtomicU32,
}
struct HostShared(Arc<Counters>);
impl<'a> SharedHandler<'a> for HostShared {
    fn request_restart(&self) {
        self.0.restarts.fetch_add(1, Ordering::Relaxed);
    }
    fn request_process(&self) {
        self.0.process_requests.fetch_add(1, Ordering::Relaxed);
    }
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}
impl HostParamsImplShared for HostShared {
    fn request_flush(&self) {
        self.0.flushes.fetch_add(1, Ordering::Relaxed);
    }
}
struct HostMain;
impl<'a> MainThreadHandler<'a> for HostMain {}
impl HostParamsImplMainThread for HostMain {
    fn rescan(&self, _flags: ParamRescanFlags) {}
    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {}
}
impl HostStateImpl for HostMain {
    fn mark_dirty(&self) {}
}
struct HostAudio;
impl<'a> AudioProcessorHandler<'a> for HostAudio {}
impl HostTailImpl for HostAudio {
    fn changed(&mut self) {}
}
struct TestHost;
impl HostHandlers for TestHost {
    type Shared<'a> = HostShared;
    type MainThread<'a> = HostMain;
    type AudioProcessor<'a> = HostAudio;
    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder.register::<HostParams>().register::<HostState>().register::<HostTail>();
    }
}

struct Instance {
    counters: Arc<Counters>,
    plugin: PluginInstance<TestHost>,
}

fn instantiate() -> Instance {
    // SAFETY: `clap_entry` is this crate's own valid CLAP entry descriptor.
    let entry =
        unsafe { PluginEntry::load_from_raw(&event_horizon_clap::clap_entry, &CString::new("/in-process/event-horizon.clap").unwrap()) }
            .expect("in-process entry");
    let counters = Arc::new(Counters::default());
    let info = HostInfo::new("eh-review-host", "review", "https://example.invalid", "0.0.0").unwrap();
    let id = CString::new(eh_core::CLAP_ID).unwrap();
    let c1 = counters.clone();
    let plugin = PluginInstance::<TestHost>::new(move |_| HostShared(c1), move |_| HostMain, &entry, &id, &info).expect("create plugin");
    Instance { counters, plugin }
}

/// The instance's own `Core`, as its editor window holds it.
fn core_of(inst: &Instance) -> Arc<Core> {
    let raw: *const _ = inst.plugin.raw_instance();
    // SAFETY: valid, live plugin instance created from this crate's entry.
    unsafe { clack_plugin::extensions::wrapper::PluginWrapper::<EventHorizon>::handle(raw.cast(), |w| Ok(w.shared().core.clone())) }
        .expect("wrapper")
}

const FS: f64 = 48_000.0;

fn config(max: u32) -> PluginAudioConfiguration {
    PluginAudioConfiguration { sample_rate: FS, min_frames_count: 1, max_frames_count: max }
}

#[derive(Clone, Copy)]
struct Ev {
    at: usize,
    id: ParamId,
    plain: f64,
}

type Run = ([Vec<f32>; 2], Vec<(ParamId, f64)>, Vec<ProcessStatus>);

fn run(proc_: &mut StartedPluginAudioProcessor<TestHost>, input: &[Vec<f32>; 2], events: &[Ev], block: usize) -> Run {
    let n = input[0].len();
    let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
    let mut in_ports = AudioPorts::with_capacity(2, 1);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut from_plugin = Vec::new();
    let mut statuses = Vec::new();
    let mut pos = 0;
    let mut next_event = 0;
    while pos < n {
        let len = block.min(n - pos);
        let mut ev_buf = EventBuffer::new();
        while next_event < events.len() && events[next_event].at < pos + len {
            let e = events[next_event];
            ev_buf.push(&ParamValueEvent::new((e.at - pos) as u32, ClapId::new(e.id.id()), Pckn::match_all(), e.plain));
            next_event += 1;
        }
        let mut out_buf = EventBuffer::new();
        let (mut il, mut ir) = (input[0][pos..pos + len].to_vec(), input[1][pos..pos + len].to_vec());
        let (ol, or) = out.split_at_mut(1);
        let status = {
            let in_audio = in_ports.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only([InputChannel::variable(&mut il), InputChannel::variable(&mut ir)]),
            }]);
            let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only([&mut ol[0][pos..pos + len], &mut or[0][pos..pos + len]]),
            }]);
            proc_
                .process(
                    &in_audio,
                    &mut out_audio,
                    &InputEvents::from_buffer(&ev_buf),
                    &mut OutputEvents::from_buffer(&mut out_buf),
                    None,
                    None,
                )
                .expect("process must succeed")
        };
        statuses.push(status);
        for e in out_buf.iter() {
            if let Some(CoreEventSpace::ParamValue(v)) = e.as_core_event() {
                from_plugin.push((ParamId::from_id(v.param_id().unwrap().get()).unwrap(), v.value()));
            }
        }
        pos += len;
    }
    (out, from_plugin, statuses)
}

fn peak(a: &[&[f32]]) -> f32 {
    a.iter().flat_map(|c| c.iter()).fold(0.0f32, |m, v| m.max(v.abs()))
}

fn value(inst: &mut Instance, id: ParamId) -> f64 {
    let mut handle = inst.plugin.plugin_handle();
    let params = handle.get_extension::<PluginParams>().unwrap();
    params.get_value(&mut handle, ClapId::new(id.id())).unwrap()
}

fn load(inst: &mut Instance, bytes: &[u8]) -> bool {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().unwrap();
    state.load(&mut handle, &mut std::io::Cursor::new(bytes)).is_ok()
}

fn save(inst: &mut Instance) -> Vec<u8> {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().unwrap();
    let mut bytes = Vec::new();
    state.save(&mut handle, &mut bytes).unwrap();
    bytes
}

/// K1: CLAP_PROCESS_SLEEP is returned while the last transient is still in
/// the pre-delay line. (Same assertion as the repository's own
/// `tail_latency_status_and_freeze_notifications_are_truthful`, with
/// Pre-delay at its maximum instead of the default 20 ms.)
#[test]
fn sleep_is_only_reported_after_the_whole_response_has_come_out() {
    let mut inst = instantiate();
    let stopped = inst.plugin.activate(|_, _| HostAudio, config(512)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let setup = [Ev { at: 0, id: ParamId::Mix, plain: 100.0 }, Ev { at: 0, id: ParamId::Predelay, plain: 250.0 }];
    // Let the parameters settle on silence, then a 10 ms burst, then silence.
    run(&mut started, &[vec![0.0; 4800], vec![0.0; 4800]], &setup, 512);
    let burst: Vec<f32> = eh_core::engine::test_noise(1, 480).iter().map(|v| v * 0.5).collect();
    run(&mut started, &[burst.clone(), burst], &[], 480);
    let silence = [vec![0.0f32; 48_000 * 45], vec![0.0f32; 48_000 * 45]];
    let (out, _, statuses) = run(&mut started, &silence, &[], 512);
    let first_sleep = statuses.iter().position(|s| *s == ProcessStatus::Sleep).expect("never slept");
    let heard_before = peak(&[&out[0][..(first_sleep + 1) * 512], &out[1][..(first_sleep + 1) * 512]]);
    let residue = peak(&[&out[0][(first_sleep + 1) * 512..], &out[1][(first_sleep + 1) * 512..]]);
    println!(
        "K1: Sleep first returned by the block ending {:.1} ms after the burst; output peak up to and including that block {heard_before:e}; \
         output peak in the blocks AFTER it (which a host honouring Sleep never asks for) {residue}",
        (first_sleep + 1) as f64 * 512.0 * 1000.0 / FS
    );
    inst.plugin.deactivate(started.stop_processing());
    assert!(residue < 1.0e-6, "Sleep was reported while the reverb had not even started sounding (later peak {residue})");
}

/// K2: an editor edit made while the plugin is active but asleep (the state
/// the plugin itself asked for by returning Sleep) never asks the host for
/// a flush or a process call, so the host is not told about the edit.
#[test]
fn an_editor_edit_while_asleep_asks_the_host_for_a_flush() {
    let mut inst = instantiate();
    let core = core_of(&inst);
    let port = editor_port(&core);
    let stopped = inst.plugin.activate(|_, _| HostAudio, config(512)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let silence = [vec![0.0f32; 48_000 * 15], vec![0.0f32; 48_000 * 15]];
    let (_, _, statuses) = run(&mut started, &silence, &[], 512);
    assert_eq!(statuses.last(), Some(&ProcessStatus::Sleep), "plugin should be asleep on silence");
    // The host honours Sleep: no more process() calls. The user turns a knob.
    let before = (inst.counters.flushes.load(Ordering::Relaxed), inst.counters.process_requests.load(Ordering::Relaxed));
    port.begin(ParamId::Decay);
    port.set(ParamId::Decay, 0.9);
    port.end(ParamId::Decay);
    // Give the plugin every main-thread opportunity it could ask for.
    for _ in 0..5 {
        inst.plugin.call_on_main_thread_callback();
    }
    let after = (inst.counters.flushes.load(Ordering::Relaxed), inst.counters.process_requests.load(Ordering::Relaxed));
    println!(
        "K2: request_flush calls {} -> {}, request_process calls {} -> {}, request_callback calls {}",
        before.0,
        after.0,
        before.1,
        after.1,
        inst.counters.callbacks.load(Ordering::Relaxed)
    );
    inst.plugin.deactivate(started.stop_processing());
    assert!(after.0 > before.0 || after.1 > before.1, "an editor edit on a sleeping plugin asked the host for neither flush nor process");
}

/// K3: an editor edit that is still in the queue when the host restores a
/// state is applied AFTER the restore, so the older edit overwrites the
/// newer state in the engine, while get_value() and state.save() report the
/// restored value.
#[test]
fn a_queued_editor_edit_does_not_override_a_newer_state_restore() {
    let mut inst = instantiate();
    let core = core_of(&inst);
    let port = editor_port(&core);
    let stopped = inst.plugin.activate(|_, _| HostAudio, config(256)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let noise = eh_core::engine::test_noise(8, 24_000);
    let input = [noise.clone(), noise];
    run(&mut started, &input, &[], 256);

    // Between two process() calls (or while the host is not processing):
    // 1. the user sets Mix to 100 % in the editor,
    port.begin(ParamId::Mix);
    port.set(ParamId::Mix, 1.0);
    port.end(ParamId::Mix);
    // 2. then the host restores a state with Mix 0 % (undo, preset, session).
    let dry = EhState { params: ParamValues::default().with(ParamId::Mix, 0.0), ..Default::default() };
    assert!(load(&mut inst, &dry.to_bytes()));

    let (out, from_plugin, _) = run(&mut started, &input, &[], 256);
    let reported = value(&mut inst, ParamId::Mix);
    let saved = EhState::from_bytes(&save(&mut inst)).unwrap().params.plain(ParamId::Mix);
    let differing = (12_000..24_000).filter(|i| out[0][*i] != input[0][*i]).count();
    println!(
        "K3: after the restore get_value(Mix) = {reported}, state.save Mix = {saved}; the host was sent {:?}; \
         {differing} of 12000 settled output samples are NOT the dry input",
        from_plugin
    );
    inst.plugin.deactivate(started.stop_processing());
    assert_eq!(reported, 0.0);
    assert_eq!(differing, 0, "the engine runs with the stale editor value although the plugin reports and saves Mix = 0");
}

/// K4: `Port::set` (store to SharedParams, then enqueue) and the audio
/// thread's host-event path (engine.set_param, then store to SharedParams)
/// are two unsynchronised two-step sequences. Interleaved, they leave the
/// engine and the reported/saved value different for good.
#[test]
fn editor_and_host_writes_to_one_parameter_never_diverge() {
    let core = Arc::new(Core::detached());
    let port = editor_port(&core);
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 64 }, &ParamValues::default()).unwrap();
    let mut renotify = [false; PARAM_COUNT];
    let round = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let editor = {
        let (round, done, stop) = (round.clone(), done.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut seen = 0;
            while !stop.load(Ordering::Relaxed) {
                let r = round.load(Ordering::Acquire);
                if r != seen {
                    seen = r;
                    // The editor: one value edit (what a slider drag frame does).
                    port.set(ParamId::Mix, 1.0);
                    done.store(r, Ordering::Release);
                }
                std::hint::spin_loop();
            }
        })
    };
    let rounds = 300_000usize;
    let mut diverged = 0usize;
    let mut first = None;
    for r in 1..=rounds {
        round.store(r, Ordering::Release);
        // The audio thread, verbatim `Processor::apply_host_event` for a
        // host automation point Mix = 0:
        let n = ParamId::Mix.desc().sanitize_plain(0.0).unwrap();
        engine.set_param(ParamId::Mix, n);
        core.params.set_from_host(ParamId::Mix, n);
        while done.load(Ordering::Acquire) != r {
            std::hint::spin_loop();
        }
        // Next block: editor edits are drained into the engine.
        let mut buf = EventBuffer::with_capacity(64);
        drain_editor(&core, &mut engine, 0, &mut renotify, &mut OutputEvents::from_buffer(&mut buf), 0);
        let (e, p) = (engine.values().get(ParamId::Mix), core.params.get(ParamId::Mix));
        if (e - p).abs() > 1e-9 {
            diverged += 1;
            first.get_or_insert((r, e, p));
        }
        // Back to a common value for the next round.
        engine.set_param(ParamId::Mix, 0.5);
        core.params.set_from_host(ParamId::Mix, 0.5);
    }
    stop.store(true, Ordering::Relaxed);
    editor.join().unwrap();
    println!("K4: {diverged} of {rounds} rounds ended with engine value != reported value; first: {first:?} (round, engine, SharedParams)");
    assert_eq!(diverged, 0, "engine and SharedParams disagree after both writers finished");
}

/// A host output queue that accepts only `room` more events.
struct Limited {
    inner: EventBuffer,
    room: usize,
}

impl clack_host::events::io::OutputEventBuffer for Limited {
    fn try_push(&mut self, event: &clack_host::events::UnknownEvent) -> Result<(), clack_host::events::io::TryPushError> {
        if self.room == 0 {
            return Err(clack_host::events::io::TryPushError::new());
        }
        self.room -= 1;
        self.inner.push(event);
        Ok(())
    }
}

fn values_in(buf: &EventBuffer) -> Vec<(ParamId, f64)> {
    buf.iter()
        .filter_map(|e| match e.as_core_event() {
            Some(CoreEventSpace::ParamValue(v)) => Some((ParamId::from_id(v.param_id().unwrap().get()).unwrap(), v.value())),
            _ => None,
        })
        .collect()
}

/// Test gap found by the review (ADR 0002: "re-reported on later blocks"):
/// a value the host's full output queue refused must be reported again as
/// soon as there is room, exactly once.
#[test]
fn a_value_the_hosts_full_queue_refused_is_reported_again() {
    let core = Arc::new(Core::detached());
    let port = editor_port(&core);
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &ParamValues::default()).unwrap();
    let mut renotify = [false; PARAM_COUNT];
    port.set(ParamId::Decay, 0.75);

    let mut full = Limited { inner: EventBuffer::with_capacity(8), room: 0 };
    drain_editor(&core, &mut engine, 0, &mut renotify, &mut OutputEvents::from_buffer(&mut full), 0);
    assert!(
        (engine.values().get(ParamId::Decay) - 0.75).abs() < 1e-12,
        "the engine must have the value even if the host could not be told"
    );
    assert!(values_in(&full.inner).is_empty());

    let mut next = Limited { inner: EventBuffer::with_capacity(8), room: 8 };
    drain_editor(&core, &mut engine, 0, &mut renotify, &mut OutputEvents::from_buffer(&mut next), 0);
    let told = values_in(&next.inner);
    assert_eq!(told.len(), 1, "the refused value was not reported on the next block: {told:?}");
    assert_eq!(told[0].0, ParamId::Decay);
    assert!((told[0].1 - ParamId::Decay.desc().to_plain(0.75)).abs() < 1e-9);

    let mut later = Limited { inner: EventBuffer::with_capacity(8), room: 8 };
    drain_editor(&core, &mut engine, 0, &mut renotify, &mut OutputEvents::from_buffer(&mut later), 0);
    assert!(values_in(&later.inner).is_empty(), "reported more than once");
}
