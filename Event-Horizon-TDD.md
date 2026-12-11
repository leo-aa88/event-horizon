# Event Horizon — Independent Experimental Reverb Plugin
## Technical Design Document / implementation and review contract

**Status:** revised proposal for independent implementation · **Date:** 2026-12-10
**Repository:** `rawdawg-audio/event-horizon` (created as `leo-aa88/event-horizon`; transferred to the `rawdawg-audio` organization on 2026-12-11).
**Reference host:** [rawDAWg](https://github.com/rawdawg-audio/rawDAWg) at [26876b0](https://github.com/rawdawg-audio/rawDAWg/commit/26876b0cd657be8c906332d8f7ce2897561e9cef). Reference only, not a dependency.
**Product:** Event Horizon — experimental stereo spatial processor, independently installable CLAP/VST3 audio effect for Windows and Ubuntu.
**Document intent:** end-to-end implementation and review contract, not a claim of completed implementation. MUST/SHOULD denote acceptance requirements/recommendations.

## 1. Goal and product boundary

A synth note or chord becomes a world of its own: immense, diffuse, moving, ascending/descending, granular, frozen or alien. The musician should get a striking result in seconds, then spend minutes exploring the tail without playing another note. Maximum expressiveness, minimum cognitive overhead.

rawDAWg stays minimal: it supplies instruments, routing and a general-purpose plugin host. Event Horizon supplies creative complexity, owns its UI/DSP/presets, and ships separately. It MUST NOT be linked into rawDAWg, added to its native effect catalogue, included in its default packages, or require rawDAWg-specific code/protocols. rawDAWg sees it as an ordinary third-party CLAP or VST3 effect. Other compatible hosts must work too.

**Primary journey:** independently install Event Horizon → scan plugins in rawDAWg → play its synthesizer → add Event Horizon to an insert or send bus → open plugin editor → choose Nebula/Ascension → adjust Gravity/Chaos → capture Freeze → mutate/morph and automate → save/reopen host session → render a user-bounded tail. Repeat in independent CLAP/VST3 hosts.

**Scope:** all ten modes, recursive transposition, granular destruction, temporal warping, evolving feedback topology, harmonic mutation, spectral freeze/blur, stereo movement, band-dependent decay, deterministic mutation and locking, plugin-owned XY morph, host automation, resonance root parameter, preset exchange, versioned host state, editor, test renderer, independent packaging and cross-platform validation.

**Non-goals:** rawDAWg modifications, shared runtime or private host APIs, standalone DAW/synth, VST2/AU, cloud/accounts, GPU audio DSP, arbitrary graph or modulation language, direct MIDI-note input (root automation and host MIDI mapping where supported), full audio buffer serialization, unbounded offline render, or physical/binaural space simulation. Stereo main in/out only; reject unsupported layouts. No changes to rawDAWg's licensing or current effect suite. Any real rawDAWg host bug is a separately reported issue with a minimal standard-plugin repro, not license to special-case Event Horizon in the host.

## 2. Independent repository and implementation architecture

### 2.1 Workspace and dependencies

Use Rust stable (pin toolchain and lockfile); native GUI, dark theme. Prefer a small Cargo workspace with these boundaries (names may be adjusted before first commit):

| Component | Responsibility |
|---|---|
| crates/core | Self-contained audio engine, descriptors, smoothing, state, factory presets, mutation/morph algorithms, tests; no host SDK/UI/platform dependencies |
| crates/editor | Shared native editor for both formats, control/state port, gesture handling, plugin-local history, telemetry display; never directly accesses audio-owned state |
| crates/clap | CLAP entry/factory, stereo ports, lifecycle, parameter events, state, latency/tail, GUI, host notifications |
| crates/vst3 | VST3 processor/controller factory, lifecycle, stereo bus negotiation, param queues, state transfer, tail/latency, GUI |
| tools/ or xtask | Deterministic headless render/bench, ABI smoke tests, package verification, fixtures (no production dependency) |

One core implementation, one editor implementation, two thin adapters. No generic plugin framework written from scratch beyond the glue required for this effect. Candidate dependencies: `clack-plugin` with needed extensions and `vst3` bindings (as used by rawDAWg), egui and a suitable native child-window/painter integration, rustfft/realfft, serde/serde_json. Inspect actual crate source and official pinned ABI docs before selecting versions. An existing compatible maintained framework is acceptable only if it demonstrably supports both formats, native embedding on both OSes, sample offsets, tail/state and license; do not add a second framework or depend on rawDAWg internals. Pin dependencies, review transitive licenses, commit Cargo.lock; no unpinned Git deps. The new repository license/publisher are owner decisions; proposed AGPL-3.0 consistent with rawDAWg, not authorized here to publish or assign a license. Do not copy rawDAWg code unless owner approves reuse and licensing/attribution is settled; use its concepts and public docs as reference.

### 2.2 Reference host, not a code target

The inspected rawDAWg reference has standard CLAP/VST3 third-party hosting, isolated scanning/quarantine, mixer insert browser, generic parameter controls, native editor embedding, opaque plugin state and an offline renderer. See [README](https://github.com/rawdawg-audio/rawDAWg/blob/26876b0cd657be8c906332d8f7ce2897561e9cef/README.md), [PLUGIN_API](https://github.com/rawdawg-audio/rawDAWg/blob/26876b0cd657be8c906332d8f7ce2897561e9cef/docs/PLUGIN_API.md), [TESTING](https://github.com/rawdawg-audio/rawDAWg/blob/26876b0cd657be8c906332d8f7ce2897561e9cef/docs/TESTING.md), and `crates/plugin-host`, `crates/app/src/ui/mixer.rs` for actual host support. The rawDAWg AGENTS.md governs that repository only; use its RT discipline as a reference and create Event Horizon's own plan/ADR/evidence. Its own reverb, granular, spectral and rack algorithms are illustrative, not dependencies.

Test against a released/current rawDAWg checkout in a disposable test project, never modify its source or require a fork. Scan installed standard bundles; ensure no duplicates, quarantine on failure, stereo audio and generic parameters, custom editor, save/reopen, bypass, automation and offline export. Report any host behavior not currently supported (e.g. particular host editor or automation feature) independently; do not relabel unsupported paths as PASS.

### 2.3 Concurrency and ABI boundaries

- Core owns all audio state exclusively on processing thread. Off-RT prepare allocates delay rings, windows, plans and buffers; reset is bounded and allocation-free. Adapters convert host event queues into preallocated bounded sample-offset events or process spans directly; preserve event order. No alloc/free, mutex, I/O, format/log, thread creation or panic on RT. Bound events explicitly and handle overload safely without silent loss.
- UI/main thread owns edit model and preset/undo/morph state. Use bounded SPSC/event transport or atomic parameter targets with established real-time-safe semantics. Host parameter events take precedence over editor targets at same offset; adopt actual host callback/thread rules. No UI locks on audio thread. Publish bounded telemetry snapshots without blocking. Programmatic state changes validate off-thread, commit atomically at permitted boundary, notify host as required; no hidden concurrent DSP mutation or wrong instance.
- CLAP: standard descriptor/factory/lifecycle, audio ports, params, state, latency, tail and GUI; correct host flush/rescan/dirty/tail notifications on mandated thread, process statuses/silence/sleep; fixed stereo f32; advertise only supported capabilities. VST3: stable processor/controller IDs, correct component/controller state transfer, queues, f32 stereo bus negotiation, bypass, tail/latency, editor view, lifecycle, ownership/refcounts, correct host restart notifications. Explicitly reject unsupported f64/bus arrangements instead of misprocessing. Validate ABI buffers/counts and prevent panic unwinding across FFI; document each unsafe block. Verify pinned ABI requirements rather than inventing signatures.
- Plugin GUI embeds in host-provided native child window (Windows HWND and Linux X11/XWayland where supported); do not launch an independent event loop inside host or require full DAW UI. Generic host controls still work when custom GUI is unavailable, and advertise unsupported GUI combinations truthfully.

### 2.4 Stable identity and distribution (append only)

| Item | Contract |
|---|---|
| Display | Event Horizon |
| Vendor | Owner-selected independent publisher (resolve before release); no impersonation |
| CLAP ID | proposed `com.leo-aa88.event-horizon` (confirm before first release, then immutable); audio-effect, stereo, reverb |
| VST3 | Generate two unique fixed 128-bit processor/controller class IDs once, record as constants in source + ADR; Fx / Reverb category; do not use or append to rawDAWg's class ID scheme |
| State version | independent Event Horizon version 1, same canonical payload for both formats |
| Preset extension | proposed `.eventhorizonpreset`, JSON with plugin identity/version/metadata and state |
| Distribution | independent Windows x64 and Ubuntu Linux x86_64 .clap and .vst3 artifacts, per-format standard install paths, checksums and license notices; no rawDAWg bundle |

CI builds and tests both OSes; package valid binaries/bundles using pinned ABI conventions, validate exported symbols and standard installation in a clean user folder (no privileged installs without approval). No publication without owner approval.

## 3. DSP architecture

```text
stereo in ──┬───────────────────────────────── dry ─────────────────────┐
            └─ input gain / DC reject / predelay / stereo diffusion     │
                           │                                           │
                  orthogonal L/R injection                            │
                    ┌──────┴──────┐                                    │
                    │  Tank A (8) │ ⇄ orthogonal coupling ⇄ Tank B (8)  │
                    └──────┬──────┘                                    │
                           │                                           │
       each read → damping / band decay → H8 → cross-tank rotation     │
                           │                                           │
      bounded blend of direct, transposed, granular, dispersive taps    │
                           │                                           │
           gain budget + DC rejection + safety → write delay lines    │
                           │                                           │
                 stereo decorrelated tank taps                         │
                    ├─ main wet ───────────────────┐                   │
                    └─ STFT capture / freeze / blur ─┤                   │
                                            blend / width / gain      │
                                                   wet ─────── mix ────┘
                                                               output
```

### 3.1 Tank, diffusion and topology
- Preallocate 16 fractional delay rings, stereo predelay (0–250 ms), stereo input diffusion (4 allpasses per side), all pitch/grain/FFT buffers and fixed scratch during prepare. Use f32 planar audio, f64 counters/time where warranted. First read all lines, then compute writes so topology is single-sample causal.
- Suggested base delays in ms: A=[29.7,37.1,41.9,53.3,61.7,71.9,83.9,97.1]; B=[31.3,43.7,47.9,59.9,67.1,79.7,89.3,109.1]. Size multiplies by 0.5–4; mode profiles scale within prepared bounds (max 800 ms per line including modulation). Choose distinct lengths in samples; avoid short common factors; clamp interpolation taps, never resize on audio thread.
- Independently signed, unit-norm orthogonal L/R injection vectors, and stereo tap projections. A mono input creates a decorrelated tail; antiphase stereo must not disappear from wet.
- Normalized fast Hadamard H8 = H/sqrt(8) per tank; cross-couple corresponding coordinates with Givens rotations (cos θ, -sin θ; sin θ, cos θ). Products of orthogonal maps stay orthogonal as θ varies, unlike unnormalized arbitrary matrix morphs. Topology/Evolution vary bounded rotation angles/rates; coupling zero yields two independent spaces. Mode changes morph coefficients and crossfade read heads (30–100 ms), not rebuild or abruptly clear the tanks.
- Gain per line for nominal decay T60 seconds: g_i = 10^(-3 d_i/(T60 fs)) where d_i is nominal delay samples. Size and decay smoothly recompute gains on fixed internal control cadence; cap strictly below unity in non-freeze mode. A conservative effective maximum may shorten extreme tails; document measured effect, never promise exact RT60 for transformative modes. No artificial sustain on silent input.
- Four band damping: use stable complementary crossover/filter banks or equivalent bounded-energy attenuation for frequency-dependent decay. Bands low (<250 Hz), low-mid, high-mid, high (>4 kHz); shape modifies attenuation relative to nominal decay, not uncontrolled EQ boost. DC blocker in recirculation, low/high cut and wet tone control. Validate coefficient changes for finite/stable response.

### 3.2 Recursive transforms: actual feedback, not serial post-FX
Compute a dry feedback vector u; transform selected low-rank projections of u with bounded, energy-normalized operators, re-inject into designated lines via normalized vectors. For each transformed subspace, replace part of u rather than adding an unrestricted parallel loop. Keep the contribution budget across all branches <= target feedback gain, with conservative headroom for overlapping windows, resonators, interpolation and modulation. A normalized matrix alone does not establish stability with time-varying delays or transposition; measure worst cases, provide protective gain reduction and bounds.

- **Gravity / pitch:** smooth dual read-head overlap-add pitch shifter in the loop (or equivalent bounded causal algorithm), ratio 2^(semitones/12), continuously variable -24..+24 st including fractional cents. 20–100 ms window, normalized crossfade; amount 0 exactly disables contribution. Cascades repeat the chosen shift each traversal. Gravity independently controls direction/depth of slow asymmetric delay motion; limit read-head speed so interpolation remains safe (e.g. |change| <0.25 sample/sample outside crossfades). Shimmer denotes amount of recursive pitch transformation; negative interval yields descent.
- **Granular:** causal ring history of tank projection, 80–500 ms lookback; fixed pool <=32 grains total (not per line), 10–250 ms duration, 0–80 starts/s, normalized Hann windows/overlap, bounded jitter, reverse probability, transposition and stereo injection. Spawn/read/write always inside allocated capacity; exhausted pool skips new grain deterministically with diagnostic counter if appropriate. Never read data not yet written. Reverse is buffered past audio, not future prediction.
- **Time Warp:** continuous bipolar control; negative introduces bounded reverse/granular microswells; positive longer windowed delayed/stretch-like replays and slow amplitude swelling. This is local resynthesis/time smear, not global variable-rate playback. Preserve callback length and latency contract.
- **Entropy:** progressive high-frequency damping, decorrelation and blur per pass plus controlled nonlinear spectral degradation (e.g., bounded soft saturation/fold at high settings). Neutral is identity; no uncontrolled DC, gain or noise generation. No destructive quantization by default.
- **Harmonic mutation:** band-limited saturator or bounded resonator injection with tone/root-controlled partials; modes specify harmonic vs inharmonic ratios. Resonance note 24–96 MIDI scale, configurable amount and spread; poles strictly inside unit circle. Subharmonic character may use downshift; do not claim waveshaping alone generates subharmonics. Anti-alias via independently implemented or vetted primitives or measured bounded filtering. Clear effect at amount 0. MIDI CC/automation maps note/root; test pitch of measured resonant peaks.
- **Evolution/Chaos:** continuous low-frequency oscillators, deterministic smooth random interpolation (no discontinuous per-sample RNG jitter), and bounded rotation morph. Per-instance seeded RNG; explicit seed parameter is reproducible across app/host/offline resets for identical input/events. No wall clock entropy, hidden input or dependency on callback size.

### 3.3 Spectral freeze and spectral evolution
- Stereo STFT wet-only side branch; preprepared FFT plans/scratch; start with a 2048-point window / 512-sample hop overlap-add implementation, verify actual reconstruction latency/window normalization. Freeze captures completed wet analysis frames, magnitude and phase advances/instantaneous frequencies, not just a fixed complex bin array that buzzes. Continue phase advancement with selectable blur and bounded evolution; preserve meaningful pitch and stereo.
- Freeze rising edge requests next complete valid wet frame within one frame + hop at supported rates; fade from live wet to frozen layer over 50–100 ms. A press on silence captures silence. Capture once per rising edge; repeated parameter events do not retrigger. New notes can feed live tank, but must not replace frozen spectrum. Blend control permits live space plus held atmosphere. Release fades back to live tail; no recapture until next rising edge. Freeze off + reset clears all audio state; after reopening saved freeze-on settings, start empty/armed and capture next actual non-silent wet frame (until then remains silent), explicitly indicate this in UI/help.
- Frequency bands may independently attenuate/modulate/transposition via four decay bands and safe blur/shift spectral processing. No FFT in every line. Spectral branch is deliberately outside recursive loop to bound FFT cost; recursive pitch/grains/decay/entropy are inside. Frozen layer can sound indefinitely without active note or input; level stable, finite, no forced fade or hidden normalization. Silence remains silence.
- **Latency:** algorithmic dry/direct path is zero frames; all tank, predelay, grain and FFT branch timing is intentional wet reflection delay, never reported as compensation latency. Align/crossfade live vs spectral wet branch as needed using preallocated taps; do not delay dry or entire mixer path for creative predelay. If implementation introduces actual unavoidable full-path algorithmic latency, revise ADR and test fixed compensation in both format adapters. Never change reported latency with modes.

### 3.4 Gain, safety, limits
- No NaN/Inf propagation: sanitize nonfinite input and parameters before entering loops, guard recursive writes/output. Clear poisoned state via bounded reset or incremental reset, never let invalid feedback persist. Internal peak/energy monitor with fast attenuation, smooth recovery and bounded soft safety ceiling; gain-reduction meter/status via bounded RT-to-editor telemetry, no silent clipping. Keep wet channel peaks <=1.0 for finite full-scale test signals (unless explicitly documented output trim headroom); dry at mix 0 passes finite input unchanged, not secretly clipped. Host master protection remains separate; never assume it exists.
- Feedback loops: contraction in calibrated linear stationary case; for time-varying/nonlinear paths design conservative upper gain bounds, branch replacement, band attenuation and protective energy limiter (target loop RMS/peak). Demonstrate bounded behavior with adversarial parameter/input tests; do not claim a formal stability proof solely from a matrix norm.
- Freeze is the only explicitly unbounded-duration state. Keep tank dissipative during freeze; indefinite sound comes from bounded spectral resynthesis, not unlimited feedback gain. Tail::Infinite while frozen/armed or releasing according to actual state, then Tail::Frames conservative estimate or Tail::Unknown when no validated finite estimate. Map internal tail to each format’s actual tail/status contract and notify host on applicable changes. Hosts own render duration/cancellation; verify finite export in rawDAWg with explicit tail range. Plugin reset/deactivation silence all buffers including STFT and grains; merely stopping transport must not silence a held tail unless host resets the plugin.
- Supported PrepareSpec range per plugin contract (at least 44.1/48/96/192 kHz; inspect and cover other accepted rates up to 384 kHz); block 1 through negotiated max, variable blocks. Explicit failure for unsupported bus/spec, resource limits; no panic or hidden truncation. Bound memory by rate and maximum delay; aim <=64 MiB per instance at 192 kHz, <=128 MiB at 384 kHz, measure actual. Preallocate before activation. No per-instance FFT planner churn in process/reset; no heap allocation/deallocation/locks/I/O/logging/panics on RT. Fixed max grain pool, bounded transform count and work per sample/hop, no data-dependent unbounded loops. No automatic hidden quality downgrade.

## 4. Ten algorithms (stable enum values)

All modes support the common parameters. Mode selection defines the routing profile, relative tank length/coupling, injection and transform weights, not a destructive preset load. Users can override amounts. Mode defaults/factory presets apply explicitly. At amounts=0 special stages are inactive unless a documented mode baseline is necessary; define actual profile constants and signal-level tests in implementation. Default Nebula, gentle/clear at low mix.

| ID | Mode | DSP profile / audible identity |
|---:|---|---|
| 0 | Nebula | Dense two-tank diffusion, slow orthogonal mixing, minimal pitch change; smooth broad pad. |
| 1 | Event Horizon | Stronger recursive downshift, darker band decay and inward stereo motion; sinking cascades (preset interval negative). |
| 2 | Ascension | Recursive upshift, bright yet controlled high band, wide stereo, octave/fifth cascades. |
| 3 | Quantum Foam | Short scattered granular reinjection, high probabilistic direction/jitter; particulate clouds. |
| 4 | Dark Matter | Long, band-limited tank, low resonant partials, restrained high frequencies; ominous low space. |
| 5 | Wormhole | Buffered reverse grains, asymmetric delayed windows and opposing stereo reinjection; swells before receding. |
| 6 | Hyperspace | Fast evolving rotations, asymmetric delay modulation and time warp; moving/warped reflections. |
| 7 | Parallel Universe | Unequal tank scales, separately evolving projections and adjustable cross-coupling; two distinct interacting depths. |
| 8 | Singularity | Spectral layer emphasized, extremely long smooth tail; preset Freeze available, not automatically latched by mode change. |
| 9 | Alien Cathedral | Inharmonic resonator ratios (e.g. 1, 1.414, 2.17, 3.31), dispersive diffusion, long decay; impossible architecture. |

Use smooth transitions, including during active freeze; do not allocate 10 tanks or clear the old tail. For extreme delay length jumps use two preallocated read taps per line and bounded crossfade; re-target rapid edits from current effective state (no transition queue growth). Mode profile transition must remain continuous and valid even under repeated mode automation.

## 5. Parameter schema (stable IDs and keys)

All continuous values expose normalized [0,1] via the plugin core’s static parameter descriptors; units/ranges below are physical. Log scaling for decay/rate/frequencies where appropriate; NaN ignored, finite out-of-range clamped, enums rounded consistently; smoothing 20–50ms unless specified. Stable keys/id append-only. Define one canonical descriptor schema (key, id, range, default, flags, units and smoothing) in the independent core; both adapters and editor translate from it. Use native CLAP plain values and VST3 normalized values at the ABI boundaries, with tested conversion.

| ID | Key / label | Physical domain | Default |
|---:|---|---|---|
| 1 | mode / Space | enum 0–9 | Nebula |
| 2 | size / Size | 0.5–4 multiplier | 1.6 |
| 3 | decay / Decay | 0.3–120 s nominal RT60, log | 12 s |
| 4 | predelay / Pre-delay | 0–250 ms | 20 ms |
| 5 | diffusion / Diffusion | 0–100% | 85 |
| 6 | mix / Mix | 0–100% | 35 |
| 7 | width / Width | 0–150% | 100 |
| 8 | gravity / Gravity | -100..100% | 0 |
| 9 | shimmer / Shimmer | 0–100% | 15 |
| 10 | interval / Pitch interval | -24..24 st, continuous cents | +12 |
| 11 | chaos / Chaos | 0–100% | 15 |
| 12 | entropy / Entropy | 0–100% | 10 |
| 13 | time_warp / Time Warp | -100..100% | 0 |
| 14 | evolution / Evolution | 0–100% | 25 |
| 15 | density / Density | 0–100% (reflection/grain density) | 65 |
| 16 | coupling / Coupling | 0–100% (tank rotation depth) | 45 |
| 17 | mod_rate / Motion rate | 0.01–5 Hz log | 0.15 |
| 18 | grain_amount / Granular | 0–100% | 0 |
| 19 | grain_size / Grain size | 10–250 ms log | 80 |
| 20 | reverse / Reverse | 0–100% probability | 0 |
| 21 | resonance / Resonance | 0–100% | 0 |
| 22 | root / Resonance note | MIDI note 24–96 stepped | 48 |
| 23 | inharmonicity / Inharmonicity | 0–100% | 0 |
| 24 | freeze / Freeze | bool | off |
| 25 | spectral / Spectral blend | 0–100% | 15 |
| 26 | blur / Spectral blur | 0–100% | 10 |
| 27 | low_cut / Low cut | 20–1000 Hz log | 60 |
| 28 | high_cut / High cut | 500–20000 Hz log, Nyquist-safe | 10000 |
| 29 | output / Wet trim | -24..0 dB | -6 |
| 30–33 | band_low, band_low_mid, band_high_mid, band_high | 0–100% relative band decay | 75,100,85,55 |
| 34 | seed / Seed | exact integer 0–65535 | 1337 |
| 35 | bypass / Bypass | bool (standard host bypass flag) | off |

Set each timed parameter at its actual event frame (not apply all events at block start as some legacy processors do). Process sample slices at event boundaries or sample cursor; preserve equal-frame event ordering. Coefficient calculation cadence based on absolute internal sample counter not callback position. Smooth physical discontinuities (pitch heads, filters, modes, freeze, gain); choose and document step/linear mapping. UI, automation, host and internal modulators: base value/automation first, signed normalized modulation second, clamp then smooth. Internal modulation routes are fixed meaningful mappings in v1 (Gravity→delay motion, Chaos→pitch/grain/rotation random excursions, Evolution→rotation/phase rate and motion); no fake editable modulation matrix. Seed changes reseed future modulation/grains at event frame without clearing audible state.

Mix is the plugin’s only internal wet/dry blend: 0 dry, 100 wet. Hosts may independently provide insert wet/bypass. Use 100% plugin wet on sends. ID 35 is advertised with the appropriate standard bypass flag; smoothly crossfade to exact dry while continuing DSP/tail processing when the host still calls process. Host-level hard bypass may suspend processing and is outside plugin control. Mix=0 at settled values must null dry, with tail continuing internally. Report tail consistently with bypass/host lifecycle. No per-instance UI-only audio knobs.

## 6. Factory preset targets

Initial concrete values below use physical units; unspecified fields use descriptor defaults. Sound-design and trim by listening/measurement, document final values and tests. Presets all unique and useful, all finite on silence except explicit entered freeze. Preset selection is one plugin-local undoable operation and reports all changed parameters to the host. Freeze presets start off so users choose capture intentionally.

| Preset | Mode | Key overrides |
|---|---|---|
| Interstellar Void | Nebula | decay 45, size 3.3, diffusion 98, chaos 10, mix 55, shimmer 8 |
| Before Creation | Dark Matter | decay 35, high_cut 2200, interval -12, shimmer 30, entropy 45, mix 55 |
| The Ninth Heaven | Ascension | decay 30, interval +12, shimmer 55, spectral 20, width 125, mix 50 |
| Dying Star | Event Horizon | decay 26, interval -12, shimmer 60, gravity -65, high_cut 4500, mix 55 |
| Extraterrestrial Ocean | Hyperspace | evolution 60, mod_rate .22, gravity 40, time_warp 35, decay 18 |
| Beyond the Veil | Wormhole | reverse 85, grain_amount 55, grain_size 180, time_warp -70, mix 55 |
| Cosmic Microwave Background | Quantum Foam | grain_amount 80, density 90, grain_size 22, chaos 80, entropy 55 |
| Non-Euclidean Temple | Alien Cathedral | resonance 55, inharmonicity 85, root 45, decay 33, size 2.8 |
| Heat Death | Dark Matter | decay 100, entropy 65, high_cut 1600, band_high 12, mix 60 |
| Eternal Dawn | Ascension | interval +7, shimmer 30, decay 25, width 110, mix 42 |
| Time Dilation | Parallel Universe | size 3, coupling 24, time_warp 70, evolution 55, decay 38 |
| The Universe Dreaming | Singularity | spectral 75, blur 30, decay 65, evolution 35, mix 60; prompt to press Freeze |
| Init / Safe Space | Nebula | decay 6, mix 25, shimmer 0, entropy 0, spectral 0, chaos 0 |

## 7. Plugin-owned UX, experimentation and state

**Simple view:** preset chooser with descriptions, Space selector, Size/Decay/Mix/Width + Gravity/Shimmer/Chaos/Entropy/Time Warp/Evolution macros, prominent Freeze and Mutate, four-corner XY pad. Group advanced controls behind disclosure: diffusion, coupling, pitch, density, grain, resonance/root, filters, four decay bands, spectral, seed and trim. Show physical units and concise tooltips. Freeze active/armed/live status, real output peak and protection gain-reduction telemetry via bounded snapshot. Dark original theme, readable and resizable at e.g. 640×480 initial, 420×320 minimum subject to layout validation; test DPI scaling and host resizing. A schematic orbital visualization may respond to parameter values, explicitly labeled schematic; no fake meters. No compulsory setup or login.

**Mutate/locks:** implement deterministic plugin-local mutation of canonical descriptors, independent mutation seed/counter serialized with state; intensity 0–100%, zero no-op, low intensity nudges, high explores broader ranges/discrete mode. Protect Freeze, bypass, mix, output trim, seed and root/pitch by default; explicit unlock; per-control locks accessible. Lock/seed state is per-instance. No hidden feedback gain, no destructive reset of tail. One plugin-local undo entry per semantic action. Host receives begin/edit/end for affected parameters, with host-dependent undo grouping documented. Provide local Undo/Redo for plugin editor gestures/preset/mutation/morph; bounded history (e.g. 64 entries) excludes incoming host automation to avoid fighting the host; on external automation/state restore invalidate stale affected history/baseline, define conflict policy and test. Never write old state over newer host automation silently.

**Morph:** four snapshot slots A–D stored in plugin state, user captures current sound into each, then drags XY. Bilinear weights ((1-x)(1-y), x(1-y), (1-x)y, xy); continuous normalized values interpolate, stepped values take highest weighted corner (ties fixed A,B,C,D). Freeze and bypass excluded by default (explicit locks); other locks also honored. Empty corner cannot be silently replaced: initialize all four to current state or visibly disable until assigned. Corners reproduce exact unlocked parameters and, after reset with identical input, equivalent output. Live state not expected to match historical tail. No four simultaneous engines. Smooth mode transitions inside core. Drag emits affected constituent parameter gestures through host standard automation; release one plugin-local undo entry. Store corner snapshots/XY coordinates and lock state; host session/preset restores them. Direct XY automation as two dedicated parameters is out of scope; host records constituent parameter edits where supported. External automation must update readouts without recursively emitting feedback gestures. Every control functions regardless of host rack features.

**State:** independent versioned JSON canonical payload, normalized values keyed by stable keys, identity, mutation seed/counter, parameter locks, four corner snapshots/position. Bound state and preset file input (e.g. <=256 KiB); reject malformed known types, nonfinite, duplicate ambiguous keys, wrong identity, unsupported versions transactionally; tolerate unknown keys, default missing known fields. Validate all fields and commit on appropriate thread/boundary. Never serialize active delay/FFT/grain memories or frozen audio. Freeze-on saved session reopens empty/armed, waits for real wet input; explain in UI. Use same canonical bytes for CLAP state and VST3 component/controller synchronization, independent preset exchange. Save/load preset dialogs run non-RT; import wrong type leaves current patch unchanged; atomic temp-write/rename via OS-appropriate semantics, no unauthorized overwrites. No rawDAWg project schema or preset extension dependency. Host stores opaque state. Seed + initialized state + exact events/input deterministic in same build; cross-OS floating tolerance, not bit-exact. Compatible live parameter edits preserve audio state; reprepare/new instance resets it. Test instance isolation, close/reopen editor without resetting audio, host deactivate/reactivate semantics and concurrent host edits.

## 8. Implementation order: complete vertical slices

1. **Independent foundation:** create/initialize target repository only with owner authorization; if already checked out use existing branch, do not touch rawDAWg. Read local instructions. Record core/ABI/editor boundaries, IDs, dependency audit, license decision/blocker, test plan and ADR. Pin toolchain/lockfile. Small repo CI on Windows and Ubuntu. Baseline headless test renderer.
2. **Core and first real plugin:** 16-line FDN/diffusion, stable base parameters, Nebula and Init/Safe Space, dry/wet/bypass, tail and safety; implement both CLAP/VST3 factories and real lifecycle/audio/host generic controls; render test fixtures, verify rawDAWg scanning and actual synth input where possible.
3. **Recursive processing:** +/- fractional pitch, gravity, band damping/entropy, orthogonal coupling and inharmonic resonators; six additional modes; measure recursive effects, portably.
4. **Granular/time:** Quantum Foam/Wormhole, causal reverse and time warp, bounded pool, rapid automation; test deterministic partition invariance.
5. **Spectral:** Singularity, STFT phase freeze and release/armed state, tail reporting and finite host export. Complete all 10 modes and 13 factory presets.
6. **Plugin editor and experimentation:** shared editor embedded in both formats, advanced controls, preset import/export, local undo, mutation/locks and four-corner morph; host gestures/state/automation, telemetry, resize/DPI, real UI tests.
7. **Release-quality verification:** tests, benchmarks and soak, listening renders, Linux/Windows packaging, validator/independent host + rawDAWg workflow checks, user guide and evidence. No publishing or pushing main without explicit approval. Continue nonblocked work when a manual gate cannot run.

At each slice deliver real working audio, tests and applicable host/editor flow. Keep PROGRESS.md and docs/verification current in Event Horizon repo. Never scaffold empty crates/features as if complete.

## 9. Acceptance matrix (test-first, measurable)

Use actual audio renders from production DSP, not fake buffers. Deterministic fixtures; record measurements/threshold rationale. Mutation-check major behaviors: break feedback, omit pitch shift/gain budget, move event offsets, bypass state validation, omit factory/port/tail/gesture, ignore freeze/locks/morph, demonstrate failures, restore.

| ID | Acceptance / evidence |
|---|---|
| EH-01 | Both plugins enumerate stable unique identities and stereo effect classification; all 10 modes/13 presets render finite nonzero wet from impulse/chord, exact dry Mix=0 after settling; clean silence remains silent; width=0 wet L=R. |
| EH-02 | L-only/R-only/antiphase stereo impulse yields both wet sides/no total antiphase cancellation; fixed predelay onset moves by request within one sample; calibrated stationary linear RT60 ±20% within useful range; density/energy metrics. |
| EH-03 | Wet sine/short pitched input at 48k: +12 creates 2f then 4f on later traversal, -12 creates f/2 then f/4; fractional isolated component within 30 cents (analysis resolution considered). Shimmer off removes cascade. Prove recirculation not one post-shift. |
| EH-04 | Reverse identifiable asymmetric waveform; causal grain reads, pool <=32 under max; time warp changes envelope; same seed/state/events deterministic; different seed changes stochastic active paths only. |
| EH-05 | Mode-specific differences measured beyond overall gain: impulse/envelope/spectral features, pitch direction, grain/reverse, topology/coupling, resonance ratios/root. |
| EH-06 | Freeze captures wet chord within frame/hop bound and sustains (30s settled RMS within ±3 dB, >=60s long test), pitch stable, no runaway, unrelated input doesn't replace held spectrum, release eventually silent; edge does not retrigger; silence capture silent vs saved-on reopen armed; reset clears. Tail notifications/status and explicitly bounded host export. |
| EH-07 | Maximal feedback/size/decay/all transforms, randomized automation, full-scale DC/impulse/sine/noise, nonfinite input and long silence. No NaN/Inf/panic/OOB/unbounded growth or unintended self-sustain; wet bound and recovery. Representative finite-decay fixture falls below -80 dB eventually. |
| EH-08 | Same absolute event stream and input across parts 1/17/64/128/256/1024/irregular including event edges; same-build max abs difference target 1e-5; include Freeze/mode/seed; no early param changes. Rapid switches do not create excessive transient spikes versus calibrated reference. |
| EH-09 | Allocation/deallocation guard over process/reset/event/tail at max modes including FFT/grain spawn/transition; no locks, panic; invalid spec/layout rejected; memory measured at all rates, multiinstance independent and reprepare/deactivate safe. |
| EH-10 | Host CLAP/VST3 state + independent preset roundtrip all controls, corners, locks, seed, identity/version; deterministic post-reset render; malformed/wrong version/type rejected atomically; missing defaults; editor close/reopen preserves sound. Stable ABI/parameter IDs snapshot. |
| EH-11 | Actual shared editor tests via real widget input and test port; simple/advanced, preset, Freeze, Mutate/locks/zero, XY corners/midpoint, local undo/redo, resize, telemetry, generic control sync. Host gesture sequences and incoming automation conflicts verified; no wrong-instance edits. No simulated data presented as audio. |
| EH-12 | Unmodified rawDAWg: independently install each format; scan, add to synth insert and send bus, editor, controls, automation where host supports, bypass/mix, save/close/reopen session, audible tail after notes off, finite offline export and compare with deterministic reference within agreed tolerance. Remove plugin → host missing-plugin behavior where applicable → reinstall/reopen. No rawDAWg source changes. |
| EH-13 | Both ABI factories actual lifecycle, port negotiation, variable blocks, offsets, latency/tail/status, state and GUI open/close/resize/destroy; validator results, external independent host per format/OS plus rawDAWg. Generic controls still work without custom editor. |
| EH-14 | Release benchmark one instance 48k/256: p99 default <=0.4 ms, max transforms p99 <=1 ms (unmeasured targets); max <5.33ms callback deadline. Measure p50/p95/p99/max, memory, multiinstance, 96/192k and smaller buffers, real-device xruns where available. Optimize or obtain owner ADR for changed targets, no hidden downgrade. |
| EH-15 | Listening renders dry and wet synth chord, pluck, saw pad and transient; 10 modes and all distinct presets, freeze sweep, mutation/morph. Retain raw WAVs and label optional normalized comparisons. Manual safe-level listening Windows/Ubuntu, tail smoothness, pitch, mono, no clicks/runaway; document actual outcomes. |

Test targets are proposed rather than measured. Measure actual DSP and end-to-end host behavior; do not loosen thresholds to conceal failures. Report unsupported rawDAWg features separately from plugin defects, and unresolved host tests as BLOCKED/NOT RUN.

### Commands and evidence

Define equivalent reproducible commands in independent repo (do not assume rawDAWg xtask exists):
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `cargo build --workspace --release --locked` on native Linux and Windows CI.
- Implement documented headless render/bench/soak/package/test-ABI commands; include fixture generation and 30-minute stress on representative workloads, measure RSS after warmup and no unbounded growth.
- Run compatible CLAP validator and VST3 validator on actual package artifacts, checking versions/official docs, then independent real hosts and rawDAWg on both platforms. Use display/Xvfb where valid for Linux UI tests; real native GUI/manual gates separate.
- Record exact commands, exit statuses, OS/CPU/rate/block/host/version/driver, output artifacts, failures and mutation results in PROGRESS.md and docs/verification. No fake PASS for unavailable device/display/validators or platform. Update README and user guide (install, scan, editor, presets, freeze persistence, bypass/mix, automation, morph, sends, tail/render, limits). No dependencies or commits in rawDAWg. No release/push to main without owner approval.

## 10. Review invariants / failure model

| Invariant | Failure handled |
|---|---|
| Standalone plugin, host-agnostic | RawDAWg unchanged; standard formats only; independent releases, other hosts supported |
| Bounded RT resources and finite energy | max transforms, hostile automation, malformed input, pool exhaustion, denormals/device change |
| Zero dry-path latency, truthful wet/tail | bypass/mix, variable blocks, intentional delay, host render bounds |
| Canonical versioned state, stable identities | malformed/wrong/old state, independent instances, host re-open, preset exchange; IDs never reused |
| Safe experimentation and host sync | no accidental mutation of locks, stale undo, feedback gestures, destructive preset load or incorrect instance |
| Freeze is explicit finite-energy indefinite sound | silence, repeated edges, reset/reopen, tail notification, no runaway |
| Honest evidence | unsupported OS/device/host/display gates visibly blocked or not run; no fake results |

## 11. Definition of done

Independent CLAP and VST3 packages for Windows/Ubuntu, real shared editor, all algorithms and presets audible in normal hosts including unmodified rawDAWg, all parameters/morph/mutation/persistence/automation behaviors tested, stable bounded DSP, reproducible tests and performance evidence, install and user documentation. Manual gates close only after real verification; unknowns remain visible. Nothing in rawDAWg itself changes or ships as a dependency of Event Horizon. No placeholder controls, stubs, fake audio, or claims of release readiness without evidence. 
