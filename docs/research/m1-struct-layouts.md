# M1: testy układu struktur kernela (`op-5xv.3`) — projekt

Stan: **zaakceptowany i zaimplementowany** (decyzje i wyniki w punkcie 6).
Oznaczenia: **MEASURED** (zmierzone), **READ** (przeczytane w źródle), **ASSUMED** (założone).
Dane: orbdata `f35563c` (blokada `contracts/orbdata.lock`), FreeBSD `03d26200a599` (`tools/pins`),
OpenProspero `main` przy `56e81fd`. Skrypty odczytu orbdata (tylko `git show` przy blokadzie) są w
katalogu tymczasowym, nie w repozytorium.

## 0. Gdzie są źródła, które wskazuje bead (MEASURED)

- **`orbis_abi.h` nie jest w orbabi, tylko w orbsdk:** `~/src/orbis-ports/orbsdk/abi/orbis_abi.h`.
  Ostatnio zmieniony w commicie `802706e403e1` (2026-09-23); HEAD orbsdk to `aab618d`.
  - To nagłówek pisany ręcznie, dla userspace: `#error`, jeśli nie ma `__ORBIS__`/`__PS4__`. Nie da
    się go dołączyć do builda kernela.
  - Stałe są oznaczone źródłem: `[KERNEL]` (zmierzone na konsoli przez odczyt bufora wypełnionego
    wzorem), `[SONY]`, `[LIBC]` i `[HEADER]`.
  - Dotyczy nas sekcja „[KERNEL] structs libkernel writes” (zmierzone 2026-09-21): `kevent` 32 B i
    jego pola, `timespec` 16, `timeval` 16, `sigaction` 32, `sigset` 16, `rusage` 144, `pollfd`,
    `iovec`, `stack_t`. Do tego sekcje `struct stat` (offsety zmierzone na konsoli) i `struct dirent`.
  - Uwaga z samego nagłówka: `dirent` to kształt nagłówka sysroota, „the kernel side is
    unmeasured”. To nie jest pomiar kernela.
- **orbabi** (`~/src/orbkit-dev/orbabi`) jest generowane z orbdata `a3975d9` przez orbatlas
  `3f7bd7f` (`orbabi.toml`).
  - Commit `a3975d9` nie leży na linii naszej blokady `f35563c`: gałęzie się rozeszły, 20 i 27
    commitów od wspólnego przodka.
  - `include/orbis/libkernel.h` deklaruje tylko prototypy; `struct stat` jest tam deklaracją
    wyprzedzającą bez układu. **orbabi nie daje dziś żadnego układu struktury kernela**, więc go
    nie pinujemy.
- **orbdata `structures.json` libkernel przy blokadzie:** 524 rekordy argumentów. Rekordy funkcji,
  które przekazują wskaźnik prosto do syscalla (`stat`, `fstat`, `sceKernelStat`, `kevent`,
  `sceKernelWaitEqueue` arg1, `clock_gettime`, `getdents`, `sysctl` arg2, `sigaction`…), nie mają
  zakresu ani dostępów: libkernel sam nie dotyka bufora, więc nie ma czego mierzyć. Przydatne
  rekordy są w tabeli w punkcie 1.

## 1. Struktury, które personality kopiuje z procesu Sony albo do niego

### Dziś (MEASURED: grep `copyin|copyout|SYSCTL_IN` w `kernel/sys/compat/{orbis,sce}`)

| Struktura | Definicja | Kopiowanie | Źródła prawdy (punkt 2) |
|---|---|---|---|
| `sce_module_info_ex` (0x1a8) z `sce_module_segment` (16 B) | `sce/sce_dynlib.h:65`, `:71` | `sce_dynlib_sys.c:346` (copyin pola `size`), `:377` (copyout całości) | orbdata `f7KBOafysXo:arg2` (dolne ograniczenie 0x1a8); `read:libkernel.sprx@11.00#0x1eb0` (pola) |
| `sce_kevent` (32 B, `kevent` FreeBSD 11) | `sce/sce_event.c:64`, ręczny assert rozmiaru `:73` | `sce_event.c:265` (copyin listy zmian), `:296` (copyout zdarzeń) | orbsdk `ORBIS_ABI_KEVENT_*` (konsola); orbdata akcesory `sceKernelGetEvent*` arg0; FreeBSD `struct freebsd11_kevent` (`sys/sys/event.h:96`) |
| `struct bintime` (16 B), dane filtra HR timer | FreeBSD `sys/sys/time.h:53` | `sce_event.c:237` | orbdata `sceKernelAddHRTimerEvent` `R74tt43xP6k:arg2` (zakres 16, odczyty 0/8 i 8/8) |
| `struct timespec` (16 B), timeout 363 | FreeBSD | `sce_event.c:318` | orbsdk `ORBIS_ABI_TIMESPEC_SIZE`; orbdata `sceKernelNanosleep` `QvsZxomvUHs:arg1` (zapis 0/16), `pthread_cond_timedwait` `27bAgiJmOh0:arg2` (odczyty 0/8, 8/8) |
| tablica `u_long` `AT_PAGESIZES` | — | `orbis/orbis_sysvec.c:119` | FreeBSD (natywny zapis auxv), `read:` S05/S07 |

Skalary bez struktury (rozmiar wynika z prototypu w `syscalls.toml`, nie z `types.toml`):
- 591 adres u64 (`sce_dynlib_sys.c:288`);
- 592/659 tablica `int` uchwytów i licznik `size_t` (`:311`, `:318`);
- 594 uchwyt `int` (`:235`);
- 649 wartość 8 B (`:410`);
- 598 dwa u64 (`:434`, `:436`);
- 202 nazwa `int[2]`, `size_t`, `int` (`sce_vm.c:172–188`);
- napisy `copyinstr` (`sce_dynlib_sys.c:207`, `:277`, `sce_mdbg.c:71`).

Licznik w 592 ma 8 B (`size_t`) według odczytu S04; przy tej strukturze to READ, nie fakt orbdata.

Poza zakresem:
- **`sce_event_post_req`** (`sce_event.c:330`): to nasz własny sysctl testowy, a nie ABI Sony.
- **Struktury pliku ELF** (`Elf64_Dyn`, `Elf64_Sym`, `Elf64_Rela`): `sce_dynlib.c:306–311` sprawdza
  je w czasie ładowania wobec `DT_SCE_SYMENT`/`DT_SCE_RELAENT`. To format pliku, a nie układ
  przekazywany przez syscall.

### Następne w M1 i tuż za nim (READ: bead-y i `docs/research/s06-syscalls-orbis.md`)

| Struktura | Kiedy | Źródła prawdy |
|---|---|---|
| `struct timespec` dla 232/234 (`clock_gettime`/`clock_getres`, adaptery) | `op-5xv.7` (M1) | jak wyżej |
| `struct sigevent` dla 235 `ktimer_create` (adapter) | `op-5xv.7` (M1) | FreeBSD `sys/sys/signal.h:173`. Brak faktu orbdata i stałej orbsdk. Że układ Sony = FreeBSD, to ASSUMED; wymaga eksperymentu |
| `freebsd11_stat` (188, 189, 190, 493) | pierwszy żywy rekord `COMPAT11` (S06: M3) | orbsdk `ORBIS_ABI_STAT_*` (konsola); FreeBSD `sys/sys/stat.h:122` |
| `freebsd11_dirent` (196, 272) | jw. | FreeBSD `sys/sys/dirent.h:80`; orbsdk `ORBIS_ABI_DIRENT_*` to tylko kształt nagłówka, niezmierzony po stronie kernela |
| `freebsd11_statfs` (395–397) | jw. | tylko FreeBSD `sys/sys/mount.h:116` |
| informacje o aplikacji 0x48 B (sysctl `{CTL_KERN, KERN_PROC, 35, pid}`) | adapter 202 (S05) | tylko `read:` (S05); bez faktu orbdata |

## 2. Źródło prawdy dla każdej struktury i jak się do niego odwołać

Rodzaje źródeł, od najsilniejszego:

1. **Pomiar na konsoli w orbsdk** (`[KERNEL]` w `orbis_abi.h`): offsety i rozmiary odczytane z
   bufora, który zapisał kernel albo libkernel. Dziś dotyczy `kevent`, `timespec` i `stat`.
2. **orbdata `structures.json`.** Dziś fakt ma tylko formę dolnego ograniczenia: zakres dostępów
   mieści się w `size`.
   - Rekordy akcesorów zdarzenia dają więcej: każdy czyta dokładnie jedno pole (MEASURED, wszystkie
     `evidence: observed`, `libkernel_sys` równe):
     - `sceKernelGetEventId` `mJ7aghmgvfc:arg0` (0/8);
     - `…Filter` `23CPPI1tyBY:arg0` (8/2);
     - `…Fflags` `Q0qr9AyqJSk:arg0` (0xc/4);
     - `…Error` `Uu-iDFC9aUc:arg0` (0xc/4);
     - `…Data` `kwGyyjohI50:arg0` (0x10/8);
     - `…UserData` `vz+pg2zdopI:arg0` (0x18/8).
   - Dostęp pod offsetem jest MEASURED. To, że jest to pole `data`, wynika z nazwy funkcji
     (`names`, napisane przez człowieka), czyli READ.
   - `flags` (10/2) nie ma akcesora.
3. **Własny typ FreeBSD** (`freebsd11_*`, `bintime`, `timespec`, `sigevent`): mówi, co kernel
   skopiuje, a nie, czego oczekuje Sony. Assert na nim pilnuje, żeby podniesienie pinu FreeBSD nie
   zmieniło układu po cichu.
4. **`read:`** (S04, S05): odczyt kodu libkernel własnymi słowami z adresem. Wymaga potwierdzenia
   eksperymentem.

**Jak odwołać się do orbsdk bez przepisywania (rozdział 11):** proponuję nową formę faktu dla pola
albo rozmiaru:

```toml
fact = "orbsdk@802706e403e1:abi/orbis_abi.h#ORBIS_ABI_KEVENT_FILTER"
```

- **Blokada:** commit orbsdk w `contracts/orbsdk.lock` (pełne 40 cyfr, jak `orbdata.lock`).
- **Odczyt:** `check` czyta plik przez `GitReader` przy tym commicie (nigdy z kopii roboczej).
  Znajduje stałą wyliczenia `NAME = <stała C>` poza komentarzami (czytnik `tools/contracts/source.py`
  z `op-5xv.2`) i porównuje ją z offsetem albo rozmiarem w `types.toml`. Brak stałej albo inna
  wartość to nazwany błąd.
- **Tylko pomiar:** przyjmujemy wyłącznie stałe z sekcji oznaczonej `[KERNEL]`. Stałe `dirent`
  stoją w sekcji `[KERNEL]`, ale sam nagłówek mówi, że to kształt nagłówka. Dlatego dla `dirent`
  stała orbsdk nie jest faktem, tylko odnośnikiem w komentarzu.
- **Do decyzji (D1):**
  - (a) ta forma faktu i blokada orbsdk;
  - (b) bez blokady, stałe orbsdk tylko w komentarzach (słabiej: nic nie sprawdza dryfu);
  - (c) najpierw przenieść pomiary orbsdk do orbdata jako nowy rodzaj dowodu po stronie OrbAtlas.
    Długoterminowo poprawne, ale to decyzja OrbAtlas i poza tym zadaniem.
  - Rozdział 11 wymienia dziś jako źródło orbabi, nie orbsdk, a rozdział 03 mówi, że „pierwszy
    zestaw pochodzi z asercji orbsdk”. Wybór (a) wymaga dopisku w rozdziale 11 (Twoim).
- **Fakt pola z orbdata (D2):** `fact` przy polu w postaci
  `orbdata@…/structures.json#structures.libkernel:<NID>:arg<N>`.
  - `check` żąda, żeby rekord miał dostęp dokładnie pod offsetem pola o szerokości równej
    rozmiarowi pola. Do tego obowiązują reguły dzisiejszego faktu struktury: zgodne `from` i zakres
    nie większy niż `size`.
  - To nie łamie zasady z rozdziału 11 („fakt o strukturze to dolne ograniczenie, nie offsety”):
    fakt dowodzi dostępu pod offsetem, a przypisanie go do pola opiera się na nazwie akcesora.
  - Raport liczy takie pola osobno jako „dostęp akcesora”.
  - Do decyzji: przyjąć tę formę albo zostawić akcesory jako komentarz.

Proponowane rekordy (wszystkie wartości z tabeli w punkcie 1):

| Struktura | `size`/`align` | Pola z faktem |
|---|---|---|
| `sce_module_info_ex` | 0x1a8 / 8, jak dziś | 5 pól z `read:`. Po eksperymencie (punkt 3) rozmiar z wyniku konsoli; fakt dalej `read:` + orbdata, z opisem wyniku w notatce |
| `sce_module_segment` | 16 / 8 | `addr`, `size`, `prot` z `read:` (S04) |
| `sce_kevent` | 32 / 8 | wszystkie 6 pól: orbsdk dla 6, akcesor orbdata dla 5 (bez `flags`) |
| `freebsd11_kevent` | 32 | te same fakty co `sce_kevent`: assert, że FreeBSD pod pinem ma ten sam układ |
| `bintime` | 16 | `sec` 0/8, `frac` 8/8: orbdata `R74tt43xP6k:arg2` |
| `timespec` | 16 | `tv_sec` 0/8, `tv_nsec` 8/8: orbsdk (rozmiar), orbdata `27bAgiJmOh0:arg2` (dostępy) |
| `freebsd11_stat` | wpis, gdy pierwszy rekord `COMPAT11` stanie się żywy | 12 pól z orbsdk `ORBIS_ABI_STAT_*` |
| `sigevent` | wpis z `op-5xv.7` | tylko FreeBSD i `read:`; bez faktu orbdata dodamy go dopiero z eksperymentem |

`freebsd11_dirent` i `freebsd11_statfs` czekają na żywe rekordy w M3; nie dodajemy ich teraz.

## 3. Co jest generowane i jakie testy gdzie biegną

### Generowane (`tools/contracts`)

- **`types.toml` dostaje pole `defined_by`:**
  - `personality` (domyślne, jak dziś): definicję C pisze człowiek w `header`, a generator pisze
    `<header>_layout.h`, który nagłówek dołącza na końcu;
  - `freebsd`: typ FreeBSD. Asercje idą do jednego wygenerowanego pliku
    `kernel/sys/compat/orbis/orbis_freebsd_layout.h`, który dołącza `orbis_sysvec.c`. Plik definiuje
    potrzebne `_WANT_FREEBSD11_KEVENT` przed `sys/event.h` (READ: `freebsd11_kevent` jest tylko pod
    tym makrem; `freebsd11_stat` i `freebsd11_dirent` są też pod `_KERNEL`).
- **Pole `fact` przy `[[struct.field]]`** jest opcjonalne. Pole bez faktu dziedziczy fakt struktury
  (dziś: `read:`).
- **Komunikat każdej asercji wskazuje fakt,** np.
  `"sce_kevent.filter: offset 0x8 (orbsdk@802706e403e1:abi/orbis_abi.h#ORBIS_ABI_KEVENT_FILTER)"`.
  Błąd kompilacji od razu mówi, który pomiar się nie zgadza.
- **`sce_kevent` przenosi się z `sce_event.c` do `sce_event.h`** (`types.toml` wymaga nagłówka).
  Ręczny assert `sce_event.c:73` znika, bo zastępuje go wygenerowany. Zmiana w `sce_event.c` jest
  mechaniczna.
- **Nowe sprawdzenia w `check`:**
  - fakt orbsdk (punkt 2);
  - fakt pola z orbdata;
  - nazwa i nagłówek typu FreeBSD istnieją pod pinem;
  - plik `orbis_freebsd_layout.h` jest dołączany przez kod personality i jest w `SRCS` modułu
    (ten sam czytnik co dla `MODULE_DEPEND`).

### Testy

- **Asercje w czasie kompilacji (kernel, krok `build` w `tools/check.sh`).** Sprawdzają, że
  definicje C mają układ z kontraktu. Nie sprawdzają, że kernel kopiuje tyle bajtów, ile trzeba.
- **Test w gościu (warto, mały koszt):** dwa sprawdzenia w istniejących obrazach, z kotwicami
  rekordów 363 i 608, wypełniane wzorem jak eksperyment konsolowy, żeby teksty dało się porównać:
  - `events.c`: wait na dwa zdarzenia do bufora 160 B wypełnionego wzorem. Drugie zdarzenie musi
    być pod offsetem 32, a bajty od 64 nietknięte (ten sam pomiar co orbsdk `s.kevent`);
  - `dynlib/main.c`: 608 do bufora 0x200 wypełnionego wzorem z `size` = 0x1a8 zapisuje do 0x1a8 i
    nie dalej.
  - Te sprawdzenia łapią błąd, którego asercje nie widzą: zły rozmiar w `copyout`.
- **Eksperyment konsolowy 608:** `tests/experiments/m1_info_ex_size.c` (szkic w tym commicie,
  oczekiwany wynik pusty, nieuruchomiony).
  - Pierwszy uchwyt z 592; dla `size` 0x1a8, 0x1b0, 0x1a0, 0x160, 0x130 i 0: bufor 0x200 z 0xA5,
    608(h, 1, buf).
  - Zapisuje rc, carry, `size` po wywołaniu, do którego bajtu wywołanie pisało i czy 0x1a8–0x1af
    zostały nietknięte.
  - Odpowiada na pytanie z `op-5xv.1`: czy cała struktura ma 0x1a8 i czy kernel PS4 odrzuca inny
    `size` (nasz kernel daje `EINVAL`, `sce_dynlib_sys.c:349`).
  - Uruchomienie z właścicielem przez `ps4-abi-console-run`, później. Wynik trafi do `.expected`, a
    test w gościu porówna się z nim.
- **ATF (`op-5xv.5`):** testy w gościu przejdą tam razem z resztą.

## 4. Koszt i ryzyko

- **Co dziś psuje build:** tylko asercje `sce_module_info_ex` (5 pól, rozmiar, wyrównanie) i ręczny
  assert rozmiaru `sce_kevent`.
  - Zła liczba w `types.toml` albo zła definicja C kończy build kernela błędem
    `_Static_assert` w `sce_dynlib.h`.
  - Komunikat podaje dziś strukturę i pole, a po zmianie także fakt.
- **Po zmianie:**
  - Każda rozbieżność między kontraktem a definicją C (nasza albo FreeBSD pod pinem) to błąd
    kompilacji `orbis.ko` z faktem w komunikacie.
  - Rozbieżność między kontraktem a źródłem (orbsdk, orbdata) to błąd kroku `contracts`, zanim
    ruszy build.
  - Podniesienie pinu FreeBSD, które zmienia `freebsd11_*`, `bintime` albo `timespec`, zatrzyma
    build.
- **Czego asercje nie złapią:**
  - Kontrakt i definicja C mogą być błędne zgodnie, bo oba pochodzą z tego samego `read:`. Łapie to
    tylko konsola (eksperyment) albo test w gościu porównany z wynikiem konsoli.
  - Dla `sce_module_info_ex` pięć offsetów pól stoi wyłącznie na `read:`.
- **Koszt:**
  - generator: pole `defined_by`, fakt pola i fakt orbsdk (około 150 linii z testami);
  - `contracts/orbsdk.lock`;
  - przeniesienie `sce_kevent` do nagłówka;
  - dwa sprawdzenia w gościu;
  - zero kosztu w czasie działania.
- **Ryzyko:**
  - orbsdk zmieni nazwę stałej: `check` zgłosi nazwany błąd przy podniesieniu blokady orbsdk, a
    nie po cichu;
  - orbsdk to repozytorium SDK, nie zbiór danych: czy jego pomiary mają status faktu, rozstrzyga
    D1.

## 5. Decyzje do podjęcia

- **D1:** forma faktu orbsdk z blokadą (`orbsdk@<commit>:abi/orbis_abi.h#<STAŁA>`,
  `contracts/orbsdk.lock`), tylko komentarz, czy najpierw ingest do orbdata.
- **D2:** fakt pola z rekordu akcesora orbdata (dostęp pod offsetem o szerokości pola).
- **D3:** typy FreeBSD w `types.toml` z `defined_by = "freebsd"` i jednym wygenerowanym plikiem
  asercji w `compat/orbis`; czy także `freebsd11_kevent` (krzyżowo z `sce_kevent`).
- **D4:** dwa sprawdzenia w gościu (363 i 608) z kotwicami teraz, czy po wyniku konsoli.
- **D5:** czy `sigevent` (235) czeka na eksperyment, czy wchodzi teraz jako typ FreeBSD z samym
  `read:`.

## 6. Decyzje i implementacja (`op-5xv.3`)

### Decyzje

- **D1 (właściciel):** orbsdk jest drugim źródłem faktów. Forma
  `orbsdk@<commit>:abi/orbis_abi.h#<STAŁA>`, commit w `contracts/orbsdk.lock`, odczyt przez git
  przy blokadzie (`$ORBSDK`, domyślnie `~/src/orbis-ports/orbsdk`). Liczą się tylko stałe z sekcji
  `[KERNEL]`; sekcja `struct dirent` jest odrzucona. Brak checkoutu kończy krok `contracts`
  błędem.
- **D2:** fakt pola z rekordu akcesora orbdata wymaga dostępu dokładnie pod offsetem pola o jego
  szerokości. Raport liczy takie pola osobno („access-named”).
- **D3:** `defined_by`, `orbis_freebsd_layout.h`, `fact` przy polu, fakt w każdym komunikacie
  asercji, `sce_kevent` w `sce_event.h`, rekord krzyżowy `freebsd11_kevent`.
- **D4:** oba sprawdzenia w gościu z kotwicami.
- **D5:** `sigevent` bez rekordu; przyjdzie z `op-5xv.7`.

### Co zrobiono

- **Blokada orbsdk:** `contracts/orbsdk.lock` = `aab618d819231da9a916c70bcc7f1a5c5400db9f` (HEAD
  orbsdk; `abi/orbis_abi.h` ostatnio zmieniony w `802706e4`).
- **Czytnik:** `tools/contracts/source.py` `enum_constants` czyta wyliczenia poza komentarzami i
  przypisuje każde do sekcji z nagłówka komentarza `/* ---- [TAG] tytuł`. Znaczniki sekcji są
  parsowane, nazwy stałych nie są wpisane na sztywno. Odrzucona jest tylko sekcja o tytule
  `struct dirent`, z powodem w kodzie (`facts.ORBSDK_REFUSED`).
  - Stała poza `[KERNEL]`, której nie ma, podana dwa razy albo o wartości niebędącej jedną stałą
    całkowitą C to nazwany błąd.
- **Fakty:**
  - fakt orbsdk na strukturze równa się `size`, na polu offsetowi;
  - fakt orbdata na polu przechodzi reguły faktu struktury i ma dostęp `offset`/`width` równy
    polu;
  - fakt nie może zawierać cudzysłowu ani backslasha, bo trafia do napisu C.
- **Rekordy `types.toml`** (6 struktur, 24 pola):
  - `sce_module_info_ex` bez zmian liczb;
  - nowy `sce_module_segment` (`read:`);
  - `sce_kevent` (personality) i `freebsd11_kevent` (FreeBSD, `_WANT_FREEBSD11_KEVENT`), oba z
    sześcioma polami: orbsdk dla wszystkich, akcesor orbdata dla pięciu;
  - `bintime` i `timespec` (FreeBSD).
  - Raport: pola z faktem orbsdk 12, access-named 14, bez zmierzonego offsetu (`read:` albo brak
    faktu) 8.
- **Generowane:**
  - `sce_dynlib_layout.h` (teraz z faktami w komunikatach);
  - nowy `sce_event_layout.h`;
  - nowy `compat/orbis/orbis_freebsd_layout.h`.
  - `check` sprawdza, że nagłówek FreeBSD pod pinem definiuje każdą strukturę oraz że jakiś plik
    z `SRCS` modułu dołącza `orbis_freebsd_layout.h` jako pierwszy nagłówek
    (`orbis_sysvec.c`).
- **Kernel:** `struct sce_kevent` przeniesiona z `sce_event.c` do `sce_event.h`; ręczny assert
  rozmiaru usunięty (zastępuje go wygenerowany). `orbis_sysvec.c` dołącza
  `orbis_freebsd_layout.h` jako pierwszy.
- **Testy w gościu (z kotwicami rekordów):**
  - 363: `events.c` „363 kevent: two events in a 160-byte buffer, the second at offset 32,
    nothing written from 64 on”;
  - 608: `dynlib/main.c` „608 writes its 0x1a8-byte result and nothing from 0x1a8 on”.
  - Oba przechodzą w TCG.
- **Poprawka w `run.py`:** wyrażenie linii `ok` nie przyjmowało prefiksu klogu
  `[<pid> dynlib_test] `, z jakim linie `dynlib_test` (pisane przez 601) trafiają na konsolę.
  Kotwica do `dynlib/main.c` nie mogła więc nigdy przejść. MEASURED: pierwszy pełny
  `check.sh` dał „56/57” z tą kotwicą jako niezaliczoną, choć linia
  `dynlib: ok   608 writes …` była na konsoli. Po poprawce przechodzi; to nie był błąd kernela.
- **Eksperyment:** `tests/experiments/m1_info_ex_size.c` kompiluje się regułami payloadu
  `tests/orbis/build.py` (`build_payload`, runtime `abi-core/runtime` z ps4-abi-console-run, z
  którego pochodzi `ps4abi.h`). MEASURED: ELF 10960 B; kontrolnie `dynlib_list.c` tak samo
  (11336 B). IDE nie widzi `ps4abi.h`, bo ten nagłówek jest w ps4-abi-console-run, nie w
  repozytorium. Nieuruchomiony; `.expected` pusty.

### Sprawdzenia (MEASURED)

- `unittest -W error`: 76 testów OK. W tym kompilacja clang obu wygenerowanych nagłówków wobec
  prawdziwych definicji (`-D_KERNEL`, nagłówki FreeBSD z drzewa przy pinie):
  - pozytywnie: oba nagłówki się kompilują;
  - negatywnie: zła liczba (`sce_kevent.filter`, rozmiar `sce_module_info_ex`, rozmiar
    `freebsd11_kevent`, offset `timespec.tv_nsec`, rozmiar `bintime.frac`) nie kompiluje się, a
    komunikat zawiera fakt.
- `contracts.py check`: ok (orbdata `f35563c2bf5f`, orbsdk `aab618d81923`).
- **Build:**
  - `kernel` i `kernel.full` mają skrót identyczny jak przed zmianą.
  - `orbis.ko` ma inny skrót, ale wszystkie sekcje ładowane poza `.note.gnu.build-id` są bajt w
    bajt takie same (`.text`, `.rodata`, `.data` i reszta).
  - Różnią się tylko `.note.gnu.build-id` i `.gnu_debuglink` oraz w `orbis.ko.full` sekcje
    `.debug_*` (inne numery linii i nowe pliki nagłówków). Build-id liczy się z całego pliku
    razem z informacją debug, więc to skutek, nie zmiana kodu.
- Pełny `tools/check.sh`: PASS w 298 s, `run.py` 57/57; kotwice 363 i 608 zaliczone
  („2 named”).


### Przegląd, runda 1: poprawki

- **Fakt związany ze znaczeniem, nie tylko z wartością.** Recenzent zmierzył cztery fałszywe
  dopasowania; każde jest teraz testem i nazwanym błędem:
  - `ORBIS_ABI_DATA_ST_DEV` (0) dla dowolnego pola pod 0;
  - `TIMESPEC_SIZE` jako rozmiar `sce_module_segment`;
  - akcesor `GetEventId` dla `sce_module_segment.addr`;
  - rekord memset dla pola 32 B pod wielokrotnością 0x20.
- **Reguły orbsdk:**
  - ścieżka tylko `abi/orbis_abi.h`;
  - struktura deklaruje `orbsdk_prefix` (np. `ORBIS_ABI_KEVENT_`);
  - fakt rozmiaru musi być `<prefix>SIZE`, fakt pola `<prefix><POLE wielkimi literami>`.
  - Wyjątek `orbsdk_name` przy polu jest obsługiwany, ale dziś żadne pole go nie używa: nazwy
    wszystkich 12 pól z faktem orbsdk (`ident`, `filter`, `flags`, `fflags`, `data`, `udata` w
    `sce_kevent` i `freebsd11_kevent`) zgadzają się z prefiksem. Wyjątek będzie potrzebny dopiero
    wtedy, gdy nazwa pola w C różni się od nazwy stałej (np. `st_mode` wobec `ORBIS_ABI_STAT_MODE`
    przy `freebsd11_stat`), i wtedy uzasadnienie trafi do tej notatki.
- **Reguły faktu akcesora orbdata:**
  - pole deklaruje `accessor`, a funkcja rekordu musi mieć tę nazwę w orbdata przy blokadzie
    (`external/ps4libdoc/known-names.json`, czytane przez git);
  - dostęp pod offsetem pola musi nie być zapisem zerującym (`zero: true`). Rekord memset może
    być wyłącznie dolnym ograniczeniem rozmiaru struktury.
  - Akcesory w `types.toml`:
    - `sceKernelGetEventId`, `…Filter`, `…Fflags`, `…Data`, `…UserData` (pola `kevent`);
    - `sceKernelAddHRTimerEvent` (`bintime`);
    - `pthread_cond_timedwait` (`timespec`).
- **Nagłówki sekcji orbsdk:** liczy się tylko komentarz otwarty w kodzie w kolumnie 0, poza
  warunkami preprocesora. Wyjątkiem jest strażnik dołączania pliku (`#ifndef X`/`#define X` …
  ostatni `#endif`), który obejmuje cały `orbis_abi.h`. Wyliczenia pod `#if 0` i innymi
  warunkami nie liczą się. Testy: nagłówek w prozie, w napisie, wcięty, wyliczenie pod `#if 0`
  i `#ifdef`, plik ze strażnikiem.
- **Prefiks `ORBIS_ABI_DIRENT_`** jest odrzucany bez względu na tytuł sekcji.
- **`orbis_freebsd_layout.h`:** musi być pierwszą linią kodu `orbis_sysvec.c` (który musi być w
  `SRCS`), poza warunkami.
  - Zamiast `source.unconditional_lines`, które pomija linie dyrektyw, używam `source.line_depths`
    (głębokość warunków dla każdej linii) z tego samego modułu.
  - Odrzucane: dołączenie pod `#if 0`, kod albo `#define` przed nim, dołączenie tylko w innym
    pliku.
- **`align = 8`** dla `freebsd11_kevent`, `bintime` i `timespec`. MEASURED: test clang na
  nagłówkach FreeBSD przy pinie przechodzi z asercją `_Alignof == 8`.
- **Test 608:** `last == 0x1a7`. To ostatni bajt `ref_count` (u32 pod 0x1a4), czyli jego górny
  bajt. Dla każdej liczby mniejszej niż 2^24, także 0, ma wartość 0x00, a `copyout` zapisuje go
  zawsze. Ponieważ 0x00 ≠ 0xA5, warunek trzyma także przy `ref_count` = 0.
- **`run.py`:** prefiks klogu musi nieść nazwę procesu obrazu. `r.image(…, klog="dynlib_test",
  tag="dynlib:")`; linia innego procesu się nie liczy. Obrazy bez klogu przyjmują tylko
  `ok   <nazwa>` od początku linii.
- **Sprawdzenia (MEASURED):**
  - `unittest -W error`: 81 testów OK, w tym testy clang pozytywne i negatywne obu nagłówków;
  - `contracts.py check`: ok;
  - pełny `tools/check.sh`: PASS w 311 s, `run.py` 57/57, kotwice 363 i 608 zaliczone.
