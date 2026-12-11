# Mutation checks

Produced by `python3 scripts/mutation_check.py --out docs/verification/mutation.md`.
Each row breaks one line of production code, runs the guarding test with `cargo test --locked <args>`,
and restores the file. KILLED means the test failed, as it must.

| Mutation | Behaviour removed | Test (`cargo test --locked ...`) | Result |
|---|---|---|---|
| `feedback-decay` | tank loop gain ignores the Decay control (EH-02) | `-p event-horizon-core --test eh02_stereo_space rt60_matches` | KILLED (test failed as required) |
| `pitch-shift` | in-loop pitch shifter output is not used (EH-03) | `-p event-horizon-core --test eh03_pitch octave_up` | KILLED (test failed as required) |
| `wet-ceiling` | wet ceiling limiter disabled (EH-07) | `-p event-horizon-core --test eh07_safety protection_is_reported` | KILLED (test failed as required) |
| `input-sanitize` | non-finite input is not sanitized (EH-07) | `-p event-horizon-core --test eh07_safety nonfinite_input` | KILLED (test failed as required) |
| `exact-dry` | Mix 0 leaves a trace of wet signal (EH-01) | `-p event-horizon-core --test eh01_modes_presets mix_zero_is_the_exact` | KILLED (test failed as required) |
| `width-zero` | Width 0 keeps a little side signal (EH-01) | `-p event-horizon-core --test eh01_modes_presets width_zero` | KILLED (test failed as required) |
| `antiphase` | right injection vector equals the left one (EH-02) | `-p event-horizon-core --lib injection_and_tap_vectors` | KILLED (test failed as required) |
| `reverse-grains` | grains never play backwards (EH-04) | `-p event-horizon-core --test eh04_grains reverse_grains` | KILLED (test failed as required) |
| `mode-profiles` | every mode uses the Nebula profile (EH-05) | `-p event-horizon-core --test eh05_modes modes_have_distinct` | KILLED (test failed as required) |
| `freeze-capture` | Freeze rising edge does not capture (EH-06) | `-p event-horizon-core --test eh06_freeze frozen_chord_sustains` | KILLED (test failed as required) |
| `block-cadence` | control cadence follows the host block instead of the sample counter (EH-08) | `-p event-horizon-core --test eh08_partition output_is_identical` | KILLED (test failed as required) |
| `rt-allocation` | an allocation on the audio path (EH-09) | `-p event-horizon-core --test eh09_realtime audio_path_never` | KILLED (test failed as required) |
| `state-version` | state loader accepts any version (EH-10) | `-p event-horizon-core --lib rejects_wrong_identity` | KILLED (test failed as required) |
| `mutate-locks` | Mutate ignores locks (EH-11) | `-p event-horizon-core --lib mutate_is_deterministic_and_respects_locks` | KILLED (test failed as required) |
| `morph` | Morph returns the current sound whatever the pad position (EH-11) | `-p event-horizon-core --lib morph_needs_all_corners` | KILLED (test failed as required) |
| `host-automation-echo` | editor does not follow host automation (EH-11) | `-p event-horizon-editor --test eh11_editor host_automation_updates` | KILLED (test failed as required) |
| `preset-overwrite` | saving a preset overwrites without confirmation (EH-11) | `-p event-horizon-editor --lib never_overwrites` | KILLED (test failed as required) |
| `clap-event-offsets` | CLAP events are all applied at the start of the block (EH-13) | `-p event-horizon-clap --test eh13_clap_abi audio_and_sample_accurate` | KILLED (test failed as required) |
| `clap-descriptor` | CLAP descriptor lacks the reverb feature (EH-13) | `-p event-horizon-clap --test eh13_clap_abi entry_factory` | KILLED (test failed as required) |
| `clap-port` | CLAP main port reports one channel (EH-13) | `-p event-horizon-clap --test eh13_clap_abi ports_are_one_stereo` | KILLED (test failed as required) |
| `clap-tail` | CLAP tail is never infinite (EH-13) | `-p event-horizon-clap --test eh13_clap_abi tail_latency_status` | KILLED (test failed as required) |
| `clap-gesture` | editor gesture begin is not reported to the host (EH-13) | `-p event-horizon-clap --test eh13_clap_abi editor_edits_reach` | KILLED (test failed as required) |
| `clap-rescan` | no parameter rescan request after a state load (EH-13) | `-p event-horizon-clap --test eh13_clap_abi state_roundtrips` | KILLED (test failed as required) |
| `vst3-event-offsets` | VST3 automation points are all applied at the start of the block (EH-13) | `-p event-horizon-vst3 --test eh13_vst3_abi audio_and_sample_accurate` | KILLED (test failed as required) |
| `vst3-factory` | VST3 factory reports one class (EH-13) | `-p event-horizon-vst3 --test eh13_vst3_abi factory_exposes` | KILLED (test failed as required) |
| `vst3-controller-state` | controller state overrides the component's parameter values (EH-13) | `-p event-horizon-vst3 --test eh13_vst3_abi component_and_controller_state` | KILLED (test failed as required) |
| `loop-limiter` | loop energy limiter never reduces (EH-07) | `-p event-horizon-core --test eh07_safety loop_limiter_holds` | KILLED (test failed as required) |
| `loop-limiter-unapplied` | loop limiter gain is reported but not applied to the tank (EH-07) | `-p event-horizon-core --test eh07_safety loop_limiter_holds` | KILLED (test failed as required) |
| `tank-bound` | tank writes are not bounded (EH-07) | `-p event-horizon-core --test eh07_safety tank_bound_limits` | KILLED (test failed as required) |
| `quiet-horizon` | quiet is reported after four spectral frames of silence (review 1) | `-p event-horizon-core --test review_regressions quiet_is_not_reported` | KILLED (test failed as required) |
| `gesture-orphaned` | a host restore drops an open gesture without ending it at the host (review 7) | `-p event-horizon-core --test review_regressions host_restore_during_a_gesture` | KILLED (test failed as required) |
| `preset-name-limit` | a preset is written with a name longer than the reader accepts (review 9) | `-p event-horizon-core --test review_regressions a_preset_with_a_long_name` | KILLED (test failed as required) |
| `morph-nan` | a non-finite pad position is stored (review 12) | `-p event-horizon-core --test review_regressions a_nonfinite_morph_position` | KILLED (test failed as required) |
| `clap-stale-edit` | an editor edit older than a state restore is applied on top of it (review 2) | `-p event-horizon-clap --test review_regressions a_queued_editor_edit` | KILLED (test failed as required) |
| `clap-flush-asleep` | no flush request while active but not processing (review 4) | `-p event-horizon-clap --test review_regressions an_editor_edit_while_asleep` | KILLED (test failed as required) |
| `clap-writeback` | an applied editor value is not written back to the reported values (review 8) | `-p event-horizon-clap --test review_regressions editor_and_host_writes` | KILLED (test failed as required) |
| `clap-renotify` | a value the host's full queue refused is never reported again (review 14) | `-p event-horizon-clap --test review_regressions a_value_the_hosts_full_queue` | KILLED (test failed as required) |
| `vst3-overflow-finals` | automation points beyond the buffer lose their final value (review 3) | `-p event-horizon-vst3 --test review_regressions automation_overflow` | KILLED (test failed as required) |
| `vst3-silent-input` | a missing input bus leaves the output buffer untouched (review 6) | `-p event-horizon-vst3 --test review_regressions a_missing_input_bus` | KILLED (test failed as required) |
| `vst3-sync-handler` | the host handler is called while the editor holds its model lock (review 5) | `-p event-horizon-vst3 --test review_regressions a_host_that_reenters` | KILLED (test failed as required) |
| `editor-close-gesture` | closing the editor mid-drag leaves the gesture open at the host (review 7) | `-p event-horizon-editor --test review_regressions closing_the_editor` | KILLED (test failed as required) |

41 of 41 mutations killed.
