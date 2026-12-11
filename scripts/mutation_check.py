#!/usr/bin/env python3
"""Mutation check: remove one behaviour at a time and confirm its test fails.

Each entry breaks a single line of production code, runs the test that is
supposed to guard it, expects that test to FAIL, and restores the file.
A mutation whose test still passes is reported as SURVIVED (a gap).

    python3 scripts/mutation_check.py [--out docs/verification/mutation.md] [--only NAME]

The working tree must be clean for the files involved; every file is
restored from the copy read before the mutation, also on interruption.
"""
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# (name, what is removed, file, exact old text, mutated text, cargo test args)
MUTATIONS = [
    ("feedback-decay", "tank loop gain ignores the Decay control (EH-02)",
     "crates/core/src/engine.rs", "let k = -6.907_755 * len / (t60 * fs);", "let k = -6.907_755 * len / (0.05 * fs);",
     ["-p", "event-horizon-core", "--test", "eh02_stereo_space", "rt60_matches"]),
    ("pitch-shift", "in-loop pitch shifter output is not used (EH-03)",
     "crates/core/src/engine.rs", "u[i] = t + alpha_p * (s - t);", "u[i] = t;",
     ["-p", "event-horizon-core", "--test", "eh03_pitch", "octave_up"]),
    ("wet-ceiling", "wet ceiling limiter disabled (EH-07)",
     "crates/core/src/engine.rs", "let lim = self.wet_lim.process(wl.abs().max(wr.abs()));", "let lim = 1.0 + 0.0 * self.wet_lim.process(0.0);",
     ["-p", "event-horizon-core", "--test", "eh07_safety", "protection_is_reported"]),
    ("input-sanitize", "non-finite input is not sanitized (EH-07)",
     "crates/core/src/engine.rs", "let dry_l = if in_l.is_finite() { in_l } else { 0.0 };", "let dry_l = in_l;",
     ["-p", "event-horizon-core", "--test", "eh07_safety", "nonfinite_input"]),
    ("exact-dry", "Mix 0 leaves a trace of wet signal (EH-01)",
     "crates/core/src/engine.rs", "        let (wet_g, dry_g) = if mix <= 0.0 {\n            (0.0, 1.0)", "        let (wet_g, dry_g) = if mix <= 0.0 {\n            (1.0e-4, 1.0)",
     ["-p", "event-horizon-core", "--test", "eh01_modes_presets", "mix_zero_is_the_exact"]),
    ("width-zero", "Width 0 keeps a little side signal (EH-01)",
     "crates/core/src/engine.rs", "let side = 0.5 * (wl - wr) * width;", "let side = 0.5 * (wl - wr) * (width + 0.01);",
     ["-p", "event-horizon-core", "--test", "eh01_modes_presets", "width_zero"]),
    # The acceptance test alone cannot see this one: the two input diffusers
    # also decorrelate the sides. The orthogonality itself is unit-tested.
    ("antiphase", "right injection vector equals the left one (EH-02)",
     "crates/core/src/engine.rs", "        -INJ_L[i]", "        INJ_L[i]",
     ["-p", "event-horizon-core", "--lib", "injection_and_tap_vectors"]),
    ("reverse-grains", "grains never play backwards (EH-04)",
     "crates/core/src/dsp/grains.rs", "let reverse = self.rng.uniform() < ctl.reverse;", "let reverse = self.rng.uniform() < ctl.reverse * 0.0;",
     ["-p", "event-horizon-core", "--test", "eh04_grains", "reverse_grains"]),
    ("mode-profiles", "every mode uses the Nebula profile (EH-05)",
     "crates/core/src/engine.rs", "        let pr = self.profile;\n", "        let pr = MODES[0];\n",
     ["-p", "event-horizon-core", "--test", "eh05_modes", "modes_have_distinct"]),
    ("freeze-capture", "Freeze rising edge does not capture (EH-06)",
     "crates/core/src/engine.rs", "                    self.spectral.request_capture();", "                    let _ = &self.spectral;",
     ["-p", "event-horizon-core", "--test", "eh06_freeze", "frozen_chord_sustains"]),
    ("block-cadence", "control cadence follows the host block instead of the sample counter (EH-08)",
     "crates/core/src/engine.rs", "if self.counter.is_multiple_of(self.ctrl as u64) {", "if i % self.ctrl == 0 {",
     ["-p", "event-horizon-core", "--test", "eh08_partition", "output_is_identical"]),
    ("rt-allocation", "an allocation on the audio path (EH-09)",
     "crates/core/src/engine.rs", "        let n = left.len().min(right.len());\n", "        let n = left.len().min(right.len());\n        std::hint::black_box(vec![0u8; 64]);\n",
     ["-p", "event-horizon-core", "--test", "eh09_realtime", "audio_path_never"]),
    ("state-version", "state loader accepts any version (EH-10)",
     "crates/core/src/state.rs", "Some(J::Num(v)) if *v == STATE_VERSION as f64 => Ok(()),", "Some(J::Num(_)) => Ok(()),",
     ["-p", "event-horizon-core", "--lib", "rejects_wrong_identity"]),
    # Locks are enforced twice (when the mutation is computed and when it is
    # applied), so both lines are removed together.
    ("mutate-locks", "Mutate ignores locks (EH-11)",
     "crates/core/src/edit.rs",
     ["            if self.state.locks[d.id.index()] || d.is_bypass {\n                continue;\n            }\n            let cur = out.get(d.id);",
      'self.apply_set("Mutate", &target, |id| !locks[id.index()], sink)'],
     ["            if d.is_bypass {\n                continue;\n            }\n            let cur = out.get(d.id);",
      'self.apply_set("Mutate", &target, |id| !locks[id.index()] || true, sink)'],
     ["-p", "event-horizon-core", "--lib", "mutate_is_deterministic_and_respects_locks"]),
    ("morph", "Morph returns the current sound whatever the pad position (EH-11)",
     "crates/core/src/edit.rs", "                (0..CORNERS).map(|k| w[k] * corners[k].get(d.id)).sum::<f64>()", "                self.state.params.get(d.id)",
     ["-p", "event-horizon-core", "--lib", "morph_needs_all_corners"]),
    ("host-automation-echo", "editor does not follow host automation (EH-11)",
     "crates/editor/src/ui.rs", "                model.host_changed(d.id, host);", "                let _ = (&model, host);",
     ["-p", "event-horizon-editor", "--test", "eh11_editor", "host_automation_updates"]),
    ("preset-overwrite", "saving a preset overwrites without confirmation (EH-11)",
     "crates/editor/src/library.rs", "if target.exists() && !overwrite {", "if false && target.exists() && !overwrite {",
     ["-p", "event-horizon-editor", "--lib", "never_overwrites"]),
    ("clap-event-offsets", "CLAP events are all applied at the start of the block (EH-13)",
     "crates/clap/src/lib.rs", "let at = (event.header().time() as usize).min(frames);", "let at = 0usize.min(frames + event.header().time() as usize);",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "audio_and_sample_accurate"]),
    ("clap-descriptor", "CLAP descriptor lacks the reverb feature (EH-13)",
     "crates/clap/src/lib.rs", ".with_features([AUDIO_EFFECT, STEREO, REVERB])", ".with_features([AUDIO_EFFECT, STEREO])",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "entry_factory"]),
    ("clap-port", "CLAP main port reports one channel (EH-13)",
     "crates/clap/src/lib.rs", "            channel_count: 2,", "            channel_count: 1,",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "ports_are_one_stereo"]),
    ("clap-tail", "CLAP tail is never infinite (EH-13)",
     "crates/clap/src/lib.rs", "Tail::Infinite => TailLength::Infinite,", "Tail::Infinite => TailLength::Finite(0),",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "tail_latency_status"]),
    ("clap-gesture", "editor gesture begin is not reported to the host (EH-13)",
     "crates/clap/src/lib.rs", "                let _ = out.try_push(ParamGestureBeginEvent::new(time, clap_id(e.id)));", "                let _ = (&out, time);",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "editor_edits_reach"]),
    ("clap-rescan", "no parameter rescan request after a state load (EH-13)",
     "crates/clap/src/lib.rs", "            ext.rescan(&self.host, ParamRescanFlags::VALUES);", "            let _ = (&ext, ParamRescanFlags::VALUES);",
     ["-p", "event-horizon-clap", "--test", "eh13_clap_abi", "state_roundtrips"]),
    ("vst3-event-offsets", "VST3 automation points are all applied at the start of the block (EH-13)",
     "crates/vst3/src/lib.rs", "let at = (p.key >> 32) as usize;", "let at = (p.key >> 63) as usize;",
     ["-p", "event-horizon-vst3", "--test", "eh13_vst3_abi", "audio_and_sample_accurate"]),
    ("vst3-factory", "VST3 factory reports one class (EH-13)",
     "crates/vst3/src/lib.rs", "    unsafe fn countClasses(&self) -> int32 {\n        2", "    unsafe fn countClasses(&self) -> int32 {\n        1",
     ["-p", "event-horizon-vst3", "--test", "eh13_vst3_abi", "factory_exposes"]),
    ("vst3-controller-state", "controller state overrides the component's parameter values (EH-13)",
     "crates/vst3/src/lib.rs", "        parsed.params = self.shared.params.snapshot();\n        lock(&self.shared.model).host_restored(parsed);",
     "        self.shared.params.set_all_from_host(&parsed.params);\n        lock(&self.shared.model).host_restored(parsed);",
     ["-p", "event-horizon-vst3", "--test", "eh13_vst3_abi", "component_and_controller_state"]),
    # ---- Added after the adversarial review of 2026-12-11 (docs/verification/review-2026-12-11.md)
    ("loop-limiter", "loop energy limiter never reduces (EH-07)",
     "crates/core/src/engine.rs", "let gr = self.limiter.process(ms * (1.0 / LINES as f32));", "let gr = 1.0 + 0.0 * self.limiter.process(ms * (1.0 / LINES as f32));",
     ["-p", "event-horizon-core", "--test", "eh07_safety", "loop_limiter_holds"]),
    ("loop-limiter-unapplied", "loop limiter gain is reported but not applied to the tank (EH-07)",
     "crates/core/src/engine.rs", "let drive = *v * gr;", "let drive = *v;",
     ["-p", "event-horizon-core", "--test", "eh07_safety", "loop_limiter_holds"]),
    ("tank-bound", "tank writes are not bounded (EH-07)",
     "crates/core/src/engine.rs", "let w = tank_clip(drive);", "let w = drive;",
     ["-p", "event-horizon-core", "--test", "eh07_safety", "tank_bound_limits"]),
    ("quiet-horizon", "quiet is reported after four spectral frames of silence (review 1)",
     "crates/core/src/engine.rs", "self.quiet_run > self.quiet_after", "self.quiet_run > (4 * self.spectral.frame()) as u64",
     ["-p", "event-horizon-core", "--test", "review_regressions", "quiet_is_not_reported"]),
    ("gesture-orphaned", "a host restore drops an open gesture without ending it at the host (review 7)",
     "crates/core/src/edit.rs", "        self.orphan_gesture();\n        self.state = state;", "        self.gesture = None;\n        self.state = state;",
     ["-p", "event-horizon-core", "--test", "review_regressions", "host_restore_during_a_gesture"]),
    ("preset-name-limit", "a preset is written with a name longer than the reader accepts (review 9)",
     "crates/core/src/edit.rs", "name: cut(name, crate::state::MAX_NAME_CHARS),", "name: name.to_owned(),",
     ["-p", "event-horizon-core", "--test", "review_regressions", "a_preset_with_a_long_name"]),
    ("morph-nan", "a non-finite pad position is stored (review 12)",
     "crates/core/src/edit.rs", "let axis = |v: f64, old: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { old };", "let axis = |v: f64, _old: f64| v.clamp(0.0, 1.0);",
     ["-p", "event-horizon-core", "--test", "review_regressions", "a_nonfinite_morph_position"]),
    ("clap-stale-edit", "an editor edit older than a state restore is applied on top of it (review 2)",
     "crates/clap/src/lib.rs", "EditKind::Value if age == Age::Stale => {}", "EditKind::Value if false => {}",
     ["-p", "event-horizon-clap", "--test", "review_regressions", "a_queued_editor_edit"]),
    ("clap-flush-asleep", "no flush request while active but not processing (review 4)",
     "crates/clap/src/lib.rs", "if core.has_pending_edits() && (stalled || !core.active.load(Ordering::Acquire)) {", "if core.has_pending_edits() && !core.active.load(Ordering::Acquire) && !(stalled && false) {",
     ["-p", "event-horizon-clap", "--test", "review_regressions", "an_editor_edit_while_asleep"]),
    ("clap-writeback", "an applied editor value is not written back to the reported values (review 8)",
     "crates/clap/src/lib.rs", "                core.params.set_from_editor(e.id, e.value);\n", "",
     ["-p", "event-horizon-clap", "--test", "review_regressions", "editor_and_host_writes"]),
    ("clap-renotify", "a value the host's full queue refused is never reported again (review 14)",
     "crates/clap/src/lib.rs", "renotify[e.id.index()] = true;", "let _ = &renotify;",
     ["-p", "event-horizon-clap", "--test", "review_regressions", "a_value_the_hosts_full_queue"]),
    ("vst3-overflow-finals", "automation points beyond the buffer lose their final value (review 3)",
     "crates/vst3/src/lib.rs", "finals[id.index()] = Some(value);", "let _ = (&finals, value);",
     ["-p", "event-horizon-vst3", "--test", "review_regressions", "automation_overflow"]),
    ("vst3-silent-input", "a missing input bus leaves the output buffer untouched (review 6)",
     "crates/vst3/src/lib.rs", "                    std::ptr::write_bytes(ol, 0, frames);\n                    std::ptr::write_bytes(or, 0, frames);\n", "",
     ["-p", "event-horizon-vst3", "--test", "review_regressions", "a_missing_input_bus"]),
    ("vst3-sync-handler", "the host handler is called while the editor holds its model lock (review 5)",
     "crates/vst3/src/lib.rs", "    fn submit(&self, e: EditEvent) {\n        lock(&self.edits).push_back(e);", "    fn submit(&self, e: EditEvent) {\n        self.send(e);",
     ["-p", "event-horizon-vst3", "--test", "review_regressions", "a_host_that_reenters"]),
    ("editor-close-gesture", "closing the editor mid-drag leaves the gesture open at the host (review 7)",
     "crates/editor/src/lib.rs", "    guard.editor_closing(&mut PortSink(port));\n", "    let _ = &mut guard;\n",
     ["-p", "event-horizon-editor", "--test", "review_regressions", "closing_the_editor"]),
]


def run_test(args):
    cmd = ["cargo", "test", "--locked"] + args
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    out = p.stdout + p.stderr
    ran = "test result:" in out
    compiled = "error[E" not in out and "could not compile" not in out
    return p.returncode, ran, compiled, out


def main():
    only = None
    out_path = None
    argv = sys.argv[1:]
    if "--only" in argv:
        only = argv[argv.index("--only") + 1]
    if "--out" in argv:
        out_path = ROOT / argv[argv.index("--out") + 1]
    rows = []
    ok = True
    for name, what, rel, old, new, args in MUTATIONS:
        if only and name != only:
            continue
        path = ROOT / rel
        original = path.read_text()
        olds = old if isinstance(old, list) else [old]
        news = new if isinstance(new, list) else [new]
        counts = [original.count(o) for o in olds]
        if any(c != 1 for c in counts):
            rows.append((name, what, " ".join(args), f"NOT APPLIED (patterns found {counts} times)"))
            ok = False
            print(f"{name}: patterns found {counts} times", flush=True)
            continue
        mutated = original
        for o, n in zip(olds, news):
            mutated = mutated.replace(o, n)
        t0 = time.time()
        try:
            path.write_text(mutated)
            code, ran, compiled, out = run_test(args)
        finally:
            path.write_text(original)
        if not compiled:
            verdict = "INVALID (mutant does not compile)"
            ok = False
        elif code != 0 and ran:
            verdict = "KILLED (test failed as required)"
        elif code != 0:
            verdict = "KILLED (test binary crashed or failed)"
        else:
            verdict = "SURVIVED (test still passes)"
            ok = False
        rows.append((name, what, " ".join(args), verdict))
        print(f"{name}: {verdict} [{time.time() - t0:.0f} s]", flush=True)
    lines = [
        "# Mutation checks",
        "",
        "Produced by `python3 scripts/mutation_check.py --out docs/verification/mutation.md`.",
        "Each row breaks one line of production code, runs the guarding test with `cargo test --locked <args>`,",
        "and restores the file. KILLED means the test failed, as it must.",
        "",
        "| Mutation | Behaviour removed | Test (`cargo test --locked ...`) | Result |",
        "|---|---|---|---|",
    ]
    for name, what, args, verdict in rows:
        lines.append(f"| `{name}` | {what} | `{args}` | {verdict} |")
    killed = sum(1 for r in rows if r[3].startswith("KILLED"))
    lines += ["", f"{killed} of {len(rows)} mutations killed."]
    text = "\n".join(lines) + "\n"
    if out_path:
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(text)
    print(f"{killed}/{len(rows)} killed")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
