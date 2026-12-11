# ABI tests, embedding, validators and hosts (EH-13)

## Automated ABI tests

The built plugin libraries are loaded with `dlopen` / `LoadLibrary` and driven through their public ABI by small hosts
written in the tests (`clack-host` for CLAP; the `vst3` bindings and hand-written `IBStream`, `IParameterChanges`,
`IComponentHandler`, `IPlugFrame`/`IRunLoop` for VST3).

| Suite | Tests | Linux | Windows 11 (gnu build) |
|---|---:|---|---|
| `eh13_clap_abi` | 12 | PASS | PASS |
| `eh13_vst3_abi` | 11 | PASS | PASS |
| `eh13_clap_gui` (native embedding) | 1 | PASS (X11) | PASS (HWND) |
| `eh13_vst3_gui` (native embedding) | 1 | PASS (X11, host `IRunLoop`) | PASS (HWND) |

Covered: stable identity (CLAP ID, features, two VST3 class IDs, sub-categories, not rawDAWg's ID scheme); one stereo
in/out, other layouts and 64-bit refused; 35 parameters matching the schema with exactly one bypass flag; audio
bit-identical to the engine for block sizes 1, 17, 256, mixed, with events at their sample offsets, out-of-place and
(VST3) in-place; latency 0; tail finite / infinite / host notification (CLAP); `SLEEP` only when quiet; bypass exact dry;
state round trip and transactional rejection; state loaded while active; saved Freeze reopens armed; flush while
inactive; editor edits arriving as begin/value/end gestures; 10 000 queued edits with none lost; 6000 automation points
in one block with final values kept and the overload counted; no allocation in `process`; instances independent.

Embedding tests: negotiate the platform API (floating, Wayland and the other OS's API refused), create, size 640×480,
minimum 420×320, parent, show, a real child window appears in the host window, host-driven resize is followed, hide,
show, destroy removes the child, three open/close cycles, and destroying the plugin (or releasing the view) with the
editor open removes the child.

## Windows <a id="windows"></a>

There is no Rust toolchain on the Windows side of this machine and no MSVC cross toolchain, so:

* The workspace was cross-compiled for `x86_64-pc-windows-gnu` (linker `x86_64-w64-mingw32-gcc`):
  `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo test --locked --target x86_64-pc-windows-gnu --workspace --no-run`
* Every test executable was then run **natively on Windows 11** through WSL interop. Result: core 83 unit tests and
  EH-01 … EH-10 (67 tests; the one test that reads the Linux source tree was skipped), editor 17, CLAP ABI 12,
  VST3 ABI 11, both Win32 embedding tests: all passed.
* The packaged Windows binaries import only system DLLs (`KERNEL32`, `USER32`, `gdi32`, `opengl32`, UCRT API sets);
  exports are exactly `clap_entry` and `GetPluginFactory` / `InitDll` / `ExitDll`.

The MSVC build is covered by CI (next section).

## GitHub Actions <a id="github-actions"></a>

Workflow `.github/workflows/ci.yml`, [run 48746873366](https://github.com/rawdawg-audio/event-horizon/actions/runs/48746873366) on `main`, commit `e1d5cfb` (2026-12-11, after the
review fixes and the `windows-sys` 0.101.0 update): **both jobs green**. After the repository's transfer to
`rawdawg-audio`, [run 48867796627](https://github.com/rawdawg-audio/event-horizon/actions/runs/48867796627) on commit
`ca972a1` was green on both jobs again (Ubuntu 220 tests, Windows 219, 0 failed). The first fully green run was
[48721431204](https://github.com/rawdawg-audio/event-horizon/actions/runs/48721431204) on `b6b1e56`.

| Job | Step | Result |
|---|---|---|
| Ubuntu x86_64 (`ubuntu-22.04`) | format, clippy | success |
| | `xvfb-run -a cargo test --workspace --locked --no-fail-fast` with `EH_REQUIRE_DISPLAY=1` (all 220 tests, both X11 embedding tests and the review regression tests included) | success |
| | release build, package, ABI smoke test of the packaged files, `sha256sum -c` | success |
| Windows x64 (`windows-2022`, MSVC toolchain) | format, clippy | success |
| | all tests except the two embedding tests (217: core 83, EH-01 … EH-10, editor 17, CLAP ABI 12, VST3 unit 2 and ABI 11, and the review regression tests; one more regression test is Linux-only) | success |
| | release build, package, ABI smoke test of the packaged files (both formats bit-identical to the engine over 24000 frames; exports `clap_entry`, `GetPluginFactory`, `InitDll`, `ExitDll`) | success |
| | the two Win32 embedding tests (`eh13_clap_gui`, `eh13_vst3_gui`) **with Mesa's software OpenGL** | success |

**The Windows embedding tests and OpenGL.** GitHub's Windows runners have no GPU driver. Without help, creating the
editor window fails there inside the windowing library's OpenGL setup: the plugin reports
`could not create the editor window: The operation completed successfully. (0x00000000)` (a Win32 call that failed
without setting an error code) through CLAP, VST3 `IPlugView::attached` returns `kResultFalse`, and neither format
crashes ([run 48714516866](https://github.com/rawdawg-audio/event-horizon/actions/runs/48714516866), commit `38d5909`, where that step failed). Which OpenGL call fails was not
isolated. With the owner's approval the Windows job now downloads Mesa 26.3.1 for Windows
(`pal1000/mesa-dist-win`, pinned by version and SHA-256) and places `opengl32.dll` and `libgallium_wgl.dll` next to the
test executables for that one step; with it both tests pass (three open/resize/hide/show/close rounds each, then
teardown with the editor open). Mesa is used in CI only and is never packaged. What this shows and does not show:

* shown: the MSVC build embeds, resizes and tears down its editor in a Win32 parent on a software OpenGL;
* shown separately: the gnu build does the same on Windows 11 with a real GPU driver (above);
* not shown: the MSVC build on a real GPU driver (needs a Windows machine with a Rust MSVC toolchain).

Two defects were found and fixed by the first CI runs: a cast that clippy rejects only on Windows (`6899d53`), and the
CLAP adapter discarding the reason when the editor window cannot be created (`d24b853`).

The benchmark step is informational on shared runners; on the Windows runner (48 kHz / 256, run 48714516866): default
patch p99 350 µs, all transforms at maximum in the worst mode p99 499 µs.

**Release workflow.** `.github/workflows/release.yml` builds, unpacks and smoke-tests one archive per platform and
publishes a GitHub Release; see `CONTRIBUTING.md`. Its dry run was executed on GitHub ([run 48750193884](https://github.com/rawdawg-audio/event-horizon/actions/runs/48750193884),
commit `e1d5cfb`): the green CI run was found, the version resolved to 0.1.1 (patch over 0.1.0), and on both Ubuntu
and Windows the version was stamped, the package built and archived, the archive unpacked again, its checksums
verified, and both plugin binaries loaded through their real entry points (they report 0.1.1 and process audio
identically to the engine). The publish job was skipped, as a dry run requires: no tag and no release exist. The
publish job itself (creating the release and its tag) had therefore not run then.

The first real release ran later the same day: [run 48834072142](https://github.com/rawdawg-audio/event-horizon/actions/runs/48834072142)
on `main`, commit `d23a241`, all four jobs (resolve version, Ubuntu archive, Windows archive, publish) succeeded and
published [v0.2.0](https://github.com/rawdawg-audio/event-horizon/releases/tag/v0.2.0) with
`event-horizon-0.2.0-linux-x86_64.tar.gz`, `event-horizon-0.2.0-windows-x86_64.zip` and `SHA256SUMS.txt`.

## Validators

| Validator | Target | Result | Log |
|---|---|---|---|
| clap-validator 0.4.1 (official release binary) | Linux package | **33 passed, 0 failed, 0 warnings, 11 skipped** | [logs/clap-validator-linux.txt](logs/clap-validator-linux.txt) |
| clap-validator 0.4.1 | Windows package (gnu build), run on Windows 11 | **32 passed, 0 failed, 0 warnings, 12 skipped** | [logs/clap-validator-windows-gnu.txt](logs/clap-validator-windows-gnu.txt) |
| pluginval 1.0.4, strictness 10, in-process | Linux VST3 bundle, software GL | **SUCCESS** (13 of 13 runs) | [logs/pluginval-linux-software-gl.txt](logs/pluginval-linux-software-gl.txt) |
| pluginval 1.0.4, strictness 10, in-process | Windows VST3 bundle (gnu build), run on Windows 11 | **SUCCESS** | [logs/pluginval-windows-gnu.txt](logs/pluginval-windows-gnu.txt) |
| Steinberg `validator` (VST3 SDK) | — | NOT RUN | needs the SDK built from source: `git clone --recursive https://github.com/steinbergmedia/vst3sdk && cmake -B build vst3sdk && cmake --build build --target validator`, then `validator "Event Horizon.vst3"` |

Skipped clap-validator tests are for features the plugin does not have by design: preset-discovery factory, 64-bit
audio, note ports, configurable/activatable audio ports (and one Unix-only scan test on Windows).

Commands:

```bash
clap-validator validate "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.clap"
```

```bash
LIBGL_ALWAYS_SOFTWARE=1 pluginval --strictness-level 10 --validate-in-process --validate "dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.vst3"
```

pluginval is built on JUCE's VST3 host, so it is an independent host implementation, but it is a validator. It is **not**
counted as the "independent real host" gate.

## Independent real hosts

| Host | Format | OS | Status |
|---|---|---|---|
| rawDAWg 26876b0 (unmodified) | CLAP, VST3 | Ubuntu (WSL2) | PARTIAL — see [rawdawg.md](rawdawg.md) |
| Any other DAW (REAPER, Bitwig, Ardour, …) | CLAP, VST3 | Ubuntu | NOT RUN — none installed |
| Any DAW | CLAP, VST3 | Windows | NOT RUN — none with CLAP/VST3 hosting was used; the Windows machine has other plugins installed but no host was driven |

## Packaging <a id="packaging"></a>

`cargo xtask package` → `dist/event-horizon-0.1.0-linux-x86_64/`:

```text
Event Horizon.clap
Event Horizon.vst3/Contents/x86_64-linux/Event Horizon.so
INSTALL.txt  LICENSE  THIRD-PARTY-NOTICES.md  SHA256SUMS
```

* `sha256sum -c SHA256SUMS`: all OK.
* `cargo xtask abi-smoke --clap … --vst3 …` on the packaged files: entry points exported, identity correct, audio equal
  to the engine (difference 0.0).
* Exported symbols: the CLAP library exports only `clap_entry`; the VST3 module only `GetPluginFactory`, `ModuleEntry`,
  `ModuleExit`.
* `cargo xtask install --from <package>` into an empty home directory puts the files in `~/.clap` and `~/.vst3`
  (used for the rawDAWg scan). No elevated install was made anywhere.
* `cargo xtask package --target x86_64-pc-windows-gnu` produces the Windows layout
  (`Event Horizon.vst3/Contents/x86_64-win/Event Horizon.vst3`); the release artefacts are meant to come from the MSVC
  CI job.

Nothing was published or uploaded.

## Known environment issue: WSL GPU driver <a id="known-environment-issue-wsl-gpu-driver"></a>

On this WSL2 machine (Intel GPU through Mesa's D3D12 driver) programs that create and destroy OpenGL windows crash
intermittently **inside the driver stack**: `swrast_dri.so` ("segfault at 60" during `eglInitialize`) or a
"double free" inside `/usr/lib/wsl/drivers/…/libigd12dxva64.so` (backtraces from the WSL crash dumps).

| Program | Default (WSL D3D12) driver | `LIBGL_ALWAYS_SOFTWARE=1` |
|---|---|---|
| `eh13_clap_gui` | 20 passed, 5 crashed | 25 passed |
| `eh13_vst3_gui` | 25 passed | 25 passed |
| pluginval, strictness 10 | 11 passed, 1 crashed | 13 passed |

Because it never happens with software rendering and the faulting code is the driver, this is treated as an environment
defect, not a plugin defect. It has **not** been checked on a native Ubuntu installation or under Xvfb in CI (both use
other drivers); that check is open. A separate, deterministic crash on reopening the editor (GL libraries unloaded with
live thread-local destructors) was a real issue and is fixed (ADR 0002, limitation 8).
