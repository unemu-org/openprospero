# T5 heap fill and remap gate audit

2026-10-28, op-xe1.17. Prepared against r8e before changing production code.
The supervisor's r8e Metal result is 55/56 public renderer gates. The failure is
`final_review_cached_heap_remap_clears_former_launch_tail`, at its incremental
upload ratio assertion. Its final stale-SGPR pixel assertion has not yet run.

Both explicit upload-budget gates must remain strict: the resident submit's
400000-byte ceiling and the remap sequence's total below twice its first upload.
Cleared bytes must remain separate from actual staged bytes; changing counter
meaning or inflating the initial upload cannot establish incremental reuse.

## Renderer gate inventory and fill invariants

The two direct heap assertions and the related publication/recovery cases are
listed below. Ordinary colour/texture arithmetic zero values are not heap-zero
ranges. The final script also runs the entire 56-gate renderer suite.

| Gate | Required invariant under GPU fills | CPU-side evidence available before the fix |
|---|---|---|
| `final_review_cached_heap_remap_clears_former_launch_tail` | Shrink/remap preserves the trusted prefix, rewrites every former launch byte, and stages less than twice the first draw across all three draws. | `cached_heap_tail_shaders_validate_without_gpu`; mirror layout-rebuild oracle. A combined sparse/rebuild/bounded-read-set ratio check was missing and is reproduced separately. |
| `resident_draws_preserve_blend_refusal_fault_and_eop_boundaries` | Zero initialization remains inside the one command buffer/fence; refusals/faults restore valid input and target prefixes; staged mirror bytes stay below 400000. | Sparse initialization oracle, cancelled-write invalidation and mixed fill/upload prefix byte oracles. |
| `partial_maps_reach_pixels_and_protected_word_withholds_eop` | A fill may initialize padding, but only the MAP coverage bitmap grants access. No label follows a protected-word fault. | Exact context/permission/partial-byte mirror oracle and emitted page walk tests. |
| `bounded_mirror::bounded_mirror_full_fallback_executes_without_skipping_or_faulting` | A wide read set refreshes all required pieces; zero payload is cleared rather than assumed resident. | `bounded_mirror_isolated_guest_input_modules_validate_without_gpu`; full/partial refresh unit checks. |
| `bounded_mirror::bounded_mirror_observes_untracked_guest_writes_between_submits` | Fills cannot make unknown generations look clean. Zero-to-nonzero and nonzero-to-zero writes remain visible. | Untracked backing reread and partial-refresh generation unit checks. |
| `resolved_buffer_ranges_match_page_walk_pixels_and_publication` | Resolved spans and the page walk observe the same initialized bytes, permissions and feedback retries. | Span-vs-exact-walk oracle, resolved catalogue and module validation. |
| `resolved_buffer_range_faults_match_page_walk_and_oob_stays_zero` | Zero-filled unmapped memory is still inaccessible; resource OOB keeps its distinct zero-result contract. | `resolved_buffer_fault_fixture_crosses_an_actual_unmapped_boundary`; page walk and coverage checks. |
| `resident_mid_submit_eop_observes_cpu_vertex_writes` | CPU changes after EOP invalidate the next read set; a private heap clear cannot overwrite guest RAM. | Generation/untracked backing tests and CPU publication-boundary tests. |
| `resident_target_resize_publishes_before_reallocation_and_return` | Pending heap fills retain buffer owners through target switches; no extra fence or lost publication. | Three-interval resize fixture validation; fill/upload write ranges and lifetime checks. |
| `resident_feedback_is_retried_before_consuming_stale_target_bytes` | Valid-prefix replay restores initialized metadata and input bytes before retry; cancelled fills invalidate residency. | Feedback modules and emitted lookup oracle; mixed-write prefix and cancellation byte oracles. |
| `resident_feedback_partial_pages_and_many_aliases_publish_before_completion` | Repeated aliases retain byte coverage; filling metadata cannot widen a partial MAP. | Partial-alias module validation, feedback lookup and coverage oracles. |
| `resident_texture_alias_is_published_before_sampling` | Fills only modify private heap bytes. Guest publication still precedes dependent sampling and EOP. | Alias-dependency and descriptor/module checks plus CPU target publication tests. |
| `resident_target_writeback_updates_admitted_root_commands` | Heap initialization cannot bypass command-snapshot patching or reorder writes to future root IBs. | Executor shared-capability/store guard and admitted-root execution checks. |
| `resident_unchanged_attachment_publication_avoids_guest_stores` | A private heap fill is not a guest target store; unchanged target suppression remains exact. | CPU unchanged-publication and CPU-wins merge checks. |
| `setup_background_gpu_refresh_erases_previous_frame_content` | Real guest content changes, including zeros, must reach subsequent draws; fills are private-heap operations. | Untracked backing and native image refresh unit checks. |
| `setup_gpu_fault_then_valid_draw_and_flip_recovers` | A cancelled fill/upload cannot leave canonical CPU bytes falsely marked uploaded in the next submit. | Cancelled-write invalidation and prefix byte oracles. |
| `host_import::private_host_import_cpu_writes_and_label_ordering` | Shader imports read current guest bytes while private launch resets remain ordered before draws; publication completes before labels. | Wrapper capability, MAP translation and shared-file lifetime checks. |
| `host_import::private_host_import_differential_public_fixtures` | Copy and import paths preserve all guest bytes and label observations, including exact sampler bits and command aliases. | Shared backing, command-overlap guard and fixture/module validation. |
| `host_import::private_host_import_private_targets_and_fault_prefix` | No imported target store occurs before validation; prefix replay uses the retained original LOAD and restored heap inputs. | Mixed fill/upload prefix oracle and retained-source ownership checks. |
| `host_import::private_host_import_replaced_backing_and_mixed_fallback` | Replaced physical owners rebind imports. Mirror fallback and fills cannot reuse old addresses as current. | Transport owner identity and mirror rebuild/permission tests. |
| `host_import::private_host_import_fragmented_live_shapes` | Sparse imported-page placeholders may be cleared, while shader frames still resolve checked 4 KiB physical pages. Scatter stores retain publication and self-alias rules. | Fragmented fixture bytes/permission/alias oracle, import-frame address oracle, 4 KiB emitted walk tests. |

The CPU renderer companions also run as part of the complete runtime test suite:
`cached_heap_tail_shaders_validate_without_gpu`,
`bounded_mirror_isolated_guest_input_modules_validate_without_gpu`,
`resident_resize_fixture_has_three_distinct_attachment_intervals`,
`resident_feedback_guard_native_and_spill_validate`,
`fragmented_feedback_modules_validate`,
`resident_texture_alias_is_a_dependency_before_texel_execution`,
`resident_texture_feedback_descriptors_and_modules_validate`,
`resolved_buffer_fault_fixture_crosses_an_actual_unmapped_boundary`,
`resolved_buffer_catalogue_follows_fetch_calls_loaded_descriptors_and_base_padding`,
and `resolved_buffer_modules_share_walk_and_conversion_and_one_fault_publication_site`.

## CPU audit before production changes

All 224 existing CPU tests pass: 169 runtime, 15 Vulkan, 30 transport and 10
recompiler library/page-walk tests. Logs are
`/private/tmp/t5-perf-r8f-audit-cpu-{runtime,vulkan,transport,walk}.log`.
This includes every normal CPU renderer test, all mirror unit tests, sparse
initialization, coverage, relocation, cancellation and mixed fill/upload recovery.
GPU gates cannot execute inside the worker sandbox; their Metal rerun remains
mandatory. A passing shader compilation test does not establish pixel or label
behavior on the device.

The audit identifies a gap between two previously separate checks: the mirror
rebuild oracle compared final bytes after page-sized updates, while the sparse
initialization oracle checked its smaller first-upload budget without a
shrink/remap sequence. Neither checked the original remap ratio with bounded
shader inputs after sparse initialization reduced its denominator.


## Reproduction and correction

The combined CPU test uses the renderer fixture's three MAP states and bounded
vertex/scalar inputs. It poisons PS launch SGPR2 at tail+88 with 0x11223344 after
each draw. Before changing production code it reproduces the failed ratio:
12288 initial staged bytes, then 8192 on unmap and 8192 on remap, totaling 28672
against a required total below 24576. Every simulated device byte, including the
remapped former launch word, is nevertheless correct. This isolates the missing
incremental-upload property; it does not claim the unexecuted Metal pixel check
passed.

The production correction is confined to MAP-rebuild differences in Mirror.
Previously any different 4 KiB chunk became a whole dirty page. Sparse initial
staging made that coarse granularity too expensive relative to the much smaller
first upload. Rebuilds now compare changed chunks word by word within the trusted
immutable prefix and coalesce adjacent changed words. This stages the changed
instructions/pointers rather than unchanged neighboring table entries.

The trust boundary is unchanged: every byte at or beyond the previous fault/launch
tail is rewritten regardless of CPU equality. It is never safe to diff that area
against canonical CPU zeros because the GPU/launch uploads changed its contents.
New heap generations still force full initialization. Cancelled fills/uploads
still add their complete invalidated ranges. Stable-MAP refresh and Vulkan fill,
barrier, rollback and publication mechanisms are unchanged.

The regression after the fix uses a 64-bit heap base to exercise both halves of
pointer changes. It stages 12288, 4 and 36 bytes: 12328 total, below the same 24576
ratio bound and the same 400000 resident bound. Its byte oracle checks all mirror
bytes, not only the poisoned word. The original renderer predicates, thresholds,
pixel checks and completion checks are unchanged. The remap assertion's message
now includes actual total/first/cleared byte counters for future diagnosis.

The existing CPU audit was additionally run against frozen r8e with the available
r10/r11 captures: both ignored mirror checks pass (actual MAP layout and full-vs-
bounded volatile input bytes). The same two checks pass after the correction,
including 72/31/29 captured draws and zero unbounded-read-set reasons. These runs
read captures outside the repository and report counters only.

## Validation and Metal handoff

After the correction, all 225 normal CPU checks pass: 170 runtime, 15 Vulkan,
30 transport and 10 recompiler library/page-walk checks. The two capture checks
also pass, giving 227 CPU checks in total. Logs are
`/private/tmp/t5-perf-r8f-cpu-{runtime,vulkan,transport,walk,captures}.log`.
`git diff --check` and the benchmark script's shell syntax check pass.

The r8f script freezes the source, builds every required test binary, then runs
the complete CPU suites, the 16 public gates listed above, compute/import probe,
all five import gates, and all 56 public renderer gates before benchmarking.
It measures shared-file RAM copy/import controls for submits 563/564 and one
import GPU-timestamp pass. Metal results remain pending; CPU byte oracles do not
replace device validation.

The immutable r8f source snapshot and all required release test binaries prebuild
successfully. Its 299 source-file checksums were verified. Build output is in
`/private/tmp/t5-perf-r8f-build.log`.
