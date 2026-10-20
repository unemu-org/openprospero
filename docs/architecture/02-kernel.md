# 02 — Kernel bazowy

## Cel

Fork FreeBSD `stable/15`, który od upstreamu różni się prawie wyłącznie katalogami `sys/compat/*`,
jedną konfiguracją kernela i minimalnymi hakami w miejscach, których `sys/compat` nie może dosięgnąć.
Rebase na kolejne wydania 15.x ma być rutyną, a nie projektem.

## Decyzje

- **Baza:** `stable/15`, wspierana do 31 grudnia 2029 (ADR-001). FreeBSD 11.4 zostaje tylko jako
  maszyna referencyjna do testów różnicowych.
- **Jedna konfiguracja:** `kernel/conf/OPENPROSPERO` w tym repozytorium: `include GENERIC` plus
  jawnie wpisane `COMPAT_FREEBSD11`, `KDTRACE_HOOKS`, `KDB`, `KDB_TRACE`, `DDB`, `GDB` oraz
  `PRINTF_BUFR_SIZE=256` (op-57b: rekord printf/log do 253 znaków trafia do msgbuf jednym zapisem,
  więc testy czytają komunikaty kernela w całości; tylko rozmiar bufora, 128 B stosu więcej, bez
  zmiany ABI). Build
  wskazuje ją przez `KERNCONFDIR`, więc nic nie jest kopiowane do drzewa FreeBSD. `DDB` i `GDB` nie
  są w `GENERIC` gałęzi `stable/15` (tylko w `sys/conf/std.debug`), więc ich jawne wpisanie jest
  konieczne, a nie tylko porządkiem (S08).
- **Personality jako moduły kernela budowane razem z kernelem** przez `LOCAL_MODULES` z
  `kernel/sys/modules` tego repozytorium (cross-build wymaga `-DWITH_LOCAL_MODULES`). Jeden build,
  jedna wersja; poza tym nic w drzewie FreeBSD się nie zmienia (S17).
- **Jeden moduł do czasu Prospero.** `sys/compat/sce` (aktywator, 601, wspólne mechanizmy) jest
  kompilowany do `orbis.ko`; osobny moduł `sce` powstaje dopiero, gdy potrzebuje go Prospero (F3).
- **Haki poza `sys/compat` tylko przez ADR-011.** Każdy hak ma nazwę, uzasadnienie, łatkę w
  `tools/build/patches/` i test. Przyjęty: `SYSTRACE_ABI_HEADER` w `sys/cddl/dev/systrace/systrace.c`
  (20 linii, bez nazw OpenProspero, kandydat do upstreamu; S17). Kandydatka: typy pamięci w `vm`
  (S02). Strona 16 KiB nie potrzebuje haka (S07).
  Zależność bez łatki, wpisana do rejestru ADR-011: filtry Sony zajmują wolny slot kqueue −12
  (`EVFILT_SENDFILE`) przez `kqueue_add_filteropts`. Działa, dopóki `stable/15` go nie używa (rozdział 06).
- **Wzorzec:** `sys/compat/linux` i `sys/compat/freebsd32`. To dwie istniejące personality FreeBSD;
  wszystko, co one robią (własny `sysentvec`, `imgact`, tablice generowane z `syscalls.master`,
  dostawca DTrace `systrace_*`), robimy tak samo.

## Elementy

| Element | Źródło wzorca | Uwagi |
|---|---|---|
| `syscalls.master` personality | `sys/compat/linux/syscalls.master` | Generowane tabele przez `makesyscalls` |
| `sysentvec` | `linux_sysvec.c` | Osobny dla Orbis i Prospero |
| `imgact` | własny aktywator `EXEC_SET` (`imgact_sce`), wzór `imgact_elf.c` | `imgact_elf.c` odrzuca `e_type` inne niż `ET_EXEC`/`ET_DYN` przed sprawdzeniem brandów, więc `elf_brand_list` nie wystarcza (S17) |
| Urządzenia Sony | `make_dev` w `sys/compat/*` | Rozdział 07 |
| Provider DTrace | `linux_systrace_args`, `sys/cddl/dev/systrace` | Rozdział 10; generowany przez `tools/build/sysent.sh` (Lua 5.4) |

## Interfejsy

- Kod personality woła implementacje FreeBSD przez `kern_*` (np. `kern_openat`, `kern_mmap`), tak jak
  `linux` compat. Nie woła `sys_*` z podmienionymi argumentami użytkownika.
- Starsze wersje syscalli (`freebsd11_stat`, `freebsd11_getdirentries`, `freebsd11_kevent`) są
  dostępne przez `COMPAT_FREEBSD11` i używane, gdy pomiar potwierdzi zgodność numeru i semantyki (S06).

## Czego nie robimy

- Nie przenosimy kodu z kernela Sony; nie mamy go i nie odtwarzamy jego implementacji.
- Nie łatamy `GENERIC` ani wspólnych plików konfiguracyjnych.
- Nie trzymamy osobnego drzewa kernela dla Maca, Legiona i bare metal.

## Niewiadome

- Build `stable/15` i boot w TCG: S08 (`op-5ry.12`), zamknięty; build z Linuksa i KVM: S08b (`op-5ry.23`).
- Strona 16 KiB: S07 (`op-5ry.11`), zamknięty; wystarczyły adaptery w `sys/compat`.

## Źródła

- FreeBSD `sys/compat/linux`, `sys/compat/freebsd32`, `tools/build/make.py`.
- orbatlas `pins.toml`: piny FreeBSD 9 i 11 używane do porównań.
