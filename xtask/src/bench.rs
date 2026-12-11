//! EH-14 benchmark and soak. Both time the production engine block by
//! block with `Instant`; nothing is estimated.

use crate::{Args, Res};
use eh_core::dsp::util::Rng;
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use eh_core::{MODE_COUNT, MODE_NAMES};
use std::fmt::Write as _;
use std::time::Instant;

fn maxed(mode: usize) -> ParamValues {
    ParamValues::default()
        .with(P::Mode, mode as f64)
        .with(P::Mix, 100.0)
        .with(P::Size, 4.0)
        .with(P::Decay, 120.0)
        .with(P::Diffusion, 100.0)
        .with(P::Width, 150.0)
        .with(P::Gravity, 100.0)
        .with(P::Shimmer, 100.0)
        .with(P::Interval, 24.0)
        .with(P::Chaos, 100.0)
        .with(P::Entropy, 100.0)
        .with(P::TimeWarp, 100.0)
        .with(P::Evolution, 100.0)
        .with(P::Density, 100.0)
        .with(P::Coupling, 100.0)
        .with(P::ModRate, 5.0)
        .with(P::GrainAmount, 100.0)
        .with(P::GrainSize, 250.0)
        .with(P::Reverse, 50.0)
        .with(P::Resonance, 100.0)
        .with(P::Inharmonicity, 100.0)
        .with(P::Spectral, 50.0)
        .with(P::Blur, 100.0)
        .with(P::Freeze, 1.0)
}

pub struct Stats {
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

fn stats(mut us: Vec<f64>) -> Stats {
    us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q = |p: f64| us[((us.len() - 1) as f64 * p).round() as usize];
    Stats { p50: q(0.50), p95: q(0.95), p99: q(0.99), max: *us.last().unwrap_or(&0.0) }
}

/// Times `instances` engines processing one block each per "callback".
fn measure(values: &ParamValues, rate: f64, block: usize, seconds: f64, instances: usize) -> Res<(Stats, usize)> {
    let mut engines: Vec<Engine> = (0..instances)
        .map(|i| Engine::new(PrepareSpec { sample_rate: rate, max_block: block }, &values.with(P::Seed, 1000.0 + i as f64)))
        .collect::<Result<_, _>>()?;
    let memory = engines[0].memory_bytes();
    let mut rng = Rng::new(42);
    let mut l = vec![0.0f32; block];
    let mut r = vec![0.0f32; block];
    let warm = (2.0 * rate / block as f64) as usize;
    let blocks = (seconds * rate / block as f64) as usize;
    let mut times = Vec::with_capacity(blocks);
    for b in 0..(warm + blocks) {
        // Continuous programme-level noise so every path stays busy.
        for i in 0..block {
            l[i] = rng.bipolar() * 0.25;
            r[i] = rng.bipolar() * 0.25;
        }
        let t0 = Instant::now();
        for e in engines.iter_mut() {
            e.process(&mut l, &mut r);
        }
        let dt = t0.elapsed().as_secs_f64() * 1.0e6;
        if b >= warm {
            times.push(dt);
        }
        std::hint::black_box((&l, &r));
    }
    Ok((stats(times), memory))
}

fn rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines().find(|l| l.starts_with("VmRSS:"))?.split_whitespace().nth(1)?.parse().ok()
}

fn machine() -> String {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).map(|l| l.split(':').nth(1).unwrap_or("").trim().to_owned()))
        .unwrap_or_else(|| "unknown CPU".into());
    format!(
        "{cpu}; {} {}; {} logical CPUs",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0)
    )
}

pub fn bench(args: &Args) -> Res<()> {
    let seconds: f64 = args.num("--seconds", 20.0);
    let mut out = String::new();
    writeln!(out, "# Event Horizon benchmark (EH-14)\n")?;
    writeln!(out, "Machine: {}", machine())?;
    writeln!(
        out,
        "Build: release (`cargo xtask bench`), {} s measured per row after 2 s warm-up, input: continuous stereo noise at -12 dBFS.",
        seconds
    )?;
    writeln!(out, "Times are microseconds per `process` call of one block; deadline = block length in real time.\n")?;

    // Which mode is the most expensive at full settings?
    let mut worst = (0usize, 0.0f64);
    writeln!(out, "## Worst-mode search (48 kHz, 256 frames, every control at maximum, Freeze on)\n")?;
    writeln!(out, "| Mode | p50 | p95 | p99 | max |\n|---|---:|---:|---:|---:|")?;
    for mode in 0..MODE_COUNT {
        let (s, _) = measure(&maxed(mode), 48_000.0, 256, (seconds / 4.0).max(2.0), 1)?;
        writeln!(out, "| {} | {:.0} | {:.0} | {:.0} | {:.0} |", MODE_NAMES[mode], s.p50, s.p95, s.p99, s.max)?;
        if s.p99 > worst.1 {
            worst = (mode, s.p99);
        }
    }
    writeln!(out, "\nWorst mode: **{}**.\n", MODE_NAMES[worst.0])?;

    writeln!(out, "## One instance\n")?;
    writeln!(out, "| Rate | Block | Workload | p50 | p95 | p99 | max | Deadline | p99 / deadline | Engine memory |\n|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|")?;
    let mut verdicts = Vec::new();
    for (rate, block) in [
        (48_000.0, 256usize),
        (48_000.0, 64),
        (48_000.0, 32),
        (48_000.0, 1024),
        (44_100.0, 256),
        (96_000.0, 256),
        (192_000.0, 256),
        (192_000.0, 64),
    ] {
        for (name, values) in [("default patch", ParamValues::default()), ("all transforms max, worst mode", maxed(worst.0))] {
            let (s, mem) = measure(&values, rate, block, seconds, 1)?;
            let deadline = block as f64 / rate * 1.0e6;
            writeln!(
                out,
                "| {:.0} | {} | {} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {:.1} % | {:.1} MiB |",
                rate,
                block,
                name,
                s.p50,
                s.p95,
                s.p99,
                s.max,
                deadline,
                100.0 * s.p99 / deadline,
                mem as f64 / 1048576.0
            )?;
            if rate == 48_000.0 && block == 256 {
                verdicts.push((name, s));
            }
        }
    }
    writeln!(out, "\n## Targets at 48 kHz / 256 frames\n")?;
    writeln!(out, "| Target | Measured | Result |\n|---|---:|---|")?;
    let mut ok = true;
    for (name, s) in &verdicts {
        let (limit, label) =
            if name.starts_with("default") { (400.0, "default p99 <= 400 us") } else { (1000.0, "max transforms p99 <= 1000 us") };
        let pass = s.p99 <= limit;
        ok &= pass;
        writeln!(out, "| {label} | {:.0} us | {} |", s.p99, if pass { "PASS" } else { "FAIL" })?;
        let pass_max = s.max < 5333.0;
        ok &= pass_max;
        writeln!(out, "| {name}: max < 5333 us (callback deadline) | {:.0} us | {} |", s.max, if pass_max { "PASS" } else { "FAIL" })?;
    }

    writeln!(out, "\n## Several instances in one callback (48 kHz, 256 frames, default patch)\n")?;
    writeln!(out, "| Instances | p50 | p99 | max | p99 / deadline |\n|---:|---:|---:|---:|---:|")?;
    for n in [1usize, 4, 8, 16, 32] {
        let (s, _) = measure(&ParamValues::default(), 48_000.0, 256, (seconds / 2.0).max(2.0), n)?;
        writeln!(out, "| {n} | {:.0} | {:.0} | {:.0} | {:.1} % |", s.p50, s.p99, s.max, 100.0 * s.p99 / 5333.0)?;
    }
    if let Some(rss) = rss_kib() {
        writeln!(out, "\nProcess RSS at the end of the run: {:.1} MiB.", rss as f64 / 1024.0)?;
    }
    writeln!(out, "\nNot covered here: real audio device xruns (no audio device in this environment).")?;
    print!("{out}");
    if let Some(path) = args.get("--out") {
        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, &out)?;
        eprintln!("wrote {path}");
    }
    if !ok && args.flag("--enforce") {
        return Err("a benchmark target was missed".into());
    }
    Ok(())
}

/// Long stress run: several instances, randomized automation of every
/// parameter, all modes, Freeze toggling. Checks every block for finite,
/// bounded output and tracks process memory.
pub fn soak(args: &Args) -> Res<()> {
    let minutes: f64 = args.num("--minutes", 30.0);
    let instances: usize = args.num("--instances", 4);
    let block = 256usize;
    let rate = 48_000.0;
    let mut engines: Vec<Engine> = (0..instances)
        .map(|i| Engine::new(PrepareSpec { sample_rate: rate, max_block: block }, &maxed(i % MODE_COUNT).with(P::Freeze, 0.0)))
        .collect::<Result<_, _>>()?;
    let mut rng = Rng::new(20_261_210);
    let mut l = vec![0.0f32; block];
    let mut r = vec![0.0f32; block];
    let start = Instant::now();
    let mut next_report = 10.0;
    // Fixed-size statistics, so the harness itself allocates nothing during
    // the run and the RSS figures describe the engines only.
    const BUCKETS: usize = 20_000; // 1 us resolution up to 20 ms
    let mut histogram = vec![0u64; BUCKETS + 1];
    let mut rss_log: Vec<(f64, u64)> = Vec::with_capacity(4096);
    let (mut a, mut b) = (vec![0.0f32; block], vec![0.0f32; block]);
    let mut worst = 0.0f64;
    let (mut blocks, mut events) = (0u64, 0u64);
    let mut warm_rss = None;
    let mut peak = 0.0f32;
    println!("soak: {instances} instances, {minutes} min wall clock, 48 kHz / {block}, randomized automation; machine: {}", machine());
    while start.elapsed().as_secs_f64() < minutes * 60.0 {
        // Programme material: bursts of noise, tones, impulses and silence.
        let kind = (blocks / 400) % 5;
        for i in 0..block {
            let x = match kind {
                0 => rng.bipolar() * 0.5,
                1 => ((blocks as f32 * block as f32 + i as f32) * 0.03).sin() * 0.8,
                2 => {
                    if i == 0 {
                        1.0
                    } else {
                        0.0
                    }
                }
                3 => 1.0,
                _ => 0.0,
            };
            l[i] = x;
            r[i] = if kind == 1 { -x } else { x };
        }
        for (k, e) in engines.iter_mut().enumerate() {
            // A few random parameter changes per block.
            for _ in 0..(rng.uniform() * 3.0) as usize {
                let d = &DESCRIPTORS[(rng.uniform() * DESCRIPTORS.len() as f32) as usize % DESCRIPTORS.len()];
                if d.id != P::Bypass && d.id != P::Mix && d.id != P::Output {
                    let v = if rng.uniform() < 0.3 {
                        if rng.uniform() < 0.5 {
                            0.0
                        } else {
                            1.0
                        }
                    } else {
                        rng.uniform() as f64
                    };
                    e.set_param(d.id, v);
                    events += 1;
                }
            }
            a.copy_from_slice(&l);
            b.copy_from_slice(&r);
            let t0 = Instant::now();
            e.process(&mut a, &mut b);
            let dt = t0.elapsed().as_secs_f64() * 1.0e6;
            worst = worst.max(dt);
            histogram[(dt as usize).min(BUCKETS)] += 1;
            for v in a.iter().chain(b.iter()) {
                if !v.is_finite() {
                    return Err(format!("instance {k}: non-finite output after {blocks} blocks").into());
                }
                peak = peak.max(v.abs());
            }
            if peak > 1.0 {
                return Err(format!("instance {k}: wet peak {peak} above full scale after {blocks} blocks").into());
            }
            let m = e.take_meter();
            if m.poison_resets != 0 {
                return Err(format!("instance {k}: a non-finite value reached the tank ({} resets)", m.poison_resets).into());
            }
        }
        blocks += 1;
        let t = start.elapsed().as_secs_f64();
        if t >= next_report {
            if let Some(rss) = rss_kib() {
                if warm_rss.is_none() && t >= 60.0 {
                    warm_rss = Some(rss);
                }
                if rss_log.len() < rss_log.capacity() {
                    rss_log.push((t, rss));
                }
            }
            if (next_report as u64) % 300 == 0 {
                println!("soak: {:.0} s, {blocks} blocks, RSS {:?} KiB, worst block {:.0} us, peak {:.3}", t, rss_kib(), worst, peak);
            }
            next_report += 10.0;
        }
    }
    let total: u64 = histogram.iter().sum();
    let quantile = |q: f64| {
        let target = (total as f64 * q) as u64;
        let mut seen = 0u64;
        for (us, count) in histogram.iter().enumerate() {
            seen += count;
            if seen >= target {
                return us as f64;
            }
        }
        BUCKETS as f64
    };
    let s = Stats { p50: quantile(0.50), p95: quantile(0.95), p99: quantile(0.99), max: worst };
    let audio_hours = blocks as f64 * block as f64 / rate / 3600.0;
    let end_rss = rss_kib();
    println!("\n## Soak result\n");
    println!(
        "* wall clock: {:.1} min; audio processed per instance: {:.1} h; blocks: {blocks}; parameter events: {events}",
        start.elapsed().as_secs_f64() / 60.0,
        audio_hours
    );
    println!(
        "* block time (us): p50 {:.0}, p95 {:.0}, p99 {:.0}, max {:.0} (the maximum reflects whatever else the machine was doing)",
        s.p50, s.p95, s.p99, s.max
    );
    println!("* output: all finite, peak {:.4} (ceiling 1.0), no tank poisoning", peak);
    match (warm_rss, end_rss) {
        (Some(w), Some(e)) => {
            let max = rss_log.iter().map(|x| x.1).max().unwrap_or(e);
            println!("* RSS: {w} KiB after 60 s warm-up, {e} KiB at the end, maximum {max} KiB (growth {:+} KiB)", e as i64 - w as i64);
            if e as i64 - w as i64 > 2048 {
                return Err("RSS grew by more than 2 MiB after warm-up".into());
            }
        }
        _ => println!("* RSS: not available on this platform (NOT RUN)"),
    }
    Ok(())
}
