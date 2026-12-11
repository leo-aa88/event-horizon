# Event Horizon benchmark (EH-14)

Machine: 12th Gen Intel(R) Core(TM) i7-12650H; linux x86_64; 16 logical CPUs
Build: release (`cargo xtask bench`), 20 s measured per row after 2 s warm-up, input: continuous stereo noise at -12 dBFS.
Times are microseconds per `process` call of one block; deadline = block length in real time.

## Worst-mode search (48 kHz, 256 frames, every control at maximum, Freeze on)

| Mode | p50 | p95 | p99 | max |
|---|---:|---:|---:|---:|
| Nebula | 216 | 253 | 321 | 864 |
| Event Horizon | 209 | 240 | 338 | 572 |
| Ascension | 211 | 230 | 306 | 436 |
| Quantum Foam | 200 | 243 | 310 | 484 |
| Dark Matter | 205 | 259 | 371 | 479 |
| Wormhole | 214 | 299 | 387 | 682 |
| Hyperspace | 209 | 237 | 295 | 555 |
| Parallel Universe | 210 | 233 | 313 | 479 |
| Singularity | 209 | 247 | 374 | 566 |
| Alien Cathedral | 207 | 238 | 326 | 454 |

Worst mode: **Wormhole**.

## One instance

| Rate | Block | Workload | p50 | p95 | p99 | max | Deadline | p99 / deadline | Engine memory |
|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 48000 | 256 | default patch | 144 | 166 | 238 | 1361 | 5333 | 4.5 % | 5.4 MiB |
| 48000 | 256 | all transforms max, worst mode | 212 | 254 | 353 | 661 | 5333 | 6.6 % | 5.4 MiB |
| 48000 | 64 | default patch | 32 | 56 | 63 | 336 | 1333 | 4.7 % | 5.4 MiB |
| 48000 | 64 | all transforms max, worst mode | 52 | 66 | 100 | 434 | 1333 | 7.5 % | 5.4 MiB |
| 48000 | 32 | default patch | 16 | 39 | 44 | 285 | 667 | 6.5 % | 5.4 MiB |
| 48000 | 32 | all transforms max, worst mode | 25 | 35 | 43 | 334 | 667 | 6.4 % | 5.4 MiB |
| 48000 | 1024 | default patch | 567 | 701 | 913 | 1334 | 21333 | 4.3 % | 5.4 MiB |
| 48000 | 1024 | all transforms max, worst mode | 821 | 963 | 1117 | 1455 | 21333 | 5.2 % | 5.4 MiB |
| 44100 | 256 | default patch | 153 | 174 | 259 | 1105 | 5805 | 4.5 % | 5.4 MiB |
| 44100 | 256 | all transforms max, worst mode | 213 | 252 | 367 | 596 | 5805 | 6.3 % | 5.4 MiB |
| 96000 | 256 | default patch | 155 | 179 | 255 | 1004 | 2667 | 9.6 % | 10.8 MiB |
| 96000 | 256 | all transforms max, worst mode | 210 | 244 | 343 | 690 | 2667 | 12.9 % | 10.8 MiB |
| 192000 | 256 | default patch | 122 | 226 | 279 | 493 | 1333 | 20.9 % | 21.7 MiB |
| 192000 | 256 | all transforms max, worst mode | 201 | 275 | 383 | 2949 | 1333 | 28.8 % | 21.7 MiB |
| 192000 | 64 | default patch | 29 | 117 | 130 | 477 | 333 | 38.9 % | 21.7 MiB |
| 192000 | 64 | all transforms max, worst mode | 49 | 104 | 120 | 1322 | 333 | 36.1 % | 21.7 MiB |

## Targets at 48 kHz / 256 frames

| Target | Measured | Result |
|---|---:|---|
| default p99 <= 400 us | 238 us | PASS |
| default patch: max < 5333 us (callback deadline) | 1361 us | PASS |
| max transforms p99 <= 1000 us | 353 us | PASS |
| all transforms max, worst mode: max < 5333 us (callback deadline) | 661 us | PASS |

## Several instances in one callback (48 kHz, 256 frames, default patch)

| Instances | p50 | p99 | max | p99 / deadline |
|---:|---:|---:|---:|---:|
| 1 | 148 | 270 | 490 | 5.1 % |
| 4 | 605 | 896 | 1236 | 16.8 % |
| 8 | 1157 | 1614 | 2861 | 30.3 % |
| 16 | 2461 | 4331 | 5639 | 81.2 % |
| 32 | 4999 | 7204 | 9278 | 135.1 % |

Process RSS at the end of the run: 178.6 MiB.

Not covered here: real audio device xruns (no audio device in this environment).
