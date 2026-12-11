# Event Horizon — user guide

## Quick start

1. Install the plugin (see `INSTALL.txt` in the package) and rescan plugins in your host.
2. Put Event Horizon on a synth track as an insert, or on a bus that the synth sends to.
3. Open the editor, choose a preset (start with **Interstellar Void** or **The Ninth Heaven**), play a chord, let go, and
   listen to the tail.
4. Move **Gravity** and **Chaos**. Press **Freeze** to hold what you hear. Press **Mutate** to explore.

### Insert or send?

* **Insert:** use **Mix** to balance dry and wet. 0 % is the exact dry signal, 100 % is wet only.
* **Send bus:** set **Mix to 100 %** and control the amount with the send level.

The dry signal is never delayed. Pre-delay, the tanks, grains and the spectral layer are all part of the wet sound.

## The simple view

| Control | What it does |
|---|---|
| **Preset** | 13 factory sounds. Choosing one is a single Undo step. |
| **Space** | The algorithm (below). Changing it morphs the tail; it does not reset your other settings. |
| **Size** | Scales the space (0.5–4×). Small moves glide in pitch like a tape; big jumps crossfade. |
| **Decay** | Nominal reverb time, 0.3–120 s. Pitch, grains, entropy and resonance all move or absorb energy, so busy patches decay faster than the number says. |
| **Mix** | Dry/wet. Locked against Mutate and Morph unless you unlock it. |
| **Width** | Stereo width of the wet signal. 0 % is mono. |
| **Gravity** | A slow pitch drift of the whole tail. Negative sinks, positive rises; every trip round the tank drifts a little more. |
| **Shimmer** | How much of the tail is pitch-shifted by **Pitch interval** on every pass. Shifts stack: +12 gives octaves on octaves. |
| **Chaos** | Seeded random movement of pitch, grains and tank rotation. Same **Seed**, same result. |
| **Entropy** | Loss per pass: darker, blurrier, slightly folded. 0 % is completely clean. |
| **Time Warp** | Left of centre: short reverse swells. Right of centre: stretched replays and slow swelling. |
| **Evolution** | Depth and speed of slow movement in the space and the stereo image. |
| **Freeze** | Captures the wet spectrum and holds it. See below. |
| **Mutate** | Nudges every unlocked control. **amount** sets how far; 0 % does nothing. |
| **Morph pad** | Blends four stored sounds. See below. |

The small checkbox in front of each control is its **lock**: locked controls are left alone by Mutate and Morph.
Double-click a slider to reset it. Hover for a tooltip.

## The ten spaces

| Space | Character |
|---|---|
| Nebula | Dense, smooth, neutral. The default. |
| Event Horizon | Dark, sinking, narrowing inward. Try a negative Pitch interval. |
| Ascension | Bright, wide, rising. |
| Quantum Foam | A small space; grains are short, scattered and often reversed. |
| Dark Matter | Large and low; highs die quickly; resonators sit an octave down. |
| Wormhole | Reverse grains with slow attacks that cross between the two tanks. |
| Hyperspace | Fast rotation and wobbling, warped reflections. |
| Parallel Universe | A near space and a far space, heard on opposite sides, loosely coupled. |
| Singularity | Spectral haze on top of a very long tail. |
| Alien Cathedral | Dispersive and long; resonators use an inharmonic series. |

## Advanced controls

Open **Advanced** for pre-delay, diffusion, density, coupling, pitch interval, motion rate, the grain controls
(Granular, Grain size, Reverse), resonance (Resonance, Resonance note, Inharmonicity), the spectral layer (Spectral
blend, Spectral blur), filters, the four band decays, Wet trim and Seed.

* **Resonance note** is a normal automatable parameter (MIDI note number, C1–C7). Automate it, or map a MIDI controller
  to it in hosts that support parameter mapping, to retune the resonators. The plugin does not read MIDI notes itself.
* **Band decays** set how long each band rings relative to Decay (below 250 Hz, 250 Hz–1 kHz, 1–4 kHz, above 4 kHz).

## Freeze

Press **Freeze** to capture what the reverb is producing right now. The held sound continues indefinitely at a stable
level, without feeding back, and new notes still excite the live reverb underneath. **Spectral blend** sets the balance
between the held layer and the live space; **Spectral blur** adds slow movement. Press Freeze again to release: the held
layer fades back into the live tail.

The status next to the button is the engine's real state: *Live*, *Capturing*, *Holding*, *Releasing*, or
**Armed: waiting for sound**.

**Armed** is what you get when a session that was saved with Freeze on is reopened (or the host resets the plugin).
Frozen audio is never stored in sessions or presets, so there is nothing to hold yet: the plugin stays silent until it
hears real wet signal, then captures and holds that. Pressing Freeze while there is silence captures silence.

Factory presets never switch Freeze on.

## Mutate and locks

Mutate changes every unlocked control by a random amount set by **amount**: low values nudge, high values explore and
may change the Space. The sequence is fixed by **mutation seed**: the same seed and starting sound always give the same
series. Mix, Wet trim, Seed, Resonance note, Pitch interval, Freeze and Bypass start locked. Each Mutate is one Undo step.

## Morph

Store four sounds with the corner buttons **A B C D** (or **All** for the current sound in every corner). The pad stays
disabled until all four exist. Drag the dot: continuous controls blend between the corners, switches such as Space take
the value of the nearest corner, and locked controls stay put. A drag is one Undo step. Corners are saved with the
session.

The pad itself is not an automation parameter. While you drag, the plugin sends ordinary parameter changes for the
controls it moves, which hosts can record like any other edit.

## Undo and automation

**Undo/Redo** in the editor cover what you do in the editor: slider moves, presets, Mutate, Morph. They do not record
host automation. When the host changes a parameter (automation, its own controls, loading a session), the read-out
follows and that parameter is removed from the editor's undo history, so Undo can never put an old value on top of what
the host just set. Your host's own undo is separate; how it groups the plugin's edits is up to the host.

## Preset files

**Preset files** opens a small panel: type a name and **Save** to write a `.eventhorizonpreset` file to your preset
folder (`~/.local/share/event-horizon/presets` on Linux, `%APPDATA%\Event Horizon\Presets` on Windows); saved presets
are listed with a **Load** button; **Import file** loads a preset from any path. An existing file is only replaced after
a second click on **Overwrite**. A file that is damaged, too large or not an Event Horizon preset is refused and your
current sound stays as it was.

## Bypass, tails and rendering

* **Bypass** (the host's standard bypass parameter) crossfades to the exact dry signal in 20 ms while the reverb keeps
  running inside, so switching it back in does not click. Some hosts instead stop calling the plugin when bypassed
  (rawDAWg does); then the tail simply stops until processing resumes.
* The plugin reports a finite tail estimate, or an infinite tail while Freeze is on. With Freeze on a render never ends
  by itself: **your host decides how long to render**. Set an explicit tail length or end marker.
* Stopping the transport does not silence the tail. A host reset or deactivation does.

## Meters

The **L/R** bars and **Protection** read-out are real measurements from the audio engine. Protection shows gain
reduction by the safety limiters: 0.0 dB means they are idle. If the audio engine is not running, the editor says so
instead of showing old values.

## Limits

* Stereo in, stereo out, 32-bit float; sample rates 22.05–384 kHz.
* Embedded editor on Windows and on X11 (including XWayland). In a host that cannot embed it, use the host's generic
  parameter controls: every control is a normal parameter.
* The editor needs a working OpenGL driver. Where there is none (some virtual machines and remote sessions) it does
  not open; the effect itself keeps working and can be driven from the host's generic controls.
* At 192 kHz use buffers of 128 frames or more (see `docs/verification/bench.md`).
