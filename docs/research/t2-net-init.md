# T2 network initialization — op-mol.5

2026-10-21, implementation on `t2/net-init`. Scope: S24 blocker 3 and the
same 99/113 failures on the title start path. This is initialization support,
not a P2P/network-stack implementation. **READ** means static inspection of
the owner's local decrypted 11.00 modules; **PROVISIONAL** means a policy
requiring console measurement. No Sony bytes or decompiled code are included
(ADR-000). The FreeBSD source checkout was not edited.

## Evidence and argument layouts

Read `system/common/lib/libSceNet.sprx` in
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00` (SHA-256 recorded in S24).
References below are module-relative virtual addresses. Imports were matched
through the module's Sony dynamic symbols/PLT relocations, then the NIDs in
orbdata, rather than inferred from register values alone.

The contract facts remain the pinned
`orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json` stub records:

| Call | libkernel address / import NID | READ kernel arguments |
|---|---|---|
| 99 netcontrol | +0xb90 / `zsTvhCDrOjQ` | `int fd, int op, void *buffer, uint32_t size` |
| 113 socketex | +0xc70 / `pG70GT5yRo4` | `const char *name, int domain, int type, int protocol` |
| 114 socketclose | +0xc90 / `t+rTx5NW+qU` | `int fd` |
| 141 kqueueex | +0xeb0 / `2M+dFM8Wmq4` | `const char *name` |
| 363 kevent | +0x13b0 / `RW-GEfpnsqg` | `int fd, const kevent32 *changes, int nchanges, kevent32 *events, int nevents, const timespec *timeout` |

These stub facts establish the syscall numbers and imports; the following
libSceNet call sites establish the argument layouts and usage. They are not
console measurements of kernel internals or error policy.

* `sceNetInit` +0x7a0: creates six synchronization objects, marks the library
  initialized at +0x8c1, then calls +0xa2a0. That helper initializes a four-byte
  local to zero and calls the network-control wrapper +0x9160 with
  `(-1, 0x14, &local, 4)` at +0xa2d1. Its syscall status is ignored; the word
  is passed through +0xa400 to the userspace PRNG initializer +0x2b380.
  This is a seed query, not a three-argument `(op, buffer, size)` call.
* +0x935..0x948 creates `socketex("SceNetInit", 2, 6, 0)` through +0x71e0;
  +0x7210..0x721c passes all four arguments unchanged to PLT +0x1d8
  (`__sys_socketex`, relocation target +0x387d8).
* After successful creation, +0x955..0x9f0 constructs an input buffer of 36
  bytes: zero at +0..15, sixteen bytes from the library PRNG at +16..31,
  zero at +32..35. +0x9f8..0xa04 issues **54 ioctl** with command
  `0x802450c9`. This encodes a 36-byte input-only ioctl. Its precise P2P
  meaning is **unmeasured**; treating the random portion as P2P seed state
  is an inference from this call sequence.
* +0xa09..0xa0e calls the socket-close wrapper +0x7dd0, which calls PLT
  +0x1c8 (`__sys_socketclose`, target +0x387d0). A failed socket create or
  ioctl takes the cleanup path clearing the init flag at +0xa9a. Therefore
  implementing 113 alone would merely move the same silent failure to 54.
* `sceNetEpollCreate` +0x4740 → +0x7e70 checks the init flag, non-NULL name
  and zero flags. +0x7eaa..0x7ead passes **only the name** to PLT +0x178
  (`__sys_kqueueex`, target +0x387a8). It returns the resulting descriptor.
  No Linux epoll syscall or new event structure crosses the kernel boundary.
* `sceNetEpollControl` +0x4750 → +0x7f30 accepts `(queue, op, socket, event*)`.
  READ ops are 1 add, 2 modify, 3 delete. It queries `SO_TYPE` through 118,
  then deletes/adds native read/write filters via PLT +0x2e8 (`kevent`,
  target +0x38860). Interest bits 1 and 2 select filters -1 and -2; user
  data at event +16 becomes kevent `udata` at +24. Changes have stride 32:
  ident +0 (8), filter +8 (2), flags +10 (2), fflags +12 (4), data +16 (8),
  udata +24 (8). Delete uses `EV_DELETE`; add uses `EV_ADD`.
* `sceNetEpollWait` +0x4760 → +0x4df0 → +0x8450 accepts
  `(queue, events, maxevents, timeout_us)`. +0x84bd..0x84e4 converts a
  nonnegative microsecond timeout to a 16-byte timespec; negative means
  NULL/infinite. +0x8560..0x856e calls 363 with no changes and room for
  twice `maxevents` native events. +0x8587..0x86a9 coalesces read/write
  readiness by socket into 24-byte library events (mask +0, socket +8,
  user data +16). Sony error/abort decoding is library code; the current
  adapter's socket error/EOF fidelity is not established by this work.
* `sceNetEpollDestroy` +0x4770 → +0x8770 calls ordinary **6 close** through
  PLT +0x208 (`_close`, target +0x387f0). `sceNetEpollAbort` +0x4780 →
  +0x8810 calls **101 netabort** with the second argument ORed with
  `0x01000000`; abort is outside the create/init scope and remains missing.

Headers were also read in the local orbsdk installed sysroot:
`build/sysroot/usr/include/orbis/_types/net.h` identifies IPv4 family 2,
stream 1, datagram 2, **datagram P2P 6**, and debug-name maximum length 31.
`orbis/Net.h` still declares the epoll and control functions as untyped
`void` placeholders: those declarations do not establish their ABI.
`sys/socket.h` and `sys/event.h` supply the BSD socket constants and old
kevent layout. The pinned orbsdk ABI layout already underlies the existing
363 contract and adapter; no new claim is made from a placeholder header.

## Implementation and explicit limits

`kernel/sys/compat/sce/sce_net.c` supplies Orbis-only handlers for 99, 113,
114 and 141. All four contracts are **partial**, with guest anchors. Their
numbers/NID facts remain unchanged; the argument evidence above is distinct
from those facts. Generated master, prototypes, sysent, names and systrace
arguments are regenerated normally.

* Ordinary named sockets delegate to `kern_socket`. Copy the name first,
  bounding it to 31 characters plus NUL. Record the copied name, pid, call
  kind and descriptor (negative errno on failure) with
  `sce:::net-create(pid, fd, kind, name)`. Names are diagnostics, not a
  namespace; there is no open-by-name operation. The trace records survive
  close when collected; names are not retained in a separate handle table.
* Type 6 is admitted **only** for `("SceNetInit", AF_INET, 6, 0)` and uses
  a native UDP scratch socket. Other type-6 requests log and return ENOSYS.
  This is a **PROVISIONAL initialization adapter**: P2P virtual ports,
  encapsulation and packet I/O are not implemented or claimed. No new
  network protocol is registered in FreeBSD.
* `netcontrol(-1, 0x14, buffer, 4)` copies out one `arc4random()` word,
  feeding the established userspace seed consumer. Success is zero. The
  four-byte width is READ; randomness source and malformed-size EINVAL are
  provisional. Unknown fd/op combinations log through `sce_unsupported`
  and return ENOSYS without touching the buffer. This does not fabricate
  interface configuration or answer the unrelated ops 1 or 0x102.
* The Orbis 54 dispatcher routes exactly `0x802450c9` to the new handler;
  dmem and other ioctls keep their existing dispatch. Require a datagram
  socket, readable 36-byte buffer and the READ zero-prefix/suffix layout.
  Retain the sixteen bytes in `sce_proc` under its sx lock, lasting until
  image teardown; no seed buffer pointers or extra file references survive
  the call. No partial state update follows a copy fault or unknown layout.
  Success for this retained state is **PROVISIONAL**, logged as such: the
  console's kernel-side effect and whether its scope is image/jail/global
  remain unknown. The handler currently accepts this template on any
  datagram socket, not just the named scratch descriptor. Do not interpret
  this as console parity for P2P networking.
* `socketclose` uses `kern_close`; the descriptor table, close-on-exec,
  process exit and knote cleanup are FreeBSD's. Whether Sony restricts 114
  to socket descriptors remains unmeasured; current policy is ordinary close.
* `kqueueex` copies/traces its name and calls `kern_kqueue`, with the same
  behavior as 362. 363 already converts the Sony 32-byte changes and events
  to/from current FreeBSD kevent and preserves standard socket filters.
  No separate epoll implementation is needed for creation and readiness.
  Names, limits and error precedence beyond the READ happy path remain
  provisional. 97 and native FreeBSD sysent are unchanged.

## Validation and remaining VM work

`tests/orbis/images/net_init.c` is an independently written raw-syscall
guest probe. Runner group `net_init` builds it and requires every named
check and a successful exit. Selectable by `net_init`, `net_init.c`, 99,
113, 114 or 141. It covers four-byte copyout guards, invalid pointers and
sizes, unknown control operations without writes, named TCP/UDP and init
P2P scratch creation, the input-only ioctl and malformed templates,
close/stale descriptors, a named kqueue, timed/empty wait, UDP read
readiness with user data, a 32-byte output guard and deleting interest.
The probe does not execute or substitute for Sony's library.

`tests/orbis/test_net_init.py` executes production handlers with faultable
copy/descriptor/backend doubles: no allocation on name faults, creation
error propagation with diagnostic names, refusing unimplemented P2P,
exact seed copyout, atomic input-state updates and file-reference release.
It also checks runner selection and rejection of truncated guest output.
The dmem host harness supplies the new independent ioctl hook when compiling
its production dispatcher.

Validation in this sandbox:

* `python3 tools/contracts/contracts.py check`: **PASS**, 364 syscalls,
  28 structs, all pinned source checks and generated outputs consistent.
* `cd tests/orbis && python3 -m unittest`: **PASS**, 310 tests, 3 skipped.
  (The initial run exposed the dmem harness missing the new dispatch hook;
  the harness was updated and the full suite rerun.)
* New guest image: compiled and linked with the pinned LLVM 22.1.8 image
  toolchain in a temporary directory.
* `sce_net.c`, `sce_dmem.c`, `orbis_sysent.c` and `orbis_syscalls.c`:
  FreeBSD-target object compilation with `-Werror` and the actual module
  flags/generated headers from the existing build log. Objects went to a
  temporary directory. This is not a kernel link, boot or VM pass.
* Full requested gate was attempted and retried. First returned **3**,
  `check: could not take .../obj/image.lock`, with no lock present afterward.
  On retry the script returned **3**, reporting an existing stale lock
  owned by `63967 Wed Oct 21 18:57:24 2026`, last step group `65998` gone.
  No lock was removed. This sandbox only permits writes in this worktree
  and temporary directories; the shared obj tree is outside those roots.
  A separate temporary-file write probe in that tree confirmed
  `[Errno 1] Operation not permitted`. The VM build therefore also requires
  the owner's environment even after the lock is resolved.

**SysCore passing libSceNet/Http2 is not yet MEASURED.** No S24 image was
rebuilt or run with this kernel. Once the owner has resolved the shared
image lock outside this sandbox, run the full gate:

```sh
OP_PS4_FW=~/src/orbkit-dev/obj/ps4fw-11.00/11.00 \
OP_TITLE_APP=~/src/orbkit-dev/obj/exp-host-t1lib/pkg-stage \
OP_TITLE_REQUIRED=1 tools/check.sh all
```

Then use the S24 driver, which is deliberately outside the gate:

```sh
tests/orbis/syscore_explore.py image --kernel
tests/orbis/syscore_explore.py run --label t2-net-init --wait 60 --workaround kernelsys
```

The checkout already includes the semaphore and rng-pseudo adapters; do
not apply S24's old spike W1/W2 patch. `kernelsys` is the existing S24 W3
driver workaround, not a claimed loader fix. Check the new run for absence
of 99/113 ENOSYS on init, success of 54/141, and for Http2 being followed by
further preloads or SysCore main. These syscall successes alone cannot prove
that every later module start succeeds. The next actual blocker must be
recorded from that run.

## Console questions

1. Query `netcontrol(-1, 0x14, out, 4)` repeatedly; measure status, bytes,
   size/pointer errors, variation and whether it really returns a PRNG seed.
2. Create the named type-6 scratch socket; measure the 36-byte ioctl's
   meaning, state scope, accepted templates, caller permissions, repetition
   and behavior with other socket types. Verify the init path with this
   call failing versus succeeding. This is the largest semantic assumption.
3. Measure null/empty/31/32-character names for 113/141, supported types and
   protocols, descriptor limits and 114 on a non-socket and a stale fd.
4. Exercise Sony epoll add/modify/delete/wait through libSceNet on a real
   TCP/UDP pair: EOF/errors, duplicate interests, timeout/EINTR and
   `netabort`/close wakeups. The basic read/write kevent mapping is READ;
   those edge semantics and abort need further work if a traced start
   path reaches them.
