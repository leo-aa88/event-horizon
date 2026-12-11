use eh_core::analysis::*;
use eh_core::*;
use std::time::Instant;

fn linear() -> ParamValues {
    ParamValues::default()
        .with(ParamId::Mix, 100.0).with(ParamId::Output, 0.0)
        .with(ParamId::Shimmer, 0.0).with(ParamId::Chaos, 0.0).with(ParamId::Entropy, 0.0)
        .with(ParamId::Evolution, 0.0).with(ParamId::Spectral, 0.0).with(ParamId::Predelay, 0.0)
        .with(ParamId::BandLow, 100.0).with(ParamId::BandLowMid, 100.0).with(ParamId::BandHighMid, 100.0).with(ParamId::BandHigh, 100.0)
        .with(ParamId::LowCut, 20.0).with(ParamId::HighCut, 20000.0)
}

#[test]
fn probe() {
    let fs = 48000.0f64;
    for decay in [0.5, 1.0, 2.0, 5.0, 12.0, 30.0] {
        for size in [0.5, 1.6, 4.0] {
            let v = linear().with(ParamId::Decay, decay).with(ParamId::Size, size);
            let n = ((decay * 2.5 + 2.0) * fs) as usize;
            let out = render(&v, fs, &impulse(n, 1.0, 1.0));
            let t = rt60(&out.l, fs as f32);
            println!("decay {decay:5} size {size} rt60 {:?} peak {:.3} rms1s {:.4}", t, out.peak(), rms(&out.l[..48000]));
        }
    }
    // default settings levels with noise & chord
    let v = ParamValues::default().with(ParamId::Mix, 100.0);
    let inp = signals::noise_burst(48000.0, 4.0, 8.0, 0.25, 3);
    let out = render(&v, fs, &inp);
    println!("default wet noise: in rms {:.3} wet rms(2-4s) {:.3} peak {:.3} corrLR {:.3}", rms(&inp.l[..96000]), rms(&out.l[96000..192000]), out.peak(), correlation(&out.l[96000..192000], &out.r[96000..192000]));
    for mode in 0..10 {
        let v = ParamValues::default().with(ParamId::Mix, 100.0).with(ParamId::Mode, mode as f64);
        let inp = signals::synth_chord(&[48.0, 55.0, 64.0], 48000.0, 1.0, 6.0, 0.5);
        let mut e = Engine::new(PrepareSpec { sample_rate: fs, max_block: 256 }, &v).unwrap();
        let t0 = Instant::now();
        let out = render_with(&mut e, &inp, &[], &[256]);
        let dt = t0.elapsed().as_secs_f64();
        let m = e.take_meter();
        println!("mode {mode} {:18} rms(1-2s) {:.3} rms(4-6s) {:.4} peak {:.3} cent {:.0} corr {:.2} wetgr {:.2} loopgr {:.2} | {:.0} ns/sample ({:.1}x rt)", MODE_NAMES[mode], out.slice(48000..96000).rms(), out.slice(192000..288000).rms(), out.peak(), centroid(&out.l[96000..192000], 48000.0), correlation(&out.l[96000..192000], &out.r[96000..192000]), m.wet_gain_min, m.loop_gain_min, dt * 1e9 / inp.len() as f64, inp.len() as f64 / fs / dt);
    }
    let e = Engine::new(PrepareSpec { sample_rate: fs, max_block: 256 }, &v).unwrap();
    println!("mem 48k: {:.1} MiB", e.memory_bytes() as f64 / 1048576.0);
}
