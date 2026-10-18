# S09: vhost-user w QEMU na macOS

Spike `op-5ry.13`. Data: 2026-10-17. Mac (M5 Pro, macOS 27). QEMU v11.1.2 (`4fc49f4`), budowany
lokalnie. Gałąź `spike/s09` od `9f2e980`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj;
- **READ**: przeczytane w kodzie QEMU albo FreeBSD, z odnośnikami `plik:linia`;
- **ASSUMED**: wniosek.

## Sprzeczność z architekturą (najpierw)

Rozdział 09 („Czego nie robimy”: „Nie forkujemy QEMU”) i ADR-003 zakładają QEMU z dystrybucji.
**Na macOS to dziś nie wystarcza:**

1. QEMU z Homebrew nie ma żadnego urządzenia vhost-user. Trzeba własnej kompilacji z
   `--enable-vhost-user`.
2. Nawet z własną kompilacją start urządzenia vhost-user kończy się błędem. Powodem jest błąd w
   QEMU (jest też w `master`): wstrzyknięty „kick” jest zapisywany do deskryptora, który na macOS jest
   końcem do czytania potoku. Potrzebna jest 3-liniowa łatka
   (`tools/qemu/patches/vhost-user-kick-pipe.patch`).

To nie jest fork w sensie utrzymywania gałęzi. To jest jednak zmodyfikowane QEMU, dopóki łatka nie
trafi do upstreamu. Propozycja: wysłać łatkę na qemu-devel i do tego czasu trzymać przepis budowania
(`--enable-vhost-user --disable-vhost-net` + łatka) w repo. Decyzja należy do architekta.

Druga, mniejsza rozbieżność: w QEMU na macOS nie ma `vhost-user-blk-pci` ani innych gotowych
urządzeń vhost-user zależnych od Linuksa. Działa tylko ogólne `vhost-user-test-device-pci`.
Rozdział 09 tego nie zakłada, ale też nie wyklucza. Dla opgpu to urządzenie wystarcza, bo i tak
potrzebujemy własnego ID virtio.

## Wynik w skrócie

**vhost-user na macOS działa, z zastrzeżeniami: własna kompilacja QEMU, łatka na kick przez potok,
tylko ogólne urządzenie `vhost-user-test-device-pci`.**

- **Pamięć gościa trafia do zewnętrznego backendu** przez `memory-backend-shm,share=on`
  (MEASURED). Backend mapuje regiony z `SET_MEM_TABLE` i czyta całą RAM gościa (4 GiB) z
  prędkością **11,8–13,6 GB/s** (MEASURED, cztery przebiegi: 11,84, 12,65, 13,60, 13,34 GB/s).
- **Pełny dowód end to end z OPENPROSPERO w TCG** (MEASURED, `tests/vhost/run_s09.py`, wyjście 0):
  stockowy `vtblk(4)` widzi `vtbd1`, gość czyta magiczny sektor z pliku hosta, host widzi zapis
  gościa, backend znajduje stronę gościa po treści.
- **Opóźnienie: 72 µs na odczyt 512 B** przez kolejkę (MEASURED, `dd` 20000 razy). To górna granica
  pustego żądania: zawiera syscall, GEOM i sterownik gościa w TCG.
- **Własny backend to około 640 linii Rust** w `graphics/transport/vhost` (BSD-2-Clause, tylko
  `libc`).

## 1. Czego potrzeba w QEMU na macOS

### QEMU z Homebrew (MEASURED, READ)

- `qemu-system-x86_64 -device help` z Homebrew nie pokazuje żadnego urządzenia `vhost-user-*`.
- Powód: `meson.build:227` ustawia vhost-user jako `disable_auto_if(host_os != 'linux')`. Formuła
  Homebrew nie włącza go jawnie.
- `qemu-storage-daemon` z Homebrew odrzuca `--export type=vhost-user-blk`. Serwer
  `vhost_user_blk_server` jest budowany tylko na Linuksie.

### Własna kompilacja (MEASURED)

Źródła w `~/src/orbkit-dev/qemu-src` (tag v11.1.2), instalacja w `~/src/orbkit-dev/qemu-vhost`.

```
./configure --prefix=$HOME/src/orbkit-dev/qemu-vhost --target-list=x86_64-softmmu \
  --enable-vhost-user --disable-vhost-net --enable-slirp --disable-docs --disable-werror
make -j && make install
```

- `--disable-vhost-net` jest konieczne: bez niego `hw/net/vhost_net.c` nie kompiluje się
  (`linux-headers/linux/vhost.h: 'linux/vhost_types.h' not found`).
- Przebudowa po zmianie jednego pliku trwa około 18,5 s.
- W tej kompilacji dostępne są `vhost-user-test-device` i `vhost-user-test-device-pci`
  (`hw/virtio/Kconfig:140`, `depends on VIRTIO && VHOST_USER`).
- `vhost-user-blk-pci` nie istnieje: jego Kconfig ma `depends on VIRTIO && VHOST_USER && LINUX`.

### Pamięć gościa współdzielona z backendem (MEASURED)

```
-object memory-backend-shm,id=mem0,size=4G,share=on -machine memory-backend=mem0
```

- `memory-backend-memfd` na macOS nie istnieje: `hostmem-memfd.c` jest budowany tylko dla
  `host_os == 'linux'` (READ, `backends/meson.build:20-21`). `memory-backend-shm` (POSIX shm) działa.
- `share=on` i `-machine memory-backend=` są potrzebne, żeby RAM gościa miała deskryptor. QEMU
  wysyła w `SET_MEM_TABLE` tylko regiony z `fd > 0` (READ, `hw/virtio/vhost-user.c:632-633`).
  Wariantu bez `share=on` nie uruchamiałem.
- Backend dostał 3 regiony (deskryptory przez `SCM_RIGHTS`):
  - GPA `0x0`, rozmiar `0xa0000`;
  - GPA `0xc0000`, rozmiar `0x7ff40000`;
  - GPA `0x100000000`, rozmiar `0x80000000`.
- QEMU wysyła `SET_MEM_TABLE` ponownie, gdy gość zmienia mapę pamięci (np. BIOS i potem kernel).
  Backend musi wtedy zatrzymać wątki kolejek, przemapować pamięć i wznowić kolejki.

### Urządzenie

```
-chardev socket,id=vhu0,path=<sock>
-device vhost-user-test-device-pci,chardev=vhu0,virtio-id=2,num_vqs=1,config_size=60
```

- `virtio-id=2` to virtio-blk. Przestrzeń konfiguracji (60 bajtów) idzie przez
  `VHOST_USER_GET_CONFIG`, więc backend musi ogłosić protocol feature CONFIG (bit 9).
- Dysk root dostał `bootindex=0` w `tools/qemu/run.sh`. Bez tego SeaBIOS próbował startować z dysku
  vhost i kończył na „No bootable device”.

### Błąd QEMU: kick przez potok (MEASURED, READ)

`hw/virtio/vhost-user.c`, `vhost_user_set_vring_kick` (linia 1490 w v11.1.2):

- po `SET_VRING_KICK` QEMU „wstrzykuje” jeden kick, zapisując 8 bajtów do `file->fd`;
- na Linuksie to eventfd, więc zapis i odczyt idą przez ten sam deskryptor;
- na macOS `EventNotifier` to potok, a `file->fd` to jego koniec do czytania;
- `write()` zwraca `EBADF`, funkcja zwraca błąd, a QEMU wypisuje
  `Error starting vhost-user-base: 9` i urządzenie nie startuje.

Łatka ignoruje `EBADF` w tym miejscu. Wstrzyknięty kick to tylko ułatwienie zgodności (komentarz w
kodzie mówi „The spec suggests this to improve compatibility”). Lepsza poprawka dla upstreamu: zapisać
do `event_notifier_get_wfd()` zamiast do `file->fd`. Sprawdziłem tylko wariant z `EBADF`.

Przed łatką SeaBIOS zdążył obsłużyć 33 żądania, a FreeBSD wypisał
`vtblk1: 64MB (131072 512 byte sectors)`. Potem start urządzenia w kernelu padał na tym błędzie.

## 2. Dowód end to end (MEASURED)

Skrypt: `tests/vhost/run_s09.py`. Backend: `graphics/transport/vhost` (`opgpu-vhost`). Obraz:
OPENPROSPERO z S08 (`tools/qemu/run.sh`), TCG.

```
python3 tests/vhost/run_s09.py \
  --qemu ~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64 \
  --backend ~/src/orbkit-dev/obj/opgpu-vhost-target/release/opgpu-vhost
```

Scenariusz:

1. Host tworzy plik dysku 64 MiB; sektor 0 zawiera `OPGPU-S09-DISK-MAGIC`.
2. Gość widzi `vtbd1` (stockowy `vtblk(4)`).
3. Gość czyta sektor 0 przez `dd` i znajduje magiczny napis.
4. Gość zapisuje `written-by-guest-…` do sektora 1. Host sprawdza plik po zakończeniu.
5. Gość mierzy `dd` (opóźnienie i przepustowość).
6. Gość zapisuje znacznik do pliku w swojej pamięci. Backend szuka go w całej RAM gościa i
   wypisuje GPA.

Wynik (MEASURED, `~/src/orbkit-dev/obj/s09/run-full2.log`):

```
{'attach': True, 'read_magic': True, 'lat_us_per_512B_read': 72.0, 'seq_read_MBps': 290.9,
 'host_sees_guest_write': True}
opgpu-vhost: scan: "OPGPU-S09-GUEST-PAGE-MARKER" at guest-physical 0xd232000 (found in 0.239 s)
opgpu-vhost: front end disconnected; 36504 requests served
```

- Gość doszedł do `login:` z urządzeniem vhost-user podłączonym przez cały start.
- Backend obsłużył 36504 żądania: 33 z SeaBIOS, około 43 przy starcie kernela, reszta z `dd`.
- QEMU wysłało `SET_MEM_TABLE` trzy razy (start, SeaBIOS, kernel).

## 3. Własny backend (MEASURED)

`graphics/transport/vhost` (Rust, BSD-2-Clause, tylko nasz kod, zależność `libc`). Około 640 linii:

- `mem.rs`: mapuje regiony z `SET_MEM_TABLE` (`mmap` `MAP_SHARED` na deskryptorze shm, z
  `mmap_offset`), tłumaczy GPA i adresy VA frontendu;
- `virtq.rs`: kolejka split: zdejmowanie łańcuchów deskryptorów z avail, zapis do used, bariery;
- `blk.rs`: minimalny virtio-blk na pliku hosta (IN, OUT, FLUSH, GET_ID);
- `main.rs`: protokół vhost-user na gnieździe UNIX, wątek na kolejkę (poll na kick, zapis do call),
  tryby `--bench` (odczyt całej RAM gościa) i `--scan TEXT` (szukanie strony gościa).

Obsługiwane komunikaty: GET/SET_FEATURES, GET/SET_PROTOCOL_FEATURES, SET_OWNER, GET_QUEUE_NUM,
SET_MEM_TABLE, SET_VRING_NUM/ADDR/BASE/KICK/CALL/ERR, GET_VRING_BASE, SET_VRING_ENABLE, GET_CONFIG,
SET_CONFIG.

Dwie pułapki z testów (MEASURED). Obie dotyczą każdego backendu, także przyszłego opgpu:

1. QEMU wysłało drugie `SET_MEM_TABLE` bez `GET_VRING_BASE`. Stary wątek kolejki czytał wtedy
   odmapowaną pamięć i backend padał (SIGSEGV). Poprawka: zatrzymać wątki przed zmianą mapy i
   uruchomić je ponownie na nowej mapie.
2. QEMU wymienia deskryptor call (`SET_VRING_CALL`) w trakcie pracy kolejki. Robi to przy
   maskowaniu przerwań i konfiguracji MSI-X (READ, `hw/virtio/vhost.c:1934-1936`). Wątek, który
   zapamiętał stary deskryptor, wysyłał przerwania donikąd. Gość wisiał na starcie po 35 żądaniach,
   bez `login:`. Poprawka: deskryptor call jest wspólny (`AtomicI32`) i czytany przy każdym
   powiadomieniu.

Dalej w kodzie zostaje: stare deskryptory call są celowo nie zamykane (wyścig z zapisem wątku), brak
`EVENT_IDX`, brak `INFLIGHT`, brak reconnect.

## 4. Pomiary (MEASURED, TCG, ten Mac)

| Pomiar | Wynik | Metoda |
|---|---|---|
| Odczyt całej RAM gościa przez backend | 11,84–13,60 GB/s (4,29 GB w 0,32–0,36 s) | `--bench`, odczyt `volatile` 8 B, 4 przebiegi |
| Odczyt 512 B przez kolejkę, w obie strony | 72 µs na żądanie | `dd if=/dev/vtbd1 bs=512 count=20000`: 1,44 s |
| Odczyt sekwencyjny | 291 MB/s | `dd bs=1m count=64`: 0,218 s |
| Znalezienie strony gościa po treści | 0,239 s na 4 GiB | `--scan` |

- Odczyt RAM gościa jest blisko przepustowości pamięci hosta, bo to zwykłe `mmap` tego samego
  obiektu shm. Nie ma kopiowania przez QEMU.
- 72 µs to górna granica pustego żądania. Zawiera: syscall `read` w gościu, GEOM, `vtblk`, zapis do
  rejestru notify (wyjście z TCG), potok kick, `poll` w backendzie, `pread` z pliku, potok call,
  wątek QEMU wstrzykujący MSI-X i przerwanie w gościu. Pustego żądania nie mierzyłem osobno; do tego
  potrzebne jest własne urządzenie (propozycja beada).
- 291 MB/s jest zaniżone przez backend: konfiguracja nie ogłasza `SEG_MAX` ani `SIZE_MAX`, więc
  `vtblk` dzieli 1 MiB na żądania po około 4 KiB (64 MiB dało około 16400 żądań, ASSUMED z licznika).
- W TCG koszt jest po stronie gościa. Backend obsługuje żądanie w mikrosekundach (ASSUMED, nie
  profilowałem).

## 5. Strona gościa

- **virtio-blk działa bez zmian w FreeBSD** (MEASURED): stockowy `vtblk(4)` przypina się do
  `vhost-user-test-device-pci` z `virtio-id=2`.
- **Własne ID urządzenia wymaga własnego sterownika** (READ). `virtio_pci` przypina się do każdego
  urządzenia virtio PCI. Sterownik potomny wybiera jednak urządzenie po typie
  (`VIRTIO_SIMPLE_PNPINFO`/`VIRTIO_SIMPLE_PROBE`, `sys/dev/virtio/virtio.h:79-89`;
  przykład: `sys/dev/virtio/block/virtio_blk.c:284`). Dla ID opgpu nic się nie przypnie, więc potrzebny
  jest mały moduł kernela `opgpu(4)` na API `virtio_*` i `virtqueue_*`. Rdzenia virtio nie trzeba
  zmieniać.
- **Ograniczenie ID** (READ): nowoczesny virtio PCI w FreeBSD akceptuje PCI device ID
  `0x1040`–`0x107F` (`sys/dev/virtio/pci/virtio_pci_var.h:43-44`, `virtio_pci_modern.c:259-267`),
  czyli ID virtio 0–63. ID opgpu musi mieścić się w tym zakresie.
- **Po stronie QEMU nic nie wymusza forka**, poza łatką z sekcji 1. `vhost-user-test-device-pci`
  przyjmuje dowolne `virtio-id`, `num_vqs` i `config_size`. Ma też BAR 4 na pamięć współdzieloną
  (`VIRTIO_DEVICE_PCI_SHMEM_BAR 4` w `hw/virtio/vhost-user-test-device-pci.c`), czego nie testowałem.
- Uwaga (READ): nazwa „test-device” sugeruje urządzenie testowe. W v11.1.2 jest budowane domyślnie
  (`default y`), ale upstream może je kiedyś zmienić. To ryzyko dla ADR-003.

## Kroki na Legionie

Na Linuksie QEMU z dystrybucji ma vhost-user i memfd, a kick idzie przez eventfd, więc łatka nie jest
potrzebna (ASSUMED, nie sprawdzałem).

1. `qemu-system-x86_64 -device help | grep vhost-user` (oczekiwane: `vhost-user-test-device-pci`,
   `vhost-user-blk-pci`).
2. Zbudować backend: `cd graphics/transport/vhost && cargo build --release`.
3. Uruchomić `tests/vhost/run_s09.py` ze stockowym QEMU i ścieżką do backendu. Zamienić w skrypcie
   `memory-backend-shm` na `memory-backend-memfd,share=on`, jeśli shm nie działa.
4. Porównać opóźnienie i przepustowość z KVM (`-accel kvm`) i z TCG.

## Pliki

- `graphics/transport/vhost/`: backend `opgpu-vhost`.
- `tests/vhost/run_s09.py`: scenariusz end to end.
- `tools/qemu/run.sh`: zmienna `QEMU`, `bootindex=0` dla dysku root.
- `tools/qemu/patches/vhost-user-kick-pipe.patch`: łatka QEMU.
- Logi: `~/src/orbkit-dev/obj/s09/` (console.log, backend.log), `~/src/orbkit-dev/logs/s09-*`.
