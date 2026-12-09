# S35: root IB acquisition at admission, and the discovery-mode submit cost

2026-12-08, `op-1y2.22`, starting revision `075d20f2`. Evidence: the private
Little Nightmares runs ln14, ln16, ln17 and ln18 on the BC-250 (backend logs,
IB fault dumps and `gpu-requirements.json`; not in the repository).

## A. ctx2 BadPacket / Truncated: the census read and the executed read differed

ln18 faults 1–5 are all root IB 2 (depth 0) of the compositor submit at the
same address, with descriptor lengths 173, 168, 163 and 158 dwords. In fault 1
the capture's admission copy is the complete 173-dword frame; the consumed
bytes are the next, 168-dword frame (the one submits 726 and 727 later send)
followed by five stale dwords of the old `EVENT_WRITE_EOP` body. The walker
read `0x00038514` as a type-0 header for register `0x8514`.

The executor did not re-read guest memory while walking: root IBs were already
owned by `CommandBacking`. But that copy was taken at the start of
`submit_execute`, and with `OPGPU_INVENTORY` (always on with
`OPGPU_DISCOVERY`) `Runtime::submit_inventory` first ran the census
(`Inventory::scan`), which read the same roots from live memory. The census,
the byte capture and the walker therefore saw three separate reads, and a
guest rewrite during the census reached execution with the admitted length.

Change: with the census, `Runtime::submit_inventory` now acquires every root
once, after the memory-free envelope checks (`submit_envelope`) and before the
scan. The census (`Inventory::scan_admitted`) and the walker consume those
bytes; ordered GPU writes into them are still patched in (`patch_roots`). A
resumed submit keeps its original roots, and a refused envelope reads nothing.
Without the census nothing runs between submit entry and the existing
acquisition in `submit_execute`, so that path is unchanged (the structural
guard in `tests/inventory_disabled.rs` still holds). The byte capture's own
admission copy (`capture.rs`) is still a separate read just before execution;
it is evidence only. Nested IBs, shaders and resources are still read at
their ordered use point, as the CP does.

Real hardware fetches an IB when the CP reaches it, so a title rewriting a
submitted command buffer before it was consumed is a title race there too. The
hardware window is short (microseconds behind an idle ring); ours is the guest
FIFO plus the previous submit's execution time. The runtime cannot acquire
earlier than the kernel publishes the SUBMIT: by `graphics/protocol/SPEC.md`
("Guest acceptance and ordered execution", ADR-019 decision 1) the ioctl's
acceptance is not a snapshot of command contents. So this change removes the
host-side window that turned latency into desynchronised parsing; a rewrite
before the SUBMIT is published is still executed as the guest left it. Closing
that window means copying command roots at kernel acceptance, which is an
ADR-019 decision-1 change and outside this unit.

All roots are owned within the existing per-submit budget
(`Limits::max_dwords`, 4M dwords), so no root is executed from live memory and
no fingerprint fallback is needed.

Test: `root_ib_is_read_once_at_admission_and_a_later_rewrite_is_not_executed`
rewrites the IB storage after its first read, with and without the census. With
the census it fails before the change (BadPacket on the stale tail) and passes
after it; both modes read the IB once and execute the admitted label.

## B. ctx2 submit time 1.8 → 10.8 → 50 ms

The backend logs give `execute_us` per submit and executed draws per submit
(`phase=draw_batch ... draws=N`). Queue time is 1–3 us in every run, so the
time is execution. p50 `execute_us` by executed ctx2 draws:

| run | discovery | 1 draw | 2 | 3 | 4 | 5 | slope per draw |
|---|---|---|---|---|---|---|---|
| ln14 (114d22e0) | off | 1.26 ms | 1.43 | 1.57 | 1.71 | 1.84 | 0.15 ms |
| ln16 | on | 10.8 | 20.2 | 29.3 | 38.8 | 48.3 | 9.4 ms |
| ln17 | on | 11.6 | 21.5 | 31.6 | 41.7 | 51.8 | 10.0 ms |
| ln18 | on | 11.4 | 21.2 | 31.1 | 41.0 | 50.9 | 9.9 ms |

The cost per executed draw is the same in ln16, ln17 and ln18; the step from
10 to 50 ms is the workload. Most ln16 compositor submits had one executed draw
(32 932 of 33 640), while ln17 and ln18 mostly had five (7 899 and 8 030), as ln14
did (13 564). ln16's ctx2 discovery skips (165 `skipped_shader_compile`, 21
`skipped_graphics_exec_read`) are too few to account for the difference, so
the compositor drew a different picture. It is not caused by a change on main.

The cost itself is discovery mode, added with it in `12883a30`:
`DrawEngine::execute_discovery` turns batching off, so every draw takes the
immediate path (synchronous submission and fence wait, and CPU tiling of the
colour target, because `native_textures.gpu_tiling` requires batching), and
the executor then flushes after every draw (`flush_draws("discovery_draw")`),
publishing the faithful target. It resolves each draw before CP state moves on,
so a GPU-reported refusal or run-time shader fault is attributed to its packet
and execution can continue past it. In ln17 and ln18 the compositor used about
598 s of backend time in a run of similar length, which starves the title being
discovered and widens the window in part A.

Without discovery: by the ln14 slope and by diff, no new per-draw sync point
reaches the non-discovery path between `114d22e0` and main (the new ones are
`discovery_draw`, `discovery_refusal`, `blocked_wait` at a yielded memory wait,
and unbatched GS draws). No board run without discovery exists after ln14.
A Celeste live run on main is still needed before calling it settled.

Not changed in this unit. A cheaper discovery would keep the batched draw path
(GPU tiling, one interval), resolve the single pending draw with a flush inside
`execute_discovery` while `discovery_shader_faults` is set, and report the
draw's outcome from the recovery replay: today the replay keeps only refusal
counts and drops the outcome. That changes how every GPU-reported skip
(`retry_resident_feedback`, lane descriptor, non-finite position, partial MRT
export, run-time shader faults) is attributed, and it needs a measurement on the
board. It is a separate task.
