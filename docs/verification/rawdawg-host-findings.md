# rawDAWg host findings (to report upstream; nothing was changed in rawDAWg)

Found while testing Event Horizon against rawDAWg `26876b0cd657be8c906332d8f7ce2897561e9cef`. Each can be reproduced
with **any** standard third-party CLAP or VST3 effect; none is specific to Event Horizon, and the plugin contains no
workaround that depends on rawDAWg.

## 1. Offline export does not process third-party plugins (confirmed by running)

**Repro**

1. Take a project with audible notes, e.g. a copy of `fixtures/demo.rawdawg`.
2. Render it: `rawdawg --headless-render demo.rawdawg --output a.wav --mode pattern --tail 8`.
3. Add any third-party effect to the synth's mixer insert (in the GUI, or by adding the insert to `project.json`), make
   sure it is audible in live playback.
4. Render again to `b.wav` with the same options.

**Expected:** `b.wav` contains the effect. **Actual:** `a.wav` and `b.wav` are byte-identical (same SHA-256); the
export gives no warning. In the source, the offline paths compile the graph with `NoExternals`
(`crates/audio-engine/src/offline.rs`, `plan.rs`, `externals.rs`).

**Consequence for Event Horizon:** "finite offline export with a user-bounded tail, also with Freeze on" cannot be
exercised in rawDAWg. The export is finite (the user's `--tail` decides), but the plugin is not in it.

## 2. From reading the host source (not exercised here)

These were read in `crates/plugin-host` and should be confirmed by the host's own tests before being relied on:

* CLAP `request_callback` / `on_main_thread` is never serviced, and plugin output events (parameter gestures and
  values) are discarded; the host notices editor edits by polling `get_value`. Event Horizon therefore also updates the
  values `get_value` returns immediately, and services its editor through `timer-support`, which rawDAWg provides while
  an editor is open.
* The CLAP `tail` extension and VST3 `getTailSamples` are never queried; `CONTINUE`/`SLEEP` are ignored.
* Bypass stops calling `process` altogether, so a plugin's own bypass crossfade and tail are not used.
* VST3 `setProcessing` must return exactly `kResultOk`; `outputParameterChanges->addParameterData` returns null.

None of these stops Event Horizon from working in rawDAWg.
