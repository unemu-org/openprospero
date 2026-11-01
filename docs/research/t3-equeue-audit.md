# T3 equeue audit (op-hdt.54)

2026-11-01. Scope: S03 title-context GPU registrations and libkernel/user-event
behavior applicable to titles. No new console or VM measurements were taken.

**READ:** Rechecked the audit row against `s03_equeue_user.c`,
`s03_equeue_gpu.c`, `s03_common.h` and their saved records, rather than deriving
answers from the audit. Also read `s03-equeue.md`, the S03 context discussion in
`s54-experiment-host.md`, `console-2026-10-19.md`, `harden-personality.md`, the
S03 limits in `t5-nodraw-executor.md`, chapter 06 and the production adapter.
The probe helpers use zero-timeout raw kevent calls for registrations; an
error is an event (`rc=1`, carry clear), not a syscall errno.

**MEASURED (saved retail records, PS4 11.00):**

| Record and lines | Result | Guest assertion in `tests/orbis/images/events.c` |
|---|---|---|
| `s03_equeue_user.expected:13-21` (U2) | user 7 persists; edge 8 clears; flags 0/0x20, fflags/data 0, trigger udata | exact user/edge fields and second wait |
| `s03_equeue_user.expected:22-27` (U3) | same ident 1 for timer -7 and hrtimer -15; flags 0x20/0x30, fflags 0, udata 0x71/0x72 | periodic timer and one-shot hrtimer, exact fields and positive expiration counts |
| `s03_equeue_user.expected:28-29` (U4) | -30/ident 3: EV_ERROR, data EINVAL (22), fflags 0 | exact error event |
| `s03_equeue_user.expected:30-31` (U4) | -12/ident 3: pending user 7, no error event | register while user 7 is pending; assert that exact user event |
| `s03_equeue_user.expected:32-33` (U5) | -13/ident 0: EV_ERROR, data EBADF (9), fflags 0 | exact error event |
| `s03_equeue_gpu.app.expected:4-5` (G1/G2) | kqueue succeeds; -14/0x40 registration returns no event | separate queue, identical registration including data/udata |
| `s03_equeue_gpu.app.expected:6-9` (G3) | -13/flip and vblank port 0: EV_ERROR, data EINVAL, fflags 0 | both exact error events, including udata |
| `s03_equeue_gpu.app.expected:10-11` (G4) | -13/0x7fff000000000000: EV_ERROR, data EBADF, fflags 0 | exact error event, including udata |
| `s03_equeue_gpu.app.expected:12-17` (G5/G6/close) | -20 and -23 accepted; three 200 ms waits return 0; close succeeds | both registrations, all three waits, close |

U1/U6's kqueue plus named-object lifecycle already has guest coverage in
`tests/orbis/images/namedobj.c`; fd/object numbers are process allocations.
U3's periodic `data=7` counts expirations before observation, so its literal
value and the joint return of three ready events are scheduling-dependent.
The guest checks the timer fields/count semantics without requiring that timing.

**READ (implementation):** Error copyout now preserves native fflags rather
than copying errno into it. Display attach rejects only the measured idents
above; G4 reaches attach before the folding-range rejection, without admitting
an unrepresentable knote. Other folded-ident guards remain in place. The -12
registration gets a separate folded identity and no posting source. Host tests
exercise production copyin, translation, attach and copyout with sanitizers;
the native kqueue boundary and pending-user selection are guest assertions.

**ASSUMED / remaining divergences:** `s03_equeue_gpu.expected:5-6` (G2) is a
GoldHEN-daemon result (`data=0xffffffff804c0005`), not a title result. It stays
reference-only: no behavior change to reproduce it. That record's G3
(`:7-8`) also accepts port 0, unlike the title record; the VM follows the title
answer. These contexts cannot be combined into one retail contract.
Other ports/types, registration after opening VideoOut, actual GPU/display
completion payloads, nonzero error fflags and subsequent -12 behavior are not
settled by S03. Existing behavior for other display idents and synthetic posts
is retained. The synthetic flip test uses port 1; DCE's unmatched-port check
uses port 2. Neither is presented as measured retail registration behavior.
The dormant -12 subscription models only the observed admission/no-error
result; it does not establish a real notification source or lifecycle contract.
