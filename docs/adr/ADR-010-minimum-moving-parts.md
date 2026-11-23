# ADR-010 — Minimum of moving parts

Status: accepted

## Decision

Every moving part (process, protocol, format, build) requires a justification. Our own processes in userspace are only the supervisor (`opsupervisor`) and the GPU runtime (`opgpu`).

## Consequences

Accepted consequences:

- dynlib in the kernel (ADR-004);
- the Sony file tree from a jail and nullfs, without path translation in the kernel (spike S18);
- DTrace (`systrace_orbis` and SDT probes) as the only tracing mechanism (S17);
- ATF/Kyua from the FreeBSD base as the test framework in the guest;
- the contract generator in OpenProspero (`tools/contracts`), not in OrbAtlas, until a second consumer needs it;
- equeue as kqueue with Sony filters (hypothesis, S03).

Details, plan B and the scope of each decision are described in `docs/architecture/` in the repository (risk map in `15-risks.md`), and the spikes are in beads (epic `op-5ry`).

## Re-evaluation

When a spike of „large” scope overturns its hypothesis.

## Amendments

- 2026-10-21 (owner decision, `op-5xv.5` closed): ATF/Kyua is dropped as a target, superseding
  the guest test framework consequence above. The host runner `tests/orbis/run.py` and guest test
  programs reporting through COM2 remain the test setup (chapter 12).

- 2026-10-21 (owner decision, `op-gf6.24`): the privileges of Sony processes are limited by a FreeBSD
  jail, which this ADR already names as the sandbox mechanism, and not by a MAC hook or per-syscall
  adapters (this replaces D3 of `docs/research/m1-privileged.md`). The kernel refuses to exec a Sony
  image outside a jail; no knob for prison0 (no legitimate case: test runner, SysCore boot under the
  supervisor and manual eboot runs all use the jail). Step 1 adds no moving part: the jail is
  described in `/etc/jail.conf` (`tools/build/jail.conf`) and created by `rc.d/jail`; `opsupervisor`
  takes it over in op-gf6.20. Details: `docs/research/m3-sony-jail.md`.

- 2026-11-23 (owner decision D3, `op-hdt.7`, `docs/research/t8-host-input.md`): host input
  reaches the guest over the existing opgpu device and connection, not over a new one. Input
  revision 1 of the opgpu protocol is feature-negotiated on queue 1; queue 0 keeps graphics.
  Independent queue workers and a sleeping guest producer deliver input while a draw blocks.
  The producer binds the exact jail named `sony` and calls `sce_hid_pad_set`; the original
  services keep handles, users and routing. A bounded acknowledged FIFO keeps admitted button
  edges, and a missing reply releases input to neutral. No daemon, socket or device is added.
  virtio-input was rejected: it adds another VM device and input contract and still needs a
  bridge to the Sony HID producer and an exact-jail binding.

## Sources

- OpenProspero — technical plan v3 (the maintainer's private planning document), section „Architectural decisions”.
- [Architecture README](../architecture/README.md) (overriding principle, inventory of moving parts),
  [15 Risks and spikes](../architecture/15-risks.md), [09 Graphics](../architecture/09-graphics.md).
- Spike S03 (`op-5ry.7`): [s03-equeue.md](../research/s03-equeue.md).
- Spike S17 (`op-5ry.21`): [s17-systrace-orbis.md](../research/s17-systrace-orbis.md).
- Spike S18 (`op-5ry.22`): open, without a research note.
- [ADR-004](ADR-004-dynlib-contract.md).
- `op-gf6.24`: [m3-sony-jail.md](../research/m3-sony-jail.md).

## Amendments

- **2026-10-26, status of `opsupervisor` (facts after ADR-015 and T2).** `opsupervisor` has not been
  built. The Sony stack starts the way the console starts it: prison0 prepares the jail
  (`tools/build/jail.conf`, `orbis-jail.sh`) and the retail-named partitions
  (`retail-storage-guest.sh`, ADR-015), then runs the original `mini-syscore.elf`, which mounts the
  partitions and starts SysCore, which starts ShellCore and the services. This boot needs no own
  process. Starting and stopping a Sony session on demand (op-mol.2) is the remaining reason for a
  supervisor; it stays the only other own process this ADR admits, to be justified when that work
  starts. Spikes now live under the target epics (CLAUDE.md), not under the closed `op-5ry`; S18 is
  closed (answered by ADR-015).
