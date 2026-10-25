# T2: Sony kevent filter -19 (op-mol.74)

**READ** = decrypted 11.00 userspace code/data or local FreeBSD source;
**OBSERVED** = existing VM evidence, not retail; **ASSUMED** = headless policy.
Only userspace firmware was inspected; no Sony kernel image or new S24 run.

## Caller semantics and corrected fields

**READ:** `SceSysAvControl.elf`, SHA-256
`dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7`,
loads the 32-byte constants at VA `0x48cec0`/`0x48cee0` into the five-change
batch at `0x403322..0x4033cd`:

| ident | filter | flags | fflags | data | udata |
|---|---:|---:|---:|---:|---:|
| 1 | -19 | ADD (1) | 0 | 16 | 123 |
| 1 | USER (-11) | ADD\|CLEAR (33) | 0 | 77 | 88 |
| UMD helper = 4 | READ (-1) | ADD | 0 | 0 | 0 |
| UMD helper = 3 | READ (-1) | ADD | 0 | 0 | 0 |
| mbus fd | READ (-1) | ADD | 0 | 0 | 0 |

This corrects the shifted fflags/data/udata columns and consumer description
in [the earlier Events section](t2-av-control.md#events-and-the-observed-stop).
At `0x406d18..0x406d6a`, the -19 case reads **data** (event +16), tests bit
48, and compares `data >> 49` with a saved u16 at `0x4c45b0`. Bit 48 set or
a changed high value invokes `0x407550`; the high value is then saved
(`0x406f0d..0x406f20`). Calling that value a generation counter is an
**ASSUMED** interpretation. Fflags is not this payload. The constant at
`0x48cf20`, used at `0x406e73`, disables the same subscription (flags 8),
retaining data=16/udata=123. The filter's official name, source, selector
meaning and retail initial-delivery policy remain unresolved.

## Evidence and implementation boundary

**OBSERVED r79:** `~/src/orbkit-dev/obj/s24/runs/r79/trace.txt:246` reports
EINVAL for the five-change call. `final.txt:347,366` shows the real UMD
socket fd 4 with 108 unread bytes and the polling thread in kqread.
**READ:** FreeBSD `kqueue_kevent()` stops a failing no-eventlist change
batch; rejecting its first entry prevents those later READ registrations.
The direct-launch fd collision in the earlier note does not describe r79.

**OBSERVED r67:** stdout logs “wait for hdmi event” after experimental idle
-19 admission. That direct/prelaunch setup lacked the original supervisor's
UMD socket handoff. It does not establish that rejecting -19 is correct or
that an initial -19 notification is required. This supersedes the earlier
recommendation to retain EINVAL; successful supervised startup remains unproven.

**ASSUMED implementation:** admit -19 as a non-fd Sony subscription through
the existing private knote filter, preserve its ident/udata, and apply the
existing clear-after-delivery policy. Reject nonzero top-byte idents to avoid
fold collisions. Registration alone produces no notification. No synthetic
HDMI, DISPLAY or boot-status transition is generated. There is no production
-19 poster; the existing process-local debug hook exercises payload delivery.
Unknown filters and native ABI access retain their existing refusals.

Host tests execute production translation/knote operations. The guest tests
the five-entry shape with real socketpairs and mbus, 108-byte readiness,
USER coexistence, idle polls, explicit payload/udata delivery, disable/enable,
clear/delete and invalid-ident errors. These establish adapter behavior,
not retail notification semantics or a UMD message implementation.

Harness evidence now ends before cleanup signals: DTrace is stopped before
logs are emitted; teardown follows the observation sections. The launch
supervisor and clients are stopped before any client is killed, avoiding
restart/EOF effects. Cleanup retries are bounded, drains are retained, and
missing/failed cleanup prevents a successful driver status. Host tests cover
normal cleanup, child restart ordering and an unkillable client.

## S24 re-run (r80, 2026-10-25)

Run `obj/s24/runs/r80` (mini-syscore boot). MEASURED: AvSetting's five-entry batch registers; SysAvControl
reads its UMD socket and answers SysCore's events (no "Timeout detected ... AV control server" any more);
ShellUI's PSM initialisation takes 642 ms instead of ~56 s; no process dumps core. AvSetting still logs
"wait for hdmi event" once and continues. ShellUI now stops at `sceCompositorInitWithProcessOrder()`
0x80d40009 (op-mol.75).
