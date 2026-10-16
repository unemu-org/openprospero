# 04 — Loader i dynlib

## Cel

Kernel ładuje plik wykonywalny Sony, libkernel i moduły `.sprx` dokładnie tak, jak oczekuje libkernel:
przez rodzinę syscalli `dynlib_*`. Rozwiązywanie symboli po NID, relokacje, TLS i kolejność
inicjalizacji są w kernelu, tak jak u Sony. Nie ma osobnego dynamic linkera w userspace.

## Decyzje

- **Dynlib w kernelu (ADR-004, przyjęte; potwierdza S04).** Wariant z helperem w userspace dodaje proces,
  protokół, granicę zaufania i zapis do cudzej przestrzeni adresowej. To trzy ruchome części więcej
  dla tego samego kontraktu. Prototyp z ADR-004 zostaje, ale jako test złożoności relokacji w kernelu
  (S04 (`op-5ry.8`)), a nie jako porównanie dwóch architektur.
- **Kontrakt zmierzony na 11.00:**

  | Syscall | Numer | Uwagi |
  |---|---|---|
  | `dynlib_dlsym` | 591 | Przyjmuje **nazwę** symbolu, nie NID; uchwyt 0 to plik wykonywalny |
  | `dynlib_load_prx` | 594 | |
  | `dynlib_get_proc_param` | 598 | Wywołuje go `sceKernelGetProcParam` |
  | `dynlib_get_obj_member` | 649 | |
  | `dynlib_get_info_for_libdbg` | 656 | |
  | `dynlib_get_list2` | 659 | |
  | `dynlib_get_info2` | 660 | |
  | `dynlib_get_list_for_libdbg` | 672 | |

  Numery i ich nazwy w kolumnie „Syscall” pochodzą z pomiarów eksportów libkernel (ps4-abi
  `measured/libkernel.json`); nazwy syscalli to konwencja, nie fakt.
- **Inicjalizacja:** loader woła `DT_INIT`/`DT_FINI` pliku wykonywalnego i nie woła `module_start`
  (orbsdk doc-15, doc-19). `module_start` modułów woła najpewniej libkernel w
  `sceKernelLoadStartModule`. Kernel robi tylko to, co robi kernel Sony; podział potwierdza S04.
- **NID:** pierwsze 8 bajtów `SHA-1(nazwa + 518D64A635DED8C1E6B039B1C3E55230)`, little-endian,
  11 znaków base64 w alfabecie `A-Za-z0-9+-` (orbsdk `tools/nids/nid.py`, orbatlas `atlas-shared`).
- **Format modułu Orbis:** `PT_SCE_DYNLIBDATA` (0x61000000) zawiera tablice dynamiczne,
  `PT_SCE_RELRO` (0x61000010) to RELRO, `PT_SCE_PROCPARAM` (0x61000001) i `PT_SCE_MODULEPARAM`
  (0x61000002) to parametry. Tagi `DT_SCE_*` od 0x61000007 do 0x6100003F; `DT_SCE_PLTREL` i
  `DT_SCE_PLTRELSZ` są zamienione względem kolejności numeracji (orbatlas `atlas-shared/src/sce.rs`).
- **Kod:** C w kernelu, licencja BSD. Loader unemups4 (Rust) służy jako specyfikacja wykonywalna i
  wyrocznia różnicowa, nie jako kod do przeniesienia 1:1.

## Elementy

| Element | Miejsce |
|---|---|
| `imgact_sce` (ładowanie pliku wykonywalnego i libkernel przy `exec`) | `sys/compat/sce` |
| `sce_dynlib.c` (moduły, symbole, relokacje, TLS) | `sys/compat/sce` |
| Tablica obiektów procesu | `struct proc` → wskaźnik w danych personality |
| Wyrocznia różnicowa | `tests/loader`, uruchamia unemups4 na tym samym module |

## Interfejsy

- `exec` pliku `0xFE10` z `PT_SCE_PROCPARAM` → kernel mapuje plik i libkernel, wykonuje relokacje
  libkernel, ustawia TLS, skacze do punktu wejścia.
- `dynlib_load_prx(path, …)` → uchwyt modułu; zależności ładowane od liści, z obsługą cykli (np.
  libc ↔ libSceFios2, znane z unemups4).
- Relokacje: pełny zestaw x86-64, w tym `R_X86_64_DTPMOD64`, `DTPOFF64`, `TPOFF64`.
- TLS: wariant II jak FreeBSD amd64; statyczny TLS pliku wykonywalnego pod `tp − round(memsz, 32)`,
  DTV pod `%fs:8` (orbsdk, pomiar na 11.00).

## Czego nie robimy

- Nie parsujemy kontenera SELF ani go nie odszyfrowujemy. Loader przyjmuje odszyfrowane ELF-y.
- Nie mamy rtld w userspace ani helpera.
- Nie ładujemy modułów z repozytorium; moduły Sony są poza repozytorium (ADR-000).

## Niewiadome

- Podział pracy kernel/libkernel i koszt relokacji w kernelu: S04 (`op-5ry.8`).
- Co libkernel robi przy starcie i czego oczekuje od kernela: S05 (`op-5ry.9`).
- Format modułów PS5: S12 (`op-5ry.16`).

## Źródła

- ps4-abi `measured/libkernel.json`; ps4-abi-console-run `abi-core/runtime/ps4abi.c`.
- orbsdk `tools/orbis-elf.py`, `runtime/crt/crt1.c`, `runtime/crt/crtlib.c`, `.backlog/docs/toolchain/doc-22`.
- unemups4 `crates/loader` (`dynamic.rs`, `linker.rs`, `image.rs`, `nid.rs`), `crates/kernel/src/thread.rs`.
