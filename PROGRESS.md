# Event Horizon — progress and evidence log

Branch: `main` (the work was developed on `impl/event-horizon-v1` and, with the owner's approval on 2026-12-11, pushed
and fast-forwarded into `main`). Last updated 2026-12-11.
Contract: [Event-Horizon-TDD.md](Event-Horizon-TDD.md). Plan: [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).
Decisions: [docs/adr/](docs/adr/). Evidence: [docs/verification/](docs/verification/README.md).

Status words used here: **DONE** (implemented and verified by the command shown), **PARTIAL**, **BLOCKED** (cannot
run here; reason given), **NOT RUN** (could be run, was not). Nothing is marked DONE without a command that was
actually run on this machine.

## Boundary

* This repository is `rawdawg-audio/event-horizon` (transferred from `leo-aa88/event-horizon` to the
  `rawdawg-audio` organization on 2026-12-11; GitHub redirects the old URLs). rawDAWg moved with it to
  `rawdawg-audio/rawDAWg`; the boundary below is unchanged. rawDAWg (`~/GitHub/rawDAWg`, HEAD
  `26876b0cd657be8c906332d8f7ce2897561e9cef`, verified with `git rev-parse HEAD`) is read only: no file in it was
  created, changed, rebuilt or committed. Its existing release binary was executed with `HOME` and
  `XDG_CONFIG_HOME` pointing at a scratch directory, so its settings, catalogue and projects were not touched either.
* No rawDAWg code is copied or linked. No rawDAWg ID is reused (ADR 0001).

## Slices

| Slice | State | Evidence |
|---|---|---|
| Foundation (workspace, toolchain pin, lints, plan) | DONE | `rust-toolchain.toml`, `Cargo.lock`, `cargo clippy … -D warnings` exit 0 |
| Core engine: dual 8-line FDN, diffusion, 4-band decay, safety, mix/bypass | DONE | `cargo test -p event-horizon-core` (83 unit tests), EH-01, EH-02, EH-07 |
| Recursive pitch, gravity, entropy, coupling, resonators, chaos | DONE | EH-03, EH-05 |
| Granular, reverse, time warp | DONE | EH-04 |
| Spectral freeze, 10 modes, 13 presets | DONE | EH-01, EH-05, EH-06 |
| State/preset format, mutate/morph/undo model, RT transport | DONE | core unit tests, EH-08, EH-09, EH-10 |
| Editor (egui UI, control port, preset files, native embedding) | DONE | `cargo test -p event-horizon-editor` (4 + 13 tests, real pointer/keyboard input through `egui_kittest`) |
| CLAP adapter | DONE | `eh13_clap_abi` (12, real `clap_entry` through `dlopen`), `eh13_clap_gui` (X11 and Win32 parent) |
| VST3 adapter | DONE | `eh13_vst3_abi` (11, real `GetPluginFactory`), `eh13_vst3_gui` (X11 and Win32 parent) |
| Tools: render, listen, bench, soak, package, install, abi-smoke | DONE | `cargo xtask <cmd>`; outputs in `docs/verification/` |
| CI workflow (Ubuntu 22.04 + Windows 2022) | DONE; both jobs green on `main` (`ca972a1`, run 48867796627, the first under `rawdawg-audio`: 220 tests on Ubuntu, 219 on Windows); the Windows embedding tests run on Mesa's software OpenGL | `docs/verification/hosts-and-validators.md#github-actions` |
| Release workflow, Dependabot, issue and PR templates, contributor and agent docs | DONE (dry run green on both platforms; v0.2.0 published 2026-12-11 by Release run 48834072142 on `d23a241`, all four jobs green) | `.github/`, `CONTRIBUTING.md`, `AGENTS.md` |
| ADRs, README, user guide, verification docs | DONE | `docs/` |
| Validators | DONE for clap-validator 0.4.1 and pluginval 1.0.4 (Linux and Windows); Steinberg SDK `validator` NOT RUN | `docs/verification/hosts-and-validators.md` |
| rawDAWg journey (EH-12) | PARTIAL: scan, load, state restore, stand-in, remove/reinstall run; interactive and audible steps NOT RUN | `docs/verification/rawdawg.md` |
| Windows | DONE for what CI and this machine can show: gnu build, all tests run natively on Windows 11; MSVC in CI: all 219 Windows tests (embedding on software OpenGL), release build, package, ABI smoke | `docs/verification/hosts-and-validators.md#windows` |
| Mutation checks of the major tests | DONE, 41 of 41 killed | `python3 scripts/mutation_check.py`, `docs/verification/mutation.md` |
| Adversarial review of `c0e754f` and its fixes | DONE: 13 defects and 5 test gaps fixed, 25 regression tests | `docs/verification/review-2026-12-11.md` |

## Last full local gate run (2026-12-11, Linux)

| Command | Exit | Note |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | |
| `EH_REQUIRE_DISPLAY=1 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast` | 0 | 220 passed, 0 failed, 0 ignored; log in `docs/verification/logs/cargo-test-linux.txt` |
| `cargo build --workspace --release --locked` | 0 | |
| `cargo xtask package` then `sha256sum -c SHA256SUMS` in the package | 0 | 5 files OK |
| `cargo xtask abi-smoke --clap … --vst3 …` on the packaged files | 0 | both formats bit-identical to the engine over 24000 frames |
| Windows 11 (gnu cross-build): editor 4 + 13, CLAP ABI 12, VST3 ABI 11, both Win32 embedding tests | 0 | re-run after the last editor/test edits; core tests were run on Windows earlier and core has not changed since |

`LIBGL_ALWAYS_SOFTWARE=1` is needed on this WSL machine only: the WSL D3D12 GL driver crashes intermittently when GL
contexts are created and destroyed (crash dumps point into `swrast_dri.so` / `libigd12dxva64.so`, not into the plugin).

## Open gates (none of these is claimed)

| Gate | Status | What is needed |
|---|---|---|
| Win32 editor embedding of the MSVC build on a real GPU driver | NOT RUN (CI covers it on Mesa's software OpenGL; the gnu build passes on Windows 11 with a GPU driver) | a Windows machine with Rust MSVC and a GPU driver |
| Steinberg VST3 SDK `validator` | NOT RUN | build the VST3 SDK validator, run `validator "<bundle>"` |
| A real DAW host other than rawDAWg (REAPER, Bitwig, …) | NOT RUN | none installed here |
| rawDAWg interactive journey (add in the UI, bus/send, hear the tail, open the editor in the host, automate, bypass, save) | NOT RUN | a person at the GUI and an audio device; steps in `docs/verification/rawdawg.md` |
| rawDAWg offline export compared with a reference render | BLOCKED | rawDAWg's export does not run third-party plugins (`docs/verification/rawdawg-host-findings.md`) |
| Real-device xrun measurement | BLOCKED | WSL has no sound card (only ALSA `null`) |
| Manual listening on Windows and Ubuntu | NOT RUN | `cargo xtask listen --out artifacts/listening`, then listen; manifest in `docs/verification/listening-manifest.md` |
| GUI embedding on a native (non-WSL) Ubuntu GPU driver | NOT RUN | run `cargo test -p event-horizon-clap -p event-horizon-vst3` on a native Ubuntu machine |

## Owner decisions still open

* Vendor string `leo-aa88` and CLAP ID `com.leo-aa88.event-horizon`: no longer open. They shipped in v0.2.0, so
  ADR 0001 fixes them; the repository's transfer to `rawdawg-audio` (2026-12-11) did not change them.
* Licence expression `AGPL-3.0-or-later` vs `AGPL-3.0-only` (the repository LICENSE is the AGPL v3 text).

## Design notes that are easy to lose

* Slew settling is bounded (`dsp::util::Slew` has a minimum step); Mix 0 is exact dry about 0.12 s after the change.
* Gravity = one swept read head per line with a 30 ms wrap crossfade (the earlier dual-head version combed at small amounts).
* Spectral phases are locked to magnitude peaks; an armed freeze captures at the first energy plateau; the two
  channels' STFT frames are staggered by half a hop so the FFT cost is spread over blocks.
* Tests that load the plugin use the library next to the test executable (`target/<profile>/deps/`), not
  `target/<profile>/`, which is stale unless `cargo build` ran.
* The editor pins every library loaded during GL context creation (`RTLD_NODELETE`) so reopening the editor survives
  drivers that register thread-local destructors.
* rawDAWg host behaviour that matters to a plugin (verified by running it, or read from its source where marked) is in
  `docs/verification/rawdawg-host-findings.md`.

## Exact next action

1. Owner: interactive rawDAWg journey and listening pass on a machine with an audio device.
2. Run the Steinberg `validator` and one more host per format and OS; add the logs to `docs/verification/logs/`.
