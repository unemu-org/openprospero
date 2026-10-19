# M0: przypięte źródła i odtwarzalność buildu (`op-bmr.40`)

Stan: zrobione (M5 Pro, macOS, TCG). Oznaczenia: **MEASURED** (zmierzone), **READ**
(przeczytane w źródle), **ASSUMED** (założone).

**Wynik w skrócie (MEASURED):** dwa buildy kernela z czystego obj dają bajt w bajt te same 2592
pliki (`kernel`, `kernel.full`, `kernel.debug`, każdy `*.ko`, `*.ko.full`, `*.ko.debug`), także
z checkoutu repozytorium pod inną ścieżką. Dwa obrazy z tego samego obj mają te same 40 149
plików w drzewie stage i ten sam system plików UFS; różnią się tylko identyfikatorami GPT
(GUID dysku, GUID-y dwóch partycji i dwie sumy CRC), bo `mkimg` na macOS bierze UUID z
`uuid_generate_time` i ignoruje `-t`.

## Co jest przypięte

Plik `tools/pins` (do wczytania z powłoki) trzyma:

| Źródło | Pin | Łatki |
|---|---|---|
| FreeBSD `stable/15` (`https://git.freebsd.org/src.git`) | `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (2026-10-15 20:44:46 −0700, „MFC: MFV: zlib: Fix buffer overflow bug …”) | `systrace-abi-header`, `macos-libsysdecode-mktables` (tylko macOS) z `tools/build/patches/` |
| QEMU (`https://gitlab.com/qemu-project/qemu.git`) | `v11.1.2`, `4fc49f46dc95d4a27de2509e7fceb2931e91faeb` | `vhost-user-kick-pipe` (domyślna, ADR-011); `vhost-user-base-reconnect` opcjonalna (`QEMU_EXTRA`, `op-5ry.34`) z `tools/qemu/patches/` |

- Przypięte to, na czym stoją checkouty (READ, `git reflog`): `freebsd-src` od klonu 2026-10-16
  nie ruszał się z `03d26200a`, `qemu-src` od klonu 2026-10-17 z `4fc49f4`. Wszystkie buildy i
  testy od tego czasu szły z tych commitów; że obejmuje to ostatnie zielone testy na `main`, to
  ASSUMED (z dat, nie z logów).
- Stan checkoutów (MEASURED): w `freebsd-src` zmienione są tylko dwa pliki obu łatek; w
  `qemu-src` nałożone są `vhost-user-kick-pipe` i `vhost-user-base-reconnect` (build z
  `QEMU_EXTRA`). QEMU z Homebrew w `PATH` to też 11.1.2 (boot i testy ABI go używają).

## Sprawdzanie pinu (po review rundy 1)

Wszystkie sprawdzenia są w `tools/pins`, a `build.sh`, `mkimage.sh`, `build-qemu-macos.sh` i
`check.sh` je wołają. Błędy mają nazwy („pin mismatch: …”, „patch error: …”).
`OP_PIN_OVERRIDE=1` zamienia „pin mismatch” w ostrzeżenie; błędu łatki nie zamienia.

- `pin_check`: checkout pod innym commitem.
- Łatki z nazwanych list (`FREEBSD_PATCHES`, `QEMU_PATCHES`, `QEMU_OPTIONAL_PATCHES`), nie z
  `*.patch`: plik `.patch` w katalogu łatek bez nazwy w `tools/pins` to błąd, nazwa bez pliku też.
  `QEMU_EXTRA` przyjmuje tylko łatki z `QEMU_OPTIONAL_PATCHES`.
- `freebsd_tree_check` (`build.sh` po nałożeniu łatek, `mkimage.sh`, `check.sh`): drzewo to
  dokładnie commit pod pinem plus łatki w mocy na tym hoście, **po treści**:
  - pliki, których łatki nie dotykają: bez zmian, bez plików nieśledzonych i bez plików
    ignorowanych (`git status --porcelain --untracked-files=all --ignored=matching`, prawdziwy
    indeks, więc szybko). Drzewo pod pinem nie ma żadnego pliku ignorowanego (MEASURED: 0
    wpisów `!!`, 0,3 s), więc każdy taki plik to błąd;
  - pliki, których łatki dotykają: treść równa tej w tymczasowym indeksie (`GIT_INDEX_FILE`)
    zrobionym z commita pod pinem i łatek nałożonych `git apply --cached`. Porównanie tylko tych
    plików trzyma sprawdzenie w 0,8 s na drzewie FreeBSD (MEASURED); reszta jest pokryta przez
    `git status`.
  - błąd `git apply --numstat` ma własną nazwę;
  - oba miejsca zawodzą bezpiecznie: nieudane `git show` daje `cmp` pusty strumień, czyli
    różnicę; ścieżka ze spacją rozpada się na nieistniejące nazwy, więc porównanie się nie udaje
    (komentarze w `tools/pins`).
- Sprawdzone (MEASURED) na prawdziwym drzewie (przechodzi) i na małym repozytorium testowym
  z jedną łatką: czyste drzewo przechodzi; plik nieśledzony, inna treść pliku z łatki,
  zmieniony plik spoza łatek, plik ignorowany (`*.o` przy `.gitignore`), łatka nienałożona,
  łatka bez nazwy, nazwa bez pliku i zepsuta łatka (`--numstat`) dają błąd; z `OP_PIN_OVERRIDE=1` błędy pinu dają ostrzeżenie i kod 0.
- `REPRODUCIBLE` przyjmuje tylko 0 albo 1.
- `SOURCE_DATE_EPOCH`: wartość i źródło są wypisywane („pin <commit>”, „caller”, „override
  tree HEAD”, gdy commita pod pinem nie ma w drzewie). Wartość od wołającego inna niż czas
  commita pod pinem daje ostrzeżenie. **Zamierzone:** źródłem zostaje czas commita pod pinem także
  przy nadpisanym drzewie, bo data w ciągu wersji to data drzewa bazowego, a zmiany ponad nim i
  tak zmieniają wyniki.
- `check.sh` wyciąga pole wersji z `qemu-system-x86_64 --version` (albo `$QEMU`) i porównuje
  je przez `=` z wersją pod pinem (MEASURED: Homebrew 11.1.2 przechodzi; fałszywe pliki z
  „version 10.0.0” i „version 11.1.20” dają FAIL kroku pins; wcześniejsze dopasowanie wzorca bez
  końca przepuszczało 11.1.20). **Granica:** sprawdzana jest wersja, nie commit ani łatki, z
  których binarka jest zbudowana.
- Nowy cel `build.sh kernel-toolchain`: narzędzia hosta, których potrzebuje `buildkernel`, dla
  drzewa obj z samym kernelem.

## Odtwarzalność: ustawienia

Tylko stockowe mechanizmy FreeBSD (ADR-010), READ ze źródeł pod pinem:

- `WITH_REPRODUCIBLE_BUILD` (domyślnie w `build.sh`; `REPRODUCIBLE=0` wyłącza): `sys/conf/kern.opts.mk`
  wymienia go jako domyślnie wyłączony, ale w buildzie przez `buildkernel` działa domyślne „tak”
  z `share/mk/bsd.opts.mk` (MEASURED niżej); jawna opcja usuwa tę zależność. Włączony usuwa
  użytkownika, host i ścieżkę z ciągu wersji (`sys/conf/newvers.sh`) i ścieżki z danych
  debugowych (`kern.post.mk`, `kmod.mk`, `bsd.debug.mk`).
- `SOURCE_DATE_EPOCH`: domyślnie czas commita HEAD drzewa FreeBSD (pod pinem 1792122286), tak
  jak `Makefile.inc1` robi to dla pakietów; `newvers.sh` bierze z niego datę.
- Obraz: `makefs -T "$SOURCE_DATE_EPOCH"` (czasy i-węzłów, czas superbloku i ziarno `random()`
  dla `di_gen`, `usr.sbin/makefs/ffs.c`) i `mkimg -t "$SOURCE_DATE_EPOCH"` (UUID-y GPT,
  `usr.bin/mkimg/uuid.c`). Na macOS `-t` nie działa dla UUID-ów (MEASURED niżej).

## Pomiary odtwarzalności (MEASURED, M5 Pro)

Rozmiary: główne drzewo obj 11 GiB (world + kernel; obj kernela 2,7 GiB, `tmp` 1,3 GiB),
`obj/image` 11 GiB (raw 6,0, qcow2 2,4, stage 2,4). Drzewo z samym kernelem (`obj/m0-pin-a`, po
pomiarach usunięte): `kernel-toolchain` 83 s i 169 MiB, po `buildkernel` 2,8 GiB. Przed każdym
buildem obj kernela był usuwany w całości (czysty obj kernela). Narzędzia z `kernel-toolchain`
były wspólne, tak jak kompilator.

| Build | Ustawienia | Czas | Wynik porównania |
|---|---|---|---|
| base1 | stock (`build.sh` z 4b9d103: bez jawnego `WITH_REPRODUCIBLE_BUILD`, bez `SOURCE_DATE_EPOCH`) | 114 s | — |
| base2 | `REPRODUCIBLE=0` (`-DWITHOUT_REPRODUCIBLE_BUILD`) | 104 s | wszystkie 2592 pliki inne niż w base1 |
| rep1 | `WITH_REPRODUCIBLE_BUILD` i `SOURCE_DATE_EPOCH` | 101 s | wobec base1 inne tylko `kernel`, `kernel.full`, `kernel.debug` |
| rep2 | jak rep1 | 109 s | **wszystkie 2592 pliki jak w rep1** |
| rep3 | jak rep1 i mapowanie ścieżki repozytorium w modułach (niżej) | 127 s | wobec rep2 inne tylko 3 moduły spoza drzewa (`.ko`, `.full`, `.debug`) |
| rep4 | jak rep3, z kopii `kernel/` i `tools/` pod inną ścieżką | 126 s | **wszystkie 2592 pliki jak w rep3** |

Co się okazało:

- **Stock jest już prawie odtwarzalny.** `REPRODUCIBLE_BUILD` jest domyślnie włączone w
  `share/mk/bsd.opts.mk` i to ustawienie dochodzi do buildu kernela (READ). MEASURED: moduły z
  base1 mają ścieżki `/usr/src/...` z `-ffile-prefix-map`, więc domyślne „nie” z
  `sys/conf/kern.opts.mk` w tym buildzie nie działa. base2 pokazuje, co daje opcja: bez niej
  każdy plik zawiera ścieżki obj i źródeł, a moduły różnią się Build ID (`--build-id=sha1`
  liczony z zawartości z tymi ścieżkami). `build.sh` podaje ją teraz jawnie, żeby nie zależeć od
  wartości domyślnej.
- **Jedyna różnica stock między dwoma buildami to data w ciągu wersji kernela.** base1 ma
  `FreeBSD 15.1-STABLE #0 stable/15-03d26200a599-dirty: Mon Oct 19 03:19:38 CEST 2026`, a rep1
  datę z `SOURCE_DATE_EPOCH`: `Fri Oct 16 03:44:46 UTC 2026`, czyli czas commita pod pinem. Tę
  różnicę usuwa `SOURCE_DATE_EPOCH`. Znacznik „-dirty” zostaje, bo drzewo FreeBSD ma nałożone
  łatki; to stały stan, nie różnica między buildami.
- **Ścieżka repozytorium w modułach spoza drzewa.** `orbis.ko` zawierał w `__FILE__` (KASSERT,
  panic) pełną ścieżkę checkoutu (`…/.worktrees/openprospero-m0-pin/kernel/sys/modules/orbis/
  ../../compat/sce/imgact_sce.c`), a pliki `.debug` wszystkich trzech modułów też; `kmod.mk`
  mapuje `SYSDIR`, katalog buildu kernela i `.OBJDIR` modułu, ale nie `kernel/sys` tego
  repozytorium (READ, `sys/conf/kmod.mk`).
  - Poprawka: jeden plik `kernel/sys/modules/Makefile.inc`, który `bsd.init.mk` dołącza do
    każdego modułu stąd (stockowo: `../Makefile.inc` modułu), z tą samą flagą co `kmod.mk`:
    `-ffile-prefix-map=${.CURDIR:H:H}=/usr/src/openprospero/kernel/sys` przy
    `MK_REPRODUCIBLE_BUILD`. `.OBJDIR` i katalog buildu kernela mapuje już `kmod.mk`, więc nie
    dodaję ich drugi raz.
  - Prefiks `/usr/src/openprospero/kernel/sys` naśladuje `/usr/src/sys`, który `kmod.mk` daje
    drzewu FreeBSD: komunikat paniki dalej mówi, z którego drzewa jest plik, a stała ścieżka nie
    zależy od checkoutu.
  - Po niej żaden z trzech modułów ani ich `.debug` nie zawiera ścieżki checkoutu, a build z
    innej ścieżki daje te same bajty (rep4).
  - `${.CURDIR:H:H}` to `kernel/sys` tylko dla modułu leżącego bezpośrednio w
    `kernel/sys/modules`. Sprawdza to `module_check` w `tools/pins`, wołane przez `build.sh` i
    `mkimage.sh`: każdy wpis `LOCAL_MODULES` musi być nazwą bez `/`, katalogiem (nie dowiązaniem
    symbolicznym) z plikiem `kernel/sys/modules/<nazwa>/Makefile`, inaczej nazwany błąd „module
    error: …” (MEASURED: na kopii drzewa `sub/deep`, `..` i nieistniejący moduł dają błąd przed
    `make`; katalog modułu jako dowiązanie symboliczne daje błąd; `LOCAL_MODULES=a/b
    tools/build/mkimage.sh` z prefiksem w katalogu tymczasowym kończy się kodem 2, zanim cokolwiek
    zapisze).
  - **Poprawka do rundy 2:** strażnik w `Makefile.inc` (`${.CURDIR:H:tA} != ${.PARSEDIR:tA}`)
    był tautologią i jest usunięty. `bsd.init.mk` dołącza `${.CURDIR}/../Makefile.inc`, więc
    `.PARSEDIR` to zawsze `${.CURDIR}/..`; moduł o dwa poziomy głębiej w ogóle nie dołącza tego
    pliku (dostaje swój `../Makefile.inc` albo żaden), więc nie dostaje ani mapy, ani błędu. Mój
    test z rundy 2 („MEASURED z `bmake`”) był wadliwy: głębszy moduł testowy dołączał ten plik
    jawnie przez `${.CURDIR}/../../Makefile.inc`, czego stockowy build nigdy nie robi.
  - Czysty build kernela z innym `MAKEOBJDIRPREFIX` (196 s, runda 2) dał wszystkie 2592 pliki
    jak rep3, w tym `orbis.ko` (MEASURED); usunięcie strażnika nie zmienia flag kompilacji.
  - Po przeniesieniu flagi do `Makefile.inc` (review rundy 1): build kernela z innym
    `MAKEOBJDIRPREFIX` (`obj/m0-pin-b`, `kernel-toolchain` i `buildkernel` razem 198 s) daje
    wszystkie 2592 pliki jak rep3 (MEASURED), więc ani ścieżka obj, ani przeniesienie flagi
    niczego nie zmieniają.
- Sumy z rep2, pod pinem, sprzed mapowania ścieżki: `kernel`
  `20405a221f730f917f8502ba7da5df953ab2da9f593ada0a8b36dbc5b2952f48` (mapowanie go nie zmienia,
  rep3 i rep4 mają tę samą sumę). Moduły spoza drzewa mają po mapowaniu inne sumy, niezależne od
  ścieżki.

**Obraz.** Cztery przebiegi `mkimage.sh` z tego samego obj, do `obj/image`, bez działającej VM;
każdy zastępował poprzedni i zostawały tylko sumy; 63 s każdy.

- Drzewo stage: te same 40 149 plików (sha256 każdego). Installworld, installkernel,
  distribution i dodane pliki obrazu dają to samo.
- `openprospero.raw` (6 GiB): różnią się tylko dwa bloki 64 KiB z 98 306, pierwszy i ostatni,
  czyli główna i zapasowa tablica GPT.
  - Różne bajty: CRC nagłówka (LBA 1 + 16), GUID dysku (LBA 1 + 56), CRC tablicy wpisów
    (LBA 1 + 88) i unikalne GUID-y obu partycji (LBA 2 + 16 i LBA 2 + 144). W GUID-ach różnią się
    część czasowa UUID (`time_low`) oraz `clock_seq` i `node`.
  - System plików UFS (`makefs -T`) jest bajt w bajt ten sam.
- Przyczyna (READ, `usr.bin/mkimg/uuid.c`): na macOS `osdep_uuidgen` woła
  `uuid_generate_time`. Znacznik `-t` działa tylko w gałęzi Linux/FreeBSD: tam czas jest z `-t`,
  a reszta z `random()` bez ziarna.
  - Na Linuksie i FreeBSD GUID-y powinny więc być stałe: ASSUMED, niezmierzone, bo nie budowałem
    tam obrazu.
  - Stockowej opcji na macOS nie ma. Tryb `unit_testing` w `mkimg` to opcja testów, nie do
    obrazów.
  - Różnica zostaje nazwana: GUID-y GPT i ich CRC.
- `openprospero.qcow2` różni się jako konsekwencja różnicy w raw.

**Czego nie porównałem:** dwóch buildworld z czystego obj (dwa drzewa world to 22 GiB przy
15–23 GiB wolnego miejsca). Identyczne drzewo stage między przebiegami pokazuje tylko, że
instalacja z tego samego obj jest stała, nie że sam buildworld jest odtwarzalny.

**Stan `obj/image` po pomiarach:** obraz bez `IMAGE_EXTRA` (z ostatniego przebiegu
`mkimage.sh`). `tests/orbis/run.py` i tak buduje swój obraz od nowa.

## Jedna komenda: `tools/check.sh`

- Kroki: sprawdzenie pinu (FreeBSD; QEMU z `PATH` z wersją), `build.sh all|kernel`,
  `mkimage.sh`, `tools/qemu/smoke.py`, `tests/orbis/run.py`; podsumowanie na jednym ekranie,
  kod wyjścia 0 tylko gdy wszystko przeszło; po pierwszym błędzie reszta jest pomijana. Logi w
  `$MAKEOBJDIRPREFIX/check/<data>/`.
- Tryb `kernel`: tylko pins (bez wersji QEMU) i `build.sh kernel`; bez obrazu i bootu. Blokadę
  bierze tak samo jak `all` (review rundy 2): `build.sh` nakłada łatki na drzewo FreeBSD i pisze
  do wspólnego obj, więc dwa przebiegi naraz by się ścigały.
- Kod wyjścia: 0 tylko gdy wszystko przeszło na źródłach pod pinem; 1 przy błędzie kroku; 3 gdy
  obraz jest zajęty; 4 („UNPINNED”) gdy wszystko przeszło, ale z `OP_PIN_OVERRIDE=1` (przebieg z
  nadpisaniem nigdy nie jest czystym PASS; MEASURED: `OP_PIN_OVERRIDE=1 check.sh kernel` daje 4);
  129/130/143 przy HUP/INT/TERM.
- Blokada (oba tryby): dowiązanie symboliczne `$MAKEOBJDIRPREFIX/image.lock`, którego celem jest
  pid właściciela i czas startu procesu (`LC_ALL=C ps -o lstart`, przycięty z obu stron), więc
  ponownie użyty pid jest rozpoznany jako martwa blokada. `LC_ALL=C` w obu miejscach: domyślne
  locale daje „pon. 19 paź …”, a C „Mon Oct 19 …”, więc bez niego żywy właściciel wyglądałby na
  martwego, gdy procesy mają różne locale. Tworzone atomowo; gdy właściciel zwolni je między nieudanym
  `ln` a `readlink`, jedna ponowna próba. Odmowa, gdy trzyma je żywy właściciel albo gdy proces
  QEMU używa obrazu spod `$MAKEOBJDIRPREFIX/image`. Martwej blokady skrypt nie przejmuje: nazywa
  ją i kończy, usuwa ją człowiek.
- Sygnały (review rundy 2):
  - Bez kontroli zadań `/bin/sh` (bash 3.2) uruchamia zadania w tle z ignorowanym SIGINT, więc
    INT do kroku nic nie dawał, a `wait` czekał do końca buildu z blokadą. Teraz `set -m`: każdy
    krok ma własną grupę procesów i domyślny SIGINT (MEASURED: krok w grupie innej niż
    `check.sh`; `signal.getsignal(SIGINT)` w kroku to `default_int_handler`, nie 1).
  - INT/TERM/HUP: TERM do grupy kroku (`kill -TERM -- -$pgid`), KILL po 5 s, potem wyjście z
    kodem 130/143/129; blokadę zwalnia tylko pułapka EXIT. Pułapki są ustawione przed `ln`.
  - Sygnał między forkiem kroku a `child=$!` jest wstrzymany do chwili, gdy pid jest znany, i
    wtedy obsłużony.
  - Znalezione w teście (MEASURED): sygnał tuż po udanym `ln`, a przed ustawieniem flagi
    „blokada wzięta”, zostawiał blokadę. Flaga jest usunięta: `unlock` zwalnia blokadę, gdy jej
    cel to pid i czas startu tego procesu.
  - Runda 3 (review końcowy): drugi INT w czasie 5 s karencji zostawiał przebieg niedokończony
    (krok ignorujący TERM dalej działał, blokada zostawała; MEASURED u recenzenta). Teraz `stop()`
    na początku ignoruje kolejne INT/TERM/HUP, wysyła TERM do grupy kroku, KILL po 5 s z
    zegarka we własnej grupie, czeka na krok (`wait` zbiera też lidera-zombie, przez którego
    `kill -0` na grupie było prawdziwe i każde zatrzymanie trwało pełne 5 s) i kończy z kodem
    pierwszego sygnału.
  - Kroki czytają `/dev/null`: z kontrolą zadań krok w tle, który czyta terminal, stanąłby na
    SIGTTIN.
  - Powiadomień kontroli zadań w podsumowaniu nie ma (MEASURED na zaślepce), więc nic ich nie
    wycisza.
  - **Granica:** SIGKILL `check.sh` (albo awaria) nie uruchamia sprzątania: grupa kroku działa
    dalej, a blokada wygląda na martwą (martwy pid). Pgid ostatniego kroku jest w
    `$MAKEOBJDIRPREFIX/image.lock.step`. Numer może przeżyć grupę i zostać użyty ponownie, więc
    komunikat o martwej blokadzie podaje linię `kill` tylko wtedy, gdy grupa istnieje, razem z
    jej procesami (pid, czas startu, polecenie z `ps`), żeby człowiek mógł to sprawdzić; gdy grupy
    nie ma, mówi, że wystarczy usunąć oba pliki. Grupę zabija i pliki usuwa człowiek. SIGKILL
    w czasie 5 s karencji zostawia też działający zegarek KILL: nieszkodliwy, wysyła sygnał tylko
    do kończącej się grupy. To samo stoi w `check.sh --help`.
  - Krok, który kończy się kodem 0, ale zostawia procesy w swojej grupie, jest FAIL („left
    processes in group N”, lista procesów w logu kroku); grupa jest potem kończona (TERM, KILL po
    5 s). Prawdziwe kroki nic nie zostawiają (MEASURED: pełny przebieg PASS, żaden krok nie
    zgłosił pozostawionych procesów, po nim żaden `qemu-system` nie działa).
- **Ograniczenie:** blokada i test procesu QEMU chronią przebiegi `check.sh` tylko przed sobą
  nawzajem. `run.sh`, `smoke.py` i `run.py` uruchamiane osobno blokady nie biorą, a test QEMU
  widzi tylko już działającą VM. To samo stoi w `check.sh --help`.
- Sprawdzone (MEASURED, z własnym prefiksem obj w katalogu tymczasowym):
  - żywy właściciel (pid i zgodny czas startu): kod 3, „in use by check pid …”;
  - ten sam żywy pid z innym czasem startu (ponownie użyty pid): „stale lock”, kod 3;
  - martwy pid: „stale lock”, kod 3, blokada zostaje;
  - proces z `qemu-system` i ścieżką obrazu w argumentach: kod 3;
  - TERM do `check.sh` w trakcie kroku `build` (25 s po starcie, `make.py` działał): kod 143,
    blokada zwolniona, żaden proces buildu z tego prefiksu nie został (runda 1);
  - z krokiem, który niczego nie łapie (skrypt z `sleep`), na kopii `check.sh` z zaślepkami
    pinów (runda 2): INT, TERM i HUP do `check.sh` dają 130, 143 i 129; INT do całej grupy
    `check.sh` (jak Ctrl-C z terminala, `kill -INT -<pgid>`) daje 130; za każdym razem blokada
    zwolniona i nie zostaje żaden proces kroku;
  - wyścig: 80 przebiegów z TERM w losowej chwili 0–90 ms po starcie (przed blokadą, między
    `ln` a krokiem, w forku): 80 razy kod 143, bez blokady i bez procesu kroku (przed usunięciem
    flagi: przy 10 ms blokada zostawała); po rundzie 3 powtórzone: 80 z 80, także bez pliku
    `image.lock.step`;
  - runda 3, z krokiem zwykłym: INT, TERM, HUP i INT do grupy kończą się w 0,0 s (wcześniej
    pełne 5 s), kody 130/143/129/130;
  - runda 3, z krokiem ignorującym TERM: INT; INT i INT; INT, INT i INT; INT i TERM; dwa razy
    INT do grupy (kolejne sygnały co 1 s): każdy przypadek kończy się po 5,0 s (KILL po
    karencji) z kodem 130, blokada zwolniona, bez procesu kroku, bez procesu `check.sh`, bez
    pliku `image.lock.step`;
  - runda 4: krok, który zostawia `sleep 61` w tle i kończy się kodem 0: „FAIL (left processes in
    group N)”, w logu `sleep 61` z czasem startu, `sleep 61` zakończony, blokada i plik `.step`
    usunięte; testy sygnałów i 80 przebiegów wyścigu powtórzone z tym samym wynikiem; po SIGKILL
    komunikat przy żywej grupie podaje jej procesy (`/bin/sh …/build.sh kernel`, `sleep 287`) i
    linię `kill`, a po jej zabiciu mówi „process group N is gone; remove only …”;
  - runda 3, SIGKILL `check.sh` w trakcie kroku: blokada zostaje z martwym pid, krok działa,
    `image.lock.step` ma jego pgid; następny `check.sh` mówi „stale lock …” i „its last step ran
    in process group <pgid> … kill -TERM -- -<pgid>, then remove …”; `kill -TERM -- -<pgid>`
    kończy krok;
  - po zwykłym końcu (błąd kroku pins, reszta „SKIP”): blokada zwolniona.
- Pełny przebieg (MEASURED, wspólny `obj`, przyrostowo): `pins` 1 s, `build all` 60 s,
  `mkimage` 77 s, `smoke` 19 s, `orbis` 146 s (56 sprawdzeń PASS); razem 303 s, kod 0. Po
  zmianach review rundy 1: `pins` 0 s, `build all` 58 s, `mkimage` 67 s, `smoke` 19 s, `orbis`
  138 s (56 PASS); razem 282 s, kod 0. Po zmianach review rundy 2: `pins` 0 s, `build all`
  56 s, `mkimage` 62 s, `smoke` 18 s, `orbis` 135 s (56 PASS); razem 271 s, PASS. Po rundzie
  3: `pins` 1 s, `build all` 55 s, `mkimage` 64 s, `smoke` 18 s, `orbis` 135 s (56 PASS); razem
  273 s, PASS; potem `check.sh kernel` na wspólnym obj (prawdziwa lista modułów przyjęta): 9 s,
  PASS. Po rundzie 4: `pins` 1 s, `build all` 55 s, `mkimage` 62 s, `smoke` 19 s, `orbis` 134 s
  (56 PASS); razem 271 s, PASS, bez pozostawionych procesów.
