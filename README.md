# Event Horizon

An experimental stereo reverb and spatial instrument. Play one note or chord and it becomes a space of its own: huge,
diffuse, moving, rising or sinking, granular, frozen.

Event Horizon is an ordinary third-party audio effect, distributed as **CLAP** and **VST3** for **Windows x64** and
**Ubuntu x86_64**. It is developed and tested against [rawDAWg](https://github.com/rawdawg-audio/rawDAWg) as a reference host
but does not depend on it, is not part of it, and works in other CLAP/VST3 hosts.

> Status: version 0.2.0, [released](https://github.com/rawdawg-audio/event-horizon/releases/tag/v0.2.0) on
> 2026-12-11. What is verified, and what is not yet, is listed in
> [PROGRESS.md](PROGRESS.md) and [docs/verification/](docs/verification/README.md).

## What it does

* Two interacting eight-line feedback delay networks (16 lines), orthogonal mixing, evolving cross-coupling, stereo
  diffusion, four-band decay.
* Ten spaces: Nebula, Event Horizon, Ascension, Quantum Foam, Dark Matter, Wormhole, Hyperspace, Parallel Universe,
  Singularity, Alien Cathedral.
* Recursive pitch (Shimmer, ±24 semitones with cents), Gravity (slow pitch drift of the whole tail), granular clouds
  with reverse, Time Warp, Entropy, tuned resonators with an adjustable root, seeded Chaos and Evolution.
* Spectral Freeze: capture the wet spectrum and hold it for as long as you like, at a stable level.
* 13 factory presets, preset files, deterministic Mutate with per-control locks, a four-corner XY Morph pad, local
  Undo/Redo, real output and protection meters.
* Zero latency on the dry path. Safe by construction: bounded feedback, a wet ceiling, sanitized input.

See the [user guide](docs/USER_GUIDE.md).

## Install

Packages contain `Event Horizon.clap`, the folder `Event Horizon.vst3`, `LICENSE`, `THIRD-PARTY-NOTICES.md`,
`INSTALL.txt` and `SHA256SUMS`. No administrator rights are needed.

| | CLAP | VST3 |
|---|---|---|
| Ubuntu | `~/.clap/` | `~/.vst3/` |
| Windows | `%LOCALAPPDATA%\Programs\Common\CLAP\` | `%LOCALAPPDATA%\Programs\Common\VST3\` |

Then rescan plugins in your host (rawDAWg: Settings › Plugins › Scan plugin folders).

## Build

Rust 1.99.0 is pinned in `rust-toolchain.toml`. On Ubuntu the editor needs X11 and OpenGL development files:

```bash
sudo apt install build-essential pkg-config libx11-dev libx11-xcb-dev libxcb1-dev libxcursor-dev libgl1-mesa-dev libegl1-mesa-dev
```

```bash
cargo fmt --all -- --check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo test --workspace --locked
```

```bash
cargo build --workspace --release --locked
```

The editor embedding tests need an X display. Without one they report `NOT RUN`; in CI they run under Xvfb with
`EH_REQUIRE_DISPLAY=1`, which turns a missing display into a failure:

```bash
EH_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked
```

## Tools

```bash
cargo xtask package
```

```bash
cargo xtask abi-smoke --clap "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.clap" --vst3 "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.vst3"
```

```bash
cargo xtask install --from dist/event-horizon-0.1.0-linux-x86_64
```

```bash
cargo xtask render --preset "Dying Star" --input chord --seconds 14 --out dying-star.wav
```

```bash
cargo xtask listen --out artifacts/listening
```

```bash
cargo xtask bench --out docs/verification/bench.md
```

```bash
cargo xtask soak --minutes 30
```

## Repository layout

| Path | Contents |
|---|---|
| `crates/core` | audio engine, parameter schema, state/preset format, mutate/morph/undo model |
| `crates/editor` | the shared editor (egui) and its embedding window |
| `crates/clap`, `crates/vst3` | the two plugin adapters |
| `xtask` | render, listening set, benchmark, soak, packaging, ABI smoke test |
| `docs/adr` | decisions: scope, identities, invariants, limitations |
| `docs/verification` | measured results and open gates |
| `Event-Horizon-TDD.md` | the design and acceptance contract |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) (ground rules, setup, checks, releases), the
[Code of Conduct](CODE_OF_CONDUCT.md) and [SECURITY.md](SECURITY.md). Coding agents: [AGENTS.md](AGENTS.md).

## Licence

GNU Affero General Public License v3 (see `LICENSE`). Third-party notices: `THIRD-PARTY-NOTICES.md`.
