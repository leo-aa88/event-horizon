//! EH-15 listening set: dry and wet renders of every mode and preset, a
//! freeze sweep, and mutation/morph sequences. Files are written exactly as
//! rendered; `manifest.md` lists peak and RMS of each so nothing about
//! level is hidden. `--normalized` additionally writes peak-normalized
//! copies, clearly named, for quick comparison.

use crate::{input, write_wav, Args, Res};
use eh_core::analysis::{self, Stereo, TimedEvent};
use eh_core::edit::{EditModel, RecordingSink, SinkEvent};
use eh_core::engine::{Engine, PrepareSpec};
use eh_core::params::{ParamId, ParamValues};
use eh_core::presets::FACTORY;
use eh_core::{MODE_COUNT, MODE_NAMES};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const RATE: f64 = 48_000.0;

fn slug(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

struct Set {
    dir: PathBuf,
    manifest: String,
    normalized: bool,
    count: usize,
}

impl Set {
    fn add(&mut self, file: &str, what: &str, audio: &Stereo) -> Res<()> {
        let path = self.dir.join(file);
        write_wav(&path, audio, RATE as u32)?;
        let finite = audio.all_finite();
        writeln!(
            self.manifest,
            "| `{file}` | {what} | {:.1} | {:.2} | {:.2} | {} |",
            audio.len() as f64 / RATE,
            analysis::db(audio.peak()),
            analysis::db(audio.rms()),
            if finite { "yes" } else { "NO" }
        )?;
        if !finite {
            return Err(format!("{file}: non-finite samples").into());
        }
        if self.normalized && audio.peak() > 0.0 {
            let g = 0.891 / audio.peak();
            let n = Stereo { l: audio.l.iter().map(|v| v * g).collect(), r: audio.r.iter().map(|v| v * g).collect() };
            let stem = Path::new(file).with_extension("");
            write_wav(&self.dir.join("normalized").join(format!("{}-normalized-minus1dbfs.wav", stem.display())), &n, RATE as u32)?;
        }
        self.count += 1;
        Ok(())
    }
}

/// Renders `input` while replaying the parameter edits a model action
/// produced, spread over time so the transitions can be heard.
fn replay(start: &ParamValues, input: &Stereo, steps: &[(usize, Vec<SinkEvent>)]) -> Stereo {
    let mut engine = Engine::new(PrepareSpec { sample_rate: RATE, max_block: 512 }, start).expect("valid spec");
    let mut events = Vec::new();
    for (at, edits) in steps {
        for e in edits {
            if let SinkEvent::Set(id, value) = e {
                events.push(TimedEvent { at: *at, id: *id, value: *value });
            }
        }
    }
    analysis::render_with(&mut engine, input, &events, &[256])
}

pub fn run(args: &Args) -> Res<()> {
    let dir = PathBuf::from(args.get("--out").unwrap_or("artifacts/listening"));
    std::fs::create_dir_all(&dir)?;
    let mut set = Set { dir: dir.clone(), manifest: String::new(), normalized: args.flag("--normalized"), count: 0 };
    writeln!(set.manifest, "# Event Horizon listening set\n")?;
    writeln!(set.manifest, "Rendered by `cargo xtask listen` from the production engine at 48 kHz, 32-bit float, 256-sample blocks.")?;
    writeln!(set.manifest, "Files are exactly what the plugin outputs: no normalization, dither, fades or gain.")?;
    writeln!(set.manifest, "Wet files use each preset's own Mix unless the name says `wet100`.\n")?;
    writeln!(set.manifest, "| File | Content | Seconds | Peak dBFS | RMS dBFS | Finite |\n|---|---|---:|---:|---:|---|")?;

    let inputs = [("chord", 14.0f32), ("pluck", 12.0), ("pad", 16.0), ("transient", 10.0)];
    for (name, secs) in inputs {
        set.add(&format!("dry/{name}.wav"), &format!("dry {name}"), &input(name, RATE as f32, secs)?)?;
    }

    // Ten modes on the synth chord, defaults, fully wet.
    let chord = input("chord", RATE as f32, 14.0)?;
    for mode in 0..MODE_COUNT {
        let v = ParamValues::default().with(ParamId::Mode, mode as f64).with(ParamId::Mix, 100.0);
        set.add(
            &format!("modes/{mode}-{}-chord-wet100.wav", slug(MODE_NAMES[mode])),
            &format!("mode {} on chord, defaults, Mix 100 %", MODE_NAMES[mode]),
            &analysis::render(&v, RATE, &chord),
        )?;
    }

    // Thirteen presets on all four inputs.
    for p in FACTORY.iter() {
        for (name, secs) in inputs {
            let dry = input(name, RATE as f32, secs)?;
            set.add(
                &format!("presets/{}-{name}.wav", slug(p.name)),
                &format!("preset {} on {name}", p.name),
                &analysis::render(&p.values(), RATE, &dry),
            )?;
        }
    }

    // Freeze sweep: capture the chord, hold, sweep blur and blend, play a
    // new note over it, release.
    {
        let mut dry = input("chord", RATE as f32, 40.0)?;
        let late = input("pluck", RATE as f32, 6.0)?;
        let at = (16.0 * RATE) as usize;
        for i in 0..late.len() {
            dry.l[at + i] += late.l[i];
            dry.r[at + i] += late.r[i];
        }
        let preset = FACTORY.iter().find(|p| p.name == "The Universe Dreaming").expect("preset").values();
        let mut engine = Engine::new(PrepareSpec { sample_rate: RATE, max_block: 512 }, &preset)?;
        let s = |t: f64| (t * RATE) as usize;
        let n = |id: ParamId, plain: f64| id.desc().to_normalized(plain);
        let mut events = vec![TimedEvent { at: s(1.6), id: ParamId::Freeze, value: 1.0 }];
        for k in 0..=40 {
            let t = 6.0 + k as f64 * 0.2;
            events.push(TimedEvent { at: s(t), id: ParamId::Blur, value: n(ParamId::Blur, 2.5 * k as f64) });
        }
        for k in 0..=30 {
            let t = 20.0 + k as f64 * 0.2;
            events.push(TimedEvent { at: s(t), id: ParamId::Spectral, value: n(ParamId::Spectral, 75.0 - 2.5 * k as f64) });
        }
        events.push(TimedEvent { at: s(30.0), id: ParamId::Freeze, value: 0.0 });
        events.sort_by_key(|e| e.at);
        let out = analysis::render_with(&mut engine, &dry, &events, &[256]);
        set.add("freeze/freeze-sweep.wav", "The Universe Dreaming: Freeze at 1.6 s, Blur 0->100 % (6-14 s), new pluck at 16 s, Spectral 75->0 % (20-26 s), release at 30 s", &out)?;
    }

    // Mutation: six Mutate presses, 4 s apart, on a held pad.
    {
        let dry = input("pad", RATE as f32, 30.0)?;
        let mut model = EditModel::default();
        let mut sink = RecordingSink::default();
        model.load_factory(&FACTORY[0], &mut sink);
        let start = *model.params();
        model.set_mutation_intensity(0.45);
        let mut steps = Vec::new();
        for k in 0..6 {
            let mut s = RecordingSink::default();
            model.mutate(&mut s);
            steps.push((((3.0 + 4.0 * k as f64) * RATE) as usize, s.events));
        }
        set.add(
            "experiment/mutate-six-steps.wav",
            "Interstellar Void, Mutate (amount 45 %, seed 1) pressed at 3, 7, 11, 15, 19, 23 s",
            &replay(&start, &dry, &steps),
        )?;
    }

    // Morph: a slow circle through four corners.
    {
        let dry = input("pad", RATE as f32, 30.0)?;
        let mut model = EditModel::default();
        let mut sink = RecordingSink::default();
        for (i, name) in ["Interstellar Void", "The Ninth Heaven", "Beyond the Veil", "Non-Euclidean Temple"].iter().enumerate() {
            model.load_factory(FACTORY.iter().find(|p| p.name == *name).expect("preset"), &mut sink);
            model.capture_corner(i);
        }
        model.load_factory(&FACTORY[0], &mut sink);
        let start = *model.params();
        let mut steps = Vec::new();
        let mut s0 = RecordingSink::default();
        model.morph_begin(&mut s0);
        for k in 0..=240 {
            let t = 2.0 + k as f64 * 0.1;
            let a = std::f64::consts::TAU * k as f64 / 240.0;
            let mut s = RecordingSink::default();
            model.morph_drag(0.5 - 0.5 * a.cos(), 0.5 - 0.5 * (a * 2.0).cos(), &mut s);
            steps.push(((t * RATE) as usize, s.events));
        }
        model.morph_end(&mut s0);
        set.add(
            "experiment/morph-four-corners.wav",
            "XY morph A=Interstellar Void, B=The Ninth Heaven, C=Beyond the Veil, D=Non-Euclidean Temple; pad dragged from 2 s to 26 s",
            &replay(&start, &dry, &steps),
        )?;
    }

    std::fs::write(dir.join("manifest.md"), &set.manifest)?;
    println!("wrote {} files and manifest.md to {}", set.count, dir.display());
    Ok(())
}
