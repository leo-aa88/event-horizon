//! ABI smoke test of *packaged* plugin binaries: loads each artifact from
//! disk the way a host does, checks the exported entry points and identity,
//! processes audio and compares it with the engine.
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform

use crate::{Args, Res};
use clack_host::events::io::EventBuffer;
use clack_host::prelude::*;
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::ParamValues;
use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{ComPtr, Interface};

const FS: f64 = 48_000.0;
const FRAMES: usize = 24_000;
const BLOCK: usize = 480;

fn test_input() -> [Vec<f32>; 2] {
    [
        eh_core::engine::test_noise(21, FRAMES).iter().map(|v| v * 0.3).collect(),
        eh_core::engine::test_noise(22, FRAMES).iter().map(|v| v * 0.3).collect(),
    ]
}

fn reference(input: &[Vec<f32>; 2]) -> [Vec<f32>; 2] {
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: BLOCK }, &ParamValues::default()).expect("valid spec");
    let mut out = input.clone();
    let (l, r) = out.split_at_mut(1);
    e.process(&mut l[0], &mut r[0]);
    out
}

fn max_diff(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]) -> f32 {
    a.iter().zip(b.iter()).flat_map(|(x, y)| x.iter().zip(y.iter())).fold(0.0f32, |m, (p, q)| m.max((p - q).abs()))
}

struct Shared;
impl<'a> SharedHandler<'a> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}
struct SmokeHost;
impl HostHandlers for SmokeHost {
    type Shared<'a> = Shared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

fn smoke_clap(path: &Path, version: &str) -> Res<()> {
    println!("CLAP  {}", path.display());
    // SAFETY: loads the plugin binary the user asked to verify; a broken
    // file fails to load or fails the checks below.
    let entry = unsafe { PluginEntry::load(path) }?;
    println!("  ok  clap_entry exported and initialised");
    let factory = entry.get_plugin_factory().ok_or("no plugin factory")?;
    let ids: Vec<String> = factory.plugin_descriptors().filter_map(|d| d.id().map(|i| i.to_string_lossy().into_owned())).collect();
    if ids != [eh_core::CLAP_ID] {
        return Err(format!("unexpected plugin IDs {ids:?}").into());
    }
    println!("  ok  one plugin, id {}", ids[0]);
    let reported: Vec<String> =
        factory.plugin_descriptors().filter_map(|d| d.version().map(|v| v.to_string_lossy().into_owned())).collect();
    if reported != [version] {
        return Err(format!("the plugin reports version {reported:?}, expected {version}").into());
    }
    println!("  ok  reports version {version}");
    let info = HostInfo::new("eh-abi-smoke", "event-horizon", "https://example.invalid", "0")?;
    let mut plugin = PluginInstance::<SmokeHost>::new(|_| Shared, |_| (), &entry, &CString::new(eh_core::CLAP_ID)?, &info)?;
    let cfg = PluginAudioConfiguration { sample_rate: FS, min_frames_count: 1, max_frames_count: BLOCK as u32 };
    let mut proc_ = plugin.activate(|_, _| (), cfg)?.start_processing()?;
    let input = test_input();
    let mut out = [vec![0.0f32; FRAMES], vec![0.0f32; FRAMES]];
    let mut in_ports = AudioPorts::with_capacity(2, 1);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    for pos in (0..FRAMES).step_by(BLOCK) {
        let (mut il, mut ir) = (input[0][pos..pos + BLOCK].to_vec(), input[1][pos..pos + BLOCK].to_vec());
        let (ol, or) = out.split_at_mut(1);
        let in_audio = in_ports.with_input_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_input_only([InputChannel::variable(&mut il), InputChannel::variable(&mut ir)]),
        }]);
        let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([&mut ol[0][pos..pos + BLOCK], &mut or[0][pos..pos + BLOCK]]),
        }]);
        let (ev_in, mut ev_out) = (EventBuffer::new(), EventBuffer::new());
        proc_.process(
            &in_audio,
            &mut out_audio,
            &InputEvents::from_buffer(&ev_in),
            &mut OutputEvents::from_buffer(&mut ev_out),
            None,
            None,
        )?;
    }
    plugin.deactivate(proc_.stop_processing());
    let diff = max_diff(&out, &reference(&input));
    if diff > 1.0e-5 {
        return Err(format!("audio differs from the engine reference by {diff}").into());
    }
    println!("  ok  activated at 48 kHz, processed {FRAMES} frames, max difference to engine {diff:e}");
    Ok(())
}

/// Resolves a `.vst3` bundle directory to the binary inside it.
fn vst3_binary(path: &Path) -> Res<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("bad bundle name")?;
    let (arch, ext) = if cfg!(windows) { ("x86_64-win", "vst3") } else { ("x86_64-linux", "so") };
    let inner = path.join("Contents").join(arch).join(format!("{stem}.{ext}"));
    if inner.is_file() {
        Ok(inner)
    } else {
        Err(format!("bundle layout is wrong: {} not found", inner.display()).into())
    }
}

fn smoke_vst3(path: &Path, version: &str) -> Res<()> {
    let binary = vst3_binary(path)?;
    println!("VST3  {}", binary.display());
    // SAFETY: loads the plugin binary the user asked to verify and calls its
    // documented entry points with their documented signatures; every COM
    // call below passes valid pointers to live locals.
    unsafe {
        let lib = libloading::Library::new(&binary)?;
        #[cfg(not(windows))]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> = lib.get(b"ModuleEntry\0")?;
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ModuleExit\0")?;
            if !entry(std::ptr::null_mut()) {
                return Err("ModuleEntry returned false".into());
            }
            println!("  ok  ModuleEntry / ModuleExit exported");
        }
        #[cfg(windows)]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"InitDll\0")?;
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ExitDll\0")?;
            if !entry() {
                return Err("InitDll returned false".into());
            }
            println!("  ok  InitDll / ExitDll exported");
        }
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> = lib.get(b"GetPluginFactory\0")?;
        let factory = ComPtr::from_raw(get()).ok_or("GetPluginFactory returned null")?;
        if factory.countClasses() != 2 {
            return Err("expected two classes".into());
        }
        let mut info: PClassInfo = std::mem::zeroed();
        factory.getClassInfo(0, &mut info);
        if info.cid != event_horizon_vst3::PROCESSOR_CID {
            return Err("processor class ID differs from the recorded constant".into());
        }
        factory.getClassInfo(1, &mut info);
        if info.cid != event_horizon_vst3::CONTROLLER_CID {
            return Err("controller class ID differs from the recorded constant".into());
        }
        println!("  ok  GetPluginFactory: 2 classes with the recorded class IDs");
        let factory2 = factory.cast::<IPluginFactory2>().ok_or("no IPluginFactory2")?;
        for index in 0..2 {
            let mut info2: PClassInfo2 = std::mem::zeroed();
            if factory2.getClassInfo2(index, &mut info2) != kResultOk {
                return Err("getClassInfo2 failed".into());
            }
            let reported: String = info2.version.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect();
            if reported != version {
                return Err(format!("class {index} reports version {reported:?}, expected {version}").into());
            }
        }
        println!("  ok  both classes report version {version}");
        drop(factory2);

        let mut obj: *mut c_void = std::ptr::null_mut();
        let iid = std::ptr::from_ref(&IComponent::IID).cast();
        if factory.createInstance(event_horizon_vst3::PROCESSOR_CID.as_ptr(), iid, &mut obj) != kResultOk {
            return Err("createInstance(processor) failed".into());
        }
        let component = ComPtr::from_raw(obj as *mut IComponent).ok_or("null component")?;
        let processor = component.cast::<IAudioProcessor>().ok_or("no IAudioProcessor")?;
        component.initialize(std::ptr::null_mut());
        let (mut i, mut o) = (SpeakerArr::kStereo, SpeakerArr::kStereo);
        if processor.setBusArrangements(&mut i, 1, &mut o, 1) != kResultTrue {
            return Err("stereo arrangement refused".into());
        }
        let mut setup = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: BLOCK as i32,
            sampleRate: FS,
        };
        if processor.setupProcessing(&mut setup) != kResultOk
            || component.setActive(1) != kResultOk
            || processor.setProcessing(1) != kResultOk
        {
            return Err("activation failed".into());
        }
        let input = test_input();
        let mut out = [vec![0.0f32; FRAMES], vec![0.0f32; FRAMES]];
        for pos in (0..FRAMES).step_by(BLOCK) {
            let (mut il, mut ir) = (input[0][pos..pos + BLOCK].to_vec(), input[1][pos..pos + BLOCK].to_vec());
            let mut in_ptrs = [il.as_mut_ptr(), ir.as_mut_ptr()];
            let mut out_ptrs = [out[0][pos..].as_mut_ptr(), out[1][pos..].as_mut_ptr()];
            let mut ib = AudioBusBuffers {
                numChannels: 2,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: in_ptrs.as_mut_ptr() },
            };
            let mut ob = AudioBusBuffers {
                numChannels: 2,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() },
            };
            let mut data = ProcessData {
                processMode: 0,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                numSamples: BLOCK as i32,
                numInputs: 1,
                numOutputs: 1,
                inputs: &mut ib,
                outputs: &mut ob,
                inputParameterChanges: std::ptr::null_mut(),
                outputParameterChanges: std::ptr::null_mut(),
                inputEvents: std::ptr::null_mut(),
                outputEvents: std::ptr::null_mut(),
                processContext: std::ptr::null_mut(),
            };
            if processor.process(&mut data) != kResultOk {
                return Err("process failed".into());
            }
        }
        processor.setProcessing(0);
        component.setActive(0);
        component.terminate();
        let diff = max_diff(&out, &reference(&input));
        if diff > 1.0e-5 {
            return Err(format!("audio differs from the engine reference by {diff}").into());
        }
        println!("  ok  activated at 48 kHz, processed {FRAMES} frames, max difference to engine {diff:e}");
        drop(processor);
        drop(component);
        drop(factory);
        drop(lib);
    }
    Ok(())
}

pub fn smoke(args: &Args) -> Res<()> {
    let clap = args.get("--clap");
    let vst3 = args.get("--vst3");
    if clap.is_none() && vst3.is_none() {
        return Err("give --clap <file> and/or --vst3 <bundle or file>".into());
    }
    // The version the binaries must report: the release version when given,
    // otherwise the version of this workspace.
    let version = args.get("--expect-version").unwrap_or(eh_core::VERSION);
    if let Some(p) = clap {
        smoke_clap(Path::new(p), version)?;
    }
    if let Some(p) = vst3 {
        smoke_vst3(Path::new(p), version)?;
    }
    println!("ABI smoke test passed");
    Ok(())
}
