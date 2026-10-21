# op-c1b.6: who owns p_emuldata at a Sony exec

## Question

`sce_proc_get()` treated any non-NULL `p_emuldata` as its own `sce_proc`, and
`imgact_sce` called it at exec. Can a process that did not run the Sony sysvec
reach a Sony exec with a non-NULL `p_emuldata` it does not own, and how should
the Sony personality decide ownership?

## Evidence (READ, pinned FreeBSD `freebsd-src` 03d26200a)

- `sys/sys/proc.h:763`: `void *p_emuldata; /* (c) Emulator state data. */`.
  It lies after `p_endcopy` (`proc.h:751`), outside both fork ranges.
- `sys/kern/kern_fork.c:443-449`: fork1 copies `p_startcopy..p_endcopy` and
  zeroes `p_startzero..p_endzero`; `p_emuldata` is in neither.
- `sys/kern/kern_proc.c:202-204`: `proc_zone` is `UMA_ZONE_NOFREE`, items are
  reused; `proc_ctor` (`:214`) and `proc_init` (`:268`) never touch
  `p_emuldata`. `proc_init` only runs once per item and fires `process_init`
  (`:280`).
- `sys/kern/kern_exec.c:1256-1309`: `exec_new_vmspace` runs the OLD sysvec's
  `sv_onexec_old` (`:1268`), the `process_exec` eventhandler (`:1272`), then
  the NEW sysvec's `sv_onexec` (`:1309`). `p_sysent` is switched later by the
  image activator itself.
- `sys/compat/linux/linux_emul.c`: the Linux ABI decides by ABI, not by NULL:
  `linux_on_exec` (`:257`) tests `SV_PROC_ABI(p) == SV_ABI_LINUX` (`:273`) for the
  previous image; `linux_common_execve` (`:212-252`) leaves its `pem` in
  `p_emuldata` throughout a Linux-to-other exec and frees it AFTER
  `kern_execve` returns, whatever the field then holds.

So a native process can carry a stale pointer (fresh or reused zone item, the
child of a native parent: our fork handler only acts on Sony parents), and a
Linux process carries live Linux state through the exec.

## Fix

Ownership follows the current sysvec (rule in the lifetime comment of
`kernel/sys/compat/sce/sce_dynlib.h`):

- `sce_proc_exec()` (new, `sce_dynlib.c`) is what `imgact_sce` calls after
  `exec_new_vmspace`, while `p_sysent` is still the previous sysvec. A Sony
  previous image: its state is ours and was detached by `orbis_onexec_old`;
  `sce_proc_free()` runs again (no-op) so nothing can leak. Any other
  FreeBSD-ABI sysvec: the value is nobody's; it is overwritten, never read,
  freed or adopted. A fresh `sce_proc` is installed in both cases.
- `imgact_sce` refuses (ENOEXEC, before anything changes) a Sony exec from a
  non-FreeBSD ABI: Linux would free our `sce_proc` as its `pem` after the
  exec. Changing that needs a FreeBSD change and is out of scope.
- `sce_proc_hold()` returns NULL for any process not on the Sony sysvec;
  `sce_proc_get()` asserts it. `sce_event_post()` checks the sysvec before
  reading the field.
- No `process_init` handler: it would only cover zone items initialised after
  the module loads, and the exec decision already covers every case.

Readers checked in `sys/compat/sce`: all `sce_proc_get` callers are Sony
syscalls or check the sysvec first (blockpool and dmem fileops, `filt_sceattach`,
fork handler); all `sce_proc_hold` callers (dbg, sysctl, authinfo, evf, sema,
ipmi prison hooks) now get the check centrally; `kern.sce.proc_state` compares
the raw pointer only, as a diagnostic.

## Tests

- `tests/orbis/test_emuldata.py` + `tests/orbis/host/emuldata.c` (ASan/UBSan,
  production lifecycle code): native process with a foreign object or garbage
  pointer exec's a Sony image and gets fresh state, the foreign object is
  untouched and not freed; failed exec frees only our state; Sony-to-Sony with
  and without `onexec_old`, with an outside reader holding the old state, frees
  it exactly once; `sce_proc_get` on a native process aborts. The previous
  adopt-if-non-NULL behaviour fails the test (ASan).
- No guest test: a stale or foreign `p_emuldata` cannot be produced on purpose
  in the guest (it depends on zone-item reuse, and the image has no Linux ABI);
  the native-to-Sony exec path itself runs in every guest title launch.

## Review notes (supervisor, 2026-10-21)

- The refusal of a Sony exec from a non-FreeBSD ABI (`ENOEXEC`) is checked only by the order of
  the code in the host test; the gate kernel has no Linux ABI, so no runtime test covers it.
- `exec_errno_native.c` now tests only bit 0 of `kern.sce.proc_state` on the native parent: bit 1
  compares a raw pointer that may hold a stale value on a native process, which would make the
  check flaky. Leaks are still caught through the `sce_dynlib` malloc counters.
