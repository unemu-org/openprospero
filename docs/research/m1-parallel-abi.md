# M1: procesy obu ABI jednocześnie (`op-5xv.4`) — projekt

Stan: **zaakceptowany; faza A zaimplementowana** (punkt 6). P4b, P6b, G1 i G2 przeniesione do `op-s98.9` (M2). Oznaczenia: **MEASURED** (zmierzone),
**READ** (przeczytane w źródle), **ASSUMED** (założone). Dane: OpenProspero `main` przy `2c8aec7`,
FreeBSD `03d26200a599` (`tools/pins`), rekordy `contracts/orbis/syscalls.toml`. Pomiary w VM: obraz
z ostatniego `tools/check.sh`, TCG, sesja konsoli z `tools/qemu/run.sh -snapshot` (skrypt w katalogu
tymczasowym, nie w repozytorium).

## 0. Punkt wyjścia (MEASURED)

- **Żywe rekordy Orbis (21):** 1, 4, 6, 73, 74, 165, 202, 362, 363, 477, 591, 592, 594, 595, 596,
  598, 599, 601, 608, 649 i 659.
- **Proces Orbis nie ma dziś procesów potomnych ani czytania:** `fork` (2), `read` (3),
  `open` (5), `wait4` (7), `getpid` (20), `kill` (37), `execve` (59), `vfork` (66), `rfork` (251)
  i `sigaction` (416) to `missing`, czyli `ENOSYS`. Wszystko, co wymaga, żeby proces Orbis
  rozwidlał się, uruchamiał program, czekał albo obsługiwał sygnał, nie da się dziś zbadać bez
  ożywienia rekordów (punkt 3).
- **`ps -o emul` pokazuje ABI procesu:** pole to `p_sysent->sv_name`. Działający obraz `spin`
  ma `EMUL` = `Orbis ELF64`, a wszystko inne w systemie `FreeBSD ELF64`. To bezpośrednia
  obserwacja, że oba ABI żyją w jednym kernelu jednocześnie.
- **`vmstat -m`, typ `sce_dynlib`:** przy jednym procesie `spin` InUse 2 (8320 B); po `pkill spin`
  InUse 0. Tablica dynlib w `p_emuldata` znika przy wyjściu z sygnałem.
- **`kern.signosys` = 1, `kern.lognosys` = 0:** natywny proces dostaje `SIGSYS` za nieznany
  numer. Proces Orbis nie dostaje (READ: `orbis_sysvec.c` czyści `SV_SIGSYS`).
- **Numery, gdzie tablice się rozchodzą** (rekord Orbis wobec FreeBSD pod pinem):

  | nr | Orbis | FreeBSD |
  |---|---|---|
  | 591 | `dynlib_dlsym` (sony, partial) | `setcred` (STD) |
  | 592 | `dynlib_get_list` | `exterrctl` |
  | 594 | `dynlib_load_prx` | `inotify_rm_watch` |
  | 598 | `dynlib_get_proc_param` | `jail_remove_jd` |
  | 601 | `mdbg_service` (sony, partial) | `pdwait` (STD) |
  | 650 | `budget_get_ptype_of_budget` (missing) | brak wpisu (poza tablicą) |
  | 304 | `kldload` (freebsd, missing; polityka `op-5xv.8`: nigdy dla Sony) | `kldload` |

## 1. Co „jednocześnie” musi udowodnić i jak to zobaczyć

| # | Własność | Jak obserwujemy | Dziś |
|---|---|---|---|
| P1 | Dwa procesy, po jednym na ABI, żyją i wykonują syscalle w nakładających się oknach | (a) `ps -o pid,emul,wchan` w chwili, gdy oba są zablokowane w syscallu własnej tablicy: proces Orbis w `kevent` (`kqread`), proces FreeBSD w `read` z FIFO (`piperd`); (b) DTrace `syscall:orbis::entry` i `syscall:freebsd::entry` z `timestamp` i `pid`: wpisy obu procesów przeplatają się runda po rundzie | możliwe teraz |
| P2 | Proces FreeBSD dostaje semantykę FreeBSD na numerach Orbis | 591 `setcred(0, NULL, 0)` → `EINVAL` (READ: `size != sizeof(wcred)`); 601 `pdwait(-1, …)` → `EBADF` (READ: `kern_pdwait` → `fget`); 304 `kldload("")` → errno inny niż `ENOSYS` (ASSUMED, zapisany przy pierwszym przebiegu); 650 → `SIGSYS`, a po `SIG_IGN` `ENOSYS` (READ `kern_sig.c` `nosys`, MEASURED `kern.signosys` = 1) | możliwe teraz |
| P3 | Proces Orbis dostaje na tych samych numerach semantykę Sony albo `ENOSYS` | 591 z nieznanym uchwytem → `ESRCH` (dynlib); 601 op 7 → 0 i linia w klogu; 304 → `ENOSYS` bez sygnału, linia `unknown syscall 304` i sonda `orbis:::nosys`; 650 → `ENOSYS` bez sygnału | możliwe teraz |
| P4a | Proces FreeBSD rozwidla się i potomek uruchamia program Sony | sterownik (natywny `sh`) robi `fork` + `exec` obrazu Orbis; potomek ma `EMUL` = `Orbis ELF64`; rodzic dostaje status przez `wait4` | możliwe teraz (dziś robi to każde `./syscalls` z powłoki) |
| P4b | Proces Orbis rozwidla się i potomek uruchamia program FreeBSD | obraz Orbis: `fork`, w potomku `execve` natywnego programu, w rodzicu `wait4` | **przeniesione do `op-s98.9`**: wymaga żywych 2, 59 i 7 oraz zmiany kernela G1 (punkt 3) |
| P5 | Czas życia `p_emuldata` bez wycieku i bez use-after-free | `vmstat -m` `sce_dynlib` InUse przed i po każdym scenariuszu musi być równe; scenariusze: wyjście normalne, zabicie sygnałem, `exec` FreeBSD→Sony, `exec` Sony→FreeBSD (P4b), `fork` (P4b) | wyjście i zabicie: MEASURED działa (2 → 0); `exec` FreeBSD→Sony: jest test w `run.py`; `exec` i `fork` z Orbis: czeka na P4b |
| P6 | Sygnały i `wait` między rodzicem a potomkiem z różnych ABI | (a) rodzic FreeBSD, potomek Orbis: `kill -TERM` potomka zablokowanego w `kevent`, `wait4` w rodzicu daje `WIFSIGNALED` z `SIGTERM`, a tablica jest zwolniona; (b) rodzic Orbis, potomek FreeBSD: `wait4` i `kill` z procesu Orbis | (a) możliwe teraz; (b) czeka na P4b. Handlery sygnałów w procesie Orbis są poza M1: 416 `missing`, a układ `mcontext` Sony to S06 `undecided` (417, 421–423) |

Wymiar „nakładających się okien” (P1) mierzymy zdarzeniem, nie czasem. W każdej rundzie oba
procesy są jednocześnie zablokowane w syscallu i to widać w jednej migawce `ps`. Przeplot
syscalli w DTrace jest dowodem pomocniczym.

## 2. Jak test biegnie w gościu

### Programy

- **`tests/orbis/images/parallel_orbis.c`** (obraz Sony, budowany jak pozostałe przez
  `tests/orbis/build.py`): kqueue (362), w nim `EVFILT_READ` z `EV_CLEAR` na fd 0 (FIFO od
  sterownika). Proces Orbis nie ma `read` (3 `missing`), więc czeka na dane przez `kevent` (363,
  żywy) i ich nie konsumuje: `EV_CLEAR` uzbraja zdarzenie od nowa przy każdym nowym zapisie.
  - W każdej rundzie wykonuje 591, 601, 304 i 650.
  - Na fd 1 (FIFO do sterownika) wypisuje linie `ok   <nazwa>`/`FAIL <nazwa>`, a potem
    `round <k> blocked` tuż przed kolejnym `kevent`.
  - Numer 304 definiuje jako `ENOSYS_PROBE_KLDLOAD`, żeby `contracts.py check` pilnował, że nigdy
    nie stanie się żywy bez przeniesienia sondy (mechanizm z `op-5xv.2`).
- **`tests/orbis/images/parallel_native.c`** (program FreeBSD): ten sam freestanding styl co
  obrazy (własne `_start`, surowe `syscall`, bez libc), ale zwykły ELF FreeBSD (`EI_OSABI` =
  FreeBSD, bez `e_type` Sony). `build.py` dostaje regułę `build_native` (ten sam clang i lld,
  bez `make_sce`).
  - Czyta tokeny `read`-em z fd 0.
  - Ustawia `SIG_IGN` dla `SIGSYS` przez `sigaction`.
  - W każdej rundzie wykonuje 591, 601, 304 i 650 oraz wypisuje linie w tym samym formacie.
  - Alternatywa to build w sysroot świata z `build.sh` (z libc). Odrzucam ją: zależność od
    obiektów świata dla jednego pliku, a obrazy Sony i tak są freestanding.
- **`tests/orbis/parallel.sh`** (sterownik, natywny `/bin/sh`, kopiowany do obrazu):
  - Tworzy cztery FIFO i startuje oba procesy w tle (P4a dla procesu Orbis).
  - Dla każdej z R rund (R = 3): zapisuje token do obu FIFO wejściowych i czyta z FIFO
    wyjściowych aż do `round <k> blocked` od obu.
  - Potem w pętli z limitem iteracji czeka, aż `ps -o pid,emul,wchan` pokaże oba procesy
    zablokowane (`kqread` i `piperd`). Wypisuje migawkę i linię `parallel: both blocked in
    round <k>`.
  - Na koniec: `kill -TERM` procesu Orbis (zablokowanego w `kevent`), `wait` na oba, statusy
    wyjścia, `vmstat -m` przed i po.

### Bez zależności od czasu

- Każdy krok czeka na zdarzenie: otwarcie FIFO blokuje do drugiej strony, odczyt linii blokuje do
  zapisu, a `kevent`/`read` blokują do tokenu.
- Jedyna pętla to „poczekaj, aż `ps` pokaże oba procesy w `wchan`”. Jej wynik nie zależy od
  tempa, bo każdy proces wypisuje `blocked` tuż przed wejściem w syscall, w którym zostaje do
  następnego tokenu. Limit to tylko bezpiecznik przed zawieszeniem i przy przekroczeniu daje
  FAIL z migawką.
- Bez `sleep` jako synchronizacji.

### `run.py` i kotwice

- Nowy krok `r.sh("./parallel.sh; echo rc=$?")`:
  - `r.image("tests/orbis/images/parallel_orbis.c", o)`, `r.image("tests/orbis/images/
    parallel_native.c", o)`; linie sterownika rozróżnia prefiks procesu, jak w rundzie 2
    `op-5xv.3`;
  - sprawdzenia `run.py`: „parallel: both ABIs blocked in their own syscall at once (3 rounds)”,
    „parallel: an Orbis child of a FreeBSD shell, killed by SIGTERM, reported to its parent and
    its table freed”.
- DTrace: do skryptu `DTRACE` dochodzi para sond z `timestamp` dla `execname` `parallel_orbis`
  i `parallel_native`. Sprawdzenie: w każdej rundzie oba procesy mają wpis, a kolejność rund się
  przeplata.
- **Kotwice rekordów:** 591 i 601 dostają kotwice do sprawdzeń z `parallel_orbis.c` („591 with
  an unknown handle fails ESRCH while a FreeBSD process gets setcred's EINVAL”). Obecne kotwice na
  poziomie pliku zostają tam, gdzie są.

## 3. Luki w kernelu i kontraktach, które test ujawnia

- **G1, `fork` a `p_emuldata` (READ):**
  - FreeBSD przy `fork` kopiuje pola `struct proc` od `p_startcopy` do `p_endcopy` i zeruje od
    `p_startzero` do `p_endzero` (`kern_fork.c:443–449`). `p_emuldata` leży poza obydwoma
    zakresami (`sys/proc.h`). Kod `sys/compat/sce` nie ma obsługi `fork`: `grep` nie znajduje
    `process_fork` ani zapisu `p_emuldata` poza `sce_proc_get`/`sce_proc_free`.
  - **Skutek:** potomek procesu Orbis dostaje `p_sysent` Orbis (skopiowane), ale tablicę dynlib
    pustą (`p_emuldata` NULL z nowej struktury; ASSUMED, że zawsze NULL, bo każdy właściciel
    zeruje ją przy wyjściu). Moduły są zmapowane w skopiowanej przestrzeni adresowej, ale 592
    pokaże 0, a 591 da `ESRCH`.
  - Dziś to nieosiągalne, bo `fork` jest `missing`. Rozdział 03 już mówi, że „`fork`, `vfork` i
    `rfork` muszą obsłużyć dane personality procesu (`p_emuldata`)”.
  - **Propozycja:** handler `EVENTHANDLER(process_fork)` w `sce` (rejestrowany przy ładowaniu
    modułu, działa tylko dla `p1->p_sysent == sce_exec_sysvec`). Kopiuje tablicę (obiekty z
    licznikami odwołań, te same adresy), a dla `RFMEM` (wspólna przestrzeń) decyzja osobno.
    Jeden mechanizm FreeBSD zamiast trzech adapterów (2, 66, 251), zgodnie z ADR-010. Do decyzji
    (D2), bez zmiany kodu w tym zadaniu.
- **G2, rekordy dla P4b i P6b:** 2 `fork`, 59 `execve` i 7 `wait4` (oraz 20 `getpid` dla
  czytelności testu) muszą stać się żywe, każdy z testem.
  - Klasa S06 to `freebsd`. Dla 2 po G1 zostaje `freebsd`, bo handler działa niezależnie od
    numeru.
  - `execve` z procesu Orbis do programu FreeBSD: `orbis_onexec_old` zwalnia tablicę, a natywny
    aktywator ELF ustawia natywny `sysentvec` (READ). Do sprawdzenia testem P5.
- **G3, sygnały z handlerem w procesie Orbis:** poza M1. 416 `sigaction` jest `missing`, a ramka
  sygnału Sony (`mcontext`) to S06 `undecided`. W M1 sprawdzamy tylko akcje domyślne (P6a).
- **Brak luki w P1–P3, P4a, P5 (wyjście) i P6a** według kodu (READ) i pomiarów (MEASURED,
  punkt 0). Test to potwierdzi albo pokaże błąd; błędu kernela nie poprawiam bez zgody.

## 4. `tools/check.sh` i czas

- **Bez nowego kroku:** test to jedno wywołanie w `tests/orbis/run.py` (krok `orbis`), plus dwa
  obrazy w `build.py` i skrypt w `IMAGE_EXTRA`.
- **Czas (ASSUMED, zmierzę przy implementacji):** start procesu w TCG to ułamek sekundy, 3 rundy
  po 4 syscalle na proces i jedna migawka `ps` na rundę dają kilka sekund. Krok `orbis` trwa dziś
  około 145–150 s (MEASURED w ostatnich trzech przebiegach), więc dodatek jest mały.
- **P4b i P6b** (po G1 i G2) dochodzą tym samym sterownikiem jako drugi scenariusz, gdy rekordy
  staną się żywe.

## 5. Plan i decyzje

- **Faza A (to zadanie, bez zmian w kernelu):**
  - P1, P2, P3, P4a, P5 (wyjście, zabicie, `exec` FreeBSD→Sony) i P6a;
  - dwa programy, sterownik, sprawdzenia i kotwice 591/601;
  - sonda `ENOSYS_PROBE_KLDLOAD` 304.
- **Faza B (po decyzjach):**
  - G1 (handler `process_fork`);
  - G2 (rekordy 2, 59, 7, 20 żywe z testami);
  - P4b, P5 dla `fork` i `exec` z Orbis, P6b.
- **Decyzje:**
  - **D1:** czy DoD „procesy obu ABI działają jednocześnie” zamyka faza A (dwa ABI w jednym
    kernelu naraz, każde z własną semantyką, oraz rodzic FreeBSD z potomkiem Orbis), a P4b i P6b
    idą do osobnego beada z G1 i G2.
  - **D2:** G1 przez `EVENTHANDLER(process_fork)` w `sce` (kopia tablicy) albo przez adaptery
    2/66/251; zachowanie dla `rfork(RFMEM)`.
  - **D3:** natywny program jako freestanding ELF FreeBSD (propozycja) czy build w sysroot
    świata.
  - **D4:** 304 `kldload` jako sonda `ENOSYS` (zgodne z polityką `op-5xv.8`: nigdy dla Sony) czy
    inny numer.

## 6. Decyzje i implementacja fazy A

### Decyzje

- **D1:** faza A (P1, P2, P3, P4a, P5 dla wyjścia i zabicia, P6a) zamyka punkt DoD M1. P4b, P6b,
  G1 i G2 przechodzą do **`op-s98.9`** (M2): kopia tablicy przy `fork` to sprawa dynlib.
- **D2 (zapis dla `op-s98.9`, nie implementowane tu):**
  - G1 przez `EVENTHANDLER(process_fork)` w `sce`, mechanizm FreeBSD (ADR-010), jedno miejsce
    zamiast trzech adapterów.
  - `rfork(RFMEM)` z procesu Orbis jest odrzucane nazwanym błędem, dopóki orbdata nie pokaże
    biblioteki Sony, która go używa.
- **D3:** program FreeBSD jako freestanding ELF FreeBSD, z tą samą regułą clang/lld.
- **D4:** sonda 304. S06 klasyfikuje 304 jako `freebsd` (`kldload`, rekord `missing`; READ
  `contracts/orbis/syscalls.toml`), czyli wywołanie uprzywilejowane, którego `op-5xv.8` nie daje
  procesom Sony. Warunek zgody spełniony.

### Co zrobiono

- **`tests/orbis/images/parallel_orbis.c`** (obraz Sony): kqueue i `EVFILT_READ`|`EV_CLEAR` na
  fd 0. Po każdym tokenie wykonuje 591 (nieznany uchwyt), 601 op 7, 304 i 650 i sprawdza wynik.
  Definiuje `ENOSYS_PROBE_KLDLOAD 304`, więc `contracts.py check` odrzuci żywy rekord 304.
- **`tests/orbis/images/parallel_native.c`** i **`images/native_crt.S`** (program FreeBSD):
  `sigaction(SIGSYS, SIG_IGN)`, `read` tokenu, potem 591 `setcred(0, NULL, 0)`, 601
  `pdwait(-1, NULL, WEXITED)`, 304 `kldload("")` i 650.
- **`tests/orbis/build.py` `build_native`:** te same flagi clang co obrazy, lld `-static
  -nostdlib -e _start` z domyślnym układem. Sprawdza, że wynik to `ET_EXEC` z `EI_OSABI` =
  FreeBSD (9), bo po tym `imgact_elf` rozpoznaje markę; nie zakładamy tego z samej trójki
  docelowej.
- **`tests/orbis/parallel.sh`** (sterownik, `/bin/sh` w gościu):
  - cztery FIFO;
  - 3 rundy plus migawka końcowa;
  - w każdej rundzie odpytywanie `ps -o pid= -o wchan=`, aż proces Orbis jest w `kqread`, a
    proces FreeBSD w `piperd`; potem migawka `ps -o pid,emul,stat,wchan,comm`;
  - limit 200 odpytań co 0,05 s (10 s) jest tylko bezpiecznikiem. Po jego przekroczeniu sterownik
    wypisuje `parallel: FAIL …` z migawką `ps` i kończy się kodem 1;
  - na końcu `SIGTERM` do procesu Orbis, EOF do procesu FreeBSD, oba statusy i `sce_dynlib`
    InUse przed startem, w trakcie i po.
- **`tests/orbis/run.py`:**
  - krok `parallel.sh`; linie `orbis: ok …` i `native: ok …` zbiera `r.image` z tagiem;
  - sprawdzenia: oba procesy zablokowane jednocześnie w każdej rundzie; `emul` obok siebie;
    potomek Orbis powłoki FreeBSD zabity `SIGTERM`, zgłoszony rodzicowi, tablica zwolniona;
    linia `unknown syscall 304` z `parallel_orbis`;
  - DTrace: tylko „oba dostawcy zadziałali dla obu procesów” (`syscall:orbis` z `dynlib_dlsym` w
    `parallel_orbis`, `syscall:freebsd` z `setcred` w `parallel_native`). Bez twierdzenia o
    kolejności, bo ta zależy od czasu.
- **Kotwice:** 591 → „parallel: 591 is dynlib_dlsym: an unknown handle fails ESRCH”, 601 →
  „parallel: 601 is mdbg_service: op 7 prints a line”, oba w `parallel_orbis.c`.

### Wartości: skąd pochodzą

| Wywołanie (proces FreeBSD) | Wartość | Źródło |
|---|---|---|
| 591 `setcred(0, NULL, 0)` | `EINVAL` | READ (`size != sizeof(wcred)`); potwierdzone w pierwszym przebiegu |
| 601 `pdwait(-1, NULL, WEXITED)` | `EBADF` | READ (`wait6_checkopt`, potem `fget_procdesc`). Uwaga: projekt podawał `pdwait(-1, …)` bez opcji; MEASURED w pierwszym przebiegu: opcje 0 dają błąd inny niż `EBADF`, bo `wait6_checkopt` odrzuca je jako `EINVAL`, zanim sprawdzi deskryptor. Test używa więc `WEXITED` |
| 304 `kldload("")` | `ENOENT` (2) | **pierwszy przebieg** (MEASURED: `native: kldload("") errno 2`), od tej pory sprawdzane dokładnie |
| 650 | `ENOSYS` przy zignorowanym `SIGSYS` | READ (`nosys`, `kern.signosys` = 1 MEASURED) |

| Wywołanie (proces Orbis) | Wartość | Źródło |
|---|---|---|
| 591 z uchwytem 0x7fff | `ESRCH` | READ (`sys_dynlib_dlsym`) |
| 601 op 7 | 0 i linia w klogu | READ i MEASURED (linia `[pid parallel_orbis] <118>parallel: …` w konsoli) |
| 304, 650 | `ENOSYS`, bez sygnału | READ (`orbis_nosys`, bez `SV_SIGSYS`) |
| `wchan` w oczekiwaniu | `kqread` (Orbis), `piperd` (FreeBSD) | MEASURED w pierwszym przebiegu (migawka `ps`) |

### Wyniki (MEASURED)

- Migawki z przebiegu: w każdej z 4 rund `parallel_orbis` (`Orbis ELF64`, `S+`, `kqread`) i
  `parallel_native` (`FreeBSD ELF64`, `S+`, `piperd`) są jednocześnie zablokowane.
- `orbis status 143` (`SIGTERM`); `sce_dynlib in use: before 0, while running 2, after 0`.
- DTrace w jednym przebiegu: `parallel_orbis` ma `dynlib_dlsym`, `orbis_mdbg_service`, `#304`,
  `#650`, `orbis_kevent`, `kqueue` i `write`; `parallel_native` ma `setcred`, `pdwait`,
  `kldload`, `read`, `sigaction`, `write` i `_exit`.
- **Pierwsze dwa przebiegi pokazały dwa błędy testu, nie kernela:**
  - `ps -o pid=,wchan=` daje kolumnę `pid` z nagłówkiem `,wchan=`, więc odpytywanie nic nie
    widziało i bezpiecznik zadziałał z migawką, zgodnie z projektem;
  - `pdwait` z opcjami 0 (wyżej).

- **Dwa pełne przebiegi `tools/check.sh` po poprawkach** (stabilność):
  - PASS w 316 s i 299 s;
  - `run.py` 62/62 w obu, w tym 5 nowych sprawdzeń `parallel` i kotwice 4 żywych rekordów
    (363, 608, 591, 601);
  - w obu takie same statusy i liczniki: `orbis status 143`, `native status 0`, `sce_dynlib`
    0 → 2 → 0.
- **Koszt czasu:**
  - sam `parallel.sh` trwał 2 s w obu przebiegach (`parallel-seconds=2`);
  - krok `orbis` trwał 157 s i 142 s, czyli w zakresie wcześniejszych 142–150 s;
  - różnica ginie w rozrzucie TCG.

### Przegląd, runda 1: poprawki

- **Każde oczekiwanie ma limit:**
  - linia od procesu: `read -t 10`;
  - odpytywanie `ps`: 200 × 0,05 s, jak dotąd;
  - cały przebieg: strażnik `SIGALRM` po 60 s, który obejmuje też otwarcia FIFO i końcowe
    `wait`.
- **Błędy i sygnały:** `SIGPIPE` (proces zamknął swoje FIFO przed zapisem tokenu), `SIGINT`,
  `SIGTERM` i każde wcześniejsze zakończenie (`EXIT`) prowadzą do jednej ścieżki. Wypisuje ona
  `parallel: FAIL <powód>` i migawkę `ps`, zabija oba procesy, usuwa katalog FIFO i kończy kodem
  1. Tak samo kończą się błędne statusy na końcu.
- **Wymuszony przestój (MEASURED, ręcznie w VM, nie w `run.py`):**
  - `PARALLEL_STALL=2` każe `parallel_orbis` pominąć linię rundy 2 (`--stall 2`);
  - wynik: `parallel: FAIL no line from fd 5 for 10 s, waiting for 'orbis: round 2 blocked'` z
    migawką, kod 1 po 11 s;
  - potem `pgrep` nie znajduje procesów `parallel_`, katalog `/tmp/parallel.*` zniknął,
    `sce_dynlib` InUse 0;
  - zwykły przebieg w tej samej sesji: kod 0.
  - Ścieżka `SIGPIPE` nie była wymuszona w VM; prowadzi do tej samej funkcji `fail`.
- **601:** nowe sprawdzenie `run.py` „parallel: 601 in the Orbis process prints its klog line
  (mdbg_service)” szuka w konsoli linii `[<pid> parallel_orbis] <118>parallel: 601 is
  mdbg_service in the Orbis process` z pidem, który wypisuje sterownik. Kotwica rekordu 601
  wskazuje to sprawdzenie.
- **DTrace:** sterownik wypisuje `parallel: pids orbis <pid> native <pid>`. Sprawdzenie żąda
  dokładnie `DT par orbis <pid> dynlib_dlsym` i `DT par native <pid> setcred` dla tych pidów.
- **`build_native`:** sprawdza magię, `EI_CLASS` 64-bit, `EI_DATA` little-endian, `EI_OSABI`
  FreeBSD i pełne `e_type` = `ET_EXEC` (2 bajty).
- **Kotwica 591:** wskazuje sprawdzenie udanego rozwiązania symbolu w `dynlib/main.c`, czyli
  „591 dlsym by NID text”. Sprawdzenie `ESRCH` w `parallel_orbis.c` zostaje jako dodatkowe.
- **Bramki (MEASURED):**
  - `unittest -W error` OK;
  - `contracts.py check` ok;
  - dwa pełne `tools/check.sh`: PASS w 318 s i 305 s, `run.py` 63/63 w obu, krok `orbis` 153 s
    i 149 s, `parallel.sh` 1–2 s.

### Weryfikacja, runda 3

- **`cat <&6` zastąpione ograniczoną pętlą `read -t`.** `sh` wykonuje pułapkę `SIGALRM` tylko
  między poleceniami, a nie podczas zewnętrznego polecenia na pierwszym planie, więc `cat` mógł
  wstrzymać strażnika. Wybrałem pętlę, nie `set -T`, żeby nie zmieniać obsługi pułapek w reszcie
  skryptu.
- **Przekroczenie czasu `read -t` a termin całego przebiegu:** oba kończą `read` kodem 128+n.
  `timed_out` porównuje zegar z początkiem przebiegu i zgłasza „deadline”, gdy minął.
- **Strażnik:** nie trzyma deskryptorów sterownika (`exec </dev/null >/dev/null 2>&1` w
  podpowłoce), a `cleanup` zabija też jego `sleep` (`pkill -P`). Wcześniej osierocony `sleep`
  trzymał otwartą rurę wywołującego i potok czekał 60 s.
- **Drugie pokrętło, ręczne:** `PARALLEL_NATIVE_IGNORE_EOF=1` (`--ignore-eof`). Przy EOF
  `parallel_native` pisze `native: ignoring EOF` na stderr i śpi godzinę z otwartym wyjściem.
- **Znalezisko przy tym (MEASURED, błąd testów, nie kernela):**
  - Pokrętło działało niedeterministycznie (1 z 4 przebiegów). Przyczyna: oba crt testów
    (`images/sce_crt.S` sprzed tego zadania i nowy `images/native_crt.S`) przekazywały do `main`
    `rsp` jako adres `argc`.
  - READ `sys/amd64/amd64/exec_machdep.c:443–444`: `exec_setregs` ustawia `rdi` = adres `argc`,
    a `rsp` = `((stack - 8) & ~0xF) + 8`, czyli `argc` albo 8 bajtów pod nim, zależnie od
    wyrównania napisów argumentów i środowiska.
  - Oba crt przekazują teraz `rdi` bez zmian. `pages.c` (jedyny wcześniejszy użytkownik
    argumentu `main`, czyta auxv) dalej przechodzi; przypadek `rsp` ≠ adres `argc` nie
    trafiał się w jego wywołaniu.
- **Wymuszone awarie (MEASURED, ręcznie w VM, po 3 razy, deterministycznie):**
  - `PARALLEL_STALL=2`: `parallel: FAIL no line for 10 s, waiting for 'orbis: round 2 blocked'
    on fd 5` z migawką, kod 1 po 10–11 s;
  - `PARALLEL_NATIVE_IGNORE_EOF=1`: `native: ignoring EOF`, potem `parallel: FAIL no line for
    10 s, waiting for native to close its output after EOF on its input` z migawką
    (`parallel_native` w `nanslp`), kod 1 po 11 s;
  - po każdej awarii brak procesów `parallel_` i katalogu `/tmp/parallel.*`, `sce_dynlib`
    InUse 0;
  - zwykły przebieg w tej samej sesji: kod 0.
- **Pełny `tools/check.sh`:** PASS w 308 s, `run.py` 63/63 (w tym `S07 pages`).
- **`unittest -W error`:** OK. **`contracts.py check`:** ok.
