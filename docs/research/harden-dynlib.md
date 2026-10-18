# Utwardzenie: sce_dynlib (prototyp S04, op-s98.7)

Review linia po linii kodu z `main` @ `7c24715`. Data: 2026-10-18. Gałąź `harden/dynlib`. Bead
`op-s98.7` (odkryty z `op-s98.1`). To tylko część utwardzająca: funkcje M2 są wypisane w punkcie 3
jako luki, nie poprawki.

Zakres:

- `kernel/sys/compat/sce/sce_dynlib.c`, `sce_dynlib.h`, `sce_dynlib_sys.c`;
- handlery 591, 592, 594, 595, 596, 599, 608, 649, 659 (i 598, który siedzi w tym samym pliku);
- miejsca, w których inny kod bierze blokadę tablicy: `imgact_sce.c` (exec) i `sce_dbg.c`
  (`kern.sce.dynlib_maps`).

Obraz Sony traktuję jako wrogie wejście: każdy offset i rozmiar z nagłówków, z `PT_DYNAMIC` i z
`PT_SCE_DYNLIBDATA` musi być sprawdzony, zanim kernel go użyje.

## Wynik w skrócie

- **26 znalezisk:** 10 bug, 3 ABI risk, 1 FreeBSD-style (kolejność blokad), 1 dead code,
  1 diagnostyka, 7 won't fix, 3 przejrzane bez uwag.
- **16 poprawionych, 7 won't fix** z uzasadnieniem, 3 bez zmian.
- **VM:** `tests/orbis/run.py` daje **56/56** (MEASURED, QEMU TCG): 39 dotychczasowych i 17 nowych.
  W `dynlib_test` jest 10 nowych sprawdzeń (bity 15 i 22–30).
- **Luki M2** (punkt 3): ładowanie libkernel przy exec, DT_NEEDED obiektów z exec w 599, polityka
  nierozwiązanych importów (op-s98.6), format PS5 (S12), mapowanie plików COW, prawdziwy unload.

## 1. Znaleziska

Numery linii z `main` @ `7c24715`. Pliki względem `kernel/sys/compat/sce/`.

| # | Plik:linia | Ciężar | Znalezisko | Poprawka |
|---|---|---|---|---|
| D1 | `sce_dynlib.c:424–432` | bug | `p_offset + p_filesz > va_size` zawija się przez 2^64: offset bliski 2^64 przechodzi test. Nagłówki spoza `PT_LOAD`/`PT_SCE_RELRO` (`PT_DYNAMIC`, `PT_SCE_DYNLIBDATA`) nie były sprawdzane wcale, chronił je tylko `vn_rdwr` | **poprawione**: każdy nagłówek, `p_offset ≤ va_size` i `p_filesz ≤ va_size − p_offset`. Test: `bad/offwrap` (`p_offset = 2^64 − 0x4000`) → `ENOEXEC` |
| D2 | `sce_dynlib.c:433–437` | ABI risk | Reguła 16 KiB z S07 nie była egzekwowana: `rounddown2` po cichu poszerzał segment do strony. Konsola odrzuca takie obrazy (READ: każdy z 413 modułów ma `vaddr` i offset na stronie 16 KiB; ASSUMED z komunikatu loadera „not page aligned”) | **poprawione**: `PT_LOAD`/`PT_SCE_RELRO` z `p_vaddr` albo `p_offset` poza stroną 16 KiB → `ENOEXEC`. Testy: `bad/misaligned` (exec, 0x405000) i `dynlib/bad/misaligned.prx` (594) |
| D3 | `sce_dynlib.c:424–438` | bug | Nakładające się segmenty były przyjmowane: późniejsze kopiowanie nadpisywało wcześniejsze, a pętla ochrony dawała stronie ochronę ostatniego segmentu (np. tekst i dane na jednej stronie) | **poprawione**: zakresy zaokrąglone do 16 KiB muszą być rozłączne. Test: `bad/overlap` |
| D4 | `sce_dynlib.c:510–526` | bug | `PT_TLS`: drugi nagłówek nadpisywał pierwszy i brał drugi indeks; `p_align`, które nie jest potęgą 2, dawało w `roundup2` śmieciowy `tls_offset` (libkernel liczy to samo i kładzie blok pod `tp − offset`); `filesz > memsz` i obraz init poza obrazem nie były sprawdzane (libkernel kopiuje z `tls_init_addr`) | **poprawione**: jeden `PT_TLS`; `filesz ≤ memsz`; wyrównanie potęgą 2, najwyżej 16 KiB; blok najwyżej 1 GiB (pola 608 są u32; limity ASSUMED); obraz init w obrazie. Testy: `bad/tlsalign` (0x18), `bad/tls2` |
| D5 | `sce_dynlib.c:511` | bug | Indeks TLS był brany przy parsowaniu, także przez obraz, którego ładowanie potem padało: dziury w numeracji DTV | **poprawione**: indeks dostaje dopiero obiekt wstawiony do tablicy. Test: brak bezpośredniego (numer widać tylko w 608 udanego obiektu); pośrednio sprawdzenia TLS `dynlib_test` (2–4, 20) |
| D6 | `sce_dynlib.c:527–535` | ABI risk | `PT_SCE_PROCPARAM`/`MODULEPARAM` i `PT_GNU_EH_FRAME` poza obrazem: 598, 649 i 608 oddawały libkernel adresy spoza obiektu | **poprawione**: zakres musi leżeć w obrazie (`sce_in_span`), inaczej `ENOEXEC`. Test: brak osobnego obrazu; ta sama funkcja co w D4 |
| D7 | `sce_dynlib.c:398–402` | ABI risk | 594 nie sprawdzał `EI_DATA` (exec robił to w `imgact_sce`) | **poprawione**: tylko `ELFDATA2LSB` |
| D8 | `sce_dynlib.c:761–762` | bug | Cel relokacji sprawdzany względem `[0, size)`, a `r_offset` to vaddr obrazu: dla executable spoza vaddr 0 `proc_writemem()` mógł pisać poniżej obrazu, a prawdziwe cele były odrzucane. W każdym obiekcie relokacja mogła łatać tekst (`proc_writemem` omija ochronę) | **poprawione**: 8 zapisywanych bajtów musi leżeć w jednym zapisywalnym `PT_LOAD` albo `PT_SCE_RELRO` tego obiektu; inaczej `ENOEXEC` i linia w logu. Test: `dynlib/bad/textreloc.prx` (pierwszy wpis RELA → 0x100, tekst) → `ENOEXEC`, w `dmesg` „relocation at 0x100 outside its writable segments” |
| D9 | `sce_dynlib_sys.c:160–190` | bug | 594, który padł po załadowaniu (brak modułu z DT_NEEDED, odrzucona relokacja), zostawiał obiekty w tablicy: następny 594 tej ścieżki oddawał handle niezrelokowanego modułu (skok w niezwiązany PLT), a każdy kolejny 594 padał na nim w `relocate_pending` | **poprawione**: `sce_dynlib_unload_after()` zdejmuje, odmapowuje i zwalnia wszystko, co to wywołanie załadowało. Test: po `textreloc.prx` 592 pokazuje tyle samo obiektów co przed, a późniejsze 594 działają |
| D10 | `sce_dynlib_sys.c:192–211` | bug | 595 schodził tylko do `refs = 1` i logował „unsupported”: moduł miał na zawsze ważny handle z `ref_count 1`, więc nieaktualny handle działał dalej po `fini` w libkernel | **poprawione**: ostatnie 595 wycofuje obiekt. Handle nie wracają (tylko rosną); 591/592/595/608/649 i wyszukiwanie po ścieżce i nazwie modułu go nie widzą; kolejny 594 tego pliku ładuje świeżą kopię z nowym handle. Mapowanie zostaje (M2), więc kod związany ze starą kopią działa. Testy: `dynlib_test` 29 i 30 |
| D11 | `sce_dynlib_sys.c:48–65` | bug | `sce_dynlib_load_path` otwierał wszystko i kopiował jako kod wykonywalny: moduł z systemu plików zamontowanego `noexec` stawał się kodem (`mmap` z `PROT_EXEC` takiego pliku odmawia), urządzenie było czytane jak plik | **poprawione**: jak exec (`exec_check_permissions`), zwykły plik na montażu bez `MNT_NOEXEC`, inaczej `EACCES`. Bit wykonania nie jest wymagany (jak `dlopen` rtld). Testy: tmpfs `noexec`, `/dev/zero`, katalog → `EACCES` |
| D12 | `sce_dynlib_sys.c:55–57` | bug | Otwarcie urządzenia (tty) mogło blokować z zablokowaną tablicą, a przez D14 także fork i exit całego systemu. FIFO nie blokuje: `fifo_open` odrzuca otwarcie z kernela bez pliku (`EINVAL`, READ i MEASURED) | **poprawione**: `FNONBLOCK` i D11. Test: FIFO kończy się od razu błędem |
| D13 | `imgact_sce.c:94–102` | FreeBSD-style | Exec brał sx tablicy przy zablokowanym vnode obrazu, a 594/599 otwierają moduły (blokady vnode) pod sx: odwrotne kolejności. Zakleszczenia nie ma (tablica exec jest nowa, proces jednowątkowy), ale WITNESS by to zgłosił | **poprawione**: exec bierze sx przed ponownym zablokowaniem vnode. Kernel nie ma WITNESS, więc sprawdzone czytaniem; exec obrazów Sony w `run.py` działa |
| D14 | `sce_dbg.c:85` | bug | `kern.sce.dynlib_maps` spał na sx tablicy z trzymanym `allproc_lock`: 594 czytający wolny plik wstrzymywał każdy fork i exit za czytelnikiem | **poprawione**: `sx_try_slock`; proces w trakcie ładowania jest pomijany. Test: sprawdzenie „dynlib_maps while Sony processes come and go” przechodzi |
| D15 | `sce_dynlib.c:259–266` | dead code | `sce_libref` dostawał `is_module`, a obie gałęzie wyrażenia na `version` były takie same (ADR-010) | **poprawione**: argument usunięty |
| D16 | `imgact_sce.c:103–110` | diagnostyka | Odrzucony obraz nie mówił dlaczego (proces dostawał tylko `Abort trap`) | **poprawione**: `imgact_sce: the image cannot be loaded (error N)` na terminalu; używają tego testy |
| W1 | `sce_dynlib.c:474–482` | won't fix | Segmenty są kopiowane `vn_rdwr(UIO_USERSPACE)` do pamięci procesu przy zablokowanym vnode i sx. Gdyby inny wątek podmienił rezerwację na mapowanie tego samego pliku, page fault w kopiowaniu sięgnąłby po zablokowany vnode | **won't fix**: mapowanie plików COW (M2) usuwa tę ścieżkę kopiowania; dotyczy tylko własnego procesu (ASSUMED rzadkie) |
| W2 | `sce_dynlib.c:288–289`, `734`, `787` | won't fix | `DT_INIT`/`DT_FINI` i `st_value` nie są ograniczane do obrazu | **won't fix**: to tylko adresy przestrzeni użytkownika, które oddajemy libkernel albo zapisujemy w GOT procesu; obraz szkodzi wyłącznie sobie |
| W3 | `sce_dynlib.c:300–307` | won't fix | Tablice w DYNLIBDATA pod niewyrównanym offsetem są czytane jako `Elf64_Sym`/`Elf64_Rela` | **won't fix**: amd64 czyta niewyrównane słowa, kernel jest budowany bez SSE; odrzucenie mogłoby złamać prawdziwe obrazy (wyrównania Sony nie sprawdzałem) |
| W4 | `sce_dynlib_sys.c:112–117` | won't fix | Nazwa modułu z DT_NEEDED z „/” albo „..” wychodzi poza katalogi wyszukiwania | **won't fix**: proces może i tak podać 594 dowolną ścieżkę; D11 dotyczy pliku końcowego |
| W5 | `sce_dynlib_sys.c:185–186` | won't fix | Gdy `copyout` handle po udanym 594 zawodzi, referencja zostaje | **won't fix**: błąd wołającego, skutek tylko w jego procesie |
| W6 | `sce_dbg.c:46–51` | won't fix | `sce:::dynlib-map` odpala też dla obiektów, które D9 potem wycofuje (nie ma sondy unmap) | **won't fix**: narzędzie S20; sonda unmap przyjdzie z prawdziwym unloadem (M2) |
| W7 | `sce_dynlib.h:13–35` | won't fix | Stałe `DT_SCE_*`, których kod nie używa (np. `HASH`, `FINGERPRINT`) | **won't fix**: dokumentują format w jednym miejscu; ADR-010 dotyczy ścieżek kodu |
| W8 | `sce_dynlib_sys.c:283–326` | przejrzane | 608: wyciek stosu albo sterty przy `copyout` 0x1a8 bajtów? | bez uwag: bufor z `M_ZERO`, struktura bez dziur (asercje rozmiaru i offsetów w `.h`), `name` przez `strlcpy` do wyzerowanego bufora |
| W9 | `sce_dynlib_sys.c:242–266` | przejrzane | 592/659: `copyout` pod współdzielonym sx | bez uwag: sx pozwala spać, ścieżka page fault nie bierze `sp->lock` |
| W10 | `sce_dynlib.c:789–790` | przejrzane | `R_X86_64_DTPMOD64` do obiektu bez TLS zapisuje 0 | bez uwag (ASSUMED): libkernel nie sięga do DTV dla takiego modułu |

Kolejność blokad po poprawkach (READ): `sx` tablicy → vnode → mapa vm (`vm_map_*`,
`proc_writemem`); `PROC_LOCK` tylko bez sx (`sce_proc_get`, `sce_proc_hold`); `allproc_lock` → próba
`sx` bez spania (`sce_dbg.c`). Ścieżki w odwrotnej kolejności nie ma.

### Druga runda (niezależny review, 2026-10-18)

Numery linii z `harden/dynlib` @ `6237df5`. Poprawki w commicie `6c80d7c`. Testy dla S1–S7 są w
`op-s98.8` (filtr bezpieczeństwa zatrzymywał pracę nad nimi); pełne `tests/orbis/run.py` po poprawkach:
56/56 (MEASURED), czyli poprawki nie psują niczego, co już było sprawdzane.

| # | Plik:linia | Ciężar | Znalezisko | Poprawka |
|---|---|---|---|---|
| S1 | `sce_dynlib.c:437` | bug | `PT_LOAD`/`PT_SCE_RELRO` z `p_memsz == 0` pomijał wszystkie sprawdzenia, a pętla wypełniania czytała `p_filesz` bajtów pod `base + p_vaddr`: zapis pod dowolny adres użytkownika | **poprawione** (bez testu): `p_filesz > p_memsz` → `ENOEXEC` przed pominięciem pustego segmentu; każdy odczyt ograniczony do `[lo, hi)` |
| S2 | `sce_dynlib_sys.c:194`, `sce_dynlib.c:969` | bug | Nieudane 594 mogło zostawić wiszące wpisy GOT: `relocate_pending` przechodził całą listę, więc starszy, niezrelokowany obiekt (po nieudanym 599) wiązał się z obiektami, które rollback potem zwalniał | **poprawione** (bez testu): flaga `pending`; wywołanie relokuje tylko własne obiekty i wiąże tylko z własnymi albo zrelokowanymi; `sce_dynlib_settle()` na końcu 594 i 599; nieudane 599 zostawia obiekty, a 594 ich ścieżki zwraca `ENOEXEC` |
| S3 | `sce_dynlib.c:969` | ABI risk | Wycofany obiekt, który nigdy się nie związał, psuł każde następne 594 (`ENOENT`) | **poprawione** (bez testu): `relocate_pending` pomija `unloaded` |
| S4 | `sce_dynlib.c:722–737` | ABI risk | Wyszukiwanie symbolu liniowe na relokację, pod wyłącznym `sx`: kwadratowy koszt dla wrogiego obrazu | **poprawione** (bez testu): limity 128 Ki symboli, 1 Mi RELA, 8192 JMPREL (×4 maksimum z 413 modułów 11.00, READ), `maybe_yield()` co 1024 relokacje; hash `DT_SCE_HASH` w M2 |
| S5 | `sce_dynlib_sys.c:59` | bug | `vn_open` uruchamiał `VOP_OPEN` urządzenia przed sprawdzeniem `VREG`/`MNT_NOEXEC` | **poprawione** (bez testu): `namei(LOCKLEAF \| LOCKSHARED)`, sprawdzenie, potem `vn_open_vnode(FREAD)`; kontrakt `vn_open_vnode` sprawdzony w `vfs_vnops.c` (READ) |
| S6 | `sce_dynlib.c:491–495` | ABI risk | Rezerwacja obrazu nie była liczona do `RLIMIT_VMEM`/racct (swap reserve liczy `vm_map_insert`, READ) | **poprawione** (bez testu): `kern_mmap_racct_check()` przed rezerwacją, jak w `vm_mmap_object()` |
| S7 | `sce_dynlib_sys.c` (W4) | bug | Nazwa `DT_SCE_NEEDED_MODULE` z „/” albo „..” wychodziła poza katalogi wyszukiwania | **poprawione** (bez testu): `ENOENT` i wpis w logu; W4 nie jest już „won't fix” |
| S8 | `tests/orbis/dynlib/main.c:292` | test gap | Check 26 przyjmował dowolny errno | otwarte w `op-s98.8` |
| S9 | `tests/orbis/dynlib/main.c:288` | test gap | Check 24 nie odróżniał powodu `ENOEXEC` | częściowo: każdy `ENOEXEC` loguje teraz powód (`sce_dynlib_refused`); asercja w `op-s98.8` |
| S10 | `tests/orbis/run.py:207–211` | test gap | Test D14 nie mógł wykryć błędu (nic nie trzymało `sp->lock`) | otwarte w `op-s98.8` |
| S11 | `sce_dynlib.c` (moduł z `lo != 0`) | bug | Wyciek `obj` (`goto out` zamiast `out_free`) | **poprawione** (bez testu) |

## 2. Testy (MEASURED)

`tests/orbis/run.py` (QEMU TCG, kernel z gałęzi po ostatnim commicie): **56/56**.

Nowe w `build.py` (`build_hostile`): obrazy zrobione z naszych własnych przez łatanie nagłówków,
bez bajtów Sony. Z `syscalls`: `bad/misaligned`, `bad/overlap`, `bad/offwrap`. Z `dynlib_test`:
`bad/tlsalign`, `bad/tls2`. Z `testmod.prx`: `dynlib/bad/textreloc.prx`, `dynlib/bad/misaligned.prx`,
`dynlib/bad/strtab.prx`.

Nowe w `run.py` (17):

1. pięć wrogich executable odrzuconych z `ENOEXEC` (jedno sprawdzenie na obraz);
2. odrzucone executable zwalniają tablicę (`vmstat -m`, `sce_dynlib` bez zmian);
3. odrzucona relokacja tekstu jest w logu;
4. dziesięć sprawdzeń `dynlib_test` osobno: tekst-relokacja `ENOEXEC`; nic nie zostaje po
   nieudanym 594; moduł niewyrównany i strtab poza DYNLIBDATA `ENOEXEC`; FIFO od razu błąd;
   urządzenie, `noexec` i katalog `EACCES`; ostatnie 595 wycofuje handle; ponowny 594 daje nową
   kopię, a stare wiązanie działa.

`run.py` montuje przed `dynlib_test` tmpfs z `noexec` w `/tmp/nx` i robi FIFO `/tmp/fifo.prx`.

Na `main` sprawdzenia D2, D4, D8, D10 i D11 nie przechodzą (READ z kodu: `misaligned` się ładuje,
`textreloc.prx` łata tekst i 594 zwraca 0, ostatnie 595 zostawia `ref_count 1`, `noexec` się ładuje).
Na `main` ich nie uruchamiałem.

## 3. Luki M2 (nie poprawki)

- **exec ładuje libkernel** (S05): dziś `AT_BASE` = 0 i libkernel nie jest w tablicy.
- **599 a DT_NEEDED obiektów z exec**: 599 przetwarza tylko DT_NEEDED executable i tego, co z
  niego wynika; obiekty, które exec załaduje sam (libkernel), M2 musi objąć tym samym przebiegiem.
- **Polityka nierozwiązanych importów** (op-s98.6): dziś każdy nierozwiązany import kończy 594/599
  `ENOENT`.
- **Format PS5 7.00** (S12): osobna gałąź loadera.
- **Mapowanie plików COW** zamiast kopiowania (usuwa też W1).
- **Prawdziwy unload**: odmapowanie wycofanego obiektu, liczniki referencji zależności, sonda
  unmap (W6). Dziś wycofane obiekty liczą się do `SCE_DYNLIB_MAX_OBJS` (256), więc proces, który
  załaduje 256 modułów w ciągu życia, dostaje potem `ENOMEM`.
- Wyszukiwanie przez `DT_SCE_HASH` (dziś liniowe) i ponowne `RELRO` read-only po późnym wiązaniu.

## 4. Propozycje (do beadów, bez zmian w `docs/architecture/`)

1. Rozdział 04 może zapisać regułę 16 KiB dla segmentów modułów jako kontrakt loadera (dziś jest
   tylko w S07) i to, że relokacje piszą wyłącznie do segmentów zapisywalnych i RELRO.
2. Warto zmierzyć na konsoli (E-test S04): `EACCES` czy inny kod dla 594 z `noexec`, z urządzenia
   i z katalogu, oraz co konsola robi z handle po ostatnim 595.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`.
