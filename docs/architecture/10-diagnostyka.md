# 10 — Diagnostyka i tracing

## Cel

Każde wywołanie procesu Sony da się zobaczyć, a każde nieobsłużone wywołanie jest widoczne bez
włączania czegokolwiek. Diagnostyka korzysta z mechanizmów FreeBSD (DTrace, ktrace, kdb, crash dump),
a nie z własnego podsystemu.

## Decyzje

- **DTrace jako jedyny mechanizm tracingu.** Moduł `systrace_orbis` (i później `systrace_prospero`)
  rejestruje sondy `syscall:orbis:<syscall>:entry|return`: provider `syscall`, moduł `orbis`, tak
  jak `syscall:linux:…`. Argumenty mają typy z `syscalls.master`, a sonda `return` daje wynik i errno.
  Kod generuje `orbis_systrace_args.c`; w ścieżce syscalla nie ma kodu personality. Wymaga haka
  `SYSTRACE_ABI_HEADER` (ADR-011) i zależności od natywnego modułu `systrace`, bez której pierwszy
  syscall po włączeniu sond kończy się panic (ten sam błąd jest w stockowym `systrace_linux`; S17
  (`op-5ry.21`)).
- **Własne sondy SDT** w miejscach, których syscall nie pokazuje: ładowanie modułu (dynlib), ioctl
  urządzeń Sony, użycie fake SBL, nieznany numer syscalla, nieznany ioctl.
- **„Nieobsłużone” jest zawsze włączone.** Nieznany syscall, ioctl albo urządzenie daje jedną linię w
  logu kernela z PID-em, nazwą procesu, numerem i adresem wywołania, z limitem częstotliwości.
- **Klog Sony (syscall 601, op 7)** trafia do `msgbuf` i na konsolę jako `[pid comm] <tekst>`, gdzie
  tekst jest bajt w bajt tekstem procesu; dodatkowo sonda `sce:::mdbg-out-text`. Linie z konsoli
  PS4 nie mają prefiksu, więc porównanie bierze każdą linię od pierwszego `<118>`
  (`tests/orbis/klog.py`, to samo cięcie co `ingest-klog`). Inne opy 601 dają `ENOSYS` i wpis w logu
  (F3).
- **Nazwy sond nowych wywołań.** Generator `syscalls.master` dodaje prefiks do handlerów wywołań,
  które nie są implementacją FreeBSD, więc ich sondy to np. `syscall:orbis:orbis_mmap:entry`
  i `syscall:orbis:orbis_mdbg_service:entry`. Wywołania korzystające z implementacji FreeBSD mają
  nazwy FreeBSD (`syscall:orbis:write:entry`). Ładniejsze nazwy wymagałyby haka w generatorze
  (kandydat do ADR-011, niski priorytet).
- **Eksport do OrbAtlas jest skryptem offline.** Skrypt DTrace zapisuje ślad, a konwerter zamienia
  go na format, który OrbAtlas przyjmie po decyzji o nowym rodzaju dowodu (rozdział 11). Ślad mówi,
  czego biblioteki Sony **wymagają** od kernela, a nie jak zachowuje się kernel Sony.
- **Debugowanie:** gdbstub QEMU (`-s -S`), konsola szeregowa, kgdb, crash dumpy, symbole w obrazie.

## Elementy

| Element | Miejsce |
|---|---|
| Moduł `systrace_orbis` | `kernel/sys/modules/systrace_orbis`, argumenty generowane z `syscalls.master` |
| Sonda `orbis:::nosys` i log nieznanych numerów (limit 10/s) | `sys/compat/orbis` |
| Sondy SDT `sce` | `sys/compat/sce` |
| Skrypty D | `tools/diagnostics/*.d` |
| Konwerter śladu | `tools/diagnostics/trace2atlas` |

## Ograniczenia

- Narzędzia oparte na libproc (`dtrace -c`/`-p`, `truss`) nie obsługują procesów Sony; sondy działają,
  gdy dtrace filtruje po `execname` albo `pid`. Wpływ na provider `pid` i `ustack()` jest nieznany
  (spike `op-5ry.25`).

## Czego nie robimy

- Nie piszemy własnego bufora śladów w kernelu ani własnego formatu binarnego.
- Nie wkładamy tracingu do ścieżki syscalla poza tym, co daje systrace.

## Niewiadome

- Provider systrace dla personality na `stable/15`: S17 (`op-5ry.21`).

## Źródła

- FreeBSD `sys/compat/linux/linux_systrace_args.c`, `sys/cddl/dev/systrace`.
- ps4-abi-console-run `docs/console-experiments.md` (klog po TCP, port 3232).
