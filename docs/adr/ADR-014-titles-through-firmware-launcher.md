# ADR-014 — Titles start only through the original firmware

Status: accepted (owner decision 2026-10-23)

## Context

T1 (`op-4h1`) ran the experiment host title directly in the jail `sony` with `jexec`, without SysCore, ShellCore or any other service. That proved the loader, the syscalls and the jail. It is also the path `tests/orbis/title_guest.py` uses in the gate.

A retail console never starts a title that way. ShellCore and SysCore launch it through their application manager. By then the title's environment has been shaped by a running system:

- a large set of preloaded system libraries;
- live service endpoints (IPMI servers such as `SceNpMgrIpc`);
- the identity and sandbox the launcher gives it.

op-mol.42 showed the cost of ignoring this (`docs/research/t2-dynlib-startup.md`, `docs/research/t2-np-alloc.md`). The same calibration title, run directly in our VM, found the NP global heap already destroyed at `main`; on the retail console, with ShellCore running, the heap was alive. The VM-only run measured our missing system, not the title's behaviour. Treating such results as evidence about titles means working on two unknowns at once: the system the title expects, and the title itself.

## Decision

1. **Titles start only through the original firmware.** The supported way to run a title is the retail one: SysCore and ShellCore boot (T2, `op-mol`) and their launcher starts the title (T3, `op-hdt`). OpenProspero does not build a second, service-less title environment that imitates what the firmware provides.
2. **Direct `jexec` of a title is a kernel test tool only.** The T1 harness (`title_guest.py`, `np_startup_guest.py` and similar fixtures) stays in the gate to test the loader, syscalls and jail. It is not a reference for title behaviour.
3. **Service-less title runs are not evidence of retail behaviour.** A difference between such a run and a retail title run is not a bug to fix in the personality unless the same difference appears on the firmware path. Research notes label these runs as such.
4. **Running titles without the full firmware is deferred.** It is reconsidered only after the official path (firmware boot plus launcher start of a title) works, and then as a separate decision with its own ADR.

## Consequences

- T3 is reached through the firmware launcher. T3's acceptance (the host app gets real answers from the original services) is measured on that path.
- Work on a title-facing difference starts by reproducing it on the firmware path. op-mol.42 continues on ShellCore's own start, which is part of the firmware, and not on the service-less title.
- Every title experiment in the VM needs a firmware boot, so it costs more VM time than a T1 run. The T1 harness remains the fast check for kernel changes.
- Earlier VM/retail loader differences found with service-less titles stay recorded as findings. Examples are the auto-loading of an app-local `DT_NEEDED` module and the 659 list contents. Each one is fixed only if it matters on the firmware path or is a plain kernel ABI defect measured on retail.

## Re-evaluation

When the firmware path starts a title (T3), or when a use case needs titles without the firmware.

## Sources

- `docs/research/t2-dynlib-startup.md` (own-title calibration, VM and retail runs, 2026-10-23).
- `docs/research/t2-np-alloc.md` (op-mol.42).
- Target epics `op-4h1` (T1), `op-mol` (T2), `op-hdt` (T3).

## Amendments

- **2026-10-31, a development launch requester (owner decision, op-hdt.26).** Pad navigation of the
  original home screen under TCG is slow and drops or overshoots steps, so the S24 development loop
  may ask the firmware launcher to start a title through a small helper (`lnc_kick`, built with the
  orbis-porting-kit) that the harness runs inside the Sony jail at a chosen time. The helper only
  calls the original `sceLncUtilLaunchApp` through libSceLncUtil's IPC to ShellCore; LNC, SysCore,
  budgets, sandbox mounts and exec stay the unchanged firmware path, and the title's own behaviour is
  measured there. Only the requester differs from ShellUI. If ShellCore requires a system caller, the
  helper's identity is a documented development profile in the authinfo policy (ASSUMED, never a
  copied retail identity). T3 acceptance remains a title started from its home-screen tile by pad
  input; the helper is not evidence for that step (proper-path bead).

