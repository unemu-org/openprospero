# 02 — Kernel bazowy

## Cel

Fork FreeBSD `stable/15`, który od upstreamu różni się prawie wyłącznie katalogami `sys/compat/*`,
jedną konfiguracją kernela i minimalnymi hakami w miejscach, których `sys/compat` nie może dosięgnąć.
Rebase na kolejne wydania 15.x ma być rutyną, a nie projektem.

## Decyzje

- **Baza:** `stable/15`, wspierana do 31 grudnia 2029 (ADR-001). FreeBSD 11.4 zostaje tylko jako
  maszyna referencyjna do testów różnicowych.
- **Jedna konfiguracja:** `kernel/conf/OPENPROSPERO` w tym repozytorium: `include GENERIC` plus
  jawnie wpisane `COMPAT_FREEBSD11`, `KDTRACE_HOOKS`, `KDB`, `KDB_TRACE`, `DDB` i `GDB`. Build
  wskazuje ją przez `KERNCONFDIR`, więc nic nie jest kopiowane do drzewa FreeBSD. `DDB` i `GDB` nie
  są w `GENERIC` gałęzi `stable/15` (tylko w `sys/conf/std.debug`), więc ich jawne wpisanie jest
  konieczne, a nie tylko porządkiem (S08).
- **Personality jako moduły kernela w drzewie**, budowane razem z kernelem, nie jako osobne `.ko`
  wersjonowane osobno. Jeden build, jedna wersja.
- **Haki poza `sys/compat` tylko przez ADR.** Każdy hak ma nazwę, uzasadnienie i test. Znane
  kandydatki: rozmiar strony 16 KiB dla procesów personality (S07), nowe typy pamięci w `vm` (S02).
- **Wzorzec:** `sys/compat/linux` i `sys/compat/freebsd32`. To dwie istniejące personality FreeBSD;
  wszystko, co one robią (własny `sysentvec`, `imgact`, tablice generowane z `syscalls.master`,
  dostawca DTrace `systrace_*`), robimy tak samo.

## Elementy

| Element | Źródło wzorca | Uwagi |
|---|---|---|
| `syscalls.master` personality | `sys/compat/linux/syscalls.master` | Generowane tabele przez `makesyscalls` |
| `sysentvec` | `linux_sysvec.c` | Osobny dla Orbis i Prospero |
| `imgact` / brand ELF | `imgact_elf.c`, `elf_brand_list` | Rozpoznanie po `e_type` Sony (rozdział 03) |
| Urządzenia Sony | `make_dev` w `sys/compat/*` | Rozdział 07 |
| Provider DTrace | `linux_systrace_args` | Rozdział 10 |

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
- Strona 16 KiB bez rozgałęziania `vm`: S07 (`op-5ry.11`).

## Źródła

- FreeBSD `sys/compat/linux`, `sys/compat/freebsd32`, `tools/build/make.py`.
- orbatlas `pins.toml`: piny FreeBSD 9 i 11 używane do porównań.
