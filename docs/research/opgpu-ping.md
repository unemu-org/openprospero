# opgpu ping: ID virtio, sterownik opgpu(4) i pusty komunikat przez vhost-user

Zadania `op-5ry.33` (ID virtio, sterownik gościa, pomiar) i `op-bmr.8` (przepis buildu QEMU na
macOS, łatka do upstreamu). Data: 2026-10-17. Mac (M5 Pro, macOS 27), QEMU 11.1.2 budowany przez
`tools/qemu/build-qemu-macos.sh`, TCG, `-cpu EPYC-Rome`, 4 vCPU. Gałąź `spike/opgpu-ping` od
`5d0bc39`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj;
- **READ**: przeczytane w kodzie QEMU, FreeBSD albo w specyfikacji virtio;
- **ASSUMED**: wniosek.

## Sprzeczności z architekturą (najpierw)

1. **Rozdział 09 mówi o „własnym ID urządzenia virtio ≤ 63”. Stockowe QEMU przyjmuje jednak tylko
   ID, które zna z nazwy** (READ, MEASURED):
   - `virtio_init()` woła `virtio_id_to_name()` (`hw/virtio/virtio.c:204-209`, 3796). Ta funkcja
     ma `assert` na indeks w tablicy `virtio_device_names[]` i na niepustą nazwę.
   - `vhost-user-test-device-pci,virtio-id=63` kończy QEMU od razu:
     `Assertion failed: (device_id < G_N_ELEMENTS(virtio_device_names)), function virtio_id_to_name`.
   - Tablica kończy się na 45 (SPI). ID 14, 15 i 42–44 też nie mają w niej nazwy. Wolnych ID
     46–63 nie da się więc użyć bez drugiej zmiany w QEMU.
   - Nie robię tej zmiany (ADR-011: jedna łatka). Wybrałem ID z tablicy QEMU, którego nie
     obsługuje żaden sterownik (sekcja 2).
   - Jeśli architekt woli „prawdziwe” wolne ID (np. 63), potrzebna jest druga, 1–2-liniowa łatka
     QEMU. Upstream raczej by jej nie przyjął w tej postaci (ASSUMED).
2. **Innych zmian w QEMU nie było.** Pomiar szedł na tej samej łatce `vhost-user-kick-pipe.patch`.
   Łatkę proponowaną do upstreamu też przetestowałem (sekcja 1).

## Wynik w skrócie

**opgpu ping działa. W TCG pusty komunikat z przerwaniem ma medianę 45 µs (p99 81 µs). Sam przejazd
przez kolejkę bez przerwania trwa 3–4 µs.**

10 000 pingów na konfigurację, po 1000 pingów rozgrzewki (MEASURED, `tests/vhost/run_ping.py`,
`~/src/orbkit-dev/obj/png/results-10k-upstreampatch.json`):

| Back end | EVENT_IDX | Gość czeka | mediana µs | p99 µs | min | max | błędy |
|---|---|---|---|---|---|---|---|
| kick (czeka na kick) | tak | przerwanie | **45** | **81** | 5 | 175 | 0 |
| kick | tak | spin na used | 3 | 6 | 1 | 92 | 0 |
| kick | nie | przerwanie | 47 | 88 | 1 | 337 | 0 |
| kick | nie | spin na used | 4 | 11 | 2 | 115 | 0 |
| poll (busy-poll avail) | tak | przerwanie | 1 | 55 | 0 | 178 | 0 |
| poll | tak | spin na used | 1 | 9 | 0 | 174 | 0 |
| poll | nie | przerwanie | 35 | 73 | 0 | 175 | 0 |
| poll | nie | spin na used | ≤1 | 3 | 0 | 47 | 0 |

Powtórka z łatką `kick-pipe` (domyślną) dla back endu kick daje te same liczby: 45/84, 4/10,
43/81, 4/11 µs (`~/src/orbkit-dev/obj/pngk`).

Rozdzielczość: TSC gościa w TCG ma kroki 1 µs (MEASURED: wszystkie wyniki są wielokrotnościami
1000 ns). Mediany „1” i „≤1” znaczą więc „poniżej rozdzielczości”.

Wnioski (ASSUMED z tabeli):

- **Koszt to przerwanie, nie kolejka.** Kick gościa (zapis MMIO, potok, `poll` w back endzie)
  plus odpowiedź kosztuje około 3–4 µs. Przerwanie do gościa kosztuje około 40 µs: zapis do potoku
  call, główna pętla QEMU, MSI-X, przerwanie w TCG, wątek przerwań i `wakeup`.
- **EVENT_IDX sam nie pomaga, gdy jest jeden komunikat w locie** (45 wobec 47 µs). Pomaga przy
  back endzie z pollingiem: odpowiedź przychodzi, zanim gość zaśnie. `virtqueue_enable_intr`
  zwraca wtedy „już jest” i przerwanie nie jest potrzebne (mediana 1 µs, gość dostał 4877
  przerwań na 22 000 żądań).
- **Dla opgpu:** pętla submitów z spinem po stronie gościa albo z back endem w pollingu schodzi
  do pojedynczych µs. Ścieżka z przerwaniem (fence → equeue) kosztuje w TCG około 45 µs na zdarzenie.
  Na KVM spodziewam się dużo mniej (irqfd), co pokażą kroki na Legionie.

## 1. Build QEMU na macOS i łatka do upstreamu (`op-bmr.8`)

`tools/qemu/build-qemu-macos.sh` (MEASURED, oba warianty zbudowane i uruchomione):

- przypięta wersja: `v11.1.2`, commit `4fc49f46dc95…`; skrypt sprawdza HEAD i nie resetuje drzewa;
- klonuje do `~/src/orbkit-dev/qemu-src`, jeśli go nie ma;
- nakłada łatkę idempotentnie: `QEMU_PATCH=kick-pipe` (domyślnie, łatka z rejestru ADR-011) albo
  `QEMU_PATCH=upstream`; przełącza się między nimi i odmawia, gdy drzewo ma inne zmiany;
- configure: `--enable-vhost-user --disable-vhost-net --enable-slirp --disable-docs
  --disable-werror --target-list=x86_64-softmmu`;
- instaluje do `~/src/orbkit-dev/qemu-vhost` i sprawdza, że jest `vhost-user-test-device-pci`;
- przebudowa po zmianie łatki trwa około 20 s.

`tools/qemu/run.sh`: `QEMU_VHOST=1` wybiera `$QEMU_PREFIX/bin/qemu-system-x86_64`
(domyślnie `~/src/orbkit-dev/qemu-vhost`), o ile `QEMU` nie jest ustawione.

**Łatka do upstreamu**: `tools/qemu/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch`.

- Zamiast ignorować `EBADF`, `vhost_user_set_vring_kick()` ustawia host notifier kolejki
  (`event_notifier_set(virtio_queue_get_host_notifier(virtio_get_queue(dev->vdev, file->index)))`).
  `event_notifier_set()` pisze do końca zapisu, ponawia przy `EINTR` i traktuje `EAGAIN` jak sukces.
- Na Linuksie to ten sam zapis do tego samego eventfd.
- `file->index` to bezwzględny indeks kolejki: `vhost_user_get_vq_index()` zwraca `idx` bez zmian
  (READ, `hw/virtio/vhost-user.c:2699`). Jedynym wołającym jest `vhost_virtqueue_start()`
  (`hw/virtio/vhost.c:1461`), gdzie `dev->vdev` jest już ustawione.
- `scripts/checkpatch.pl`: 0 błędów, 0 ostrzeżeń.
- Test (MEASURED): z tą łatką zamiast `kick-pipe` przechodzi `tests/vhost/run_s09.py`
  (vhost-user-blk, wyjście 0) i pełny pomiar 10 000 pingów (tabela wyżej).
- Nic nie zostało wysłane. Przed wysłaniem trzeba wpisać adres w `From:` i `Signed-off-by:`.
- Uwaga (READ): wstrzyknięty kick jest w praktyce nadmiarowy. QEMU i tak ustawia host notifier przy
  starcie ioeventfd (`hw/virtio/virtio.c:4378`), więc back end widzi kick na starcie przy obu
  łatkach (MEASURED: „kick pending at start: true”). To argument w mailu, że poprawka jest
  bezpieczna, a nie ratunek dla back endów.

## 2. ID urządzenia virtio

Wybór: **6** („ioMemory”).

- Rejestr (READ, `oasis-tcs/virtio-spec` `content.tex`, tabela „Device Types”, stan 2026-10):
  - przydzielone są 1–13, 16–36 i 38–50;
  - nie przydzielono 14, 15, 37 i 51–63;
  - spec mówi, że część ID jest „reserved for devices which are not currently defined in this
    standard”;
  - nie ma zakresu eksperymentalnego ani prywatnego.
- Ograniczenie FreeBSD (READ): nowoczesne virtio PCI to PCI ID `0x1040`–`0x107F`, czyli virtio
  ID 0–63 (`virtio_pci_var.h:43-44`).
- Ograniczenie QEMU (sprzeczność 1): ID musi mieć nazwę w `virtio_device_names[]`, czyli 1–13,
  16–41 albo 45.
- Spośród nich 6 jest bezpieczne dla urządzenia spoza drzewa:
  - ID 6 jest w tabeli spec jako nazwa bez specyfikacji (nigdy nie powstał rozdział o urządzeniu);
  - nie ma dla niego sterownika we FreeBSD (`sys/dev/virtio/*`, lista `VIRTIO_SIMPLE_PNPINFO`) ani w
    Linuksie (ASSUMED: brak sterownika w Linuksie znam z pamięci, nie sprawdzałem w drzewie);
  - QEMU nie ma dla niego urządzenia, a w `virtio-qmp.c` jest na liście „No features”, więc
    `x-query-virtio-status` nie wpada w `g_assert_not_reached`;
  - ID 6 nie wymaga trybu legacy.
- Kandydat zapasowy: 10 („mac80211 wlan”), z tych samych powodów.
- Sterownik bierze ID z tunable `hw.opgpu.virtio_id`, a runner ze stałej, więc zmiana to jedna
  liczba po każdej stronie.

## 3. Sterownik gościa `opgpu(4)` (`kernel/sys/dev/virtio/opgpu/opgpu.c`)

- Moduł `LOCAL_MODULES` (`kernel/sys/modules/opgpu`). Dodany do domyślnej listy w
  `tools/build/build.sh` i `tools/build/mkimage.sh`. Kompiluje się w buildzie kernela z `-Werror`
  (MEASURED).
- `probe`: `virtio_get_device_type(dev) == hw.opgpu.virtio_id`. Rdzeń virtio FreeBSD bez zmian.
- `attach`:
  - negocjuje `VIRTIO_RING_F_EVENT_IDX`, jeśli back end go oferuje i `hw.opgpu.event_idx=1`;
  - alokuje jedną kolejkę z handlerem przerwania i `virtio_setup_intr`.
- Ping:
  - żądanie 24 B (nagłówek `SPEC.md` + `u64 payload`, typ `PING` 0x03) w deskryptorze do odczytu;
  - odpowiedź 24 B (`PONG` 0x04) w deskryptorze do zapisu;
  - sterownik sprawdza magię, typ, `seq` i payload.
- Sysctl:
  - `dev.opgpu.0.ping=N` uruchamia N pingów i blokuje do końca;
  - `dev.opgpu.0.wait` = 0 (przerwanie, `msleep`) albo 1 (spin w `virtqueue_poll`, przerwania
    wyłączone);
  - wynik w `dev.opgpu.0.result` (n, błędy, min, mediana, p99, max, średnia w ns);
  - `dev.opgpu.0.event_idx` i `dev.opgpu.0.intrs` do diagnostyki.
- Czas mierzy TSC przeliczony przez `tsc_freq`. Timecounter jądra w TCG też ma kroki 1 µs.
- Pułapka EVENT_IDX (MEASURED): przy przerwaniach trzeba ponawiać `virtqueue_enable_intr()` przed
  każdym zaśnięciem. Po pierwszym pingu `used_event` zostaje inaczej w miejscu, back end przestaje
  przerywać i sterownik czekał 1 s (timeout). Teraz pętla woła `enable_intr` i, gdy ten zwraca
  „już jest”, nie śpi.

## 4. Back end (`graphics/transport/vhost`, `--opgpu`)

- `opgpu-vhost --socket S --opgpu [--poll]`:
  - serwuje PING → PONG (`src/ping.rs`);
  - oferuje `VERSION_1 | PROTOCOL_FEATURES | EVENT_IDX` i czyta potwierdzone cechy z
    `SET_FEATURES`.
- EVENT_IDX:
  - przed czekaniem back end ustawia `avail_event` = `last_avail`;
  - przerwanie wysyła wtedy, gdy wymaga tego `used_event` (`vring_need_event`);
  - bez EVENT_IDX patrzy na `VRING_AVAIL_F_NO_INTERRUPT`.
- `--poll`:
  - wątek kolejki kręci się na `avail->idx`;
  - gościowi mówi „nie kopnij” (`VRING_USED_F_NO_NOTIFY`, a z EVENT_IDX `avail_event` 0x8000 do
    przodu);
  - zajmuje jeden rdzeń hosta na kolejkę.
- Licznik żądań, kicków (w tym jałowych) i przerwań, wypisywany co 5 s i na końcu.
- Tryb virtio-blk z S09 działa dalej: `run_s09.py` przechodzi.

## 5. Runner

`tests/vhost/run_ping.py` (stdlib):

1. buduje obraz dysku z `opgpu.ko` (szuka go w `obj` albo bierze z `--ko`);
2. uruchamia back end, potem QEMU z `memory-backend-shm` i `vhost-user-test-device-pci,virtio-id=6`;
3. ładuje moduł w gościu;
4. dla EVENT_IDX 1/0 (`kenv` + `kldunload`/`kldload`) i dla `wait` 0/1 robi rozgrzewkę i N pingów;
5. powtarza całość dla back endu `kick` i `poll`.

Wynik: tabela na stdout i `results.json` w `--out` (domyślnie `~/src/orbkit-dev/obj/png`; ścieżka
musi być krótka, bo leży tam socket). Kod wyjścia 0, gdy każda konfiguracja ma N pingów i 0 błędów.

```
tools/build/build.sh kernel     # opgpu.ko
tools/qemu/build-qemu-macos.sh
(cd graphics/transport/vhost && cargo build --release)
python3 tests/vhost/run_ping.py --qemu ~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64 \
  --backend <target>/release/opgpu-vhost -n 10000
```

Pełny przebieg to 2 boty i 8 konfiguracji po 10 000 pingów.

## Kroki na Legionie (KVM)

1. Stockowe QEMU z dystrybucji: `qemu-system-x86_64 -device help | grep vhost-user-test-device`.
   Łatka nie jest potrzebna (eventfd), build ze skryptu też nie.
2. `tools/build/build.sh kernel` (moduł `opgpu` jest w `LOCAL_MODULES`).
3. `cd graphics/transport/vhost && cargo build --release`.
4. `ACCEL=kvm python3 tests/vhost/run_ping.py --qemu /usr/bin/qemu-system-x86_64 --backend …
   -n 10000 --out /tmp/png`. Jeśli `memory-backend-shm` nie działa, zamienić na
   `memory-backend-memfd,share=on`.
5. Oczekiwane (ASSUMED): przerwanie przez irqfd zamiast głównej pętli QEMU, więc mediana z
   przerwaniem w pojedynczych µs. Kick przez ioeventfd, więc spin poniżej 2 µs.
6. Porównać `results.json` z Maca (`~/src/orbkit-dev/obj/png/results-10k-upstreampatch.json`).

## Pliki

- `tools/qemu/build-qemu-macos.sh`, `tools/qemu/run.sh` (`QEMU_VHOST=1`).
- `tools/qemu/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch`.
- `kernel/sys/dev/virtio/opgpu/opgpu.c`, `kernel/sys/modules/opgpu/Makefile`,
  `tools/build/build.sh` i `tools/build/mkimage.sh` (`opgpu` w `LOCAL_MODULES`).
- `graphics/transport/vhost/src/{main,ping,virtq,blk}.rs`.
- `graphics/protocol/SPEC.md`: `PING` 0x03 i `PONG` 0x04.
- `tests/vhost/run_ping.py`.
