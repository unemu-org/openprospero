# opgpu-vhost: odporność back endu i BAR 4 jako pamięć współdzielona

Zadanie `op-5ry.34`. Data: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 (`tools/qemu/build-qemu-macos.sh`,
łatka kick-pipe), TCG, `-cpu EPYC-Rome`, 4 vCPU. Gałąź `spike/vhost-robust` od `417210a`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (`tests/vhost/run_robust.py`, `tests/vhost/run_s09.py`);
- **READ**: przeczytane w kodzie QEMU;
- **ASSUMED**: wniosek.

## Sprzeczności i zmiany w QEMU (najpierw)

1. **Restart back endu nie jest wspierany przez `vhost-user-test-device-pci` w QEMU 11.1.2** (READ,
   MEASURED). Rozdział 09 tego nie zakłada, ale też o tym nie mówi.
   - `vhost-user-base` nie ma reconnectu. `vub_connect()` nie woła drugi raz `vhost_dev_init()`,
     realize nie czeka na połączenie (brak `qemu_chr_fe_wait_connected`), a `vub->connected` po
     realize jest `false`, więc `vub_disconnect()` niczego nie sprząta
     (`hw/virtio/vhost-user-base.c`). `vhost-user-blk` ma to wszystko.
   - Napisałem łatkę `tools/qemu/patches/vhost-user-base-reconnect.patch` (wzór z
     `vhost-user-blk`). Jest opcjonalna w skrypcie buildu (`QEMU_EXTRA`) i nie wchodzi do ADR-011.
     Na macOS nie pomogła: QEMU w ogóle nie zauważył śmierci back endu (sekcja 1). Na Linuksie jest
     do sprawdzenia.
   - Bez łatki `reconnect-ms=` na chardevie psuje start urządzenia:
     `vhost_backend_init failed: Protocol error`, bo realize nie czeka na gniazdo.
2. **Reset urządzenia przez gościa po śmierci back endu kończy QEMU** (MEASURED, z łatką i bez):
   - `Failed to write msg`, `vhost VQ 0 ring restore failed: -22`;
   - potem `Assertion failed: (i != mr->ioeventfd_nb), function memory_region_del_eventfd`;
   - opgpu(4) nie może więc robić resetu jako sposobu naprawy, przynajmniej na macOS.
3. **BAR 4 działa na macOS bez zmian w QEMU**, z dwoma obejściami w back endzie (sekcja 2):
   - region musi być zwykłym plikiem, nie obiektem `shm_open`;
   - `SHMEM_MAP` można wysłać dopiero po starcie kolejki.
   Oba omijają błędy QEMU, które warto zgłosić upstream (propozycja beada).

## Wynik w skrócie

**Restart back endu: niewspierany (na macOS QEMU nie zauważa martwego back endu, a reset gościa
kończy QEMU). BAR 4: działa na macOS.**

- **Odporność back endu:**
  - zastąpione deskryptory call są zamykane bezpiecznie: liczba otwartych fd stoi na 8 przez 11
    startów kolejki (MEASURED);
  - SEG_MAX dla blk: odczyt sekwencyjny około 3,2 GB/s zamiast 291 MB/s (MEASURED; czas `dd` ma
    rozdzielczość 10 ms);
  - INFLIGHT_SHMFD jest bezużyteczne dla tego urządzenia: QEMU go nie używa (READ).
- **BAR 4** (256 MB, MEASURED):
  - gość pisze do niego z tą samą prędkością co do zwykłego RAM (1,8–2,2 GB/s, ograniczenie TCG);
  - back end czyta bez kopiowania, około 70 GB/s;
  - RAM gościa czytany po adresie (jak przez tablicę `MAP`) daje 13–19 GB/s przy pierwszym dotyku
    i około 70–85 GB/s po rozgrzaniu mapowania;
  - różnica to koszt pierwszego dotyku stron w mapowaniu back endu, nie rodzaj pamięci.
- **Rekomendacja dla kanału opgpu: kolejka + bezpośredni odczyt RAM gościa przez `MAP`, bez BAR.**
  BAR nie daje przepustowości (wąskim gardłem jest TCG po stronie gościa), a wymaga obejść.
  - Odporność zapewnić inaczej: mały, stabilny proces trzyma połączenie vhost-user i pamięć, a
    runtime GPU restartuje się za nim (propozycja beada).

## 1. Odporność back endu

### Bezpieczne zamykanie deskryptorów call (MEASURED)

- Do tej pory stary fd po `SET_VRING_CALL` był celowo przeciekany (wątek kolejki mógł do niego
  akurat pisać).
- Teraz stary fd trafia do listy `retired` kolejki. Wątek kolejki zamyka ją na początku następnej
  pętli, czyli po każdym zapisie do starego fd. Bez działającego wątku fd jest zamykany od razu, a
  `stop_worker` zamyka resztę.
- Stary kick po nowym `SET_VRING_KICK` jest zamykany po zatrzymaniu wątku.
- Test `fds`: 10 cykli `kldunload`/`kldload` (każdy to reset urządzenia oraz nowe kick i call) z
  200 pingami. Back end przy każdym starcie kolejki loguje liczbę otwartych fd: `8` we wszystkich
  11 startach.

### INFLIGHT_SHMFD (READ)

- `hw/virtio/vhost-user-base.c` nie woła `vhost_dev_get_inflight()` ani `vhost_dev_set_inflight()`;
  robią to tylko `vhost-user-blk` i `vhost-user-scsi`. QEMU nie wyśle więc `GET_INFLIGHT_FD` do
  naszego urządzenia, a back end nie ma po co tego implementować.
- Bez tego, gdy `GET_VRING_BASE` zawiedzie (martwy back end), QEMU cofa `last_avail` do `used`
  (`hw/virtio/vhost.c:1516-1531`). Przy starcie z nowym back endem kolejka podałaby więc ponownie
  żądania w locie: semantyka „co najmniej raz” dla kolejki split.
- Dla opgpu oznacza to: komunikaty muszą być idempotentne albo mieć numer sekwencyjny, który
  runtime pamięta. `seq` z nagłówka `SPEC.md` się do tego nadaje.

### Restart w trakcie pracy (MEASURED, `run_robust.py --scenarios restart,restart-rc`)

Scenariusz:

1. 1000 pingów;
2. `timeout_ms=5000`, potem bieg 150 000 pingów;
3. po 3 s host zabija back end, a po 1 s startuje nowy na tym samym gnieździe;
4. 500 pingów z timeoutem 1 s;
5. `reset=1`;
6. 500 pingów.

| | QEMU domyślny | QEMU + `vhost-user-base-reconnect`, `reconnect-ms=500` |
|---|---|---|
| przed | 1000/1000, mediana 44 µs | to samo |
| bieg z zabiciem | 69 597 ok, potem 8 timeoutów (wszystkie sloty) i ENOSPC | 64 562 ok, 8 timeoutów, ENOSPC |
| nowy back end | nikt się nie łączy | nikt się nie łączy |
| po restarcie | ENOSPC (sloty zajęte przez żądania bez odpowiedzi) | to samo |
| `reset=1` | QEMU: `Failed to write msg` …, potem **assert w `memory_region_del_eventfd`, QEMU kończy pracę** | to samo |

- QEMU na macOS nie zauważa zamknięcia gniazda: nie ma zdarzenia `CHR_EVENT_CLOSED` ani próby
  ponownego połączenia. Dowiaduje się dopiero przy pierwszym zapisie.
- Przyczyny nie ustaliłem. `poll()` na macOS zgłasza `POLLHUP` dla zamkniętego AF_UNIX (MEASURED,
  `socketpair` w Pythonie: zdarzenia 0x10 i 0x11), więc nie chodzi o brak HUP w jądrze.
- Wcześniejszy test z QEMU jako serwerem (`server=on`, back end `--connect`) też nie działał:
  nowy back end dostał połączenie, które QEMU od razu zamknął.
- Na Linuksie (Legion) to trzeba sprawdzić osobno (kroki niżej).

### Co musi robić opgpu(4) (zrobione w sterowniku)

- **Timeout na żądanie** (`dev.opgpu.0.timeout_ms`, domyślnie 1 s), także w trybie spin.
  Wcześniej spin czekał w nieskończoność.
- **Sloty żądań** (8) z ciasteczkiem. Żądanie po timeoucie zostaje w pierścieniu jako zajęty slot.
  Przed każdym nowym żądaniem sterownik zdejmuje spóźnione odpowiedzi (`stale`), więc odpowiedź po
  restarcie nie pomyli kolejności.
- **ENOSPC, gdy wszystkie sloty wiszą**: to jest sygnał „transport martwy”. Sterownik zwraca błąd
  wywołującemu, ale niczego nie resetuje.
- **`dev.opgpu.0.reset`** (virtio reset i świeże pierścienie) istnieje, ale **na macOS nie wolno go
  używać po śmierci back endu**, bo kończy QEMU. Działa przy żywym back endzie (każdy
  `kldunload`/`kldload` to ten sam reset; 11/11 OK).
- Wniosek: na Macu jedyną naprawą martwego back endu jest restart VM. Kernel ma zgłosić błąd
  procesom GPU (equeue/ERROR) i czekać, zamiast próbować.

### SEG_MAX dla blk (MEASURED)

- Back end ogłasza `VIRTIO_BLK_F_SEG_MAX` (60 segmentów: łańcuch musi się zmieścić w 64-wpisowym
  pierścieniu bez deskryptorów pośrednich) i `F_SIZE_MAX` (1 MiB).
- `run_s09.py`:
  - odczyt sekwencyjny `dd bs=1m count=64` daje 0,02 s, czyli około 3,2 GB/s (wcześniej 0,22 s,
    291 MB/s);
  - około 350 żądań na 64 MiB, czyli około 190 KB na żądanie;
  - odczyt 512 B: 67 µs (wcześniej 72).
- Pozostałe sprawdzenia `run_s09.py` przechodzą.

## 2. BAR 4: pamięć współdzielona (MEASURED, READ)

### Co oferuje QEMU 11.1.2 (READ)

- `vhost-user-test-device-pci` tworzy BAR 4 z regionów pamięci współdzielonej virtio
  (`hw/virtio/vhost-user-test-device-pci.c`, `VIRTIO_DEVICE_PCI_SHMEM_BAR 4`).
- Regiony pochodzą od back endu:
  - cecha protokołu `VHOST_USER_PROTOCOL_F_SHMEM` (22);
  - `VHOST_USER_GET_SHMEM_CONFIG` (44): liczba regionów i rozmiary, czytane w realize;
  - kanał żądań back endu (`F_BACKEND_REQ`, `SET_BACKEND_REQ_FD`);
  - na tym kanale `VHOST_USER_BACKEND_SHMEM_MAP` (9) z fd, offsetem i długością
    (`hw/virtio/vhost-user.c:1939`).
- QEMU robi z fd `memory_region_init_ram_from_fd`, czyli zwykłą pamięć RAM gościa. Wersja dla
  POSIX jest budowana na macOS (`system/memory.c:1626`).
- `VHOST_USER_GET_SHARED_OBJECT` (współdzielenie obiektów przez UUID, dla dmabuf) to inny
  mechanizm i nie daje gościowi mapowania.

### Dwa błędy QEMU, które back end omija (MEASURED)

1. **fd z `shm_open` jest odrzucany.** QEMU ustawia każdy odebrany fd jako blokujący przez
   `fcntl(F_SETFL)` (`io/channel-socket.c`, `qio_channel_handle_fds`). macOS odmawia dla obiektów
   POSIX shm:
   `qemu-system-x86_64: Can't set file descriptor 23 blocking: Inappropriate ioctl for device`.
   Mapowanie przepada, a BAR zostaje bez pamięci: zapisy gościa idą przez ścieżkę MMIO, 77 MB/s.
   - Obejście: region to zwykły plik (`mkstemp` w `$TMPDIR`, `unlink`, `ftruncate`, `mmap`).
   - ASSUMED: system może zapisywać brudne strony takiego pliku na dysk; przy 256 MB nie widziałem
     wpływu.
2. **`SHMEM_MAP` przed startem urządzenia kończy QEMU (SIGSEGV).**
   `vhost_user_backend_handle_shmem_map` czyta `dev->vdev->shmem_list`, a `dev->vdev` jest
   ustawiane dopiero w `vhost_dev_start` (`hw/virtio/vhost.c:2203`; READ). Wysłanie mapy zaraz po
   `SET_BACKEND_REQ_FD` daje status 139.
   - Obejście: back end wysyła `SHMEM_MAP` przy pierwszym `SET_VRING_KICK`.

### Gość

- opgpu(4) alokuje BAR 4 rodzica `virtio_pci` jako zasób pamięci i mapuje go z
  `VM_MEMATTR_WRITE_COMBINING` (`bus_map_resource`). WC ma znaczenie dla KVM; TCG nie modeluje
  cache.
- `dmesg`: `opgpu0: shared memory: BAR 4, 256 MB at 0xc000000000`.
- Rozmiar musi być potęgą dwójki (PCI BAR); back end bierze `--shmem MB`.

### Przepustowość (MEASURED, 2 przebiegi na rozmiar, po rozgrzewce)

Test: gość pisze `len` bajtów słowami 8-bajtowymi, a potem wysyła `SUM_SHM` albo `SUM_RAM`. Back
end sumuje zakres i odsyła sumę; zgodność jest sprawdzana (`sum_ok=1` we wszystkich).

| Ścieżka | Zapis gościa (256 MB) | Round trip sumy w back endzie (256 MB) |
|---|---|---|
| BAR 4 | 125–150 ms, 1,8–2,2 GB/s | 3,7–3,8 ms, około 70 GB/s |
| RAM gościa po adresie (`contigmalloc`, `vtophys`) | 121–135 ms, 2,0–2,2 GB/s | 15,7–18,2 ms, 15–17 GB/s |

`OPGPU_SUM_TWICE=1` (back end czyta drugi raz i loguje oba przebiegi):

- RAM: pierwszy przebieg 12,5–19,5 GB/s, drugi 58–87 GB/s;
- BAR: oba około 68–77 GB/s, bo te same strony są już zmapowane od rozgrzewki;
- RAM w teście jest za każdym razem świeżo alokowany, więc zawsze płaci pierwszy dotyk.

Wniosek: pamięć jest ta sama, różni się tylko koszt pierwszego dotyku w mapowaniu back endu.
Sterta GPU żyje długo, więc po pierwszym dotyku RAM czytany przez `MAP` zachowuje się jak BAR
(ASSUMED z tych liczb).

## 3. Kanał komunikatów opgpu: rekomendacja

| Wariant | Przepustowość danych (TCG) | Koszt | Uwagi |
|---|---|---|---|
| tylko kolejka (dane w deskryptorach) | ograniczona do porcji w deskryptorach; i tak RAM gościa | najprostszy | dane i tak trzeba skopiować do bufora żądania |
| kolejka + BAR 4 | zapis gościa około 2 GB/s, odczyt back endu około 70 GB/s | dwa obejścia błędów QEMU, plik na dysku hosta, kernel musi przydzielać pamięć z BAR | sensowne tylko, gdyby kernel umieścił direct memory Sony w BAR |
| **kolejka + RAM gościa przez tablicę `MAP`** | zapis gościa około 2 GB/s, odczyt 13–19 GB/s na zimno, około 70 GB/s na ciepło | żadnych zmian; działa od S09 | pamięć procesu Sony już jest w RAM gościa, nic nie trzeba przenosić |

**Rekomendacja: kolejka + RAM gościa przez `MAP`.**

- Wąskim gardłem w TCG jest zapis gościa (około 2 GB/s), a nie odczyt back endu.
- BAR nie skraca żadnej ścieżki, a dodaje dwa obejścia.
- BAR zostaje opcją na później, np. dla pierścienia dużych ramek obrazu przy KVM. Wtedy trzeba
  zmierzyć WC kontra WB po stronie gościa.

## Kroki na Legionie (KVM)

1. Stockowe QEMU: `tests/vhost/run_robust.py --qemu /usr/bin/qemu-system-x86_64 --backend …
   --scenarios shm,fds,restart --out /tmp/rb`. Na Linuksie `shm_open` powinien przejść, więc
   można też sprawdzić wersję z shm (ASSUMED).
2. QEMU z łatką reconnect (zbudowany ze źródeł z `tools/qemu/patches/vhost-user-base-reconnect.patch`):
   `--qemu-rc … --scenarios restart-rc`. Pytanie: czy Linux widzi zamknięcie gniazda i czy żądanie
   w locie przeżywa przerwę 1 s przy `timeout_ms=5000` (oczekiwane `err=0`).
3. `shm` na KVM: zapis gościa do BAR z WC kontra RAM (WB). Tu mapowanie WC ma realny wpływ.

## Pliki

- `graphics/transport/vhost/src/{main,ping,blk}.rs`:
  - zamykanie fd (`retired`);
  - `--shmem MB` (`F_SHMEM`, `GET_SHMEM_CONFIG`, `SET_BACKEND_REQ_FD`, `SHMEM_MAP`);
  - `--connect`;
  - `SUM_SHM` i `SUM_RAM`;
  - SEG_MAX i SIZE_MAX;
  - `OPGPU_SUM_TWICE` i `OPGPU_DEBUG`.
- `kernel/sys/dev/virtio/opgpu/opgpu.c`: sloty i timeouty, `stale`, `reset`, BAR 4 z WC,
  `shm_bench`, `ram_bench`, komunikaty 32 B.
- `graphics/protocol/SPEC.md`: `SUM_SHM` / `SUM_RAM` (0x05–0x08).
- `tools/qemu/build-qemu-macos.sh`: `QEMU_EXTRA` i katalog buildu per prefiks.
- `tools/qemu/patches/vhost-user-base-reconnect.patch` (opcjonalna, poza ADR-011).
- `tests/vhost/run_robust.py`.
