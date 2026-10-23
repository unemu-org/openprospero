# T2 IPMI Step 3 — simple synchronous overload (op-gf6.16)

2026-10-23; `t2/ipmi3`. Implements the plan's
[row 3](t2-ipmi-plan.md#5-proposed-steps-2-8), using only existing console
records and 11.00 userspace READ evidence. No console contact, new console
experiment, retail-kernel access, Beads operation, commit or remote sync.
Architecture/ADRs, shared FreeBSD source, pins and build patches are untouched.

The evidence labels are those of the [plan](t2-ipmi-plan.md#evidence-reproducibility-and-completeness-boundary).
In particular, READ-derived compatibility is not a new RETAIL measurement.

## Implemented behavior and evidence

| Behavior | Evidence and boundary |
|---|---|
| `320.mode=1` delivers `201.kind=0x8041`; `232.mode=1` replies | **RETAIL:** `tests/experiments/s22_ipmi_all.app.expected`: complete two-descriptor 0/1/15/16/17-byte receive/reply windows, separate result `0x2255`, actual lengths equal supplied capacities. Existing replay remains unchanged. |
| `320.mode=0` requires exactly one input and one output descriptor, including empty buffers | **READ:** libSceIpmi I+`0x8d0`, especially `0x926..0x965`, constructs these descriptors/counts and mode zero. The simple receive parser I+`0x2de0`, `0x2e03..0x2e1c`, requires both counts to be one. Other known-mode shapes return **DESIGN EINVAL** before enqueueing. |
| Mode 0 delivers `0x8051`, using the same unpadded framing as mode 1 | **READ:** dispatcher I+`0x1f3c..0x1f54` routes `8051` to the simple parser. I+`0x2e22..0x2e5c`, `0x2e69..0x2f33` identifies session, PID, method, input size/data and the output capacity immediately after the input bytes. This agrees with the complete **RETAIL mode-1** framing, rather than inventing alignment at 16 bytes. The choice to emit `8051` is **READ-derived/DESIGN**, not a captured mode-to-kind measurement. |
| Simple header and receive extent | Session identity u64 at +0, PID u32 +8, method u32 +12, counts u32 +16/+20, input length u32 +24, input bytes +28, output capacity u32 immediately afterward. Written extent is `32 + input_size`; control size includes the reserved output capacity. **READ** parser plus **RETAIL** descriptor framing. Receive tails and reserved output bytes remain untouched. Control+16 returns the receiving server's handler (step-2 READ); no peer pointer is dereferenced. |
| `232.mode=0`, count one, copies the server's own answer and actual size | **READ:** I+`0x3b20..0x3b52` creates one BufferInfo with capacity/actual equal to the answer length and passes mode zero to I+`0x4790`. Client I+`0x97a..0x987` copies actual length to its caller only after transport success. A zero-capacity output still has one descriptor and can receive an empty reply. |
| Transport, operation and method results remain separate | Existing **RETAIL** descriptor success plus **READ** simple wrappers. Transport success writes result32 zero and the server's signed method result separately, including negative results; there is no kernel service-method interpretation. |
| Bounds and insufficient buffers | Existing per-image/domain credits, 1-MiB payload bounds, server scratch envelope and one in-flight sync per connection are retained. **DESIGN/provisional:** insufficient receive or excess response is `EMSGSIZE`, never successful truncation. A failed receive retains the request; an excess/faulting reply remains replyable. A reply with the wrong mode returns provisional `EINVAL`. |
| Retry, interruption, terminate and teardown | Extend the existing **DESIGN** sync classification to `8051` in receive sizing, delivered-EINTR retention, reply lookup and `520` cancellation. Retry requires the same mode and logical wire shape, but fresh local pointers; changing mode cannot consume a retained reply. Completed results remain immutable across copy faults/peer teardown. Queued interruption cancels; owner detach closes incomplete work and releases credits. |
| Waiting | `320` has no timeout field (**READ**). There is no hidden deadline, sleep or method-specific exception. Waiting is interruptible and peer teardown wakes it; the VM launcher bounds and reaps both processes. |

The dispatcher also recognizes low kinds `41` and `51` (existing READ table
in [M3 design](m3-ipmi-design.md#4-library-dispatcher--read-and-the-required-model)).
This implementation continues to emit the existing `8041` for descriptor
calls and emits `8051` for simple calls with reserved inline output storage.
It does not claim measured retail selection criteria for the low kinds.
Async `43/53`, queues and flags remain outside this step and visibly unsupported.
No syscall arity, struct offset or ioctl layout changes; the 622 contract's
comment and header document the added mode. Generated layout assertions stay
unchanged.

## The r41 request is derivable

**VM:** `obj/s24/runs/r41-regmgr/trace.txt:3663..3704` has client 42,
server 39 (`SceNpService`), dispatcher TID 100353 and accepted session 43;
the main-thread `320`, outer size 48, cookie zero returns errno 78. The
trace does not capture method/mode or nested descriptors. See
[r41 E4/E5](t2-diag-r41.md#the-new-abort-an-existing-server-an-accepted-connection-an-unsupported-call-mode).

**READ:** libSceNpCommon C+`0x4df7..0x4e1c` passes method zero, a four-byte
service selector, NULL output and capacity zero through C+`0x3750..0x378b`
to the client's simple virtual slot. NpManager's selector is 11 (r41 E5).
The IPMI wrapper still constructs one input/output descriptor. Thus the
derived delivery is `8051`, counts 1/1, input length 4, output capacity 0,
36 written/required receive bytes. There is no unresolved padding choice
for this shape. Session identity and handler are the values registered by
the original server, never constants supplied by this implementation.

**READ, original server reply:** ShellCore's NpIpc2 server handler table at
H+`0x13afe40` has simple callback slot +`0x38` pointing to H+`0x74a2f0`;
that receiver adjustment enters H+`0x749ee0`. Method zero selects
H+`0x749f44`, checks at least four input bytes, forwards the service selector
to H+`0x748840`, then passes that function's result and an empty answer to
session virtual slot +`0x60` (H+`0x749f59..0x749f8e`). The original session
table I+`0xc308` maps that slot to I+`0x3b20`, the **mode-0** reply wrapper.
Thus the original callback/reply path agrees with the client-derived shape;
the actual service result remains the original handler's responsibility.

These READ findings were checked against the same local userspace modules
identified by the plan's SHA-256 table; pinned export identities come from
`orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`external/ps4libdoc/known-names.json#names` and the existing libSceIpmi
image data. Temporary inspection material remains outside the repository.
No Sony bytes, disassembly or decompiled implementation is included here.

## Provisional and OPEN

C3 remains open: there is **no kept mode-0 console receive/reply capture**;
`s22_ipmi_all` used mode 1. Its one-descriptor 0/1/15/16-byte windows are
missing, and only the tail of its one-descriptor 17-byte case survives.
The complete two-descriptor records do not reconstruct that gap. Step-2
C1/C2 snapshots add no successful simple-sync measurement. No new expected
fixture is invented.

Retail exact-fit/oversize admission, excess-reply errors, short replies,
wrong-mode replies, zero-length pointer validation and delivered-call
EINTR/retry correlation are not established. The conservative policies above
are explicit, shared by both modes and tested as OpenProspero behavior.
One sync per connection, same-dispatcher session binding and step-2 nonzero
connect-config packing retain their existing provisional scope. An abandoned
retained reply can keep the connection busy until destruction. No full T2
compatibility or original-service success is claimed without S24 evidence.

## Tests and validation

Host `tests/orbis/test_ipmi.py` compiles production C with checked copies,
locks/CVs and allocation accounting. Added tests interleave both modes on one
session with lengths 0/1/15/16/17, capacities 0/23, negative method result,
partial actual lengths and complete byte-window/tail comparisons. Other new
tests cover short/faulting receive with exact-fit recovery, excess/wrong-mode/
faulting reply followed by success, client EFAULT with fresh-pointer retry,
mode isolation, malformed counts, unknown modes, delivered EINTR/late reply,
peer death and full credit reclamation. Prior captured descriptor replays
and step-1/2 tests stay in the suite.

Guest `tests/orbis/images/ipmi_step3.c` runs as two independent Orbis
processes. Raw replay checks packing/tails and owner-local callbacks. With
staged firmware, the public variant resolves the original overloads and uses
the original `Server::create`, session factory, `runDispatcher` and reply
overloads; it does not copy a dispatcher implementation. Its dynamic executable
uses the SDK CRT and the original libkernel entry to initialize pthread/TLS
and libc before constructing the server. Both variants mix
simple/descriptor calls on the same session, exercise 0/1/15/16/17-byte input,
empty/nonempty output and a separate `-37` method result. An own `0x30013`
callback computes a 12-byte answer from its delivery count, rather than
replaying the Sony reply. Excess/faulting replies and client EFAULT retry
must preserve exactly-once delivery and permit another method afterward.
The launcher kills/reaps both peers on failure; the oracle requires both
exit codes and every transaction marker. Public firmware absence is a visible
SKIP, not a successful test. Host runner tests verify the oracle fails closed.

Both variants also deliver the exact r41 method-0/four-byte/zero-output shape
to an own callback and check its separate answer. The supervisor must run the
full merge gate with `OP_PS4_FW` and
`ORBIS_KIT_DIR` (for example `tools/check.sh all`) and perform S24. The normal
gate writes shared build state and is intentionally not invoked by this worker.

Validation (HOST/VM, not new retail ABI evidence):

- Focused production-IPMI/guest-runner host suite: **49 passed**. Full Orbis
  host suite: **503 tests passed, four skipped**. Contract tests: **112 passed**.
  `python3 tools/contracts/contracts.py check`: **passed**, 365 syscalls,
  34 structs at the unchanged pins. `git diff --check`: passed, including
  separate no-index whitespace checks of the new files.
- Compiled and relocatable-linked **all 35 module translation units** from
  this worktree using the existing FreeBSD module command/warning flags,
  including `-Werror`; IPMI also compiled with
  `INVARIANTS/INVARIANT_SUPPORT/WITNESS`. Sources/headers in the shared
  FreeBSD tree were read only; all output is in `/private/tmp/ipmi3-kernel`.
- Raw server/client and the new raw/public fixtures built with pinned
  **LLVM 22.1.8**, `-Wall -Wextra -Werror`. The public executable uses the
  existing SDK CRT/import stubs and post-link converter. No Sony binary
  enters the repository.
- **VM:** `IMAGE=/private/tmp/ipmi3-vm/openprospero.raw python3
  tests/orbis/run.py --no-build --no-image --only ipmi --out
  /private/tmp/ipmi3-vm`: **23/23 passed, exit 5** (expected partial pass;
  not the full merge gate). Both new pairs have client/server status zero,
  27 actual server callbacks, 20 mixed-mode matrix replies, r41-shape reply,
  two independently computed status replies, and retained-result/fault
  recovery. Existing step-1/2, signal, teardown and native-rejection cases
  pass. Clean VM shutdown; no reported panic.
- The isolated image cloned an existing kernel/world stage, overlaid the
  complete newly compiled module and current guests/command table, and
  refreshed the worktree's jail/VNET configuration and lifecycle scripts.
  An earlier stage still had `vnet=inherit`: both new IPMI checks passed,
  but the current harness correctly rejected its jail configuration. Earlier
  public fixture trials lacked initialized Sony pthread/libc state; the SDK
  CRT fixes that test prerequisite. One launch interrupted during image
  preparation is excluded. No kernel workaround was introduced for these
  fixture issues.
- An earlier full host run concurrent with image preparation failed the
  unrelated jail-mount timeout-double diagnostic assertion
  (`test_busy_root_and_devfs_have_bounded_failure_with_diagnostics`, DEV_BUSY).
  The subsequent full run passed all 503 tests with the same four skips;
  no unrelated test or lifecycle code was changed.

Final VM artifacts: `/private/tmp/ipmi3-vm/{run-final.log,console.log,results.log,checks.txt,hashes.json}`.
Build/host logs: `/private/tmp/ipmi3-kernel/{compile.log,module.log}`,
`/private/tmp/ipmi3-host-clean.log`, `/private/tmp/ipmi3-contract-tests.log`.

| Artifact | SHA-256 |
|---|---|
| Base kernel | `1b503d3dd93acd14ff3991c6ff7cb100b957e75fc3cc2be66e8e3aa59c1e5fe1` |
| Complete `orbis.ko.full` | `65ccc256d9bca6b33a507aa98fbb4faf0e5b838373499765b8005064cd3c5f13` |
| `ipmi_server` | `2270847a62a1f5fbd46b5b37d7b5f9cf667d071ecdf8681615f84f0f763d6dd2` |
| `ipmi_client` | `e8b5f6a430e5b1020ff091be7f844fa43e2831f6617c9ad1cb5d7567461e6893` |
| `ipmi_step3` | `92ee42c000d3785714786830b6c06391c680c2825244a978ee67e1b6c6bb0e16` |
| `ipmi_step3_public` | `73527097177841437e138c9804eb832fa0fe881f243e6f847a55ecfb94ecea8d` |

## S24 re-run (r42, 2026-10-23)

Run `r42-ipmi3` (supervisor), image from `tmp/integ9` 14e7255: main 5386a68 plus this
branch, `t2/evf-named` and `t2/mbus`, `--pre /SceSysAvControl.elf:3`, wait 60.

- **MEASURED:** ShellCore's synchronous `0x320` requests now succeed (20 of them return 0
  with result32 0, the first at trace line 2855, 8850 ms). The r41 assertion
  `ASSERT(s_serviceClient)` in `np_service_client.cpp` does not occur; NpIdMapper gets past
  its IPC client initialisation.
- **Next failure (MEASURED):** `NpTitleDatVsh::Initialize() failed. ret = 0x80550005`, then
  `Failed to init PsnCore`, then ShellCore aborts on `ASSERT(IsInit())` in
  `npext/thread/mutex.cpp:132`. Diagnosis: docs/research/t2-diag-r42.md.

## Proposed chapter 08 amendment (supervisor review; not applied)

> **Step 3 (op-gf6.16):** synchronous simple mode 0 joins descriptor mode 1.
> Simple mode uses one input/output descriptor even for empty buffers and
> dispatches `8051`; descriptor mode retains measured `8041`. Simple framing
> and public reply behavior are derived from the original 11.00 userspace
> parser/wrappers, not a new console capture. Both modes carry real userspace
> replies, independent signed method results and actual output lengths, share
> bounded copying/credits and interruptible waiting, and retain replies after
> delivered interruption or client copy faults. Insufficient receive/excess
> response `EMSGSIZE`, one in-flight sync and retry matching remain provisional;
> no successful truncation or hidden 320 deadline. C3's console capture gaps
> and original SceNpService/S24 acceptance remain explicit in
> `docs/research/t2-ipmi-step3.md`.
