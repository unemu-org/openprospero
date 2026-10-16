# S04: kontrakt dynlib, podział kernel/libkernel i prototyp loadera w kernelu

Spike `op-5ry.8`. Data: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
gałąź `spike/s04` od `142be2d`.

Oznaczenia:

- **MEASURED**: pomiar w orbdata albo zapisany przebieg na konsoli.
- **READ**: przeczytane w deasemblacji libkernel 11.00 albo w źródłach i dokumentach.
- **ASSUMED**: wniosek, który nie został sprawdzony.

Adresy to adresy wirtualne `libkernel.sprx` 11.00 (offset w pliku = adres + 0x4000). Nie ma tu
kodu ani bajtów Sony, tylko opis zachowania. Deasemblację zrobił lokalnie agent badawczy na
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/libkernel.sprx`.

## Wynik w skrócie

**Dynlib w kernelu (ADR-004) potwierdzony.** Dowody wskazują to jednoznacznie:

1. **Libkernel 11.00 nie ma żadnego kodu relokacji ani rozwiązywania symboli** (READ). Nie ma pętli
   relokacji, tablicy haszującej, trampoliny lazy binding ani stringów „reloc” poza
   „processing copy relocations.”. Pierwszą rzeczą, którą robi wejście libkernel (0x286c8), jest
   syscall **599** `dynlib_process_needed_and_relocate`. Potem, przed inicjalizacją, robi tylko
   **596** `dynlib_do_copy_relocations`. Moduły ładowane później wracają z **594** już
   zrelokowane (doc-15: „relocations applied”, MEASURED na konsoli). Mapowanie, wiązanie symboli
   po NID i relokacje robi więc kernel Sony. Wariant z helperem w userspace musiałby udawać kernel,
   a tego libkernel nie potrzebuje.
2. **Prototyp w kernelu FreeBSD działa i jest mały.** Własny plik wykonywalny 0xFE10 importuje po
   NID funkcję z własnego modułu 0xFE18, ma zmienną TLS i `DT_INIT` modułu. Wszystko przechodzi
   w VM (`tests/orbis/run.py`: **28/28**, w tym 8 nowych sprawdzeń). Kod kernela to około
   **1220 linii** C bez komentarzy i pustych linii; pełny kontrakt szacuję na **2,8–3,2 tys.**
   (sekcja „Rozmiar”).
3. **Część po stronie userspace istnieje i należy do libkernel, nie do kernela** (READ). Chodzi
   o listę modułów (z 592 i 608), cały TLS (TCB, DTV pod `%fs:8`, `__tls_get_addr` bez syscalla)
   i wszystkie wywołania `DT_INIT`/`DT_FINI` w postaci `init(args, argp, module_start)`. Rozdział
   04 („loader woła DT_INIT…”, „TLS: … DTV pod `%fs:8`”) trzeba więc uściślić. Kernel daje dane
   (608, 649), a libkernel woła i alokuje.

Plan B (helper w userspace) nie jest potrzebny. Za nim nie przemawia nic: relokacje i symbole
w kernelu to najprostsza część prototypu (około 400 linii), a nie najtrudniejsza.

## 1. Podział odpowiedzialności (11.00)

| Zadanie | Kernel | libkernel (userspace) | Dowód |
|---|---|---|---|
| Mapowanie eboot i libkernel przy exec | mapuje oba; startuje proces w wejściu **libkernel** (`e_entry` 0x286c8), nie eboot; `rdi` = stos FreeBSD (argc, argv, envp, auxv); auxv musi mieć `AT_ENTRY` = wejście eboot | — | READ 0x286c8, 0x29780 (bez `AT_ENTRY` → `int 0x44`); MEASURED doc-19 („ap … 1 argv 0 0 3”) |
| Ładowanie DT_NEEDED na starcie | 599 (z nazwy: ładuje potrzebne moduły i relokuje wszystko) | potem sam ładuje libSceSysmodule przez 594 i woła `sceSysmodulePreloadModuleForLibkernel` przez dlsym | READ 0x286d2, 0x2a0ff…0x2a22a; które moduły ładuje 599: ASSUMED |
| Relokacje libkernel | kernel (libkernel ma 195 RELATIVE, 10 R_64, 58 JUMP_SLOT i żadnego kodu relokacji) | brak | READ |
| Relokacje eboot | kernel (599); kopie przez 596 | brak | READ 0x29ea1 |
| Relokacje modułów później | kernel (594 zwraca zrelokowany moduł) | brak; po 594 tylko 608, 649 i init | READ 0x2bb96; MEASURED doc-15 |
| Import po NID (`NID#lib#mod`) | kernel, zachłannie (bez lazy binding) | brak | READ (brak kodu i trampoliny) |
| `dlsym` (591) | kernel; nazwa idzie bez zmian (libkernel jej nie haszuje); libkernel sam podaje i nazwę („module_start”), i tekst NID („BaOKcng8g88”) | `sceKernelDlsym` 0x2c6f0, mapowanie errno | READ 0x2c6f0, 0x2c04d; MEASURED dlsym-2 (uchwyt 0 → ESRCH) |
| Statyczny TLS eboot | podaje `tls_*` w 608; zapisuje TPOFF64 eboot tym samym przesunięciem | alokuje obszar, TCB (`tcb[0]` = tp, `tcb[1]` = DTV), blok pod `tp − round_up(tls_size, tls_align)`, kopiuje `.tdata`, ustawia FS | READ 0x29b4d…0x29e07; MEASURED doc-19 (blok tp−0xa0 dla memsz 0x98, align 32) |
| DTV, `__tls_get_addr` | brak | całość, bez syscalla; DTV z generacjami | READ 0x289c0; MEASURED (orbdata: brak syscalla) |
| TLS modułów | nadaje `tls_index`, rozwiązuje DTPMOD64 na ten indeks | tylko dynamiczny TLS (moduł nie dostaje statycznego) | READ 0x287e0 (statyczny tylko dla uchwytu 0) |
| `DT_INIT` modułów startowych | podaje `init_proc` w 608 (+0x128) i 649(1) | `init(0, 0, dlsym(h, "module_start"))` w kolejności 592, z pominięciem uchwytu 0 | READ 0x2a440…0x2a532 |
| `DT_INIT` eboot | — | **nie** wołany (uchwyt 0 pomijany); crt eboot robi to sam | READ 0x2a4d8; MEASURED doc-19 |
| `DT_INIT` modułu ładowanego później | — | po 594: `init(args, argp, dlsym(h, "BaOKcng8g88"))`, tylko przy ref_count == 1 | READ 0x2bfe8 |
| `DT_FINI` | — | `StopUnloadModule`: `fini(args, argp, dlsym(h, "KpDMrPHvt3Q"))`, potem 595; przy wyjściu procesu odwrotnie po liście | READ 0x2c390, 0x2a540 |
| `module_start`/`module_stop` | — | nie wołane wprost; woła je `_init`/`_fini` **modułu** przez trzeci argument (rdx) | READ libkernel 0x0…0xa7; zgodne z doc-15 (crtlib orbsdk ignoruje rdx, więc „module_start never called”) |
| Licznik referencji, uchwyty | kernel (608 +0x1a4) | własny licznik w obiektach 0x98 bajtów | READ |

## 2. Syscalle dynlib (wrappery libkernel 11.00)

Stuby (READ) mają postać `mov $nr,%rax; mov %rcx,%r10; syscall; jb → errno`. Stub istnieje dla 591,
592, 593, 594, 595, 596, 598, 599, 608, 649, 656, 659, 660 i 672. **Nie ma** stuba dla 597.

| nr | argumenty (READ) | uwagi |
|---|---|---|
| 591 `dlsym` | `(int handle, const char *name, void **addr)` | nazwa zwykła albo tekst NID; errno 3 = ESRCH |
| 592 `get_list` | `(int *handles, size_t max, size_t *count)` | kolejność = kolejność `DT_INIT`; konsola: 33 wpisy, uchwyty 0, 8193, 2… (MEASURED) |
| 593 `get_info` | `(handle, info)`, `size` = 0x160, nazwa w +8 | reszta nieznana |
| 594 `load_prx` | `(path, flags, int *handle, 0)` | `LoadStartModule` daje flags 0, `…ForSysmodule` daje 0x10000 |
| 595 `unload_prx` | `(handle, flags, 0)` | wołany po `fini` |
| 596 `do_copy_relocations` | `(void)` | raz, po TLS, przed init |
| 598 `get_proc_param` | `(void **param, size_t *size)` | wskaźnik na `PT_SCE_PROCPARAM` eboot |
| 599 `process_needed_and_relocate` | `(void)` | pierwszy syscall procesu |
| 608 `get_info_ex` | `(handle, flags, info)`, `size` = 0x1a8 | układ niżej; flags 1 = start, 2 = unwind |
| 649 `get_obj_member` | `(handle, index, void **out)` | 1 init, 2 fini, 8 parametry modułu |
| 656, 672 | — | tylko stuby, brak wywołań; układ nieznany |
| 659 `get_list2` | jak 592 | konsola: 1 wpis (MEASURED dlsym-2) |
| 660 `get_info2` | `(handle, info)` | brak konsumenta w libkernel; układ nieznany |

Układ 608 (`struct sce_module_info_ex`, `kernel/sys/compat/sce/sce_dynlib.h`, z `_Static_assert`):

| offset | pole |
|---|---|
| 0x000 | `size` |
| 0x008 | `name[256]` |
| 0x108 | `handle` |
| 0x10c | `tls_index` (u16) i flagi w bitach 16–17 |
| 0x110 | `tls_init_addr` |
| 0x118 | `tls_init_size` |
| 0x11c | `tls_size` |
| 0x120 | `tls_offset` |
| 0x124 | `tls_align` |
| 0x128 | `init_proc` |
| 0x130 | `fini_proc` |
| 0x148 | `eh_frame_hdr_addr` |
| 0x150 | `eh_frame_addr` |
| 0x158 | rozmiary eh_frame |
| 0x160 | `segments[4]` {addr, size, prot} |
| 0x1a0 | `segment_count` |
| 0x1a4 | `ref_count` |

Pola 0x138, 0x140 i 0x158 nie są czytane przez libkernel, a ich znaczenie jest nieznane.

### Co libkernel robi wokół 594 i 595 (READ; potrzebne w M2)

- `sceKernelLoadStartModule(path, args, argp, flags, opt, int *res)`: `flags` musi być 0, a `opt`
  NULL (inaczej 0x80020016). Kroki po udanym 594:
  1. Jeśli uchwyt jest już znany, libkernel podnosi swój licznik i kończy.
  2. W przeciwnym razie tworzy obiekt i woła 608(h, 1). Błąd → 595 i 0x80020002.
  3. 649(h, 8) daje parametry modułu. Rozmiar musi być > 0x17, a wersja SDK w +0x10 (po
     maskowaniu) nie większa niż 0x11000000. Inaczej 595 i 0x80020008 albo 0x80020063.
  4. Podbija generację TLS.
  5. Woła init, tylko przy ref_count == 1.
  6. Ujemny wynik init przy SDK ≥ 0x2000000: fini(0, 0, 0), sprzątanie TLS, 595, a wynik to
     0x80020064 albo 0x80020016.
- `sceKernelLoadStartModuleForSysmodule` przekazuje `flags | 0x10000`.
- `sceKernelStopUnloadModule`:
  - uchwyt 0 → 0x80020016;
  - nieznany uchwyt → 0x80020003;
  - przy ref_count == 1: fini, sprzątanie TLS, usunięcie obiektu, 595;
  - inaczej tylko zmniejsza licznik i woła 595.
- `sceKernelGetModuleInfoFromAddr` zwraca strukturę 608 (0x1a8 bajtów). To rozstrzyga pytanie
  orbsdk doc-3 „424 vs 352” (MEASURED-STATIC).
- `dlopen`, `dlsym`, `dlclose` i `dlerror` w libkernel to atrapy (zwracają 0 albo −1).

## 3. Prototyp

### Pliki testowe (zbudowane orbsdk)

Toolchain orbsdk działa na tym Macu: clang 22.1.8, `tools/orbis-elf.py`, `orbis-nids.py stubs`.
Pliki są budowane bez libc i libkernel (`tests/orbis/build.py`, `build_dynlib`):

- `testmod.c` to moduł z eksportami `testmod_add` i `testmod_name_ok`, `_init` (DT_INIT),
  wskaźnikiem wymagającym `R_X86_64_RELATIVE` i wywołaniem własnego eksportu przez PLT
  (`R_X86_64_JUMP_SLOT` do symbolu z modułem 0). Ten ostatni element jest konieczny, bo
  `orbis-elf.py` bez `DT_PLTGOT` odmawia, a moduł bez importów nie ma PLT.
- `main.c` + `start.S` to plik wykonywalny, który importuje oba eksporty (`GLOB_DAT`
  i `JUMP_SLOT` o nazwach `NID#B#B`) i ma dwie zmienne `__thread` (local-exec, `-fPIE`).
  `s04_rtld()` robi to, co rtld libkernel według odczytu: 599, 596, statyczny TLS z danych 608
  (`sysarch(AMD64_SET_FSBASE)`), potem `init(0, 0, dlsym(h, "module_start"))` dla każdego uchwytu
  z 592 oprócz 0.
- Wynik to pliki `.oelf` w formacie Sony: `ET_SCE_EXEC_ASLR`/`ET_SCE_DYNAMIC`, `PT_SCE_DYNLIBDATA`,
  `PT_SCE_RELRO` i symbole `NID#lib#mod`.

Fakty o formacie potwierdzone na tych plikach:

- `PT_DYNAMIC` i `PT_SCE_DYNLIBDATA` **nie leżą w mapowanym segmencie**, więc kernel czyta je
  z pliku.
- `PT_SCE_RELRO` jest mapowany, choć nie jest `PT_LOAD`.
- `DT_INIT` ma wartość 0 (funkcja pod base+0), więc „brak” oznacza brak tagu, a nie zero.
- RELATIVE niesie symbol STT_SECTION bez nazwy z `st_shndx` 0, więc RELATIVE musi ignorować
  symbol.
- Moduł odwołuje się do własnego eksportu przez symbol niezdefiniowany z identyfikatorem modułu 0.

Dwa ostatnie fakty prototyp odkrył jako błędy przy pierwszym uruchomieniu.

### Kernel (`kernel/sys/compat/sce`)

| Plik | Zawartość | Linie (bez komentarzy) |
|---|---|---|
| `sce_dynlib.h` | tagi `DT_SCE_*`, `struct sce_obj`/`sce_proc`, `sce_module_info_ex` z asercjami | 144 |
| `sce_dynlib.c` | tabela obiektów w `p_emuldata`, NID (SHA-1 z kernela), parser obrazu, mapowanie, wyszukiwanie symboli, pętla relokacji (RELATIVE, 64, GLOB_DAT, JMP_SLOT, DTPMOD64, DTPOFF64, TPOFF64) | 664 |
| `sce_dynlib_sys.c` | 591, 592, 594, 595, 596, 598, 599, 608, 649, 659; ładowanie po ścieżce i DT_NEEDED | 318 |
| `imgact_sce.c` | exec przez loader (PIE pod 0x400000, obrazy statyczne z F3 nadal działają) | 92 |

Decyzje prototypu:

- Strony są anonimowe i wypełniane z pliku (bez współdzielenia). Ostateczne prawa dostępu są
  ustawiane od razu; zapisy relokacji idą przez `proc_writemem()`, więc działają na stronach
  tylko do odczytu, także przy późnym wiązaniu.
- Tablica jest zwalniana w `sv_onexit` i `sv_onexec_old`.
- `sysarch` (165) został dodany jako syscall FreeBSD, bo potrzebuje go TLS w userspace.

Zmiany w drzewie FreeBSD poza ADR-011: **żadne**.

### Wynik w VM (`tests/orbis/run.py`, 28/28)

```
dynlib: ok   599 process_needed_and_relocate
dynlib: ok   596 do_copy_relocations
dynlib: ok   608 tls_offset == round_up(tls_size, tls_align)
dynlib: ok   sysarch(AMD64_SET_FSBASE)
dynlib: ok   592 get_list: the executable and testmod
<118>sce.dynlib object handle 0x0 name main tls_index 0x1 tls_offset 0x20 init 0x0 segments 0x2
<118>sce.dynlib object handle 0x1 name testmod tls_index 0x0 tls_offset 0x0 init 0x0 segments 0x2
dynlib: ok   DT_INIT of testmod called once, by user space
dynlib: ok   testmod_add(2, 3) == 1005 (import by NID; DT_INIT ran once before)
dynlib: ok   module relocations: RELATIVE pointer and a JUMP_SLOT to its own export
dynlib: ok   static TLS initialised from .tdata / .tbss is zero / writable
dynlib: ok   591 dlsym(testmod, "testmod_add") == the bound import
dynlib: ok   591 dlsym by NID text
dynlib: ok   591 dlsym of an unknown name fails ESRCH
dynlib: ok   591 dlsym on handle 0 for a module's name fails ESRCH (console: ESRCH)
dynlib: ok   594 load_prx of a loaded module returns its handle
dynlib: ok   608 ref_count 2 after a second 594 / 595 drops it to 1
dynlib: ok   598 get_proc_param / 649 index 1 == 608 init_proc / 659 get_list2
<118>sce.dynlib bind testmod_add testmod+0x10 testmod_name_ok testmod+0x30
<118>sce.dynlib tls tls_value tp-0x20 tls_zero tp-0x1c
```

DTrace widzi `syscall:orbis:dynlib_*`, np. `dynlib_process_needed_and_relocate = 0 errno 0`
i `dynlib_dlsym = -1 errno 3`.

## 4. Porównanie różnicowe

**Wyrocznia własna, uruchomiona.** `tests/orbis/dynlib_oracle.py` to niezależny czytnik
`.oelf` w Pythonie (stdlib, bez kodu wspólnego z kernelem). Z obrazów wylicza, co kernel musi
zgłosić: nazwy modułów, `tls_index`, `tls_offset = round_up(memsz, align)`, `DT_INIT` względem
segmentu, adres eksportu z pasującym NID oraz `tp − &var = tls_offset − st_value`. Wszystkie
4 linie są **równe** wynikom kernela (sprawdzenia „S04 oracle” w `run.py`).

**unemups4: logika przeczytana, nie uruchomiona.** Jego loader jest HLE: nie ładuje prawdziwego
libkernel, nie implementuje 591–672 i nie ma DTV. Uruchomienie go na tym samym module wymagałoby
harnessu z jego `VirtualMemoryManager` (poza limitem czasu). Porównanie z jego algorytmem dla
wartości, które test obserwuje:

| Wielkość | Kernel prototypu | unemups4 (przeczytane) | Zgodność |
|---|---|---|---|
| `testmod_add`, `testmod_name_ok` (względem bazy) | +0x10, +0x30 | szuka po NID (prefiks przed `#`), base + `st_value` → +0x10, +0x30 | tak |
| RELATIVE | B + A | B + A | tak |
| GLOB_DAT/JUMP_SLOT | S | S (addend pomijany) | tak |
| Statyczny TLS eboot | tp − round_up(memsz, align) = tp−0x20; `tls_value` tp−0x20, `tls_zero` tp−0x1c | tp − round_up(memsz, align) | tak |
| DTPMOD64 | `tls_index` modułu | uchwyt modułu | **nie** (unemups4 błędnie; test tego nie dotyka) |
| DTPOFF64/TPOFF64 | `st_value` + A / − offset | placeholder / surowy addend | **nie** (unemups4 ma TODO) |
| Init | `DT_INIT` z 608, w kolejności 592, `init(0, 0, module_start)`, uchwyt 0 pominięty | `e_entry` modułu jako init, od liści, `rdi` = fałszywy pthread | **nie** (konwencja unemups4 nie zgadza się z libkernel) |
| Uchwyty | eboot 0, moduły od 1 | od 1, eboot nie jest 0 | **nie** (konsola: eboot 0) |
| Wyszukiwanie | NID + nazwa biblioteki + moduł z `DT_SCE_*` | tylko NID, pierwsze trafienie z HashMap | zgodne dla unikalnych NID |

Wniosek: tam, gdzie unemups4 implementuje rzecz poprawnie, wyniki się zgadzają. Rozbieżności to
znane braki unemups4 (TLS dynamiczny, init, uchwyty), a nie błędy prototypu. Jako wyrocznia
różnicowa dla relokacji TLS i inicjalizacji unemups4 się nie nadaje; lepsze są eksperymenty na
konsoli.

## 5. Rozmiar i ryzyka

Prototyp: około 1220 linii (wyżej). Rdzeń relokacji i symboli (`sce_resolve`, `sce_apply`,
`sce_dynlib_relocate`, parser tagów) to około 400.

Szacunek pełnego kontraktu, w liniach C kernela:

| Brakuje | ~linii |
|---|---|
| Mapowanie stron pliku copy-on-write (obiekt vnode, `VOP_SET_TEXT`) zamiast kopiowania | 150 |
| Ładowanie libkernel przy exec, wejście w libkernel, auxv z `AT_ENTRY` | 150 |
| `DT_SCE_HASH` zamiast przeszukiwania liniowego | 80 |
| R_X86_64_COPY (596), pozostałe typy relokacji, kontrola TEXTREL | 120 |
| Unload: odmapowanie, liczniki referencji zależności, kolejność, zwalnianie TLS index | 250 |
| RELRO po późnym wiązaniu, prawa dostępu segmentów | 60 |
| Ścieżki błędów i sprzątanie po częściowym załadowaniu | 150 |
| Ścieżki wyszukiwania i sandbox (`/app0`, `/system/common/lib`, `randomized_path` 602) | 150 |
| 593, 656, 660, 672, inne indeksy 649, warianty flag 608 | 250 |
| Parametry modułu i SDK (sprawdzenia z 594), fingerprint | 80 |
| `fork` procesu Sony (kopiowanie tabeli), wątki | 120 |
| **Razem** | **≈ 1560 → całość 2,8–3,2 tys.** |

To więcej niż „1–2 tys.” z hipotezy, ale sam rdzeń relokacji mieści się w niej z zapasem; reszta
to obsługa życia modułów i ścieżki błędów. Format PS5 to osobna gałąź (S12) i nie jest tu liczony.

Ryzyka (od najpoważniejszego):

1. **Zapis do pamięci użytkownika z kernela.** `proc_writemem()` wymusza zapis przez
   `vm_fault(VM_PROT_COPY)`, więc działa na RO i RX. Ta sama ścieżka służy debuggerom, przez co
   jest dobrze przetestowana, ale relokacje tworzą prywatne kopie stron tekstu (TEXTREL). Przy
   mapowaniu COW trzeba pilnować, żeby nie pisać w obiekt vnode.
2. **Relokacje przekraczające granicę strony.** `proc_writemem` obsługuje je, bo zapisuje przez
   uio. Przy własnej szybkiej ścieżce (mapowanie stron w kernelu) to częsty błąd.
3. **RELRO i późne wiązanie.** 594 może wiązać importy już działającego obiektu (eboot importujący
   z modułu ładowanego później). Prototyp pisze przez RO, więc RELRO zostaje RO, ale trzeba to
   zrobić atomowo względem innych wątków procesu.
4. **Blokady.** Jedna `sx` na proces trzymana przez I/O z pliku (`vn_rdwr`) i `vm_map_*`. Kolejność
   blokad (sx → vnode → mapa) trzeba ustalić, zanim dojdzie unload i `fork`.
5. **Wrogi obraz.** Każdy offset z `PT_SCE_DYNLIBDATA` jest sprawdzany co do granic (prototyp to
   robi). Limity rozmiaru są już w kodzie; pełny loader potrzebuje fuzzingu parsera.
6. **Zgodność z libkernel.** Te same formuły po obu stronach (np. `tls_offset`). Rozjazd daje cichy
   błąd TLS. Prototyp ma sprawdzenie `608 tls_offset == round_up(…)` i wyrocznię.

## 6. Eksperymenty na konsolę (`tests/experiments/`, oczekiwane wyniki puste)

Wszystkie budują się regułami ps4-abi (bez relokacji i bez bajtów zapisywalnych; sprawdzone przez
`build.py`):

- `dynlib_list.c` (E2/E4/E5): kolejność 592; dla każdego uchwytu 608(h, 1) z nazwą, `tls_index`
  i flagami, polami TLS, init/fini względem segmentu, liczbą segmentów i `ref_count`; 649(h, 0..12)
  dla trzech pierwszych; ile bajtów zapisują 660 i 593.
- `dynlib_dlsym_forms.c` (E1): czy 591 przyjmuje „module_start”, „BaOKcng8g88”,
  „BaOKcng8g88#A#A”, nazwę eksportu i jej NID.
- `dynlib_loadstart.c` (E7, b3): surowe 594 na `libSceRandom.sprx` (bez init), potem wywołanie
  `sceRandomGetRandomNumber`. Działa tylko, jeśli kernel zrelokował moduł przed jakimkolwiek
  `DT_INIT`. Do tego `ref_count` po drugim 594 i dwa 595.
- `dynlib_common.h`: syscall z czterema argumentami (r10) i układ 608.

Dalsze, opisane, ale niezaimplementowane:

- E3: które moduły ładuje 599 (porównanie eboot z DT_NEEDED i bez).
- E8: `DT_FINI` eboot przy wyjściu.
- E9: TPOFF64 w PRX.
- E10: `p_align` w `tls_offset`.

## 7. Konflikty z architekturą

1. **Rozdział 04, Decyzje, „Inicjalizacja: loader woła `DT_INIT`/`DT_FINI` pliku wykonywalnego
   i nie woła `module_start`”.** To nieprecyzyjne. Woła libkernel w userspace, nie kernel. **Nie
   woła** `DT_INIT` pliku wykonywalnego (uchwyt 0 jest pomijany; crt eboot inicjalizuje się sam).
   `DT_INIT` modułów dostaje `module_start` jako trzeci argument i to `_init` modułu go woła;
   `DT_FINI` eboot jest wołany przy wyjściu. Proponowane zdanie: „Kernel mapuje, wiąże i relokuje
   (599, 594, 596) i podaje `init`/`fini` w 608/649; libkernel woła `init(args, argp,
   module_start)` każdego modułu poza plikiem wykonywalnym, w kolejności 592, a `fini` przy
   zwalnianiu i wyjściu”.
2. **Rozdział 04, Interfejsy („kernel mapuje plik i libkernel, wykonuje relokacje libkernel,
   ustawia TLS, skacze do punktu wejścia”).** TLS ustawia libkernel, nie kernel, a skok jest do
   wejścia **libkernel** z `AT_ENTRY` w auxv. Proponowane zdanie: „exec: kernel mapuje eboot
   i libkernel, startuje w wejściu libkernel z auxv (`AT_ENTRY` = wejście eboot); libkernel woła
   599, 596, buduje TLS i wołania init”.
3. **Rozdział 04, tabela kontraktu.** Brakuje 592, 596, 599 i 608 (używane przez libkernel),
   a 656, 660 i 672 nie mają konsumenta w libkernel. 592 i 608 są w praktyce ważniejsze niż 659
   i 660.
4. **Rozdział 11.** Fakty o 596 i 599 nie mają rekordu w orbdata, bo żaden eksport ich nie
   osiąga. W `contracts/` zapisałem je jako `read:libkernel.sprx@11.00#<adres>`. To nowy rodzaj
   kotwicy, który wymaga decyzji: odczyt deasemblacji jako źródło faktu albo pomiar w orbdata.
5. **Rozdział 06.** `sysarch` (165) jest potrzebny w personality od pierwszego procesu z TLS.
6. **ADR-011.** Brak nowych zmian w drzewie FreeBSD.
7. **Generator (op-bmr.6).** Nazwy `dynlib_*` nie kolidują z natywnymi, więc sondy są czytelne
   (`syscall:orbis:dynlib_dlsym`). Prefiks `orbis_` dotyczy tylko kolizji.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`. Potrzebny jest orbsdk z `build/` (toolchain, `orbis-elf.py`)
albo zbudowane wcześniej `dynlib/`.

## Czas

Około 3 godzin przy limicie 7 dni.
