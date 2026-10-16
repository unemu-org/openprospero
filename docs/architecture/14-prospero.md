# 14 — Prospero

## Cel

Druga personality na tym samym mechanizmie co Orbis: `sysentvec`, `exec`, dynlib, pamięć, urządzenia,
tracing. Różni się tablicą syscalli, formatem modułów i urządzeniami. Wspólny kod trafia do
`sys/compat/sce` dopiero, gdy różnice są zmierzone.

## Decyzje

- **Firmware referencyjny 7.00.** To jedyny dump i ten sam, z którego mierzy orbdata
  (`ps5/firmware/7.00`: 521 `.sprx`, 12 `.self`, 3 `.elf`; dump nie zawiera kernela).
- **Format modułów jest inny niż na PS4:**
  - brak `PT_SCE_DYNLIBDATA`;
  - tagi DT 0x61000041 (`ORIGINAL_FILENAME`), 0x61000043 (`MODULE_INFO`), 0x61000045
    (`NEEDED_MODULE`), 0x61000047 (`EXPORT_LIB`), 0x61000049 (`IMPORT_LIB`);
  - `e_shoff` wskazuje za koniec pliku, a `PT_LOAD` są ciasno upakowane w środku strony
    (unemups4 TASK-233).
  Loader Prospero to osobna ścieżka w `imgact_sce`, nie flaga w loaderze Orbis.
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

- Format modułów i loader: S12 (`op-5ry.16`).
- Semantyka syscalli PS5: S13 (`op-5ry.17`).
- Harness PS5: S14 (`op-5ry.18`).
- authinfo: S16 (`op-5ry.20`).

## Źródła

- orbatlas `atlas-shared/src/sce.rs`, `atlas-image/src/sce.rs`, decision-20.
- ps4-abi abi-36; unemups4 `crates/loader/src/image.rs`, `linker.rs`.
- `.research/kernel-interfaces-survey.md`.
