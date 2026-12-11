# Implementation plan

Contract: [Event-Horizon-TDD.md](../Event-Horizon-TDD.md). Decisions: [adr/](adr/). Live status: [PROGRESS.md](../PROGRESS.md).

The work is cut into vertical slices; each ends with real audio and tests, never with empty scaffolding.

| # | Slice | Contents | Exit evidence |
|---|---|---|---|
| 1 | Foundation | branch, workspace, pinned toolchain and lockfile, ADR 0001 | `cargo metadata --locked` |
| 2 | Core engine | parameter schema; delay/filter/diffusion blocks; 16-line dual FDN with Hadamard + Givens mixing; band decay; mix/bypass; safety limiters | unit tests; EH-01, EH-02, EH-07 |
| 3 | Recursive transforms | in-loop pitch shifter, gravity, entropy, resonators, mode profiles | EH-03, EH-05 |
| 4 | Granular / time | grain cloud, reverse, time warp | EH-04 |
| 5 | Spectral | STFT layer, freeze states, tail; all modes and presets | EH-01, EH-06 |
| 6 | State and edit model | canonical JSON state and presets; mutate, morph, undo; lock-free transport | state/edit unit tests; EH-08, EH-09, EH-10 |
| 7 | Editor | egui UI, `HostPort`, preset files, embedding window | EH-11 |
| 8 | Adapters | CLAP (clack) and VST3 (vst3) with ABI tests and native embedding tests | EH-13 |
| 9 | Tools and packaging | render, listening set, bench, soak, package, ABI smoke; CI for Ubuntu and Windows | EH-14, EH-15 artifacts |
| 10 | External verification | validators, independent hosts, rawDAWg journey, Windows; mutation checks; docs | `docs/verification/` |

Rules followed throughout:

* Tests render the production engine or load the real plugin binaries. No mock reverb, no UI-only assertions.
* A threshold from the TDD is never loosened to make a test pass; where a first measurement was inappropriate (for
  example reading the pitch of an overlap-add shifter from its single strongest FFT bin), the measurement and the reason
  are stated in the test and in `docs/verification/acceptance.md`.
* A gate that cannot be exercised here is recorded as BLOCKED or NOT RUN with the command that would exercise it.
* rawDAWg is read and run, never changed.
