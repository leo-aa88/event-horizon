# EH-12: Event Horizon in unmodified rawDAWg

Host: rawDAWg at `26876b0cd657be8c906332d8f7ce2897561e9cef`, the existing release binary in the owner's checkout
(`~/GitHub/rawDAWg/target/release/rawdawg`; `git status` there shows no tracked changes). The binary was not rebuilt for
this test: its timestamp (2026-12-10 18:56:49) is 45 s before the owner's commit `2880428`, and the source tree of that
commit differs from `26876b0` in one line of `PROGRESS.md` only (`git diff --stat 2880428 26876b0`), so it is taken to be
code-identical to the reference commit; a rebuild at `26876b0` would remove that assumption.
Nothing in that repository was edited, built or committed. rawDAWg was run with `HOME` and `XDG_CONFIG_HOME` pointing
at an empty scratch directory, so the owner's rawDAWg settings and plugin catalogue were not touched.

## What was run

| Step | Status | Result |
|---|---|---|
| Install both formats into an empty user folder | PASS | `xtask install --from dist/event-horizon-0.1.0-linux-x86_64` → `~/.clap/Event Horizon.clap`, `~/.vst3/Event Horizon.vst3/…` |
| Scan (`rawdawg --scan-plugins`, isolated per-module subprocesses) | PASS | 2 candidates, 2 scanned, **0 quarantined**; CLAP `com.leo-aa88.event-horizon` and VST3 `004143616AAF28E0B1A796E7250F1D1B`, each once, `effect: true`, `instrument: false`, `gui: true`, 35 parameters, stereo in/out ([logs/rawdawg-scan.json](logs/rawdawg-scan.json)) |
| Open a project that has Event Horizon on the synth's mixer insert (CLAP) | PASS | loads without a "not available" message; insert shown as `Event Horizon` / `On`; audio engine running on the ALSA `null` device, CPU 3–4 % ([screenshot](screenshots/rawdawg-clap-insert-loaded.png)) |
| Same, VST3 | PASS | [screenshot](screenshots/rawdawg-vst3-insert-loaded.png) |
| Session state restored into the plugin on open | PASS, both formats | the project carried a state with Space = Ascension, Decay ≈ 65.9 s, Mix 60 %, Shimmer 55 %; rawDAWg's generic panel shows exactly those values ([CLAP](screenshots/rawdawg-clap-generic-panel-state-restored.png), [VST3](screenshots/rawdawg-vst3-generic-panel-state-restored.png)) |
| Generic host controls | PASS (displayed) | all parameters listed with names, units and value text; "Open plugin window" is offered for both formats |
| Plugin not found → stand-in | PASS (observed) | with a plugin ID the catalogue does not contain rawDAWg keeps the insert as a stand-in and reports "1 plugin(s) not available (state preserved)" ([screenshot](screenshots/rawdawg-missing-plugin-standin.png)) |
| Offline export with a bounded tail | **BLOCKED by the host** | `rawdawg --headless-render … --tail 8` finishes (480 000 frames) but the output is byte-identical with and without the plugin on the insert: rawDAWg's offline renderer does not load third-party plugins ([rawdawg-host-findings.md](rawdawg-host-findings.md)) |

The projects were made by copying rawDAWg's own `fixtures/demo.rawdawg` to a scratch directory and adding one insert
entry to its `project.json` (format, plugin ID, the state envelope rawDAWg itself writes). They were opened with
`rawdawg --open <project> --device alsa:null --ui-preset mixer|effect --screenshot <file>`.

### Remove the plugin file, reopen, reinstall

Run in the isolated scratch home (the `.clap` bundle that `xtask install` had put under the scratch `~/.clap`), with the
unmodified rawDAWg binary:

| Step | Observed |
|---|---|
| Delete the installed `.clap`, `rawdawg --rescan-plugins` | catalogue lists only the VST3 entry; "pruned 2" |
| `rawdawg --device alsa:null --open eh-clap.rawdawg` | exit 0; status bar: "1 plugin(s) not available (state preserved): Event Horizon: not in the plugin catal…" ([screenshot](screenshots/rawdawg-plugin-removed-standin.png)) |
| Reinstall with `xtask install`, `rawdawg --rescan-plugins` | catalogue lists `clap` and `vst3`; scanned 2, quarantined 0 |
| `rawdawg --device alsa:null --open eh-clap.rawdawg` | exit 0; status bar: "Opened …/eh-clap.rawdawg", no missing-plugin message ([screenshot](screenshots/rawdawg-plugin-reinstalled.png)) |

Not checked in this step: that the project was *saved* by rawDAWg while the plugin was missing and still carried the
state afterwards (the project file was not rewritten between the two opens), and the VST3 counterpart.

## What was not run

These need a person at the GUI and, for anything audible, an audio device (this machine has none: only ALSA `null`).

| Step | Status | How to do it |
|---|---|---|
| Add the effect through the mixer UI ("+ Add effect") instead of a prepared project | NOT RUN | Mixer (F9) → select the synth's strip → "+ Add effect" → "Event Horizon (CLAP)" / "(VST3)" |
| Add it to a bus and send to it | NOT RUN | "+ Bus", add the effect there with Mix 100 %, "+ send to…" on the synth strip |
| Play the synth and hear the tail after note-off | NOT RUN | needs an audio device |
| Open the plugin editor inside rawDAWg | NOT RUN | "Open plugin window" in the effect panel (the embedding itself is tested in `eh13_*_gui`) |
| Change settings / automate a parameter in rawDAWg | NOT RUN | right-click a parameter in the effect panel → "Create automation clip" |
| Bypass | NOT RUN | the "On" button; rawDAWg's bypass stops calling the plugin (from its source) |
| Save, close, reopen through rawDAWg's own save | NOT RUN | File → Save, quit, `rawdawg --open` (restoring a saved state on open is verified above) |
| Compare an offline export with a reference render | BLOCKED | see above |
| Windows | NOT RUN | no rawDAWg build was driven on Windows |

## Host capabilities observed (not plugin defects)

* Scan output must be the only thing on stdout: Event Horizon prints nothing while loading (scan passed).
* rawDAWg lists one entry per format; the same plugin installed as CLAP and VST3 appears twice by design.
* CLAP parameters are shown on a linear scale of the plain value (so Decay and Motion rate sit oddly on the slider);
  VST3 parameters use the plugin's normalized (logarithmic) mapping.
