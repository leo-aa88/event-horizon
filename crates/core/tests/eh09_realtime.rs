//! EH-09: real-time discipline. No heap activity on the audio path, bounded
//! memory, explicit rejection of unsupported specs, independent instances.

mod common;
use common::*;
use eh_core::engine::{PrepareError, MAX_BLOCK, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};
use eh_core::MODE_COUNT;

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;
use alloc_guard::{guarded, HeapUse};

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

#[test]
fn the_guard_itself_detects_heap_use() {
    let (_, used) = guarded(|| {
        let v: Vec<u8> = Vec::with_capacity(4096);
        std::hint::black_box(&v);
    });
    assert_eq!(
        used,
        HeapUse {
            allocs: 1,
            frees: 1
        }
    );
    let (_, none) = guarded(|| std::hint::black_box(1 + 1));
    assert_eq!(none, HeapUse::NONE);
}

#[test]
fn audio_path_never_touches_the_heap() {
    for mode in 0..MODE_COUNT {
        let v = maxed(mode);
        let mut e = engine(&v);
        let mut input = signals::noise_burst(FSF, 3.0, 3.0, 0.5, mode as u64);
        let restore_to = ParamValues::default()
            .with(P::Mode, ((mode + 3) % 10) as f64)
            .with(P::Freeze, 1.0);
        let (_, used) = guarded(|| {
            let n = input.len();
            let mut pos = 0;
            let mut k = 0usize;
            while pos < n {
                let block = [1usize, 64, 256, 1024, 17][k % 5].min(n - pos);
                // Parameter events, including the ones with transitions:
                // mode change (profile morph + read-head crossfade), size
                // jump, freeze capture and release, seed, bypass.
                match k % 40 {
                    3 => e.set_param(P::Mode, ((mode + k) % 10) as f64 / 9.0),
                    7 => e.set_param(P::Size, if k % 80 < 40 { 0.0 } else { 1.0 }),
                    11 => e.set_param(P::Freeze, 1.0),
                    19 => e.set_param(P::Freeze, 0.0),
                    23 => e.set_param(P::Seed, (k % 97) as f64 / 97.0),
                    27 => e.set_param(P::Bypass, 1.0),
                    29 => e.set_param(P::Bypass, 0.0),
                    31 => e.set_param(P::Root, (k % 13) as f64 / 13.0),
                    33 => e.restore(&restore_to),
                    35 => e.restore(&v),
                    _ => {}
                }
                e.process(
                    &mut input.l[pos..pos + block],
                    &mut input.r[pos..pos + block],
                );
                let _ = e.take_meter();
                let _ = e.tail();
                let _ = e.is_quiet();
                let _ = e.freeze_status();
                pos += block;
                k += 1;
            }
            // Tail processing on silence, then a reset, then more audio.
            let mut l = [0.0f32; 512];
            let mut r = [0.0f32; 512];
            for _ in 0..40 {
                e.process(&mut l, &mut r);
            }
            e.reset();
            for _ in 0..40 {
                l.fill(0.25);
                r.fill(-0.25);
                e.process(&mut l, &mut r);
            }
        });
        assert_eq!(
            used,
            HeapUse::NONE,
            "mode {mode}: heap activity on the audio path"
        );
        let m = e.take_meter();
        assert_eq!(m.poison_resets, 0);
    }
}

#[test]
fn grains_and_fft_were_really_running_under_the_guard() {
    // Guard against a vacuous pass: the same workload must spawn grains and
    // complete spectral frames.
    let mut e = engine(&maxed(3));
    let mut input = signals::noise_burst(FSF, 2.0, 2.0, 0.5, 1);
    let mut peak_grains = 0;
    let (_, used) = guarded(|| {
        for (l, r) in input.l.chunks_mut(256).zip(input.r.chunks_mut(256)) {
            e.process(l, r);
            peak_grains = peak_grains.max(e.take_meter().grains);
        }
        e.set_param(P::Freeze, 1.0);
        let (mut l, mut r) = ([0.1f32; 4096], [0.1f32; 4096]);
        e.process(&mut l, &mut r);
    });
    assert_eq!(used, HeapUse::NONE);
    assert!(peak_grains >= 8, "no dense grain activity: {peak_grains}");
    assert_eq!(
        e.freeze_status(),
        FreezeStatus::Frozen,
        "no spectral frame completed"
    );
}

#[test]
fn unsupported_specs_are_rejected_explicitly() {
    let v = ParamValues::default();
    let try_spec = |sample_rate: f64, max_block: usize| {
        Engine::new(
            PrepareSpec {
                sample_rate,
                max_block,
            },
            &v,
        )
    };
    for sr in [
        0.0,
        -1.0,
        8_000.0,
        16_000.0,
        MIN_SAMPLE_RATE - 1.0,
        MAX_SAMPLE_RATE + 1.0,
        768_000.0,
        f64::NAN,
        f64::INFINITY,
    ] {
        match try_spec(sr, 256) {
            Err(PrepareError::UnsupportedSampleRate(_)) => {}
            other => panic!("sample rate {sr} was not rejected: {:?}", other.map(|_| ())),
        }
    }
    for mb in [0usize, MAX_BLOCK + 1, usize::MAX] {
        match try_spec(48_000.0, mb) {
            Err(PrepareError::UnsupportedBlockSize(_)) => {}
            other => panic!("block size {mb} was not rejected: {:?}", other.map(|_| ())),
        }
    }
    assert!(
        format!("{}", PrepareError::UnsupportedSampleRate(1.0)).contains("unsupported sample rate")
    );
}

#[test]
fn every_supported_rate_prepares_within_the_memory_budget_and_renders() {
    const MIB: f64 = 1024.0 * 1024.0;
    for (rate, budget_mib) in [
        (22_050.0, 64.0),
        (44_100.0, 64.0),
        (48_000.0, 64.0),
        (88_200.0, 64.0),
        (96_000.0, 64.0),
        (176_400.0, 64.0),
        (192_000.0, 64.0),
        (352_800.0, 128.0),
        (384_000.0, 128.0),
    ] {
        let v = maxed(5);
        let mut e = Engine::new(
            PrepareSpec {
                sample_rate: rate,
                max_block: 8192,
            },
            &v,
        )
        .unwrap();
        let mib = e.memory_bytes() as f64 / MIB;
        println!("EH-09 memory at {rate} Hz: {mib:.1} MiB preallocated (budget {budget_mib} MiB)");
        assert!(
            mib <= budget_mib,
            "{rate} Hz: {mib:.1} MiB exceeds {budget_mib} MiB"
        );
        let n = (rate * 0.5) as usize;
        let mut buf = Stereo {
            l: vec![0.0; n],
            r: vec![0.0; n],
        };
        buf.l[0] = 1.0;
        buf.r[0] = 1.0;
        let (_, used) = guarded(|| e.process(&mut buf.l, &mut buf.r));
        assert_eq!(used, HeapUse::NONE, "{rate} Hz");
        assert!(buf.all_finite() && buf.rms() > 0.0, "{rate} Hz: no output");
        assert_eq!(e.latency_samples(), 0);
    }
}

#[test]
fn instances_are_independent() {
    let va = maxed(2).with(P::Seed, 11.0);
    let vb = ParamValues::default()
        .with(P::Mode, 7.0)
        .with(P::Mix, 100.0)
        .with(P::Seed, 22.0);
    let ia = chord(2.0);
    let ib = signals::noise_burst(FSF, 1.0, 2.0, 0.4, 5);
    let alone_a = render(&va, &ia);
    let alone_b = render(&vb, &ib);

    // Interleave two live instances block by block, with different events.
    let mut ea = engine(&va);
    let mut eb = engine(&vb);
    let mut oa = ia.clone();
    let mut ob = ib.clone();
    for (k, pos) in (0..ia.len()).step_by(256).enumerate() {
        let end = (pos + 256).min(ia.len());
        if k == 40 {
            eb.set_param(P::Freeze, 1.0);
            eb.set_param(P::Freeze, 0.0);
        }
        ea.process(&mut oa.l[pos..end], &mut oa.r[pos..end]);
        eb.process(&mut ob.l[pos..end], &mut ob.r[pos..end]);
    }
    assert_same(&oa, &alone_a, "instance A was affected by instance B");
    // B received an extra event, so it legitimately differs from its solo
    // run after that point but must match before it.
    assert_same(
        &ob.slice(0..40 * 256),
        &alone_b.slice(0..40 * 256),
        "instance B before its own event",
    );
}

#[test]
fn reprepare_and_reset_start_clean() {
    let v = wet();
    let input = chord(1.5);
    let first = render(&v, &input);
    // "Deactivate/reactivate": a new engine from the same values.
    let again = render(&v, &input);
    assert_same(&first, &again, "re-prepared instance");
    // A different rate in between, then back.
    let _ = analysis::render(&v, 96_000.0, &input);
    assert_same(
        &render(&v, &input),
        &first,
        "prepare at another rate leaked state",
    );
    // Reset in the middle of a tail leaves no residue.
    let mut e = engine(&v);
    let _ = analysis::render_with(&mut e, &input, &[], &[256]);
    e.reset();
    let mut quiet = Stereo::silence(s(0.5));
    e.process(&mut quiet.l, &mut quiet.r);
    assert_eq!(quiet.peak(), 0.0);
}

/// The audio path is built only from the engine and `dsp` modules. They
/// must not contain blocking, logging, formatting or panicking constructs
/// outside their unit tests.
#[test]
fn audio_modules_contain_no_blocking_or_formatting_constructs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![root.join("engine.rs"), root.join("rt.rs")];
    for entry in std::fs::read_dir(root.join("dsp")).unwrap() {
        files.push(entry.unwrap().path());
    }
    let forbidden = [
        "Mutex",
        "RwLock",
        "Condvar",
        "println!",
        "eprintln!",
        "print!",
        "dbg!",
        "std::fs",
        "std::io",
        "std::thread",
        "thread::sleep",
        "unwrap()",
        "panic!",
        "todo!",
        "unimplemented!",
        "std::time",
        "Instant::",
        "SystemTime",
    ];
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // Unit tests live after this marker in every module.
        let code = text.split("#[cfg(test)]").next().unwrap();
        for (n, line) in code.lines().enumerate() {
            let line = line.trim();
            if line.starts_with("//") {
                continue;
            }
            for f in forbidden {
                assert!(
                    !line.contains(f),
                    "{}:{}: `{f}` on the audio path: {line}",
                    file.display(),
                    n + 1
                );
            }
        }
    }
}
