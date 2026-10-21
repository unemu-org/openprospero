# 04 — Loader i dynlib

## Cel

Kernel ładuje plik wykonywalny Sony, libkernel i moduły `.sprx` dokładnie tak, jak oczekuje libkernel:
przez rodzinę syscalli `dynlib_*`. Rozwiązywanie symboli po NID, relokacje, TLS i kolejność
inicjalizacji są w kernelu, tak jak u Sony. Nie ma osobnego dynamic linkera w userspace.

## Decyzje

- **Dynlib w kernelu (ADR-004, potwierdzone w S04 (`op-5ry.8`)).** libkernel 11.00 nie ma kodu
  relokacji, wyszukiwania symboli ani leniwego wiązania, choć sam niesie relokacje (195 RELATIVE,
  10 R_64, 58 JUMP_SLOT). Jego pierwszym syscallem jest 599 (`dynlib_process_needed_and_relocate`).
  Relokuje więc kernel, także samego libkernel. Helper w userspace odtwarzałby tylko to, co robi
  kernel Sony. Prototyp tej roli działa w VM i ma około 1 220 linii C; pełny kontrakt szacujemy na
  2,8–3,2 tys. linii.
- **Kontrakt zmierzony na 11.00:**

  | Syscall | Numer | Uwagi |
  |---|---|---|
  | `dynlib_dlsym` | 591 | Przyjmuje **nazwę** bez zmian; libkernel podaje też tekst NID (`BaOKcng8g88`) i `module_start`; uchwyt 0 to plik wykonywalny |
  | `dynlib_get_list` | 592 | Kolejność modułów; z niej libkernel buduje własną listę i kolejność init |
  | `dynlib_load_prx` | 594 | Zwraca moduł już zrelokowany |
  | `dynlib_unload_prx` | 595 | |
  | `dynlib_do_copy_relocations` | 596 | Raz, po 599 |
  | `dynlib_process_needed_and_relocate` | 599 | Pierwszy syscall libkernel; ładuje zależności i relokuje |
  | `dynlib_get_info_ex` | 608 | Struktura 0x1a8 B: nazwa, uchwyt, pola TLS, `init_proc` (0x128), `fini_proc` (0x130), segmenty, `ref_count` (0x1a4) |
  | `dynlib_get_proc_param` | 598 | Wywołuje go `sceKernelGetProcParam` |
  | `dynlib_get_obj_member` | 649 | Indeksy: 1 = init, 2 = fini, 8 = parametry modułu |
  | `dynlib_get_info_for_libdbg` | 656 | W libkernel brak konsumenta |
  | `dynlib_get_list2` | 659 | |
  | `dynlib_get_info2` | 660 | W libkernel brak konsumenta |
  | `dynlib_get_list_for_libdbg` | 672 | W libkernel brak konsumenta |

  Numery pochodzą z pomiarów eksportów libkernel (ps4-abi `measured/libkernel.json`) albo, dla 596
  i 599, z odczytu libkernel 11.00 (S04); nazwy syscalli to konwencja, nie fakt. Odczyt potwierdzają
  eksperymenty na konsoli (`op-5ry.29`).
- **Podział pracy kernel / libkernel (S04):**
  - kernel mapuje, wiąże symbole po NID i relokuje (599, 594, 596), a adresy `init`/`fini` podaje
    w 608 i 649;
  - libkernel woła `init(args, argp, module_start)` dla każdego modułu oprócz pliku wykonywalnego,
    w kolejności z 592, a `fini` przy wyładowaniu i, w odwrotnej kolejności, przy wyjściu;
  - `module_start` woła `_init` samego modułu przez trzeci argument; dlatego orbsdk (którego crt ten
    argument ignoruje) widział, że „`module_start` nigdy nie jest wołany”;
  - `DT_INIT` pliku wykonywalnego nie woła loader: plik wykonywalny inicjalizuje się własnym crt.
- **Wyrównanie obrazów (S07):** wszystkie 413 modułów z `/system/common/lib` (11.00) mają
  `p_align` 0x4000 i segmenty wyrównane do 16 KiB, które nigdy nie dzielą strony 16 KiB. Loader
  mapuje obrazy w stronach 16 KiB, a obraz z niewyrównanym segmentem ma się nie uruchomić, tak jak
  na konsoli (orbsdk doc-9, błąd 0x80aa001a; do zrobienia w M2).
- **Kontrakt obrazu (utwardzenie `op-s98.7`).** Obraz Sony to wrogie wejście. Loader odrzuca go
  `ENOEXEC` i loguje powód, gdy:
  - jakikolwiek nagłówek programu wskazuje bajty spoza pliku;
  - `PT_LOAD` albo `PT_SCE_RELRO` nie zaczyna się na stronie 16 KiB w pamięci i w pliku, nakłada się na
    inny segment albo ma `p_filesz > p_memsz`;
  - TLS, parametry procesu lub modułu albo tablice dynamiczne leżą poza obrazem;
  - liczba symboli lub relokacji przekracza czterokrotność największego modułu 11.00.
  Relokacje piszą tylko do segmentów zapisywalnych i do RELRO, nigdy do kodu. 594 ładuje tylko zwykłe
  pliki z systemów plików bez `noexec` i sprawdza to przed otwarciem pliku. Nazwy `DT_SCE_NEEDED_MODULE`
  nie mogą zawierać ścieżki. Nieudane 594 wycofuje wszystko, co załadowało. Ostatnie 595 wycofuje
  uchwyt na zawsze, a mapowanie zostaje do M2.
- **Format modułów (S04):** `PT_DYNAMIC` i `PT_SCE_DYNLIBDATA` nie leżą w żadnym mapowanym segmencie,
  więc kernel czyta je z pliku; `PT_SCE_RELRO` jest mapowany, choć nie jest `PT_LOAD`; brak tagu
  `DT_INIT` oznacza brak init (wartość 0 jest poprawna); moduł odwołuje się do własnego eksportu jako
  do niezdefiniowanego symbolu z id modułu 0.
- **NID:** pierwsze 8 bajtów `SHA-1(nazwa + 518D64A635DED8C1E6B039B1C3E55230)`, little-endian,
  11 znaków base64 w alfabecie `A-Za-z0-9+-` (orbsdk `tools/nids/nid.py`, orbatlas `atlas-shared`).
- **Format modułu Orbis:** `PT_SCE_DYNLIBDATA` (0x61000000) zawiera tablice dynamiczne,
  `PT_SCE_RELRO` (0x61000010) to RELRO, `PT_SCE_PROCPARAM` (0x61000001) i `PT_SCE_MODULEPARAM`
  (0x61000002) to parametry. Tagi `DT_SCE_*` od 0x61000007 do 0x6100003F; `DT_SCE_PLTREL` i
  `DT_SCE_PLTRELSZ` są zamienione względem kolejności numeracji (orbatlas `atlas-shared/src/sce.rs`).
- **Start procesu (S05 (`op-5ry.9`), `docs/research/s05-init-libkernel.md`):** prawdziwy libkernel
  11.00 przechodzi w VM całą inicjalizację (30 kroków, 43 numery syscalli) i woła `main` pustego
  programu orbsdk. Wymagania wobec loadera, każde było w VM błędem krytycznym:
  - `exec` ładuje libkernel sam i startuje w jego wejściu, a nie w wejściu pliku wykonywalnego;
  - 599 przetwarza `DT_NEEDED` wszystkich obiektów załadowanych przy `exec`, także libkernel
    (libkernel zależy od `libSceLibcInternal`);
  - import bez eksportu nie przerywa ładowania: `libSceLibcInternal` importuje `fork` i 9 innych
    symboli, których libkernel nie eksportuje. Polityka niżej („Import bez dostawcy”);
  - po 599 i `call_preloaded_init` libkernel woła 596, a `libSceSysmodule` dociąga 27 modułów z
    `/system/common/lib` przez 594;
  - init libc (`libSceLibcInternal`) to 3 kroki przed `module_start`: preinit (mutex Atexit,
    `_sceLibcParam` z procparam), 4 konstruktory, potem `module_start`.
- **Import bez dostawcy (op-s98.6, `docs/research/m2-unresolved-imports.md`):** zmierzone na PS4
  11.00 (`tests/experiments/m2_unresolved.app.expected`, 10/10 wartości). Silny (`STB_GLOBAL`)
  `R_X86_64_JUMP_SLOT` bez eksportu nie przerywa 599; slot dostaje
  `0xeffffffe00000000 | i`, gdzie `i` to indeks relokacji w `DT_SCE_JMPREL` liczony od 0, osobno dla
  każdego obiektu. Adres jest niekanoniczny: u nas wywołanie kończy się #GP i SIGBUS w procesie, który je
  wywołał. Import danych, słaby (`STB_WEAK`) i każde inne wiązanie dalej dają `ENOENT`. Sloty
  z wartownikiem nie są wiązane ponownie po późniejszym 594 dostawcy ani po powtórnym 599 —
  założenie bez pomiaru na konsoli, przypięte testem; eksperyment do jego sprawdzenia opisuje notatka.
- **Ścieżka modułów systemowych (op-gf6.11, `docs/research/m3-sandbox-path.md`):** libkernel
  ładuje Sysmodule (i warunkowo UBSan) z `/system/common/lib`, gdy 585 `is_in_sandbox` daje 0,
  a z `/<słowo>/common/lib` (słowo z 602) w sandboxie. Proces Sony dostaje dziś 585 = 0 (wartość
  w `rax`) i 602 z selektorem 0 zapisuje pusty tekst; układ argumentów 602 (selektor, bufor,
  `size_t *` długość) pochodzi z odczytu libkernel, reszta semantyki 602 to założenie. Wariantu
  sandboxowego z losowym słowem nie odtwarzamy; sandbox tytułu to jail (rozdział 07).
- **Szukanie `DT_NEEDED` (op-s98.20, `docs/research/m2-priv-lib-path.md`):** katalog programu,
  `<katalog programu>/sce_module/`, `/system/common/lib/`, `/system/priv/lib/`. W 11.00 12 zależności
  modułów `common` leży tylko w `priv` (np. `libSceDipsw`), a żadna nazwa pliku nie występuje w obu
  katalogach. Kolejność na konsoli nie jest zmierzona; Sysmodule sam ładuje moduły z `priv` jawną
  ścieżką przed `common`.
- **593 `get_module_info` (op-s98.19, `docs/research/m2-module-info.md`):** wynik 0x160 B (pomiar
  rozmiaru na PS4 11.00): `size`@0, nazwa[256]@8, 4 segmenty po 16 B @0x108 (ten sam układ i kodowanie
  ochrony co 608), liczba segmentów @0x148, odcisk[20] @0x14c. Wypełniany z tych samych danych modułu
  co 608, pod blokadą współdzieloną, `copyout` po jej zwolnieniu. Sysmodule ustawia rozmiar 0x160
  i czyta tylko nazwę; znaczenie reszty pól, źródło odcisku i kody błędów to założenia.
- **Format PS5 (S12):** ten sam loader z drugą tablicą: inna funkcja „adres → offset w pliku”, numery
  tagów PS5, pominięty `PT_LOAD` bez uprawnień, `PT_GNU_RELRO`. Format wybiera się per obraz
  (`PT_SCE_DYNLIBDATA` obecny → PS4). Szczegóły w rozdziale 14.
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

- `exec` pliku `0xFE10` z `PT_SCE_PROCPARAM` → kernel mapuje plik wykonywalny i libkernel, a proces
  startuje w punkcie wejścia **libkernel**, z `AT_ENTRY` = wejście pliku wykonywalnego w auxv. Resztę
  (zależności, relokacje) libkernel zleca przez 599 i 596.
- `dynlib_load_prx(path, …)` → uchwyt modułu; zależności ładowane od liści, z obsługą cykli (np.
  libc ↔ libSceFios2, znane z unemups4).
- Relokacje: pełny zestaw x86-64, w tym `R_X86_64_DTPMOD64`, `DTPOFF64`, `TPOFF64`.
- TLS należy do libkernel: TCB ze wskaźnikiem na siebie pod `%fs:0`, DTV pod `%fs:8`,
  `__tls_get_addr` bez syscalla, statyczny TLS pliku wykonywalnego pod
  `tp − round_up(tls_size, tls_align)` (zgodne z pomiarem orbsdk na 11.00). Kernel podaje tylko
  `tls_index`, `tls_init_*` i `tls_offset` (dla pliku wykonywalnego) w 608, a `fsbase` ustawia
  libkernel przez `sysarch` (165).
- Ryzyka implementacji: zapis kernela do mapowań użytkownika (TEXTREL tylko na prywatnych kopiach),
  relokacje przekraczające granicę strony, późne wiązanie w RELRO przy działających wątkach,
  kolejność blokad (sx, vnode, map) przy unload i fork, wrogie obrazy (parser do fuzzowania).

## Czego nie robimy

- Nie odszyfrowujemy SELF. Loader przyjmuje odszyfrowane ELF-y oraz wąski, jawny profil fake SELF
  z OpenOrbis (homebrew), czytany z vnode z walidacją każdego zakresu przed podmianą przestrzeni
  adresowej; zaszyfrowany SELF z konsoli jest odrzucany z `ENOEXEC` (decyzja właściciela
  2026-10-19, op-s98.1, `docs/research/m2-self-entry.md`, poprawka ADR-000).
  Profil obejmuje dokładne duplikaty PT_LOAD (identyczny nagłówek i bajty), które generator
  OpenOrbis tworzy w modułach tytułu z `/app0/sce_module`: kanoniczny jest nagłówek o najniższym
  indeksie, duplikat staje się PT_NULL; każde inne nakładanie zakresów jest odrzucane (op-s98.22,
  `docs/research/m2-self-overlap.md`).
- Nie mamy rtld w userspace ani helpera.
- Nie ładujemy modułów z repozytorium; moduły Sony są poza repozytorium (ADR-000).

## Niewiadome

- Podział pracy kernel/libkernel i koszt relokacji w kernelu: S04 (`op-5ry.8`).
- Czy konsola wiąże ponownie slot z wartownikiem po późniejszym załadowaniu dostawcy (op-s98.6).

## Źródła

- ps4-abi `measured/libkernel.json`; ps4-abi-console-run `abi-core/runtime/ps4abi.c`.
- orbsdk `tools/orbis-elf.py`, `runtime/crt/crt1.c`, `runtime/crt/crtlib.c`, `.backlog/docs/toolchain/doc-22`.
- unemups4 `crates/loader` (`dynamic.rs`, `linker.rs`, `image.rs`, `nid.rs`), `crates/kernel/src/thread.rs`.

## Start procesu (op-s98.1)

Dynamiczny exec Orbis mapuje plik wykonywalny i aplikacyjny `libkernel` z
`/system/common/lib/libkernel.sprx` wewnątrz korzenia procesu (oba z referencją „text” przez cały
odczyt), startuje w wejściu libkernel z `AT_ENTRY` pliku wykonywalnego i `AT_BASE` libkernel,
rejestruje libkernel z uchwytem 8193 (jak na konsoli; ostatnie 595 daje `EBUSY`). Obraz bez tabel
dynamicznych zachowuje bezpośrednie wejście. Strukturalne błędy obrazu dają `ENOEXEC` przed
zniszczeniem starej przestrzeni adresowej (wspólny wybór segmentu kodu dla preflightu i loadera);
pozostałe kontrole tylko-PHDR do przeniesienia: `op-s98.18`. Ustawienie `p_sysent` poprzedza
`exec_map_stack`, a stały stos 2 MiB powstaje przed kopiowaniem argumentów i auxv (op-s98.14).
