# T8: guest early return for GC submits and ordinary flips (op-1y2.15.12)

Date: 2026-11-12. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md), decision 1 and
its 2026-11-12 amendment. Chapter: [09 amendment 2026-11-12](../architecture/09-graphics.md).
Protocol: `graphics/protocol/SPEC.md` (v1 acceptance, order and lifetime amendment).

## Question

After C0 the guest driver could keep several transfers outstanding, but each title ioctl still
waited for its own host execution. Celeste updates its game state in fixed timesteps. When a
frame takes longer, the next frame catches up with more updates (op-1y2.15.11, MEASURED): the
guest gap is about 0.53 times the previous frame period plus 1.9 ms. As a result the frame took
about 2.1 times the backend's critical path.

Does the frame rate change if the guest kernel returns to the title as soon as it owns the
request?

## Change

- **Admission.** A GC submit or an ordinary flip returns when the kernel's per-context FIFO owns
  the request: validated metadata, bounded capacity, and memory, image and token authority.
- **Worker.** A sleepable worker per context executes the FIFO in order. It publishes the
  request's fixed MAP plan, then runs the synchronous C0 SUBMIT until the terminal response.
- **Flips.** A submit-associated flip continues through POLICY, FLIP and the real FLIP_DONE.
- **Wire and backend.** The wire protocol stays v1 and the backend is unchanged.
- **Fault model.** VM changes, exec, exit and close drain accepted work before authority goes
  away. A fault found after the ioctl returned poisons the image, and later submits on it fail
  with EIO.

Implementation went through slices A-D and five review and fix rounds. Rounds 4 and 5 were
written by a Claude worker after the OpenAI content filter stopped the Codex worker twice.

## Results (MEASURED)

All runs: Mac, arm64 guest under HVF, x86jit 979ba53, 16 GiB, `OPGPU_PROFILE_SYNC=1`.

| Run | Guest kernel | Backend | fps |
|---|---|---|---|
| r107 | before early return | step (d), pre-E1 | 4.43 |
| r109 | early return, round 0 | same | 8.51 |
| r111 | early return, round 1 | same | 8.1-8.7 for 210 s, then 2-3 (foreign Rust builds on the host) |
| r114 | early return, round 2 | same | 8.1-8.3 in windows without foreign builds |
| r115 | early return, round 2 | step (d) as merged | 9.15 |
| r116 | early return, round 2 | step (d) + debt round 1 | 10.78 |

After early return the title's submits arrive back to back: guest think time 0.09 ms, backend
busy 89 % of the time. The frame is now backend-bound.

## Qualification

- **Host suites.** Admission, scanout, events, DCE and GC host tests pass, including real-pthread
  concurrency harnesses under ThreadSanitizer and ASan. A real-DCE regression covers the round-4
  display lifetime fix, with a negative control.
- **Full Mac gate.** PASS on the merge candidate.
- **`run_nodraw.py --lifetime-tests` (threaded and poll).** The nodraw modules are now built with
  CTF like the gate's, so the S24 full-trace compile check passes.
- **`gc_exec` fixtures.** The fixtures now expect asynchronous fault delivery:
  - a race between unmap and submit runs in a disposable child;
  - any late EOP after the replacement page exists fails the test.

## Review debt (closed 2026-11-12)

op-1y2.15.18: a copying fork could deadlock against graphics locks held across the fork gate.
FreeBSD single-threads a copying fork with SINGLE_BOUNDARY only when the process group is being
signalled at the same time. Two cycles were reachable:

- graphics sx: a submitter reacquiring it behind an RFMEM peer that held it while waiting for
  the gate;
- an image control reservation: a DCE bind held it across the gate wait, while the last close of
  an inherited DCE file in another process waited for it.

The fix (371f567d): no graphics ioctl sleeps on the gate while holding graphics resources.
Callers unwind, `graphics_ioctl()` waits for the gate once, holding only the file reference, and
the syscall restarts. A host harness models FreeBSD's single-threading. Its negative controls
deadlock on the old sources.
