# T3 audit: which retail console results the VM reproduces

2026-11-01, epic op-hdt. T3 is done when "the host app gets real answers from the original
services and every console experiment gives the console's result in the VM". The first half
holds since op-hdt.32 (`s28-title-services.md`). This note audits the second half over all 91
retail records in `tests/experiments/*.expected`. **READ** = repository code and notes, by a
workflow of seven reading agents and one critic that re-checked a sample (four corrections, none
changing a status class). Private run logs are not cited.

## Classes

| Class | Records | Meaning |
|---|---:|---|
| compared-exact | 4 | the gate runs the experiment in the VM and compares its log with the record |
| compared-by-assertion | 48 | a VM guest test asserts the measured values |
| obsolete | 8 | empty or superseded placeholder (`s22_*.expected` beside an `.app.expected`) |
| known-divergence | 16 | the VM differs on purpose or by an open decision, recorded in a doc or bead |
| host-only | 3 | only host unit tests use the values |
| not-covered | 12 | nothing reproduces the record in the VM |

Two records were not classified by the reading agents (`s22_ipmi_lnc.expected`,
`t2_hdmi_get_dp_state.expected`); both sit beside classified siblings (the `.app` LNC record and
the unplugged HDMI records) and follow them.

## Gaps the VM can close without an owner decision

| Record(s) | Gap | Smallest step |
|---|---|---|
| `s22_ipmi.app`, `s22_ipmi_err_size.app` | the getter 0x467 returning the client's user data, and client create with outer size 23, are never asserted | two checks in `tests/orbis/images/ipmi_client.c` |
| `s03_equeue_user`, `s03_equeue_gpu.app`, `s03_equeue_gpu` | the VM sets `fflags` on the -30 error event and errors -12 where retail does not; G3 is accepted and G4 gives `EINVAL` where retail gives `EINVAL`/`EBADF`; none recorded | align `sce_event.c` with the records and assert them |
| `m2_s07_mincore`, `m2_s07_file_offset` | no Orbis `mincore` (78) adapter (16 KiB pages); file mmap at offsets never exercised in the guest | adapter plus the two payloads in the `pages` group |
| `s27_authinfo_daemons`, `m3_authinfo.app` (A2) | daemon paths never read through 587/610 in the guest; titles get `EPERM` from 607 where retail gives `ENOENT` for system paths | stage `authinfo.c` at daemon paths; measure or decide the 607 namespace rule |
| `dynlib_list` | 649 indexes 3, 4, 7 and 660 differ | establish their meaning (READ) and answer them |
| `t2_syscore_threads`, `s01_dce_probe` | probable differences (kern.proc nodes 17/24; DCE port ownership across processes) neither verified nor recorded | run the probes in S24 and record or fix |
| `t2_shellcore_libs` | the firmware module listing is never checked | compare in a step that stages `OP_PS4_FW` |
| `m2_unresolved.app` | chapter 04 still describes the sentinel policy that the 2026-10-23 amendment replaced | doc fix |

## Gaps that need the T5 GPU executor

`s01_gc_submit.app` (labels written by submits, the asynchronous fault of an unmapped IB),
`s01_gc_probe.app` (INFO16, queues 0 and 7, SubmitDone). The VM's `gc` device is deliberately an
inert boot contract until T5 (chapter 09).

## Records the VM cannot or deliberately does not reproduce (owner decision)

| Record(s) | Why |
|---|---|
| `m1_privileged`, `s01_gc_probe`, `s01_gc_submit`, `s01_dce_probe` (payload half), `s03_equeue_gpu` (G2), `t2_proc_type_info`, `t2_cpusets`, `dynlib_list` (module set) | taken inside GoldHEN's elevated payload daemon, a context that has no VM analogue |
| `t2_hdmi_get_*` (connected) | the VM is headless with an unplugged display (owner decision) |
| `t2_cpuid` | the gate CPU model is EPYC-Rome (chapter 13); the BC-250 runs CPUID natively |
| `m2_unresolved.app` | unresolved imports use a PLT continuation instead of the retail marker (chapter 04 amendment) |
| `m1_privileged.app` | withheld calls are `ENOSYS` instead of `EPERM` until op-gf6.26 |
| `m1_clocks` (id 20, 235), `s02_budget`, `s02_dmem` (wrapper details) | open design items (op-s98.12, budget charging slice) |
| `s06_umtx_ctx` | empty record; the repaired probe needs a console run |

## Proposal

T3's "every console experiment" should read: every retail record taken in a title or service
context that the VM models, minus the records listed in the last table, which stay as reference
measurements. With that reading, T3 closes when the first table is done; the T5 rows move to
op-xe1.

**Owner decision 2026-11-01:** accepted. The T3 epic (op-hdt) now reads "every retail console
record taken in a title or service context that the VM models"; the closable gaps are beads
op-hdt.52 to op-hdt.58, and the T5 records move to op-xe1.
