//! EH-01/08/09/10/13 at the CLAP ABI: the built plugin library is loaded
//! with `dlopen` through its real `clap_entry` and driven by a small host
//! (clack-host). Nothing here calls the engine directly except to compute
//! the expected output.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

use clack_extensions::audio_ports::{AudioPortFlags, AudioPortInfoBuffer, AudioPortType, PluginAudioPorts};
use clack_extensions::latency::PluginLatency;
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamInfoBuffer, ParamInfoFlags, ParamRescanFlags,
    PluginParams,
};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_extensions::tail::{HostTail, HostTailImpl, PluginTail, TailLength};
use clack_host::events::event_types::{ParamGestureBeginEvent, ParamGestureEndEvent, ParamValueEvent};
use clack_host::events::io::EventBuffer;
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use eh_core::state::PluginState as EhState;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

// ---- A minimal host -------------------------------------------------------

#[derive(Default)]
struct Counters {
    callbacks: AtomicU32,
    flushes: AtomicU32,
    dirty: AtomicU32,
    tail_changed: AtomicU32,
    rescans: AtomicU32,
}

struct HostShared(Arc<Counters>);

impl<'a> SharedHandler<'a> for HostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}

impl HostParamsImplShared for HostShared {
    fn request_flush(&self) {
        self.0.flushes.fetch_add(1, Ordering::Relaxed);
    }
}

struct HostMain(Arc<Counters>);

impl<'a> MainThreadHandler<'a> for HostMain {}

impl HostParamsImplMainThread for HostMain {
    fn rescan(&self, _flags: ParamRescanFlags) {
        self.0.rescans.fetch_add(1, Ordering::Relaxed);
    }
    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {}
}

impl HostStateImpl for HostMain {
    fn mark_dirty(&self) {
        self.0.dirty.fetch_add(1, Ordering::Relaxed);
    }
}

struct HostAudio(Arc<Counters>);

impl<'a> AudioProcessorHandler<'a> for HostAudio {}

impl HostTailImpl for HostAudio {
    fn changed(&mut self) {
        self.0.tail_changed.fetch_add(1, Ordering::Relaxed);
    }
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

/// Path of the plugin library that Cargo built for this test run. It sits
/// next to the test executable (`target/<profile>/deps`); the copy one
/// level up is only refreshed by `cargo build` and may be stale.
fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) {
        "event_horizon_clap.dll"
    } else if cfg!(target_os = "macos") {
        "libevent_horizon_clap.dylib"
    } else {
        "libevent_horizon_clap.so"
    };
    let path = exe.parent().unwrap().join(name);
    assert!(path.is_file(), "plugin library not found at {}", path.display());
    path
}

fn load_entry() -> PluginEntry {
    // SAFETY: loads this repository's own freshly built CLAP library.
    unsafe { PluginEntry::load(library_path()) }.expect("clap_entry must load")
}

struct Instance {
    counters: Arc<Counters>,
    plugin: PluginInstance<TestHost>,
}

fn instantiate(entry: &PluginEntry) -> Instance {
    let counters = Arc::new(Counters::default());
    let info = HostInfo::new("eh-test-host", "event-horizon", "https://example.invalid", "0.0.0").unwrap();
    let id = CString::new(eh_core::CLAP_ID).unwrap();
    let (c1, c2) = (counters.clone(), counters.clone());
    let plugin = PluginInstance::<TestHost>::new(move |_| HostShared(c1), move |_| HostMain(c2), entry, &id, &info).expect("create plugin");
    Instance { counters, plugin }
}

const FS: f64 = 48_000.0;

fn config(max: u32) -> PluginAudioConfiguration {
    PluginAudioConfiguration { sample_rate: FS, min_frames_count: 1, max_frames_count: max }
}

/// One timed parameter event in plain (CLAP) units.
#[derive(Clone, Copy)]
struct Ev {
    at: usize,
    id: ParamId,
    plain: f64,
}

/// Renders `input` through an activated processor with the given block
/// sizes, delivering each event at its sample offset inside its block.
/// Returns the output and the events the plugin sent back.
fn run(
    proc_: &mut StartedPluginAudioProcessor<TestHost>,
    input: &[Vec<f32>; 2],
    events: &[Ev],
    blocks: &[usize],
) -> ([Vec<f32>; 2], Vec<(u32, ParamId, f64)>, Vec<ProcessStatus>) {
    let n = input[0].len();
    let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
    let mut in_ports = AudioPorts::with_capacity(2, 1);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut from_plugin = Vec::new();
    let mut statuses = Vec::new();
    let mut pos = 0;
    let mut b = 0;
    let mut next_event = 0;
    while pos < n {
        let len = blocks[b % blocks.len()].min(n - pos);
        b += 1;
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
                from_plugin.push((e.header().time(), ParamId::from_id(v.param_id().unwrap().get()).unwrap(), v.value()));
            }
        }
        pos += len;
    }
    (out, from_plugin, statuses)
}

/// The same stream rendered directly by the engine.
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
    let l = eh_core::engine::test_noise(11, n).iter().enumerate().map(|(i, v)| if i < n / 3 { v * 0.4 } else { 0.0 }).collect();
    let r = eh_core::engine::test_noise(12, n).iter().enumerate().map(|(i, v)| if i < n / 3 { v * 0.4 } else { 0.0 }).collect();
    [l, r]
}

fn max_diff(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]) -> f32 {
    let d = |x: &[f32], y: &[f32]| x.iter().zip(y).fold(0.0f32, |m, (p, q)| m.max((p - q).abs()));
    d(&a[0], &b[0]).max(d(&a[1], &b[1]))
}

fn peak(a: &[Vec<f32>; 2]) -> f32 {
    a.iter().flat_map(|c| c.iter()).fold(0.0f32, |m, v| m.max(v.abs()))
}

// ---- Tests ----------------------------------------------------------------

#[test]
fn entry_factory_and_descriptor_have_the_stable_identity() {
    let entry = load_entry();
    let factory = entry.get_plugin_factory().expect("plugin factory");
    let descriptors: Vec<_> = factory.plugin_descriptors().collect();
    assert_eq!(descriptors.len(), 1, "exactly one plugin in the bundle");
    let d = &descriptors[0];
    assert_eq!(d.id().unwrap().to_str().unwrap(), "com.leo-aa88.event-horizon");
    assert_eq!(d.id().unwrap().to_str().unwrap(), eh_core::CLAP_ID);
    assert_eq!(d.name().unwrap().to_str().unwrap(), "Event Horizon");
    assert_eq!(d.vendor().unwrap().to_str().unwrap(), eh_core::VENDOR);
    assert_eq!(d.version().unwrap().to_str().unwrap(), eh_core::VERSION);
    let features: Vec<String> = d.features().map(|f| f.to_str().unwrap().to_owned()).collect();
    for f in ["audio-effect", "stereo", "reverb"] {
        assert!(features.iter().any(|x| x == f), "missing feature {f}: {features:?}");
    }
    assert!(!features.iter().any(|f| f == "instrument"));
    assert!(!d.id().unwrap().to_str().unwrap().contains("rawdawg"));
    // A wrong ID is refused by the factory.
    let info = HostInfo::new("h", "v", "https://example.invalid", "0").unwrap();
    let wrong = CString::new("com.example.not-this").unwrap();
    assert!(PluginInstance::<TestHost>::new(|_| HostShared(Default::default()), |_| HostMain(Default::default()), &entry, &wrong, &info)
        .is_err());
}

#[test]
fn ports_are_one_stereo_pair_and_parameters_match_the_schema() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut handle = inst.plugin.plugin_handle();
    let ports = handle.get_extension::<PluginAudioPorts>().expect("audio-ports extension");
    for is_input in [true, false] {
        assert_eq!(ports.count(&mut handle, is_input), 1);
        let mut buf = AudioPortInfoBuffer::new();
        let info = ports.get(&mut handle, 0, is_input, &mut buf).expect("port info");
        assert_eq!(info.channel_count, 2);
        assert!(info.flags.contains(AudioPortFlags::IS_MAIN));
        assert_eq!(info.port_type, Some(AudioPortType::STEREO));
        assert!(ports.get(&mut handle, 1, is_input, &mut buf).is_none());
    }
    assert_eq!(handle.get_extension::<PluginLatency>().expect("latency extension").get(&mut handle), 0);

    let params = handle.get_extension::<PluginParams>().expect("params extension");
    assert_eq!(params.count(&mut handle) as usize, PARAM_COUNT);
    let mut bypass = 0;
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        let mut buf = ParamInfoBuffer::new();
        let info = params.get_info(&mut handle, i as u32, &mut buf).expect("param info");
        assert_eq!(info.id.get(), d.id.id(), "{}", d.key);
        assert_eq!(std::str::from_utf8(info.name).unwrap().trim_end_matches('\0'), d.label);
        assert_eq!((info.min_value, info.max_value, info.default_value), (d.min, d.max, d.default), "{}", d.key);
        assert!(info.flags.contains(ParamInfoFlags::IS_AUTOMATABLE), "{}", d.key);
        assert_eq!(info.flags.contains(ParamInfoFlags::IS_STEPPED), d.is_stepped(), "{}", d.key);
        if info.flags.contains(ParamInfoFlags::IS_BYPASS) {
            bypass += 1;
            assert_eq!(d.id, ParamId::Bypass);
        }
        assert_eq!(params.get_value(&mut handle, info.id), Some(d.default), "{}", d.key);
        // Text both ways.
        let mut text = [0u8; 128];
        let shown = params.value_to_text(&mut handle, info.id, d.default, &mut text).expect("value_to_text");
        let shown = std::str::from_utf8(shown).unwrap().to_owned();
        assert_eq!(shown, d.format_plain(d.default), "{}", d.key);
        let back = params.text_to_value(&mut handle, info.id, &CString::new(shown.clone()).unwrap()).expect("text_to_value");
        assert!((back - d.default).abs() <= (d.max - d.min) * 0.01, "{} {shown} -> {back}", d.key);
    }
    assert_eq!(bypass, 1, "exactly one bypass parameter");
    let mut buf = ParamInfoBuffer::new();
    assert!(params.get_info(&mut handle, PARAM_COUNT as u32, &mut buf).is_none());
    assert_eq!(params.get_value(&mut handle, ClapId::new(999)), None);
}

#[test]
fn audio_and_sample_accurate_events_match_the_engine_for_any_block_size() {
    let entry = load_entry();
    let input = test_input(48_000);
    let events = [
        Ev { at: 100, id: ParamId::Decay, plain: 3.0 },
        Ev { at: 4_096, id: ParamId::Mode, plain: 2.0 },
        Ev { at: 4_097, id: ParamId::Shimmer, plain: 70.0 },
        Ev { at: 12_345, id: ParamId::Freeze, plain: 1.0 },
        Ev { at: 20_000, id: ParamId::Mix, plain: 0.0 },
        Ev { at: 30_001, id: ParamId::Mix, plain: 80.0 },
        Ev { at: 40_000, id: ParamId::Freeze, plain: 0.0 },
    ];
    let expected = reference(&ParamValues::default(), &input, &events);
    assert!(peak(&expected) > 0.01);
    for blocks in [&[256usize][..], &[1], &[17], &[64, 1024, 3, 511]] {
        let mut inst = instantiate(&entry);
        let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), config(1024)).expect("activate");
        let mut started = stopped.start_processing().expect("start_processing");
        let (out, from_plugin, _) = run(&mut started, &input, &events, blocks);
        let diff = max_diff(&out, &expected);
        println!("EH-13 CLAP blocks {blocks:?}: max abs difference to the engine reference {diff:e}");
        assert!(diff <= 1.0e-5, "blocks {blocks:?}: {diff}");
        assert!(from_plugin.is_empty(), "the plugin echoed host automation back: {from_plugin:?}");
        // The value the host can read follows the automation.
        let stopped = started.stop_processing();
        inst.plugin.deactivate(stopped);
        let mut handle = inst.plugin.plugin_handle();
        let params = handle.get_extension::<PluginParams>().unwrap();
        assert_eq!(params.get_value(&mut handle, ClapId::new(ParamId::Mix.id())), Some(80.0));
        assert_eq!(params.get_value(&mut handle, ClapId::new(ParamId::Mode.id())), Some(2.0));
    }
}

#[test]
fn tail_latency_status_and_freeze_notifications_are_truthful() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let counters = inst.counters.clone();
    let stopped = inst.plugin.activate(|_, _| HostAudio(counters.clone()), config(512)).expect("activate");
    let mut started = stopped.start_processing().unwrap();
    let tail = |p: &mut StartedPluginAudioProcessor<TestHost>| {
        let mut h = p.plugin_handle();
        h.get_extension::<PluginTail>().expect("tail extension").get(&mut h)
    };
    match tail(&mut started) {
        TailLength::Finite(n) => assert!(n > 48_000 && n < 60 * 48_000, "default tail {n} frames"),
        TailLength::Infinite => panic!("freeze is off: the tail must be finite"),
    }

    // Sound, then silence: the plugin keeps asking for process until its
    // tail is over, then reports Sleep.
    let input = test_input(24_000);
    let v = [Ev { at: 0, id: ParamId::Decay, plain: 0.5 }];
    let (_, _, statuses) = run(&mut started, &input, &v, &[512]);
    assert!(statuses.iter().all(|s| *s == ProcessStatus::Continue));
    let silence = [vec![0.0f32; 48_000 * 12], vec![0.0f32; 48_000 * 12]];
    let (out, _, statuses) = run(&mut started, &silence, &[], &[512]);
    assert_eq!(statuses.first(), Some(&ProcessStatus::Continue), "tail was cut off");
    assert_eq!(statuses.last(), Some(&ProcessStatus::Sleep), "plugin never went to sleep on silence");
    let first_sleep = statuses.iter().position(|s| *s == ProcessStatus::Sleep).unwrap();
    let residue = peak(&[out[0][first_sleep * 512..].to_vec(), out[1][first_sleep * 512..].to_vec()]);
    println!(
        "EH-13 CLAP: Sleep first reported after {:.2} s of silence; residue after that {:e}",
        first_sleep as f64 * 512.0 / FS,
        residue
    );
    assert!(residue < 1.0e-6, "Sleep was reported while still sounding ({residue})");

    // Freeze on: infinite tail, the host is told, and it never sleeps.
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 0);
    let (_, _, _) = run(&mut started, &input, &[Ev { at: 6_000, id: ParamId::Freeze, plain: 1.0 }], &[512]);
    assert_eq!(tail(&mut started), TailLength::Infinite);
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 1, "host was not notified that the tail changed");
    let (out, _, statuses) = run(&mut started, &silence, &[], &[512]);
    assert!(statuses.iter().all(|s| *s == ProcessStatus::Continue), "a frozen plugin must not sleep");
    let n = out[0].len();
    assert!(peak(&[out[0][n - 48_000..].to_vec(), out[1][n - 48_000..].to_vec()]) > 1.0e-4, "the held layer is silent");
    // Freeze off: finite again, host told again.
    let (_, _, _) = run(&mut started, &[vec![0.0; 9_600], vec![0.0; 9_600]], &[Ev { at: 10, id: ParamId::Freeze, plain: 0.0 }], &[512]);
    assert!(matches!(tail(&mut started), TailLength::Finite(_)));
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 2);
    inst.plugin.deactivate(started.stop_processing());
}

#[test]
fn bypass_parameter_crossfades_to_exact_dry() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), config(256)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let noise = eh_core::engine::test_noise(3, 48_000);
    let input = [noise.clone(), noise.iter().map(|v| -v).collect()];
    let (out, _, _) = run(&mut started, &input, &[Ev { at: 12_000, id: ParamId::Bypass, plain: 1.0 }], &[256]);
    assert_ne!(out[0][6_000], input[0][6_000], "wet signal expected before bypass");
    for i in 14_000..48_000 {
        assert_eq!((out[0][i], out[1][i]), (input[0][i], input[1][i]), "sample {i} is not dry while bypassed");
    }
    inst.plugin.deactivate(started.stop_processing());
}

fn save(inst: &mut Instance) -> Vec<u8> {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().expect("state extension");
    let mut bytes = Vec::new();
    state.save(&mut handle, &mut bytes).expect("state.save");
    bytes
}

fn load(inst: &mut Instance, bytes: &[u8]) -> bool {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().unwrap();
    state.load(&mut handle, &mut std::io::Cursor::new(bytes)).is_ok()
}

fn value(inst: &mut Instance, id: ParamId) -> f64 {
    let mut handle = inst.plugin.plugin_handle();
    let params = handle.get_extension::<PluginParams>().unwrap();
    params.get_value(&mut handle, ClapId::new(id.id())).unwrap()
}

#[test]
fn state_roundtrips_and_malformed_state_is_rejected_atomically() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    // Move some parameters with real automation, then save.
    let events = [
        Ev { at: 0, id: ParamId::Mode, plain: 9.0 },
        Ev { at: 1, id: ParamId::Decay, plain: 33.0 },
        Ev { at: 2, id: ParamId::Seed, plain: 4242.0 },
        Ev { at: 3, id: ParamId::Root, plain: 45.0 },
        Ev { at: 4, id: ParamId::Mix, plain: 100.0 },
    ];
    let stopped = a.plugin.activate(|_, _| HostAudio(a.counters.clone()), config(512)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    run(&mut started, &test_input(4_800), &events, &[512]);
    a.plugin.deactivate(started.stop_processing());
    let bytes = save(&mut a);
    let parsed = EhState::from_bytes(&bytes).expect("saved state is the canonical document");
    assert_eq!(parsed.params.plain(ParamId::Seed), 4242.0);
    assert_eq!(parsed.params.plain(ParamId::Mode), 9.0);
    assert!(bytes.len() < 32 * 1024, "state contains no audio: {} bytes", bytes.len());

    // A fresh instance restored from it reads back every value and renders
    // exactly what the engine renders from those values.
    let mut b = instantiate(&entry);
    assert_eq!(b.counters.rescans.load(Ordering::Relaxed), 0);
    assert!(load(&mut b, &bytes));
    assert_eq!(b.counters.rescans.load(Ordering::Relaxed), 1, "after a state load the host must be asked to rescan parameter values");
    for d in DESCRIPTORS.iter() {
        assert!((value(&mut b, d.id) - parsed.params.plain(d.id)).abs() < 1e-9, "{}", d.key);
    }
    let input = test_input(24_000);
    let stopped = b.plugin.activate(|_, _| HostAudio(b.counters.clone()), config(512)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let (out, _, _) = run(&mut started, &input, &[], &[512]);
    assert!(max_diff(&out, &reference(&parsed.params, &input, &[])) <= 1.0e-5);

    // Rejected documents: error, and nothing changes.
    let text = String::from_utf8(bytes.clone()).unwrap();
    let rejects: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"not a state".to_vec(),
        text.replace("\"version\": 1", "\"version\": 7").into_bytes(),
        text.replace("event-horizon-state", "event-horizon-preset").into_bytes(),
        text.replace(eh_core::CLAP_ID, "com.other.plugin").into_bytes(),
        bytes[..bytes.len() / 2].to_vec(),
        vec![b' '; eh_core::state::MAX_STATE_BYTES + 100],
    ];
    b.plugin.deactivate(started.stop_processing());
    let rescans = b.counters.rescans.load(Ordering::Relaxed);
    for (i, r) in rejects.iter().enumerate() {
        assert!(!load(&mut b, r), "malformed state {i} was accepted");
        assert_eq!(b.counters.rescans.load(Ordering::Relaxed), rescans, "a rejected state must not trigger a rescan");
        assert_eq!(save(&mut b), bytes, "malformed state {i} changed the plugin");
    }

    // A state saved with Freeze on reopens armed: infinite tail, silent
    // until real input arrives, then it holds.
    let mut frozen = parsed.clone();
    frozen.params.set_plain(ParamId::Freeze, 1.0);
    frozen.params.set_plain(ParamId::Spectral, 100.0);
    let mut c = instantiate(&entry);
    assert!(load(&mut c, &frozen.to_bytes()));
    let stopped = c.plugin.activate(|_, _| HostAudio(c.counters.clone()), config(512)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let silence = [vec![0.0f32; 48_000], vec![0.0f32; 48_000]];
    let (out, _, statuses) = run(&mut started, &silence, &[], &[512]);
    assert_eq!(peak(&out), 0.0, "armed freeze made sound from silence");
    assert!(statuses.iter().all(|s| *s == ProcessStatus::Continue), "armed freeze must keep processing");
    let mut h = started.plugin_handle();
    assert_eq!(h.get_extension::<PluginTail>().unwrap().get(&mut h), TailLength::Infinite);
    run(&mut started, &test_input(48_000), &[], &[512]);
    let (held, _, _) = run(&mut started, &[vec![0.0f32; 96_000 * 4], vec![0.0f32; 96_000 * 4]], &[], &[512]);
    let n = held[0].len();
    assert!(peak(&[held[0][n - 48_000..].to_vec(), held[1][n - 48_000..].to_vec()]) > 1.0e-4, "armed freeze did not hold the first sound");
    c.plugin.deactivate(started.stop_processing());
}

#[test]
fn state_loaded_while_active_reaches_the_running_engine() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let wet = EhState { params: ParamValues::default().with(ParamId::Mix, 100.0).with(ParamId::Decay, 2.0), ..Default::default() };
    let dry = EhState { params: ParamValues::default().with(ParamId::Mix, 0.0), ..Default::default() };
    assert!(load(&mut inst, &wet.to_bytes()));
    let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), config(256)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let noise = eh_core::engine::test_noise(8, 24_000);
    let input = [noise.clone(), noise];
    let (out, _, _) = run(&mut started, &input, &[], &[256]);
    assert_ne!(out[0][20_000], input[0][20_000]);
    // The host restores another state on its main thread while audio runs
    // (rawDAWg does this on undo). It applies at the next block boundary.
    assert!(load(&mut inst, &dry.to_bytes()));
    let (out, _, _) = run(&mut started, &input, &[], &[256]);
    for i in 12_000..24_000 {
        assert_eq!(out[0][i], input[0][i], "restored Mix 0 did not reach the engine");
    }
    inst.plugin.deactivate(started.stop_processing());
}

#[test]
fn flush_updates_parameters_while_inactive() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut ev = EventBuffer::new();
    ev.push(&ParamValueEvent::new(0, ClapId::new(ParamId::Decay.id()), Pckn::match_all(), 77.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(ParamId::Mode.id()), Pckn::match_all(), 4.4));
    ev.push(&ParamValueEvent::new(0, ClapId::new(ParamId::Size.id()), Pckn::match_all(), f64::NAN));
    ev.push(&ParamValueEvent::new(0, ClapId::new(ParamId::Mix.id()), Pckn::match_all(), 1.0e9));
    ev.push(&ParamValueEvent::new(0, ClapId::new(4242), Pckn::match_all(), 1.0));
    let mut out = EventBuffer::new();
    {
        let mut handle = inst.plugin.inactive_plugin_handle().expect("plugin is inactive");
        let params = handle.get_extension::<PluginParams>().unwrap();
        params.flush(&mut handle, &InputEvents::from_buffer(&ev), &mut OutputEvents::from_buffer(&mut out));
    }
    assert_eq!(value(&mut inst, ParamId::Decay), 77.0);
    assert_eq!(value(&mut inst, ParamId::Mode), 4.0, "enum values round");
    assert_eq!(value(&mut inst, ParamId::Size), 1.6, "NaN is ignored");
    assert_eq!(value(&mut inst, ParamId::Mix), 100.0, "out-of-range is clamped");
    assert_eq!(out.len(), 0);
    // The values are used when the plugin is activated afterwards.
    let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), config(256)).unwrap();
    let mut started = stopped.start_processing().unwrap();
    let input = test_input(12_000);
    let (got, _, _) = run(&mut started, &input, &[], &[256]);
    let want =
        reference(&ParamValues::default().with(ParamId::Decay, 77.0).with(ParamId::Mode, 4.0).with(ParamId::Mix, 100.0), &input, &[]);
    assert!(max_diff(&got, &want) <= 1.0e-5);
    inst.plugin.deactivate(started.stop_processing());
}

#[test]
fn unsupported_configurations_are_refused() {
    let entry = load_entry();
    for rate in [500.0, 1_000_000.0, 0.0] {
        let mut inst = instantiate(&entry);
        let cfg = PluginAudioConfiguration { sample_rate: rate, min_frames_count: 1, max_frames_count: 256 };
        assert!(inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), cfg).is_err(), "sample rate {rate} was accepted");
    }
    // Supported rates all activate, and can be re-activated.
    for rate in [8_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 192_000.0, 384_000.0] {
        let mut inst = instantiate(&entry);
        for _ in 0..2 {
            let cfg = PluginAudioConfiguration { sample_rate: rate, min_frames_count: 1, max_frames_count: 8192 };
            let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), cfg).unwrap_or_else(|e| panic!("{rate}: {e}"));
            inst.plugin.deactivate(stopped);
        }
    }
}

#[test]
fn instances_are_independent_and_reset_clears_audio() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    let mut b = instantiate(&entry);
    let sa = a.plugin.activate(|_, _| HostAudio(a.counters.clone()), config(256)).unwrap();
    let sb = b.plugin.activate(|_, _| HostAudio(b.counters.clone()), config(256)).unwrap();
    let (mut pa, mut pb) = (sa.start_processing().unwrap(), sb.start_processing().unwrap());
    let input = test_input(24_000);
    let silence = [vec![0.0f32; 24_000], vec![0.0f32; 24_000]];
    let wet = [Ev { at: 0, id: ParamId::Mix, plain: 100.0 }];
    let (out_a, _, _) = run(&mut pa, &input, &wet, &[256]);
    let (out_b, _, _) = run(&mut pb, &silence, &wet, &[256]);
    assert!(peak(&out_a) > 0.01);
    assert_eq!(peak(&out_b), 0.0, "instance B heard instance A");
    assert_eq!(value(&mut b, ParamId::Mix), 100.0);

    // reset(): the tail is gone at once.
    pa.reset();
    let (after, _, _) = run(&mut pa, &silence, &[], &[256]);
    assert_eq!(peak(&after), 0.0, "reset left a tail behind");
    a.plugin.deactivate(pa.stop_processing());
    b.plugin.deactivate(pb.stop_processing());
}

#[test]
fn editor_edits_reach_the_engine_and_the_host_as_gestures_without_allocating() {
    use event_horizon_clap::{drain_editor, editor_port, Core};
    let core = Arc::new(Core::detached());
    let port = editor_port(&core);
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &ParamValues::default()).unwrap();
    let mut renotify = [false; PARAM_COUNT];

    // The editor (any thread) makes a gesture.
    port.begin(ParamId::Decay);
    port.set(ParamId::Decay, 0.25);
    port.set(ParamId::Decay, 0.75);
    port.end(ParamId::Decay);
    // Visible to get_value/state at once.
    assert_eq!(core.params.get(ParamId::Decay), 0.75);

    let mut buf = EventBuffer::with_capacity(64);
    let (_, heap) = alloc_guard::guarded(|| {
        let mut out = OutputEvents::from_buffer(&mut buf);
        drain_editor(&core, &mut engine, 0, &mut renotify, &mut out, 0);
    });
    assert_eq!(heap, alloc_guard::HeapUse::NONE, "draining editor edits allocated on the audio thread");
    assert!((engine.values().get(ParamId::Decay) - 0.75).abs() < 1e-12);
    let kinds: Vec<&str> = buf
        .iter()
        .map(|e| match e.as_core_event() {
            Some(CoreEventSpace::ParamGestureBegin(_)) => "begin",
            Some(CoreEventSpace::ParamValue(_)) => "value",
            Some(CoreEventSpace::ParamGestureEnd(_)) => "end",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["begin", "value", "value", "end"]);
    let values: Vec<f64> = buf
        .iter()
        .filter_map(|e| if let Some(CoreEventSpace::ParamValue(v)) = e.as_core_event() { Some(v.value()) } else { None })
        .collect();
    let d = ParamId::Decay.desc();
    assert!((values[1] - d.to_plain(0.75)).abs() < 1e-6, "host receives plain values: {values:?}");
    let _ = (ParamGestureBeginEvent::new(0, ClapId::new(1)), ParamGestureEndEvent::new(0, ClapId::new(1)));

    // Overload: far more edits than the queue holds. Nothing is lost and
    // order is kept; the surplus waits on the non-real-time side.
    let total = 10_000usize;
    for k in 0..total {
        port.set(ParamId::Mix, (k % 1000) as f64 / 1000.0);
    }
    let mut seen = 0usize;
    let mut last = -1.0f64;
    let mut rounds = 0;
    while seen < total {
        let mut out_buf = EventBuffer::with_capacity(4096);
        {
            let mut out = OutputEvents::from_buffer(&mut out_buf);
            drain_editor(&core, &mut engine, 0, &mut renotify, &mut out, 0);
        }
        for e in out_buf.iter() {
            if let Some(CoreEventSpace::ParamValue(v)) = e.as_core_event() {
                let expect = (seen % 1000) as f64 / 10.0;
                assert!((v.value() - expect).abs() < 1e-6, "event {seen}: {} != {expect}", v.value());
                last = v.value();
                seen += 1;
            }
        }
        // The editor's next call (or the main-thread service) moves the backlog on.
        port.begin(ParamId::Mix);
        rounds += 1;
        assert!(rounds < 1000, "edits were lost: {seen}/{total}");
    }
    assert!((last - 99.9).abs() < 1e-6);
    assert!((engine.values().get(ParamId::Mix) - 0.999).abs() < 1e-9);
}

#[test]
fn processing_through_the_abi_does_not_allocate() {
    // The plugin is linked into this test binary here (same entry point,
    // same code) so that its allocations go through the counting allocator.
    // SAFETY: `clap_entry` is this crate's own valid CLAP entry descriptor.
    let entry =
        unsafe { PluginEntry::load_from_raw(&event_horizon_clap::clap_entry, &CString::new("/in-process/event-horizon.clap").unwrap()) }
            .expect("in-process entry");
    let mut inst = instantiate(&entry);
    let stopped = inst.plugin.activate(|_, _| HostAudio(inst.counters.clone()), config(1024)).unwrap();
    let mut started = stopped.start_processing().unwrap();

    let n = 1024;
    let noise = eh_core::engine::test_noise(1, n);
    let (mut il, mut ir) = (noise.clone(), noise);
    let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut in_ports = AudioPorts::with_capacity(2, 1);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut ev_buf = EventBuffer::with_capacity(64);
    let mut out_buf = EventBuffer::with_capacity(64);
    let maxed: Vec<(ParamId, f64)> = vec![
        (ParamId::GrainAmount, 100.0),
        (ParamId::Shimmer, 100.0),
        (ParamId::Resonance, 100.0),
        (ParamId::Gravity, 100.0),
        (ParamId::TimeWarp, 100.0),
        (ParamId::Chaos, 100.0),
        (ParamId::Density, 100.0),
    ];
    let mut total = alloc_guard::HeapUse::NONE;
    for block in 0..200 {
        ev_buf.clear();
        out_buf.clear();
        if block == 0 {
            for (id, plain) in &maxed {
                ev_buf.push(&ParamValueEvent::new(0, ClapId::new(id.id()), Pckn::match_all(), *plain));
            }
        }
        if block % 20 == 5 {
            ev_buf.push(&ParamValueEvent::new(17, ClapId::new(ParamId::Mode.id()), Pckn::match_all(), (block / 20 % 10) as f64));
            ev_buf.push(&ParamValueEvent::new(300, ClapId::new(ParamId::Freeze.id()), Pckn::match_all(), ((block / 20) % 2) as f64));
        }
        let in_audio = in_ports.with_input_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_input_only([InputChannel::variable(&mut il), InputChannel::variable(&mut ir)]),
        }]);
        let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([ol.as_mut_slice(), or.as_mut_slice()]),
        }]);
        let in_events = InputEvents::from_buffer(&ev_buf);
        let mut out_events = OutputEvents::from_buffer(&mut out_buf);
        let (status, heap) = alloc_guard::guarded(|| started.process(&in_audio, &mut out_audio, &in_events, &mut out_events, None, None));
        status.expect("process");
        total = alloc_guard::HeapUse { allocs: total.allocs + heap.allocs, frees: total.frees + heap.frees };
    }
    let (_, heap) = alloc_guard::guarded(|| started.reset());
    assert_eq!(heap, alloc_guard::HeapUse::NONE, "reset allocated");
    assert_eq!(total, alloc_guard::HeapUse::NONE, "process allocated or freed on the audio thread");
    assert!(ol.iter().any(|v| *v != 0.0));
    inst.plugin.deactivate(started.stop_processing());
}
