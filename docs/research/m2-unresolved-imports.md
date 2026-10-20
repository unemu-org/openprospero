# M2: nierozwiązane importy przy starcie gry na 11.00

Projekt `op-s98.6`, gałąź `m2/unresolved-imports`, 2026-10-19.
**Etap: pomiar konsoli odczytany, polityka i własne testy zaimplementowane;
sprawdzenia hostowe zakończone, testy wykonania w VM nieuruchomione.**
Nie wykonywano commitów, VM, `check.sh`, połączeń sieciowych ani nowych prób na
konsoli. Supervisor zachował częściową implementację w WIP `1732648`.
Beads: `bd prime`, `bd show op-s98.6`, `bd update op-s98.6 --claim`,
`bd close op-s98.6` oraz próba utworzenia zadania diagnostyki nie powiodły się przez
`openat LOCK: operation not permitted`; statusu zadania nie zmieniono.

## 1. Wynik pomiaru i kodowanie — MEASURED 10/10

Źródło HW: [m2_unresolved.app.expected](../../tests/experiments/m2_unresolved.app.expected),
commit `6573ab7`. Eksperyment działał w **procesie gry na PS4 11.00**,
`sw = 0x11008001`. Tytuł wystartował, zatem startowe 599 zakończyło się
sukcesem. W procesie były 31 moduły, w tym wariant gry `libkernel.sprx`
(uchwyt 8193) oraz `libSceLibcInternal.sprx` (uchwyt 2).

Wszystkie trzy kontrole wskazały rzeczywiste adresy eksportów:
`getpid`, `sceKernelGetProcParam`, `scePthreadSelf`. Dziesięć brakujących
importów miało stabilne, niezerowe wartości o prefiksie `0xeffffffe`.
Lookup każdej nazwy we wszystkich 31 modułach: 31 braków, 0 innych błędów.
Nie wywoływano brakujących funkcji. Etykieta obserwatora
`unreadable-nonzero` opisuje brak czytelnego mapowania, nie adres stuba.

**NN jest indeksem wpisu `DT_SCE_JMPREL` liczonym od zera**, w jednostkach
`Elf64_Rela` (24 bajty), osobno dla każdego obiektu. Wartość slotu:

```text
0xeffffffe00000000 | (uint32_t)indeks_JMPREL
```

To indeks w całej tablicy PLT, obejmującej także rozwiązane importy,
a nie licznik samych braków. Nie jest to indeks SYMTAB, ordinal importu,
offset nazwy ani ordinal NID w STRTAB. Poniżej bezpośrednie porównanie
z ponownym odczytem ELF; dla każdego wiersza `NN == indeks_JMPREL`.

| Nazwa / NID | GOT `r_offset` | NN (hex) | JMPREL (od 0) | SYMTAB | Import / NID w STRTAB (od 0) | `st_name` |
|---|---:|---:|---:|---:|---:|---:|
| `__getcwd` / `Qsxbb+aty0U` | `0x138180` | `0x54` | 84 | 4 | 2 | `0xd0` |
| `fork` / `cjt-4ySmYTs` | `0x138150` | `0x4e` | 78 | 36 | 34 | `0x2d0` |
| `fstatat` / `t6haf4s-eE0` | `0x1381a8` | `0x59` | 89 | 37 | 35 | `0x2e0` |
| `link` / `Pd7KtJ1gybk` | `0x138288` | `0x75` | 117 | 44 | 42 | `0x350` |
| `pathconf` / `oc98+zOImus` | `0x138238` | `0x6b` | 107 | 49 | 47 | `0x3a0` |
| `readlink` / `pd02UI9TbOA` | `0x138268` | `0x71` | 113 | 58 | 56 | `0x430` |
| `setpgid` / `8fryvN6BDtY` | `0x1381f0` | `0x62` | 98 | 125 | 123 | `0x860` |
| `setsid` / `edJoqV2FIWs` | `0x138158` | `0x4f` | 79 | 126 | 124 | `0x870` |
| `statfs` / `ngZnQWyUvGI` | `0x138230` | `0x6a` | 106 | 133 | 131 | `0x8e0` |
| `vfork` / `9jJTRrWCWK0` | `0x1381d8` | `0x5f` | 95 | 140 | 138 | `0x950` |

Ordinal importu oznacza przejście po nazwanych `SHN_UNDEF` GLOBAL/WEAK
w kolejności SYMTAB; ordinal NID to kolejność pełnych nazw `NID#lib#mod`
w STRTAB. W tym obrazie oba ordinale są równe. Nie są równe NN.
Wszystkie dziesięć wpisów ma `STB_GLOBAL`, `STT_FUNC`, `SHN_UNDEF`,
`R_X86_64_JMP_SLOT` (7), addend 0, pełną nazwę `<NID>#A#B` i jeden slot.
Nie ma dla nich relokacji danych, COPY ani TLS.

### Co wiadomo o prefiksie

**Pytanie o dodatkowe pola w `0xeffffffe` pozostaje otwarte.**
Cała próbka pochodzi z tego samego importera i tej samej biblioteki/dostawcy.
Lokalne id biblioteki to 0 (`A`, `libkernel`), potrzebnego modułu 1
(`B`, `libkernel`), id własnego modułu libc to 0, a jego uchwyt procesu 2.
Górne 32 bity są identyczne w 10/10 pomiarów; nie są dosłowną wartością
żadnego z tych identyfikatorów. To jednak nie wyklucza kodowanego pola,
znacznika lub przekształconego id. Bez pomiaru innych importerów/bibliotek
nie można rozdzielić tych możliwości. Implementacja używa stałego prefiksu
zgodnie z przyjętą polityką; jego uniwersalność poza tą próbką jest założeniem.
NN zweryfikowano dokładnie dla indeksów z tabeli, nie dla wszystkich możliwych
32-bitowych wartości.

## 2. Odtwarzalność i pochodzenie danych

READ: wyłącznie lokalne pliki tylko do odczytu z
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`.
Nie skopiowano binariów, kodu, deasemblacji ani surowych tablic Sony do repo.
Adresy, NID, indeksy i sumy kontrolne są wynikami analizy metadanych zgodnie
z [ADR-000](../adr/ADR-000-pochodzenie-binariow-sony.md).

| Plik | SHA-256 |
|---|---|
| `libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| `libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| `libkernel_sys.sprx` (porównanie, poza grafem gry) | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

Metoda niezależnego sprawdzenia (Python `struct`, bez wykonania modułu):

1. Odczytać PHDR `PT_DYNAMIC` i `PT_SCE_DYNLIBDATA`.
2. Z `DT_SCE_{STRTAB,STRSZ,SYMTAB,SYMTABSZ,JMPREL,PLTRELSZ}` wyznaczyć
   tablice w pliku; offsety są względem DYNLIBDATA, nie bazy mapowania.
3. Dla każdego slotu z wyniku HW znaleźć dokładnie jeden wpis JMPREL
   z takim `r_offset`; rozkodować `r_info >> 32` jako indeks symbolu.
4. Sprawdzić pełną nazwę, binding, typ symbolu, typ relokacji i addend.
   Porównać indeks wpisu JMPREL z dolnymi 32 bitami zmierzonego slotu.
5. Niezależnie zliczyć nazwane importy i NID w STRTAB oraz odczytać
   `st_name`; porównać alternatywne kodowania z tabelą powyżej.
6. Odczytać lokalne id z `DT_SCE_MODULE_INFO`, `NEEDED_MODULE` i `IMPORT_LIB`.

Wynik: **10/10 równości dla JMPREL i 0/10 dla pozostałych kandydatów**.

Wcześniejszy projekt `5a9b452` ustalił domknięcie startowego 599:
9 bibliotek Sony + executable, 578 nazwanych importów, 568 z eksportem,
10 braków wyłącznie w libc. Nie obejmował późniejszych załadowań przez 594.
Wariant gry K nie eksportuje tych dziesięciu NID; K_sys eksportuje je jako
WEAK. Słaby eksport w niezaładowanym K_sys nie zmienia silnego importu libc.
Nazwy potwierdzono haszem NID z
`external/ps4libdoc/known-names.json` przypiętego orbdata
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; rekordy
`measured/ps4/libkernel/core.json` mają dla nich `only_in: libkernel_sys.sprx`.
Orbdata czytano przez `git show` tej rewizji, bez roboczych plików.
Korekta wcześniejszych notatek: `Qsxbb+aty0U` to `__getcwd`, nie `fork`.

Obserwator [m2_unresolved.c](../../tests/experiments/m2_unresolved.c) pozostaje
odczytowy: sprawdza firmware, uchwyty/segmenty przez 592/608, kotwice bazy libc
przez 591 (`malloc`, `memcpy`), prawa i zakres odczytu każdego slotu przez
`sceKernelQueryMemoryProtection`, trzy kontrole oraz stabilność slotów.
Nie parsuje Sony metadanych pod błędnym `base + offset`: DYNLIBDATA tego obrazu
nie jest mapowana, a pod bazą kodu nie ma nagłówka ELF. Nie woła 599 ponownie,
nie ładuje modułów, nie zmienia GOT i nie wykonuje brakujących funkcji.
Wcześniejsze hipotezy o zerach, kodowym stubie lub lazy binderze zostały
zastąpione powyższym pomiarem wartości; nie implementujemy stuba ani resolvera
przy pierwszym użyciu.

## 3. Implementacja: zgodność z konsolą

[sce_dynlib.c](../../kernel/sys/compat/sce/sce_dynlib.c) i
[sce_dynlib.h](../../kernel/sys/compat/sce/sce_dynlib.h):

- Resolver rozdziela poprawny import bez eksportu w obecnym dostawcy
  (`success`, `defsym == NULL`) od braku dostawcy (`ENOENT`) oraz złych
  indeksów/nazw/id (`ENOEXEC`). Nadal szuka według NID, biblioteki i modułu;
  adres poprawnego eksportu równy 0 nie staje się brakiem.
- Silny nierozwiązany JMP_SLOT w JMPREL dostaje
  `SCE_UNRESOLVED_JUMP_BASE | indeks_JMPREL`. Indeks przekazuje pętla po
  całej tablicy, także przez rozwiązane wpisy. Zapis nie zależy od NID,
  kolejności SYMTAB ani numeru brakującego importu. 599 wykonuje pozostałe
  relokacje i zwraca sukces. Ta sama reguła obowiązuje przy 594.
- **Brak ponownego wiązania to ASSUMED, bez pomiaru konsoli.** Obiekt ze
  slotami sentinel jest oznaczany jako w pełni zrelokowany. Powtórne 599
  i późniejsze 594 dostawcy eksportującego brakujące NID pozostawiają
  sentinele bez zmian. Test regresyjny przypina obecną politykę kernela,
  nie potwierdza zachowania Sony.
- **Silne nierozwiązane DATA pozostają odmową `ENOENT` z nazwaną diagnostyką
  `unresolved-data`**, m.in. GLOB_DAT i R_64. Brak pomiaru DATA na konsoli:
  nie wkładamy sentinela w miejsce danych. Braki TLS i inne niepotwierdzone
  typy również pozostają błędem; brak pliku zależności nie jest tolerowany.
  Nowy log `unresolved-data` ogranicza i escapuje tekst modułu i symbolu
  lokalnie; nie zmienia ogólnej higieny istniejących wywołań `sce_unsupported`.
- **Nierozwiązane WEAK pozostają jak przed zmianą: `ENOENT`, bez zapisu
  do slotu**. Dotychczasowy kernel nie stosował reguły `S=0` ani `S+A` dla
  nierozwiązanych WEAK. Projektowa propozycja zera nie została wdrożona.
  Rozwiązane WEAK korzystają nadal z eksportu.
  Sentinel jest dozwolony wyłącznie dla `STB_GLOBAL`; zarezerwowane lub
  nieznane bindingi, np. 3, zachowują `ENOENT` bez zapisu sentinela.
- JMP_SLOT umieszczony poza JMPREL nie ma tego indeksu; przy braku eksportu
  jest odrzucany przez `ENOEXEC`, zamiast zmyślonego NN. Indeks mieści się
  w dolnym słowie dzięki istniejącemu limitowi 8192 wpisów.
- Walidacja zapisywalnego celu/RELRO poprzedza zapis sentinela. Metadane,
  nieobsługiwane typy i rzeczywiste błędy zachowują odmowę, transakcyjność
  594 i trwały błąd nieudanego 599. 591 nadal zwraca `ESRCH` przy braku
  eksportu. Kod jest wyłącznie w loaderze Sony; natywny rtld nie jest zmieniany.

Proponowany eksperyment konsoli dla ponownego wiązania: we własnych modułach
utworzyć import GLOBAL/JMP_SLOT bez eksportu u obecnego dostawcy, odczytać
slot po pierwszym 599, powtórzyć 599 i ponownie odczytać slot. Następnie
przez 594 załadować własnego dostawcę z pasującą tożsamością modułu/biblioteki
i eksportem tego NID; potwierdzić sukces i dostępność eksportu przez 591.
Odczytać ten sam slot bezpośrednio po 594 i po kolejnym 599, zapisując wyniki
syscalli, adres eksportu i wartość slotu na każdym etapie. Kontrolą dodatnią
powinien być świeżo załadowany importer wiążący ten NID do nowego eksportu.
Nie wykonywać sentinela. Odmowa załadowania dostawcy nie rozstrzyga kwestii
ponownego wiązania. **Eksperyment pozostaje propozycją, nie został wykonany.**

### Pierwsze wywołanie i diagnostyka — jawny follow-up

Sentinel jest **adresem niekanonicznym**, nie adresem wykonywalnego stuba.
Wywołanie przez slot prowadzi do #GP. W przypiętym FreeBSD
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`,
`sys/amd64/amd64/trap.c`, gałąź użytkownika `T_PROTFLT` wybiera
**`SIGBUS`, `BUS_OBJERR`**, następnie `trapsignal()`; domyślna akcja kończy
proces. Nie jest to zmierzony sygnał Sony: eksperyment HW tylko czytał sloty.
Nie ma stuba, nowego mapowania ani kodu uruchamianego w kernelu przez import.

**Nazwany log `sce.dynlib unresolved-call`, limitowany współbieżnie i
zawierający NID, gdy da się go odzyskać, pozostaje follow-upem.**
Sprawdzono dostępne hooki: `orbis_sysvec` dziedziczy native sysentvec;
`sv_trap` jest wywoływany dla page fault, ale nie dla #GP (także w ścieżce
FRED). `sv_sendsig` obsługuje dostarczenie sygnału do handlera użytkownika,
a nie domyślne fatalne zakończenie. Nie istnieje odpowiedni hook osobowości
obejmujący ten przypadek; samo opakowanie tych funkcji pomijałoby normalny crash.

Follow-up wymaga hooka przed domyślną fatalną obsługą #GP, ograniczonego
wyborem osobowości do procesu Sony i zachowującego dotychczasowy sygnał.
Nie wystarczy porównać `si_addr`, CR2 ani RIP z prefiksem: #GP przy skoku
pośrednim zachowuje RIP instrukcji skoku; CR2 dotyczy #PF. Trzeba bezpiecznie
odzyskać cel skoku (np. ograniczony odczyt slotu PLT), sprawdzić górne 32 bity,
a dla NID także określić obiekt importera i indeks JMPREL, z ochroną lifetime
metadanych. Ten sam indeks w wielu modułach jest niejednoznaczny. Log powinien
mieć ograniczone/escapowane pola oraz niezależny, synchronizowany limit;
przy braku pewnego dopasowania podać nieznany NID. Nie zmieniać zachowania
natywnego procesu ani deklarować odzyskanego NID tylko na podstawie NN.
Próba utworzenia Beads dla follow-upu napotkała wyżej opisany błąd LOCK.

## 4. Własne fixture i test wykonania

Źródła w [tests/orbis/dynlib](../../tests/orbis/dynlib):
`unresolved.c`, `unresolved_main.c`, `unresolved_start.S`.
[build.py](../../tests/orbis/build.py) buduje moduł `unresolved.prx` i executable
`unresolved_test`. Zmienia dwa importowane NID we własnym ELF na NID własnych
nazw `m2_missing_first` i `m2_missing_second`, zachowując rzeczywistego
potrzebnego dostawcę `testmod`. Żaden załadowany moduł ich nie eksportuje.
Oczekiwane sloty oblicza z ukończonej JMPREL i zapisuje w nagłówku poza repo.
Dla tego toolchaina indeksy to odpowiednio 1 i 0; nie są indeksami symboli.
Program odczytuje prawdziwe GOT przez własny PLT oraz sprawdza dokładną
wartość obu sentinelów po skutecznym 599. Ponowny 599 również musi się udać.
Przed pierwszym wywołaniem wrapperów porównuje ich własne sloty PLT/GOT
z eksportami `unresolved_value` i `unresolved_call` uzyskanymi przez 591;
wymaga niezerowych, kanonicznych adresów użytkownika. Sentinel na wrapperze
kończy test błędem zamiast zaliczyć oczekiwany SIGBUS.

`unresolved-provider.prx` jest własnym wariantem `testmod`, z tą samą
tożsamością modułu i biblioteki, lecz eksportującym oba brakujące NID.
Test ładuje go późniejszym 594, potwierdza oba eksporty przez 591 i wymaga
niezmienionych sentinelów zarówno po 594, jak i po następnym 599.

Warianty `unresolved-data.prx`, `unresolved-r64.prx`, `unresolved-weak.prx`
zmieniają jedno odwołanie na GLOB_DAT, R_64 lub binding WEAK. Ładowanie przez
594 ma odmówić `ENOENT` bez zwrócenia uchwytu. Zawierają wyłącznie własny kod.

[exec_errno_native.c](../../tests/orbis/images/exec_errno_native.c), tryb
`unresolved`, uruchamia kolejno trzy osobne procesy Sony: obserwację (exit 0),
wywołanie pierwszego i drugiego braku (oba dokładnie SIGBUS, sprawdzane przez
wait4). Wyłącza core dump w dziecku. Nadzorca sprawdza swoją natywną osobowość
po każdym zakończeniu oraz brak wycieku `sce_dynlib` po reap dzieci.
[run.py](../../tests/orbis/run.py) wymaga całego wyniku i trzech zestawów
markerów o 599/sentinelach oraz odmowie DATA/WEAK. Nie oczekuje jeszcze
nazwanego logu #GP; diagnostyka jest opisanym follow-upem.
Wymaga też trzech markerów poprawnych wiązań wrapperów i trzech markerów
zachowania sentinelów po późnym dostawcy; statusy dzieci pozostają ścisłe.

**Tych testów wykonania nie uruchomiono**: nie ma nowego wyniku VM ani
potwierdzenia sygnału wykonaniem w tej sesji. Build i testy hostowe poniżej
nie zastępują sprawdzenia końcowego statusu procesu w VM.

## 5. Sprawdzenia hostowe

- Ponowny parser read-only Sony ELF i zestawienie HW: 10/10, dokładne
  r_offset, indeksy, nazwy, typy i addendy; alternatywne kodowania wykluczone
  w tej próbce. Bez kopiowania bajtów Sony.
- `python3 tests/orbis/build.py --out /tmp/op-s98-6-impl`: pełny build PASS,
  w tym moduły, negatywne warianty, executable Sony i nadzorca natywny.
- `M2_FIXTURE_DIR=/tmp/op-s98-6-impl/extra/root/orbis/dynlib python3 -m unittest
  discover -s tests/orbis -p 'test_*.py' -v`: **19/19 PASS**.
  Nowy `test_sce_unresolved.py` kompiluje rzeczywiste funkcje resolvera
  i pętli relokacji z adapterami hostowymi, korzystając ze struktur produkcji.
  16 przypadków obejmuje indeksy 0/2 przeplatane rozwiązanym importem,
  silne DATA/TLS, WEAK, poprawny eksport pod adresem 0, addendy R64,
  błędną bibliotekę, brak/stary/pending provider, złe metadane/cel oraz
  idempotencję. Oddzielny czytnik własnego fixture potwierdza oba braki
  GLOBAL/FUNC/JMP_SLOT i różnicę indeksu symbolu od JMPREL.
- Cross-kompilacja zmienionego `sce_dynlib.c` dla FreeBSD15 amd64 z LLVM21,
  nagłówkami przypiętego FreeBSD i istniejącego builda kernela: PASS
  z `-Wall -Werror -Wno-pointer-sign`. Bez ostatniej flagi istniejące
  wywołania SHA1Update/SHA1Final zgłaszają dwa ostrzeżenia signedness;
  nie dotyczą tej zmiany. Nie wykonano pełnego buildkernel ani linkowania KLD.
- `git diff --check`: PASS. Brak zmian `docs/architecture`, brak nowych
  binariów w repo. Runtime/VM, `check.sh`, sieć i konsola nie były uruchamiane.

Sprawdzenia poprawek review (lokalne, bez binariów Sony):

- `python3 tests/orbis/build.py --out /tmp/op-s98-6-review`: PASS, w tym
  późny dostawca i wzmocniony executable testowy.
- `M2_FIXTURE_DIR=/tmp/op-s98-6-review/extra/root/orbis/dynlib
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis
  -p 'test_*.py' -v`: **20/20 PASS**; harness relokacji obejmuje 31 przypadków,
  w tym wszystkie bindingi 3–15, brak ponownego wiązania po udostępnieniu
  eksportu oraz escapowanie kontrolek i ograniczenie tekstu nowego logu.
  Osobny test metadanych sprawdza tożsamość i oba eksporty późnego dostawcy.
