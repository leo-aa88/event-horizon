# Verification status

Date: 2026-12-11 · Machine: 12th Gen Intel Core i7-12650H, Windows 11 host with
WSL2 Ubuntu 22.04 (kernel 5.15.167.4-microsoft-standard-WSL2), Rust 1.99.0.

Words used: **PASS** (run here, result recorded), **PARTIAL** (part run, rest listed), **NOT RUN** (could be run but was
not; command given), **BLOCKED** (cannot be run: reason given). Nothing below is inferred from documentation alone.

## Gates

| Gate | Status | Evidence |
|---|---|---|
| `cargo fmt --all -- --check` | PASS | exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS | exit 0 |
| `cargo test --workspace --locked` (Linux) | PASS, 220 tests, 0 failed | [logs/cargo-test-linux.txt](logs/cargo-test-linux.txt) (run with `EH_REQUIRE_DISPLAY=1 LIBGL_ALWAYS_SOFTWARE=1`) |
| `cargo build --workspace --release --locked` (Linux) | PASS | exit 0 |
| Test suite executed natively on Windows 11 | PASS (cross-built `x86_64-pc-windows-gnu`, run through WSL interop) | [hosts-and-validators.md](hosts-and-validators.md#windows) |
| GitHub Actions, Ubuntu 22.04 | PASS: format, clippy, all 220 tests under Xvfb, release build, package, ABI smoke, checksums | [hosts-and-validators.md](hosts-and-validators.md#github-actions) |
| GitHub Actions, Windows 2022 (MSVC) | PASS: format, clippy, 217 tests, release build, package, ABI smoke, and the two Win32 embedding tests on Mesa's software OpenGL (the runner has no GPU driver) | [hosts-and-validators.md](hosts-and-validators.md#github-actions) |
| Win32 editor embedding on a real GPU driver | PASS with the gnu build on Windows 11; NOT RUN with the MSVC build | [hosts-and-validators.md](hosts-and-validators.md#windows) |
| Release workflow | dry run PASS on Ubuntu and Windows (version 0.1.1 stamped, archives built, unpacked and smoke-tested); PASS publishing v0.2.0 (run 48834072142 on `d23a241`, 2026-12-11, all four jobs green) | [hosts-and-validators.md](hosts-and-validators.md#github-actions) |
| EH-01 … EH-10 acceptance tests | PASS | [acceptance.md](acceptance.md) |
| EH-11 editor tests (real input) | PASS | [acceptance.md](acceptance.md#eh-11) |
| EH-12 rawDAWg journey | PARTIAL: scan, load, state restore, missing-plugin stand-in, remove/reinstall run; interactive and audible steps NOT RUN | [rawdawg.md](rawdawg.md) |
| EH-13 ABI, GUI embedding, validators | PASS for what is listed; real DAW hosts other than rawDAWg NOT RUN | [hosts-and-validators.md](hosts-and-validators.md) |
| EH-14 benchmark | PASS on this machine | [bench.md](bench.md) |
| EH-14 30-minute soak | PASS: exit 0, output finite and below the ceiling, RSS growth 0 KiB after warm-up | [logs/soak.txt](logs/soak.txt), [acceptance.md](acceptance.md#eh-14) |
| EH-14 real audio device xruns | BLOCKED | no sound card in WSL (only the ALSA `null` device) |
| EH-15 listening renders | PASS (generated, all finite) | [listening-manifest.md](listening-manifest.md) |
| EH-15 manual listening on Windows and Ubuntu | NOT RUN | needs a person and loudspeakers; see the manifest |
| Mutation checks | PASS, 41 of 41 killed | [mutation.md](mutation.md) |
| Adversarial review (2026-12-11) | 13 defects and 5 test gaps found, all fixed with regression tests; one gap left as is (embedding tests are silent without a display on local runs) | [review-2026-12-11.md](review-2026-12-11.md) |
| Licence audit | PASS | `cargo deny check licenses sources` → `licenses ok, sources ok` |
| Packaging + checksums + ABI smoke on packaged files | PASS (Linux; Windows gnu build) | [hosts-and-validators.md](hosts-and-validators.md#packaging) |

## Open items for the owner

1. Optional: run the two embedding tests of the MSVC build on a Windows machine with a GPU driver
   (`cargo test --locked -p event-horizon-clap -p event-horizon-vst3 --test "eh13_*_gui"`); CI covers them on a
   software OpenGL only.
2. Listen to `artifacts/listening/` (regenerate with `cargo xtask listen --out artifacts/listening`) at a safe level on
   both systems.
3. Do the interactive part of the rawDAWg journey on a machine with an audio device ([rawdawg.md](rawdawg.md) lists the
   exact steps that were not run).
4. Try at least one more real host per format and OS (for example REAPER or Bitwig): none is installed here.
5. Decide: vendor string / CLAP ID (implemented as proposed), `AGPL-3.0-or-later` vs `-only`.
6. rawDAWg cannot render third-party plugins offline (see [rawdawg-host-findings.md](rawdawg-host-findings.md)); that
   is a host limitation to report upstream, not something this plugin can change.
7. Under WSL the GPU driver crashes intermittently when GL windows are created and destroyed
   ([hosts-and-validators.md](hosts-and-validators.md#known-environment-issue-wsl-gpu-driver)). Not reproduced with
   software rendering; worth one check on a native Ubuntu machine.
