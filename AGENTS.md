# Event Horizon — instructions for coding agents

This file is the single source of instructions for AI coding agents working in this repository
(Claude Code reads it through `CLAUDE.md`). Human contributors: see `CONTRIBUTING.md`.

## Product identity

- Product name and display brand: **Event Horizon**. It is an experimental stereo reverb and
  spatial instrument, distributed as **CLAP** and **VST3** for **Windows x64** and
  **Ubuntu x86_64**.
- Repository `rawdawg-audio/event-horizon` (transferred from `leo-aa88/event-horizon` on
  2026-12-11); packages `event-horizon-<version>-<linux|windows>-x86_64`;
  plugin files `Event Horizon.clap` and `Event Horizon.vst3`; preset files end in
  `.eventhorizonpreset`.
- Stable identities (ADR 0001; changing any of them breaks saved sessions): CLAP ID
  `com.leo-aa88.event-horizon`, the two VST3 class IDs in `crates/vst3`, vendor `leo-aa88`, the
  35 parameter IDs and keys in `crates/core/src/params.rs`, state document type
  `event-horizon-state` version 1. They shipped in v0.2.0 and keep `leo-aa88` after the
  repository's transfer: do not rename them to follow the repository owner.
- The vendor string, the CLAP ID and the licence expression (`AGPL-3.0-or-later` against the
  AGPL v3 text in `LICENSE`) are implemented as proposed and are the owner's to confirm. Do not
  change them, `LICENSE`, or the legal publisher identity on your own.

## The boundary with rawDAWg

rawDAWg (<https://github.com/rawdawg-audio/rawDAWg>) is a reference **host**. It is not this
project's implementation repository, dependency, runtime, package or distribution vehicle.

- Never change rawDAWg: not its source, catalogue, native IDs, project format, adapters, effects,
  packaging or requirements. Treat a local checkout as read-only and run its binary only with
  `HOME` and `XDG_CONFIG_HOME` pointing at a scratch directory.
- Never copy rawDAWg code or reuse its IDs here without the owner's explicit approval and a
  licence decision.
- Never special-case rawDAWg or any other host in the plugin. A host defect gets a minimal
  standard-plugin reproduction in `docs/verification/rawdawg-host-findings.md`; development
  continues independently.
- Verify host behaviour by running the host; do not assume documented features work.

## Mission

Build Event Horizon as `Event-Horizon-TDD.md` describes it: a real, finished effect, not a plan,
scaffold, demo, mockup, partial DSP library or generic parameter panel.

- Stack: native Rust; `clack` (CLAP), `vst3` bindings, `baseview` + `egui-baseview` + `egui`
  (editor), `realfft`, `serde`. Libraries are for infrastructure only; the musical processing is
  implemented here. Do not build a generic plugin framework and do not use an external reverb or
  DSP engine.
- Windows and Ubuntu are built and tested together, never one after the other.

## Where things are

| Path | What it holds |
|---|---|
| `Event-Horizon-TDD.md` | The design and acceptance contract (tests EH-01 … EH-15). **Authoritative.** |
| `docs/IMPLEMENTATION_PLAN.md` | The slices the work was built in |
| `docs/adr/0001-*.md` | Scope, identities, dependencies, licence |
| `docs/adr/0002-*.md` | Invariants, failure model, accepted limitations, verification layers |
| `docs/USER_GUIDE.md` | User-facing help; update it with every user-visible change |
| `PROGRESS.md` | Current state, last gate run, open gates, owner decisions, next action. Read it first. |
| `docs/verification/` | Evidence: `README.md` (gate table), `acceptance.md`, `hosts-and-validators.md` (CI, Windows, validators, packaging), `rawdawg.md`, `rawdawg-host-findings.md`, `bench.md`, `mutation.md`, `listening-manifest.md`, `logs/`, `screenshots/` |

Code (Cargo workspace, toolchain pinned in `rust-toolchain.toml`, every dependency pinned with `=`):

| Crate | Role |
|---|---|
| `crates/core` (`eh_core`) | The engine and everything format-independent: parameter schema (`params.rs`), modes, factory presets, `engine.rs`, DSP modules in `dsp/`, state and preset format (`state.rs`), the edit model for Mutate/Morph/undo (`edit.rs`), real-time transport between threads (`rt.rs`), measurement helpers (`analysis.rs`). `#![forbid(unsafe_code)]`. Acceptance tests `tests/eh01_*` … `eh10_*`. |
| `crates/editor` | The shared egui editor (`ui.rs`), the `HostPort` trait the adapters implement (`port.rs`), preset files (`library.rs`), the embedded window (`window.rs`). UI tests `tests/eh11_editor.rs` drive it with real pointer and keyboard input through `egui_kittest`. |
| `crates/clap` | The CLAP adapter. `tests/eh13_clap_abi.rs` loads the built library through `clap_entry`; `tests/eh13_clap_gui.rs` embeds the editor in a real X11/Win32 window. |
| `crates/vst3` | The VST3 adapter (processor, controller, view). `tests/eh13_vst3_abi.rs`, `tests/eh13_vst3_gui.rs`. |
| `test-support/` | A counting allocator (`alloc_guard.rs`) and a native test host window (`host_window.rs`), included by tests with `#[path]`. |
| `xtask` | `render`, `listen`, `bench`, `soak`, `package`, `install`, `abi-smoke` |
| `scripts/mutation_check.py` | Breaks the code in 41 ways, one at a time, and checks that the tests notice |

## How to work

1. **Orient.** Read `PROGRESS.md`, the relevant part of the TDD and the ADRs, the branch and the
   working tree. Read the actual dependency APIs (in `~/.cargo/registry`) before coding against
   them.
2. **Plan nontrivial features before implementing them.** Write an implementation plan and, where
   there is a decision, an ADR. Either one defines the **scope**, the **invariants**, the
   **failure model**, the **accepted limitations** and the **verification criteria**. Reviews
   judge findings against this: a counter-example to an invariant or the failure model is a
   defect; a scenario listed as an accepted limitation is not. ADR 0002 is the example.
3. **Work in small vertical slices:** implement the behaviour in `crates/core`, test it on the
   production engine, expose it through the one parameter and state implementation, reach it from
   the editor and both adapters, update the user guide and the evidence, then move on.
4. **Keep the records.** `PROGRESS.md` holds facts only: state, exact commands with exit
   statuses, open gates, blockers and the next action. Update it and `docs/verification/` as you
   go. Record decisions as ADRs.
5. **Do not stop at a plan.** Implement, and continue while time and context allow. Before your
   context runs out, write the exact status and the next concrete action to `PROGRESS.md`.
6. **Ask the owner** only for irreversible or product-level decisions; continue independent work
   meanwhile.

Requirements are not negotiable by implementation convenience:

- Do not silently remove or weaken a requirement, a threshold or a test, hide degraded quality,
  or redefine "done".
- Preserve `Event-Horizon-TDD.md`. To change it, propose an explicit amendment (and an ADR when
  it is a decision); do not rewrite requirements to fit the code.

Dependencies:

- crates.io only, pinned exactly in `Cargo.toml` with `Cargo.lock` committed; no Git
  dependencies. After adding or replacing a crate run `cargo deny check licenses sources` and
  regenerate the notices (`cargo about generate about.hbs -o THIRD-PARTY-NOTICES.md`).
- No copyleft or commercially restricted dependency without owner review.

## Engineering rules

Audio path (`Engine::process` and everything it calls, and the adapters' process callbacks):

- No heap allocation or deallocation, mutex acquisition, blocking, file or network I/O,
  formatting or logging, thread creation, or panic. `eh09_realtime` and the adapters' ABI tests
  run it under a counting allocator.
- Parameter events are applied at their sample offset; output must not depend on how the host
  partitions blocks (`eh08_partition`).
- Feedback stays bounded and the wet signal stays under its ceiling for any input, parameter
  value or automation, including non-finite and far out-of-range values (`eh07_safety`).
- Everything is prepared off the audio thread and handed over through `crates/core/src/rt.rs`
  (atomics, a lock-free queue, a seqlock mailbox). Never hand a mutex to the audio thread.

One implementation:

- Parameters, their ranges and text, state and presets, and the DSP exist once, in
  `crates/core`. The adapters translate; the editor talks to them only through `HostPort`.
  Audio through the CLAP and VST3 entry points must stay bit-identical to the engine
  (`eh13_*_abi`, `cargo xtask abi-smoke`).
- State and preset documents are validated as a whole and rejected as a whole; a rejected
  document leaves the current patch untouched (`eh10_state`).
- Every `unsafe` block has a `SAFETY:` comment stating its invariants
  (`undocumented_unsafe_blocks` is denied).

Editor:

- Dark only; a simple view with the macros and an advanced view behind a disclosure. Meters and
  the freeze indicator show real engine state, never a simulation.
- Edits from the editor reach the host as begin/set/end gestures; host automation updates the
  editor without feedback loops and without being recorded in the local undo history.
- Embedded only (X11 including XWayland, Win32). It needs a working OpenGL driver; without one it
  must refuse to open cleanly and leave audio, parameters and state working (ADR 0002).

## Checks

Run these continuously, and all of them before every commit you push (CI runs the same on Ubuntu
22.04 and Windows 2022):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings   # Windows code, checked from Linux (needs a MinGW-w64 linker)
cargo test --workspace --locked          # embedding tests need a display; headless Ubuntu: EH_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked
cargo build --workspace --release --locked
cargo xtask package
cargo xtask abi-smoke --clap "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.clap" --vst3 "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.vst3"
```

When the change touches them: `python3 scripts/mutation_check.py`, `cargo xtask bench --out
docs/verification/bench.md`, `cargo xtask soak --minutes 30`, `cargo xtask listen --out
artifacts/listening`, `cargo deny check licenses sources`, and the validators
(`clap-validator`, `pluginval`; commands in `docs/verification/hosts-and-validators.md`).

## Tests and evidence

- Tests exercise real behaviour: the production engine, the real exported entry points loaded
  from the built library, the real editor driven by input events. No hard-coded success, fake
  sample buffers, skipped assertions, or mocks presented as working features.
- Tests that need a display print `NOT RUN` and return when there is none; with
  `EH_REQUIRE_DISPLAY` set (CI) a missing display is a failure. Never turn that into a pass.
- **Mutation-check new tests:** break the behaviour on purpose and confirm the test fails, then
  restore it. Add engine mutations to `scripts/mutation_check.py`. A test that survives its
  mutation is not evidence.
- **Never fabricate evidence.** If the environment cannot run a display, real audio devices,
  Windows, real hosts, validators or listening, run what is available, mark the rest `BLOCKED`
  or `NOT RUN` in `PROGRESS.md` with the command that would run it, and continue with
  independent work. Never present a validator as a host pass, or a cross-build as an MSVC pass.

## Definition of done

- A **feature** is complete only when it is reachable from the editor and from host automation
  in both formats, behaves as the TDD specifies, handles failures, survives save and reload, and
  its tests and evidence pass.
- A **release gate** is passed only when it was exercised. Blocked gates may allow independent
  later work, but they stay open in `PROGRESS.md`.
- Report what passed, what failed, what was not run and what remains. No vague completion
  percentages, and no TODOs presented as finished functionality.

## Git, GitHub and safety

- Preserve user work. Never reset, force-push, rewrite pushed history, or delete user files.
- **Commits:** write the summary as what changed and the body as the why; add the attribution
  trailer your tool requires.
- **Pushes:** the owner works directly on `main` and allowed agents to push there (2026-12-11).
  Push only work the owner asked for, after the local checks pass. If the remote has new commits,
  rebase onto it (never force). After pushing, check the CI run (`gh run list`, `gh run view`),
  fix what it reports, and record its result in `PROGRESS.md`.
- **Releases** are the owner's: never push a `v*` tag or run the Release workflow for real
  without being asked. Its dry run publishes nothing.
- Never access secrets, publish packages, run elevated commands, or install anything system-wide
  without permission. Do not run downloaded third-party binaries on the owner's machine without
  asking.

## Known pitfalls

- **`HostPort` implementations only queue.** The editor calls `begin/set/end/state_changed` while it holds its
  model lock; an adapter that called the host from there deadlocked a host that calls straight back
  (`getState` from `endEdit`). Host calls made from the editor's thread belong in `HostPort::frame_done`.
- **"Quiet" is a promise.** `Engine::is_quiet` (CLAP `SLEEP`, VST3 silence flags) lets a host stop calling
  `process`. A new buffer that can hold sound after the input stops has to be added to `quiet_after`.
- **Editor edits and state restores race.** CLAP edits carry the restore generation they were made in
  (`EditEvent::epoch`); keep that in mind when touching `drain_editor`, `load` or the edit queue.
- **Review record.** `docs/verification/review-2026-12-11.md` lists what an adversarial review found; its
  reproductions are the `review_regressions` tests.
- **Stale plugin binaries in tests.** The ABI and embedding tests load the library that sits
  next to the test executable (`target/<profile>/deps/`). `target/<profile>/` itself is only
  refreshed by `cargo build` and may be stale.
- **WSL (the development machine).** WSL2 with WSLg, no sound card (only the ALSA `null`
  device). Its D3D12 OpenGL driver crashes intermittently when GL contexts are created and
  destroyed (in `swrast_dri.so` / `libigd12dxva64.so`, not in the plugin): run GUI tests and
  `pluginval` there with `LIBGL_ALWAYS_SOFTWARE=1`. Windows test executables cross-built for
  `x86_64-pc-windows-gnu` run natively through WSL interop.
- **GPU-less Windows machines** (GitHub's runners) offer no usable OpenGL: the editor refuses to
  open there. CI places Mesa's software OpenGL next to the test executables for the embedding
  tests only.
- **GL libraries are pinned on Linux.** After the first editor window, the libraries its GL
  context loaded stay loaded (`RTLD_NODELETE`); unloading them crashes the host on the next
  thread exit.
- **Windows-only lints.** Integer types of the bindings differ per platform (a C `unsigned long`
  is 32-bit on Windows), so clippy can pass on Linux and fail on Windows: run it for the Windows
  target too.
- **Exact floats.** `serde_json` needs the `float_roundtrip` feature for state to round-trip
  exactly; plain parameter values are rounded to 12 significant digits (`round_sig`) so hosts
  read back what they set.
- **`egui-baseview`** needs its `tracing` feature to compile. `rustfmt.toml` sets a width of 140;
  do not edit Rust files with scripts that assume a narrower layout.
- **rawDAWg** renders its offline export without third-party plugins and shows CLAP parameters on
  a linear scale of the plain value; a hand-written test project names the plugin by its bare ID
  (`type_id`, no `clap:` prefix). Details in `docs/verification/rawdawg-host-findings.md` and
  `docs/verification/rawdawg.md`.
