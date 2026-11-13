# 08 — Init, services and IPC

## Purpose

The original Sony init starts in a jail under one supervising process and runs the original services.
Services communicate through their transports, which the kernel handles natively. Open implementations
(M6) replace the services one by one without changing the rest of the system.

## Decisions

- **One supervisor, `opsupervisor`.** It creates the jail and the file tree, becomes a subreaper
  (`procctl(PROC_REAP_ACQUIRE)`), starts Sony's init, collects exit codes and can stop and restart the
  whole tree. It is not PID 1. *(Not built; the T2 boot uses the original mini-syscore instead, ADR-015
  and the "T2 reached" amendment below. The supervisor remains planned for on-demand sessions, op-mol.2.)*
- **The choice of a service implementation is a profile file**, read by the supervisor: for each
  service, "original" or "open". Strongly coupled services are swapped as a group. There is no service
  registry in the kernel and no own bus.
- **The system registry (regmgr) is kernel state, not a service.** Every 11.00 library that reads
  or writes registry entries (libSceRegMgr, Sysmodule, libc, libkernel) issues syscall 532 directly,
  with no IPC (READ, `docs/research/t1-start-stubs.md`), so no original service answers it and no
  open service replaces it. **Amended 2026-10-23 (op-mol.26, owner decision):** the kernel
  answers registry reads from a firmware-pinned, immutable policy, `runtime/policies/regmgr.toml`,
  which the contract generator compiles into `sce_regmgr_policy.h`. The build's firmware is set
  once in `contracts/orbis/firmware.toml`; a policy for another firmware is refused (op-mol.39).
  - The values come from a read-only console survey with the original libSceRegMgr getters
    (628 keys). Nothing comes from the retail kernel (ADR-000, amendment 2026-10-23).
  - **Amendment 2026-10-25 (op-mol.69, `docs/research/t2-regmgr.md`):** the survey covered only
    constant keys; 41 slot-indexed families (4,234 keys) were missing. ShellUI needs
    `COMPANION_01..16` (model, mac_address, reg_date): 48 keys added, models measured empty,
    binaries ASSUMED zero (their bytes are not recorded). Other indexed families are added only
    when the firmware path needs them, each survey approved by the owner; personal families such
    as `USER_01_16` are never surveyed for values.
  - Initial-value reads return the measured initial value, or the measured marker for keys
    without one. Ordinary reads return what a fresh console returns: the initial value, or the
    measured current value for marker keys. One console secret is excluded and the nickname is
    synthetic.
  - Reads by numeric id and the measured NP environment token alias (op `0x1b`) use the
    registry's result-word channel, as measured. Writes and lifecycle operations fail
    explicitly; none fakes success.
  - The table is shared by all jails. There is no daemon and no file I/O. Writable per-jail
    state and persistence are future work.
  - **Amendment 2026-11-13 (op-1y2.13):** system processes may write known keys, and the values persist;
    titles keep the allowlist. See the 2026-11-13 amendment in `07-files-devices.md` and
    `docs/research/rpd-regmgr.md`.

  Evidence, statuses and what stays OPEN: `docs/research/t2-regmgr.md`.
- **Sony IPC on FreeBSD mechanisms.** First we measure the transports: Unix sockets, shared memory,
  named semaphores and event flags, character devices, Sony's own mechanisms (S15 (`op-5ry.19`)).
  Every transport that is a FreeBSD mechanism works without changes; Sony's own mechanisms get an
  implementation in `sys/compat/sce`.
- **IPMI is Sony's own transport through syscall 622 (S22 (`op-5ry.57`), `docs/research/s22-ipmi.md`).**
  One syscall `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)` with about 50 operations:
  servers, clients and sessions as kernel objects with a 32-bit KID, named endpoints, connect, sync
  and async invoke with copying of buffers between processes, message queues, session flags, timeouts
  with `EINTR`. Implementation in `sys/compat/sce` on FreeBSD queues and locks, with no service registry
  beyond what syscall 622 itself requires. Endpoints are exposed by the original processes: among
  others `SceLncService`, `SceUserService`, `SceAppContent`, `SceSaveData`, `SceShellCoreUtil` —
  SceShellCore; `SceSysCoreApp`, `SceMbusIpc` — SceSysCore.
  Measured on PS4 11.00 in a game process (`docs/research/s22-console-results.md`, op-5ry.58):
  `SceLncService` answers `0x30013` with 12 bytes; our own server in a title goes through a full cycle
  create → connect (record 201 `0x1`, session 4, reply 212) → sync invoke (`0x8041`, reply 232)
  → disconnect (`0x3`, 222); 202 wakes the dispatcher (`0xb0`); removing a server with a live
  connection gives `EBUSY`, a connection to a nonexistent name `EAGAIN` after the limit, a stale KID
  `ENOENT`. Async 241 and named opening of flags and semaphores require the next round of measurements.
  **State (step 1, op-gf6.16, `docs/research/m3-ipmi-step1.md`):** `sce_ipmi.c` handles the server and
  the client (create, delete), connect with receipt of 201, session 4 and reply 212, sync invoke 320
  with delivery of 201 and reply 232, disconnect 310/222 and waking 202 (`0xb0`). The namespace is per
  jail tree (jail OSD), data goes copyin → kernel buffer → copyout, one domain lock with a CV.
  Temporary rules, not measured on the console: a request larger than the server's receive buffer is
  dropped before the queue; one sync call per connection; after `EINTR` in a delivered 320, a retry
  waits for the late reply (the server executes the call once); a completed reply belongs to the
  client and closing it does not change that. The other operations return `ENOSYS`. Tests: host
  (`tests/orbis/test_ipmi.py`) and two Orbis processes in the VM (`tests/orbis/test_ipmi_guest.py`).
  **Step 2 (2026-10-22, op-gf6.16, `docs/research/t2-ipmi-plan.md` section 10):** connect
  follows the original library: absent name with a zero timeout gives the measured `ESRCH`, a finite
  timeout `EAGAIN` with the remaining time zeroed, a NULL timeout stays pending (destroying the
  client meanwhile gives the measured `EBUSY`); a published name waits for the server's real 212
  acceptance, never a fabricated one. One connect per client is in flight. The callback identity
  passed to connect, descriptor sync, disconnect and A0 is the receiving server's own receiver
  (READ); the 8/1 session parameters are packed by an explicit ASSUMED layout. S24 (r35–r39): SysCore,
  SceSysAvControl and audiod publish their servers, and ShellCore's App/App2 sessions and the App2
  method succeed once the measured authinfo is in place. Other operations remained `ENOSYS` at that point; steps 3–8 followed (amendments below).
  **Step 3 (2026-10-23, op-gf6.16, `docs/research/t2-ipmi-step3.md`):** synchronous simple mode 0
  joins descriptor mode 1. Simple mode uses one input and one output descriptor, even for empty
  buffers, and dispatches receive kind `8051`; descriptor mode keeps the measured `8041`. The
  simple framing and reply behaviour are READ from the original 11.00 userspace parser and
  wrappers, not from a new console capture. Both modes carry the real userspace reply, a separate
  signed method result and the actual output length, use bounded copies and interruptible waits,
  and keep a reply after a delivered interruption or a client copy fault. `EMSGSIZE` for a short
  receive buffer or an oversized reply, one synchronous request in flight, and retry matching
  are provisional; nothing is truncated into a success and there is no hidden `0x320` deadline.
  S24 r42: ShellCore's `0x320` requests to its own `SceNpService` succeed and NpIdMapper starts.
  **Steps 4 and 6 (2026-10-24, op-gf6.16, `docs/research/t2-ipmi-step46.md`).** Connection event flags (`0x490`/`0x491`/`0x493`) and message queues (`0x252`–`0x254`) follow an owner-approved retail run that used only the payload's own server and clients (steps 1–87 recorded).
  - **Flags:** each connection has its own flag word. Predicates are AND or OR. Modes `0x21`/`0x22` consume the requested bits, while modes `1`/`2` leave them. A missed poll returns EBUSY, and waits are finite.
  - **Queues:** FIFO records of exact size. An empty try-receive returns EAGAIN. A short receive returns EBADMSG and keeps the record. Queue memory is bounded, and disconnect or exit releases flags and queues.
  - **Still ENOSYS (OPEN at step 3; see the later step 5–8 amendments for what was added):** a zero mask, `0x251`, a full queue and queue timeouts, a zero-length message, and `0x492`/`0x255`/`0x456`/`0x457`.
  - **Measured but not emulated:** on retail, the receive call that followed step 87 killed the calling process with exception `0xa002031f`. That case is recorded as MEASURED and is not emulated.
  - **S24 r50:** Mbus and AvSetting `tryGetMsg` failures fall from 17,166 to 3 over 300 s.
  **Diagnostic operations (2026-10-21, op-mol.10, `docs/research/t2-ipmi-op10.md`):** op `0x10` is
  a diagnostic event with the event identifier in `kid` (not an object KID) and an optional 64-byte
  record; SysCore's dispatchers send it right after server create. The kernel accepts size 0 or 64,
  copies the record in, writes result 0 and fires the SDT probe `sce:::ipmi-diag` (pid, kid, size,
  record); it keeps no state and creates no IPMI owner. This counts as traced, not as a silent no-op:
  diagnostic operations are traced, not modelled. The other diagnostic operations (`12d`, `12e`,
  `271`, `372`, `473`) still return `ENOSYS` until a process needs them.
- **Event flags 538–546 (op-gf6.17, partial).** `sce_evf.c` implements private
  Orbis event flags with bounded jail-tree domains, positive 32-bit IDs, one mutex/CV
  and explicit FIFO/priority waiter queues. Create/delete and named open ESRCH for
  attr `0x21` are measured on PS4 11.00; the console run stopped there. Predicates,
  keep-mask clear, clear-on-wait, microsecond timeouts, remaining-time EINTR,
  ECANCELED cancellation and EIDRM deletion wakeups are provisional policies.
  Open returns ESRCH until the publication rule is measured; successful named
  sharing is not claimed. Image detach removes handles and wakes waiters before
  final process-state release; OSD and active references protect jail teardown.
  Host state-machine tests and the guest runner group `evf` cover the implementation.
  Evidence, ABI register layouts, limits and next console questions:
  [m3-evf.md](../research/m3-evf.md).
  **Named open (2026-10-24, op-gf6.30, `docs/research/t2-evf-named.md`).**
  - **Publishing and opening:** attr `0x100` publishes a name. Each open returns a new handle to the same object's bits.
  - **Close and delete:** an opener's close releases its handle and an opener's delete returns EPERM. A creator's close returns EPERM, for private flags too: the creator must delete.
  - **Names:** only two shared names collide (EPERM). Private labels can repeat. An empty private name is accepted, and opening an empty name returns ESRCH. Names are limited to 31 bytes.
  - **Wait and poll results:** EBUSY polls and ETIMEDOUT waits write the current bits. A zero mask gives EINVAL and leaves the result untouched.
  - **SceBootStatusFlags:** the kernel creates it with attr `0x120` and bits 0 before its first userspace open. ShellCore supplies the readiness bits, and the kernel never invents service readiness.

  All of the above was measured on PS4 11.00. ASSUMED: what happens to surviving openers when the creator exits, and the boot object's lifetime.
- **Semaphores 549–556 (op-gf6.18, partial).** `sce_sema.c` uses the event-flag domain, ID,
  lock and lifetime model, with per-image handles over shared objects. Create with attr `1`
  (init 2, max 3), named open ESRCH for that private object and delete are measured on PS4 11.00.
  A census of the 11.00 callers (attrs `0/1/2/0x100/0x101/0x102` only) shows `0x100` on every
  semaphore another module opens by name — SceSysCore opens its own `SceSysCoreProcSpawnSema` —
  so, unlike event flags, open of a `0x100` object returns a new handle in the caller's image
  (READ inference, provisional). Close releases a handle, the last handle or delete ends the
  object; image exit releases its handles. Counts and max, microsecond timeouts with remaining
  time, EINTR, cancel (ECANCELED, −1 = initial count), EACCES for waiters of a deleted object,
  FIFO/priority queues without barging are provisional. Tests: host state machine and the guest
  group `sema` with two Sony processes sharing a semaphore. Evidence, ABI and console questions:
  [t2-sema.md](../research/t2-sema.md).
- **Original services first (owner, 2026-10-20).** The title gets its services from the original
  SceSysCore and SceShellCore, not from replacements, although starting the whole chain is more
  expensive (budgets, authinfo, `/user/data`, `mbus` devices, `sbl_srv`, `authmgr`; S22 §6). Open
  implementations remain the goal of M6, as in "Purpose" above; a temporary replacement only with the
  owner's consent.
- **Start SceSysCore → SceShellCore (S23 (`op-5ry.59`), `docs/research/s23-syscore-boot.md`).**
  SysCore 11.00 on the statically checked path does not require PID 1 (no `getpid()==1` test, no
  `getppid`, `wait4(-1)` works for an ordinary process), so, provisionally, it starts as a child of
  `opsupervisor` *(superseded: the original mini-syscore starts it, ADR-015)*. Before it, a boot state must exist that an earlier init creates on the console: the
  `SceBootStatusFlags` flag, budgets, `/user/data`, authinfo and the process type. SysCore starts
  ShellCore through rfork+exec and waits on kqueue. Auxiliary processes (audiod, compositor, video
  proxy, decid) can be skipped only on a working base, one at a time. The nine-step plan and the
  observations to be confirmed on the console are in the note; the verdict on PID 1 remains to be
  measured.
- **First real SysCore run (S24, `op-mol.3`, `docs/research/s24-syscore-blockers.md`, 2026-10-21).**
  Started in the Sony jail, the original SceSysCore 11.00 never reaches its `main`: it dies in
  libkernel's process start, where Sysmodule preloads about 20 libraries and any failed module
  start is fatal (`0x80020064`, then `ud2`). The plan therefore gains a first stage before the S23
  steps: a system process must finish its libkernel start. In the order hit: sysctl
  `kern.rng_pseudo` (libSceSsl2, `op-mol.4`), Sony semaphores 549–556 (libSceHttp2, `op-gf6.18`),
  libSceNet init through 113 `socketex` / 99 `netcontrol` (`op-mol.5`), and `libkernel_sys.sprx`
  for system processes (`op-mol.6`). Error branches can only be skipped after `main`. The PID 1
  question stayed open then; it is settled by the mini-syscore boot (ADR-015, "T2 reached"). Exploration driver: `tests/orbis/syscore_explore.py` (not part of the gate).
- **Network initialization (op-mol.5, partial).** READ of 11.00 libSceNet identifies
  `socketex(name, domain, type, protocol)` (113), the four-argument
  `netcontrol(fd, op, buffer, size)` (99), `socketclose(fd)` (114), and
  `kqueueex(name)` (141). Sony epoll uses 141 plus the existing 32-byte kevent
  adapter (363), so ordinary socket readiness comes from FreeBSD kqueue.
  `sce_net.c` delegates ordinary named sockets to FreeBSD, answers the init seed
  query `99(-1, 0x14, out, 4)`, and traces copied socket/queue names. Init also
  requires a type-6 P2P scratch socket and ioctl `0x802450c9`: a provisional
  adapter retains its READ seed payload for the image, with no P2P data plane.
  Other type-6 creates and unknown netcontrol operations log and return ENOSYS.
  Guest group `net_init` and host handler tests cover the boundary. Passing
  libSceNet/Http2 in an S24 run remains unverified; evidence, limits and console
  questions: [t2-net-init.md](../research/t2-net-init.md).
- **Secure processor:** services that depend on the SAMU (keys, savedata, licences) get a layer of
  "fake SBL" stubs with an explicit semantics for each operation. A stub does not pretend to succeed
  where the original would return an error, and every use goes to tracing.
- **Permissions:** Sony's policies instead of "everyone has root". The process identity is the
  authinfo: 0x88 bytes, authid at +0, `caps[0..3]` at +0x08, `attrs[0..3]` at +0x28 (S16 (`op-5ry.20`)).
  - **Source in the repository:** a declarative file `runtime/policies/authinfo.toml` with an entry
    per binary (authid, caps, attrs, source `store:…` or `assumed:…`). The kernel sets a process's
    authinfo at `exec` solely from this file; a test compares the file with the store.
  - **Where the values come from:** the SELF header on the console disk gives only the authid and the
    program type (plain text, without decryption); the full authinfo comes only from the console's
    kernel, through syscall 607 (`get_self_auth_info`, during a dump) or 587 (`get_authinfo`, for a
    running service). The current store has none of them, so until the dump tooling changes, the
    entries are explicit assumptions.
  - **State (op-gf6.5, `docs/research/m3-authinfo.md`):** the kernel does not read TOML: `tools/contracts`
    compiles the file to `sce_authinfo_policy.h`, and `contracts.py check` keeps it consistent, also with
    console records (`fixture:`). The binary is recognized by its vnode path relative to the jail root
    (a walk along the vnode to `pr_root`), so the policy is as reliable as `/system`, which is read-only
    and watched by the supervisor (`op-gf6.20`). An unknown binary gets the measured title profile
    (authid 0, `caps[0]` bit 61, type 0); system processes have explicit assumptions. 587 and 610 have
    console pid conventions (587: 0 = me, −1 = `ESRCH`; 610: −1 = me, 0 = `ENOSYS`); 607 stays `ENOSYS`
    until the ABI is determined; a title that reads `machdep.idps` gets SIGSYS, as on the console.
  - **612 flag word (op-mol.8, `docs/research/t2-proc-type-flags.md`):** an entry may also set
    `proc_type_flags`, the 32-bit word 612 `get_proc_type_info` returns at +0xc; the default
    (title) profile has none. libSceSysmodule chooses its start preload from it: with flags 0
    SysCore gets the title list (Np\*, Http2) and dies in NpManager's start; with `0x20` it gets
    a 13-library system list and reaches its `main` (MEASURED in the VM). The value is chosen by
    experiment, not read from Sony code or a console, so it is an `assumed:` entry.
  - **Amendment 2026-10-25 (op-mol.59, `docs/research/t2-shellui-authinfo.md`):** the walk starts
    from the backing vnode (`VOP_GETLOWVNODE`) and ends at the backing vnode of `pr_root`, so a
    firmware application started through its nullfs `app0` view and inner chroot is still recognized
    by its real path. ShellUI is matched as `/system_ex/app/NPXS20001/eboot.bin` with its MEASURED
    retail 587 identity and 610 type 2, which selects `libkernel_sys`. The 587 words after +0x40 are
    not part of the policy; the fixture redacts the nonzero ones. `/system_ex` needs the same
    protection as `/system`.
  - **What the kernel must answer:** 587, 607, 610 (`sceKernelGetProcessType`), 612, the sysctl
    `kern.proc.appinfo` (MIB {1,14,35,pid}, 0x48 B) and `machdep.idps`. The libraries check mainly bits
    62, 61 and 60 in `caps[0]` and the range of the authid; e.g. libkernel with bit 62 gives threads a
    default stack of 2 MiB.

- **Amendment 2026-10-26, T2 reached (op-mol closed).** In S24 the original mini-syscore mounts the
  retail-like storage (ADR-015) and starts SceSysCore, which starts SceShellCore and the services;
  SceLncService and the other endpoints answer over IPMI, and ShellUI runs its event loop for the
  whole 300-second window with the opgpu no-draw executor (`docs/research/t2-shellui-heartbeat.md`,
  r103). Remaining service gaps (syscalls 573, 615, 616, 627, 638, 671; RegMgr writes; signal return;
  HMD control ioctls; cold-start heartbeat delays) are tracked under T3 (op-hdt) or the quality epic
  (op-c1b), not as T2 blockers.
- **Amendment 2026-10-27 (op-hdt.1, `docs/research/t3-system-error-dialog.md`).** RegMgr's
  read-only readiness query 532/0x11 (`sceRegMgrIsInitOK`) returns the availability of the compiled
  immutable registry policy in its result word (zero = ready; the exact retail value is unmeasured).
  While it answered NOTSUPPORTED (`0x800d0219`), the original ShellUI's BootManager opened the
  "A serious error has occurred in the system software" dialog; with the answer, S24 reaches the
  firmware's first-boot `controller_setup` page. No registry writes or persistence are simulated.

## Elements

| Element | Location |
|---|---|
| `opsupervisor` | not built (planned, op-mol.2); boot: `tools/build/jail.conf`, `orbis-jail.sh`, `retail-storage-guest.sh` + original `mini-syscore.elf` |
| Service profile | not built (planned with the supervisor) |
| Sony's own IPC mechanisms | `kernel/sys/compat/sce/sce_ipmi.c`, `sce_evf.c`, `sce_sema.c`, `sce_namedobj.c`, `sce_regmgr.c` |
| Fake SBL | `sys/compat/prospero/sbl` or a userspace service (decision after S15) |
| Open services (M6) | `services/<name>` (future) |

## Interfaces

- Supervisor ↔ system: jail, nullfs, procctl, kqueue.
- Open service ↔ clients: exactly the protocol that the original uses, confirmed by a differential
  test against the console.

## What we do not do

- We do not take over PID 1 until the start sequence is stable.
- We do not normalise different transports into one protocol. The diagnostic layer normalises only
  the events in tracing.
- We do not implement a service based only on function names.

## Unknowns

- ~~IPC transports and the service start order: S15 (`op-5ry.19`).~~ Closed (IPMI steps 1–8, T2).
- ~~authinfo: S16 (`op-5ry.20`).~~ Closed (op-gf6.5, `runtime/policies`).
- PS5 harness for observing services: S14 (`op-5ry.18`).

## Sources

- Technical plan v3, M4.3–M4.7, M6.

**Amendment 2026-10-25 (op-gf6.16, `docs/research/t2-ipmi-step57.md`):** IPMI step 5 (asynchronous
invoke `241/242/243/444` with notification and retained results) and the blocking receive of step 6
(`251`, interruptible, with deadlines) are implemented; event-flag waits accept mode `0x12` and infinite
waits; a server that deletes a session while a disconnect reply is pending lets the reply complete,
and dead sessions are reclaimed.

**Amendment 2026-10-26 (op-gf6.16 steps 7 and 8, `docs/research/t2-ipmi-step7.md`):** lifecycle results
(peer death, EINTR, pending disconnect, same-name restart) follow 17 cases measured on retail with the
experiment's own objects. Where retail ends the server process (an acknowledgement after the client
died, a receive during a pending disconnect), our kernel ends it too (owner decision 2026-10-25),
with Sony's diagnostic and SIGABRT in place of exception 0xa0020320. Several clients, sessions and
dispatchers per server are supported.

**Amendment 2026-10-29 (op-hdt.8, `docs/research/s27-netcheck.md`):** the network callback socket
(`AF_INET`, type 12, protocol 241) that libSceNet's `sceNetEventCallbackCreate` opens is a
personality-admitted FreeBSD protocol switch with native socket buffers, descriptor and kqueue lifetime
and no data plane; protocol 0 keeps its measured `EPROTOTYPE`. Controls `0x20000003`, `0x10000002` and
`0x20000005` register, query and acknowledge a callback with the sourced 8- and 32-byte envelopes;
ifnet link/admin and IPv4 address hooks drive readiness. New arrivals survive acknowledgement, a
snapshot exists only after a successful query copyout, and a socket cannot change its index. Without
these sockets ShellCore's `SceNetCtlInet` worker exits at boot and NetCtl Disconnect never completes.
Callback sockets keep a Khelp OSD reference until after `sofree`'s last protocol access, and driver
detach closes ioctl admission and drains active entries, so an idle module unloads and a busy one
returns `EBUSY`; a one-second dispatch grace for rejected native attaches is ASSUMED. No service
response or DHCP result is fabricated; unsourced bit assignments and retention policy are ASSUMED in
the contracts.

**Amendment 2026-10-30 (op-hdt.8, `docs/research/s27-after-eula.md`):** syscall 622 operation `0x464`
answers a server's question about the peer of an IPMI client session with a four-byte classification
derived from the client image identity the transport retained at connect (ownership checked; no
caller-supplied identity). Original UserService's CreateUser (method `0x30002`) needs it; without it
first-boot setup ends in CE-32901-5 (`SCE_USER_SERVICE_ERROR_INTERNAL`). The 0/1 mapping from default
and listed profiles is ASSUMED pending a retail measurement and is distinct from budget type and preload
flags. Users, persistence, agreement state and login stay with the original UserService. Also on this
date: an empty network-callback query no longer pins a zero snapshot (the original libSceNet does not
acknowledge empty results), which had hidden NetCtl's Disconnect completion. Live S24 2026-10-30: the
original first-boot setup completes with "Your PS4 is Ready".

**Amendment 2026-10-30 (op-hdt.8, `docs/research/s27-home.md`): async IPMI and the path to the home
screen.** An async response may carry a method other than its request's (READ: ShellUI recovery sends
`0x150007` and retrieves `0x150008`; DbPreparation `0x160009`/`0x16000a`). Responses correlate by the
caller's connection and context and keep their own method for retrieval; dispatcher acknowledgement
stays tied to the request method. Async receive controls carry the server KID that libSceIpmi forwards
to `0x444`. A slot is reclaimed only after both result consumption and acknowledgement. Three call forms
reached in S24 are now served: an event-flag wait with a NULL output pointer skips the snapshot copy
(libSceSystemService startup workers; a non-NULL bad pointer still faults and restores consumed bits);
receive with a zero u32 at block +24 polls, delivering queued records or `EAGAIN` (libSceIpmi dispatch
mode 2; it traps on any other error); the pointer of disconnect `0x310` is an output, not a timeout.
**RegMgr (owner decision 2026-10-30):** syscall 532 keeps a bounded in-memory current-value overlay for
`SYSTEM_initialize` and six playback-language integers, one per top-level Sony jail tree and shared by
its sandboxes; initial values stay immutable and there is no persistence (op-hdt.9). User-slot keys
(`0x07800100 + (slot << 16)`) still return an error: the fresh-user default is unsourced. Live S24
2026-10-30 (home6): DB recovery completes, the original setup again reaches "Your PS4 is Ready", and
after Start Now ShellUI loads TopMenu; AutoLogin finds no user and LoginMgr posts SelectUser, where
ShellUI stalls (next step: user creation).

**Amendment 2026-10-30 (op-hdt.10, `docs/research/s27-user.md`, retail experiments
`tests/experiments/s27_regmgr_user_initval.expected`, `s27_regmgr_user_template.expected`,
`s27_ipmi_output_extent.expected`):** RegMgr carries the measured USER template for 16 slots
(216 fields; integer, string and binary initial values MEASURED through the original getters and
raw 532), and the bounded in-memory overlay holds their per-slot current values. Initial values
stay immutable; a field whose initial value is the marker has no current value until UserService
writes it; unknown ids still return `PRM_REGID`. With it the original UserService creates the first
user (live S24 user1, 2026-10-30). An IPMI connect reply that is nonnegative is the server's client
index, not a rejection (AvSetting answers 0-15). MEASURED on retail with own endpoints: the kernel
copies the server's full actual output length into the client's output for zero, negative and
positive method results, as ours does. Open (op-hdt.11): after login setup the original ShellUI's
`checkExternalHdd` passes a 32-byte list with capacity 64, the original AutoMounter answers 64 bytes
and the copy overwrites ShellUI's stack canary and saved registers; why retail survives this is not
yet established.

**Amendment 2026-10-30 (op-hdt.11, `docs/research/s27-home2.md`, retail experiment
`tests/experiments/s27_ipmi_output_extent.expected`): sync IPMI output buffers are in/out.**
MEASURED on retail with own endpoints: the request delivered to the server carries, after the packed
message, a reserved output area holding the CLIENT's current output-buffer contents (out0 at
payload+52 for 16 input bytes, then out1); its size is part of the announced control size, and a
reply whose descriptors point at that area without writing it returns the client's own bytes.
The kernel snapshots the output buffers at submit (bounded by the existing capacity limits and the
already charged reply storage; a copy fault fails the submit with the usual rollback) and delivers
them there. This resolves the open item above: ShellUI's `checkExternalHdd` passes a 32-byte list
with capacity 64, and the original AutoMounter writes only the count when no device is present, so
the 64-byte reply returns ShellUI's own stack bytes on retail; with stale server bytes it smashed
the canary in the VM. Live S24 2026-10-30 (home2e): after "Your PS4 is Ready" and Start Now the
original ShellUI shows the login screen and then the home screen with User1, and ShellCore runs its
media-enable sequence (InitializeExternalHddManager) as on retail.

**Amendment 2026-10-31 (op-hdt.23, `docs/research/s28-ipmi-concurrent.md`): sync IPMI calls from several
threads.** A second sync call on a connection waits interruptibly for the connection's single execution
slot instead of failing with EBUSY; waiters are not limited by `sync_count`; a retained request resumes
only for the same thread lifetime (TID reuse cannot take it); teardown wakes waiters with an error; a
disconnect with a pending sync call still returns EBUSY (measured). ShellUI's libScePsm owner refresh
after the Mbus owner change needs this, otherwise the pad stays unowned and the home screen drops every
press. The waiting model is ASSUMED (proper-path op-hdt.24). **Launch path (op-hdt.26, ADR-014
amendment):** our kit title `TMPS10070` installed under `/system_ex/app` is launched through the original
`sceLncUtilLaunchApp` -> LNC -> BGFT -> SysCore createApp/processSpawn; it runs in its sandbox, opens
UserService, the pad and VideoOut and reacts to pad input (live S24 kick3). The development requester is
`lnc_kick`; T3 acceptance stays the home-screen tile press (op-hdt.28).

**Amendment 2026-11-01 (op-hdt.32, `docs/research/s28-title-services.md`): a server session may
send before the connect answer.** SceUserService in ShellCore sends a new client's login
notifications from its connect callback (`trySendMsg`, 0x254), before the dispatcher answers the
connect with 0x212 (READ); the kernel used to refuse every queue operation on an unestablished
connection, so the title's login-user list stayed empty. A server session may now enqueue (0x253,
0x254) while its own connection has a delivered, unanswered connect request; every other operation
and every client operation still needs an established connection, and queue limits and charging are
unchanged. The client sees the messages after its connect returns. Exact retail visibility during
the callback is ASSUMED. Live S24 svc5: the kit title's `sceUserServiceGetLoginUserIdList` returns the
logged-in user.
