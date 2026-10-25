# T2 compositor request denied — op-mol.75

2026-10-25. **Result: stop without a driver fix.** The immediate missing
contract is CPU-side direct-memory budget transfer and sharing, before GPU
execution. A gc/dce answer or a fabricated completion cannot supply it.

Evidence labels: **MEASURED** = supplied r79 logs or local checks; **READ** =
11.00 userspace instructions/metadata or target source; **INFERRED** = their
correlation. Inputs: `~/src/orbkit-dev/obj/s24/runs/r79/`, decrypted userspace
under `obj/ps4fw-11.00/11.00`, and orbdata's `external/ps4libdoc/known-names.json`
for NIDs. No Sony kernel image was read. Module offsets below are relative.

**READ:** `Sce.PlayStation.Orbis.dll.sprx`, CIL constant
`Sce.PlayStation.Orbis.Sys.ErrorCode.SCE_COMPOSITOR_ERROR_REQUEST_DENIED`
is **0x80d40009**: compositor error space, not a VideoOut/GNM errno.
**MEASURED:** `terminal.txt:2773–2775,4199–4201` names the returning API,
`sceCompositorInitWithProcessOrder(0x00e00000,0x07f00000,0,3)`.
`stdout.txt` is empty. `trace.txt:242096,514828` records subsequent SIGILL
for ShellUI PIDs 1397/1606 (0x575/0x646).

**READ:** libSceComposite export `+0x30c0` sends command 0, with process order,
system size and combined video size, over a Unix stream to `GnmCompositor`
(`+0x3760`, socket/connect/write/read imports). At `+0x31e9` it sends the
request; `+0x31f4` takes the server reply's status, returned at `+0x3237`.
This is not an IPMI compositor RPC. The interleaved IPMI EAGAINs belong to
other service workers. libScePsm's error arm clears r12 at `+0xd653c`, jumps
through `+0xd709f`, then dereferences that null context at `+0xd70b0`.
The terminal reports native SIGSEGV before the final SIGILL; the latter
alone does not identify the original faulting instruction.

**MEASURED:** GnmCompositor fd 8 is `/dev/dmem0` (`trace.txt:5723`). For
each client request the failure pair is identical:

| Trace lines / time | Request / result |
|---|---|
| 242044 / 117.209 s; 514783 / 218.277 s | `0xc0288001` AllocateDirectMemory: EAGAIN (35) |
| 242047 / 117.209 s; 514787 / 218.277 s | **`0xc018800d`: ENOTTY (25)** |

**READ:** GnmCompositor `memory_util.cpp::allocate` (`+0x670`) first tries
2 MiB allocations in `0x2000000000..0x2080000000` (`+0x7c9`), then retries
in `0..0x5000000000` (`+0x835`). Thus the first EAGAIN is recoverable;
raising the 768 MiB pool is not the demonstrated remedy. After allocation,
`+0x860` calls NID **`1v23w7Rnkic`** with `(direct_offset,0x200000,m_budget)`.
Its failure string is **"Transfer Budget failed m_budget=%d ret=%d"**
(`+0x2cf31`), reached through `+0x984`.
libkernel_sys `+0x19280` packages `{u64 offset,u64 length,u32 budget,pad}`
into **24-byte INOUT `0xc018800d`** at `+0x192d9`; ENOTTY becomes 0x80020019.
The export's public name is unresolved in the supplied NID catalogue.

**READ / INFERRED cause:** failure unwinds the allocator, becomes 0x80d40005
at `+0x15bf`, and makes client creation `+0x21d0` fail. The command-0 server
handler calls it at `+0x5115`; a negative result takes `+0x4d87..+0x4d9a`,
which zeroes the 0x10b8-byte reply and returns **REQUEST_DENIED**. The trace
does not capture successful ioctls or socket payloads; the fallback success
and returned payload are inferred from this path and the matching error.

**READ boundary:** the next steps are direct-range protection (deny all,
then allow the client's PID with 0x33), server batch mapping, and a reply
containing shared-region bases and 2 MiB direct-offset lists. The client
maps those lists via `sceKernelBatchMap` (`libSceComposite +0x45f3`). It
needs real shared backing and access/lifetime rules, not merely zero-filled
reply addresses. Current dmem is process-owned, leaves `0xc018800d`
unsupported, refuses foreign-PID protection and protection 0x33, and leaves
batch dmem operations deferred ([dmem design](m3-dmem-design.md)).

The transfer's retail ownership/accounting, authorization and rollback
semantics remain unestablished. Returning success would invent them and
still encounter the sharing/protection boundary. Therefore no safe narrow
boot-contract fix is established. This blocker needs a memory-contract
extension; it is **not evidence that T5 execution is required here**.
EOP/labels/flips remain T5 under the [2026-10-25 amendment](../architecture/09-graphics.md).
GnmCompositor already publishes boot flag 0x4 at `trace.txt:6085`; that CPU
publication does not establish successful later ShellUI client creation.

**MEASURED validation:** Orbis host suite **657 tests, OK (8 skipped)**;
contracts **117 tests, OK**; experiment host suite **78 tests, OK**;
`python3 tools/contracts/contracts.py check` and `git diff --check` pass.
All **49** current Orbis module translation units compile/link against the
existing FreeBSD build headers into `/private/tmp/op-comperr/module`.
Focused offline 8-CPU TCG command:

```sh
IMAGE=/private/tmp/op-comperr/openprospero.qcow2 \
QEMU=/private/tmp/op-comperr/qemu-offline.py \
python3 tests/orbis/run.py --no-build --no-image --out /private/tmp/op-comperr \
  --only gc_boot --only events
```

**11/11 checks, 134 graphics assertions**, exit **5** (successful partial
run), clean shutdown, no panic. This tests the existing boot boundary;
it does not claim original ShellUI initialization succeeds. Logs:
`/private/tmp/comperr-{host,contract-tests,contract-check,experiment-host,build,vm}.log`
and `/private/tmp/op-comperr/{results,console}.log`. The scratch qcow2/UFS
images were removed after shutdown; the shared backing image stayed read-only.
Local note links checked. Only this note changes. No bd, commits,
protected-path edits or S24 execution were performed.

**S24 re-run — supervisor to fill**
