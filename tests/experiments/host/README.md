# Gospodarz eksperymentów PS4

Implementacja `op-5ry.55`, według [projektu S54](../../../docs/research/s54-experiment-host.md).
Zwykła aplikacja gry linkuje niezmienione `tests/experiments/*.c`. Każdy plik dostaje osobne
`-Dps4abi_main=exp_<nazwa>_main`; CMake generuje posortowaną tabelę `exp_table.c` w katalogu
konfiguracji. Tabela wynika z plików `tests/experiments/*.c` definiujących `ps4abi_main`;
nowy plik `.c` trafi do niej po przebudowie.
Jedyną funkcją eksperymentu o zewnętrznej widoczności może być `ps4abi_main`; pomocnicze muszą
być `static`. Ścieżka `ps4-abi run` i jej źródła pozostają bez zmian.

Identyfikatory są stałe: `TITLE_ID=TMPS10054`, `CONTENT_LABEL=OPEXPHOST0000000`, tytuł
„OpenProspero experiments”. Aplikacja nie otwiera VideoOut i niczego nie renderuje.

## Budowanie

Polecenia z korzenia OpenProspero, w powłoce **bash**. Wymagane są lokalne checkouty zestawu,
`orbis-compat` i `ps4-abi-console-run`, SDK OpenOrbis oraz narzędzia wskazane przez `--check`.
Nie trzeba pobierać żadnych danych z konsoli. Nie należy modyfikować zestawu.

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
export PS4ABI_CONSOLE_RUN="${PS4ABI_CONSOLE_RUN:-$HOME/src/orbis-ports/ps4-abi-console-run}"
"$ORBIS_KIT_DIR/scripts/orbis-new.sh" --check
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"

OBJ="$HOME/src/orbkit-dev/obj/exp-host"
cmake -S tests/experiments/host -B "$OBJ" \
    -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
    -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN" -DPS4_BUILD_PKG=ON
cmake --build "$OBJ"

PKG="$OBJ/IV0000-TMPS10054_00-OPEXPHOST0000000.pkg"
wc -c "$OBJ/eboot.bin" "$PKG"
shasum -a 256 "$OBJ/eboot.bin" "$PKG"
```

`PS4ABI_CONSOLE_RUN` można też podać tylko przez środowisko; domyślnie jest to
`~/src/orbis-ports/ps4-abi-console-run`, jak w `tests/orbis/build.py`. CMake kompiluje bezpośrednio
stamtąd `abi-core/runtime/ps4abi_nid.c` i `ps4abi_text.c`, używając niezmienionego `ps4abi.h`.
Nie kopiuje runtime, nie kompiluje `ps4abi.c` ani nie używa `payload.ld`.

Budowanie korzysta z toolchaina zestawu, `orbis_compat_verify()`, `ps4_create_eboot()` i
`ps4_create_pkg()`, z `-Wall -Wextra -Werror`. Własny runtime hosta korzysta z libc i libkernel;
toolchain dodaje obowiązkowy overlay `orbis-compat`. Opcjonalne `liborbis-runtime.a`, `ps4-app`
i Mesa nie są potrzebne. Wyniki to `$OBJ/exp_host` (ELF), `$OBJ/exp_host.oelf`, `$OBJ/eboot.bin`
oraz powyższy PKG (zestaw tworzy też symlink `TMPS10054.pkg`). CMake odmawia konfiguracji
wewnątrz repozytorium. Żaden ELF, SELF, PKG ani moduł SDK nie trafia do repozytorium.

Stempel ma postać `stamp    commit <ps4abi>+op<openprospero>   package IV0000-TMPS10054_00-OPEXPHOST0000000.pkg   title TMPS10054`.
Oba pola zawierają skrócone HEAD odpowiednich repozytoriów. Każde niezależnie dostaje `-dirty`:
`<ps4abi>` przy zmianach w `abi-core/runtime`, `<openprospero>` przy zmianach w `tests/experiments`
(łącznie z hostem, nagłówkami, dokumentacją, testami i plikami `.expected`, także nowymi plikami).
Ponieważ aplikacja zawiera wszystkie eksperymenty, znacznik dotyczy całego obrazu. Każde
`cmake --build` sprawdza HEAD i stan plików obu checkoutów; zmieniony stempel aktualizuje nagłówek
i przebudowuje hosta. Nie wymaga to ręcznej ponownej konfiguracji. Pole commit pozostaje jednym
tokenem; parsery stamp i record w `abi-core` zachowują je w całości jako `harness.commit`.

## Konfiguracja i zachowanie

`/data/opexp.cfg` zawiera dokładnie jedną znaczącą linię: pełną nazwę z tabeli niżej, bez `.c`.
Puste linie i komentarze zaczynające się od `#` w pierwszej kolumnie są pomijane; komentarze nie
mają limitu długości. Nazwa ma najwyżej 64 bajty. Akceptowane są LF, CRLF i ostatnia linia bez LF.
Spacje nie są obcinane, wielkość liter ma znaczenie, komentarze po nazwie nie są obsługiwane.

Brak pliku, błąd odczytu, pusty plik, nieznana nazwa, druga nazwa (także identyczna), nazwa dłuższa
niż 64 bajty lub bajt NUL oznaczają: powód i pełna lista dostępnych nazw, **bez `run.begin` i bez
wywołania eksperymentu**. Nie ma eksperymentu domyślnego. Cały plik jest sprawdzany przed startem.
Błędna konfiguracja daje diagnostykę wyłącznie w logu konsoli; nie otwiera ani nie zeruje
`/data/opexp.log`, więc poprzedni przebieg pozostaje do odbioru. NUL jest błędem także w komentarzu.

Każda linia runtime trafia przez `sceKernelDebugOutText(0, line)` do logu konsoli i bez buforowania
do `/data/opexp.log`, z tym samym prefiksem `<118>` i dokładnie jednym końcowym LF. Linie mają
najwyżej 1023 bajty razem z LF; zbyt długi tekst jest obcinany ze znacznikiem ` [cut]` przed LF.
Plik jest zerowany przy każdym starcie z poprawną konfiguracją (jeden eksperyment na uruchomienie),
otwierany z `O_APPEND`; zwykle jest jeden `write` na linię, z obsługą EINTR i krótkich
zapisów. Host próbuje przenieść deskryptor przez `fcntl(F_DUPFD, n)`, kolejno dla
`n = 100, 50, 25, 12, 6` (dopóki minimum jest większe od pierwotnego fd). Po sukcesie zamyka
pierwotny fd przed wejściem do eksperymentu i wypisuje `host: /data/opexp.log on fd N`.
Jeżeli wszystkie próby zawiodą, zachowuje fd otrzymany z `open` i wypisuje
`host: /data/opexp.log stays on fd N (F_DUPFD errno E)`; eksperyment nadal się uruchamia.
Obie notatki trafiają wyłącznie do logu konsoli, przed `run.begin`. Ochrona logu przed zamykaniem
niskich fd zależy więc od udanej duplikacji; eksperymenty nie mogą zamykać cudzych deskryptorów.
**Pomiar PS4 11.00, 2026-10-19, dwa uruchomienia tytułu:** każde wywołanie
`fcntl(F_DUPFD, n)` zwróciło `EINVAL`, także dla niższych minimów. To zaobserwowane zachowanie
procesu gry, które wymaga pozostawienia logu na pierwotnym fd.
Należy go odebrać przed kolejnym poprawnym startem. Brak możliwości otwarcia pliku blokuje eksperyment
i daje powód w logu konsoli. Błąd zapisu daje tam diagnostykę niepełnej kopii; jeżeli wystąpi przed
wejściem do eksperymentu, eksperyment nie zostanie wywołany. Awaria nośnika podczas eksperymentu
może pozostawić wyłącznie zapis w logu konsoli.

Wybrany przebieg ma `run.begin`, notatkę o `sceKernelDebugOutText`, stempel buildu i firmware,
linie eksperymentu oraz `run.end`, jeśli funkcja wróci bez jawnego oznaczenia niepełnego przebiegu
i bez błędu zapisu logu (częściowa kopia pliku to przebieg niepełny, bez `run.end`).
Źródło może zadeklarować komentarzem `exp-host budget-us N` łączny budżet przebiegu; CMake wpisuje
go do tablicy eksperymentów. Znacznik musi być
dokładnie jeden i mieć postać ` * exp-host budget-us N` z dodatnim N; inaczej konfiguracja CMake
kończy się błędem, a zmiana znacznika ponownie generuje tablicę. Zaraz po przyjęciu cfg, przed
otwarciem logu i przed rozwiązywaniem symboli, host uruchamia jeden wątek bez I/O (linkowane
`pthread_create`, `clock_gettime`, `usleep`, `_exit`), który po N µs wywołuje `_exit(1)`. Obejmuje
każdy zapis, join, checkpoint, `run.end`, `fsync` i `close`. Wycofuje się dopiero po
sfinalizowaniu dowodów; potem tytuł czeka jak dotąd na zamknięcie przyciskiem PS, więc udany
przebieg nie kończy się `_exit` z SIGSYS. Gdy wątku nie da się uruchomić, eksperyment nie startuje,
a log nie jest otwierany. Eksperymenty bez znacznika działają jak dotąd.
S22 ma dodatkowo wewnętrzny watchdog głównego wątku: po przekroczeniu limitu zapisuje operację w buforze,
a osobny wątek próbuje zapisać log bez fsync. Po 100 000 µs watchdog kończy proces
przez `_exit` niezależnie od postępu zapisu, bez `run.end` i bez sprzątania biblioteki. Podprzypadki
kompozytów mają osobne granice i checkpoint logu; parser cfg nadal przyjmuje jedną nazwę. Notatka o `sceKernelDebugOutText` podaje
adres używanego symbolu linkowanego z libkernel. Symbole żądane przez `ps4abi_resolve` i
`ps4abi_call` oraz funkcja odczytująca firmware są rozwiązywane po nazwie przez
`sceKernelGetModuleList` i `sceKernelDlsym` na rzeczywistych uchwytach modułów. Nierozwiązana
funkcja nie dostaje `run.call`. Formatowanie zapewnia oryginalny `ps4abi_text.c`.

Po końcowej notatce host dopisuje `run.end` tylko do pliku, wykonuje `fsync` logu (ponawia EINTR)
i sprawdza `close`; błędy obu operacji zgłasza wyłącznie w logu konsoli. Do klog `run.end` trafia
dopiero, gdy zapis, `fsync` i `close` się powiodły; każdy błąd oznacza brak `run.end`. Tak samo finalizuje plik po błędzie
zapisu sprzed wejścia do eksperymentu. Po przebiegu lub odrzuceniu konfiguracji czeka w `sleep(1)` na zamknięcie tytułu
przyciskiem PS. To świadome uaktualnienie założenia S54 o `return` z `main`: aktualny
`scripts/orbis-new.sh` zestawu opisuje SIGSYS w `_exit` i błąd CE-34878-0 po takim powrocie.
Eksperyment zakończony sygnałem lub zawieszony nie wypisze `run.end`; drugi eksperyment nigdy
nie uruchamia się w tym samym procesie.

## Instalacja, uruchomienie i odbiór — polecenia dla właściciela

Poniższe polecenia są tylko przygotowane. Agent nie uruchamia `deploy.sh`, `logs.sh`, `record`
ani żadnego połączenia, sprawdzenia portu lub wysyłki do konsoli. Właściciel wykonuje je ręcznie.
Pierwszy pomiar: `hello601`, potem `m1_privileged`, `s01_gc_probe`, `s03_equeue_gpu`, na końcu
`s01_gc_submit` (rzeczywiście wysyła pakiety do GPU; opis warunków w źródle i S54).

```bash
KIT="$HOME/src/orbis-ports/orbis-porting-kit"
OBJ="$HOME/src/orbkit-dev/obj/exp-host"
EXP=hello601
PKG="$OBJ/IV0000-TMPS10054_00-OPEXPHOST0000000.pkg"
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"

# 1. Właściciel wysyła PKG i konfigurację.
"$KIT/scripts/ps4/deploy.sh" --pkg "$PKG" --name opexp \
    --also "$OBJ/opexp.cfg:/data/opexp.cfg"

# 2. Właściciel instaluje /data/pkg/opexp-YYYYMMDD.pkg z menu konsoli.
#    Nowy PKG pod tym samym TITLE_ID wymaga ponownej instalacji.

# 3. Opcjonalnie: właściciel włącza record PRZED uruchomieniem aplikacji.
#    Katalog roboczy pozostaje poza checkoutem ps4-abi-console-run i repozytorium.
SCRATCH="$OBJ/record"
ps4-abi record "$EXP" --binary "$OBJ/eboot.bin" \
    --source "tests/experiments/$EXP.c" --root "$SCRATCH" \
    --hardware "$SCRATCH/hardware" --captures "$SCRATCH/captures"

# 4. Właściciel uruchamia „OpenProspero experiments” z menu konsoli.
#    record kończy po run.end; po przebiegu właściciel zamyka tytuł przyciskiem PS.

# 5. Po przebiegu właściciel odbiera /data/opexp.log (także bez wcześniejszego record).
PS4_LOG_DIR="$OBJ/logs" "$KIT/scripts/ps4/logs.sh" opexp

# Alternatywnie log konsoli na żywo: uruchomić przed startem aplikacji,
# w osobnym terminalu. Obejmuje też błędy sprzed main().
PS4_LOG_DIR="$OBJ/logs" "$KIT/scripts/ps4/logs.sh" klog
```

Przy zmianie samej nazwy eksperymentu nie trzeba budować ani instalować PKG ponownie:

```bash
EXP=m1_privileged
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"
"$KIT/scripts/ps4/deploy.sh" --also "$OBJ/opexp.cfg:/data/opexp.cfg"
# Następnie ponowić kroki 3–5; uruchomić tytuł w nowym procesie.
```

`logs.sh opexp` filtruje nazwy zawierające `opexp` i pobiera pliki `.log`, więc obsługuje tę nazwę
bez prefiksu `orbis-`. `PS4_LOG_DIR` kieruje przechwycenia poza repozytorium i zestaw.
Odczyt `abi-core/src/record.rs` potwierdza, że `--binary` jest tylko czytane do obliczenia SHA256;
nie ma walidacji formatu płaskiego payloadu, więc `eboot.bin` jest dopuszczalne. Sam `record`
nie wysyła binarium, ale łączy się z logiem konsoli, dlatego również wykonuje go wyłącznie właściciel.

Wyniki z procesu gry będą osobnymi `tests/experiments/<nazwa>.app.expected`, z `{commit}` jak
w istniejących wynikach. Ten task ich nie tworzy; obecne `.expected` pozostają wynikami payloadów.
Pierwszy pomiar musi potwierdzić kanały wyjścia, firmware, zachowanie po `run.end` i uprawnienia
zwykłego procesu gry; lokalne testy nie zastępują tych pomiarów.

## Eksperymenty w tabeli

Lista odpowiada obecnym plikom `.c`; podczas działania rozstrzygająca jest lista wypisana przez
zainstalowany PKG po odrzuceniu konfiguracji.

| Nazwa | Zakres |
|---|---|
| `dynlib_dlsym_forms` | Formy nazwy i NID w `dynlib_dlsym` |
| `dynlib_list` | Lista modułów, segmenty, TLS i informacje o modułach |
| `dynlib_loadstart` | Ładowanie modułu, relokacje i liczniki referencji |
| `hello601` | Kontrola kanału logu i obliczenia NID |
| `m1_clocks` | Identyfikatory zegarów, rozdzielczość i tworzenie timerów |
| `m1_info_ex_size` | Rozmiar danych zapisanych przez `dynlib_get_info_ex` |
| `m1_privileged` | Wyniki wywołań uprzywilejowanych w procesie gry |
| `m2_s07_file_offset` | Granularność przesunięć pliku przy mapowaniu |
| `m2_s07_mincore` | Wektor `mincore`, wartości i krok stron |
| `m2_s07_mprotect_part` | Ochrona fragmentu strony 16 KiB przez `mprotect` |
| `m2_s07_mprotect_top` | `mprotect` za górną granicą mapy użytkownika |
| `m2_s07_stack` | Mapa stosu bieżącego wątku i kandydat na stos główny |
| `pages16k` | Granularność `mmap`, `munmap` i `mprotect` |
| `pages16k_unmap` | Odczyt po częściowym `munmap`; celowy SIGSEGV, możliwy brak `run.end` |
| `s01_dce_probe` | Interfejs urządzenia DCE |
| `s01_gc_probe` | Otwarcie `/dev/gc` i kontrolowane próby ioctl |
| `s01_gc_submit` | Submit z pamięci bezpośredniej, pakiety NOP i etykieta GPU |
| `s02_budget` | Budżet pamięci procesu |
| `s02_dmem` | Przydzielanie i mapowanie pamięci bezpośredniej |
| `s03_equeue_gpu` | Zdarzenia graficzne equeue, vblank i flip |
| `s03_equeue_user` | Zdarzenia użytkownika i timery equeue |
| `s05_init_values` | Wartości inicjalizacyjne procesu, procparam i wersja SDK |
| `s06_edge` | Brzegowe przypadki wywołań systemowych |
| `s06_umtx_ctx` | `_umtx_op` i format kontekstu z `getcontext` |

## Sprawdzenie lokalne bez konsoli

Eksperymenty S22 (`op-5ry.58`): [cfg, kolejność i interpretacja](../s22_ipmi.README.md).
Rodzina `s22_ipmi*` mierzy 622 i wyłącznie odczyt `GetAppStatus` w SceLncService;
`s22_evf*` / `s22_sema*` mierzą własne flagi i semafory. Osobne pliki `.c` są
automatycznie rejestrowane przez istniejący glob CMake; nie zmieniają formatu cfg.
Próby błędów mają własne cfg i są uruchamiane na końcu; przed ryzykownym wywołaniem
zostaje linia w logu, także gdy proces zginie zamiast zwrócić errno.

```bash
python3 tests/experiments/host/test_host.py
python3 tests/experiments/host/test_s22.py
```

Test kompiluje rzeczywisty kod hosta, formatter, NID i `hello601` z lokalnymi atrapami libkernel
i wejścia/wyjścia. Sprawdza odrzucanie konfiguracji, granicę 64 bajtów, CRLF, znaczniki i stempel,
rozwiązywanie po rzadkich uchwytach modułów, brak `run.call` przy błędzie, identyczność pliku z logiem,
zachowanie poprzedniego logu przy błędnej konfiguracji i zerowanie przy poprawnej, długie linie,
ochronę fd po udanej duplikacji, kolejne minima duplikacji oraz pozostawienie pierwotnego fd
po `EINVAL` we wszystkich próbach. Oba warianty sprawdzają też błędy odczytu, zapisu
(także po wejściu do eksperymentu), fsync i close (w tym EINTR i krótki zapis). Niczego nie
łączy z siecią, nie wykonuje surowych syscalli eksperymentów. Wymaga Pythona 3.8+ i clang; na Apple
Silicon kompiluje test x86_64 i używa Rosetty, tak jak narzędzia SDK zestawu.

Test `test_s22.py` używa wyłącznie lokalnych atrap 622, publicznych EVF/sema i wątków.
Sprawdza kompozyty, unikalność tagów, canary, błędy rejestracji i join, zachowanie EINTR
po EAGAIN oraz wyjście watchdoga po zablokowaniu 201/320. Nie wykonuje syscalli PS4.
