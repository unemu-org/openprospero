# 14 — Prospero

## Cel

Druga personality na tym samym mechanizmie co Orbis: `sysentvec`, `exec`, dynlib, pamięć, urządzenia,
tracing. Różni się tablicą syscalli, formatem modułów i urządzeniami. Wspólny kod trafia do
`sys/compat/sce` dopiero, gdy różnice są zmierzone.

## Decyzje

- **Firmware referencyjny 7.00.** To jedyny dump i ten sam, z którego mierzy orbdata
  (`ps5/firmware/7.00`: 521 `.sprx`, 12 `.self`, 3 `.elf`; dump nie zawiera kernela).
- **Format modułów: ta sama rodzina co PS4, inny parser (S12 (`op-5ry.16`),
  `docs/research/s12-format-prospero.md`).** 537 obrazów 7.00, 12 różnic względem PS4, każda do
  obsłużenia w gałęzi formatu w `imgact_sce` i `sce_dynlib.c`. Osobny `imgact_prospero` nie jest
  potrzebny. Najważniejsze różnice:
  - brak `PT_SCE_DYNLIBDATA`: tablice dynamiczne są w zwykłym `PT_DYNAMIC` ze standardowymi
    `DT_STRTAB`, `DT_SYMTAB`, `DT_RELA`, `DT_JMPREL`, `DT_HASH`, a leżą w `PT_LOAD` bez uprawnień,
    który zaczyna się w ostatniej stronie 16 KiB `.bss`. Loader czyta go z pliku i go nie mapuje;
  - tagi modułów i bibliotek 0x61000041/43/45/47/49 zamiast numerów PS4, z tym samym układem wartości;
  - 5 `PT_LOAD` (X, R, RW, RW, bez uprawnień), `PT_GNU_RELRO` zamiast `PT_SCE_RELRO`, `p_align` TLS 0;
  - procparam 0x60 B, wersja SDK w górnej połowie u64 na +0x10;
  - bez zmian: `e_type`, typy relokacji, hash NID (algorytm PS4 nazywa 84,1% importów), moduleparam,
    rtld w libkernel z 599/596, więc podział kernel/libkernel z rozdziału 04 obowiązuje.
  Format wybiera się **per obraz**, nie per proces: zrzut PS5 zawiera moduł w formacie PS4
  (`store.prx`). `e_shoff` za końcem pliku występuje tylko w 2 plikach; loader i tak nie czyta sekcji.
- **Tablica syscalli bez nazw.** ATL-88 zna 374 numery; tylko na PS5 są 140, 701–723 i 725–728.
  orbatlas decision-20 zakazuje nadawania nazw i arności numerom PS5 bez dowodu. Semantykę ustalamy
  tracingiem na konsoli (S13 (`op-5ry.17`), S14 (`op-5ry.18`)).
- **Urządzenia:** dodatkowe grupy ioctl `'H'`, 0xac, 0xae, 0xaf. Grafika AGC (RDNA2) to M7 na tym
  samym protokole i runtime GPU, z osobnym frontendem.
- **GUI PS5** (hipoteza: React Native z warstwą .NET) potwierdzamy na 7.00 przed M7.

## Elementy

| Element | Miejsce |
|---|---|
| `prospero_syscalls.master`, `prospero_sysvec.c` | `sys/compat/prospero` |
| Loader formatu PS5 | `sys/compat/sce/imgact_sce.c` (gałąź PS5) |
| Urządzenia PS5 | `sys/compat/prospero/dev/*` |
| Frontend AGC | `graphics/agc/` |

## Czego nie robimy

- Nie zakładamy, że numer PS5 ma semantykę FreeBSD albo PS4.
- Nie wydzielamy wspólnego kodu „na oko”.

## Niewiadome

- Znaczenie dodatkowych pól procparam PS5 (+0x10 dolna połowa, +0x58): bead z S12.
- Na czym M4.0 testuje exec: brak odszyfrowanego pliku wykonywalnego gry PS5 (bead z S12).
- Semantyka syscalli PS5: S13 (`op-5ry.17`).
- Harness PS5: S14 (`op-5ry.18`).
- authinfo: S16 (`op-5ry.20`).

## Źródła

- orbatlas `atlas-shared/src/sce.rs`, `atlas-image/src/sce.rs`, decision-20.
- ps4-abi abi-36; unemups4 `crates/loader/src/image.rs`, `linker.rs`.
- `.research/kernel-interfaces-survey.md`.
