# ADR-011 — Haki i łatki poza naszym kodem

Status: przyjęte

## Decyzja

Zmiany w drzewie FreeBSD poza `sys/compat` są dozwolone tylko jako nazwane haki z tego rejestru.
Każdy hak ma uzasadnienie, łatkę w `tools/build/patches/`, test i nie zawiera nazw OpenProspero,
żeby dało się go zaproponować upstreamowi.

## Rejestr

| Hak | Plik | Powód | Stan |
|---|---|---|---|
| `SYSTRACE_ABI_HEADER` | `sys/cddl/dev/systrace/systrace.c` (+20 linii) | Provider DTrace dla ABI spoza drzewa; zależność od natywnego `systrace` (S17) | przyjęty; do zgłoszenia upstream |
| Łatka hosta `mktables` | `lib/libsysdecode/mktables` | Build z macOS (S08); nie zmienia wyniku | przyjęta; do zgłoszenia upstream |
| Łatka QEMU kick | `tools/qemu/patches/vhost-user-kick-pipe.patch` (QEMU hw/virtio/vhost-user.c, 3 linie) | vhost-user na macOS: notifier kick to pipe, zapis do końca odczytu daje EBADF (S09); tylko build na Macu | przyjęta; poprawka gotowa do zgłoszenia upstream |
| Slot kqueue −12 (zależność bez łatki) | sys/compat/sce/sce_event.c (kqueue_add_filteropts) | Filtry Sony −13/−14/−15/−20/−23 w wolnym slocie EVFILT_SENDFILE ze złożeniem filtra w górny bajt identu, różnowartościowym dzięki walidacji (S03, op-5xv.6); działa, dopóki stable/15 nie używa slotu | przyjęty 2026-10-18; hak w kern_event.c tylko gdy Prospero potrzebuje więcej filtrów |

## Konsekwencje

Strona 16 KiB nie potrzebuje haka (S07). Kandydatka: typy pamięci w `vm` (S02).

## Ponowna ocena

Przy każdym nowym haku i przy każdym rebase na kolejne wydanie 15.x.

## Poprawki

- 2026-10-18: łatki FreeBSD są w `tools/build/patches/`, łatki QEMU w `tools/qemu/patches/` (wersje do zgłoszenia w `upstream/`). Łatka `vhost-user-base-reconnect.patch` jest opcjonalna (`QEMU_EXTRA`, op-5ry.34), nie wchodzi do domyślnego buildu i nie jest hakiem tego rejestru.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- Łatki FreeBSD: [`tools/build/patches/`](../../tools/build/patches/); łatki QEMU: [`tools/qemu/patches/`](../../tools/qemu/patches/).
- Rozdziały, które powołują się na ten ADR: [02 Kernel bazowy](../architecture/02-kernel.md),
  [06 Procesy, wątki, sygnały, zdarzenia](../architecture/06-procesy-watki.md),
  [09 Grafika](../architecture/09-grafika.md), [10 Diagnostyka i tracing](../architecture/10-diagnostyka.md),
  [13 Środowiska, build i repozytorium](../architecture/13-srodowiska-build.md),
  [15 Ryzyka i spiki](../architecture/15-ryzyka.md).
- Spike S02 (`op-5ry.6`): [s02-direct-memory.md](../research/s02-direct-memory.md).
- Spike S03 (`op-5ry.7`): [s03-equeue.md](../research/s03-equeue.md); utwardzenie `op-5xv.6`:
  [harden-personality.md](../research/harden-personality.md).
- Spike S07 (`op-5ry.11`): [s07-pages16k.md](../research/s07-pages16k.md).
- Spike S08 (`op-5ry.12`): [s08-build-boot-tcg.md](../research/s08-build-boot-tcg.md).
- Spike S09 (`op-5ry.13`): [s09-vhost-user-macos.md](../research/s09-vhost-user-macos.md).
- Spike S17 (`op-5ry.21`): [s17-systrace-orbis.md](../research/s17-systrace-orbis.md).
