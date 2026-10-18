S12: PS5 7.00 format — 537 modules; differences vs PS4: 12; separate loader needed: no; blockers for M4.0: no decrypted PS5 game executable available locally (store `eboot.bin` is an encrypted SELF), the Prospero syscall table, the meaning of the extra procparam fields

# S12: format modułów PS5 7.00

Spike `op-5ry.16`. Data: 2026-10-18. Mac, bez konsoli. Gałąź `spike/s12` od `eca145e`.

Oznaczenia:

- **MEASURED**: policzone skryptem na plikach zrzutu, tylko standardowa biblioteka Pythona
  (`tools/s12/survey.py`, `tools/s12/nids.py`, tylko na gałęzi `spike/s12`).
- **READ**: przeczytane w orbatlas (`atlas-shared/src/sce.rs`), unemups4 albo w ciągach znaków
  bibliotek.
- **ASSUMED**: wniosek, który nie został sprawdzony.

Wejście:

- zrzut PS5 7.00, `~/ps4-abi-store/ps5/firmware/7.00`, katalogi `system` i `system_ex`:
  537 obrazów ELF = 521 `.sprx` + 1 `.prx` (moduły `0xFE18`) i 12 `.self` + 3 `.elf` (pliki
  wykonywalne `0xFE10`). Wszystkie są odszyfrowane;
- dla porównania 413 `.sprx` z PS4 11.00 (`system/common/lib`).

Bez bajtów Sony i bez kodu: podaję tylko liczby, typy, numery tagów i układ pól.

## Wynik w skrócie

**Hipoteza się potwierdza.**

- **Tablice dynamiczne PS5 są w zwykłym `PT_DYNAMIC`.** Wskazują na standardowe tablice ELF
  (`DT_STRTAB`, `DT_SYMTAB`, `DT_RELA`, `DT_JMPREL`, `DT_HASH`), które leżą w osobnym `PT_LOAD`
  bez uprawnień (MEASURED: 536 z 537 obrazów).
- **Hash NID jest taki sam jak na PS4.** Algorytm PS4 (SHA-1 z sufiksem Sony, 8 bajtów, base64
  Sony) nazywa **84,1 %** unikalnych NID importów PS5 (5 511 z 6 552) nazwami z unemups4
  `data/ps5_names.txt`. Na PS4 11.00 ta sama lista daje 88,7 % (MEASURED). Inny hash dałby
  około 0 %.
- Pozostałe różnice (12, punkt 5) to numery tagów i typów nagłówków oraz układ procparam. Jeden
  parser z gałęzią „format PS5” w `sce_dynlib.c` je obsługuje. **Osobny `imgact_prospero` nie
  jest potrzebny.**
- Wybór formatu musi być per obraz, nie per proces: w zrzucie PS5 jest moduł w formacie PS4
  (`store.prx` ma `PT_SCE_DYNLIBDATA`, MEASURED).
- libkernel PS5 ma ten sam podział jądro/userspace co PS4: `_orbis_rtld_entry`, stuby 599 i 596,
  napisy „processing copy relocations” (READ, ciągi znaków). Model z rozdziału 04 (kernel mapuje
  i relokuje, libkernel inicjalizuje) przenosi się bez zmian.

## 1. Nagłówek ELF (MEASURED)

| | PS5 7.00 | PS4 11.00 |
|---|---|---|
| `e_type` | 522 × `0xFE18`, 15 × `0xFE10` | 413 × `0xFE18` (pliki wykonywalne są zaszyfrowane) |
| `EI_OSABI` | 9 (FreeBSD) | 9 |
| `EI_ABIVERSION` | 3 (434), 2 (81), 1 (21), 0 (1) | 0 (413) |
| `e_machine` | 62 (x86-64) | 62 |
| `e_shoff` | 0 w 535; za końcem pliku w 2 (`store.prx`, `ScePlayReady2.self`, który ma 40 nagłówków sekcji poza plikiem) | 0 |

Teza unemups4 (TASK-233), że `e_shoff` wskazuje za koniec pliku, dotyczy 2 z 537 plików. Loader
i tak nie czyta sekcji (S04), więc to bez znaczenia.

## 2. Nagłówki programu (MEASURED)

Układ PS5 jest jeden dla 536 obrazów: 521 modułów i 15 plików wykonywalnych. Różnią się tylko
`MODULEPARAM` i `PROCPARAM`.

| # | Typ | Flagi | Uwagi |
|---|---|---|---|
| 1 | `PT_LOAD` | X (1) | tekst **tylko do wykonania** |
| 2 | `PT_LOAD` | R (4) | dane tylko do odczytu |
| 3 | `PT_GNU_EH_FRAME` | R | |
| 4 | `PT_LOAD` | RW (6) | dane, RELRO |
| 5 | `PT_GNU_RELRO` | R | zamiast `PT_SCE_RELRO` z PS4; wyrównanie 1 |
| 6 | `PT_TLS` | R | zawsze; dane inicjalne w 5 obrazach; `p_align` 0 w 525 |
| 7 | `PT_SCE_MODULEPARAM` (0x61000002) albo `PT_SCE_PROCPARAM` (0x61000001) | R | |
| 8 | `PT_LOAD` | RW | dane, `.bss` |
| 9 | `PT_LOAD` | **brak (0)** | tablice dynamiczne, symbole, napisy, relokacje |
| 10 | `PT_NOTE` | 0 | GNU build-id (typ 3, 20 B) wewnątrz segmentu 9 |
| 11 | `PT_DYNAMIC` | RW | wewnątrz segmentu 9 |
| 12 | `PT_SCE_COMMENT` (0x6fffff00) | 0 | tylko w pliku |
| 13 | `PT_SCE_LIBVERSION` (0x6fffff01) | 0 | tylko w pliku |
| 14 | `PT_NOTE` | 0 | tylko w pliku, pusty |

PS4 11.00 ma inny układ, też jeden dla wszystkich 413 modułów (MEASURED):

- `LOAD` RX (część z dodatkowymi wysokimi bitami flag, np. 0x08000000);
- `PT_SCE_RELRO`, `LOAD` RW, `MODULEPARAM`;
- `DYNAMIC` i `PT_SCE_DYNLIBDATA` tylko w pliku;
- `TLS`, `EH_FRAME`, `LIBVERSION`.

Upakowanie (MEASURED):

- Każdy `PT_LOAD` z uprawnieniami ma `p_vaddr` wyrównane do 16 KiB.
- `p_vaddr − p_offset ≡ 0 (mod 16 KiB)` dla wszystkich 2682 `PT_LOAD`.
- **Segment 9 (bez uprawnień) zaczyna się w ostatniej stronie 16 KiB poprzedniego `PT_LOAD` RW.**
  Odstęp od końca jego `p_memsz` to 0 w 232 obrazach i mniej niż 16 B w 304. Jego `p_offset` nie
  jest wyrównany. To właśnie „ciasne upakowanie” z unemups4.
- Wniosek: segmentu 9 nie da się zmapować z własnymi uprawnieniami, bo dzieli stronę z `.bss`.
  Loader czyta z niego tablice (z pliku) i go **nie mapuje**. Ostatnia strona `.bss` zostaje RW.
  Czy libkernel PS5 czyta te tablice z pamięci, nie wiadomo (ASSUMED: nie, jak na PS4, gdzie
  `PT_SCE_DYNLIBDATA` też nie jest mapowany).

## 3. Tagi dynamiczne (MEASURED; znaczenia READ z orbatlas)

PS5 używa 53 różnych tagów, PS4 35. Na PS5 standardowe tagi ELF zastępują tagi Sony dla tablic:

| Rola | PS4 | PS5 |
|---|---|---|
| napisy | `DT_SCE_STRTAB`/`STRSZ` (0x61000035/37), offset w `DYNLIBDATA` | `DT_STRTAB`/`DT_STRSZ` (5/10), VA w segmencie 9 |
| symbole | `DT_SCE_SYMTAB`/`SYMENT` (0x61000039/3B) | `DT_SYMTAB`/`DT_SYMENT` (6/11); rozmiar dalej w `DT_SCE_SYMTABSZ` (0x6100003F) |
| hash | `DT_SCE_HASH` (0x61000025) | `DT_HASH` (4, SysV); `DT_SCE_HASHSZ` (0x6100003D) zostaje |
| relokacje | `DT_SCE_RELA`/`RELASZ`/`RELAENT` (0x6100002F/31/33) | `DT_RELA`/`RELASZ`/`RELAENT` (7/8/9) + `DT_RELACOUNT` (0x6ffffff9) |
| PLT | `DT_SCE_JMPREL`/`PLTRELSZ`/`PLTREL`/`PLTGOT` (0x61000029/2D/2B/27) | `DT_JMPREL`/`DT_PLTRELSZ`/`DT_PLTREL`/`DT_PLTGOT` (23/2/20/3) |
| nazwa pliku | `DT_SCE_ORIGINAL_FILENAME` (0x61000009) | 0x61000041 (offset w `DT_STRTAB`; ścieżka budowania) |
| moduł własny | `DT_SCE_MODULE_INFO` (0x6100000D) | 0x61000043 |
| moduł potrzebny | `DT_SCE_NEEDED_MODULE` (0x6100000F) | 0x61000045 |
| biblioteka eksportowana | `DT_SCE_EXPORT_LIB` (0x61000013) | 0x61000047 |
| biblioteka importowana | `DT_SCE_IMPORT_LIB` (0x61000015) | 0x61000049 |
| atrybuty bibliotek | 0x61000017 / 0x61000019 | te same numery |

Pozostałe tagi:

- **Wspólne dla obu:** `DT_NEEDED`, `DT_SONAME` (235 na PS5), `DT_INIT`, `DT_FINI`,
  `DT_INIT_ARRAY` i `DT_FINI_ARRAY` z rozmiarami, `DT_PREINIT_ARRAY`/`SZ`.
- **Tylko na PS4 we wszystkich obrazach:** `DT_DEBUG` (0x15) i `DT_FLAGS` (0x1e). Na PS5 są w 16
  i 1 obrazie.

**Wartości tagów 0x61000043–49 mają układ PS4** (MEASURED na `libSceLibcInternal`):

- id w bitach 63:48, wersja w 47:32, offset nazwy w `DT_STRTAB` w 31:0;
- id `#lib#mod` w nazwach symboli rozwiązują się przez nie.

Nieznanych tagów brak. Każdy tag z 537 obrazów ma znaczenie w tabeli albo w ELF.

Jeden obraz PS5 ma format PS4: `system/common/lib/store.prx` (`PT_SCE_DYNLIBDATA`, tagi 0x61000007–3F, `PT_SCE_RELRO`).

## 4. Relokacje, TLS, procparam, moduleparam (MEASURED)

- **Typy relokacji:** ten sam zbiór na obu platformach: `R_X86_64_RELATIVE` (8), `JUMP_SLOT` (7),
  `64` (1), `GLOB_DAT` (6), `DTPMOD64` (16). PS5: 766 925 / 31 191 / 9 128 / 1 974 / 16; PS4:
  799 617 / 20 515 / 64 603 / 122 / 15. Nie ma `COPY`, `TPOFF64` ani `DTPOFF64` w żadnej
  bibliotece systemowej.
- **TLS:** `PT_TLS` w każdym obrazie, dane inicjalne w 5. `p_align` 0 trzeba traktować jak 1.
- **moduleparam:** 0x20 B, ta sama magia co na PS4, w 522 modułach. Na PS4 też 0x18 B w 4
  modułach.
- **procparam (15 plików wykonywalnych systemu):**
  - **0x60 B** (PS4: 0x50 według orbsdk `crt1.c`, READ);
  - wspólne z PS4: rozmiar na +0x00, magia `ORBI` na +0x08, u32 na +0x0c (PS4 `entry_count`);
    na PS5 jest tam 5;
  - na PS4 +0x10 to u64 `sdk_version` (np. 0x01000051). Na PS5 dolna połowa ma 0x10590001
    (13 plików) albo 0x09590001 (2), a **górna połowa (+0x14) to wersja SDK**: 0x07000044
    w 13 plikach (7.00, zgodna z firmware) i 0x05000004 w `ScePlayReady*`;
  - wskaźniki dalej są zerami w pliku (wypełniają je relokacje `RELATIVE`, ASSUMED);
  - qword 1 na +0x58 w 13 plikach.

  Znaczenia dolnej połowy +0x10 i pola +0x58 są ASSUMED; potrzebny jest odszyfrowany plik wykonywalny
  gry.
- **Plik wykonywalny ze sklepu:** jedyny lokalny `eboot.bin` (`callers/ppsa-01341`) to
  zaszyfrowany SELF (MEASURED: magia SELF, nie ELF). Tak samo eboot PS4 w `ps4/callers`.
  Procparam zdekodowałem więc z plików wykonywalnych systemu.

## 5. Różnice względem PS4 i co z nimi robi loader

Fakty PS4 z rozdziału 04 i S04. „Gałąź” to gałąź formatu PS5 w tym samym `imgact_sce`
i `sce_dynlib.c`.

| # | Różnica | PS4 | PS5 | Gałąź wystarczy? |
|---|---|---|---|---|
| 1 | Skąd tablice dynamiczne | `PT_SCE_DYNLIBDATA`, tylko w pliku; tagi to offsety | `PT_DYNAMIC` z VA w `PT_LOAD` bez uprawnień | tak: inna funkcja „adres → offset w pliku” |
| 2 | Numery tagów modułów i bibliotek | 0x61000009/0D/0F/13/15 | 0x61000041/43/45/47/49 | tak: tablica numerów |
| 3 | Napisy, symbole, relokacje, PLT | tagi `DT_SCE_*` | standardowe `DT_*` | tak: tablica numerów |
| 4 | Hash symboli | `DT_SCE_HASH` | `DT_HASH` (SysV) | tak; loader S04 i tak szuka liniowo |
| 5 | Segmenty | 2 `PT_LOAD` (RX, RW) | 5 `PT_LOAD`: X, R, RW, RW, bez uprawnień | tak: pętla po `PT_LOAD`; segment bez uprawnień pomijany |
| 6 | Tekst tylko do wykonania | RX | X | tak: `PROT_EXEC` na amd64 i tak pozwala czytać (ASSUMED: nic Sony nie zależy od braku odczytu) |
| 7 | RELRO | `PT_SCE_RELRO` (0x61000010) | `PT_GNU_RELRO` | tak: inny numer typu |
| 8 | Ciasne upakowanie | segmenty wyrównane | segment 9 w ostatniej stronie `.bss` | tak: segmentu 9 się nie mapuje |
| 9 | procparam | 0x50 B, u64 SDK na +0x10 (orbsdk) | 0x60 B, SDK w górnej połowie u64 na +0x10 (+0x14) | tak: 598 zwraca adres; `sceKernelGetCompiledSdkVersion` czyta pole w userspace (ASSUMED dla PS5) |
| 10 | `p_align` TLS 0 | 1 | 0 (525) | tak: 0 jak 1 |
| 11 | `EI_ABIVERSION` | 0 | 0–3 | tak: nie sprawdzać |
| 12 | Moduł w formacie PS4 w zrzucie PS5 | — | `store.prx` | tak: wybór formatu per obraz (`PT_SCE_DYNLIBDATA` obecny → PS4) |

Bez różnic (MEASURED): `e_type`, OSABI, `e_machine`, hash NID, nazwy symboli `NID#lib#mod`,
układ wartości tagów modułów i bibliotek, typy relokacji, moduleparam, `p_vaddr ≡ p_offset (mod
16 KiB)`, wyrównanie `PT_LOAD` 16 KiB, rtld w libkernel z 599/596.

**Wynik hipotezy: osobny `imgact_prospero` nie jest potrzebny.** Rozpoznanie (`e_type`,
`PT_SCE_PROCPARAM`) jest wspólne. Wszystkie różnice to parser jednego obrazu. Rozdział 14 może
zostać przy „gałęzi Prospero w `imgact_sce`”. Personality Prospero (tablica syscalli, sysvec)
jest osobna, ale to nie loader.

## 6. Blokery dla M4.0

1. **Brak odszyfrowanego pliku wykonywalnego gry PS5.** Tylko systemowe `.self`/`.elf`. Trzeba
   zdecydować, na czym M4.0 testuje exec:
   - na systemowym pliku wykonywalnym z zrzutu;
   - na pliku zbudowanym własnym toolchainem PS5, jeśli powstanie odpowiednik orbsdk.
2. **Tablica syscalli Prospero.** libkernel PS5 ma 340 stubów, numery do 725 (MEASURED,
   wzorzec stubu jak w PS4). Klasyfikacja na wzór S06 to osobny spike.
3. **procparam:** znaczenie dolnej połowy pola +0x10, pola +0x58 i wskaźników (relokowanych). Potrzebny
   odszyfrowany eboot albo pomiar na konsoli PS5.

## 7. Eksperymenty

Brak. Wszystko w tym spike'u odpowiada zrzut. Pytania z punktu 6 wymagają PS5, a narzędzia
eksperymentów (ps4-abi-console-run) obsługują dziś tylko PS4.

## Kroki na Legionie

Brak.

## Czas

Około 2 godzin przy limicie 4 dni.
