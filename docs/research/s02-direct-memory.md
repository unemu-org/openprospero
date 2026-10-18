# S02: direct memory i flexible memory na PS4 11.00

Spike `op-5ry.6`. Data: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
gałąź `spike/s02` od `b2c1425`.

Oznaczenia:

- **MEASURED**: pomiar (orbsdk na konsoli, ATL-88, przebieg VM).
- **READ**: przeczytane w lokalnej deasemblacji `libkernel.sprx` 11.00 albo w źródłach FreeBSD.
- **ASSUMED**: wniosek, który nie został sprawdzony.

Adresy to adresy wirtualne `libkernel.sprx` 11.00 i służą tylko jako odnośniki. Opis jest własnymi
słowami, bez kodu i bajtów Sony.

## Wynik w skrócie

**Direct memory w całości z `sys/compat`: tak.** Haka w `vm` nie potrzeba. Hipoteza spike'u się
potwierdza:

- przydział, zwolnienie i zapytania to ioctl na `/dev/dmem0..2` (READ);
- mapowanie to zwykłe `mmap` (477) na fd tego urządzenia z offsetem = „fizycznym” początkiem
  przydziału (READ);
- typ pamięci jest atrybutem przydziału.

Prototyp (`sys/compat/sce/sce_dmem.c`, `sce_vm.c`) używa tylko KPI FreeBSD: `cdevsw`
z `d_mmap_single`, `vm_pager_allocate(OBJT_PHYS)`, `vm_object_set_memattr`, `vm_map_remove`
i `vm_object_page_remove`.

**Budżet flexible memory: 448 MiB, ASSUMED.**

- To wartość z unemups4.
- Zgadza się z 439 MiB wolnymi przy `main`, które orbsdk zmierzył przez
  `sceKernelAvailableFlexibleMemorySize` (MEASURED).
- Wartości całkowitej nikt nie zmierzył; robi to eksperyment E2.

**VM:** `tests/orbis/run.py` daje **35/35** (MEASURED). To 34 dotychczasowe sprawdzenia i obraz
`dmem` z 46 sprawdzeniami. Dwa stare sprawdzenia zmieniły oczekiwanie, bo bity Sony mają teraz
znaczenie (punkt 6).

## 1. Inicjalizacja (READ, funkcja jednorazowa 0x16ff0)

Każda funkcja direct memory woła najpierw `pthread_once` z funkcją 0x16ff0. Ta funkcja robi kolejno:

1. Przez `sysctlnametomib` zapamiętuje MIB-y `vm.ps4dev.trcmem_total` i `vm.ps4dev.trcmem_avail`
   (pamięć trace). Brak nie jest błędem.
2. Woła **586** z argumentem −1. Wynik (0…2) to „kontener” direct memory procesu; zapisuje go
   w 0x5803c. Błąd: komunikat „failed to choose direct memory pool” i `exit(1)`.
3. Otwiera `/dev/dmem0`, `/dev/dmem1` i `/dev/dmem2` (`O_RDWR`), wszystkie trzy. Fd o numerze
   kontenera staje się głównym fd (0x58038). Błąd otwarcia głównego: „failed to open default
   direct memory device” i `exit(1)`.
4. ioctl **0x4008800a** (8 B wyjścia) na głównym fd daje rozmiar puli. Zwraca go
   `sceKernelGetDirectMemorySize`. Na konsoli to 0x120000000 (MEASURED, orbsdk doc-8). Błąd:
   „failed to initialize direct memory” i `exit(1)`.
5. `blockpool_open` (653). Błąd daje tylko komunikat.

Wniosek: libkernel nie wystartuje bez 586 i bez trzech urządzeń `/dev/dmem0..2`.

## 2. ioctl urządzeń dmem (READ)

Grupa 0x80. Kierunek według FreeBSD: 0xc0 = in/out, 0x80 = in, 0x40 = out (punkt 7).

| Komenda | Eksport | Argument |
|---|---|---|
| 0xc0288001 | `sceKernelAllocateDirectMemory` (0x175d0), `AllocateTraceDirectMemory` | `{u64 start (wyjście: offset „fizyczny”), u64 end, u64 len, u64 align, u32 type}`; libkernel niczego nie sprawdza, wszystko waliduje kernel |
| 0xc0288011 | `AllocateMainDirectMemory` | ten sam układ (ASSUMED) |
| 0xc0288010 | `AllocateDirectMemoryForMiniApp` | ten sam układ (ASSUMED) |
| 0x80108002 | `ReleaseDirectMemory` (0x17800) | `{u64 start, u64 len}` |
| 0x80108015 | `CheckedReleaseDirectMemory` (0x17890) | `{u64 start, u64 len}` |
| 0xc0208004 | `GetDirectMemoryType` (0x17c50) | `{u64 offset; wyjście: u64 start, u64 end, u32 type}`. errno 2 → 0x80020002, 22 → 0x80020016 |
| 0xc0208016 | `AvailableDirectMemorySize` (0x18fa0) | `{u64 start (wyjście: offset), u64 end, u64 align, u64 size (wyjście)}` |
| 0x80288012 | `DirectMemoryQuery` (0x18b20), `…ForId` | `{u32 kontener, u32 flags, u32 0, u64 offset, u64 wskaźnik info, u64 rozmiar info}`; kernel zapisuje info przez wskaźnik |
| 0x4008800a | `GetDirectMemorySize` (inicjalizacja) | `u64` wyjście |
| 0xc018800d | (0x18710) | `{u64, u64, u32}` |
| 0xc018800e | `Suspend/ResumeDirectMemoryRelease` | 24 B |
| 0xc018800f | `ProtectDirectMemory[ForPID]` | 24 B |
| 0xc010801a, 0x2000800b | `ReserveSystemDirectMemory`, `ClearGameDirectMemory` | poza zakresem gry |

## 3. Mapowanie direct memory (READ, wspólna funkcja 0x17990)

`sceKernelMapDirectMemory(addr*, len, prot, flags, start, align)` i `MapNamedDirectMemory` (to
samo, potem **588** z nazwą) wołają 0x17990 z numerem kontenera. Ta funkcja:

- zwraca 0x80020016, gdy:
  - kontener > 2;
  - flagi zawierają coś spoza `0x10 | 0x80 | 0x400 | 0x200000 | 0x400000`;
  - `align` nie jest potęgą dwójki;
  - `prot` zawiera coś spoza `0x37` (CPU R/W/X, GPU R/W);
  - którekolwiek z `addr`, `len`, `start`, `align` nie jest wyrównane do 16 KiB;
- przy `MAP_FIXED` i `addr = 0`:
  - nowszy SDK (wersja > 0x16fffff) dostaje 0x80020016;
  - starszy dostaje ostrzeżenie „map(addr=0, flags=MAP_FIXED)”, a flaga zostaje zdjęta;
- przy `addr = 0` jako podpowiedź podaje:
  - 0x880000000, gdy kod wywołującego leży w oknie 0x8_0000_0000 (adres powrotu);
  - w przeciwnym razie 0x200000000;
  - 0, gdy ustawiony jest bit w globalnej 0x8e488;
- zdejmuje bit 0x400 (to flaga samego libkernel);
- dokłada `MAP_SHARED` i `MAP_ALIGNED(log2(max(align, 16 KiB)))`;
- woła **`mmap(477)` na fd dmem z `offset = start`**:
  - offsety 0x3000000000…0x301fffffff idą przez fd `/dev/dmem2`;
  - wszystkie inne przez fd kontenera;
- w kontenerze 1 (pod kilkoma warunkami) idzie inną drogą: `sceKernelMapDirectMemory2` → **628**
  (`mmap_dmem`, z typem pamięci w argumencie).

Hipoteza spike'u potwierdza się: direct memory to ioctl urządzenia plus zwykłe `mmap` z fd tego
urządzenia. Typ pamięci jest atrybutem przydziału (ioctl), nie mapowania. Zmienia go dopiero
`sceKernelMtypeprotect` (379).

## 4. Flexible memory (READ, MEASURED)

- `sceKernelMapFlexibleMemory(addr*, len, prot, flags)` (0x17340):
  - `len` ≥ 16 KiB i wyrównana do 16 KiB;
  - flagi tylko z `0x10 | 0x80 | 0x400000`, `prot` tylko z `0x37`; inaczej 0x80020016;
  - podpowiedzi adresu jak wyżej;
  - wywołanie to `mmap(hint, len, prot, flags | MAP_ANON, -1, 0)`, **bez `MAP_SHARED`
    i `MAP_PRIVATE`**.
- `sceKernelReleaseFlexibleMemory(addr, len)` (0x17450): wyrównanie do 16 KiB, potem
  **`madvise(addr, len, 5)`** (`MADV_FREE`). To nie jest `munmap`: mapowanie zostaje, a strony
  wracają do budżetu (ASSUMED: kernel Sony odejmuje je od budżetu).
- `MapNamedSystemFlexibleMemory` dokłada 0x2000 (`MAP_SYSTEM`, budżet systemowy).
- Budżet:
  - `sceKernelConfiguredFlexibleMemorySize` czyta sysctl `vm.budgets.mlock_total`;
  - `sceKernelAvailableFlexibleMemorySize` czyta `vm.budgets.mlock_avail`, odejmuje 1 MiB
    i zaokrągla w dół do 1 MiB.
- Liczby:
  - 439 MiB wolne przy `main` w każdym wariancie crt orbsdk (MEASURED, doc-19, przez
    `AvailableFlexibleMemorySize`);
  - jeden tytuł dostał łącznie 427008 KiB = 417 MiB (MEASURED, doc-25);
  - unemups4 przyjmuje 448 MiB (READ).
  Całość 448 MiB minus to, co zajmą biblioteki przed `main`, daje 439–440 MiB. Pasuje to do
  zaokrąglenia w `mlock_avail` (ASSUMED). Wartości `mlock_total` nikt nie zmierzył; E1 to robi.
- `sceKernelSetGameDirectMemoryLimit` zapisuje `kern.dmem.game_budget_limit`.

## 5. Pozostałe wywołania (READ)

| Eksport | Wywołanie |
|---|---|
| `sceKernelReserveVirtualRange(addr*, len, flags, align)` | `mmap(addr, len, 0, flags \| 0x101 \| MAP_ALIGNED, -1, 0)`; 0x100 to rezerwacja zakresu, odpowiednik `MAP_GUARD` FreeBSD |
| `sceKernelMtypeprotect` | 379, argumenty bez zmian |
| `sceKernelVirtualQuery` / `VirtualQueryAll` | 572 / 674, argumenty bez zmian |
| `sceKernelQueryMemoryProtection` | 547 |
| `sceKernelBatchMap[2]` | 548 |
| `sceKernelEnableDmemAliasing` / `…2` | 643 z argumentem 2 / 1 (inna kopia: 4) |
| `sceKernelMemoryPoolCommit/Decommit/Batch/Move` | 654 / 655 / 657 / 673 |
| `sceKernelMemoryPoolExpand` | ioctl 0xc020a801 na fd z 653: `{u64 len, u64 start (wyjście), u64 end, u32 MAP_ALIGNED}` |
| `sceKernelMemoryPoolGetBlockStats` | ioctl 0x4010a802 (16 B wyjścia) |
| `sceKernelJitCreateSharedMemory` / `…Alias` | 533 / 534 |

ATL-88 przypisuje rodzinie `sceKernel*DirectMemory` szeroki zbiór syscalli (open, ioctl, mmap
i wszystko, co osiąga inicjalizacja, MEASURED). Własnego syscalla przydziału nie ma: przydział to
ioctl.

## 6. Prototyp

### Pliki

| Plik | Zawartość |
|---|---|
| `compat/sce/sce_dmem.{c,h}` | urządzenia `/dev/dmem0..2`, pule, ioctl z punktu 2, `d_mmap_single`, 586, 643 |
| `compat/sce/sce_vm.c` | 477: tłumaczenie bitów Sony, budżet flexible; 73/74: zakresy i bity GPU; 572; sysctl `vm.budgets.mlock_*` |
| `compat/sce/sce_dynlib.{c,h}` | pola w `sce_proc`, zwalniane przy wyjściu i `exec` |
| `compat/orbis/syscalls.master` | 5 `open`, 54 `ioctl`, 75 `madvise` (FreeBSD), 572, 586, 643 (Sony) |
| `contracts/orbis/syscalls.toml` | rekordy 5, 54, 75, 572, 586, 643; opis 477 |
| `tests/orbis/images/dmem.c`, `run.py`, `build.py` | test VM |

### Projekt

- **Pula na proces i jednostkę.** Jednostka 0 ma 0x120000000 B, jednostki 1 i 2 są puste
  (ASSUMED). Przydziały to posortowana lista z granulacją 16 KiB. Wybór miejsca to first fit
  z wyrównaniem. `Available` zwraca największą wolną dziurę (ASSUMED).
- **Strony.** Jest jeden obiekt `OBJT_PHYS` na typ pamięci, na całą pulę, tworzony leniwie. Jego
  `memattr` to tryb cache typu: 3 (`WC_GARLIC`) → write-combining, reszta → write-back (ASSUMED
  dla typów innych niż 0, 3 i 10). Offset znaczy to samo w każdym obiekcie, a strony dostaje tylko
  obiekt typu przydziału. Fizycznej ciągłości nie ma. Rozdział 05 i tak mówi, że adres
  „fizyczny” to offset w puli, a runtime GPU czyta przez mapowania.
- **`d_mmap_single`:**
  - zakres musi leżeć w przydziałach jednego typu, inaczej `EINVAL` (ASSUMED);
  - drugie mapowanie tego samego zakresu bez 643 daje `EBUSY` (ASSUMED);
  - sprawdzenie idzie po wpisach mapy procesu z tym obiektem;
  - `vm_mmap_cdev` odrzuca `MAP_PRIVATE` (libkernel zawsze daje `MAP_SHARED`).
- **Zwolnienie:**
  - odmapowuje zakres z procesu (`vm_map_remove` po wpisach z obiektem puli);
  - usuwa strony, więc ponowny przydział czyta zera;
  - dzieli przydziały przy zwolnieniu środka;
  - `CheckedRelease` dziury daje `ENOENT`, zwykły `Release` dziury przechodzi (ASSUMED).
- **477, tłumaczenie bitów Sony:**
  - `prot` 0x10/0x20 (GPU) są zdejmowane i zapisywane w zakresach procesu dla eksportu `MAP`
    (rozdział 09);
  - 0x80 przy `MAP_FIXED` daje `MAP_EXCL`, bez niego jest pomijane;
  - 0x100 to `MAP_GUARD` (rezerwacja; zdejmowane są `SHARED`/`PRIVATE`/`ANON`);
  - 0x2000 to `MAP_SYSTEM`: mapowanie poza budżetem gry;
  - 0x200000 i 0x400000 są pomijane (ASSUMED: podpowiedzi rozmieszczenia).
- **Budżet:**
  - flexible = anonimowe, nie `MAP_GUARD`, nie `MAP_SYSTEM`;
  - przekroczenie daje `ENOMEM` (ASSUMED);
  - przy `MAP_FIXED` liczona jest różnica względem zastępowanych zakresów;
  - `munmap` (73) oddaje budżet;
  - `madvise(MADV_FREE)` (75) budżetu nie oddaje (ASSUMED; E2 B4 sprawdza konsolę);
  - wartość ustawia sysctl `debug.sce_flexible_budget`;
  - `vm.budgets.mlock_total`/`mlock_avail` pokazują ją procesowi.
- **572:**
  - wpis mapy pod adresem (z flagą 1: następny);
  - typ i bit „direct” z obiektu mapowania, więc to realny atrybut, a nie zapis;
  - bity GPU i „flexible” z zakresów procesu;
  - `committed` = nie `MAP_GUARD`; `stack` = `GROWS_DOWN`;
  - układ struktury (0x48 B) jest ASSUMED; E1 D3 wypisuje konsolowy.
- **586(−1)** zwraca 0 (ASSUMED). Ustawienie kontenera to `EPERM` z logiem.
- **643** włącza aliasowanie dla procesu, niezależnie od argumentu.

### Wynik w VM (MEASURED)

`tests/orbis/run.py`: **35/35**. „S02 dmem” to 46 sprawdzeń:

- 586, trzy urządzenia, rozmiar puli;
- przydział i jego błędy:
  - 4 KiB → `EINVAL`;
  - wyrównanie 4 KiB i 48 KiB → `EINVAL`;
  - typ 11 → `EINVAL`;
  - 8 GiB → `EAGAIN`;
- typ, zapytanie z flagą 1, `Available`;
- mapowanie z bitami GPU, odczyt i zapis, 572 (direct, typ 3 z obiektu, bity GPU, offset);
- aliasowanie: `EBUSY`, potem 643 i te same bajty pod drugim adresem;
- mapowanie dziury, przez dziurę i prywatne → `EINVAL`;
- zwolnienie odmapowuje, a ponowny przydział czyta zera;
- `CheckedRelease` dziury → `ENOENT`, podział przy zwolnieniu środka;
- budżet:
  - 448 MiB, a `mlock_avail` spada o 400 MiB;
  - kolejne 100 MiB → `ENOMEM`, ale z `MAP_SYSTEM` przechodzi;
  - `munmap` oddaje budżet;
- 0x80 + `MAP_FIXED` nad mapowaniem kończy się błędem;
- `madvise`;
- rezerwacja przez 0x100 jest „niezatwierdzona” w 572, a `MAP_FIXED` w niej działa.

Zmienione oczekiwania starych sprawdzeń (bity Sony mają teraz znaczenie):

- `syscalls.c` sprawdza nieznany bit `prot` 0x40 zamiast 0x10;
- `run.py` szuka „unsupported mmap: prot 0x41”;
- `pages.c` sprawdza, że 0x2000 (`MAP_SYSTEM`) mapuje.

### Czego nie ma

- 379 `mtypeprotect` (zmiana typu wymaga przeniesienia stron między obiektami).
- 588 nazwy zakresów, 628 `mmap_dmem`, 547/548, pule pamięci 653–657/673.
- Ioctl `0xc0288010`/`11`, `0xc018800d..f` i trace memory.
- Pula wspólna dla `fork` (dziecko dziedziczy mapowanie `MAP_SHARED`, a zwolnienie u rodzica
  usuwa strony bez odmapowania u dziecka).
- Sprawdzenie budżetu nie jest atomowe z `kern_mmap` dla dwóch wątków.

## 7. Korekta S01

W `docs/research/s01-gpu-videoout.md` legenda kierunku ioctl jest odwrócona. W FreeBSD
`IOC_OUT` = 0x40000000 (kernel kopiuje do użytkownika), a `IOC_IN` = 0x80000000. Poprawnie jest
więc: 0xc0 = in/out, **0x80 = in, 0x40 = out**. Przykłady z S02: 0x4008800a (rozmiar puli,
wyjście) i 0x80108002 (zwolnienie, wejście). Tabele S01 z numerami komend są poprawne. Zmienia
się tylko opis kierunku.

## 8. Eksperymenty na konsolę

Budują się regułami ps4-abi (`build_payload`; MEASURED: 12 424 i 11 320 B, bez relokacji i bez
bajtów zapisywalnych).

- `s02_dmem.c` (E1):
  - D1: 586(−1) i rozmiar puli;
  - D2: kody błędów przydziału (4 KiB, wyrównanie 4 KiB i 48 KiB, typ 11, 8 GiB, start 4 KiB);
  - D3: przydział typu 3, mapowanie 0x33, surowe 9 qwordów z 572;
  - D4: drugie mapowanie bez aliasowania;
  - D5: typ dziury, `CheckedRelease` dziury, `Query` z flagą 1;
  - D6: zwolnienie mapowanego zakresu, 572 po nim, zera po ponownym przydziale.
- `s02_budget.c` (E2):
  - B1: `Configured`/`Available`;
  - B2: `MapFlexibleMemory` po 16 MiB aż do błędu (zmierzony budżet i kod błędu);
  - B3: `MAP_SYSTEM` ponad budżet;
  - B4: czy `ReleaseFlexibleMemory` oddaje budżet.

Kolejność: E2, potem E1.

## 9. Otwarte pytania

1. Budżet flexible na 11.00 dla procesu homebrew i kod błędu po przekroczeniu (E2).
2. Kody błędów przydziału, mapowania i zwolnienia (E1 D2, D4, D5).
3. Czy zwolnienie odmapowuje (E1 D6) i czy `madvise(MADV_FREE)` oddaje budżet (E2 B4).
4. Układ 572 (E1 D3) i nazwy typów 1, 2, 4–9.
5. Który kontener dostaje gra (586) i co jest w pulach 1 i 2.
6. Znaczenie 0x200000 i 0x400000.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`.

## Czas

Około 4 godzin (łącznie z przerwanym pierwszym podejściem) przy limicie 4 dni.
