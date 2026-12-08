# S35 batch 6: graphics-queue compute launch

2026-12-08. Target implementation on `port/s35-compute-launch`. No architecture or
ADR files changed. No commits, merges, pushes, VMs, private captures, or Sony bytes.

Graphics-queue `DISPATCH_DIRECT` and the offset form of `DISPATCH_INDIRECT` now
execute buffer-only CS programs when ordinary runtime execution is enabled
(`lane.draws.is_some()`). Explicit synchronization-only / `--no-draw` operation
continues to skip dispatches and records that fact. Nonempty successful dispatches
increment `Summary.executed_dispatches`; disabled/empty packets log `compute_no_work`.

Execution uses the existing CPU wave interpreter, not a new Vulkan compute ABI.
It is a bounded correctness path; it does not claim GPU compute throughput. There
are no compute queues, rings, asynchronous jobs, shader compiler changes, or
per-title choices. Draw-only submissions add no compute preparation, cache
lookup, memory walk, allocation, or flush. Celeste frame-rate was not measured.

## Independent derivation and provenance

The batch definition came from `/private/tmp/op-s37/S35-UNEMUPS4-COVERAGE.md`, whose
discovery pointers are unemups4 `exec:2459`, `recompile:2807` and launch checks
`:3746`. No unemups4 source was opened for this implementation and none is a build
or test dependency. No code, queue policy, completion rescue, shader pattern or
per-game rule was transplanted. The retained requirements are launching CS from
state and committing buffer writes only after successful bounded execution.

Primary sources and existing independent oracles:

- [AMD Sea Islands ISA, revision 1.3](https://docs.amd.com/v/u/en-US/sea-islands-instruction-set-architecture_0):
  wave/EXEC and register state, scalar and vector instruction effects, buffer
  addressing and execution. Runtime execution reuses `graphics/gcn/src/interp/`,
  whose per-opcode references and authored cases already test these semantics.
- Mesa checkout `fbae286fd75643f0ee99bfcd7d102f675cfd6996`, read only:
  `src/amd/registers/gfx7.json` supplies the register indices and
  `COMPUTE_DISPATCH_INITIATOR` fields;
  `src/gallium/drivers/radeonsi/gfx/si_shader_args.c:574` supplies enabled X/Y/Z
  SGPR packing, followed by TG_SIZE and scratch;
  `src/amd/vulkan/radv_cmd_buffer.c:15250` establishes START coordinates and
  that DIM values are end coordinates, not counts, for nonzero START;
  `src/amd/vulkan/radv_queue.c:1061` explicitly initializes the START registers;
  `src/gallium/drivers/radeonsi/gfx/si_compute.c:764` emits graphics-queue
  SET_BASE(1) plus the two-body-dword indirect form with SHADER_TYPE set to CS.
- `graphics/drawstate/src/launch.rs` and its checked-in Mesa/LLVM launch corpus
  provide the existing launch decoder. System SGPRs outside the allocation are
  allowed to remain unread; actual reads are refused by compute admission.
- Homebrew LLVM 21.1.8 `llvm-mc -triple=amdgcn-amd-amdhsa -mcpu=gfx701
  -show-encoding` independently assembled the authored ID kernel. Its assembly
  and encoding are in `graphics/runtime/tests/support/compute_ids.{s,inc}`.
  LLVM assembly does not compile or link C.

The two-body-dword indirect packet cannot be selected by SHADER_TYPE=graphics:
that bit selects shader state, not the queue ABI. Executor validation now accepts
the offset layout with CS selected. The decoded absolute-VA ring layout remains a
named execution refusal. Submit queue values other than zero remain refused.

## Launch and ordering contract

`compute.rs` reads PGM_LO/HI, RSRC1/2, NUM_THREAD_X/Y/Z and the declared user SGPRs
through the current shadow state. Missing required words are errors. Unwritten
START and user-data words use the initial values documented below; explicit
writes take precedence. FORCE_START_AT_000 overrides even written START values.
Enabled group SGPRs are
packed after user data; enabled thread coordinates start at v0, with X moving
fastest. A workgroup is divided into 64-lane waves and the last wave's initial EXEC
contains only its real threads. Thread coordinates retain their group-relative
values across the second and later waves. RSRC1 supplies register allocations and
the initial float MODE. Unknown PGM high bits and unsupported launch controls fail.

### Unset compute registers

The ln11 board run exposed an incorrect requirement for explicit START writes.
The register shadow records writes, not the complete initial device state.
`compute::register` therefore reads the shadow first and consults a bounded
initial-value whitelist only when the word is unwritten. Every launch register
read goes through this helper. There is no fallback for arbitrary SH registers.

| Register (absolute dword index) | Missing-state policy | Basis |
|---|---|---|
| COMPUTE_PGM_LO/HI (0x2e0c/0x2e0d) | Required, including HI when its intended value is zero | Executable address; Mesa preamble emits HI from `address32_hi`, and shader state emits LO. No process-independent address default. |
| COMPUTE_PGM_RSRC1/2 (0x2e12/0x2e13) | Required, including zero-valued RSRC2 | Shader-specific allocations, MODE, user count and system inputs. |
| COMPUTE_NUM_THREAD_X/Y/Z (0x2e07..0x2e09) | Required | Workgroup dimensions supplied by the dispatching application; zero is not a valid nonempty workgroup. |
| COMPUTE_START_X/Y/Z (0x2e04..0x2e06) | Zero per unwritten axis | RADV `radv_emit_compute` explicitly initializes all three to zero; FORCE_START_AT_000 additionally overrides explicit values. |
| COMPUTE_USER_DATA_0..15 (0x2e40..0x2e4f) | Zero per unwritten word, only within the declared USER_SGPR count | Hardware initial-state contract supplied with the ln11 report; gfx7.json identifies the sixteen physical words. Declaring user data copies these SH values into the initial SGPRs. |

This is separate from zero-filled interpreter temporaries: undeclared SGPRs,
uninitialized VGPRs and SCC still fail the existing definite-initialization gate.
Zero user data also cannot bypass MAP/permission checks if a shader uses it as a
pointer or descriptor.

Other compute state is deliberately not read by this bounded CPU executor:

| Register | Initial/clear-state interpretation and current handling |
|---|---|
| COMPUTE_RESOURCE_LIMITS (0x2e15) | Zero is the baseline with no wave limit and no distribution overrides; Mesa computes scheduling fields per dispatch. This executor serializes waves and does not model occupancy or consume this register. |
| COMPUTE_STATIC_THREAD_MGMT_SE0/1/2/3 (0x2e16/0x2e17/0x2e19/0x2e1a) | Enabled-CU masks are topology-dependent preamble state: Mesa emits SH0_CU_EN/SH1_CU_EN from `spi_cu_en`, or zero for an absent SE. There is no universal numeric mask to infer from gfx7.json. CPU execution has no physical SE/CU placement and does not read or synthesize these masks. |
| COMPUTE_TMPRING_SIZE (0x2e18) | Zero describes no scratch ring; Mesa documents that SCRATCH_EN=0 allocates no scratch, and emits this descriptor with scratch setup. Not consumed here; SCRATCH_EN remains an explicit refusal even when TMPRING_SIZE is missing or zero. |
| COMPUTE_TBA/TMA (0x2e0e..0x2e11) | Trap addresses are unnecessary with traps disabled; trap/exception-enabled launches remain refused, with no fabricated backing. |
| COMPUTE_DIM_*, DISPATCH_INITIATOR | Taken from the dispatch packet/indirect argument buffer, not an unwritten SH-register read. |
| COMPUTE_RESTART_*, VMID, profiling/trace/reserved state | Restart/restore and privileged launch modes are refused; address-space authority comes from MAP/context. These registers supply no launch inputs. |

READ sources at Mesa `fbae286fd75643f0ee99bfcd7d102f675cfd6996`:
`src/amd/registers/gfx7.json` (register indices/fields);
`src/amd/common/ac_cmdbuf.c:gfx6_init_compute_preamble_state` and
`ac_init_compute_preamble_state` (GFX7 preamble selection, PGM_HI and CU masks);
`src/gallium/drivers/radeonsi/si_state.c:si_init_compute_preamble_state`
(the current shared-helper successor to `si_init_cs_preamble_state`);
`src/gallium/drivers/radeonsi/gfx/si_compute.c:si_switch_compute_shader` and
`si_emit_dispatch_packets` (shader, scratch, resource and thread state);
`src/amd/vulkan/radv_queue.c:radv_emit_compute` (START=0) and
`radv_emit_compute_scratch`;
`src/amd/common/ac_gpu_info.c:ac_get_compute_resource_limits`;
`src/amd/common/ac_shader_util.c:ac_get_scratch_tmpring_size`.
These are emission and field definitions, not a documented silicon reset image:
gfx7.json contains no reset-value metadata. In particular Mesa does not establish
the initial user-data zeros; that part follows the supplied hardware contract.

Existing draw behavior was checked in `graphics/drawstate/src/state.rs:Reader`
and `graphics/pm4/src/shadow.rs`. Draw derivation distinguishes required and
conditionally unused words; required user-data words there are still recorded as
missing. `ShadowRegs::clear_state` applies only context-image entries, preserves
SH writes, and its CI/PS4 images contain no compute defaults. Consequently the
compute whitelist uses the existing `ShadowRegs::get` mechanism without widening
the context clear-state table or changing draw requirements. CLEAR_STATE neither
erases explicit compute SH values nor makes missing required launch words known.

CPU regressions cover direct and indirect dispatch with all START words omitted,
mixed written/unwritten axes, context CLEAR_STATE, FORCE_START_AT_000, initial
workgroup IDs, sparse user-data writes, and each required word omitted separately
(including both PGM halves). Successful dispatches verify exact output and label
publication; required-state faults suppress labels and completion.

Before a dispatch reads arguments, code, descriptors or buffers, the executor
flushes preceding draw work with `compute_dispatch`, restores any earlier deferred
draw fault, and materializes resident attachments through the existing non-lazy
consumer boundary. No compute work can outrank an earlier draw fault. The CPU
dispatch finishes before the next packet executes. Following CP readers, command
roots, dispatch arguments, shaders and labels therefore use the existing ordinary
backing ordering. GPU interoperability tests cover both faithful and resident
modes, but could not execute on this host (see validation).

The store journal keys bytes by physical `(backing_id, offset)`, after checked
MAP translation. Reads require GPU_READ even if all their bytes were staged by
an earlier store. They forward staged bytes through physical aliases. Stores
validate GPU_WRITE and the full backing extent before staging. Workgroups and
waves execute serially; no inter-wave barrier, atomic or racing-shader portability
guarantee is introduced. (Batches 8a/8b later interleave the waves of one workgroup at
`s_barrier` and give them one LDS; global memory keeps this serial model.)

Only after all waves finish does commit group physical bytes into contiguous
writes, preflight every destination, and save all original bytes. A shader,
mapping, budget or admission failure publishes no staged byte. A failing backing
write triggers undo of all earlier writes and the failing fragment itself, which
may have changed a prefix. If the backing also refuses undo, the returned error
names that failure; labels/completion are suppressed, and RAM recovery cannot be
guaranteed against an irrecoverably failing backing. No success is fabricated.

Host backup reads do not grant the guest GPU_READ authority. Successful commit
uses the ordinary Backing write interface, preserving write tracking, generations
and acquired future-root patching. Publication remains in the existing
EOP/release/submit-completion path; compute emits no synthetic labels. Completed
earlier packets and dispatches survive a later dispatch fault.

## Admission and bounds

The interpreter's test Wave starts with zero-filled temporary registers. Guest
launches must not gain those values as implicit launch inputs. `compute_inputs.rs`
performs a bounded must-initialization analysis over the existing CFG, including
loop backedges and predecessor joins. Only declared user values, enabled IDs and
EXEC begin defined. SCC/VCC and temporaries require a preceding definition.
Conditional moves and scalar buffer loads that can preserve old destinations
require those destinations to be defined. No second CFG builder was added.

The analysis is conservative: after an EXEC write it does not credit new vector
definitions as covering all launched lanes. It does not prove EXEC restoration or
masked definitions consumed under the same mask. EXEC changes in a partial wave
are refused until there is an exact lane-validity proof. Dynamic MODE writes are
refused rather than allowing VSKIP to invalidate initialization facts. These are
named admission limits, not invented register values.

| Bound | Dispatch limit |
|---|---:|
| Workgroup threads | 1,024 |
| Total launched threads | 65,536 |
| Executed wave instructions, summed across all waves/groups | 1,000,000 |
| Guest data read/write bytes, including repeated accesses | 16 MiB |
| Distinct dirty physical bytes | 1 MiB |
| Reachable shader extent | Existing 16 KiB reader limit |
| Initialization-analysis instruction visits | 1,000,000 |

Explicit refusals include GDS, DS forms outside batches 8a/8b and buffer-to-LDS
instructions (LDS allocations, DS and workgroup barriers are admitted since batches 8a/8b,
`docs/research/s35-lds-workgroups.md`), all compute images including IMAGE_STORE, scratch, FLAT,
trap/exception delivery, ordered append, partial groups, thread-dimension mode,
ATC/restore, relative register addressing, arbitrary readlane/writelane accesses,
calls, atomics, exports/interpolation, messages and the synthetic interpreter
clock. ADDR64, TFE, unsupported formats and unsupported ISA forms retain the
interpreter's named errors. No generic unsupported form is silently completed.

TG_SIZE_EN contributes its correct SGPR position. Shaders that leave that word
unused can run; any read of it is refused because the word's contents remain an
open launch contract in `port-rsrc2.md`. This conservative check also refuses
reading that SGPR after overwriting it. Zero/disabled dispatches do not fetch code
or require shader state, and do not increment the executed-work counter.

## Review and validation

Self-review covered register/address overflow, the indirect packet ABI, initial
wave state, CFG joins/backedges, shader extent, all memory permissions/fragments,
physical aliases, commit preflight/undo, future command-root patching and packet
publication ordering. It found and corrected the indirect SHADER_TYPE confusion
and the potential use of the interpreter's zero-filled temporary registers. An
independent line-by-line supervisor review remains required before merging.

`graphics/runtime/tests/compute.rs` has 21 authored CPU tests. They cover fill,
copy, 1/31/64/65/1024-thread groups, partial-wave masking, multiwave thread IDs,
three-dimensional IDs and nonzero START, sparse system SGPR packing, register
allocation/undefined inputs, scalar loops and divergent CFG joins, zero grids,
direct-produced indirect arguments, MAP aliases/fragments/write-only memory,
store forwarding, failed late waves, unmapped reads/stores, backing partial-write
undo, context recovery, future acquired root patching, earlier completed work,
exact labels and untouched neighbors, queue/engine/feature refusals, instruction
and repeated-memory budgets. The ID test also compares against independently
initialized waves of the repository interpreter using a separate flat memory
adapter, as well as an analytic six-component ID table.

`tests/compute_draws.rs` adds a CPU stream-validation test and two explicitly
ignored Vulkan tests: draw target to compute copy, and compute-produced vertices
to draw pixels against the original authored triangle. Both exercise faithful and
resident modes. Running them explicitly here fails at Vulkan instance creation
with `ERROR_INCOMPATIBLE_DRIVER`, before their GPU assertions. They must run on a
working host Vulkan device before GPU interoperability is considered validated.

The full runtime crate test suite passes (635 passed, 218 ignored). The targeted
compute suite passes. Clippy succeeds with existing warnings elsewhere; new-code
warnings were corrected. Tests use `RUSTC_WRAPPER=` to avoid sandbox-denied
sccache and `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`. Only the runtime crate was
tested; no C sources were compiled, and no default C-toolchain build or VM was invoked. Detailed commands and logs are in
`/private/tmp/op-s37/S35-COMPUTE-LAUNCH-HANDOFF.md`.

## Proposed architecture amendment for the supervisor

For chapter 09, after independent review and GPU validation: Graphics-queue CS
dispatch has a synchronous buffer-only interpreter execution path with checked
launch state, physical store forwarding, bounded execution and dispatch-wide
commit. It drains/materializes prior graphics work before consuming resources,
and completes memory writes before following CP packets and exact completion
labels. This adds neither an asynchronous compute queue nor storage-image/LDS
support. Large workloads and unsupported/insufficiently proven launch forms
produce named faults; no per-title policy or fabricated completion is used.
