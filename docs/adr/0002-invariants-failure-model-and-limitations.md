# ADR 0002 — Invariants, failure model, accepted limitations, verification

Status: accepted for the `impl/event-horizon-v1` branch · 2026-12-10

## Invariants and how each failure is handled

| Invariant | Mechanism | Evidence |
|---|---|---|
| Zero dry-path latency | dry is the (finite) input sample; every delay is in the wet path; latency reported as 0 in both formats | EH-02 `predelay_never_delays_the_dry_signal`, ABI tests |
| Mix 0 and Bypass are exact dry | mix gains snap to exactly 1/0; bypass is a 20 ms crossfade that ends in a pass-through branch | EH-01, EH-07, ABI bypass tests |
| Output does not depend on block partition | per-sample engine; control cadence on the absolute sample counter; events applied at their sample | EH-08 (0.0 difference for 7 partitions) |
| Bounded energy | orthogonal mixing, per-line gains < 1, replacement (not additive) transform branches with headroom, loop RMS limiter, soft bound on every tank write, instant-attack wet ceiling at 0.98 | EH-07 (each of the three protection stages has its own test: `protection_is_reported_not_hidden`, `loop_limiter_holds_the_tank_level_and_reports_it`, `tank_bound_limits_every_write_into_the_delay_lines`) |
| No NaN/Inf | input sanitized; NaN/Inf parameters ignored; every tank write and the wet sum are checked; a non-finite value triggers a bounded full clear and is counted in the meter (`poison_resets`, expected 0) | EH-07 |
| No heap, lock or I/O on the audio thread | everything allocated in `Engine::new`; counting-allocator tests through the engine and through both ABIs | EH-09, ABI tests |
| Freeze is indefinite but finite-energy | held magnitudes, phases locked to spectral peaks; outside the feedback loop; tank stays dissipative | EH-06 (±0.01 dB over 65 s) |
| State is transactional | documents are parsed and validated completely before anything is applied; no audio in state | state unit tests, EH-10, ABI tests |
| Editor never fights the host | host changes update read-outs, are never echoed, and are stripped from local undo history | edit-model tests, EH-11 |
| Honest telemetry | meters come from the audio thread; "audio not running" / "unavailable" are shown instead of stale or invented data | EH-11 |
| "Quiet" means nothing is left to come out | the engine reports quiet (CLAP `SLEEP`, VST3 silence flags) only after input, wet output and tank have been silent for longer than all internal buffers together (pre-delay, tank lines, grain history, shifter windows, spectral frames) | `review_regressions` (core, CLAP) |
| A state restore is newer than every edit made before it | editor edits carry the restore generation they were made in; the audio thread drops values older than the state it holds and keeps values newer than it until that state has arrived; an applied value is written back to the reported values | `review_regressions` (CLAP) |
| The host is never called while the editor holds a lock | adapters only queue edits inside `begin/set/end`; delivery happens after the frame (`HostPort::frame_done`) or on the host's timer | `review_regressions` (VST3) |
| Every gesture the host saw begin also ends | a host restore that interrupts a drag, and closing the editor during a drag, both end the gesture at the host | `review_regressions` (core, editor) |

## Overload and misuse

* Editor edits faster than the audio thread drains them: the lock-free queue refuses when full and the producer keeps the
  surplus, in order, in a non-real-time backlog. Nothing is dropped (CLAP test with 10 000 edits).
* Host output-event queue full (CLAP): the engine already has the value; the parameter is re-reported on later blocks.
* More than 4096 automation points in one VST3 block: the points that do not fit lose their position, not their
  effect. The final value of every parameter is applied at the end of the block and the block is counted in
  `automation_overflows` (visible to tests; rawDAWg's own limit is 64 points per parameter per block).
* A VST3 host that delivers no input bus, or null input channel pointers, with a valid output: treated as silence in;
  the tail and the block's automation are processed into the output.
* An editor edit while the plugin is active but the host is not calling `process` (after the plugin's own `SLEEP`, or
  with the transport stopped): the CLAP adapter asks the host for a flush.
* Grain pool full: the start is skipped and counted (`grains_skipped`); never queued.
* A VST3 host that calls `setActive` while `process` runs: the audio thread only *tries* to take the engine and skips the
  block; it never waits and there is no data race.
* Unsupported sample rate (below 1 kHz or above 768 kHz; the user guide recommends 22.05–384 kHz), block size, bus
  layout or 64-bit processing: refused explicitly at activation / negotiation.

## Accepted limitations (documented, not hidden)

1. **Effective decay.** RT60 is calibrated (±20 %, measured ±7.1 %) only for the linear case. Shimmer, Gravity, Entropy,
   grains, resonators and the loop limiter move or absorb energy, so the audible tail of a transforming patch is shorter
   than the Decay value. Very hot sustained input into very long decays is held at the wet ceiling (reported as gain
   reduction).
2. **Mode baselines.** Event Horizon and Ascension carry a gravity bias (−0.25 / +0.20) and Singularity a spectral-blend
   floor (0.4) even when the related controls are at zero; every other transform is exactly off at amount zero.
3. **Locks are shared by Mutate and Morph.** One lock set protects against both; Mix, Wet trim, Seed, Resonance note,
   Pitch interval, Freeze and Bypass are locked by default. Bypass cannot be unlocked.
4. **Undo is parameter-only and plugin-local.** Capturing a corner or changing a lock is not an undo step. How a host
   groups the resulting parameter gestures in its own undo is up to the host.
5. **Armed freeze.** A session saved with Freeze on reopens empty and armed; it captures at the first energy plateau of
   real wet signal (at most 64 analysis frames after sound arrives), not the very first non-silent frame, so it holds the
   body of the sound rather than its first milliseconds.
6. **Preset files use an in-editor list**, not a native file dialog (no extra event loop or toolkit inside the host):
   a per-user preset folder plus an "import path" field. Overwriting needs a second, explicit click.
7. **Editor embedding:** Win32 `HWND` and X11 (including XWayland) only; embedded only. Hosts that offer neither keep
   working through their generic parameter UI.
   The editor draws with OpenGL. On a machine without a usable OpenGL driver (seen on GitHub's GPU-less Windows
   runners, where the windowing library's OpenGL setup fails) the editor refuses to open: CLAP `gui.set_parent`
   returns an error that carries the reason, VST3 `IPlugView::attached` returns `kResultFalse`. Audio, parameters and
   state are unaffected. There is no non-OpenGL fallback renderer.
8. **GL libraries stay loaded (Linux).** After the first editor window, the libraries its GL context loaded are pinned
   for the life of the host process; unloading them crashes the host on the next thread exit (reproduced). What is
   pinned is whatever the process loads while the window and its GL context are being created and while each of the
   first four frames is painted. A library another thread loads in exactly those moments is pinned too; one loaded
   while the editor merely exists (hidden, or later) is not.
9. **VST3 tail has no change notification** in the format; hosts poll `getTailSamples`. CLAP hosts are notified.
10. **VST3 telemetry needs `IConnectionPoint`.** If a host does not connect processor and controller, the editor shows
    "Meters unavailable in this host".
11. **VST3 host without `IRunLoop` on Linux:** editor edits are then delivered to `IComponentHandler` from the editor's
    thread (there is nowhere else to deliver them from).
12. **Panics.** There are none by design on the audio path. If one happened, CLAP entry points catch it (clack); a VST3
    entry point would abort the process, because unwinding across the C ABI is not allowed.
13. **Performance numbers** are from one machine (see `docs/verification/bench.md`); no audio-device xrun measurement
    was possible in the build environment.

## Verification layers

1. Unit tests in every module (DSP blocks, schema, state, edit model, transport).
2. Acceptance tests EH-01…EH-10 on the production engine (`crates/core/tests`).
3. EH-11 editor tests with real pointer/keyboard input (`crates/editor/tests`).
4. EH-13 ABI tests that `dlopen` the built plugin binaries and drive them through CLAP / VST3 (`crates/*/tests`),
   including native X11 embedding.
5. Tools: `cargo xtask abi-smoke` on packaged artifacts, `bench`, `soak`, `listen`.
6. External: validators and hosts — results and open gates in `docs/verification/`.
7. Mutation checks: each major behaviour was removed once to see its test fail (`docs/verification/mutation.md`).
