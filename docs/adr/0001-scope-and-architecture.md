# ADR 0001 — Scope, boundaries, identities, dependencies and licence

Status: accepted for the `impl/event-horizon-v1` branch · 2026-12-10
Contract: [Event-Horizon-TDD.md](../../Event-Horizon-TDD.md)

## Scope

Event Horizon is an independent stereo reverb/spatial effect for Windows x64 and Ubuntu x86_64, shipped as CLAP and VST3.
rawDAWg is a reference **host** only. Nothing in this repository links to, vendors, copies from or modifies rawDAWg; no
rawDAWg ID, project format or private protocol is used; the plugin has no rawDAWg-specific code path. A rawDAWg host
limitation is reported (see `docs/verification/rawdawg.md`), not worked around inside the host.

Out of scope: VST2/AU, macOS, an instrument/MIDI-note input, side-chain or surround buses, 64-bit sample processing,
floating (non-embedded) editor windows, native Wayland embedding, direct XY-pad automation parameters.

## Workspace

| Crate | Role | May depend on |
|---|---|---|
| `crates/core` (`eh_core`) | engine, DSP, parameter schema, state/preset format, edit model (mutate/morph/undo), lock-free transport | `realfft`, `serde`, `serde_json` — no host SDK, UI or platform code; `#![forbid(unsafe_code)]` |
| `crates/editor` (`eh_editor`) | the one editor: egui UI, `HostPort`, preset files, child-window embedding | core, `egui`, `egui-baseview`, `baseview`, `raw-window-handle` |
| `crates/clap` | CLAP entry/factory and extensions | core, editor, `clack-plugin`, `clack-extensions` |
| `crates/vst3` | VST3 factory, processor, controller, view | core, editor, `vst3` |
| `xtask` | render, listening set, bench, soak, package, ABI smoke | core, the vst3 crate (for class IDs), `clack-host`, `vst3`, `libloading`, `hound`, `sha2` |

One core, one editor, two thin adapters. No plugin framework was written or adopted: `clack-plugin` and `vst3` are ABI
bindings; `baseview` is a windowing layer; none of them contains DSP.

## Stable identities (immutable once released)

| Item | Value |
|---|---|
| Product name | `Event Horizon` |
| Vendor | `leo-aa88` |
| CLAP ID | `com.leo-aa88.event-horizon` |
| CLAP features | `audio-effect`, `stereo`, `reverb` |
| VST3 processor class ID | `00414361 6AAF28E0 B1A796E7 250F1D1B` |
| VST3 controller class ID | `637F70B6 675F1420 4F65D500 EEF03D78` |
| VST3 sub-categories | `Fx|Reverb` |
| Parameter IDs / keys | 1–35, see `crates/core/src/params.rs` (append-only; pinned by `stable_schema_snapshot`) |
| State format | `event-horizon-state`, version 1, same document for CLAP and both VST3 streams |
| Preset format | `event-horizon-preset`, version 1, extension `.eventhorizonpreset` |

The two VST3 class IDs were generated once with a cryptographic random source (`python3 -c 'secrets.token_bytes(16)'`)
and are fixed constants in `crates/vst3/src/lib.rs`. rawDAWg's own IDs (`rawdawg.*`, class IDs starting `7A57D4A6`) are
not used; a test asserts it.

**Owner confirmation needed before the first public release:** vendor string and CLAP ID (the TDD lists them as proposed).
They are implemented as above and must not change after a release.

**2026-12-11:** v0.2.0 was published with the values above, so they are now fixed. The same day the repository moved
from `leo-aa88/event-horizon` to the `rawdawg-audio` organization; the vendor string and the CLAP ID keep `leo-aa88`
and are not renamed to follow the repository.

## Dependencies (pinned in `Cargo.toml`, locked in `Cargo.lock`; all from crates.io, no git dependencies)

| Crate | Version | Why | Licence |
|---|---|---|---|
| `clack-plugin`, `clack-extensions` (+ `clack-common`, `clap-sys`) | 0.2.0 | safe CLAP bindings (same family rawDAWg hosts with) | MIT OR Apache-2.0 |
| `vst3` (+ `com-scrape-types`) | 0.3.0 | VST3 bindings generated from the MIT-licensed VST 3.8 SDK | MIT OR Apache-2.0 |
| `baseview` | 0.4.2 | child window in a host parent (Win32, X11), GL context | MIT OR Apache-2.0 |
| `egui`, `egui-baseview`, `egui_glow` | 0.37.0 / 0.9.0 | immediate-mode UI and its baseview backend | MIT OR Apache-2.0 |
| `realfft` / `rustfft` | 3.5.1 / 6.x | STFT transforms | MIT |
| `serde`, `serde_json` | 1.0.230 / 1.0.157 | state/preset documents | MIT OR Apache-2.0 |

Toolchain: Rust 1.99.0 (`rust-toolchain.toml`). The complete transitive list with licence texts is generated into
`THIRD-PARTY-NOTICES.md` by `cargo about`; `cargo deny check licenses` enforces the allow-list in `deny.toml`.

API facts were taken from the pinned crate sources and their examples (`vst3-0.3.0/examples/gain.rs`,
`clack-plugin-0.2.0/README.md`, `baseview-0.4.2/src/host.rs`), not from memory.

## Licence

The repository owner created this repository with `LICENSE` = GNU AGPL v3. The crates therefore declare
`AGPL-3.0-or-later`. All dependencies are permissive (MIT/Apache-2.0/BSD/Zlib/ISC/Unicode/OFL for the embedded UI fonts)
and compatible with distributing the plugin under the AGPL. **Owner decision still open:** "or later" versus "only"
(rawDAWg uses `AGPL-3.0-only`); change the `license` field in `Cargo.toml` if "only" is wanted. Nothing is published.

## Threads

* Audio thread: owns the `Engine`. No allocation, locks, I/O, logging or panics on its path (guarded by tests).
* Host main/UI thread: parameter queries, state, editor window ownership.
* Editor UI thread: the host UI thread on Windows; on X11 `baseview` services the child window's own X connection on a
  plugin-owned thread. This is the normal way to embed on X11 (there is no shared message pump) and is not a top-level
  application event loop. Host callbacks the editor needs are marshalled back to the host main thread: CLAP
  `request_callback` plus a `timer-support` timer while the editor exists; VST3 `IRunLoop` timer.

Transport between them: atomics only (`SharedParams`, `SharedMeter`), a bounded lock-free queue with a non-real-time
backlog (editor → audio, never drops), and a sequence-locked mailbox for whole restored states.
