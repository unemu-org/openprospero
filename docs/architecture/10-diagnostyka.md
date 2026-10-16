# 10 — Diagnostyka i tracing

## Cel

Każde wywołanie procesu Sony da się zobaczyć, a każde nieobsłużone wywołanie jest widoczne bez
włączania czegokolwiek. Diagnostyka korzysta z mechanizmów FreeBSD (DTrace, ktrace, kdb, crash dump),
a nie z własnego podsystemu.

## Decyzje

- **DTrace jako jedyny mechanizm tracingu.** Personality dostarcza provider `systrace_orbis` (i
  `systrace_prospero`) dokładnie tak, jak `sys/compat/linux` dostarcza `linux_systrace_args`. Daje to
  argumenty, wynik i errno każdego syscalla bez nowego kodu w ścieżce syscalla
  (S17 (`op-5ry.21`)).
- **Własne sondy SDT** w miejscach, których syscall nie pokazuje: ładowanie modułu (dynlib), ioctl
  urządzeń Sony, użycie fake SBL, nieznany numer syscalla, nieznany ioctl.
- **„Nieobsłużone” jest zawsze włączone.** Nieznany syscall, ioctl albo urządzenie daje jedną linię w
  logu kernela z PID-em, nazwą procesu, numerem i adresem wywołania, z limitem częstotliwości.
- **Klog Sony (syscall 601)** trafia do `msgbuf` z prefiksem procesu, tak jak na konsoli, gdzie
  harness czyta go po TCP.
- **Eksport do OrbAtlas jest skryptem offline.** Skrypt DTrace zapisuje ślad, a konwerter zamienia
  go na format, który OrbAtlas przyjmie po decyzji o nowym rodzaju dowodu (rozdział 11). Ślad mówi,
  czego biblioteki Sony **wymagają** od kernela, a nie jak zachowuje się kernel Sony.
- **Debugowanie:** gdbstub QEMU (`-s -S`), konsola szeregowa, kgdb, crash dumpy, symbole w obrazie.

## Elementy

| Element | Miejsce |
|---|---|
| Provider `systrace_orbis` | `sys/compat/orbis` (generowany z `syscalls.master`) |
| Sondy SDT `sce` | `sys/compat/sce` |
| Skrypty D | `tools/diagnostics/*.d` |
| Konwerter śladu | `tools/diagnostics/trace2atlas` |

## Czego nie robimy

- Nie piszemy własnego bufora śladów w kernelu ani własnego formatu binarnego.
- Nie wkładamy tracingu do ścieżki syscalla poza tym, co daje systrace.

## Niewiadome

- Provider systrace dla personality na `stable/15`: S17 (`op-5ry.21`).

## Źródła

- FreeBSD `sys/compat/linux/linux_systrace_args.c`, `sys/cddl/dev/systrace`.
- ps4-abi-console-run `docs/console-experiments.md` (klog po TCP, port 3232).
