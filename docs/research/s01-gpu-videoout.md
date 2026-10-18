# S01: urządzenie GPU i VideoOut na PS4 11.00

Spike `op-5ry.5`. Data: 2026-10-17. Mac (M5 Pro), bez konsoli. Gałąź `spike/s01` od `020b36a`.

Oznaczenia:

- **MEASURED**: policzone na plikach (zrzuty DCB z konsoli, podsumowanie ATL-88) albo zapisany
  przebieg na konsoli.
- **READ**: przeczytane w lokalnej deasemblacji bibliotek 11.00 albo w źródłach (mesa-ps4).
- **ASSUMED**: wniosek, który nie został sprawdzony.

Źródła: `libSceGnmDriver.sprx`, `libSceVideoOut.sprx` i `libkernel.sprx` z
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`. Deasemblację zrobiłem lokalnie
(`llvm-objdump` na segmencie tekstu, offset w pliku = adres + 0x4000). Adresy poniżej to adresy
wirtualne danej biblioteki i służą tylko jako odnośniki. Nie ma tu kodu ani bajtów Sony, tylko
opis zachowania własnymi słowami. Podsumowanie ATL-88 etap 1:
`~/src/orbkit-dev/obj/atl88-summary` (orbdata `e003052`).

## Wynik w skrócie

**Kernel interpretuje PM4 częściowo.** Dostaje od userspace tablicę 4-słowowych pakietów
`INDIRECT_BUFFER` (0x3F, DCB) i `INDIRECT_BUFFER_CONST` (0x33, CCB). Pakiety buduje
libSceGnmDriver na stosie, przy każdym submicie (READ). Zawartości DCB kernel nie dostaje i nie
musi czytać. Strumień kończy userspace:

- `EVENT_WRITE_EOP` z przerwaniem jest w DCB od libSceGnm (MEASURED na zrzutach z konsoli);
- flip i etykietę flipu wpisuje libSceGnmDriver w miejsce zarezerwowanego `NOP` przed submitem
  (READ, zgodne ze zrzutami).

Kolejki compute kernela w ogóle omijają: userspace pisze ring i dzwoni doorbellem przez stronę
zmapowaną z `/dev/gc` (READ).

Co z tego wynika dla `gc`: musi dekodować i walidować pakiety IB (nagłówek, adres, rozmiar, bity
niezdefiniowane), a nie strumień. Zdanie z rozdziału 09 „Kernel nie interpretuje PM4” jest prawie
prawdziwe. Doprecyzowanie jest w punkcie 7.

**Zmiana protokołu: tak, mała dla grafiki, nowa dla compute i VideoOut.**

- `SUBMIT` dostaje listę par CCB/DCB w kolejności userspace i token flipu.
- `FLIP` dostaje `flip_mode` i indeks −1 (wygaszenie).
- `MAP` musi objąć wspólny obszar `/dev/dce`, bo etykiety flipu tam leżą.
- Dochodzą `QUEUE_MAP`/`QUEUE_UNMAP` dla compute oraz strona doorbelli jako wspólna pamięć.
- `LABEL` dostaje pole mówiące, czy EOP prosił o przerwanie.

Szczegóły w punkcie 6.

## 1. Urządzenia

| Urządzenie | Kto otwiera | Jak | Do czego |
|---|---|---|---|
| `/dev/gc` | libSceGnmDriver, miejsca 0x555e, 0x56ea, 0x578d, 0x63fc | `open("/dev/gc", O_RDWR)`, fd w globalnej 0x100dc (READ) | submity, kolejki compute, doorbelle, stan GPU |
| `/dev/dce` | libSceVideoOut, sub_28f0 (miejsce 0x2906, przez sub_2a70) | `O_RDWR`, raz na proces; fd w 0x1c034, kopia w porcie +0x430 (READ) | porty wyjścia, bufory, flip, status, wspólny obszar etykiet |
| `/dev/dipsw` | libSceVideoOut | ioctl 0x40048806…0x40088809 (READ) | przełączniki konfiguracji (debug), poza ścieżką obrazu |
| `/dev/dmem%d` | libkernel (`sceKernelAllocateDirectMemory` 0x175d0) | otwierane raz, fd w 0x58038 (READ) | przydział direct memory, ioctl 0xc0288001 |

Ścieżki podaję jako READ: to stringi przy `lea` przed wywołaniem `open`. ATL-88 etap 3 (ścieżki
urządzeń, op-5ry.41) jeszcze ich nie ma.

Mapowania z `/dev/gc` (READ):

- `mmap(0xfe0200000, 0x4000, prot 0x22, MAP_SHARED, gc, 0)`, nazwa „SceGnmDingDong”, adres w
  0x10500. To strona doorbelli (punkt 4).
- Obszar debug 0x80000 przez `sceKernelMapNamedSystemFlexibleMemory` („SceGnmGpuInfo”/
  „SceGnmDumpArea”, właściwość procesu „Sce.Debug:Gnm”). To nie jest ścieżka obrazu.

Mapowanie z `/dev/dce` (READ, sub_580 i 0xae37):

- `mmap(0, size, prot 0x33, MAP_SHARED, dce, offset)`. `offset` i `size` daje podkomenda 9
  żądania 0xc0308203 (albo, dla innego rodzaju portu, odpowiedź ioctl 0xc0588212 na +0x8/+0x10).
- prot 0x33 to CPU RW i GPU RW. Baza trafia do portu +0x428.
- Tam leżą etykiety flipów: `sceVideoOutGetBufferLabelAddress` zwraca adres w tym obszarze, a
  podkomenda 0x1f rejestruje bazę + 0xa0 (ASSUMED: to adres etykiet).

## 2. Ioctl według eksportów

Podsumowanie ATL-88 przypisuje libSceGnmDriver tylko jeden ioctl (0xc030811e), a libSceVideoOut
żadnego (MEASURED w podsumowaniu). Obie biblioteki wołają `ioctl` przez PLT, poza zasięgiem
etapu 1. Poniższe tabele są więc z deasemblacji (READ): stała w `%esi` przed `call ioctl` i
wrapper, który ją wysyła. Kierunek wynika z kodowania FreeBSD (`sys/ioccom.h`): 0xc0 = IN/OUT, 0x40 = OUT
(`IOC_OUT`, kernel → userspace), 0x80 = IN (`IOC_IN`, userspace → kernel). Korekta z S02; pierwsza wersja
tej notatki miała kierunki odwrócone. Rozmiar to bity 16–28.

### 2.1 libSceGnmDriver → `/dev/gc` (grupa 0x81)

| Grupa | Eksport(y) | Ioctl | Rozmiar | Argument |
|---|---|---|---|---|
| submit | `sceGnmSubmitCommandBuffers[ForWorkload]` (0x11b0 → 0xf80 → sub_8b0) | 0xc0108102 | 16 | `{u32 queue, u32 count, u64 packets}`; `packets` to wskaźnik userspace na `count` × 16 B pakietów IB |
| submit + flip | `sceGnmSubmitAndFlipCommandBuffers[ForWorkload]` (0x1410 → sub_cb0, sub_8b0) | 0xc020810c | 32 | `{u32 queue, u32 count, u64 packets, u64 flip_token, u32 0, u32 pad}` |
| przed submitem | rodzaje 5 i 6 w sub_8b0, `sceGnmRequestFlipAndSubmitDone[ForWorkload]` | 0xc0088101 | 8 | `{u32 x, u32 0}`; `x` od sub_3860, który zawsze zwraca 0 |
| done / wait | `sceGnmSubmitDone` (0x1720) | 0xc0048116, potem 0xc004811d | 4 | `u32 0`; drugi dostaje bajt flagi |
| done / wait | każdy submit, gdy `*(*0x100e8) != 0` (`sceGnmAreSubmitsAllowed` czyta to samo słowo) | 0xc0048117 (sub_6250) | 4 | czeka, aż submity będą dozwolone |
| flush | `sceGnmFlushGarlic` | 0xc0048114 | 4 | `u32 0` |
| map compute queue | `sceGnmMapComputeQueue` | 0xc030810d (sub_5a30) | 48 | pipe, queue, VA ringu, VA wskaźnika odczytu, baza doorbella, log2 rozmiaru ringu |
| map compute queue | `sceGnmMapComputeQueueWithPriority` | 0xc030811a | 48 | jak wyżej + priorytet |
| map compute queue | `sceGnmUnmapComputeQueue` | 0xc00c810e | 12 | pipe, queue |
| ding-dong | `sceGnmDingDong` | brak (zapis do strony doorbelli); w trybie debug 0xc010811c | 16 | punkt 4 |
| stan | sub_59c0 (z sub_3c10) | 0xc010810b | 16 | wyjście, 16 B (bufor wstępnie 0xff) |
| inne | `sceGnmSetWaveLimitMultipliers` | 0xc030811e | 48 | jedyny w ATL-88 (MEASURED) |
| inne | Tca units | 0xc004811f | 4 | |
| inne | MipStats | 0xc0848119 | 132 | |
| inne | tylko przez tablice wskaźników funkcji | 0xc0088109, 0xc104810f, 0xc00c8110, 0xc0088111, 0xc0048113, 0xc0048115, 0xc008811b, 0xc0048118, 0xc0108120, 0xc018810a | | nie przypisane do eksportu |
| zdarzenia | `sceGnmAddEqEvent` / `DeleteEqEvent` | brak ioctl, `kevent` na kolejce procesu | | punkt 5 |

### 2.2 libSceVideoOut → `/dev/dce`

VideoOut woła operacje portu przez tablicę wtyczki. Tablica jest pod port→+8, statyczna baza
0x17fc8, wpisy od 0x18000 (READ):

| Slot | Funkcja | Eksport | Ioctl |
|---|---|---|---|
| +0x38 | 0x580 | `sceVideoOutOpen` | 0xc0308203 podkomendy 0 (otwarcie), 9 (obszar), 0x1f (rejestracja etykiet) + `mmap` |
| +0x50 | 0x1040 | `sceVideoOutRegisterBuffers` | 0xc0308207, 0xc0308206, 0xc0308203 |
| +0x60 | 0x1330 | `sceVideoOutSubmitFlip` | 0xc0488204 (sub_7770), bez EOP |
| +0x68 | 0x1430 | `sceVideoOutSubmitEopFlip` (woła go GnmDriver) | 0xc0488204 z EOP |
| +0x70 | 0x1550 | `sceVideoOutGetFlipStatus` | 0xc0308203 podkomenda 0xa |
| +0x90 | 0x1970 | `sceVideoOutGetResolutionStatus` | 0xc0308203 |
| — | 0xae37 i trzy inne miejsca | `sceVideoOutOpen` (inny rodzaj portu) | 0xc0588212, 88 B, potem `mmap` |
| — | | `sceVideoOutAddFlipEvent` / `AddVblankEvent` | brak ioctl, `kevent` |
| — | | stan konwersji kolorów / zdarzenie / CRC / coredump | 0xc0188213, 0x80088209, 0x80288208, 0x40808214 |

Układy (READ):

**0xc0308203, żądanie DCE (48 B):** `{u32 subcmd, u32 pad, u64 handle, u64 a, u64 b, u64 c,
u64 d}`.

- Podkomenda 0: otwarcie portu. `handle` = 0, `a` = argument z `sceVideoOutOpen` (rodzaj/indeks
  portu), `b` = 0, `c` = wskaźnik na wyjściowy uchwyt (port +0x438).
- Podkomenda 9: `a` = &offset, `b` = &rozmiar wspólnego obszaru.
- Podkomenda 0xa: status flipu. `a` = bufor, `b` = 0x48. Bufor zawiera `flipArg` (+0x00),
  licznik i czas procesu (+0x10), tsc (+0x20), bieżący bufor (+0x28), `gcQueueNum` (+0x30)
  i tsc submitu (+0x38). `flipPendingNum` to suma u32 z +0x2c, +0x30 i +0x34.
- Podkomenda 0x1f: `a` = 0xc, `b` = baza obszaru + 0xa0.

**0xc0488204, flip (72 B, sub_7770):**

| Offset | Pole |
|---|---|
| +0x00 | u64 uchwyt portu |
| +0x08 | u64 indeks bufora (rozszerzony ze znakiem; −1 = wygaszenie) |
| +0x10 | u32 `flipMode` (1…6) |
| +0x18 | u64 `flipArg` |
| +0x20 | u64 0 |
| +0x28 | u32 flaga EOP (wskaźnik EOP ≠ NULL) |
| +0x30 | u64 wskaźnik EOP (tu wraca token dla GnmDriver) |
| +0x38 | u64 0 |
| +0x40 | u64 wskaźnik na 16 B statusu wyjściowego |

Kod statusu: 0x58 = przyjęty, 0x23 = kolejka pełna (→ 0x80290012); porównywane są też 1 i 0xe.

**0xc0308206, rejestracja buforów (48 B, 0x72c1):** `{u64 handle, u32 start_index, u32
count/atrybut, u64 tablica adresów, u64 wskaźnik atrybutów, u32 flaga, u32 0}`.

**0xc0308207, atrybut bufora (48 B, 0x6a71):** uchwyt, potem bajty i pola atrybutu (format, tiling,
rozmiary) oraz pole −1. Dokładne role pól są otwarte (punkt 8).

**0xc0588212 (88 B):** wyzerowany, +0x04 = u32 z `sceVideoOutOpen`. Odpowiedź: +0x08 offset
`mmap`, +0x10 rozmiar.

### 2.3 libkernel (tylko ścieżki używane wyżej)

- `sceKernelAllocateDirectMemory` (0x175d0): ioctl 0xc0288001 na `/dev/dmem%d`, `{u64 start
  (wyjście: adres fizyczny), u64 end, u64 len, u64 align, u32 memType}` (READ). 0xc0288011 to
  wariant obok.
- `sceKernelMapNamedDirectMemory` osiąga syscalle 588 i 601 (MEASURED w ATL-88).
- `open`/`ioctl`/`mmap`/`kevent` to zwykłe syscalle 5/54/477/363.

## 3. Submit: co dokładnie dostaje kernel

sub_8b0 (READ):

1. Dla każdego bufora buduje na stosie (`alloca`, 16 B na pakiet, 2 pakiety na parę z CCB)
   pakiet IB:
   - słowo 0 to nagłówek: `0xC0023300` dla CCB, `0xC0023F00` dla DCB;
   - słowo 1 to adres, bity 31:0;
   - słowo 2 bity 7:0 to adres, bity 39:32;
   - słowo 3 bity 19:0 to rozmiar w bajtach / 4.
   - **Bity 31:8 słowa 2 i 31:20 słowa 3 GnmDriver zostawia takie, jakie były na stosie** (maska
     `0xFFF00000_FFFFFF00` na poprzedniej wartości). Kernel nie może ich więc traktować jako
     danych: musi je maskować albo nadpisywać (VMID, `VALID`, `CHAIN` w nomenklaturze CIK).
   - CCB idzie przed swoim DCB i tylko wtedy, gdy rozmiar CCB ≠ 0.
2. Rozmiary sprawdza 0xf80: każdy DCB i CCB ma < 0x3ffffd bajtów, czyli < 2^20 słów. Komunikat
   mówi „limited to (2*20)-1 DWORDS”. DCB nie może mieć rozmiaru 0. Błędy to 0x80d11000…
3. Rodzaj submitu wybiera ioctl: rodzaje {0, 2, 3, 5} idą do 0xc0108102, rodzaje {1, 4, 6} do
   0xc020810c z tokenem. Rodzaje 5 i 6 najpierw wysyłają 0xc0088101.
4. Pierwszy submit procesu (flaga 0x10078) wysyła najpierw bufor inicjujący sterownika z globalnych
   0x100b8/0x100c0, jako rodzaj 0.
5. `queue` (pierwsze pole) = drugi argument sub_8b0. W znanych wywołaniach to 0 (ring graficzny).

Kernel dostaje więc adresy i rozmiary w postaci pakietów PM4, nie pola struktury. Zawartości
buforów nie dostaje. Czy Sony kernel czyta DCB (np. szuka uprzywilejowanych rejestrów), tego nie
widać z userspace (ASSUMED: nie, bo nic w GnmDriver nie przygotowuje strumienia pod taki odczyt).
Eksperyment E2 sprawdza tylko pakiety.

## 4. Flip, etykiety i compute: co robi userspace

**Submit z flipem (READ, sub_cb0).**

1. Sprawdza, że w DCB na pozycji `rozmiar − 64` słów jest `NOP` `0xC03E1000` (63 słowa ciała).
   Drugie słowo tego `NOP` musi mieć magię z zakresu 0x68750777…0x68750781. Inaczej zwraca błąd
   „Cannot find 'prepareFlip packet'”.
2. Woła `sceVideoOutSubmitEopFlip(handle, index, flipMode, flipArg, &token)`. To ioctl 0xc0488204
   z flagą EOP, który zwraca token. Pełna kolejka daje 0x80290012.
3. Woła `sceVideoOutGetBufferLabelAddress`. Na miejsce rezerwy wpisuje `WRITE_DATA`
   (`0xC0033700`, sterowanie 0x500 = zapis do pamięci) wartości 1 do `etykieta + index × 8`.
   Resztę wypełnia `NOP` `0xC0391000` z markerem 0x68750776. Niektóre warianty dokładają
   `EVENT_WRITE_EOP` `0xC0044700` ze stałą z rodata 0x6a70.
4. Wysyła DCB przez 0xc020810c z tokenem.

**Zrzuty z konsoli zgadzają się z tym (MEASURED, `$UNEMUPS4/data/celeste-real-dcb`,
skrypt w scratchpadzie spike'u):**

- 600/600 DCB flipu (300 `flip`, 300 `flipwl`) ma `0xC03E1000` + 0x68750777 na pozycji
  `rozmiar − 64`.
- 590 z nich ma wewnątrz tej rezerwy, na `rozmiar − 59`, `0xC0391000` + 0x68750776. To dokładnie
  miejsce za 5-słowowym `WRITE_DATA`. Wypełnienie przygotowuje już libSceGnm, a GnmDriver
  nadpisuje tylko pierwsze 5 słów.
- 600/600 ma `EVENT_WRITE_EOP` w 16 słowach przed rezerwą. Przykład: `0x504`, …, `0x22000002`,
  czyli `INT_SEL = 2`, `DATA_SEL = 1`. Przerwanie EOP zamawia więc userspace.
- `dumps/scrape2`: 80/80 z rezerwą, 76 z wypełnieniem. `dumps/yellow-sky-scrape`: 315/315 i 301.
  To zrzuty unemups4, ale bufory zbudowała prawdziwa libSceGnm.

Zrzuty pochodzą sprzed łatki GnmDriver (rezerwa jest nienaruszona), więc nie pokazują, co poszło
do kernela. Kolejność z deasemblacji (łatka przed ioctl) jest READ.

**mesa-ps4 (READ, `src/amd/common/ac_orbis_drm.c`).** mesa składa własne zakończenie: dwa
`EVENT_WRITE_EOP` na gfx7 (pierwszy drenuje, drugi pisze bilet do etykiety ONION). Potem woła
`sceGnmSubmitCommandBuffers` i odpytuje etykietę z CPU. Na konsoli to działa (tak opisuje plik).
Kernel nie musi więc niczego dopisywać, żeby etykieta się ruszyła.

**Compute (READ).**

- `sceGnmMapComputeQueue` przekazuje kernelowi ring w pamięci użytkownika, adres wskaźnika
  odczytu i offset doorbella (0xc030810d).
- `sceGnmDingDong` robi `sfence` i zapisuje nowy offset zapisu bezpośrednio pod
  `*(tablica 0x10100[vqueue])`. Ten wskaźnik wskazuje do strony „SceGnmDingDong” z `/dev/gc`.
  Ioctl nie ma (poza trybem debug: 0xc010811c).
- Pakiety compute nie przechodzą więc przez kernel w żadnej postaci.

## 5. Zdarzenia

- `sceGnmAddEqEvent` i `sceVideoOutAddFlipEvent` rejestrują filtr przez `kevent` na kolejce
  procesu (READ). Osobnego ioctl rejestracji nie ma.
- Kernel musi powiązać przerwanie EOP z DCB procesu i flip DCE z jego kqueue (rozdział 06).
- Identyfikatory filtrów i dane zdarzenia to zakres S03 (ASSUMED).

## 6. Szkic protokołu względem `graphics/protocol/SPEC.md` (propozycja, SPEC nie zmieniony)

1. **`SUBMIT` 0x30** zostaje, ze zmianami:
   - `ib_count` to liczba pakietów, w kolejności od userspace (CCB, DCB, CCB, DCB…);
   - `kind` wynika z opcodu (0x3F → 0 DCB, 0x33 → 1 CCB);
   - `dwords` to bity 19:0 słowa 3; bity niezdefiniowane nie przechodzą;
   - limit „jeden DCB i jeden CCB” to ograniczenie runtime, nie kernela. Kernel przekazuje tyle
     par, ile przyszło, a runtime musi je wykonać po kolei.
   - `flags` bit 0 („flip follows”) zastępuje `u64 flip_token` po `submit_id` (0 = brak).
     Proponowany kształt: `u32 ctx, u32 queue, u64 submit_id, u64 flip_token, u32 flags, u32
     ib_count, {u64 va, u32 dwords, u32 kind}[]`.
   - Pierwszy bufor procesu (inicjujący GnmDriver) jest zwykłym submitem; runtime nie dostaje go
     osobno.
2. **`FLIP` 0x31** dostaje `u32 flip_mode` i dopuszcza `buffer_index = 0xffffffff`
   (wygaszenie). Kernel wysyła go:
   - przy EOP-flipie: dopiero po `SUBMIT` niosącym token, z `submit_id` tego submitu;
   - przy zwykłym `sceVideoOutSubmitFlip`: z `submit_id = 0`.
   Etykietę flipu pisze `WRITE_DATA` w DCB, więc wykonuje ją runtime jak każdy inny PM4.
3. **Obszar `/dev/dce`** idzie do runtime jako zwykły `MAP` (attr CPU-RW, GPU-RW). Etykiety flipu
   leżą w nim, a `WRITE_DATA` celuje w niego. Bez tego runtime nie ma gdzie zapisać etykiety.
4. **Nowe, dla compute:**
   - `QUEUE_MAP 0x32`: `u32 ctx, u32 queue, u32 pipe, u32 slot, u32 priority, u32 ring_log2,
     u64 ring_va, u64 rptr_va, u64 doorbell_offset`;
   - `QUEUE_UNMAP 0x34`: `u32 ctx, u32 queue`.
   Strona doorbelli (16 KiB z `mmap` na `/dev/gc`) to pamięć wspólna kernela i runtime
   (`MAP.backing`). Runtime ją odpytuje albo dostaje powiadomienie z transportu.
   Alternatywa to kernel łapiący zapisy (fault na każdy ding-dong) i wysyłający
   `DOORBELL 0x33 {u32 ctx, u32 queue, u32 wptr}`. Pierwszy wariant jest szybszy (ASSUMED).
   Rozstrzygnie to S10 (dirty tracking) i pomiar kosztu.
5. **`LABEL` 0x50** dostaje `u32 int_sel` (pole `INT_SEL` z EOP). Kernel podnosi zdarzenie
   kqueue tylko wtedy, gdy EOP prosił o przerwanie. Celeste zawsze prosi (`INT_SEL = 2`).
6. **`SUBMIT_DONE` 0x51:** nazwa koliduje z `sceGnmSubmitDone`, który jest ioctl 0xc0048116
   i oznacza punkt zawieszenia systemu, a nie zakończenie pracy. Proponuję zmienić nazwę 0x51 na
   `SUBMIT_COMPLETE`. `sceGnmSubmitDone` (0xc0048116, 0xc004811d) i bramkę „submity dozwolone”
   (0xc0048117) kernel obsługuje sam, bez komunikatu (ASSUMED).
7. **`VIDEOOUT_REGISTER` 0x40** zostaje. Kernel buduje go z 0xc0308206 i 0xc0308207. Pola
   atrybutu trzeba jeszcze dopasować (punkt 8).

Otwarty punkt SPEC „The exact submit ioctl and what it carries (S01)” jest tym samym zamknięty:
odpowiedzią są punkty 2.1 i 3.

## 7. Co musi walidować `gc` i konflikty z architekturą

Walidacja w `sys/compat/orbis/dev/gc` (wniosek z punktów 3 i 4; kara: `EINVAL` dla ioctl, nie
`ERROR` od runtime):

- `queue` w zakresie kolejek, które proces ma (0 = graficzna);
- `count` > 0 i ograniczony. GnmDriver ma limit tylko przez stos, więc ASSUMED limit kernela,
  np. 2 × 64;
- nagłówek każdego pakietu: dokładnie `0xC0023F00` albo `0xC0023300`;
- adres wyrównany do 4 B, 40 bitów; zakres `[va, va + 4 × dwords)` w całości w mapowaniu procesu
  z GPU-R;
- `dwords` w 1…2^20 − 1;
- bity słowa 2 [31:8] i słowa 3 [31:20] maskowane, nie odrzucane (GnmDriver zostawia tam
  śmieci);
- token flipu wydany przez `dce` temu procesowi i nieużyty;
- dla `QUEUE_MAP`: ring i `rptr` w mapowaniach procesu z GPU-RW, rozmiar potęgą dwójki, slot
  doorbella w stronie procesu.

Zawartości DCB `gc` nie czyta. Zły strumień wraca od runtime jako `ERROR` (jak w SPEC).

Konflikty z rozdziałem 09 (do decyzji koordynatora, nie zmieniałem `docs/architecture/`):

1. „Kernel nie interpretuje PM4” proponuję zamienić na: „Kernel dekoduje tylko 4-słowowe pakiety
   `INDIRECT_BUFFER(_CONST)`, które przekazuje libSceGnmDriver (adres, rozmiar, rodzaj; bity
   niezdefiniowane maskuje). Strumienia nie czyta”.
2. „libSceGnmDriver składa PM4 (DCB)”: strumień składa libSceGnm w procesie. GnmDriver buduje
   pakiety IB, łata rezerwę flipu i wysyła ioctl.
3. Diagram nie ma `/dev/dce`. VideoOut to osobne urządzenie z własnym ioctl, `mmap` i tokenem
   łączonym z submitem `gc`. Kernel potrzebuje sterownika `dce` obok `gc`; oba muszą wspólnie
   obsłużyć EOP-flip.
4. Kolejki compute omijają ioctl submitu. Ścieżka „ioctl submitu / flipu” nie obejmuje compute:
   potrzebna jest strona doorbelli współdzielona z runtime.

## 8. Otwarte pytania

1. Czy Sony kernel maskuje, czy odrzuca bity niezdefiniowane pakietu IB (E2 S3).
2. Czy sprawdza opcode pakietu i adres względem procesu (E1 G6, E2 S5, S6).
3. Pełne role pól 0xc0308207 i 0xc0308206 (format, tiling, pitch) względem `VIDEOOUT_REGISTER`.
4. Znaczenie 0xc0088101 (stała 0 od sub_3860) i różnica rodzajów submitu 2/3/5 vs 0.
5. Co zwraca 0xc010810b (16 B; E1 G2).
6. Układ 0xc030810d bajt po bajcie i semantyka doorbella (odpytywanie czy przerwanie) — potrzebny
   osobny eksperyment z ringiem compute.
7. Identyfikatory filtrów kqueue dla EOP i flipu (S03).
8. Ioctl dostępne tylko przez tablice wskaźników (0xc0088109, 0xc104810f…): kto je woła.

## 9. Eksperymenty na konsolę (`tests/experiments/`, oczekiwane wyniki puste)

Wszystkie budują się regułami ps4-abi: te same `PAYLOAD_CFLAGS`, runtime, `payload.ld` i
sprawdzenia „bez relokacji, bez bajtów zapisywalnych”. Sprawdziłem to funkcją `build_payload`
z `tests/orbis/build.py` (MEASURED: 11 504, 12 248 i 11 552 B). Do listy obrazu VM ich nie
dodałem, bo VM nie ma `/dev/gc` ani `/dev/dce`. To eksperymenty tylko na konsolę.

- `s01_common.h`: syscall z sześcioma argumentami i układy z punktów 2 i 3.
- `s01_gc_probe.c` (E1): `open("/dev/gc")`, 0xc010810b (16 B wyjścia), 0xc0088101,
  `mmap` strony doorbelli, submit z `count` 0, submit jednego pakietu `NOP` (sprawdzenie
  opcodu), `queue` 7, nieznana komenda, `SubmitDone`. Do GPU trafia co najwyżej jeden `NOP`.
- `s01_gc_submit.c` (E2): direct memory przez eksporty libkernel, DCB z jednym `WRITE_DATA`
  i odpytywanie etykiety:
  - S2: submit jak GnmDriver;
  - S3: z ustawionymi bitami niezdefiniowanymi;
  - S4: 0xc020810c z tokenem 0;
  - S5: sam CCB;
  - S6 (ostatni): IB spoza procesu.
  ⚠ S2–S6 dają GPU pracę; S6 może zawiesić GPU.
- `s01_dce_probe.c` (E3): `open("/dev/dce")`, otwarcie portu (podkomenda 0), wspólny obszar
  (podkomenda 9 i `mmap`), status flipu, flip wygaszający (indeks −1, `flipArg` 0x5301) i status
  po nim.

Kroki na konsoli: zbudować `build_payload`-em (albo `ps4-abi run` po skopiowaniu pliku do
`hardware/experiments/`), wysłać, zapisać wynik do `<nazwa>.expected`. Kolejność: E1, E3, na końcu
E2, na konsoli, którą można zrestartować.

## Kroki na Legionie

Brak. Spike nie zmienia kernela ani testów VM.

## Czas

Około 4 godzin przy limicie 7 dni.
