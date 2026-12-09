# S35 ln17: compute-ring RELEASE_MEM interrupts and EXEC-narrowed definitions

Status 2026-12-08: implemented on `fix/s35-ln17-ring`, host-tested (`graphics/runtime`). No board
run yet. Bead `op-1y2.22`. Evidence: the ln17 run (backend log, `gpu-requirements.json`, IB
captures; private, not in the repository).

## 1. Compute-ring `RELEASE_MEM` with `INT_SEL` != 0

### What ln17 showed

The only PM4-level discovery skip of the run was a compute-ring `RELEASE_MEM` with DATA_SEL 1,
INT_SEL 3 (selector dword 0x23000000) to 0x80c81c1d0. `ring_admit` refused the whole packet when
INT_SEL was non-zero, so its label write was dropped together with the interrupt. Queue 41
(pipe 5, slot 0) then stayed blocked at read pointer 0x14, and graphics submits 483 and 486 failed
their `WAIT_REG_MEM` on 0x8853c7800 and 0x8853c7bf8 ("blocked at a wait"). The chain is inferred
from the packet pattern: the ring bytes were not in the capture.

### Change

- `ring_admit` admits `RELEASE_MEM` with any INT_SEL. `Run::packet` runs it as its INT_SEL=0 form,
  so the shared EOP validation and data write are unchanged. The label is written faithfully
  (chapter 09) and reported as `LABEL` with `int_sel` 0, like every ring label. DATA_SEL 0 with an
  interrupt is a barrier.
- The interrupt alone is a named gap, `compute_release_mem_interrupt`. It is logged once per process
  and reported through the new `Sink::gap` hook. The inventory records it as a live,
  executed, *unresolved* requirement
  (`{"kind":"gap","gate":"live_executor","name":…,"queue":…,"selectors":[data_sel,int_sel]}`), so
  it never counts as a refusal or as complete support.
- The graphics queue keeps its EOP rules (INT_SEL 0 or 2; 1 and 3 refused).
- `graphics/protocol/SPEC.md` ("Execution" and "Fences" under compute queues) is amended.

### What the interrupt would have delivered (OPEN)

What can be seen from userspace and from our own code (clean room: no Sony kernel):

- `sceGnmAddEqEvent` registers filter −14 with `ident = data = ` the Gnm event id
  ([`s03-equeue.md`](s03-equeue.md)). Titles and the compositor use 0x40 and 0x41 for graphics EOP
  ([`t6-gnm-title-init.md`](t6-gnm-title-init.md),
  [`t2-compositor-gpu.md`](t2-compositor-gpu.md)).
- Our `gc` posts −14 only for a `LABEL` with selector 2, and only with the submitting graphics
  queue's ident (`kernel/sys/compat/orbis/dev/gc/gc_exec.c`, `gc_event`). The v1 `LABEL` has no
  queue field, so a compute interrupt cannot be routed. Before this change, forwarding INT_SEL 3
  would have been ignored by the kernel; INT_SEL 2 would have raised the graphics event.

**OPEN:** does Little Nightmares register a −14 event for a compute-pipe event id, and does it wait
on that event through the kernel, as well as on the label in memory? The ln17 evidence has no guest
`kevent-register` trace. If it does, the title waits forever on an event the runtime cannot raise.
Next run: check the guest event trace for −14 registrations with an ident other than 0x40/0x41
during compute-queue setup. If one shows up, the follow-up is a protocol change: a queue identity
on `LABEL`, or a `QUEUE_LABEL` message, plus the Gnm compute event id mapping. Either needs an
ADR-level decision. Until then the gap stays visible in the inventory.

### Diagnostics

- An `UnsatisfiedWait` names the wait a blocked ring is stopped at:
  `queue 41 pipe=5 slot=0 rptr=0x14 blocked at a wait: packet_va=… depth=… address=… reference=…
  mask=… function=…`. Ring VAs past the seam are folded back into the ring.
- With `OPGPU_CAPTURE_IB_CTX=N` (and `--capture`), the bytes the executor consumed from context N's
  compute rings go into `captures.jsonl`: every ring acquisition (`depth` 0, ring VA) and every IB
  the ring called (`depth` ≥ 1). The records are marked `"ring":true` with the queue id, and they
  share the 4096-record / 512-KiB budget. Without a context selection nothing changes: rings
  re-acquire at every doorbell and would use up the budget.

## 2. "compute image_store at dword 26: undefined initial register v2"

### The ln17 refusal is not the slice word

In the ln17 build (`d8d0824b`), these files have the same compute admission and image code as
`main`. Two facts from the run's `gpu-requirements.json`:

- The refusal is a **static** `compute_admission` record (`decoded 102, refused 102`; RSRC1
  0x2c0081, RSRC2 0x998). Since S35 ln14 the static proof reads only address word 0 of an MIMG
  instruction. Address words 1 and up are checked at run time against the executed T# view
  (`compute_images.rs`, `View::read_words`). So v2 is read as address word 0 or as store data, not
  as a slice word.
- The run's only compute `image_store` form has **DA clear** (`shader_instruction` record:
  `image_store`, dmask 15, da false). The ln14/ln17 reading "vaddr v0 with DA, v2 is the slice"
  does not hold for this build.

The compute shaders of the run use `v_cmpx_gt_u32` and `s_and_saveexec_b64`. Until now the proof
ignored every vector write that follows any EXEC change ("only scalar destinations are definitely
initialized", [`s35-compute-launch.md`](s35-compute-launch.md)). Take a `ShaderClear` that
bounds-checks x/y, then writes the four data VGPRs v2..v5 and stores them under the same EXEC: it
is refused at the first data VGPR, v2. With eight VGPRs, TIDIG_COMP_CNT 1 and a four-component
store, this is the most likely shape. It is not byte-confirmed: the shader code at 0x884bff100 is
not in the evidence. `v_sad_u32 at dword 27` (shader 0x88435c800, RSRC2 0xba0, also TIDIG 1) is
the same static proof failing on the same kind of register, so it is the same class. Whether its
result is used cannot be read without the bytes.

### Change: definitions under a narrowed EXEC

`compute_inputs.rs` now keeps two sets: registers defined for every lane, and registers defined for
the lanes EXEC currently enables. A read needs the second.

- A vector write under a changed EXEC defines the active lanes.
- A **narrowing** EXEC write keeps a subset of the active lanes, so the active-lane set survives it:
  `s_and_saveexec_b64`, `v_cmpx*`/`v_cmpsx*` (EXEC = EXEC & test), `s_and_b64 exec` with EXEC as
  an operand, and `s_andn2_b64 exec, exec, x`.
- Any other EXEC write (`s_mov_b64 exec`, the else flip `s_andn2_b64 exec, s, exec`, `s_or*`,
  other saveexec forms) may enable lanes the write never reached. It resets the active-lane set to
  the whole-wave set.
- At joins both sets are intersected. Branches are scalar, so each path's active-lane set describes
  the EXEC it arrives with.
- Unchanged: EXEC changes in a partial wave are still refused, and registers that are really
  undefined (never written on some path) are still refused. That includes data that reaches memory
  and address words.

### Single-slice views: not changed

The task asked for the DA slice word to be required only for multi-slice views. That was not done.
The image unit bounds-checks the view-relative slice: out of range drops the store and loads read
zero (ASSUMED, `compute_images.rs` header;
`single_slice_view_writes_base_array_and_drops_later_slices`). With that rule an undefined slice
word decides whether the store happens, so it reaches memory, and
`array_views_still_require_the_da_slice_word` keeps it refused. A clamp rule would change the
documented out-of-range assumption. That needs evidence (a console probe or RADV/hardware
documentation), not this fix. It does not affect ln17, whose compute stores have DA clear.

## Next gaps visible in the same evidence

- Every ln17 compute T# that is not refused for BASE_LEVEL has word1 BASE_ADDRESS_HI = 0x40 and is
  refused with "image range exceeds the 40-bit guest VA space". For example, the 1x1 clear target:
  word0 0x088bd780, word1 0xc0a00040, so the real data is at 0x88bd78000. So after the fix above
  `ShaderClear` will most likely stop at that check. shadPS4 reads T# word1 [7:6] as an L2 memory
  type, not as address bits; this was not checked here. This needs its own task: the same check
  exists in `gcn-spirv/src/image/resource.rs` for sampled images, and one VS T# is refused the same
  way.
- The cube-face clears use views with BASE_LEVEL 1..7, which compute image admission refuses
  ("nonzero BASE_LEVEL").

## Tests

- `tests/compute_queues.rs`:
  - `ring_release_mem_interrupts_write_the_label_and_record_only_the_interrupt_gap`: DATA_SEL 0/1/2
    × INT_SEL 1..3, with the ring waiting on its own label as in ln17;
  - `ring_interrupt_gaps_are_named_unresolved_inventory_records`;
  - `unsatisfied_waits_name_the_wait_a_blocked_ring_is_stopped_at`: ring and nested IB;
  - `ring_bytes_reach_the_sink_only_when_diagnostics_observe_them`.
- `src/capture.rs`: `ring_ibs_are_recorded_only_for_the_selected_context`.
- `tests/compute.rs`:
  - `vector_writes_under_a_narrowed_exec_define_the_active_lanes`: v_cmpx, saveexec, s_and exec;
  - `exec_writes_that_can_enable_lanes_drop_active_lane_definitions`: restore, else flip, move to
    all lanes; a whole-wave definition survives.
- `tests/compute_images.rs`: `store_data_written_under_a_bounds_check_exec_is_defined_for_its_lanes`,
  the `ShaderClear` shape with DA clear, positive and widened-EXEC refusal.

## Review 1 fix

2026-12-08, part A: both P1 findings fixed; the review lists no P2 for this part.

- `v_readfirstlane_b32` requires a whole-wave definition of its VGPR source. When EXEC is empty
  it reads lane zero (CI ISA, p. 12-102), which a write under empty EXEC never initialized. The
  gate does not currently prove EXEC nonzero, so active-lane definitions alone are insufficient
  for this instruction. Fetch-subroutine summaries also refuse this cross-lane read because
  their summarized vector writes only promise active-lane definitions. A definition established
  before EXEC changes still permits the read.
- Ring-acquisition and nested-IB observations now borrow the execution bytes. The live sink writes
  them synchronously through `Capture::ring_ibs`, which selects the context and reserves the shared
  record/byte budgets before writing. There are no cloned ring snapshots retained until response
  completion. The existing 64-KiB per-record, 512-KiB cumulative and 4096-record limits and original
  size/truncation metadata remain in force; unselected or exhausted captures retain no ring bytes.
- Regression coverage: `readfirstlane_with_empty_exec_requires_a_whole_wave_definition` checks a
  direct EXEC clear and an empty bounds-check result, with undefined-source refusals and successful
  whole-wave definitions. `ring_capture_selects_and_spends_budgets_during_observation` feeds the
  live sink 63 almost-16-MiB ring/nested snapshots per response, checks selection and immediate
  bounded writes, and repeats after exhaustion. `ring_capture_respects_remaining_shared_byte_and_record_budgets`
  checks partial byte availability, the final record slot and preserved truncation metadata. The
  existing ring-execution test still checks the exact root/nested bytes received by an observing sink.

Validation: all 78 tests in `compute`, `compute_images` and `compute_queues` pass, as do the two
new capture unit tests. The full runtime `cargo test` stops at the library suite: 517 passed,
9 failed, 29 ignored. Seven failures report Vulkan `ERROR_INCOMPATIBLE_DRIVER`; the GS primitive
budget and vhost rejection-profile assertions also fail on unchanged `4df4e48e`. Tests used
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'` and the temporary ring target directory; no C builds or VMs.

## Review 2 fix

2026-12-08: fixed the remaining P1 in the host artifact importer; Review 2 lists no P2.
The ring capture feature stays. `gpu_capture.runtime_records` now recognizes `ring: true`
execution snapshots and checks their binary length against `captured`, since the producer writes
the entire reserved prefix. The existing per-record, cumulative-byte and record-count limits
still apply. Root and nested ring captures reach `gpu-captures.json` and `gpu-ib-decoded.txt`
with their exact bytes, context, queue, depth, address, original size and truncation metadata.
They use `capture_source: opgpu-ring`, with null sequence and descriptor kind, and explicitly
have no SUBMIT flip association. Ordinary SUBMIT imports retain their existing behavior.

Regression coverage imports root and truncated nested records in the producer's manifest format,
checks both final artifact files and decoder arguments, and rejects a short ring binary. Both
new tests failed with the reviewed importer; all 13 `test_gpu_capture` tests pass after the fix.

Validation also imported the actual root/nested manifests emitted by the Rust capture unit test,
checking both final artifacts and the exact binary prefixes (a no-op decoder stood in for PM4
listing). The requested runtime `cargo test` reports 517 passed, 9 failed and 29 ignored: the same
seven Vulkan driver errors and two existing GS/vhost assertions documented in Review 1 above.
All 78 tests in `compute`, `compute_images` and `compute_queues` pass. Rust commands used
`RUSTC_WRAPPER= RUSTFLAGS='-C link-arg=-fuse-ld=lld'` and
`CARGO_TARGET_DIR=/private/tmp/op-s37/ring-target`; that target directory was removed afterward.
No C compilation/linking, VM, commit or push was performed.
