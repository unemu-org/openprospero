# S03: equeue and events on PS4 11.00

Spike `op-5ry.7`. Date: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
branch `spike/s03` from `6c4bf29`.

Markers:

- **MEASURED**: counted in orbdata / the ATL-88 summary, or a recorded run (VM, console);
- **READ**: read in the local disassembly of the 11.00 libraries or in the FreeBSD sources;
- **ASSUMED**: a conclusion that has not been checked.

Sources: `libkernel.sprx`, `libSceGnmDriver.sprx`, `libSceVideoOut.sprx` and eight other libraries from
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`. I made the disassembly locally, as in
S01 and S04. Addresses are virtual addresses of the given library and serve only as references. There
is no Sony code or bytes here, only a description of behavior. ATL-88 summary, stage 1:
`~/src/orbkit-dev/obj/atl88-summary` (orbdata `e003052`).

## Summary

**Equeue is kqueue.** Every equeue function in libkernel is `kqueue` (362) or `kevent` (363)
with the 32-byte `struct kevent` of FreeBSD 11. In addition come `namedobj_create`/`namedobj_delete`
(557/558) for the queue name, and an ordinary `close` (READ, MEASURED in ATL-88). The GPU and VideoOut
libraries also register events with plain `kevent`. There is no registration ioctl, and `ident` is not
a device descriptor (READ). The kernel finds a process's events by filter and `ident`.

**Sony's filters can be added only from `sys/compat`, and only through one workaround.**

- Sony uses the numbers −13, −14 and −15. In FreeBSD 12+ these are `EVFILT_EMPTY`, `EVFILT_JAIL`
  and `EVFILT_JAILDESC`.
- Sony also uses −20 and −23. These are outside the static table `sysfilt_ops[EVFILT_SYSCOUNT = 15]`
  in `kern_event.c`.
- `kqueue_add_filteropts()` accepts only −1…−15 and only free slots.
- The prototype therefore:
  - translates the filters in the `kevent` copy path of the personality (`kern_kevent` with its own `kevent_copyops`);
  - directs all filters raised by the kernel to one filter in the only free slot
    of FreeBSD 15: `EVFILT_SENDFILE` (−12), which nobody registers;
  - maps −15 to `EVFILT_TIMER` in nanoseconds.
- There are no changes in `kern_event.c`. A cleaner alternative is a hook in `kern_event.c`: a larger
  table, or a filter table per `sysentvec`. This is the point for ADR-011 (point 6).

**The prototype works in the VM:** `tests/orbis/run.py` gives **34/34** (32 existing and 2 new;
MEASURED). The `events` image passes 28 checks.

## 1. Equeue functions of libkernel (READ, numbers MEASURED in ATL-88)

`SceKernelEqueue` is a u64: the low 32 bits are the kqueue fd, the high bits are the id of the named
object (0x1ac00).

| Export | Address | Syscalls | What it does |
|---|---|---|---|
| `sceKernelCreateEqueue(eq*, name)` | 0x1ac00 | 362, 557 | `kqueue()`, then `namedobj_create(name, fd, 0x107)`. On error `close`. `name == NULL` → 0x80020016 |
| `sceKernelDeleteEqueue(eq)` | 0x1ac90 | 558, 6 | `namedobj_delete(eq >> 32, 0x107)`, then `close(fd)`. ESRCH from 558 → 0x80020009 |
| `sceKernelWaitEqueue(eq, ev, num, out*, timo*)` | 0x1acf0 | 363 (ATL-88: none, point 7) | `kevent(fd, NULL, 0, ev, num, ts)`. `timo` in µs, NULL = no limit. EINTR retries with the remaining time (`clock_gettime(15)`). 0 events → 0x8002003C (ETIMEDOUT). `num <= 0` → 0x80020016 |
| `sceKernelAdd/Delete*Event` | 0x1af10–0x1b9da | 363 | one change, no output list, no timeout |
| `sceKernelGetEvent{Id,Filter,Fflags,Data,UserData}` | 0x1aba0–0x1abf0 | — | `kevent` fields: +0, +8 (s16), +0xc, +0x10, +0x18 |
| `sceKernelGetEventError` | 0x1abe0 | — | **reads `fflags`**, not `data`, and converts to the code 0x8002xxxx |

Errors: errno → `0x80020000 + errno` (all wrappers).

### Changes that libkernel builds

`flags`: 0x1 `EV_ADD`, 0x2 `EV_DELETE`, 0x10 `EV_ONESHOT`, 0x20 `EV_CLEAR` (the same values as
in FreeBSD).

| Export | ident | filter | flags | fflags | data | udata |
|---|---|---|---|---|---|---|
| `AddUserEvent(eq, id)` | id | −11 `EVFILT_USER` | `ADD` | 0 | 0 | 0 |
| `AddUserEventEdge(eq, id)` | id | −11 | `ADD\|CLEAR` | 0 | 0 | 0 |
| `TriggerUserEvent(eq, id, udata)` | id | −11 | 0 | `NOTE_TRIGGER` 0x01000000 | 0 | udata |
| `DeleteUserEvent` | id | −11 | `DELETE` | 0 | 0 | 0 |
| `AddTimerEvent(eq, id, usec, udata)` | id | −7 `EVFILT_TIMER` | `ADD` | 0 (ms) | usec / 1000 | udata |
| `AddHRTimerEvent(eq, id, ts*, udata)` | id | **−15** | `ADD\|ONESHOT` | 0 | **pointer** to a `bintime` built on the stack from a `timespec` (nsec × 2^64/10^9) | udata |
| `AddReadEvent(eq, fd, lowat, udata)` | fd | −1 | `ADD` | `lowat != 0` (`NOTE_LOWAT`) | lowat | udata |
| `AddWriteEvent` | fd | −2 | as above | | | |
| `AddFileEvent(eq, fd, watch, udata)` | fd | −4 `EVFILT_VNODE` | `ADD` | watch | 0 | udata |
| `AddGpuExceptionEvent(eq, udata)` | 0 | **−20** | `ADD` | 0 | 0 | udata |
| `AddCpumodeEvent(eq, id, udata)` | id | **−23** | `ADD\|ONESHOT` | 0 | 0 | udata |

The second copy of `AddGpuExceptionEvent` (0x1b700) first checks `sceKernelGetAppInfo` (bit 0, otherwise
0x8002004E).

## 2. Sony filters in the libraries (READ)

I searched the places where `kevent` is called in the 11 libraries that import it. I counted the constants
`filter | flags << 16` before each call (`kevscan.py` in the scratchpad):

| Library | Filters |
|---|---|
| libSceGnmDriver | −14 (2 places) |
| libSceVideoOut | −13 (14 places) |
| libSceNet, libSceBluetoothHid, libSceCamera, libSceHmd | −1, −2, −11 (FreeBSD) |
| libSceCompanionHttpd | −7 |
| libSceMbus, libSceVrTracker | constant not visible (filter from a register) |

**−14, GPU (`sceGnmAddEqEvent` 0x2280, libSceGnmDriver):** `ident = id`, `data = id`,
`flags = EV_ADD`, `udata`. The id is the GNM event number (e.g. EOP). `sceGnmGetEqEventType` returns
`data`, and `sceGnmGetEqTimeStamp` returns `data >> 16`. The kernel therefore returns in `data` a timestamp
in bits 63:16 and the type below it (ASSUMED, experiment E2).

**−13, display (libSceVideoOut):**

- `ident` comes from the port, not from the user. The event type is in bits 63:48, the port
  number in 47:40.
- Types: 0x6 flip (`AddFlipEvent` 0xc6c0), 0x7 vblank, 0x51 set mode, 0x59 pre-vblank start,
  0x60, 0x58 display position (0x2ed0).
- `sceVideoOutGetEventId` maps type 6 → 0 and type 7 → 1; the rest goes through a table.
- `GetEventCount` = bits 15:12 of `data`.
- `GetEventData` = `data >> 16`, signed for flip (this is `flipArg`).
- `udata` comes from the user.
- The port must have the −13 filter stored at +0x48, otherwise 0x802900FF.

**Conclusion:** neither GNM nor VideoOut gives the kernel a descriptor of `/dev/gc` or `/dev/dce`.
The kernel must find events by (process, filter, `ident`):

- `gc` raises −14 with the event id on an EOP interrupt;
- `dce` raises −13 with (type, port) on flip/vblank.

That is why the prototype keeps these knotes in a per-process list (`sce_proc.events`). The kernel may
validate `ident` at registration (e.g. a port that the process did not open; E2 G4).

## 3. Limits of FreeBSD stable/15 (READ, `sys/kern/kern_event.c`, `sys/sys/event.h`)

- `EVFILT_SYSCOUNT` = 15. The table `sysfilt_ops[15]` is static. Occupied: −1…−11, −13
  `EMPTY`, −14 `JAIL`, −15 `JAILDESC`. −3 `AIO` and −10 `LIO` are registered by `vfs_aio.c`. **−12
  `SENDFILE` has `null_filtops` and nobody registers it.**
- `kqueue_add_filteropts(filt, ops)`:
  - accepts only −1…−15;
  - refuses when the slot has ops other than `null_filtops`;
  - −20 and −23 cannot be registered.
- `kevent_copyops` (`k_copyin`/`k_copyout`) receives every change and every event before
  `kqueue_register` and after `kqueue_scan`. `ext[4]` in `struct kevent` passes from the change to the knote
  and back. The 32-byte layout has no `ext`, so the personality can use it.
- When an existing knote is modified, `udata` is overwritten unless `EV_KEEPUDATA` is set
  (1906–1907). `sceKernelTriggerUserEvent` therefore carries udata natively.
- `sv_onexit` runs before `fdescfree` (kern_exit.c 434 vs 449). The process's knote list is therefore
  cleared (`knlist_clear`) before its kqueues close. Knotes get `KN_DETACHED`
  and leave without `f_detach`.

## 4. Prototype (`kernel/sys/compat/sce/sce_event.c`)

| File | Change |
|---|---|
| `compat/orbis/syscalls.master` | 6 `close`, 362 `kqueue` (NOPROTO), 363 `orbis_kevent` (STD); tables regenerated by `tools/build/sysent.sh` |
| `compat/sce/sce_event.{c,h}` | copy path for 363 with translation, filter in slot −12, `sce_event_post()`, test sysctl |
| `compat/sce/sce_dynlib.{c,h}` | `struct knlist events` in `sce_proc` (init, `knlist_clear` + `destroy` on exit/exec) |
| `modules/orbis/Makefile` | `sce_event.c` |
| `contracts/orbis/syscalls.toml` | records 6, 362, 363 |
| `tests/orbis/images/events.c`, `run.py`, `build.py` | VM test and systrace probe |

Translation of changes (`sce_kevent_in`):

- **−1…−11:** no change. User events are a plain `EVFILT_USER`.
- **−13, −14, −20, −23:**
  - the filter changes to −12, which is ours;
  - `ident` becomes `ident ^ (~filter << 56)`, so the same `ident` under two Sony filters gives two knotes;
  - `ext[0]` = magic | Sony filter, `ext[1]` = Sony `ident`.
- **−15:**
  - the filter changes to `EVFILT_TIMER` with `NOTE_NSECONDS`;
  - `data` is the `bintime` copied from the pointer and converted to ns;
  - `ident` folded as above, so it does not collide with −7 having the same id;
  - `ext` as above.
- **−12, unknown and positive:** filter `SHRT_MIN`. `kqueue_register` gives `EINVAL`, and the error event
  shows the Sony filter.
- **Output (`sce_kevent_copyout`):** the filter and `ident` come back from `ext`. On `EV_ERROR` the errno also goes
  to `fflags`, because `sceKernelGetEventError` reads `fflags` (ASSUMED, E1 U4).

Our filter (`sce_filtops`):

- `attach` accepts only processes with `sce_exec_sysvec` and only changes with the magic. A native
  process with −12 gets `EINVAL`.
- It forces `EV_CLEAR` (ASSUMED, E2 G6).
- `f_event(hint)` compares the filter and `ident` with `ext` and sets `data`.
- `f_touch(EVENT_PROCESS)` clears the state after delivery.
- `sce_event_post(p, filter, ident, data)` is the KPI for `gc`/`dce`: `KNOTE` over the process list.
- `debug.sce_event_post` (sysctl, only for a Sony process, on itself) is the stand-in for `gc`/`dce`
  in the test.

Registration: `SYSINIT` calls `kqueue_add_filteropts(EVFILT_SENDFILE, …)`. If the slot is taken,
it prints a line in dmesg, and the device filters return `EINVAL`.

### Result in the VM

`tests/orbis/run.py` (QEMU TCG): **34/34** (MEASURED). The existing checks, including S04 and S07,
pass unchanged. There are two new ones:

- "S03 events: equeue on kqueue, Sony filters translated": the `events` image, 28 checks in one
  Sony process:
  - level and edge events with `udata` from the trigger;
  - `EVFILT_TIMER` and −15 with the same id, both come back with their own filter;
  - −14 and −13 raised by `debug.sce_event_post`, with the same `ident` under two filters
    as two knotes;
  - clearing after delivery;
  - ENOENT for an `ident` without registration;
  - −30 and −12 as `EV_ERROR`/`EINVAL` with the Sony filter and errno in `fflags`;
  - `EV_DELETE`;
  - kqueue `close` with knotes;
  - process exit with a knote on a second queue (no panic).
- "systrace: 363 kevent": `syscall:orbis:orbis_kevent:return` shows `= 1 errno 0`.

## 5. Console experiments (`tests/experiments/`, expected results empty)

They build with the ps4-abi rules (`build_payload` from `tests/orbis/build.py`; MEASURED: 12 888
and 11 496 B, without relocations and without writable bytes). These are console-only experiments.

- `s03_common.h`: raw `kevent` with the 32-byte layout and the event printout.
- `s03_equeue_user.c` (E1), through the libkernel exports:
  - U1: `CreateEqueue` handle;
  - U2: level and edge event, `udata` from the trigger;
  - U3: `TimerEvent` and `HRTimerEvent` with the same id;
  - U4: where the errno ends up (filter −30, −12);
  - U5: −13 with `ident` 0 (Sony's meaning or `EVFILT_EMPTY`);
  - U6: `DeleteEqueue`.
- `s03_equeue_gpu.c` (E2), raw `kevent` as GNM and VideoOut do:
  - G2: −14 id 0x40;
  - G3: −13 flip and vblank for port 0;
  - G4: −13 with an unknown type (does the kernel validate `ident`);
  - G5: −20 and −23;
  - G6: three waits of 200 ms with raw events. Vblank should arrive, and EOP and flip
    only when the host process renders. They will show the `data` layout and the clearing.

Order: E1, then E2.

## 6. Conflicts with the architecture and ADR-011

1. **ADR-011, decision needed.** Sony's filters cannot be added to `kern_event.c` from outside under
   their numbers. The prototype gets around this without changes to the tree, through the free slot −12
   and translation in 363. Costs:
   - one FreeBSD slot (`EVFILT_SENDFILE`) is taken by the personality;
   - `ident` is folded (XOR of the top byte). A collision is possible only for idents
     that differ exactly in that byte (ASSUMED: it does not occur in known uses).
   The alternative is a patch in `tools/build/patches/`: a larger `EVFILT_SYSCOUNT`, with room for
   −20/−23, or a hook "ABI filters" in `sysentvec`. I propose keeping the workaround until M3 and returning to
   this when Prospero arrives.
2. **Chapter 06**, "Event queues (equeue) are kqueue": hypothesis confirmed. Proposed refinement: "equeue =
   kqueue + `namedobj` (557/558); Sony filters −13 (display), −14 (graphics), −15 (HR timer), −20 (GPU
   exception), −23 (cpumode) are translated by the personality's 363; −13…−15 collide with FreeBSD 12+".
3. **Chapter 06, table `sce_event.c`:** to add `namedobj_create`/`delete` (557/558) as a condition of
   `sceKernelCreateEqueue`. Without them the equeue is not created (libkernel closes the kqueue).
4. **Chapter 09:** GPU and flip events do not go through `/dev/gc`/`/dev/dce`. They are registered by
   `kevent` with (filter, `ident`), and `gc`/`dce` must raise them through `sce_event_post()` for the process.
   The GPU protocol does not change: `LABEL` with `int_sel` (op-bmr.25) is enough for `gc` to know
   when to raise −14.

## 7. Open questions

1. Layout of `data` for −14 (type and timestamp) and −13 (counter in 15:12, what in 11:0) (E2).
2. Do the −13/−14 events clear after delivery (E2 G6).
3. Does Sony carry the errno into `fflags` (E1 U4).
4. Does the kernel validate `ident` for −13 (the process's port) (E2 G4).
5. ATL-88 does not assign 363 to `sceKernelWaitEqueue` (a loop with `clock_gettime`; MEASURED: the
   syscall list is empty) nor to `sceGnmAddEqEvent`/`sceVideoOut*Event` (PLT). This is a note for op-5ry.41.
6. `__sys_kqueueex` (141) exists in libkernel (0xeb0), but equeue does not use it. libSceNet uses it
   (import `kqueueex`). When do we need it (M3+)?

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run.py`. New checks: "S03 events" and "systrace: 363 kevent".

## Time

About 3 hours against a limit of 3 days.
