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
| 1 Foundation (workspace, toolchain pin, ADR, plan) | DONE | this file, `rust-toolchain.toml`, `Cargo.lock` |
| 2 Core engine (16-line dual FDN, diffusion, bands, safety, mix/bypass) | DONE | `cargo test -p event-horizon-core` |
| 3 Recursive pitch, gravity, entropy, coupling, resonators | DONE | EH-03, EH-05 tests |
| 4 Granular, reverse, time warp | DONE | EH-04 tests |
| 5 Spectral freeze, 10 modes, 13 presets | DONE | EH-01, EH-05, EH-06 tests |
| State/preset format, mutate/morph/undo model, RT transport | DONE | unit tests + EH-10 |
| CLAP adapter | NOT STARTED | |
| VST3 adapter | NOT STARTED | |
| Editor | NOT STARTED | |
| Tools (render, bench, soak, package, ABI smoke), CI | NOT STARTED | |
| Validators, external hosts, rawDAWg journey, Windows | NOT STARTED | |

## Exact next action

Implement `crates/clap` (clack-plugin 0.2) and `crates/vst3` (vst3 0.3) on top of
`eh_core::{Engine, rt, state, edit}`, with ABI-level tests; then the editor.
