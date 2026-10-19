# S54: aplikacja-gospodarz eksperymentów na PS4 (`op-5ry.54`) — projekt

Stan: **projekt do akceptacji**, bez implementacji. Oznaczenia: **MEASURED** (zmierzone),
**READ** (przeczytane w źródle), **ASSUMED** (założone, do sprawdzenia przy implementacji albo na
konsoli).

Źródła (tylko odczyt):

- `orbis-porting-kit` właściciela, `88508eb`: `README.md`, `examples/hello`, `cmake/ps4-package.cmake`,
  `scripts/orbis-new.sh`, `scripts/ps4/{make-pkg,deploy,logs,orbis-env}.sh`;
- ps4-abi-console-run, `e53bd78`: `abi-core/runtime/ps4abi.{h,c}`, `ps4abi_nid.c`, `ps4abi_text.c`,
  `abi-core/src/record.rs`, `docs/console-experiments.md`, `docs/hardware-schema.md`;
- `orbis-compat`: `include/ps4_app.h`;
- w tym repozytorium: `tests/experiments/*` i `tests/orbis/build.py` na `0bc83e4`,
  `docs/research/console-2026-10-19.md`, ADR-010.

## 0. Problem

- `ps4-abi run` wysyła payload do BinLoadera GoldHEN. GoldHEN uruchamia go w demonie systemowym
  (`ScePartyDaemon`, potem `SceSpZeroConf`) z podniesionymi uprawnieniami (MEASURED,
  `console-2026-10-19.md`).
- Skutki:
  - `/dev/gc` się nie otwiera (0x804c0012), więc `s01_gc_probe` i `s01_gc_submit` kończą się na
    otwarciu, a w `s03_equeue_gpu` G2 zdarzenie graficzne wraca od razu z błędem 0x804c0005 w
    `data`;
  - `m1_privileged` opisuje demona z podniesionymi uprawnieniami, a nie grę.
- Cel: te same pliki `tests/experiments/*.c` uruchomione w zwykłym procesie gry (PKG zbudowany
  zestawem właściciela), z tymi samymi liniami klogu.

## 1. Projekt

### 1.1 Części

```
tests/experiments/host/
  CMakeLists.txt     projekt CMake na toolchainie zestawu; generuje tabelę, buduje eboot i PKG
  host_main.c        main(): czyta konfigurację, szuka eksperymentu w tabeli, uruchamia go
  ps4abi_host.c      implementacja ps4abi.h nad OpenOrbis (zamiast ps4abi.c)
<build>/exp_table.c  tabela eksperymentów, generowana przez CMake (poza repozytorium)
```

Z checkoutu ps4-abi-console-run (zmienna `PS4ABI_CONSOLE_RUN`, ten sam domyślny katalog co w
`tests/orbis/build.py`) kompilowane są **wprost, bez kopii**:

- `abi-core/runtime/ps4abi_nid.c` i `ps4abi_text.c`: czyste C bez wywołań systemowych (READ);
- `abi-core/runtime/ps4abi.h`: jedyny interfejs, który widzą eksperymenty.

Nie kompiluje się `ps4abi.c` ani `payload.ld`: to wejście płaskiego payloadu (`_start` na offsecie
0), wywołania 591/592 i zapis przez syscall 601. W aplikacji ich miejsce zajmuje `ps4abi_host.c`.

### 1.2 Runtime gospodarza (`ps4abi_host.c`)

Implementuje funkcje z `ps4abi.h`, których nie ma w `ps4abi_text.c` i `ps4abi_nid.c`:

| Funkcja | Payload (`ps4abi.c`, READ) | Gospodarz |
|---|---|---|
| zapis linii | syscall 601, op 7 (to, co robi `sceKernelDebugOutText`) | `sceKernelDebugOutText(0, line)` z libkernel, linkowane przez SDK |
| `ps4abi_record` | `<118>sce.<tag> …` przez `ps4abi_join` i `ps4abi_vline` | ten sam kod, inny zapis linii |
| `ps4abi_note` | `<118>ps4-abi: …` | to samo |
| `ps4abi_resolve` | lista modułów (592), potem 591 po nazwie, potem po NID | `sceKernelGetModuleList`, potem `sceKernelDlsym(handle, name, &addr)` moduł po module; notatka `… is %p, handle %d, asked by name` |
| `ps4abi_call` | `resolve` i linia `run.call <tag> <function>` | to samo; bez rozwiązania nie ma linii `run.call` (jak w payloadzie) |
| `ps4abi_syscall3` | `syscall` i flaga przeniesienia | ten sam asembler (eksperymenty go dziś nie wołają, ale nagłówek go deklaruje) |

- Rozwiązywanie po samej nazwie wystarcza: 591 na konsoli przyjmuje wyłącznie nazwę (MEASURED,
  `dynlib_dlsym_forms`). Wszystko, co eksperymenty rozwiązują przez `ps4abi_call` (sceKernel*
  pamięci bezpośredniej i elastycznej, equeue, `sceKernelGetProcParam`,
  `sceKernelGetCompiledSdkVersion`, `__error`, `_umtx_op`, `getcontext`), to eksporty libkernel
  (READ: `tests/experiments`).
- Notatki (`ps4-abi:`) nie trafiają do wyciętego klogu, więc ich treść może różnić się od payloadu
  bez wpływu na wyniki.
- Bufor linii (1024 B) zostaje na stosie, jak w `ps4abi.c`.
- **Wejście (`host_main.c`)** po wyborze eksperymentu robi to, co `ps4abi_entry`:
  `run.begin <nazwa>`, notatka o `sceKernelDebugOutText`, `stamp … commit`, `stamp … firmware`
  (`sceKernelGetSystemSwVersion`, ten sam bufor 0x28), funkcja eksperymentu, `run.end <nazwa>`.
- **Stempel:** `stamp    commit <c>   package <plik PKG>   title <TITLE_ID>`. Schemat
  `ps4-abi record` dopuszcza dowolne `package` i `title` (READ: `docs/hardware-schema.md`), a
  `none` znaczy „payload, nic nie zainstalowano” (READ: `docs/console-experiments.md`). Przebieg z
  aplikacji jest więc w nagraniu odróżnialny od przebiegu z GoldHEN bez nowego pola. Commit liczony
  jak w `build.py` (`commit_for`: HEAD, z `-dirty`, gdy eksperyment albo runtime się różni).

### 1.3 Tabela eksperymentów; źródła bez zmian

- Każdy `tests/experiments/*.c` definiuje tylko `ps4abi_main`, a funkcje pomocnicze ma `static`
  albo `static inline` w `*_common.h` (READ: wszystkie 19 plików). Kompilacja z
  `-Dps4abi_main=exp_<nazwa>_main` zmienia nazwę i w definicji, i w deklaracji z `ps4abi.h`, więc
  wszystkie pliki linkują się do jednego obrazu bez kolizji.
- `CMakeLists.txt` w czasie konfiguracji:
  - zbiera `file(GLOB … CONFIGURE_DEPENDS tests/experiments/*.c)`;
  - każdemu plikowi ustawia `COMPILE_DEFINITIONS ps4abi_main=exp_<nazwa>_main`
    (`set_source_files_properties`);
  - pisze `exp_table.c` (`file(WRITE)`): deklaracje `void exp_<nazwa>_main(void);` i tablicę
    `{ "<nazwa>", exp_<nazwa>_main }` posortowaną po nazwie.
- Generator to kilka linii CMake w tym samym pliku, bez osobnego skryptu (ADR-010). Nowy
  eksperyment trafia do aplikacji po przebudowie, bez edycji listy.
- **Źródła eksperymentów się nie zmieniają.** Ten sam plik buduje się nadal:
  - przez `ps4-abi run` (payload GoldHEN);
  - przez `tests/orbis/build.py` (payload w VM OpenProspero);
  - przez `host/` (aplikacja).
- Reguła dla nowych eksperymentów (zapisana w nagłówku `CMakeLists.txt`): nie-`static` może być
  tylko `ps4abi_main`. Złamanie jej daje błąd linkera „duplicate symbol”, a nie cichą rozbieżność.
- ASSUMED: eksperymenty kompilują się flagami zestawu (`-include orbis_prefix.h`, nagłówki musl
  SDK, plus nasze `-Wall -Wextra -Werror`) bez zmian. Nie dołączają nagłówków libc, tylko
  `ps4abi.h`, więc kolizja nazw jest mało prawdopodobna. Sprawdza to pierwszy krok implementacji
  (sama kompilacja, bez konsoli).

## 2. Wybór eksperymentu bez przebudowy

- **Plik:** `/data/opexp.cfg`, tekst. Dokładnie jedna znacząca linia: nazwa eksperymentu (nazwa
  pliku bez `.c`). Puste linie i linie od `#` są pomijane.
- **Wysyłka:** `deploy.sh --also <lokalny>:/data/opexp.cfg`, sama albo razem z `--pkg`. `deploy.sh`
  porównuje mały plik po odczycie bajt po bajcie, a bez `--pkg` wypisuje „RUN, no install” (READ):
  zmiana eksperymentu nie wymaga reinstalacji.
- **Dlaczego `/data`, a nie `/app0`:** `/app0` jest wewnątrz PKG (stamtąd `ps4_app` czyta
  `ps4-run.cfg`, READ), więc zmiana wymagałaby przebudowy i reinstalacji. `/data` obsługują już
  `deploy.sh` i `logs.sh`.
- **Jeden eksperyment na uruchomienie**, z trzech powodów:
  - `ps4-abi record <nazwa>` czyta klog od połączenia do `run.end <nazwa>` i kończy (READ:
    `record.rs`); kilka eksperymentów w jednym uruchomieniu wymagałoby kilku nagrań naraz;
  - eksperyment, który kończy proces (`pages16k_unmap` z założenia kończy się SIGSEGV) albo może
    zawisnąć (`s06_umtx_ctx`), nie zabiera ze sobą następnych;
  - wynik nie zależy od stanu zostawionego przez poprzedni eksperyment (zmapowana pamięć, otwarte
    `/dev/gc`).
- **Brak pliku:** aplikacja nie uruchamia niczego. Wypisuje notatkę
  `ps4-abi: host: /data/opexp.cfg missing (errno N), nothing run`, potem listę dostępnych nazw (po
  jednej notatce na nazwę) i kończy. Nie ma `run.begin`, więc `ps4-abi record` niczego nie zapisze
  (czeka do limitu czasu i zostawia linie w `captures`). Nie ma eksperymentu domyślnego: domyślny
  `s01_gc_submit` po pomyłce wysłałby pakiet do GPU.
- **Nieznana nazwa, więcej niż jedna nazwa, linia dłuższa niż 64 znaki:** to samo — notatka z
  przyczyną (`unknown experiment '<nazwa>'`), lista dostępnych nazw, wyjście bez uruchamiania
  czegokolwiek. Lista od razu pokazuje, co jest w zainstalowanym PKG.
- Nazwa jest porównywana dokładnie (wielkość liter ma znaczenie, bez dopasowań częściowych).

## 3. Wyjście i przechwycenie

### 3.1 Te same linie klogu

- Wszystkie linie mają kształt payloadu: `<118>run.begin`, `<118>stamp`, `<118>run.call`,
  `<118>sce.<tag>`, `<118>run.end` (stałe z `ps4abi.h`, formatowanie z niezmienionego
  `ps4abi_text.c`).
- `ps4-abi record <nazwa> --binary <eboot.bin> --source tests/experiments/<nazwa>.c` działa bez
  zmian: niczego nie wysyła, łączy się z serwerem klogu GoldHEN i wycina linie od `run.begin` do
  `run.end` (READ). `--binary` to `eboot.bin` z buildu; jego sha256 trafia do nagrania jako
  `harness.binary_sha256`. ASSUMED: `record` tylko liczy sha256 i nie sprawdza, czy to płaski
  obraz (do potwierdzenia w `record.rs` przed pierwszym przebiegiem).
- `record` musi działać **przed** startem aplikacji: czyta strumień na żywo i nie widzi linii sprzed
  połączenia.
- **Porównanie z `.expected`:** stempel się różni (`package`, `title`), a wyniki w procesie gry z
  założenia różnią się od wyników w demonie. Wyniki z aplikacji idą więc do **osobnych** plików
  `tests/experiments/<nazwa>.app.expected` (z `{commit}` jak dziś). Dzisiejsze `.expected` (proces
  GoldHEN) zostają nietknięte jako drugi punkt pomiaru.

### 3.2 Koszt linii klogu

- Zestaw zmierzył na tej konsoli **8,3–14,9 ms zablokowanego wątku na jedną linię klogu** (READ:
  `logs.sh`, `ps4_app.h`, `examples/hello`); w jednym przebiegu 50,2 s ze 136,8 s przypadło na to
  wywołanie. Według `logs.sh` blokuje się wtedy, gdy nikt nie odbiera z gniazda klogu GoldHEN; koszt
  przy działającym `record` nie jest zmierzony (ASSUMED: nie większy).
- To ten sam kanał co dziś (payload robi syscall 601 op 7, czyli to, co `sceKernelDebugOutText`),
  więc dzisiejsze `.expected` już ten koszt zawierają. Aplikacja nie wprowadza nowego
  zniekształcenia czasu.
- Skala: najdłuższe `.expected` mają 79 (`dynlib_list`), 64 (`s06_edge`) i 44 linie; z notatkami to
  około 100 linii, czyli **0,8–1,5 s** na eksperyment. Wszystkie 19 razem (452 linie plus notatki)
  to kilka sekund. Dla dzisiejszych eksperymentów koszt jest bez znaczenia.
- Co to znaczy dla długich albo zależnych od czasu eksperymentów:
  - każda linia między uzbrojeniem zdarzenia a oczekiwaniem na nie przesuwa czas o 8–15 ms (timery
    w `s03_equeue_user`; okna 200 ms w `s03_equeue_gpu` G6 mierzy kernel, ale linie między oknami
    przesuwają ich fazę względem vblank);
  - eksperyment, który drukuje w pętli (setki zdarzeń), powinien zbierać wyniki do bufora na stosie
    i drukować po zakończeniu pomiaru — to reguła pisania eksperymentów, nie zmiana runtime;
  - przy około 1000 linii sam zapis zajmuje 8–15 s; to granica, przy której trzeba wrócić do tej
    sekcji.

### 3.3 Plik jako kopia (propozycja)

- Czytnik klogu `ps4-abi run` kilka razy przegapił `run.begin`, choć przebieg był pełny (MEASURED,
  `console-2026-10-19.md`); wtedy `.expected` składano z surowego przechwycenia.
- Propozycja: każda linia idzie też do `/data/opexp.log` (otwartego z `O_TRUNC` na starcie, jeden
  `write` na linię, bez buforowania; plik na `/data` kosztuje tyle co datagram, 13–22 µs, READ:
  `logs.sh`). Pobiera go `logs.sh opexp` po zakończeniu, bez niczego uruchomionego wcześniej.
- Nie `ps4_app` z `orbis-compat`: dodaje prefiks `[<app>]` i pisze do `orbis-<app>.log` (READ:
  `ps4_app.h`), czyli inny kształt linii niż `<118>…`.
- To jedna ruchoma część więcej (drugi kanał). Uzasadnienie: `record` czyta tylko klog, a klog nie
  przetrwa przegapionego połączenia; plik przetrwa. Decyzja w p. 8.

## 4. Gdzie leży źródło i jak się buduje

### 4.1 Opcje

| | `tests/experiments/host/` w OpenProspero | przykład w `orbis-porting-kit` |
|---|---|---|
| Blisko eksperymentów i `.expected` | tak; jedna zmiana obejmuje eksperyment i gospodarza | nie; zestaw musiałby znać ścieżkę do OpenProspero |
| Zależności | zestaw (toolchain) i ps4-abi-console-run (już dziś zależność `build.py`) | zestaw zależałby od ps4-abi-console-run i od OpenProspero |
| Granica zestawu | zestaw tylko używany | README zestawu odrzuca politykę („a kit whose boundary rule refuses policy”); gospodarz eksperymentów jednego projektu to polityka |
| Zmiana w zestawie | żadna | wymagana, poza naszą kontrolą |

### 4.2 Rekomendacja: `tests/experiments/host/`

- Gospodarz ma sens tylko razem z `tests/experiments` i `ps4abi.h`; zestaw jest ogólny i nie
  powinien znać żadnego z nich.
- Zestaw jest konsumowany tak, jak każe `examples/hello` („this file plus hello.c is the complete
  answer to how do I build my own thing”, READ): `CMakeLists.txt` z toolchainem zestawu,
  `ps4_create_eboot()` i `ps4_create_pkg()` z `cmake/ps4-package.cmake`, które woła `make-pkg.sh`.
  Bez kopii plików zestawu.
- `orbis-new.sh --check` sprawdza zależności przed pierwszym buildem; generator projektów
  (`orbis-new.sh <nazwa>`) służy tylko jako wzór układu, nie generuje drzewa w repozytorium.
- Trzecia możliwość: ps4-abi-console-run (tam jest `ps4abi.h`). Odrzucona, bo to repozytorium ma
  własne eksperymenty w `hardware/experiments`, a ten gospodarz linkuje nasze.

### 4.3 Build

```sh
# raz: zależności i zmienne zestawu (ORBIS_CMAKE_TOOLCHAIN, OO_PS4_TOOLCHAIN, ORBIS_COMPAT_DIR)
~/src/orbis-ports/orbis-porting-kit/scripts/orbis-new.sh --check
source ~/src/orbis-ports/orbis-porting-kit/scripts/ps4/orbis-env.sh

OBJ=~/src/orbkit-dev/obj/exp-host      # poza repozytorium, jak MAKEOBJDIRPREFIX w build.py
cmake -S tests/experiments/host -B "$OBJ" \
      -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
      -DPS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
cmake --build "$OBJ"
# wynik: $OBJ/eboot.bin i $OBJ/IV0000-<TITLE_ID>_00-<LABEL>.pkg
```

- `ps4_create_pkg(exp_host TITLE_ID <TMPS1xxxx> TITLE "OpenProspero experiments"
  CONTENT_LABEL <…>)`. `TMPS1xxxx` to zakres właściciela (READ: `ps4-package.cmake`); numer
  wybiera właściciel (p. 8).
- **PKG i `eboot.bin` to wyniki buildu i nigdy nie trafiają do repozytorium.** Katalog buildu jest
  poza drzewem, więc `.gitignore` się nie zmienia.
- Bez `liborbis-runtime.a`, bez Mesy, bez `ps4-app`: gospodarz potrzebuje tylko libc i libkernel
  z SDK (archiwum `orbis-compat` toolchain dokłada sam).
- ASSUMED: dokładne zmienne z `orbis-env.sh` i to, czy `orbis_compat_verify()` jest potrzebne;
  ustala implementacja na wzór `examples/hello/CMakeLists.txt`.

### 4.4 Ruchome części wg ADR-010

| Część | Co | Uzasadnienie |
|---|---|---|
| proces na konsoli | jedna aplikacja PKG | jedyna droga do zwykłego procesu gry; GoldHEN daje demona (MEASURED) |
| build | jeden `CMakeLists.txt` | mechanizm zestawu; generator tabeli w tym samym pliku, bez Pythona |
| format | `opexp.cfg`: jedna linia z nazwą | najmniejszy możliwy plik; `deploy.sh --also` już go obsługuje |
| protokół | żaden nowy | klog GoldHEN (jak dziś) i FTP zestawu |
| kanał wyjścia | klog jak dziś; plik `/data/opexp.log` do decyzji | p. 3.3 |
| proces na hoście | żaden nowy | `deploy.sh`, `logs.sh`, `ps4-abi record` istnieją |

## 5. Instalacja i uruchomienie — tylko przygotowane polecenia

Nic z tego nie wykonuje agent. Portów konsoli nie wolno sprawdzać niczym (`nc`, `telnet`, `curl`);
wysyła i instaluje właściciel narzędziami zestawu.

```sh
KIT=~/src/orbis-ports/orbis-porting-kit
OBJ=~/src/orbkit-dev/obj/exp-host
EXP=s01_gc_probe
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"

# 1. Wysyłka PKG i konfiguracji (właściciel)
$KIT/scripts/ps4/deploy.sh --pkg "$OBJ"/IV0000-<TITLE_ID>_00-<LABEL>.pkg --name opexp \
    --also "$OBJ/opexp.cfg:/data/opexp.cfg"

# 2. Właściciel instaluje /data/pkg/opexp-YYYYMMDD.pkg na konsoli

# 3. Nagrywanie, uruchomione PRZED startem aplikacji (właściciel)
ps4-abi record "$EXP" --binary "$OBJ/eboot.bin" --source tests/experiments/$EXP.c \
    --root <scratch> --hardware <scratch>/hardware --captures <scratch>/captures

# 4. Właściciel uruchamia aplikację z menu konsoli; record kończy sam po run.end

# 5. Kopia z pliku (jeśli przyjęto p. 3.3); surowy klog, gdy record nic nie dostał
$KIT/scripts/ps4/logs.sh opexp
$KIT/scripts/ps4/logs.sh klog          # ostatnia deska: proces, który nie doszedł do main()
```

- Następny eksperyment bez reinstalacji: nowy `opexp.cfg`, potem
  `deploy.sh --also "$OBJ/opexp.cfg:/data/opexp.cfg"` i kroki 3–5.
- Nowy PKG (zmieniony runtime albo nowy eksperyment w tabeli) wymaga reinstalacji: bez niej
  uruchomi się stary plik pod tym samym `TITLE_ID` (`deploy.sh` o tym ostrzega, READ).
- Katalogi robocze `record` poza repozytorium ps4-abi-console-run, jak 2026-10-19.
- ASSUMED: aplikacja po `run.end` kończy się przez `return` z `main`. Jeśli powłoka konsoli zostawi
  ją na czarnym ekranie, właściciel zamyka ją przyciskiem PS; zachowanie do sprawdzenia w pierwszym
  przebiegu.
- Pierwszy przebieg to `hello601` (kontrola kanału: ten sam wynik co `hello601.expected` poza
  stemplem), dopiero potem pozostałe.

## 6. Co aplikacja odblokowuje

| Eksperyment | Bead | Dziś (GoldHEN, demon) | Co pokaże `.app.expected` |
|---|---|---|---|
| `s01_gc_probe` | op-5ry.42 (S01 E1) | G1 open `/dev/gc` 0x804c0012, koniec | G1: czy proces gry dostaje deskryptor; jeśli tak, G2–G9: kody zwrotu i bajty zapisane przez kernel dla 0xc010810b i 0xc0088101, mmap strony doorbell, submit z liczbą 0, z jednym NOP-em i z kolejką 7, nieznane 0xc00881ff, SubmitDone |
| `s01_gc_submit` | op-5ry.42 (S01 E2) | pamięć bezpośrednia przydzielona i zmapowana, open `/dev/gc` 0x804c0012 | dalszy ciąg po otwarciu: czy submit z buforem w pamięci bezpośredniej dochodzi do GPU i co wraca |
| `s03_equeue_gpu` | op-5ry.45 (S03) | G2 graphics 0x40: zdarzenie od razu, `data` 0x804c0005 | czy w procesie z dostępem do GPU G2 dodaje się bez błędu; G3/G6: czy przychodzą vblank i flip |
| `m1_privileged` | op-5xv.8 | odpowiedzi demona z podniesionymi uprawnieniami (np. `settimeofday(NULL,NULL)` 0) | te same wywołania w zwykłej grze: czy pojawia się EPERM tam, gdzie FreeBSD sprawdza uprawnienia (`settimeofday`, `swapon`, `setlogin`, `unmount`, `chroot`); dane dla polityki uprzywilejowanych wywołań |

Zastrzeżenia (ASSUMED, nie zmieniają projektu):

- Że aplikacja z fałszywym podpisem otworzy `/dev/gc`, to hipoteza. Przemawia za nią
  `examples/triangle` zestawu (trójkąt na ekranie z procesu PKG, READ). Jeśli G1 zwróci błąd i w
  aplikacji, wynik też jest wartościowy (dostęp zależy od uprawnień tytułu, np. authinfo z S16) i
  wraca do S01 jako plan B.
- `s03_equeue_gpu` G3/G6: proces, który nie otworzył VideoOut i nic nie renderuje, może nie dostać
  vblank ani flip (komentarz w eksperymencie: „EOP and flip only if the host process renders”).
  Gospodarz celowo nie otwiera VideoOut, bo zmieniłoby to warunki wszystkich eksperymentów; jeśli
  będzie potrzebny, to osobny eksperyment.
- `s01_gc_submit` w procesie z dostępem do GPU naprawdę coś wysyła. Eksperyment ogranicza się do
  NOP-ów, ale zawieszenie GPU może wymagać twardego restartu konsoli. Właściciel powinien to wiedzieć
  przed krokiem 4.
- Inne eksperymenty też warto powtórzyć jako gra (`s02_budget`: budżet pamięci gry może się różnić
  od demona; `s05_init_values`: `procparam` i wersja SDK tytułu). To nie jest warunek tego zadania.

## 7. Czy gospodarz trafia do `main`

Rekomendacja: **tak, ale jako osobne zadanie z przeglądem, a nie jako kod tego spike'a.**

- Reguła z CLAUDE.md: kod spike'a nie trafia do `main`; spike scala notatkę, zmianę architektury i
  eksperymenty konsoli (`tests/experiments/`), a implementacja to osobne zadanie pisane jako kod
  docelowy z przeglądem.
- Gospodarz nie jest prototypem kodu OpenProspero (nie wchodzi do kernela ani do userspace
  systemu). To infrastruktura testowa tego samego rodzaju co `tests/orbis/build.py`, który jest w
  `main`: bez niej eksperymenty z `tests/experiments/` (też w `main`) nie dają się uruchomić w
  procesie gry, a ich `.app.expected` nie dają się odtworzyć.
- Gdyby gospodarz został na gałęzi spike'a, `.app.expected` w `main` pochodziłyby z binarnego
  pliku, którego źródła w `main` nie ma; `harness.binary_sha256` nagrania nie dałby się odtworzyć z
  drzewa.
- Dlatego:
  - S54 (`op-5ry.54`) scala tylko tę notatkę;
  - implementacja to nowy bead (zadanie, nie spike) z `--deps discovered-from:op-5ry.54`, na
    własnej gałęzi, pisany jako kod docelowy, z przeglądem, scalany do `tests/experiments/host/`;
  - przy scaleniu supervisor dopisuje `tests/experiments/host/` do tabeli „Jakość kodu w
    repozytorium” w `docs/architecture/README.md` jako kod docelowy (infrastruktura testów). Ta
    notatka tego pliku nie zmienia.

## 8. Otwarte pytania i decyzje

1. `TITLE_ID` i `CONTENT_LABEL` aplikacji z zakresu `TMPS1xxxx` (właściciel).
2. Czy przyjąć kopię linii w `/data/opexp.log` (p. 3.3), czy zostać przy samym klogu.
3. Nazwa plików wyników: `<nazwa>.app.expected` obok dzisiejszych (propozycja) czy inny wzór.
4. Czy `ps4-abi record` przyjmuje `eboot.bin` jako `--binary` bez zastrzeżeń (do odczytania w
   `record.rs` przy implementacji).
5. Zachowanie aplikacji po `return` z `main` na tej konsoli (pierwszy przebieg, `hello601`).
6. Kolejność na konsoli: `hello601`, `m1_privileged`, `s01_gc_probe`, `s03_equeue_gpu`, na końcu
   `s01_gc_submit` (jedyny, który wysyła coś do GPU).
