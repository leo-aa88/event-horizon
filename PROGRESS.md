# Event Horizon — progress and evidence log

Branch: `impl/event-horizon-v1` (nothing pushed; `main` untouched).
Contract: [Event-Horizon-TDD.md](Event-Horizon-TDD.md). Plan: [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).
Decisions: [docs/adr/](docs/adr/). Evidence: [docs/verification/](docs/verification/).

Status words used here: **DONE** (implemented and verified by the command shown),
**PARTIAL**, **NOT STARTED**, **BLOCKED** (cannot run here; reason given), **NOT RUN**.
Nothing is marked DONE without a command that was actually run.

## Boundary

* This repository is `leo-aa88/event-horizon`. rawDAWg (`~/GitHub/rawDAWg`, HEAD
  `26876b0cd657be8c906332d8f7ce2897561e9cef`, verified with `git rev-parse HEAD`) is read
  only: no file in it was created, changed, built in place or committed.
* No rawDAWg code is copied or linked. No rawDAWg ID is reused (see ADR 0001).

## Slices

| Slice | State | Evidence |
|---|---|---|
| 1 Foundation (workspace, toolchain pin, plan) | DONE | `rust-toolchain.toml`, `Cargo.lock` |
| 2 Core engine (16-line dual FDN, diffusion, bands, safety, mix/bypass) | DONE | `cargo test -p event-horizon-core` |
| 3 Recursive pitch, gravity, entropy, coupling, resonators | DONE | EH-03, EH-05 |
| 4 Granular, reverse, time warp | DONE | EH-04 |
| 5 Spectral freeze, 10 modes, 13 presets | DONE | EH-01, EH-05, EH-06 |
| State/preset format, mutate/morph/undo model, RT transport | DONE | core unit tests, EH-10 |
| Editor (egui UI, port, preset files, window embedding code) | DONE (UI logic); native embedding NOT YET TESTED | `cargo test -p event-horizon-editor` (17 tests) |
| CLAP adapter | DONE at ABI level | `cargo test -p event-horizon-clap` (12 tests, dlopen) |
| VST3 adapter | DONE at ABI level | `cargo test -p event-horizon-vst3` (13 tests, dlopen) |
| Native GUI embedding tests (X11, Win32) | NOT STARTED | |
| Tools (render, bench, soak, package, ABI smoke), CI | NOT STARTED | |
| ADRs, README, user guide, verification docs | NOT STARTED | |
| Validators, external hosts, rawDAWg journey, Windows | NOT STARTED | |
| Mutation checks of major tests | NOT STARTED | |

## Design notes that are easy to lose

* Slew settling is bounded (`dsp::util::Slew` has a minimum step); Mix 0 is exact dry about 0.12 s after the change.
* Gravity = one swept read head per line with a 30 ms wrap crossfade (the earlier dual-head version combed at small amounts).
* Spectral phases are locked to magnitude peaks; an armed freeze captures at the first energy plateau.
* Tests that load the plugin use `target/<profile>/deps/lib*.so` (fresh), not `target/<profile>/` (stale unless `cargo build` ran).
* rawDAWg facts (from a read-only code survey, not yet re-verified by running it): CLAP output events are discarded,
  `request_callback` is never serviced, tail is never queried, bypass stops calling `process`, offline export does not
  load third-party plugins, VST3 `setProcessing` must return `kResultOk`, `IRunLoop` is offered on `IPlugFrame`,
  scan output on stdout quarantines a module.

## Exact next action

1. Native embedding tests for the editor through both adapters (X11 here; Win32 in CI).
2. `xtask`: render / listen / bench / soak / package / abi-smoke.
3. Docs: ADR 0001 (scope, IDs, dependencies, license), ADR 0002 (invariants/failure model/limitations), plan, README, user guide.
4. External verification: clap-validator, VST3 validator, rawDAWg scan + journey, Windows cross-build and run.
5. Mutation checks, benchmarks, 30-minute soak, listening renders; write `docs/verification/`.
