op-s98.1 design: done

# M2 — fake SELF i wejście procesu przez libkernel

Projekt z 2026-10-19, gałąź `m2/self-entry`. Implementacja: sekcja 7. Sekcje 1–6 zachowują
historyczny zapis projektu, w tym ówczesne propozycje decyzji i testów. Obejmuje blokery 1 i 2
z [S98.17](s98-17-eboot-blockers.md), a dla blokera 3a określa wymagany interfejs z `op-s98.2`.
Polityka nierozwiązanych importów pozostaje w `op-s98.6`.

**Rekomendacja:** ograniczony czytnik jawnego fake SELF w `sys/compat/sce`, używany przez
`imgact_sce` i istniejący loader vnode. Bez odtwarzania całego pliku ELF, kryptografii i rtld
FreeBSD. Dynamiczny executable otrzymuje dwa obiekty z exec: executable pod uchwytem 0 oraz
`/system/common/lib/libkernel.sprx` pod zarezerwowanym uchwytem 8193. RIP wskazuje wejście
libkernel; `AT_ENTRY` wskazuje wejście executable, `AT_BASE` bazę libkernel. Rozpoznane obrazy
statyczne bez obu tabel dynamicznych zachowują bezpośrednie wejście i nie wymagają libkernel.

To propozycja zmiany zakazu parsera SELF w rozdziale 04, do decyzji nadzorcy. Nie zmieniono
`docs/architecture` ani ADR. Parser kontenera nie oznacza obsługi zaszyfrowanych retail SELF.

## 1. Źródła i granice dowodu

Przeczytano [S98.17, zwłaszcza 1/3/6/7](s98-17-eboot-blockers.md),
[rozdział 04](../architecture/04-loader-dynlib.md),
[rozdział 14](../architecture/14-prospero.md), [S04](s04-dynlib.md),
[S05](s05-init-libkernel.md), [S17](s17-systrace-orbis.md),
[utwardzenie dynlib](harden-dynlib.md),
[S07/op-s98.14](s07-16k-boundaries.md), `imgact_sce.c`, `sce_dynlib*.c`,
`orbis_sysvec.c` oraz `tests/orbis/{build.py,run.py,dynlib_oracle.py,dynlib/}`.
Mechanizm exec sprawdzono także w lokalnym FreeBSD `sys/kern/{kern_exec,imgact_elf}.c`
i `sys/amd64/amd64/exec_machdep.c`.

**READ:** lokalny OpenOrbis `~/.local/opt/openorbis/scripts/make_fself.py`, klasy
`SignedElfFile`, `SignedElfEntry`, `SignedElfExInfo`, oraz `docs/MD/OELF Specification/`
(`PS4 ELF Specification.md` i opis DYNLIBDATA). To skrypt referencyjny i dokumentacja OELF;
źródła użytego binarnego `create-fself-macos` nie są dostarczone w tej instalacji. Nie utożsamiam
ich implementacji. Reguła w `~/src/orbkit-dev/obj/exp-host/CMakeFiles/exp_host.dir/build.make`
potwierdza `create-fself-macos`, wejście `exp_host`, wyjścia `exp_host.oelf` i `eboot.bin`,
PAID `0x3800000000000011`.

**MEASURED, odczyt własnego artefaktu:** nagłówek i wszystkie osiem wpisów kontenera
`~/src/orbkit-dev/obj/exp-host/eboot.bin` odczytano ponownie przez `struct` w Pythonie,
bez uruchamiania pliku. Rozmiar 787776 B, SHA-256
`072fe9765d84e9df4761a9702c7a56efd5b7567d2475e37d8e0d07af84e39d0e`.
Poniżej są opisy pól i wartości liczbowe, bez fragmentów bajtów. Zgodność całych segmentów
z `.oelf` jest wcześniejszym pomiarem S98.17, nie nowym testem runtime.

S05 rozróżnia odczyt kontraktu wejścia od pomiaru inicjalizacji w VM; nie przedstawiam obu jako
nowego pomiaru konsoli. Konsolowe uchwyty pochodzą z
[`dynlib_list.expected`](../../tests/experiments/dynlib_list.expected).
Nie czytano w tej sesji modułów Sony ani danych orbdata; odczytano tylko pin
`contracts/orbdata.lock` (`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`). Ewentualna dalsza
weryfikacja orbdata ma używać wyłącznie `git show` tej rewizji, nigdy working tree.

`bd prime` i `bd show op-s98.1` zgłosiły niedostępność lokalnego Dolt:
`openat LOCK: operation not permitted`; `bd show` dodatkowo zgłosił niedostępny plik bramki
we wspólnym checkout. Nie zmieniono statusu zadania. Nie wykonano builda, testów VM,
`tools/check.sh`, sieci ani kontaktu z konsolą. Nie utworzono binariów ani kopii modułów.

## 2. Układ fake SELF i jego walidacja

### 2.1. Nagłówki i wpisy

Pola są little-endian. Nagłówek główny ma 0x20 B; tabela zaczyna się bezpośrednio po nim.

| Offset | Pole | Rozmiar | Własny `eboot.bin` |
|---|---|---:|---|
| 0x00 | magic | u32 | `0x1d3d154f` |
| 0x04 | version | u8 | 0 |
| 0x05 | mode | u8 | 1 |
| 0x06 | endian | u8 | 1 |
| 0x07 | attributes | u8 | 0x12 |
| 0x08 | key_type | u32 | 0x101 |
| 0x0c | header_size | u16 | 0x400 |
| 0x0e | meta_size | u16 | 0x3d0 |
| 0x10 | file_size | u64 | 787776 |
| 0x18 | num_entries | u16 | 8 |
| 0x1a | flags | u16 | 0x22 |
| 0x1c | reserved | u32 | 0 |

Każdy wpis tabeli ma 0x20 B: `properties` u64 na +0, `offset` u64 na +8,
`filesz` u64 na +0x10, `memsz` u64 na +0x18. **`memsz` wpisu SELF opisuje dane kontenera,
nie rozmiar BSS z ELF.** W tym profilu `filesz == memsz == p_filesz` wpisu danych.

`properties`: bit 0 order, 1 encrypted, 2 signed, 3 compressed; bity 8–10 window bits,
11 has_blocks, 12–15 wykładnik rozmiaru bloku względem 4 KiB, 16 has_digests,
17 has_extents; bity 20–35 indeks. Dla danych indeks wskazuje PHDR; dla metadata
referencyjny skrypt wpisuje numer powiązanego wpisu danych SELF. Nie wolno interpretować
indeksu metadata jako indeksu PHDR ani samego bitu 20 jako niezależnej flagi typu wpisu.
W tym pliku są cztery pary: signed+digests metadata oraz signed+blocks dane, bloki 16 KiB,
bez szyfrowania, kompresji i extents. Nieznane kombinacje odrzucamy.

| Wpis metadata / danych | Offset metadata / rozmiar | PHDR danych | Offset danych SELF | filesz danych |
|---|---|---:|---:|---:|
| 0 / 1 | 0x7d0 / 0x540 | 0, LOAD RX | 0xd10 | 0xa8000 |
| 2 / 3 | 0xa8d10 / 0x60 | 1, SCE_RELRO | 0xa8d70 | 0xc000 |
| 4 / 5 | 0xb4d70 / 0x20 | 2, LOAD RW | 0xb4d90 | 0x750 |
| 6 / 7 | 0xb54e0 / 0x60 | 9, DYNLIBDATA | 0xb5540 | 0xb000 |

ELF zaczyna się w `E = 0x20 + num_entries * 0x20`, tutaj 0x120. Jego nagłówek ma 0x40 B,
`e_phoff=0x40`, `e_phentsize=0x38`, `e_phnum=10`, `e_type=0xfe10`, `e_entry=0x6f168`.
To kopia nagłówków, **nie cały ELF doklejony po prefiksie**. Wirtualne offsety ELF czterech
segmentów danych to odpowiednio 0x4000, 0xac000, 0xb8000 i 0x10bba8.

Za nagłówkami, po wyrównaniu do 16 B, leży extended info 0x40 B:
PAID u64, ptype u64, app_version u64, fw_version u64, digest 32 B. Tutaj offset 0x390,
ptype 1 (fake), wersje 0. Następny control block NPDRM ma 0x30 B, więc koniec to 0x400.
Skrypt rezerwuje dalej po 0x50 B metadata na wpis, footer 0x50 B oraz signature 0x100 B:
`meta_size = num_entries * 0x50 + 0x50 + 0x100`, tutaj 0x3d0. Dane zaczynają się po
`header_size + meta_size = 0x7d0`; payloady i metadata segmentów mają osobne zakresy z tabeli.
Digest, podpis, PAID i control block nie są weryfikacją pochodzenia ani źródłem uprawnień.

### 2.2. Walidacja przed użyciem

Proponowany pierwszy profil to dokładnie jawny fake SELF powyższej rodziny OpenOrbis.
Obsługa kolejnych wariantów wymaga osobnych własnych fixture; nie rozluźniamy walidacji
na podstawie nazwy pliku. Limity projektowe, nie pomiar Sony: najwyżej 64 PHDR i 128 wpisów
SELF (dwie pozycje na PHDR), logiczny zakres plikowy ELF najwyżej 1 GiB. Zachowujemy obecne
limity dynlib, symboli, relokacji, TLS i mapowanego obrazu.

1. `VOP_GETATTR`: zwykły plik, nieujemny rozmiar, co najmniej 0x20 B. Każde czytanie musi
   zwrócić cały żądany zakres; krótki odczyt/truncation nie staje się zerami. `file_size`
   musi być równy rzeczywistemu rozmiarowi; nie alokujemy bufora tego rozmiaru.
2. Dla każdego fizycznego zakresu `(off, len)` najpierw `off <= size`, potem
   `len <= size - off`; przed konwersją sprawdzić `off_t`, `size_t` i limit długości
   pojedynczego odczytu. Mnożenia, sumy oraz wyrównania liczyć dopiero po kontroli przepełnień.
3. Sprawdzić profil nagłówka, reserved, liczbę wpisów i cały zakres tabeli. `E`, nagłówek
   ELF, `e_phoff + e_phnum * e_phentsize`, wyrównane extended info i control block muszą
   mieścić się w `header_size`. Dla pierwszego profilu wymagać układu i rozmiarów zgodnych
   z formułami w 2.1; `header_size + meta_size` musi mieścić się w pliku. Footer i signature
   pozostają nieinterpretowane, lecz ich zakres nie może wyjść poza zadeklarowane metadata.
4. ELF64 LE AMD64, aktualne wersje ELF i rozmiary nagłówków; exec tylko FE00/FE10
   z PROCPARAM, moduł FE18. Odczytać PHDR z vnode, bez założenia, że całość mieści się
   w pierwszej stronie `image_header`. Nie podążać za `e_shoff`, nie czytać sekcji ani debug;
   ich offsety nie są wejściem do żadnej operacji loadera.
5. Każdy wpis SELF, także metadata: kontrola fizycznego zakresu, wyrównania 16 B, braku
   kolizji z nagłówkiem/metadata głównymi i innymi niepustymi wpisami. Jawne dane:
   `filesz == memsz`; rozmiar musi odpowiadać PHDR. Metadata: poprawne powiązanie z jednym
   wpisem danych i rozmiar `0x20 * ceil(p_filesz / 0x4000)` bez przepełnienia.
   Nie skanować payloadu w poszukiwaniu magic ELF.
6. Dane: indeks PHDR w zakresie, bez duplikatów; dokładnie jeden dostawca dla każdego
   niepustego LOAD/RELRO/DYNLIBDATA wymaganego przez ten profil. Inne samodzielne segmenty
   kontenera (np. COMMENT/VERSION), extents, kompresja, nieznane bity: w pierwszym profilu
   `ENOEXEC`. Puste segmenty nie wymagają odczytu, ich offsety nadal muszą być w limicie
   logicznego pliku; nie wolno używać ich do rozszerzania zakresu ani alokacji.
7. Każdy niepusty zakres PHDR musi mieć pokrycie w logicznym widoku ELF: własny wpis danych
   albo jednoznaczny podzakres dostarczonego segmentu. PROCPARAM, TLS, INTERP, EH_FRAME
   mogą nakładać się na segment nadrzędny; to nie jest duplikat wpisu SELF. `PT_DYNAMIC`
   może leżeć w DYNLIBDATA poza LOAD. Brak pokrycia, przepełnienie lub niejednoznaczność
   to `ENOEXEC`. Nie porównywać `p_offset` ELF z fizycznym rozmiarem SELF: są to różne osie.
8. Dalej obowiązuje utwardzony parser: LOAD/RELRO na granicach 16 KiB w **ELF** i VA,
   rozłączne po zaokrągleniu, `p_filesz <= p_memsz`, poprawne zakresy VA po dodaniu bazy,
   parametry/TLS w mapowaniu, tablice w DYNLIBDATA. Offset danych SELF, np. 0xd10,
   nie musi być wyrównany do 16 KiB. Entry obu uruchamianych obiektów musi leżeć
   w wykonywalnym segmencie; sprawdzać dodawanie bazy przed porównaniem.

Rozpoznany kontener z encrypted albo retail profilem odmawia **`ENOEXEC`**, z diagnostyką
`encrypted SELF is unsupported` lub `unsupported SELF profile`. Nie próbujemy deszyfracji,
zewnętrznego helpera ani fallbacku do natywnego ELF. `EAUTH` sugerowałoby przeprowadzoną
weryfikację podpisu, której tu nie ma. Uszkodzony nagłówek rozpoznanego SELF również daje
`ENOEXEC`; tylko brak magic obsługiwanego formatu pozwala aktywatorowi zwrócić −1.
Oryginalny błąd I/O należy zachować; błędy VFS (np. `EACCES`, `ENOENT`) nie są błędami formatu.

### 2.3. Gdzie odpakowujemy

| Wariant | Mechanizm i koszt | Konsekwencja |
|---|---|---|
| Kernel — rekomendowany | `imgact_sce` rozpoznaje kontener, ograniczony czytnik w `compat/sce` tłumaczy odczyty loadera z offsetów ELF na vnode | `execve` niezmienionego `eboot.bin`; nowa powierzchnia parsera wymaga walidacji powyżej i korekty rozdziału 04 |
| Narzędzie przed instalacją | Parser hosta sprawdza te same zakresy, odtwarza nagłówki i segmenty pod `p_offset` w zwykłym ELF, usuwa nieodtworzone odwołania do sekcji | Mniejszy kernel, zgodność z dzisiejszym rozdziałem 04; uruchamiany plik jest po konwersji, więc nie zalicza bezpośredniego exec oryginalnego SELF |

Kernel nie tworzy pliku tymczasowego, nowego vnode ani pełnego bufora `.oelf`. Ma mały,
niezmienny opis źródła: nagłówki, ograniczoną tabelę zakresów i vnode. Dla plain ELF odczyt
jest bezpośredni; dla SELF żądanie z zakresu PHDR `j` trafia pod
`self_entry.offset + (elf_offset - phdr[j].p_offset)`. Nagłówki mają własny zakres w kontenerze.
Czytnik obsługuje tylko pokryte zakresy i odmawia czytania dziur. Ten sam opis musi obsłużyć
LOAD, DYNAMIC i DYNLIBDATA; samo przesunięcie nagłówka w `imgact_sce` nie wystarczy.
To lokalna zmiana źródła odczytów `sce_dynlib_load`, bez nowego haka FreeBSD (ADR-010).
594 może używać tego samego czytnika dla dozwolonego profilu modułu; nie dostaje luźniejszego
parsera. Pliki Sony w części B pozostają odszyfrowanymi ELF-ami poza repozytorium.

## 3. Exec przez libkernel

### 3.1. Wybór obrazu i ścieżka gościa

Pierwszy profil Orbis: **dynamiczny** executable (obecne DYNAMIC i DYNLIBDATA) zawsze ładuje
`/system/common/lib/libkernel.sprx`. Brak jednego z tych dwóch segmentów jest błędem,
nie przejściem na tryb statyczny. Oba nieobecne: zachować obecną ścieżkę statycznych własnych
obrazów `tests/orbis/images`, `AT_BASE=0`, RIP=`AT_ENTRY`. Nie wprowadzać globalnego tunable
omijającego libkernel dla obrazu dynamicznego. `PT_INTERP` z OpenOrbis nie wybiera
`/libexec/ld-elf.so.1`; to nie jest kontrakt rtld FreeBSD.

Ścieżka oznacza **plik w gościu**, dostarczony do lokalnego obrazu przez nadzorcę.
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib` to wyłącznie źródło hosta dla części B,
nigdy ścieżka zaszyta w kernelu. Używamy `namei`/`vn_open_vnode` jak
`sce_dynlib_load_path`, z bieżącym root/jail i credentials. Absolutna ścieżka jest względna
do korzenia procesu; nie wolno omijać jaila ani przechodzić do hosta. VREG, odczyt i brak
`MNT_NOEXEC` sprawdzać przed otwarciem, symetrycznie do 594. Nie wybierać libkernel z argv,
zmiennej środowiska, INTERP ani katalogu executable.

Pierwszy obraz B powinien być niesandboxowany (`585=0`, spójne zachowanie 602 jako osobna
praca M3), z bibliotekami pod `/system/common/lib`. Dla jaila/sandboxa nadzorca udostępnia ten
sam katalog **wewnątrz** jego root; jeżeli później 585/602 ogłaszają randomized path,
`/<word>/common/lib` musi wskazywać ten sam zestaw, a wyszukiwanie needed korzystać z tej samej
konfiguracji procesu. Kernel nie zgaduje słowa i nie pyta userspace podczas exec. Brak
ustalonego aliasu oznacza błąd ścieżki; pełne tworzenie sandboxa nie należy do tego zadania.

### 3.2. Obiekty i uchwyty

Ładujemy najpierw executable (`is_exec=true`), potem libkernel (`is_exec=false`, FE18).
Nie relokujemy w exec i nie wywołujemy init. Oba dynamiczne obiekty pozostają `pending`
do pierwszego 599. Wspólna tablica zawiera je w kolejności `[executable, libkernel]`.
598 nadal wskazuje PROCPARAM executable; 608/649 libkernel opisują jego własne segmenty
i MODULEPARAM. TLS-index jest niezależny od handle — nie wpisujemy do DTV liczby 8193.

Konsola: `dynlib_list.expected` pokazuje `eboot.bin` h=0, **`libkernel_sys.sprx` h=8193**,
potem libc h=2. Jest to proces systemowy; nie dowodzi nazwy wariantu ani całej numeracji gry.
S05 używał aplikacyjnego `libkernel.sprx`. Rekomenduję 8193 jako jawnie zarezerwowany handle
roli libkernel również dla tego profilu aplikacji, z potwierdzeniem wariantu przez nadzorcę.
Nie wywodzimy z 8193 ogólnej reguły kodowania uchwytów ani nie kopiujemy konsolowych refs=3.

Loader potrzebuje jawnej roli obiektu exec-libkernel, zamiast „pierwszy zwykły moduł + zmiana
handle po publikacji”. Zwykły alokator nadal zaczyna od 1 i pomija 0 oraz 8193, sprawdza
kolizję i przepełnienie; nie przesuwamy wszystkich kolejnych uchwytów na 8194. W granicach
obecnych 256 obiektów liczby nadal nie odpowiadają pełnej numeracji konsoli.
Libkernel pozostaje przypięty przez exec: 595 nie może wycofać ostatniej referencji tej roli
(propozycja `EBUSY`, lokalna polityka do zatwierdzenia, nie pomiar Sony).

Needed `libkernel` musi odnaleźć już załadowanego dostawcę po MODULE_INFO; nie wolno otworzyć
drugiej kopii z powodu nazwy `libkernel.prx`, `.sprx` lub innego zapisu ścieżki. Jawne 594
tego samego libkernel również powinno zwrócić ten obiekt, a nie tworzyć drugi runtime/TLS.
Rozstrzyganie wersji MODULE_INFO/IMPORT_LIB dla ogólnych modułów pozostaje luką dynlib;
nie rozszerzać aliasu libkernel na dowolny moduł o podobnej nazwie.

### 3.3. Kolejność, blokady i błąd exec

1. Przy zablokowanym `imgp->vp` rozpoznać i zwalidować źródło/nagłówki, przygotować ograniczone
   kopie metadata. Tam, gdzie możliwe, błędy formatu wykryć przed zniszczeniem starego VM.
   Nie przetrzymywać wskaźników do `image_header` jako nagłówków odpakowanego ELF.
2. Zwolnić blokadę executable przed `exec_new_vmspace(imgp, sv)`, jak obecnie. To wywołanie
   wywołuje **stare** `sv_onexec_old`, które zwalnia poprzednie `p_emuldata`. Nie ustawiać
   `p_sysent=sv` przed nim: stara personality musi wykonać swój cleanup.
3. Nowe `sce_proc_get`, potem `sx_xlock(sp)`, potem ponowna blokada vnode executable.
   Zmapować executable istniejącym `sce_dynlib_load`, sprawdzić entry. Zwolnić jego vnode
   lock przed `namei` libkernel; nie trzymać dwóch vnode podczas lookup drugiego pliku.
   Pod `sp->lock` otworzyć/zmapować/zamknąć libkernel przez wspólną ścieżkę VFS, sprawdzić
   entry, wybrać końcowe RIP i auxv. Na wyjściu przywrócić lock `imgp->vp` wymagany przez exec.
4. Zwolnić `sp->lock`; **ustawić `p_sysent=sv` przed `exec_map_stack`**. To zachowuje poprawkę
   op-s98.14: stos i shared page pochodzą z Sony sysvec, także po exec z natywnego shella.
   Następnie `exec_map_stack`, potem `sce_fixed_stack`, dopiero później standardowe kopiowanie
   argv/envp/auxv i `exec_setregs`. Nie dodawać `MAP_ASLR_STACK` ani własnego fixup stosu.
5. Opublikować `imgp->auxargs`, `entry_addr`, brand i pozostałe wyniki tylko po powodzeniu
   ładowania oraz stosu. `imgp->interpreted=0`: nie wykonujemy drugiego exec interpretera.

Opis źródła jest zwalniany na każdej ścieżce; trwałe dane potrzebne do dynlib są już kopią
obiektu. Referencje vnode, pn_buf i otwarcia libkernel muszą być zbilansowane także przy
błędzie odczytu. Oryginalny vnode executable pozostaje własnością `kern_exec`.

Przed `exec_new_vmspace` błąd pozostawia poprzedni program. Po nim nie obiecujemy powrotu
do shella w tym samym procesie: `vmspace_destroyed` uruchamia natywną ścieżkę śmiertelnego
błędu exec. Lokalny rollback usuwa wszystkie obiekty i ich rezerwacje nowego exec pod sx
(istniejące `sce_dynlib_unload_after(..., NULL)`), zwalnia tablicę po oddaniu sx oraz metadata
i niepublikowane auxargs. Stack/shared page i całe nowe VM sprząta ścieżka nieudanego exec.
Nie przywracać starego `p_sysent` po zniszczeniu starego VM; cleanup tablicy musi być jawny,
bo na części błędów `p_sysent` nadal wskazuje starą personality. `sce_proc_free` musi być
bezpieczne przy późniejszym `sv_onexit`; nie zwalniać tej samej pamięci dwukrotnie.
Brak libkernel daje `ENOENT`, noexec/typ pliku `EACCES`, zły format/entry `ENOEXEC`, brak VM
`ENOMEM`; nie zastępować ich sukcesem ani bezpośrednim startem aplikacji.

### 3.4. Rejestry, auxv i stały stos

Nie budujemy stosu ręcznie: natywne `exec_copyout_strings`, fixup ELF i amd64 `exec_setregs`
już dają `argc`, `argv[]`, NULL, `envp[]`, NULL, pary auxv zakończone `AT_NULL`.
`%rdi` wskazuje `ap` z `argc`; libkernel sam organizuje własne ramki. Nie wywołujemy jego
`e_entry` jak zwykłej funkcji C.

| Pole | Dynamiczny exec | Podstawa |
|---|---|---|
| RIP / `imgp->entry_addr` | `libkernel.base + libkernel.e_entry` | S05, przebieg VM; nie `DT_INIT` |
| `%rdi` | wskaźnik na `argc` w początkowym stosie | S05 i natywne `exec_setregs` |
| `aa->entry` / `AT_ENTRY` (9) | `exec.base + exec.e_entry`, niezero | jedyne pole auxv używane bezpośrednio przez wejście libkernel według odczytu S05 |
| `aa->base` / `AT_BASE` (7) | load bias libkernel, nie jego entry i nie executable | prototyp S05 |
| `AT_PAGESZ`, `AT_PAGESIZES` | 16384; tablica z 16 KiB na pierwszym miejscu | obecny adapter Orbis/S07 |
| `AT_PHENT`, `AT_PHNUM`, flags | executable, nie libkernel | natywny kontrakt ELF |
| `AT_PHDR` | prawdziwy adres PHDR, jeśli tabela jest w LOAD; inaczej 0 jak dziś | nie wpisywać offsetu SELF ani adresu kernela; osobne mapowanie PHDR nie jest wymaganiem wejścia S05 |
| `AT_USRSTACKBASE` | obecny Sony `vm_stacktop`, wyrównany do 16 KiB | op-s98.14 |
| `AT_USRSTACKLIM` | monotoniczny widok limitu z `orbis_copyout_auxargs` | min(limit, 2 MiB), w dół do 16 KiB |
| `AT_STACKPROT` (23) | RW, obecnie 3 | nie usuwać/zerować w celu obejścia musl |

S05: brak/zero `AT_ENTRY` przerywa inicjalizację; pierwszą operacją libkernel jest 599,
więc jego wejście musi dojść do syscalla bez uprzednich relokacji. Po init libkernel skacze
do `AT_ENTRY` z tym samym `%rdi=ap` i `%rsi=cleanup` należącym do libkernel. Kernel nie
ustawia `%rsi` na docelowy cleanup i nie wykonuje tego skoku za libkernel.

Stały stos op-s98.14 pozostaje jednym mapowaniem **2 MiB RW bez GROWS_DOWN**, pod nim
guard 16 KiB. Zachować `kern_mmap_racct_check`, opłaty RACCT_STACK/VMEM, wyłączne wstawianie
pod blokadą mapy i `vm_ssize`; nie zastępować przez `vm_map_fixed` mogące skasować obraz.
Zachować obecną shared page, AT_TIMEKEEP, brak ASLR stosu i widok RLIMIT_STACK. To nie jest
zadanie zmiany szczytu na konsolowe 0x7eeffc000.

Ograniczenie: S98.17 wykazał, że statyczny musl tego konkretnego OpenOrbis interpretuje
niezerowy typ auxv 23 jako secure-start i wywołuje `poll(209)`. S05 dowodzi zgodności stosu
z wejściem libkernel/orbsdk, **nie** pełnej zgodności wszystkich typów auxv z musl OpenOrbis.
Rekomendacja na pierwszy B: zachować auxv i osobno dostarczyć poprawny 209 oraz fd 0–2/devfs
null (M3), zamiast usuwać AT_STACKPROT. Pełna tabela auxv Sony pozostaje pytaniem badawczym.
Sam op-s98.1 nie obiecuje dojścia tego hosta do `main`.

## 4. Co musi zrobić 599 (bloker 3a)

Dzisiejszy `sys_dynlib_process_needed_and_relocate` wywołuje `sce_load_needed` tylko dla
handle 0. Jeśli executable potrzebuje libkernel już obecnego z exec, wyszukiwanie modułu
pomija rekursję i zależności libkernel nie zostaną odwiedzone. Samo dodanie mapowania
libkernel nie naprawia 599.

W `op-s98.2` potrzebny jest przebieg grafu ze **wszystkich korzeni z exec** oraz nowo
odkrytych obiektów, z oznaczeniami nieodwiedzony/w trakcie/gotowy. Obiekt już obecny w tablicy
też wymaga odwiedzenia jego needed-listy; krawędź do „w trakcie” zamyka cykl bez drugiego
ładowania. Dopuszczalna implementacja to ograniczona kolejka po tablicy zamiast rekursji;
obowiązują limit 256 obiektów i walidacja nazw bez `/` i `..`. Dla pierwszego przebiegu
zachować deterministyczną kolejność wstawiania: exec, libkernel, następnie odkryte moduły
w kolejności needed. Nie nazywać jej dowiedzioną kolejnością topologiczną Sony.

Najpierw domknąć cały graf, następnie relokować wszystkie `pending` (w tym oba korzenie).
S05 wskazuje libc i GnmDriver oraz dalsze zależności libkernel; S98.17 opisuje dziesięć
obiektów wraz z executable. Nie hardkodować tych dziesięciu nazw: czytać potrzebne moduły
z tabel, z ponownym użyciem już obecnych obiektów. Prawdziwe 592/608 mają wtedy pokazać
cały zestaw, a relokacje libkernel mogą wskazywać eksporty libc.

Sukces 599: wszystkie korzenie i zależności zrelokowane, `pending` wyczyszczone. Kolejne 599
nie ładuje drugiej kopii, nie powtarza relokacji, nie zwiększa refs ani nie wywołuje init.
Init/TLS i późniejszy 596 wykonuje libkernel, zgodnie z S04/S05. Obecne typy relokacji
obejmują zestaw tego eksperymentu; brak COPY w S98.17 nie wymaga rozszerzenia 596 w tym zadaniu.

Błąd 599 zachowuje obecną zasadę utwardzenia: częściowo zapisane GOT mogą wskazywać nowo
załadowane moduły, więc **nie stosować rollbacku 594** odmapowującego tylko nowe obiekty.
Zachować mapowania do exit, wyczyścić `pending`, utrwalić stan nieudanego startu; późniejsze
599 ma zwracać zapamiętany błąd, zamiast po cichu próbować ponownie częściowego grafu.
594 nadal nie może wiązać do obiektów niezrelokowanych ani oddawać ich handle; istniejąca
izolacja `pending`/`relocated` musi zostać. Libkernel po błędzie 599 kończy start pułapką,
co S05 widział jako SIGBUS. Całość zwalnia exit. To inna granica transakcji niż rollback
**exec przed wejściem do userspace**, gdzie żaden nowy obiekt nie może już wykonywać kodu.

`op-s98.6` rozstrzyga nierozwiązane GLOBAL i WEAK, wersje dostawców oraz diagnostykę NID,
biblioteki i modułu. S98.17 znalazł dziesięć silnych importów libc bez eksportu w libkernel;
prototyp S05 wiązał je z zerem. **Nie przenosimy tej zaślepki do tego projektu.** Do decyzji
.6 zachowujemy dzisiejszy `ENOENT`; pierwszy B może prawidłowo zakończyć się na tym blokerze.

## 5. Projekt testów i przekazanie części B

### 5.1. Własne obrazy w `tests/orbis`

Rozszerzenie `build.py` ma generować z naszych źródeł mały FE10 z procparam, importem i
relokacją oraz własny FE18 pod nazwą gościa `libkernel.sprx`. To jawny **dubler testowy**,
bez kodu Sony: entry zapisuje znacznik przed 599, sprawdza stos/auxv, wywołuje 599 i skacze
do AT_ENTRY. Ścieżka przed 599 musi być PIC, bez GOT/relokacji. Executable sprawdza znacznik
i własny zrelokowany wskaźnik, dzięki czemu test wykrywa bezpośredni start aplikacji.
Dubler nie może być instalowany do obrazu B z prawdziwym libkernel.

Fake SELF budować przy buildzie z tego ELF według jawnego profilu 2.1; fixture to generator
i źródła, nie zapisany binarny blob. Warto dodać wariant utworzony lokalnym OpenOrbis
create-fself, gdy SDK jest dostępny, i porównać niezależnie opis zakresów. Generator powinien
umieszczać dane pod innymi offsetami niż `E + p_offset`, uwzględniać niemapowany DYNLIBDATA
z DYNAMIC i podsegment PROCPARAM, aby wadliwy parser „usuń prefiks” nie przeszedł testu.
Zaszyfrowanie w teście oznacza ustawienie flagi we **własnym** kontenerze, bez retail pliku.

| Grupa | Sprawdzenie |
|---|---|
| Wejście | Plain OELF i fake SELF dają ten sam AT_ENTRY, osobny RIP w dublerze, AT_BASE jego bazy; nie uruchamia się natywny PT_INTERP |
| Stos | argc/argv/envp z kilkoma argumentami i środowiskiem, terminatory, `%rdi=ap`, AT_NULL; statyczny wariant ma AT_BASE=0 i działa bez libkernel |
| Dynlib | Przed 599 `[0,8193]`; po 599 zależność potrzebna wyłącznie dublerowi, cykl dwóch własnych modułów, eksporty i RELATIVE/JUMP_SLOT; drugi 599 bez zmian listy/refs/wartości |
| Obsługa ról | 598 executable; 608/649 libkernel; brak drugiej kopii libkernel przy needed/594; 595 nie wycofuje roli przypiętej przez exec |
| Błędy VFS | Brak libkernel, katalog/FIFO/urządzenie, noexec, brak prawa odczytu; biblioteka poprawna składniowo, ale z entry poza X; bez fallbacku do aplikacji |
| Rollback | Powtarzany błąd po zmapowaniu executable i po libkernel, brak wzrostu alokacji `sce_dynlib` po exit; niski RLIMIT_AS i błędy stosu; natywny shell nadal działa |
| Korzeń ścieżek | Dwa izolowane root/jail z własnymi różnymi dublerami oraz brak libkernel wewnątrz jednego root; nie wolno dobrać pliku spoza niego |
| Regresja | pages/boundaries, guard 16 KiB, stos 2 MiB RW, małe/duże limity i zewnętrzne setrlimit, natywne boundaries, systrace Orbis i powrotny exec natywnego ELF |

Obecny `dynlib_test` sam wykonuje `s04_rtld()` z init/TLS. Po dodaniu wejścia przez dubler
trzeba ustalić **jednego** właściciela init/TLS w tym teście: minimalny dubler obsługuje tylko
599 i skok, a istniejący test nadal init/TLS; test powtórnego 599 jest wtedy celowy. Nie wołać
init dwukrotnie. Zaktualizować oczekiwaną liczbę obiektów i `dynlib_oracle.py` dla dodatkowego
8193; nie usuwać asercji o init wywołanym raz ani TLS. Statyczne obrazy `images/` nadal
sprawdzają niezależną ścieżkę bez libkernel. Kod nowych testów i loadera: angielski, C style(9).

### 5.2. Negatywne fixture SELF

Każdy przypadek powstaje przez zmianę jednego pola własnego kontenera i ma sprawdzać errno
oraz powód odmowy, a nie samo niezerowe wyjście shella. Natywny mały launcher z pipe/wait
odróżni `execve=-1, ENOEXEC` przed zniszczeniem VM od śmiertelnego błędu po tej granicy.
Testy parsera powinny dochodzić do odmowy jeszcze w preflight.

- Ucięcie nagłówka, tabeli, ELF, PHDR, extended info, metadata i ostatniego payloadu;
  `file_size` mniejszy/większy od pliku, zero i ponadlimitowe num_entries/e_phnum.
- `offset` bliski UINT64_MAX, suma offset+size zawijająca, mnożenie/align zawijające;
  rozmiary nagłówka/metadanych za EOF albo zachodzące na tabelę, niepoprawny rozmiar wpisu ELF.
- Błędny endian/version/key/profile/reserved, encrypted/compressed/extents i nieznane flags;
  retail ptype mimo jawnych danych → ENOEXEC, bez prób deszyfracji.
- Indeks PHDR za końcem, duplikat dostawcy, brak dostawcy, metadata wskazujące zły wpis,
  nakładanie payloadów, payload w nagłówku, `filesz != memsz` i niezgodność z p_filesz.
- PHDR bez pokrycia lub podsegment wychodzący o bajt poza rodzica; DYNAMIC poza DYNLIBDATA;
  niedozwolony plikowy/VA overflow, filesz>memsz, kolizja stron 16 KiB, entry poza X.

Dodane sprawdzenia `run.py` mają nadal używać DTrace uruchamianego osobno z filtrem PID/nazwy,
jak S17; `dtrace -c`/`truss` nie obsługują tego ABI. Dla 599 wymagana obserwacja wejścia i errno,
a dla rollbacku porównanie pamięci po zakończonych procesach. Sam test parsera hosta nie
zastępuje odmowy kernela. Tutaj te testy są wyłącznie projektem; nie zostały napisane ani wykonane.

### 5.3. Część B — wykonuje nadzorca

Po akceptacji projektu i osobnej implementacji nadzorca buduje kernel i uruchamia rozszerzone
`tests/orbis/run.py` z własnym dublerem. Następnie tworzy **oddzielny lokalny** staging/image/log
poza repo, bez dublera, z prawdziwymi odszyfrowanymi modułami 11.00 ze wskazanego store.
Store pozostaje tylko do odczytu; kopie do prywatnego obrazu gościa nie trafiają do git.
Istniejący mechanizm `IMAGE_EXTRA` w `tools/build/mkimage.sh` pozwala dostarczyć katalogi;
potrzebny będzie osobny driver na wzór opisanego w S05 `run_s05.py`, którego ta gałąź nie ma.
Nie przedstawiam nieistniejącej opcji `run.py --exe` jako gotowego polecenia.

Układ B: `/system/common/lib` z lokalnym zestawem modułów, własny niezmieniony `eboot.bin`
pod `/app0`, zapisywalne `/data`, `/data/opexp.cfg` wybierające `hello601`, potrzebne devfs
i spójny profil niesandboxowany. Diagnostycznie najpierw `.oelf`, potem obowiązkowo oryginalny
fake SELF; oba powinny dać tę samą sekwencję wejścia/599. Nie nazywać samego `.oelf` zaliczeniem SELF.

Nadzorca zbiera osobno: odmowę parsera/exec; bazę i entry każdego korzenia; RIP wejścia,
AT_ENTRY/AT_BASE; pierwszy 599, graf modułów i pierwszą niezwiązaną relokację; etap po 599;
skok do executable; dopiero potem init/musl/main/konfigurację i sześć linii hello601.
Listę porównać z rolami 0/8193 i faktycznym wariantem libkernel, bez oczekiwania całych 33
modułów procesu systemowego z konsoli. Logi zawierają opisy zdarzeń, errno, nazwy/NID i adresy,
bez dumpów, listingu ani bajtów modułów Sony. Pełne hello wymaga także .6 i blokerów M3;
kontrolowane zatrzymanie na `ENOENT` w 599 jest wynikiem diagnostycznym, nie sukcesem całości.

## 6. Ryzyka, decyzje nadzorcy i proponowane zdania do 04/14

Największe ryzyka: błędne mieszanie offsetów ELF/SELF; zbyt szeroki parser przyjmujący
nieobsługiwane właściwości; odwrócenie kolejności sx/vnode; wyciek tablicy po exec z natywnego
procesu; pominięcie zależności istniejącego libkernel; drugi egzemplarz runtime; zmiana stosu
op-s98.14; nadinterpretacja systemowego pomiaru uchwytów oraz kolizji auxv typu 23.
Kopiowanie anonimowych segmentów pozostaje dotychczasowym mechanizmem; COW, pełny unload,
ASLR i ogólne wersjonowanie nie są warunkiem realizacji tego projektu.

Decyzje do zatwierdzenia przed implementacją:

1. Przyjąć ograniczony parser kernelowy z profilem 2.2 i ENOEXEC dla retail SELF, co wymaga
   usunięcia obecnego bezwzględnego wykluczenia SELF z rozdziału 04; alternatywa instalacyjna
   wymaga uznania, że bezpośredni exec oryginalnego kontenera jest poza kryterium tej iteracji.
2. Przyjąć aplikacyjny `/system/common/lib/libkernel.sprx`, handle 8193 jako rolę z exec oraz
   odmowę ostatniego 595 przez EBUSY; potwierdzić, czy wariant systemowy ma pozostać poza M2.
3. Przyjąć statyczny wyjątek bez libkernel, wspólny resolver ścieżek względem root procesu
   oraz niesandboxowany profil pierwszego B. Pełny randomized sandbox wymaga wspólnej pracy M3.
4. Włączyć bloker 3a do prac `op-s98.2` przed oceną wejścia z prawdziwym libkernel; utrwalony
   błąd 599 i zakaz ponawiania częściowego startu to projekt lokalny, nie zmierzona semantyka Sony.
5. Pozostawić politykę unresolved w `op-s98.6`; nie uzależniać ukończenia samego projektu
   wejścia od hello. Zachować bieżące auxv w pierwszym B i rozwiązać 209/fd w M3;
   docelowy pełny kontrakt auxv nadal wymaga dowodu.

**Tylko proponowane zdania dla nadzorcy, bez edycji architektury:**

- Rozdział 04, format: „Loader przyjmuje odszyfrowany ELF oraz ograniczony, jawny profil
  fake SELF OpenOrbis; tłumaczy zakresy segmentów z vnode, nie odszyfrowuje retail SELF
  i odrzuca je z ENOEXEC.”
- Rozdział 04, start: „Dynamiczny exec Orbis mapuje executable i aplikacyjny libkernel
  z systemowego katalogu wewnątrz root procesu; rozpoczyna w e_entry libkernel,
  z AT_ENTRY executable i AT_BASE libkernel. Statyczny obraz bez tabel dynamicznych
  zachowuje bezpośrednie wejście.”
- Rozdział 04, dynlib: „Oba obiekty z exec są korzeniami pierwszego 599; kernel domyka
  zależności przed relokacją, libkernel wykonuje init/TLS. Odrębna polityka nierozwiązanych
  importów nie wynika z historycznego wiązania do zera w prototypie S05.”
- Rozdział 04, stos: „Ustawienie Sony p_sysent poprzedza exec_map_stack, a stały stos
  2 MiB RW z guardem 16 KiB powstaje przed natywnym kopiowaniem argumentów i auxv.”
- Rozdział 14: „Warstwa źródła obrazu (ELF lub jawny kontener) jest odrębna od wyboru
  formatu PS4/PS5 per obraz. Profil fake SELF OpenOrbis i uchwyt 8193 są ustaleniami
  projektu Orbis; nie dowodzą obsługi kontenerów, wariantu libkernel ani numeracji Prospero.”
- Rozdział 14: „Prospero może wykorzystać ten sam cykl exec i granice cleanup po zmierzeniu
  własnego kontraktu wejścia; niniejszy projekt nie dodaje parsera formatu PS5 ani jego sysvec.”

## 7. Implementacja op-s98.1 — 2026-10-19

Wdrożono decyzje właściciela i nadzorcy: ograniczony parser kernelowy wyłącznie jawnego
fake SELF OpenOrbis, aplikacyjny `/system/common/lib/libkernel.sprx` z rolą exec i uchwytem
8193, `EBUSY` dla ostatniego 595 tej roli oraz wyjątek statyczny. Zakres 3a obejmuje
domknięcie zależności obu korzeni przed relokacją, potrzebne do regresji dynlib i pierwszego
wejścia B. Dalsze prace grafu należą do `op-s98.2`; unresolved pozostaje w `op-s98.6`.
Nie zmieniono `docs/architecture`, ADR, auxv poza wymaganym `AT_BASE`, natywnego exec ani
ścieżek natywnych procesów. Nie dodano deszyfracji ani kodu kryptograficznej autoryzacji.

### 7.1. Czytnik i cykl exec

`sce_image.{c,h}` przechowuje ograniczony opis źródła, kopię ELF i najwyżej 64 PHDR,
bez odtwarzania pliku i bez bufora rozmiaru kontenera. Odczytuje nagłówki z zablokowanego
vnode z referencją tekstową przez cały przedział odczytu. Sprawdza rozmiar VREG, pełność odczytu, profil, dokładny rozmiar pliku, limity tabel,
formuły header/meta, fake ptype, właściwości i powiązania par metadata/danych, wyrównanie,
rozłączność zakresów fizycznych i logicznych oraz pokrycie PHDR. Oddzielny widok nagłówków
obsługuje PHDR poza payloadami; gdy LOAD zawiera nagłówki, jego odczyt korzysta z payloadu.
`PT_DYNAMIC` kontenera musi być podzakresem DYNLIBDATA. Offsety logiczne SELF mają limit
1 GiB, a każdy odczyt fizyczny sprawdza zakres, `off_t` i limit długości `vn_rdwr`.

Rozpoznany SELF jest sprawdzany przed `exec_new_vmspace`; błędy tabel i szyfrowania wracają
do starego programu z `ENOEXEC`. Wspólny preflight ELF/SELF sprawdza także `p_filesz <= p_memsz`,
wyrównanie i rozłączność wirtualnych stron, zakres VA, limit span oraz entry executable
w pierwszym LOAD X (bez zaokrąglania końca tekstu). Parser tablic dynamicznych nadal działa
po mapowaniu; komentarz nie obiecuje preflight wszystkich błędów formatu. Brak magic nie pozwala na wyszukiwanie ELF wewnątrz pliku.
Encrypted i retail/nieobsługiwany profil mają nazwane logi odpowiednio
`encrypted SELF is unsupported` i `unsupported SELF profile`. Błędy I/O i VFS zachowują errno.
Loader ponownie używa tego samego czytnika do LOAD, DYNAMIC i DYNLIBDATA, także dla 594.

`imgact_sce` po zmapowaniu dynamicznego executable zwalnia jego vnode przed otwarciem
libkernel przez wspólny `sce_dynlib_load_path`. `namei` działa z credentials i root/jail
bieżącego procesu; `kern_exec` trzyma własną referencję `imgp->textset` od
`exec_check_permissions` do zakończenia exec, również przez odblokowania vnode. Ścieżka
594/needed/libkernel symetrycznie wykonuje `VOP_SET_TEXT` przed pierwszym odczytem i
`VOP_UNSET_TEXT_CHECKED` po ostatnim (także po błędzie loadera); nieudane SET nie wykonuje UNSET.
Istniejące zapisy/mapowania współdzielone RW wykluczają SET przez `ETXTBSY`. Skopiowane
mapowania anonimowe modułów nie potrzebują referencji tekstowej po zakończeniu odczytów; przed open sprawdzane są VREG i noexec. Oba obiekty pozostają pending,
RIP wskazuje entry libkernel, `AT_ENTRY` nadal executable, a `AT_BASE` bazę libkernel.
Oba entry muszą mieścić się w tekście. Obraz bez DYNAMIC i DYNLIBDATA zachowuje bezpośredni
start; brak tylko jednej tabeli jest błędem. Rola libkernel ma własną alokację 8193; zwykłe
uchwyty nadal zaczynają się od 1, pomijają rezerwację i mają kontrolę przepełnienia/kolizji.
Needed odnajduje istniejący MODULE_INFO `libkernel`; 594 innej ścieżki z tą samą dokładną
tożsamością zwraca przypięty obiekt po odrzuceniu tymczasowego mapowania drugiej kopii.

Przy błędzie po wymianie VM nowa tabela i rezerwacje są jawnie usuwane pod sx, z zachowaniem
kolejności sx/vnode; vnode executable wraca z blokadą wymaganą przez exec. Nie ma obietnicy
powrotu do starego programu po tej granicy. Nie zmieniono `sce_fixed_stack`: pozostają
2 MiB RW, guard 16 KiB, rozliczenia RACCT oraz ustawienie `p_sysent` dopiero po starym
cleanup, ale przed `exec_map_stack` (op-s98.14).

599 przechodzi tabelę w kolejności wstawiania, również nowo dopisane obiekty, i odwiedza
needed każdego pending obiektu raz. Istniejący libkernel nie pomija już swoich zależności;
cykle zamykają się przez ponowne użycie obiektów zamiast rekursji. Dopiero po domknięciu
grafu relokowane są pending. Wynik pierwszego 599 jest trwały: kolejne wywołania zwracają
ten sam wynik, bez ponawiania częściowego startu. Niepowodzenie zostawia mapowania do exit,
wyłącza pending i zachowuje izolację 594 od obiektów niezrelokowanych.

### 7.2. Generowane fixture i asercje gościa

`tests/orbis/build.py` generuje wszystko ze źródeł tego repozytorium. W git nie ma fixture
binarnych, plików Sony ani ich fragmentów. Zbudowane ELF `syscalls`, `dynlib_test` i
`testmod.prx` otrzymują kontenery z osobnymi kopiami nagłówków, parami metadata/danych
i offsetami payloadów innymi niż `E + p_offset`. Dynamiczny fixture zawiera niemapowany
DYNLIBDATA/DYNAMIC i podsegment PROCPARAM. Manifest `payloads.json` wymienia poprawne
i odmawiane pliki, więc runner nie utrzymuje drugiej listy przypadków negatywnych.

Powstaje 29 wariantów negatywnych. Do dotychczasowych przypadków dodano duplikat,
indeks poza PHDR i brak dostawcy, kolizję logiczną, PHDR bez pokrycia, DYNAMIC poza DYNLIBDATA,
fizyczne niewyrównanie, filesz powyżej memsz, kolizję VA i entry poza tekstem. Ucięcie tabeli
oraz payloadu zachowuje `file_size == rzeczywisty rozmiar`; ograniczona tabela jest sprawdzana
przed obwiednią nagłówków, więc przypadek trafia w kontrolę tabeli. Segment-size zmienia oba
pola filesz/memsz wpisu, zachowując ich równość, i dopiero wtedy nie pasuje do PHDR.
Usunięcie dostawcy przebudowuje poprawną obwiednię i pary metadata/danych. Flaga encrypted
zmienia wyłącznie własny kontener, bez retail SELF.

Manifest przypisuje każdemu plikowi oczekiwany powód odmowy. `run.py` wymaga ENOEXEC oraz
odpowiedniego logu kernela z PID bieżącego callera; błędne magic wymaga braku odmowy parsera
SCE (fallthrough aktywatorów). Odstęp między seriami uwzględnia limit logów. Natywny
`exec_errno_native` powtarza 32 bezpośrednie execve w tym samym żywym procesie. Po każdym
sprawdza własne `kern.proc.vmmap` (pełne start/end/prot/flags/type) i `kern.sce.proc_state == 0`.
Nowy read-only sysctl pokazuje tylko stan callera: bit Sony sysvec i bit obecności p_emuldata,
bez wskaźników. Na końcu porównuje InUse `sce_dynlib` z początkowym, sumując liczby alokacji
minus zwolnienia wszystkich CPU z `kern.malloc_stats`, jak vmstat. Bufor statystyk jest
alokowany raz, przed snapshotem VM, z rozmiarem pobranym z sysctl (MAXCPU może wynosić 1024).
Statyczne ELF/SELF są uruchamiane przy tymczasowo odsuniętym libkernel i muszą mieć identyczne
stdout i status 0.

Własny dubler `dynlib/libkernel.S` jest instalowany w stagingu testowym pod właściwą ścieżką,
a własny `bootdep.c` jako `/system/common/lib/bootdep.sprx`. Dubler przed 599 nie potrzebuje
GOT: czyta stos/auxv, sprawdza AT_BASE, listę `[0,8193]`, ostatnie 595 → EBUSY i zapisuje
znacznik `self-entry: libkernel before 599`. Po 599 wywołuje import wyłącznie swojej zależności
bootdep, przekazuje cookie executable i skacze do AT_ENTRY. Executable dodatkowo potrzebuje
`libkernel`, więc lista po 599 musi wynosić `[0,8193,1,2]` bez drugiej kopii runtime.

`dynlib/main.c` sprawdza cookie, argc/argv/envp, AT_ENTRY/AT_BASE i 16 KiB auxv, idempotentne
599, 608/649 roli, alias 594 i refs/595. Nadal sam wykonuje init/TLS, z zachowaną asercją
jednego init oryginalnego testmod. Dodatkowe 594 własnego fake SELF testmod sprawdza wspólny
czytnik i działające RELATIVE/JUMP_SLOT. Oracle uwzględnia nowe obiekty bez zmiany numeracji
zwykłych modułów. `run.py` wymaga tego samego zestawu poprawnych asercji dla ELF i SELF;
DTrace działa osobno, z filtrem nazwy, i obserwuje wejście oraz errno 599.

### 7.3. Walidacja hostowa i przekazanie nadzorcy

Wykonano bez VM, sieci, konsoli i `tools/check.sh`:

- `python3 tests/orbis/build.py --out /tmp/op-s98-self --ps4abi
  ~/src/orbis-ports/ps4-abi-console-run` — sukces; zbudowane własne moduły, executable,
  launcher i wszystkie kontenery negatywne.
- `python3 tools/contracts/contracts.py check` — sukces, 364 syscalls i 6 struktur.
- Niezależne porównanie payloadów trzech poprawnych kontenerów z ELF — identyczne dane,
  inne offsety fizyczne; oracle poprawnie oblicza sześć oczekiwanych linii dla czterech obiektów.
- Cross-kompilacja 14 jednostek C modułu Orbis przez Clang 21 i link relokowalny `ld.lld -r`
  do `/tmp/op-s98-kmod/orbis.ko` — sukces z istniejącymi wygenerowanymi nagłówkami kernela.
  To walidacja kompilacji modułu, nie pełny build ani test załadowania.
- `tools/build/build.sh kernel` — zablokowany przez sandbox; domyślne wywołanie zatrzymało
  się na `sysctl ... Operation not permitted`, a `JOBS=2` na braku prawa zapisu w zewnętrznym
  drzewie FreeBSD przy kontroli/aplikacji patchy (`unable to create temporary file:
  Operation not permitted`). Nie zmieniano uprawnień ani współdzielonego drzewa.

Nadzorca wykonuje pełny build i rozszerzony `tests/orbis/run.py`: dopiero VM może potwierdzić
errno kernela, brak wycieku, rzeczywisty RIP/auxv, DTrace 599, init/TLS i regresję stosu/native.
Dodane w rundzie 2 scenariusze root/symlink, odmów libkernel, rollback po mapowaniu obu
korzeni i trwałego błędu 599 opisano poniżej. Ich wykonanie w VM pozostaje obowiązkiem
nadzorcy; kompilacja hostowa nie jest pomiarem tych zachowań.

Pierwszy B: osobny staging poza repo, bez dublera i bootdep, niesandboxowany root,
aplikacyjny libkernel oraz jego zależności w `/system/common/lib`. Najpierw własny `.oelf`,
potem oryginalny własny fake SELF. Oczekiwany pierwszy dowód to wejście libkernel i pierwszy
599; ewentualne `ENOENT` unresolved należy do `.6`. Nie obiecuje się `main`/hello przed M3
(poll 209 i fd). Auxv pozostaje obecne. Pliki Sony mogą trafić wyłącznie do prywatnego obrazu
nadzorcy poza repo, a logi mają opisy zdarzeń bez bajtów/dumpów.

Beads nadal jest niedostępne przez `openat LOCK: operation not permitted` i błąd bramki
workspace; status zadania musi uzupełnić nadzorca. Nie wykonano commitów ani sync/push.


### 7.4. Runda 2 — poprawki po niezależnym review

Według przekazania nadzorcy poprzednia bramka VM zaliczyła 114 sprawdzeń Orbis. W tej rundzie
nie uruchamiano VM ani `tools/check.sh`. Zmiany testów integracyjnych są gotowe do nowej bramki:

- Minimalny chroot `/tmp/m2-root` zawiera tylko własny executable i własny wariant libkernel
  root-probe. Absolutny symlink `/../../inside.sprx` musi dojść do dublera wewnątrz root,
  wydrukować osobny marker i zakończyć się 42 przed 599. Symlink do `/tmp/m2-outside.sprx`,
  istniejącego tylko na zewnątrz, oraz brak libkernel w chroot muszą dać ENOENT przy lookup,
  bez dobrania istniejącego libkernel z hostowego root gościa.
- Native launcher robi 16 fork/exec/wait dla każdej odmowy po wymianie VM, wymaga SIGABRT,
  zachowania własnego natywnego stanu oraz identycznego InUse po zakończeniu dzieci.
  Poprawny statyczny executable pod nazwą libkernel odpada jako „not a Sony module”.
  Własny testmod jako libkernel odpada na tożsamości po zmapowaniu drugiego korzenia.
  Executable z niepoprawnym STRTAB odpada przy parsowaniu DYNAMIC po pierwszym mapowaniu.
  Każdy test wymaga konkretnej diagnostyki etapu; samego niezerowego statusu nie uznaje.
- `fail-partial-reloc` ma pierwszą RELATIVE do własnego slotu RW, drugą relokację z
  nieobsługiwanym typem. Wariant failure-probe libkernel działa bez GOT, wymaga ENOEXEC
  i poprawnej wartości pierwszego zapisu, nadpisuje slot sentinelem, a następnie 32 razy
  sprawdza trwałe ENOEXEC oraz niezmieniony slot, listę i refs wszystkich czterech obiektów.
  Runner wymaga markera, statusu 0, braku wzrostu InUse po exit oraz dokładnie 33 powrotów
  599 z errno 8 w DTrace. Oryginalny dubler jest przywracany po próbie.

Walidacja hostowa rundy 2:

- `python3 tests/orbis/build.py --out /tmp/op-s98-round2` — sukces, w tym natywny helper,
  oba warianty dublera, failure executable i 29 negatywnych SELF, wyłącznie z własnych źródeł.
- Tymczasowy harness `/tmp/op-s98-reader-harness.py` kompiluje bieżący kod C `sce_image.c`
  z adapterem VFS do zwykłych plików. Potwierdził errno i konkretną gałąź dla wszystkich
  29 fixture, akceptację trzech poprawnych SELF i zgodność odczytów każdego niepustego PHDR
  z własnym źródłowym ELF. Nie emuluje exec, blokad vnode ani VM FreeBSD.
- Cross-kompilacja 14 jednostek C modułu przez Clang 21 oraz link `ld.lld -r` do
  `/tmp/op-s98-round2-kmod/orbis.ko` — sukces, z istniejącymi nagłówkami OPENPROSPERO.
- `python3 tools/contracts/contracts.py check` — sukces, 364 syscalls i 6 struktur;
  parsowanie składni obu plików Python oraz `git diff --check` — sukces.

Nie edytowano rozdziałów architektury ani sekcji projektu 1–6. Nie wykonano commitów, sync,
sieci, kontaktu z konsolą ani odczytu danych Sony. Beads nadal odmawia dostępu do Dolt
(`openat LOCK: operation not permitted`); status op-s98.1 aktualizuje nadzorca.

### 7.5. Runda 3 — bramka 408ce14 i wspólny wybór tekstu

Przeczytano raport `/tmp/op-s98.1-round2-orbis.log` i pełny zapis
`/tmp/op-s98.1-round2-console.log`: nadzorca zaliczył 128/130 sprawdzeń.
Pełny zapis pokazuje 16 odmów `fail-after-exec` z właściwym powodem
`a table outside PT_SCE_DYNLIBDATA`, lecz ze ścieżką absolutną
`/root/orbis/dynlib/fail-after-exec`. Asercja oczekiwała ścieżki względnej;
wcześniejsze logi złej tożsamości libkernel pochodziły z poprzedniego scenariusza.
Teraz próba ma jawny setup w osobnym root: przywrócenie dublera o tożsamości
`libkernel`, instalację wadliwego executable pod `/app/fail-after-exec` oraz kontrolę
obu wyników kopiowania. Helper wypisuje PID każdego dziecka; runner wymaga właściwego
powodu i ścieżki dla wszystkich 16 bieżących PID, obok SIGABRT i braku wycieku.

`sce_image_text()` wybiera pierwszy LOAD X, również pusty, zarówno w preflight,
jak i przy ustalaniu zakresu tekstu w loaderze. Nie wybiera kolejnego segmentu,
gdy pierwszy nie może zawierać entry. Nowe własne fixture ELF i fake SELF mają
pusty LOAD X przed prawdziwym tekstem. Asercje wymagają 32 bezpośrednich ENOEXEC
bez zmiany VM/personality/InUse oraz `entry is outside the text segment` dla PID
helpera; dla ELF dodatkowo sprawdzają status shella 126. Istniejący `badentry`
ma te same wymagania zamiast oczekiwania błędu po wymianie VM.

Wszystkie odczyty statusów i liczników w `run.py` używają osobnych, zakotwiczonych
linii `name=value`. Pozostałe odczyty stdout, klog i DTrace są zakotwiczone do
formatu emitenta; diagnostyki kernela do konkretnej linii powodu. Zniknęły
wyszukiwania fragmentów `rc=0`, `leak=...` i `reloc-log=...`. Testy hostowe parsera
odrzucają echo polecenia, powody z poprzedniej próby i niepełny zestaw PID dzieci.

Walidacja hostowa rundy 3:

- `python3 tests/orbis/build.py --out /tmp/op-s98-round3` — sukces.
- `python3 -m unittest discover -s tests/orbis -p test_run.py -v` — 5/5.
- Harness rzeczywistego C `sce_image.c` z adapterem VFS: 30 negatywnych SELF,
  trzy poprawne SELF i odczyty ich PHDR, `badentry` oraz nowy ELF — oczekiwane wyniki.
  Ten sam nowy ELF i SELF są błędnie akceptowane przez preflight z HEAD sprzed poprawki.
- Cross-kompilacja 14 jednostek C z Makefile modułu i link `ld.lld -r` do
  `/tmp/op-s98-round3-kmod/orbis.ko` — sukces, z istniejącymi nagłówkami kernela
  i standardowym FreeBSD `-Wno-pointer-sign`.
- Odtworzenie zapisanych odpowiedzi konsoli, bez VM: wszystkie 128 sprawdzeń,
  dla których zapis zawiera wymagane dane, nadal przechodzi po adaptacji formatu
  wyników helpera. Cztery nowe/zmienione scenariusze nie mają kompletu danych
  w starym zapisie; nie jest to nowa bramka runtime.
- `python3 tools/contracts/contracts.py check`, parsowanie składni Python oraz
  `git diff --check` — sukces.

Nie uruchomiono VM, `tools/check.sh`, sieci ani konsoli. Nie czytano danych Sony,
nie edytowano architektury i nie utworzono commitów. Nową bramkę wykonuje nadzorca.
Beads nadal zgłasza `openat LOCK: operation not permitted`; status pozostaje bez zmiany.
