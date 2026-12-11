# Event Horizon benchmark (EH-14)

Machine: 12th Gen Intel(R) Core(TM) i7-12650H; linux x86_64; 16 logical CPUs
Build: release (`cargo xtask bench`), 20 s measured per row after 2 s warm-up, input: continuous stereo noise at -12 dBFS.
Times are microseconds per `process` call of one block; deadline = block length in real time.

## Worst-mode search (48 kHz, 256 frames, every control at maximum, Freeze on)

| Mode | p50 | p95 | p99 | max |
|---|---:|---:|---:|---:|
| Nebula | 217 | 247 | 297 | 526 |
| Event Horizon | 217 | 272 | 383 | 1138 |
| Ascension | 214 | 246 | 357 | 1864 |
| Quantum Foam | 209 | 241 | 364 | 595 |
| Dark Matter | 211 | 247 | 332 | 529 |
| Wormhole | 209 | 238 | 303 | 595 |
| Hyperspace | 213 | 258 | 400 | 728 |
| Parallel Universe | 213 | 252 | 364 | 516 |
| Singularity | 213 | 262 | 359 | 688 |
| Alien Cathedral | 215 | 238 | 295 | 450 |

Worst mode: **Hyperspace**.

## One instance

| Rate | Block | Workload | p50 | p95 | p99 | max | Deadline | p99 / deadline | Engine memory |
|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 48000 | 256 | default patch | 159 | 184 | 311 | 554 | 5333 | 5.8 % | 5.4 MiB |
| 48000 | 256 | all transforms max, worst mode | 217 | 265 | 424 | 648 | 5333 | 8.0 % | 5.4 MiB |
| 48000 | 64 | default patch | 32 | 78 | 88 | 385 | 1333 | 6.6 % | 5.4 MiB |
| 48000 | 64 | all transforms max, worst mode | 52 | 74 | 105 | 489 | 1333 | 7.9 % | 5.4 MiB |
| 48000 | 32 | default patch | 15 | 58 | 65 | 351 | 667 | 9.8 % | 5.4 MiB |
| 48000 | 32 | all transforms max, worst mode | 25 | 45 | 60 | 271 | 667 | 9.0 % | 5.4 MiB |
| 48000 | 1024 | default patch | 574 | 668 | 849 | 1027 | 21333 | 4.0 % | 5.4 MiB |
| 48000 | 1024 | all transforms max, worst mode | 879 | 1043 | 1310 | 1867 | 21333 | 6.1 % | 5.4 MiB |
| 44100 | 256 | default patch | 162 | 203 | 302 | 527 | 5805 | 5.2 % | 5.4 MiB |
| 44100 | 256 | all transforms max, worst mode | 215 | 262 | 396 | 702 | 5805 | 6.8 % | 5.4 MiB |
| 96000 | 256 | default patch | 124 | 225 | 298 | 655 | 2667 | 11.2 % | 10.8 MiB |
| 96000 | 256 | all transforms max, worst mode | 205 | 267 | 376 | 1879 | 2667 | 14.1 % | 10.8 MiB |
| 192000 | 256 | default patch | 121 | 314 | 375 | 815 | 1333 | 28.1 % | 21.7 MiB |
| 192000 | 256 | all transforms max, worst mode | 204 | 330 | 391 | 841 | 1333 | 29.3 % | 21.7 MiB |
| 192000 | 64 | default patch | 30 | 42 | 225 | 998 | 333 | 67.4 % | 21.7 MiB |
| 192000 | 64 | all transforms max, worst mode | 50 | 69 | 177 | 530 | 333 | 53.2 % | 21.7 MiB |

## Targets at 48 kHz / 256 frames

| Target | Measured | Result |
|---|---:|---|
| default p99 <= 400 us | 311 us | PASS |
| default patch: max < 5333 us (callback deadline) | 554 us | PASS |
| max transforms p99 <= 1000 us | 424 us | PASS |
| all transforms max, worst mode: max < 5333 us (callback deadline) | 648 us | PASS |

## Several instances in one callback (48 kHz, 256 frames, default patch)

| Instances | p50 | p99 | max | p99 / deadline |
|---:|---:|---:|---:|---:|
| 1 | 159 | 267 | 464 | 5.0 % |
| 4 | 655 | 982 | 1224 | 18.4 % |
| 8 | 1331 | 1918 | 2568 | 36.0 % |
| 16 | 2686 | 3362 | 4357 | 63.0 % |
| 32 | 5565 | 7533 | 11757 | 141.2 % |

Process RSS at the end of the run: 178.5 MiB.

Not covered here: real audio device xruns (no audio device in this environment).
