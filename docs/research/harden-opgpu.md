# Utwardzenie: transport opgpu i SPEC v1 (op-bmr.25)

Review linia po linii kodu z `main` @ `5647f99`. Data: 2026-10-18. Gałąź `harden/opgpu`.

Zakres:

- `kernel/sys/dev/virtio/opgpu/opgpu.c` (sterownik opgpu(4)) i jego moduł;
- `graphics/transport/vhost` (back end `opgpu-vhost`): `main.rs`, `mem.rs`, `virtq.rs`,
  `blk.rs`, `ping.rs`; nowy `proto.rs`;
- `graphics/protocol/SPEC.md`: przepisany jako v1;
- `tests/vhost/run_ping.py`, `tests/vhost/run_robust.py`;
- część opgpu w `tools/qemu`: `build-qemu-macos.sh`, `patches/vhost-user-kick-pipe.patch`,
  `patches/vhost-user-base-reconnect.patch`.

Reguły: ADR-010 (usuwać nieużywane) i reguły S11 z rozdziału 09.

## Wynik w skrócie

- **44 znaleziska** (31 z pierwszego przeglądu i 13 z drugiej, niezależnej recenzji, punkt 1a):
  23 bug (1 w runnerze testów), 9 ABI risk, 1 test gap, 2 styl, 2 kod tylko diagnostyczny,
  2 unsafe, 4 projekt, 1 nie dotyczy.
- **34 poprawione, 10 bez zmian:** 6 won't fix z uzasadnieniem, 3 przejrzane bez uwag, 1 nie
  dotyczy.
- **Testy (MEASURED):** `cargo test` 22/22; `cargo clippy --all-targets -- -D warnings` czysty
  (na `main` nie był). VM na własnym QEMU 11.1.2 (TCG): scenariusz `harden` w
  `run_robust.py` wszystkie sprawdzenia PASS; scenariusze `fds` i `shm` OK; `run_ping.py`
  patrz punkt 4.
- **SPEC v1:** SUBMIT z uporządkowaną listą CCB/DCB i `flip_token`; FLIP z `flip_mode` i indeksem
  −1; obszar etykiet `/dev/dce` w MAP; QUEUE_MAP/QUEUE_UNMAP i strona doorbell; LABEL z
  `int_sel`; 0x51 = SUBMIT_COMPLETE; dedup po `seq`; martwy transport. W kodzie: nagłówek v1,
  parsowanie i walidacja nowych wiadomości, stuby z odpowiedzią ERROR NOT_IMPLEMENTED.

## 1. Znaleziska

Numery linii z `main` @ `5647f99`. `K` to kernel, `R` to back end Rust, `T` to testy, `Q` to
`tools/qemu`.

| # | Plik:linia | Ciężar | Znalezisko | Poprawka |
|---|---|---|---|---|
| K1 | `opgpu.c:558–590`, `604–622` | bug | Sysctle siedzą w kontekście urządzenia, który FreeBSD zwalnia dopiero po powrocie z `detach`. `detach` niszczy `sc->run` i `sc->mtx` wcześniej. `kldunload` w trakcie `ping=300000` albo równoległy `sysctl` mógł wejść w handler na zniszczonych blokadach (READ: `sysctl_ctx_free` czeka na `oid_running`, ale dopiero po detach) | **poprawione**: własny `sysctl_ctx_list` w softc; `sysctl_ctx_free` na początku `detach` czeka na działające handlery i zwraca błąd (`EBUSY`), zanim cokolwiek zostanie zniszczone. Test: `harden` (kldunload w trakcie `ping=300000`, potem `kldload`) |
| K2 | `opgpu.c:221`, `574` | bug | `timeout_ms` to zwykły `SYSCTL_ADD_INT` RW: 0 albo wartość ujemna daje termin w przeszłości albo zawinięty `uint64_t`, czyli natychmiastowy timeout albo wieczne czekanie | **poprawione**: własny handler, zakres 1–60000, zapis pod `sc->run`. Test: `harden` (0, −5, 70000 odrzucone) |
| K3 | `opgpu.c:169–174` | bug | `tsc_ns` mnoży `cycles * 1000000000` przed dzieleniem: przepełnienie `uint64_t` po ~6 s przy 3 GHz (READ) | **poprawione**: część całkowita i ułamkowa osobno. Test: ping z długim czasem w `harden` (wartości monotoniczne) |
| K4 | `opgpu.c:176–190` | ABI risk | `opgpu_reap` nie sprawdza długości odpowiedzi z used ring: krótsza odpowiedź jest czytana jak pełna (resztki z poprzedniego użycia bufora) | **poprawione**: odpowiedź krótsza niż `sizeof(rsp)` liczy się jako stale |
| K5 | `opgpu.c:194`, `213`, `298` | ABI risk | Martwy transport nie ma zdefiniowanego zachowania: każde wywołanie czeka pełny timeout, `ENOSPC` znaczy raz „brak slotu”, raz „back end zniknął” | **poprawione** wg SPEC v1: brak wolnego slotu albo nieudany reinit ustawia `dead`; potem `ENXIO` od razu, jeden wpis w logu, kasuje go dopiero `reset`. Nowy sysctl `dev.opgpu.N.dead`. Test: `harden` (zabicie back endu, `dead=1`, szybki `ENXIO`, jedna linia w `dmesg`) |
| K6 | `opgpu.c:216` | ABI risk | Żądania mają `version = 0`, SPEC nie wersjonował nagłówka | **poprawione**: `OPGPU_VERSION 1`; back end przyjmuje 0 i 1 dla PING/SUM, typy v1 tylko z wersją 1 |
| K7 | `tests/vhost/run_robust.py` | test gap | Brak testu `kldunload` w trakcie żądań i testu granic sysctl | **poprawione**: scenariusz `harden` z PASS/FAIL i kodem wyjścia 1 |
| K8 | `opgpu.c:551`, `604–622` | projekt | Przerwanie po `virtio_stop` w detach: handler może jeszcze biec | **won't fix**: standardowy wzorzec sterowników virtio FreeBSD (READ: `virtio_blk`, `virtio_console`); `virtio_stop` resetuje urządzenie pod `sc->mtx`, a handler bierze ten sam mutex |
| K9 | `opgpu.c:560–571` | kod diagnostyczny | Sysctle `ping`, `shm_bench`, `ram_bench`, `wait` to narzędzia S09, nie API | **won't fix** do M5: jedyne źródło liczb dla `run_ping.py` i `run_robust.py`; ADR-010 mówi usuwać nieużywane, a te są używane przez testy. Usunąć, gdy pojawi się prawdziwy SUBMIT |
| K10 | `opgpu.c` (76 linii > 80 kolumn) | styl | style(9) chce 80 kolumn | **won't fix**: plik trzyma się 100 kolumn jak reszta kodu repo; zmiana tylko przesunęłaby diff |
| R1 | `mem.rs:56–66` | bug | `gpa()`/`uva()` liczą `addr + len` bez sprawdzenia: zakres od gościa zawijający się przez 2^64 przechodzi test granic i daje wskaźnik poza regionem | **poprawione**: `checked_add`. Test: `ranges_that_wrap_are_refused` |
| R2 | `mem.rs:34–54` | bug | `add()` przyjmuje region o rozmiarze 0 i region, którego koniec przepełnia `u64`; przy odmowie fd nie jest zamykany | **poprawione**: odmowa i `close(fd)`; `Drop` pomija `munmap` przy `map_len == 0`. Test: `regions_whose_end_overflows_are_refused` |
| R3 | `virtq.rs:36` | bug | `Queue::new` przyjmuje rozmiar 0 (dzielenie przez zero w `% num`) i rozmiar nie będący potęgą 2 | **poprawione**: 1–32768, potęga 2. Testy rozmiarów |
| R4 | `virtq.rs:89–115` | bug | Deskryptor z `VIRTQ_DESC_F_INDIRECT` czytany jak dane: back end pisał w tablicę deskryptorów gościa | **poprawione**: `pop` zwraca błąd dla indirect (cecha nie jest negocjowana). Testy: zły head, pętla, indirect, dobry łańcuch |
| R5 | `main.rs:177–178` | bug | `u32_at`/`u64_at` robią `unwrap()` na wycinku: za krótki payload od front endu = panika procesu | **poprawione**: zwracają `Option`; `handle_request` daje `InvalidData`. Test: `short_payloads_and_bad_rings_are_none` |
| R6 | `main.rs:501–550` | bug | Indeks ringu `% 8`: ring 9 trafia w ring 1 po cichu | **poprawione**: `ring_of()` odrzuca ≥ 8 |
| R7 | `main.rs:163`, `447`, `558–560` | bug | `vec![0u8; size]` z rozmiarem od front endu (do 4 GiB), GET_CONFIG z dowolnym `size` | **poprawione**: `MAX_PAYLOAD` 64 KiB, `MAX_CONFIG` 256; SET_MEM_TABLE sprawdza liczbę regionów względem długości |
| R8 | `main.rs:386`, `459` | bug | Fd z wiadomości, które ich nie używają, zostają otwarte; podmieniony `backend_fd` też | **poprawione**: `close_fds()` dla nieużytych, zamknięcie starego `backend_fd`. Test VM: scenariusz `fds` (8 fd stale) |
| R9 | `main.rs:209` | bug | Panika wątku roboczego daje `join().unwrap_or(0)`: ring po cichu przewija się na 0 i powtarza wszystkie żądania | **poprawione**: panika jest logowana, `last_avail` zostaje z ostatniej znanej wartości |
| R10 | `blk.rs:53`, `62`, `83` | bug | `sector * 512` i `written +=` bez sprawdzenia: sektor > 2^55 zawija offset | **poprawione**: `checked_mul`/`checked_add`, status `IOERR`. Test: `a_sector_past_2_64_is_an_io_error` |
| R11 | `ping.rs:97`, `103` | ABI risk | Nieznany typ: brak odpowiedzi, kernel czeka pełny timeout | **poprawione**: ERROR NOT_IMPLEMENTED |
| R12 | `ping.rs:85–90` | ABI risk | Wersja nagłówka nie jest sprawdzana | **poprawione**: zła wersja = ERROR BAD_MESSAGE; zła magia = brak odpowiedzi (to nie nasz ruch) |
| R13 | `ping.rs` (całość) | ABI risk | Brak deduplikacji: restart back endu powtarza żądania (`last_avail = used`), więc dostarczenie jest at-least-once, a powtórzony SUBMIT wykonałby się dwa razy | **poprawione**: `proto::Dedup`, okno 64 odpowiedzi, starsze `seq` = STALE. Testy w `proto.rs` i `ping.rs` |
| R14 | `blk.rs:59`, `ping.rs` | unsafe | `&mut [u8]` przez `from_raw_parts_mut` na pamięci gościa: gość może ją zmieniać równolegle, więc formalnie to UB aliasingu | **won't fix** teraz: kod tylko kopiuje bajty (`copy_from_slice`), bez decyzji na podstawie dwukrotnego odczytu. Propozycja 2 niżej |
| R15 | `mem.rs:19–20` | unsafe | `unsafe impl Send/Sync for Region` | przejrzane: region to stałe mapowanie żyjące dłużej niż wątki (`Arc`), bez stanu zmiennego. Bez zmian |
| R16 | całe `src/` | styl | `clippy -D warnings` nie przechodził na `main` (m.in. `type_complexity` w `recv`) | **poprawione**: alias `Received`, `#[allow(dead_code)]` z komentarzem dla koderów LABEL/SUBMIT_COMPLETE (M5) |
| R17 | `main.rs:7–11`, `180–200` | kod diagnostyczny | `--bench`, `--scan` to diagnostyka S09 | **won't fix**: używane do pomiarów rozdziału 09; usunąć razem z K9 |
| R18 | `main.rs` (listener) | projekt | Listener obsługuje jedno połączenie naraz | **won't fix**: jeden front end na gniazdo z założenia (QEMU), drugi klient czeka |
| R19 | — | nie dotyczy | Reguła S11 o tablicy MAP | sam transport nie tłumaczy adresów; reguła wchodzi z MAP w M5 |
| T1 | `tests/vhost/run_ping.py:97` | bug (test) | Regex wyniku nie zna pól `timeouts=` i `stale=`, które `opgpu.c` wypisuje już na `main`: żaden wiersz nie pasuje, runner zawsze kończy się kodem 1 z pustą tabelą | **poprawione**: pola opcjonalne w regexie |
| Q1 | `patches/vhost-user-base-reconnect.patch` | projekt | Czy reconnect gubi tablicę `vqs` (memset w `vhost_dev_cleanup`)? | przejrzane: `vub_disconnect` zwalnia `vqs` przed cleanup (READ, QEMU 11.1.2 `hw/virtio/vhost-user-base.c:253–266`). Bez zmian |

Poprawione: K1–K7, R1–R13, R16, T1. Won't fix: K8, K9, K10, R14, R17, R18. Bez uwag: R15, Q1.
Nie dotyczy: R19.

## 1a. Druga recenzja

Niezależna recenzja gałęzi `harden/opgpu` @ `17ce1f9` (numery linii z tego commita). S1 i S2
potwierdził koordynator.

| # | Plik:linia | Ciężar | Znalezisko | Poprawka |
|---|---|---|---|---|
| S1 | `ping.rs:37` | bug | `sum_once` czyta `read_volatile` przez `*const u64` pod offsetem albo gpa od gościa, bez sprawdzenia wyrównania: UB, build debug panikuje | **poprawione**: odczyt bajtowy (`[u8; 8]`, wyrównanie 1). Test: `sums_at_unaligned_addresses` (gpa 0x2001) |
| S2 | `virtq.rs:40` | bug | `Queue::new` przyjmuje niewyrównane adresy ringów; każdy odczyt i zapis u16/u32/u64 na nich to UB | **poprawione**: virtio 1.x, desc % 16, avail % 2, used % 4, także po przetłumaczeniu na wskaźnik back endu. Test: `unaligned_rings_are_refused` |
| S3 | `ping.rs:123` | bug | SUM_RAM bez limitu długości: gość wstrzymuje wątek na całym RAM | **poprawione**: limit 64 MiB, powyżej ERROR `BAD_ADDRESS`; `ram_bench` w kernelu też do 64 MB. Testy: `transport_checks_answer_bad_requests_with_errors`, VM (`ram_bench=65` odrzucone, 64 sumuje się) |
| S4 | `ping.rs:118` | bug | SUM_SHM/SUM_RAM poza zakresem: brak odpowiedzi; 8 takich żądań zajmuje wszystkie sloty i zabija transport | **poprawione**: ERROR `BAD_ADDRESS` z `seq` żądania. Test jak S3 |
| S5 | `ping.rs:111`, `opgpu.c:244` | ABI risk | PING/SUM_* bez sprawdzenia długości (reguła nagłówka SPEC); SPEC mówił, że ciało PING ma 8 bajtów, a kernel zawsze wysyłał 16 | **poprawione**: ciało musi mieć 16 bajtów, inaczej `BAD_MESSAGE`; SPEC opisuje PING/PONG i `*_ACK` jako `u64, u64`, bufor odpowiedzi ≥ 32 bajty |
| S6 | `main.rs:157`, `185` | bug | Fd z SCM_RIGHTS przeciekają przy za krótkim nagłówku i przy błędzie `read_exact` | **poprawione**: każda ścieżka błędu zamyka fd. Test: `fds_of_a_broken_message_are_closed` (liczba wpisów w `/dev/fd`) |
| S7 | `proto.rs:259`, `263` | bug | `seq` daleko z przodu (newest + 0x7fffffff) staje się najnowszym, więc każdy późniejszy prawdziwy `seq` jest STALE | **poprawione**: `Dedup::admit` dla każdego żądania z poprawnym nagłówkiem; więcej niż 64 przed ostatnim = `BAD_MESSAGE`, bez zmiany stanu. Testy: `a_seq_far_ahead_is_refused_and_does_not_poison_the_window`, `a_seq_far_ahead_gets_bad_message_and_later_requests_still_work` |
| S8 | `blk.rs:59`, `73` | bug | virtio-blk nie sprawdza kierunku bufora (`write`) względem T_IN/T_OUT | **poprawione**: zły kierunek albo zapisywalny nagłówek = `S_IOERR`. Test: `buffers_in_the_wrong_direction_are_io_errors` |
| S9 | `opgpu.c:667` | bug | Detach czeka w `sysctl_ctx_free`, aż skończy się trwający ping albo bench (minuty) | **poprawione**: flaga `detaching` (pod `sc->mtx`, z `wakeup`); bieg kończy się przy następnym żądaniu, żądanie w locie daje `ECANCELED`. Pytanie ❓: `sysctl_ctx_free` nie zostawia połowy kontekstu (READ, `kern_sysctl.c:618–664`): `EBUSY` daje tylko próba na sucho, po której wszystkie oid są rejestrowane z powrotem; usuwanie właściwe nie zawodzi (panika przy uszkodzonym drzewie). Zwrot `EBUSY` z detach jest więc bezpieczny, a flaga jest wtedy kasowana. Test VM: `kldunload` w trakcie `ping=300000` trwa 0 s (≤ 3 s) |
| S10 | `opgpu.c:496` | bug | `ram_bench` zwalnia bufor po `ETIMEDOUT`, a back end może go jeszcze czytać po adresie fizycznym | **poprawione**: po `ETIMEDOUT`/`ECANCELED` bufor nie jest zwalniany, licznik `dev.opgpu.N.bench_leaked`, jedna linia w logu. Test VM: zatrzymany back end (`SIGSTOP`), `ram_bench=1` → `error=60`, `bench_leaked=1`; po `SIGCONT` spóźniona odpowiedź jest zebrana jako stale, pingi idą dalej |
| S11 | `opgpu.c:601` | projekt | Ścieżka błędu attach po `virtio_alloc_virtqueues`/`virtio_setup_intr`: czy szyna zwalnia vq? | przejrzane (READ): `device_attach` woła po błędzie `BUS_CHILD_DETACHED` (`subr_bus.c:2633`), a `vtpci_child_detached` → `vtpci_release_child_resources` zwalnia przerwania i kolejki (`virtio_pci.c:203`). Po `virtio_setup_intr` nie ma już ścieżki błędu. Bez zmian |
| S12 | `SPEC.md` (nagłówek), `ping.rs`, `opgpu.c` | ABI risk | SPEC: połączenie zaczyna `HELLO`, `seq` od 1 po resecie. Kod: HELLO = NOT_IMPLEMENTED, kernel liczy `seq` przez reset, okno dedup przeżywa reset | **poprawione** minimalnie: kernel zaczyna `seq` od 1 przy każdej inicjalizacji urządzenia (attach, reset); back end czyści okno, gdy ring startuje od indeksu 0 (świeży ring po resecie sterownika; wznowiony ring je zachowuje). SPEC opisuje v1 tak, jak działa; `HELLO`/`HELLO_ACK` i zdarzenie wyjątku GPU oznaczone jako M5. Test: `a_seq_far_ahead_is_refused_and_does_not_poison_the_window` (po `clear` seq 1 jest nowy) |
| S13 | `proto.rs`, `SPEC.md` | ABI risk | `ring_log2` 4…40 jest w kodzie, a nie w SPEC; SUBMIT nie sprawdza `queue`, choć SPEC mówi, że 0 to grafika | **poprawione**: oba zakresy w SPEC; SUBMIT z `queue` ≠ 0 = `BAD_MESSAGE` (praca compute idzie przez ringi `QUEUE_MAP`). Test w `submit_counts_and_lengths_from_the_guest_are_checked` |

## 2. SPEC v1 (`graphics/protocol/SPEC.md`)

Zmiany względem draftu 0 (lista też w samym SPEC, sekcja „Changes from draft 0”):

- **Nagłówek:** magia `OPGP`, wersja 1, typ, długość, `seq`. Odpowiedź niesie `seq` żądania.
  Zła długość albo pola = ERROR BAD_MESSAGE.
- **Dedup:** dostarczenie at-least-once (restart back endu powtarza ring). Back end pamięta 64
  ostatnie odpowiedzi; powtórzony `seq` dostaje tę samą odpowiedź, starszy niż okno dostaje STALE.
- **Martwy transport:** wszystkie sloty zajęte po timeoucie albo nieudany reinit = `ENXIO` od razu
  dla każdego wywołania, jeden wpis w logu, kasuje go `reset`.
- **SUBMIT:** `ctx, queue, submit_id, flip_token, flags(0), count(1–128)` i uporządkowana lista
  `{va, dwords, kind}` (CCB/DCB); długość = 32 + 16 × count.
- **FLIP:** `buffer_index = 0xffffffff` to blank; `flip_mode` 1–6; `flip_arg`; `submit_id`.
- **MAP:** bity 12–15 `attr`: 0 pamięć procesu, 1 obszar etykiet `/dev/dce`, 2 strona doorbell.
- **QUEUE_MAP 0x32 / QUEUE_UNMAP 0x34;** 0x33 zarezerwowane dla DOORBELL.
- **LABEL 0x50:** `ctx, va, value, width, int_sel`.
- **0x51 = SUBMIT_COMPLETE.**
- **Kody ERROR:** 1 BAD_MESSAGE, 2 NOT_IMPLEMENTED, 3 STALE, 4 BAD_ADDRESS, 5 BAD_PACKET,
  6 NO_CONTEXT.
- **Pliki dump:** wersja 1.

W kodzie (zgodnie z zadaniem): nagłówek v1 w kernelu i back endzie, pełne parsowanie i walidacja
SUBMIT, FLIP, QUEUE_MAP, QUEUE_UNMAP w `proto.rs`, dedup w `ping.rs`. Handlery to stuby
(odpowiedź ERROR NOT_IMPLEMENTED, zapamiętana w oknie dedup). LABEL i SUBMIT_COMPLETE mają
tylko kodery.

## 3. Propozycje (do beadów, bez zmian w `docs/architecture/`)

1. Rozdział 09 może wskazać SPEC v1 jako źródło układu wiadomości zamiast opisu draftu 0
   (decyzja architekta).
2. Przed M5: odczyt pamięci gościa przez `ptr::read_volatile`/kopię do bufora zamiast `&mut [u8]`
   (R14), zanim back end zacznie parsować pakiety PM4 z pamięci gościa (podwójny odczyt = TOCTOU).
3. Usunąć `ping`, `shm_bench`, `ram_bench`, `--bench`, `--scan` (K9, R17), gdy SUBMIT będzie
   prawdziwy, a `run_ping.py` przejdzie na SUBMIT z NOP.

## 4. Testy (MEASURED)

- `cargo test` w `graphics/transport/vhost`: 22/22 po drugiej recenzji (mem 2, virtq 3, main 2,
  blk 2, proto 7, ping 6). Każdy test virtq sprawdza kilka przypadków.
- `cargo clippy --all-targets -- -D warnings`: czysty, uruchomiony na końcu.
- `tests/vhost/run_robust.py --scenarios harden` na QEMU 11.1.2 z `kick-pipe` (TCG, macOS):
  `timeout_ms` 0, −5, 70000 odrzucone; ping 500 bez błędów; `kldunload` w trakcie
  `ping=300000` kończy się bez paniki; `kldload` po nim działa; po zabiciu back endu `dead=1`;
  kolejne wywołanie `ENXIO` od razu, jedna linia w `dmesg`. Kod wyjścia 0. Po drugiej recenzji
  (ostatni commit kernela) dodatkowo: `kldunload` w trakcie biegu trwa 0 s; `ram_bench=65`
  odrzucone, 64 MB sumuje się poprawnie; `ram_bench` przy zatrzymanym back endzie → `error=60`,
  `bench_leaked=1`, spóźniona odpowiedź zebrana jako stale (`stale=1`), 100 pingów bez błędów.
  Wszystkie 10 sprawdzeń PASS, kod wyjścia 0.
- `run_robust.py --scenarios fds,shm`: liczba fd back endu stała (8), sumy SHM poprawne.
- `run_ping.py -n 2000` (po poprawce T1): 8/8 wierszy, 0 błędów, kod wyjścia 0. Mediany TCG:
  back end kick 118–130 µs z przerwaniem, 8–9 µs z odpytywaniem; back end `--poll` 1–76 µs.
  Po drugiej recenzji znowu 8/8, 0 błędów, kod wyjścia 0 (mediany 43–191 µs z przerwaniem,
  1–11 µs z odpytywaniem; host był obciążony). Liczby TCG nie są liczbami docelowymi (KVM na
  Legionie).

## Kroki na Legionie

1. `run_robust.py --scenarios harden --recover` z QEMU z `QEMU_EXTRA=vhost-user-base-reconnect`
   na Linuksie: restart back endu i `sysctl dev.opgpu.0.reset=1` mają skasować `dead` i dać
   ping bez błędów. Na macOS QEMU 11.1.2 przerywa się tu („ring restore failed: -22”, znane,
   `docs/research/opgpu-vhost-robust.md`), więc odzyskanie jest niezweryfikowane (ASSUMED).
2. `run_ping.py` na KVM dla liczb opóźnień bez TCG.
