# ADR-010 — Minimum ruchomych części

Status: przyjęte

## Decyzja

Każda ruchoma część (proces, protokół, format, build) wymaga uzasadnienia. Własne procesy w
userspace to tylko nadzorca (`opsupervisor`) i runtime GPU (`opgpu`).

## Konsekwencje

Przyjęte konsekwencje:

- dynlib w kernelu (ADR-004);
- drzewo plików Sony z jaila i nullfs, bez tłumaczenia ścieżek w kernelu (spike S18);
- DTrace (`systrace_orbis` i sondy SDT) jako jedyny mechanizm tracingu (S17);
- ATF/Kyua z bazy FreeBSD jako framework testów w gościu;
- generator kontraktów w OpenProspero (`tools/contracts`), a nie w OrbAtlas, dopóki nie potrzebuje
  go drugi konsument;
- equeue jako kqueue z filtrami Sony (hipoteza, S03).

Szczegóły, plan B i zasięg każdej decyzji opisuje `docs/architecture/` w repozytorium (mapa ryzyka
w `15-ryzyka.md`), a spiki są w beads (epic `op-5ry`).

## Ponowna ocena

Gdy spike o zasięgu „duży” obali swoją hipotezę.

## Amendments

- 2026-10-21 (owner decision, `op-gf6.24`): the privileges of Sony processes are limited by a FreeBSD
  jail, which this ADR already names as the sandbox mechanism, and not by a MAC hook or per-syscall
  adapters (this replaces D3 of `docs/research/m1-privileged.md`). The kernel refuses to exec a Sony
  image outside a jail; no knob for prison0 (no legitimate case: test runner, SysCore boot under the
  supervisor and manual eboot runs all use the jail). Step 1 adds no moving part: the jail is
  described in `/etc/jail.conf` (`tools/build/jail.conf`) and created by `rc.d/jail`; `opsupervisor`
  takes it over in op-gf6.20. Details: `docs/research/m3-sony-jail.md`.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [README architektury](../architecture/README.md) (zasada nadrzędna, inwentarz ruchomych części),
  [15 Ryzyka i spiki](../architecture/15-ryzyka.md), [09 Grafika](../architecture/09-grafika.md).
- Spike S03 (`op-5ry.7`): [s03-equeue.md](../research/s03-equeue.md).
- Spike S17 (`op-5ry.21`): [s17-systrace-orbis.md](../research/s17-systrace-orbis.md).
- Spike S18 (`op-5ry.22`): otwarty, bez notatki badawczej.
- [ADR-004](ADR-004-kontrakt-dynlib.md).
- `op-gf6.24`: [m3-sony-jail.md](../research/m3-sony-jail.md).
