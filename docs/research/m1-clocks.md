# M1: identyfikatory zegarów Sony (232/234/235, `op-5xv.7`) — projekt

Stan: **zaakceptowany i zaimplementowany** (wynik `m1_clocks`, decyzje i implementacja w punkcie 7).
Oznaczenia: **MEASURED** (zmierzone), **READ** (przeczytane w źródle), **ASSUMED** (założone). Dane:
`tests/experiments/s06_edge.expected` (PS4 11.00, 2026-10-19, proces gospodarza `ScePartyDaemon`
z podniesionymi uprawnieniami, `docs/research/console-2026-10-19.md`), orbdata `f35563c` (tylko
odczyt przez git), FreeBSD `03d26200a599` (`sys/sys/_clock_id.h`, `sys/kern/kern_time.c`).

## 0. Stan dzisiejszy (MEASURED)

- 232 `clock_gettime`, 234 `clock_getres` i 235 `ktimer_create` to rekordy `adapter`, `missing`.
  Proces Sony dostaje dziś na nich `ENOSYS`.
- Pod pinem FreeBSD: 232 `clock_gettime`, 234 `clock_getres`, 235 `ktimer_create`, wszystkie
  `STD`. `clock_nanosleep` to 244 i nie ma rekordu: S06 go nie klasyfikuje i orbdata go nie
  osiąga.
- **Kto osiąga 232/234/235 (orbdata, eksporty libkernel):**
  - 232: `clock_gettime`, `sceKernelClockGettime`, `sceKernelGetProcessTime`;
  - 234: `clock_getres`, `sceKernelClockGetres`;
  - 235: `ktimer_create`.
- **Identyfikatory przekazywane przez wołających** (`core.json`, `call_constants` argumentu 0,
  miejsca wołań w innych obrazach):

  | id | Kto przekazuje (MEASURED) |
  |---|---|
  | 0 | `clock_gettime`: `libScePigletv2VSH`, `libScePsmUtil`; `sceKernelClockGettime`: `libSceRtc`, `libSceCustomMusicCore`, `libSceVrTracker` |
  | 4 | `clock_gettime`: `libSceJsc`, `libSceOrbisCompat`; `sceKernelClockGettime`: `libSceCustomMusicCore`, `libSceFios2`, `libSceHttp` i inne |
  | 12 | `clock_gettime`: `libSceNKWebKit` |
  | 13 | `clock_gettime`: `libSceLibcInternal`, `libc` |
  | 14 | `clock_gettime`: `libSceNKWebKit` |
  | **15** | `clock_gettime` z **wnętrza libkernel**, z funkcji `sceKernelGetProcessTime` (0x14d50) |
  | **16, 17, 18, 19** | `clock_gettime`: po jednej funkcji `libSceRtc` (0x640, 0x7a0, 0x880, 0x6f0) |
  | 1–3, 5–11, 20 | nikt w zmierzonych obrazach |

  Dla 234 i 235 orbdata nie ma stałych identyfikatora.

## 1. Znaczenie identyfikatorów i kolizje z FreeBSD `stable/15`

Wartości z `s06_edge` w jednej sesji. Czas od startu (`id 4`) to około 364 s, czas ścienny
1792411091 s.

| id | PS4 (MEASURED) | Odczyt | FreeBSD `stable/15` (READ `_clock_id.h`) | Kolizja |
|---|---|---|---|---|
| 0, 9, 10 | 1792411091 s | czas ścienny | `REALTIME`, `REALTIME_PRECISE`, `REALTIME_FAST` | nie |
| 1 | 0,067 s | CPU w trybie użytkownika | `VIRTUAL` | nie |
| 2 | 3,32 s | CPU łącznie | `PROF` | nie |
| 3, 6 | `EINVAL` | brak zegara | brak (`EINVAL`) | nie |
| 4, 5, 7, 8, 11, 12 | ~364 s | czas od startu systemu | `MONOTONIC`, `UPTIME`, `UPTIME_PRECISE`, `UPTIME_FAST`, `MONOTONIC_PRECISE`, `MONOTONIC_FAST` | nie |
| 13 | 1792411091 s, nsec 0 | sekundy czasu ściennego | `SECOND` | nie |
| 14 | 0,33 s | CPU wątku | `THREAD_CPUTIME_ID` | nie |
| **15** | **342,8 s** | ≈ id 4 minus 21,6 s: **czas od startu procesu**, nie czas CPU (ten jest ≤ 3,32 s, id 2). Nazwa `sceKernelGetProcessTime` (READ) się zgadza; dokładna definicja ASSUMED | `PROCESS_CPUTIME_ID` (czas CPU procesu) | **tak** |
| **16–19** | **`EIO`** | zegary Sony używane przez `libSceRtc`; `EIO` w procesie gospodarza, znaczenie nieznane | 16 = `TAI` (czas ścienny + TAI), 17–19 brak (`EINVAL`) | **tak** (16 działa we FreeBSD, 17–19 inny błąd) |
| **20** | **367,1 s** | rośnie jak zegar od startu, ale o 2,7 s przed id 4 w tej samej serii; offset czy upływ czasu między odczytami, nie wiadomo | brak (`EINVAL`) | **tak** |

`clock_getres` (MEASURED): 13 → 1 s; 14 → 1000 ns; 15–20 → `EINVAL`; 0–12 niezmierzone.

- FreeBSD (READ `kern_clock_getres`): 13 → 1 s, zgodne.
- 14 → `1e9 / cpu_tickrate() + 1` ns, czyli nanosekundy. **PS4 podaje 1000 ns**, co pasuje też do
  wartości `clock_gettime` 1, 2 i 14 na PS4, wszystkie wielokrotności 1000 ns.
- 15 → wartość we FreeBSD, `EINVAL` na PS4.
- 16 → wartość we FreeBSD (`TAI`), `EINVAL` na PS4.
- **orbsdk** (`abi/orbis_abi.h`, `[KERNEL]`) potwierdza 0, 1, 2 i 4 (`REALTIME`, `VIRTUAL`,
  `PROF`, `MONOTONIC`) i to, że 4 jest monotoniczny.

## 2. Adapter 232 i 234 (235 osobno, punkt 3)

**232 `clock_gettime(id, tp)`** (`orbis_clock_gettime`):

| id | Co robi adapter | Podstawa |
|---|---|---|
| 0–2, 4, 5, 7–14 | `kern_clock_gettime` FreeBSD bez zmian | wartości PS4 zgodne z semantyką FreeBSD (MEASURED) |
| 3, 6 | `EINVAL` (FreeBSD daje to samo) | MEASURED, PS4 `EINVAL` |
| 15 | czas od startu procesu: `nanouptime()` minus `p_stats->p_start` (READ: `microuptime` przy `fork`, `kern_fork.c:790`) | wartość PS4 (MEASURED), znaczenie ASSUMED; eksperyment, punkt 5 |
| 16–19 | `EIO` i linia `sce: … unsupported clock_gettime: id N` | MEASURED, PS4 `EIO` (w procesie gospodarza; dla zwykłej gry ASSUMED) |
| 20 | `EINVAL` i linia diagnostyczna | znaczenie nieznane, nikt go nie przekazuje; nie zgadujemy (rozdział 03: „nie udajemy”) |
| ujemne i > 20 | `EINVAL` | FreeBSD przyjmuje ujemne id jako zegary CPU (`CPUCLOCK`); Sony nie ma 247 `clock_getcpuclockid2` w tablicy, więc takiego id nie zdobędzie; zachowanie PS4 nieznane (eksperyment: -2, 21–24) |

**234 `clock_getres(id, tp)`** (`orbis_clock_getres`):

| id | Co robi adapter | Podstawa |
|---|---|---|
| 13 | `kern_clock_getres` (1 s) | MEASURED, zgodne |
| 14 | `{0, 1000}` | MEASURED, PS4 1000 ns (FreeBSD daje nanosekundy) |
| 0–2, 4, 5, 7–12 | `kern_clock_getres` FreeBSD | ASSUMED, do czasu eksperymentu (`getres` 0–12) |
| 3, 6, 15–20 i reszta | `EINVAL` | MEASURED dla 15–20; dla 3 i 6 jak `clock_gettime` (ASSUMED) |

- **Rekordy:** 232 i 234 stają się `partial` (adapter z niepełną wiedzą o 20 i 0–12), każdy z
  kotwicą do sprawdzenia w gościu. Klasa `adapter` i `overrides_freebsd` z powodem
  („identyfikatory zegarów Sony”).
- **Kod:** nowe `kernel/sys/compat/sce/sce_clock.c` (dwa handlery i jedna tablica id); prototypy
  w kontrakcie.

## 3. 235 `ktimer_create` i `sigevent`

- `ktimer_create(clock_id, evp, timerid)` wymaga dwóch rzeczy, których nie znamy:
  - które id zegara przyjmuje PS4;
  - układu `sigevent` Sony. D5 z `op-5xv.3`: czeka na eksperyment albo jawne ASSUMED.
- **Decyzja proponowana:**
  - 235 zostaje `missing` (`ENOSYS`) w M1.
  - Eksperyment konsolowy (punkt 5) sprawdza przyjmowane id z `evp` = NULL. Bez `sigevent` to
    bezpieczne: timer powstaje bez zdarzenia, nie jest uzbrajany i od razu się go usuwa.
  - Układ `sigevent` wymaga osobnego eksperymentu: rozmiaru i pola, które kernel czyta. Razem z
    235 i 236–239 (`ktimer_*`, dziś `missing`) idzie do nowego beada w M2, bo M1 zamyka się na tym
    zadaniu.
- 236–239 nie mają identyfikatora zegara w argumentach, więc nie dotyczy ich ta tablica.

## 4. Testy w gościu

Obraz `tests/orbis/images/clocks.c` z kotwicami rekordów 232 i 234.

- **Asercje z wartości PS4 (MEASURED):**
  - id 0, 9 i 10 dają czas ścienny (sekundy > 1,7·10⁹);
  - id 13 ma nsec = 0, a sekundy równe id 0 ±1;
  - id 4 nie maleje między dwoma odczytami;
  - id 3 i 6 dają `EINVAL`, 16–19 `EIO`;
  - `getres` 13 = {1, 0}, 14 = {0, 1000}, 15–20 `EINVAL`.
- **Asercje z założeń (ASSUMED, opisane w nazwie sprawdzenia):**
  - id 15: 0 ≤ id 15 ≤ id 4 i nie maleje; proces testowy startuje ułamek sekundy przed odczytem,
    więc id 15 jest mały;
  - id 20 i id > 20 oraz ujemne: `EINVAL`.
- **Natywnie bez zmian:** proces FreeBSD dalej dostaje `PROCESS_CPUTIME_ID` dla 15 i `TAI` dla
  16. Sprawdzenie w `parallel_native` (dwie linie) pokazuje, że adapter nie wycieka do natywnego
  ABI.
- Linie diagnostyczne `unsupported clock_gettime: id 16` i `… id 20` w `dmesg` po pidzie.

## 5. Eksperyment konsolowy (napisany teraz: `tests/experiments/m1_clocks.c`)

- **`clock_getres` dla id 0–12:** tylko odczyt.
- **Trzy rundy odczytów id 4, 15, 20, 4:** czy 15 i 20 to zegary monotoniczne ze stałym
  przesunięciem względem 4 (różnice w każdej rundzie). Rozstrzyga ASSUMED dla 15 i 20.
- **`clock_gettime` dla 16–19 ponownie** (czy `EIO` jest stałe) oraz dla 21–24 i -2.
- **`ktimer_create(id, NULL, &t)` dla id 0, 4, 13, 15, 16 i 20:** każdy utworzony timer jest od
  razu usuwany (`ktimer_delete`, 236). Nic nie jest uzbrajane.
- Buduje się regułami payloadu (MEASURED: ELF 11392 B), bez tabeli `ps4-abi`. Uruchamia właściciel;
  portów konsoli nie dotykam.

## 6. Decyzje

- **D1:** mapowanie z punktu 2, w tym `EIO` dla 16–19 (jak PS4 w procesie gospodarza) i `EINVAL`
  dla 20 do czasu eksperymentu.
- **D2:** id 15 jako czas od startu procesu (`p_start`), ASSUMED do czasu eksperymentu, czy
  `EINVAL` do czasu pomiaru. Uwaga: libkernel woła 15 w `sceKernelGetProcessTime`, więc `EINVAL`
  zepsuje ten eksport.
- **D3:** `getres` 14 = 1000 ns (PS4) zamiast wartości FreeBSD.
- **D4:** 235 (i 236–239 oraz `sigevent`) zostaje `missing` i idzie do nowego beada w M2.
- **D5:** 232 i 234 jako `partial` z kotwicami do `clocks.c`.

## 7. Wynik `m1_clocks`, decyzje i implementacja

### Wynik konsoli (MEASURED, PS4 11.00, 2026-10-19, `tests/experiments/m1_clocks.expected`)

Proces gospodarza: `SceSpZeroConf` (pid 71), uruchomiony ponownie wcześniej w sesji. W `s06_edge`
był to `ScePartyDaemon`. Oba mają uprawnienia podniesione przez GoldHEN.

- **id 15:** id 4 − id 15 = 750,947851 s we wszystkich trzech rundach, ze stałością lepszą niż
  1 µs (750,947850927; …847; …851088). 15 rośnie więc tak samo jak 4, ze stałym przesunięciem.
  W `s06_edge` przesunięcie wynosiło ~21,6 s w innym procesie gospodarza.
  - To potwierdza „czas od startu procesu”, zmierzone w dwóch procesach (już nie ASSUMED).
  - **Założone zostaje tylko zdarzenie startu:** `fork` czy `exec`.
- **id 20:** id 20 − id 4 = 2,613136 / 2,613118 / 2,613112 s (`s06_edge`: ~2,7 s, odczyty
  kolejne), a nanosekundy są pełnymi mikrosekundami.
  - To zegar podobny do czasu od startu, z przesunięciem i rozdzielczością 1 µs.
  - Pochodzenie przesunięcia jest nieznane.
- **`getres`:** 0, 4, 5 i 7–12 dają 81 ns; 1 i 2 dają 1 ms; 3 i 6 `EINVAL`. Razem z `s06_edge`:
  13 = 1 s, 14 = 1000 ns, 15–20 `EINVAL`.
- **`clock_gettime`:** 16–19 ponownie `EIO` (drugi proces gospodarza); 21–24 i -2 `EINVAL`.
- **`ktimer_create(id, NULL, &t)`** przyjmuje tylko 0 i 4. Dla 13, 15, 16 i 20 daje `EINVAL`.

### Decyzje

- **D1:** mapowanie z punktu 2. 16–19 dają `EIO` (zmierzone w dwóch procesach gospodarza). 20
  zostaje `EINVAL`: orbdata nie pokazuje żadnego wołającego, więc nie emulujemy zegara, którego
  przesunięcia nie umiemy wyjaśnić. Pomiar zostaje zapisany wyżej.
- **D2:** id 15 = `nanouptime()` minus początek procesu.
  - Zdarzenie startu to `p_stats->p_start` FreeBSD, czyli `microuptime()` przy `fork`
    (`kern_fork.c:790`, READ).
  - Proces Sony uruchomiony z powłoki dostaje więc czas od `fork`, który poprzedza jego `exec`.
    Czy PS4 liczy od `fork`, czy od `exec`, jest nadal ASSUMED.
- **D3:** `getres` odpowiada wartościami PS4, nie wartością FreeBSD liczoną z taktowania:
  - 81 ns dla 0, 4, 5 i 7–12;
  - 1 ms dla 1 i 2;
  - 1 s dla 13;
  - 1000 ns dla 14.
  - Wartość z konsoli jest kontraktem.
- **D4:** 235, 236–239 i `sigevent` przechodzą do beada w M2, który zakłada koordynator. Zmierzone
  przyjmowane id dla `ktimer_create` to 0 i 4.
- **D5:** 232 i 234 mają status `partial` i kotwice do `clocks.c`.

### Co zrobiono

- **`kernel/sys/compat/sce/sce_clock.c`** (w `SRCS` modułu):
  - `sys_orbis_clock_gettime`: ids 0–2, 4, 5 i 7–14 idą do `kern_clock_gettime`; 15 to czas od
    startu procesu; 16–19 dają `EIO`; reszta `EINVAL`. Każda odmowa daje linię
    `sce: … unsupported clock_gettime: id N: …`.
  - `sys_orbis_clock_getres`: NULL `tp` daje 0 przed sprawdzeniem id; dla niepustego `tp`
    tabela wartości PS4, reszta `EINVAL`.
- **Rekordy 232 i 234:** `adapter`, `partial`, `overrides_freebsd` z powodem, prototypy
  `orbis_clock_gettime`/`orbis_clock_getres` (te same typy co FreeBSD) i kotwice:
  - „232 clock_gettime: id 15 is the time since the process started (ASSUMED start event:
    fork)”;
  - „234 clock_getres: the PS4's resolutions (81 ns, 1 ms, 1 s, 1000 ns) and EINVAL for 15-20”.
- **`tests/orbis/images/clocks.c`**, 10 sprawdzeń:
  - zegar ścienny 0, 9 i 10;
  - 13 to pełne sekundy;
  - 4 nie maleje;
  - działają 1, 2, 5, 7, 8, 11, 12 i 14;
  - 15: 0 ≤ 15 ≤ 4, mały w świeżym procesie i w stałej odległości od 4 (±1 ms);
  - 3 i 6 dają `EINVAL`, 16–19 `EIO`, a 20–24 i -2 `EINVAL`;
  - pełna tabela `getres`;
  - `getres(20, NULL)` i `getres(0, NULL)` dają 0.
- **`parallel_native.c`:** sprawdzenie, że proces FreeBSD dostaje dla 16 i 18 odpowiedzi
  FreeBSD, a nie `EIO` Sony (18 to `EINVAL` we FreeBSD).
  - Pierwsza wersja zakładała, że 16 (`CLOCK_TAI`) działa natywnie. MEASURED w VM: nie działa,
    bo `sysclock_snap2bintime` zwraca błąd bez danych NTP (READ `kern_time.c`). Sprawdzenie
    twierdzi więc tylko „nie `EIO`”.
- **`tests/experiments/m1_clocks.expected`:** wynik z konsoli w formacie pozostałych plików.

### Przegląd, runda 1

- **Dziennik:** odmowy zegarów nie idą przez wspólny limit `sce_unsupported()` (10 linii/s dla
  wszystkich). Gra, której `libSceRtc` pyta o 16–19 w każdej klatce, zużyłaby ten limit i ukryła
  inne linie.
  - Wybór: jedna linia na id, wywołanie i proces. Bit dla id 0–30 w `sce_proc` procesu, osobne
    słowo dla `clock_gettime` i `clock_getres` (`clock_logged[2]`, `atomic_testandset_int`), bit
    31 wspólny dla każdego innego id.
  - `sce_proc` istnieje już dla każdego procesu Sony (tworzy go `imgact_sce`), więc to nie
    dodaje nowego stanu poza jednym słowem.
- **Sprawdzenie id 15 odporne na TCG:** odczyty 4, 15, 15, 4 dają zawsze `a − b ≤ d − c`, a
  różnica jest ograniczona luźno przez 50 ms.
- **Kolejność w `getres` (MEASURED, PS4 11.00, 2026-10-19, drugi przebieg):**
  `getres(20, NULL)` i `getres(0, NULL)` zwracają 0. PS4 sprawdza NULL `tp` przed id,
  jak FreeBSD. Adapter teraz zachowuje tę kolejność; dla niepustego `tp` błędne id nadal
  daje `EINVAL` i jedną linię przez `sce_clock_refused`. Wyniki są zapisane w
  `tests/experiments/m1_clocks.expected`, a oba przypadki sprawdza `tests/orbis/images/clocks.c`.
- **`clockid_t`:** adapter czyta tylko dolne 32 bity, jak natywny FreeBSD. Zachowanie PS4 dla
  górnych bitów nie jest zmierzone.
- **id 14:** ten sam rodzaj zegara (CPU wątku). FreeBSD daje wartości w nanosekundach, a PS4 w
  pełnych mikrosekundach (`s06_edge`). Adapter przepuszcza wartość FreeBSD; różnica w precyzji
  jest zapisana i świadoma.
- **`override_reason` 232/234:** „15 (process time), 16-19 EIO”.

### Bramki (MEASURED)

- `unittest -W error` OK; `contracts.py check` ok.
- Pełny `tools/check.sh` po rebase na `9b8975f`: PASS w 290 s, `run.py` 65/65. W tym `clocks
  image: every check passes`, sprawdzenie natywne i kotwice 7 żywych rekordów. W `dmesg`
  pojawiają się linie `unsupported clock_gettime` dla 3, 6 i 16–21.
- Po rundzie 1: `unittest -W error` OK, `contracts.py check` ok, pełny `tools/check.sh` PASS w
  294 s, `run.py` 65/65. W `dmesg` jest po jednej linii na odmówione id i wywołanie: 20 linii, w
  tym `getres` 3, 6 i 15–20 osobno od `gettime`.

