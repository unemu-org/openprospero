# 09 — Grafika

## Cel

Oryginalny libSceGnmDriver (później AGC) działa bez zmian. Kernel przekazuje jego submity jednym
protokołem do jednego procesu, runtime GPU (`opgpu`), który tłumaczy PM4 i shadery GCN na Vulkan.
W QEMU protokół idzie przez virtio i vhost-user, na bare metal przez kanał lokalny. Runtime jest ten
sam w obu trybach; zmienia się tylko transport i GPU pod spodem.

```
Proces Orbis: libSceGnmDriver składa PM4 (DCB) i shadery GCN w direct memory
   │ ioctl submitu / flipu
   ▼
sys/compat/orbis/gc: walidacja, kolejki, eksport mapowań VA → strona, przerwania fence
   │ protokół urządzenia GPU (jedna specyfikacja)
   ├── QEMU (M5): virtqueue + vhost-user, wspólna pamięć gościa i hosta
   └── bare metal (M8): kanał lokalny w systemie
   ▼
opgpu: dekoder PM4, rejestry cieni, GCN → SPIR-V, detiling, model zasobów, fence, flip
   ▼
Vulkan: MoltenVK na Macu · Linux bez ekranu w CI · RADV + drm-kmod amdgpu na bare metal
```

## Decyzje

- **GNM przed AGC.** M5 to GNM dla procesów Orbis (wymaga tylko M3). AGC i GUI PS5 to M7.
- **Kernel nie interpretuje treści PM4** (S01, `op-5ry.5`). Submit to ioctl na `/dev/gc` z listą
  16-bajtowych pakietów `INDIRECT_BUFFER` (0x3F, DCB) i `INDIRECT_BUFFER_CONST` (0x33, CCB), które buduje
  libSceGnmDriver. Sterownik `gc` dekoduje tylko te pakiety: nagłówek, 40-bitowy adres wyrównany do
  4 B, rozmiar 1..2^20−1 słów; **maskuje** niezdefiniowane bity (libSceGnmDriver zostawia w nich śmieci
  ze stosu) i sprawdza, czy zakres leży w mapowaniach procesu czytelnych dla GPU. Treści DCB nigdy nie
  czyta: EOP, etykietę flipu i pakiety flipu pisze userspace. Dekodowanie jest w `opgpu`.
- **Jeden protokół, niezależny od transportu.** Wersja 1 jest w `graphics/protocol/SPEC.md` i to ona
  jest źródłem układu komunikatów (S11, S01, utwardzenie `op-bmr.25`). Kernel → runtime: `MAP`/`UNMAP`/
  `ATTR`/`DIRTY` (atrybut MAP oznacza też obszar etykiet `/dev/dce` i stronę doorbell), `SUBMIT` z
  uporządkowaną listą pakietów CCB/DCB i u64 `flip_token`, `FLIP` z `flip_mode` i indeksem −1 (blank),
  `QUEUE_MAP` 0x32 i `QUEUE_UNMAP` 0x34 (0x33 zarezerwowane na doorbell). Runtime → kernel: `LABEL` z
  `int_sel`, `SUBMIT_COMPLETE` 0x51, `ERROR` z kodami 1–6. Nagłówek niesie wersję 1. `HELLO` i
  zdarzenie wyjątku GPU przy martwym transporcie dochodzą w M5. Ta sama definicja służy dla virtio,
  kanału lokalnego i formatu zrzutu F4 (zrzut = te same komunikaty plus obrazy stron, oczekiwane
  odpowiedzi i obrazy referencyjne).
- **Runtime czyta pamięć procesu tylko przez tablicę `MAP`** (VA procesu → offset we wspólnym
  regionie). Nigdy nie zakłada, że VA procesu jest jego własnym VA: na macOS arm64 cały zakres
  poniżej 4 GiB jest zarezerwowany, a pliki wykonywalne Sony ładują się pod 0x400000; biblioteki
  hosta trafiają pod losowe adresy kolidujące z zakresami gościa (S11, pomiar).
- **GNM różni się od Mesa na kolejce graficznej:** używa `ACQUIRE_MEM` tam, gdzie ścieżka GFX7 w Mesa
  używa `SURFACE_SYNC`, a Celeste kopiuje przez `DMA_DATA` do `CP_DMA_READ_TAGS` bez zwiększania
  adresu (prawdopodobnie prefetch; do wyjaśnienia przy porcie wykonawcy).
- **Fence są wiernie zapisywane.** Runtime zapisuje etykietę EOP/EOS w pamięci procesu w chwili
  zakończenia pracy GPU i wysyła `LABEL`. Żadnych polityk per gra ani wstrzymywania etykiet.
- **Runtime GPU z unemups4.** Dekoder PM4 i rejestry cieni (`crates/gnm`), tiling (`core/tiling.rs`),
  interpreter i rekompilator GCN → SPIR-V (`crates/gcn`), backend Vulkan (`crates/gpu`, `ash`).
  Kod jest **przenoszony** do `graphics/` na licencji BSD, fragment po fragmencie, i każdy fragment
  przechodzi review przed merge, bo unemups4 powstał ze starszym modelem (ADR-007, ADR-008, przyjęte
  2026-10-17). Refaktor z S11 odbywa się w trakcie przenoszenia, nie w repo unemups4. Punkt wejścia zmienia się z HLE `sceGnmSubmit*` na
  komunikaty protokołu. S11 (`op-5ry.15`) pokazał, że crate'y GPU zależą od emulatora tylko przez
  około 8 globalnych punktów styku w `ps4-core`, a granica `Vec<BackendCmd>` między dekoderem a
  Vulkanem już istnieje. Wejdzie około 70 tys. linii kodu runtime (plus ~50 tys. testów); warunkiem
  jest refaktor w unemups4 rzędu 2–3 tys. linii: tłumaczenie adresów zamiast tożsamości, wąski trait
  pamięci, wierne etykiety (usunięcie `fence_policy` i ścieżek ratunkowych gier), render bez okna,
  podział `ps4-core`, poprawka buildu na macOS. Boczny kanał osadzonych shaderów HLE nie ma miejsca
  w protokole.
- **Jeden renderer: Vulkan.** Na Macu przez MoltenVK. Natywny Metal tylko wtedy, gdy pomiary pokażą,
  że MoltenVK jest wąskim gardłem.
- **Mac jest hostem M5.** GNM potrzebuje tylko procesu Orbis, więc TCG wystarcza do testów
  funkcjonalnych, a obraz trafia do okna. Legion uruchamia te same testy na KVM bez ekranu, z renderem
  do pliku i porównaniem obrazów.
- **Natywnie nie znaczy bez tłumaczenia.** Na bare metal CPU działa natywnie, ale PS4 to gfx7
  (Liverpool), a współczesne karty AMD to RDNA. Passthrough przy zgodnej generacji GPU (karta gfx7
  dla GNM, RDNA2 dla AGC) jest opcją po M8, poza planem.

## Ścieżka submitu

1. libSceGnm (biblioteka gry) pisze PM4 i shadery GCN do direct memory; CPU i GPU widzą te same
   adresy. libSceGnmDriver buduje z buforów pakiety IB i łata miejsce na flip.
2. Submit idzie przez ioctl. mesa-ps4 woła `sceGnmSubmitCommandBuffers` bez CCB; łańcuchy
   `IT_INDIRECT_BUFFER` spłaszcza, bo gfx7 nie ma IB3.
3. Kernel eksportuje mapowania stron GPU-visible z atrybutami (garlic/onion, WB/WC).
4. `opgpu` przechodzi po PM4, utrzymuje rejestry Liverpoola, przy draw buduje pipeline Vulkana,
   tłumaczy shadery z cache po hashu, zamienia deskryptory T#/V# na zasoby, wykonuje detiling.
5. `EVENT_WRITE_EOP` staje się fence Vulkana. Po sygnale `opgpu` zapisuje etykietę w pamięci procesu
   i wysyła „fence zakończony”; kernel wyzwala zdarzenie kqueue procesu (rozdział 06).
6. Flip połączony z submitem (S01): libSceGnmDriver znajduje w DCB rezerwację `prepareFlip` (NOP
   0xC03E1000 z magią 0x68750777–81, 64 słowa przed końcem; jest w 600/600 zrzutów Celeste),
   `sceVideoOutSubmitEopFlip` zgłasza flip na `/dev/dce` i zwraca token, pierwsze 5 słów rezerwacji
   staje się `WRITE_DATA` 1 do etykiety flipu w obszarze współdzielonym `/dev/dce`, a submit idzie
   z tokenem. Etykieta flipu żyje w pamięci `/dev/dce`, więc ten obszar musi być w tablicy `MAP`.
   `opgpu` prezentuje obraz: okno, plik albo KMS.
7. **Compute omija kernel:** `sceGnmMapComputeQueue` rejestruje kolejkę ioctlem, a `sceGnmDingDong`
   zapisuje wskaźnik zapisu wprost do 16-KiB strony doorbell zmapowanej z `/dev/gc`, bez syscalla.
   Strona doorbell musi być współdzielona z runtime; jak runtime zauważa zapis (odpytywanie albo
   ochrona zapisu strony), rozstrzyga eksperyment z kolejką compute.

## Transport: fakty z S09

- vhost-user na macOS działa: backend mapuje regiony z `SET_MEM_TABLE` przez `mmap(MAP_SHARED)`,
  czyta całą pamięć gościa z prędkością 11,8–13,6 GB/s, a żądanie 512 B przez kolejkę trwa w TCG
  najwyżej 72 µs (z syscallem gościa i GEOM; pusty komunikat nie był mierzony).
- Backend musi znosić dwie rzeczy, które QEMU robi w trakcie pracy: ponowne `SET_MEM_TABLE` bez
  `GET_VRING_BASE` (zatrzymać kolejki, przemapować, wznowić) i podmianę deskryptora `call` działającej
  kolejki (maskowanie, MSI-X).
- Urządzenie testowe ma BAR 4 z pamięcią współdzieloną; to kandydat na kanał sterty GPU (niesprawdzone).
- Pusty komunikat przez kolejkę opgpu (PING/PONG z `SPEC.md`) w TCG na Macu: mediana 45 µs, p99 81 µs
  z przerwaniem; 3–4 µs, gdy gość czeka aktywnie na kolejce used. Około 40 µs to dostarczenie
  przerwania; `EVENT_IDX` sam nie pomaga przy jednym żądaniu w locie. Backend odpytujący kolejkę
  (jeden rdzeń hosta na kolejkę) często odpowiada, zanim gość zaśnie (opgpu-ping).
- Sterownik używający `EVENT_IDX` musi ponownie uzbroić przerwania (`virtqueue_enable_intr`) przed
  każdym uśpieniem, inaczej backend przestaje je wysyłać.
- **Kanał komunikatów = kolejka virtio + bezpośredni odczyt pamięci gościa przez tablicę `MAP`.**
  BAR 4 urządzenia testowego działa na macOS (strony gościa zapisywane z ~2 GB/s, jak do zwykłej
  pamięci), ale wymaga dwóch obejść błędów QEMU i pliku na hoście, a wąskim gardłem w TCG są zapisy
  gościa, nie odczyt backendu (13–19 GB/s na zimno, ~70 GB/s na ciepło). BAR zostaje opcją na później
  (opgpu-vhost-robust).
- **Dostarczanie co najmniej raz, deduplikacja w kontrakcie protokołu.** Bez `INFLIGHT_SHMFD`
  (vhost-user-base go nie używa) QEMU po błędzie zatrzymania kolejki cofa `last_avail` do `used`, więc
  żądania mogą wrócić. Każde żądanie ma `seq`, a runtime pamięta odpowiedzi na ostatnie 64: starszy
  `seq` dostaje odpowiedź `STALE`, `seq` więcej niż 64 do przodu to `BAD_MESSAGE` bez zmiany stanu.
  Kernel zaczyna `seq` od 1 przy każdej inicjalizacji urządzenia, a runtime czyści okno, gdy pierścień
  startuje od indeksu 0. Runtime traktuje gościa jako wrogiego: każdy adres, długość i deskryptor jest
  sprawdzany (`docs/research/harden-opgpu.md`).
- **Brak restartu backendu na macOS.** QEMU nie zauważa śmierci backendu vhost-user, a reset urządzenia
  w gościu po jego śmierci kończy QEMU asercją. `opgpu(4)` ma limit czasu na żądanie i 8 slotów; gdy
  wszystkie wiszą, zgłasza „transport martwy” (`ENXIO`) i **nie resetuje urządzenia**. Kernel podaje
  procesom GPU błąd przez equeue. Odzyskanie w środowisku deweloperskim = restart VM. Nie dodajemy
  procesu pośredniczącego przed runtime GPU (ADR-010); wracamy do tego, jeśli Linux/KVM zachowa się
  tak samo, a restart runtime będzie potrzebny. Na bare metal transport jest lokalny i problem znika.

## Shadery: interpreter i rekompilator

- **Interpreter nie korzysta z odtwarzania struktury.** Wykonuje `cfg::Program` z licznikiem programu i
  warunkami całofalowymi, tak jak sprzęt. Drzewo regionów (`structurize`) i obniżanie EXEC per
  wywołanie należą tylko do rekompilatora GCN → SPIR-V. Dzięki temu test różnicowy interpreter /
  rekompilator łapie też błędy strukturyzacji (port 6: interpreter unemups4 chodził po drzewie regionów
  i liczył VCCZ jako VCC & EXEC, co jest niezgodne z przewodnikiem ISA).
- **Wywołania zostają terminatorem `Call`:** interpreter wykonuje osobny program wywoływany, a
  rekompilator go wkleja albo emituje funkcję SPIR-V.
- **Rekompilator: jedno wywołanie SPIR-V na linię fali, operacje całofalowe jako nazwany błąd
  (port 8, `docs/research/port-gcn-spirv-design.md`).** GCN liczy falami po 64 linie, a GPU hosta M5
  (Apple M5 Pro, MoltenVK 1.4.2) ma podgrupy po 32 i **nie da się wymusić 64** (MEASURED):
  `requiredSubgroupSize = 64` jest przyjmowane i po cichu ignorowane, a etap wierzchołków nie ma
  podgrup wcale. Dlatego:
  - EXEC i VCC są predykatami linii; rozgałęzienia całofalowe obniża drzewo regionów;
  - operacje czytające maskę fali jako wartość albo przenoszące dane między liniami (`v_readlane`,
    ballot do pary SGPR, permutacje) to nazwany błąd. W korpusach prawie ich nie ma: unemups4 tylko
    `s_wqm_b64` w 3 pixel shaderach (obniżane dokładnie przez helper invocations), LLVM 0;
  - operacje quad mapujemy na operacje quad SPIR-V (działają we wszystkich etapach);
  - emulację 64 linii (dwie podgrupy po 32 + pamięć grupy roboczej, ×2,6 kosztu w pomiarze) dodajemy
    tylko w compute i dopiero, gdy wymaga jej shader gry;
  - nigdy nie polegamy na `requiredSubgroupSize = 64`.
  Kawałki portu 8a–8f, każdy osobno do review, z wyrocznią `spirv-val` i testem różnicowym z
  interpreterem przez mały runner compute w `ash` bez okna.
- **Arytmetyka zmiennoprzecinkowa hosta różni się od GCN (port 8a, S21 (`op-5ry.53`),
  `docs/research/s21-metal-float.md`; MEASURED na M5 Pro / MoltenVK 1.4.2).** Host f32 zawsze spłaszcza
  denormale na wejściu i wyjściu, kanonizuje NaN, liczy w RTE i daje `0 * −1 = +0`, choć deklaruje
  zachowanie znaku zera. Ustawienia float-controls i fast math niczego nie zmieniają. f16 zachowuje
  denormale. **f64 nie ma** (`shaderFloat64 = false`). Polityka VALU (8b):
  - MODE gier z korpusów (FLOAT_MODE 0xC0, DX10_CLAMP = 1, IEEE = 0, czyli każdy zapis w zrzutach poza
    64 zapisami CS w LN) liczy natywnie, z poprawką znaku zera (koszt ×1,07);
  - tryby, w których GCN zachowuje denormale f32, idą przez strażnika i soft float na liczbach
    całkowitych (bitowo zgodny z CPU; ×1,86 na zwykłych danych, ×10,6 na danych pełnych denormali);
  - RTZ, IEEE = 1 i operacje f64 to nazwany błąd; soft f64 na `Int64` jest możliwy później;
  - bity NaN (decyzja właściciela 2026-10-18): domyślnie zachowane jak na GCN, przez poprawkę w
    shaderze (×1,27); jeden globalny przełącznik runtime wybiera nazwane odstępstwo (NaN z bitami
    hosta) do pomiarów wydajności. Przełącznik nie jest ustawieniem per gra (zasada S11) i każdy
    raport testu podaje, w którym trybie działał.
  Nigdy nie przyjmujemy po cichu zachowania hosta.
- **Drabina kompilacji shadera (S21).** Kompilator Metal (backend AGX Apple, nie MoltenVK) wywraca się
  przy ponad ~135 jednocześnie żywych wartościach 32-bitowych w 5,7–9,4% modułów, deterministycznie, ale
  nie monotonicznie. Prawdziwe shadery potrzebują do 216 (LN: 128 VGPR + 88 SGPR). Błąd jest widoczny
  jako `VK_ERROR_INITIALIZATION_FAILED`. Wykonawca buduje shader natywnie; gdy pipeline się nie tworzy,
  buduje go raz jeszcze z rejestrami w tablicy o indeksie dynamicznym (ratuje 128/128 przypadków, koszt
  ×3,3–6,0); gdy i to zawiedzie, nazwany błąd. Interpreter (~3 500× wolniejszy) służy tylko diagnostyce.
  Obejście opiera się na zachowaniu kompilatora, nie na specyfikacji, więc test regresji sprawdza je przy
  każdej wersji MoltenVK i macOS.
- **Bufory przez adres, jak na sprzęcie (decyzja właściciela 2026-10-18, O-1 z projektu portu 8).**
  Shader czyta pola V# w czasie wykonania i sam liczy adres, krok, swizzle i kontrolę zakresu, tak jak
  interpreter i sprzęt. Warstwa hosta tłumaczy VA gościa na pamięć przez tablicę `MAP` i
  `bufferDeviceAddress`. Nie ma śledzenia pochodzenia V# ani pól V# w push constants. Pochodzenie
  statyczne zostaje tylko dla T# i S#, bo próbkowanie wymaga prawdziwego `VkImage` i samplera.
  Interfejs ABI hosta jest jeden i wąski, a należy do wykonawcy (port 9).
- **Sterowanie per linia: model „tylko zawężanie” (port 8c, decyzja właściciela 2026-10-18,
  `docs/research/port-gcn-spirv-8c.md`, „Model per-lane v2”).** Wywołanie omija ramię testu EXEC
  własnym bitem EXEC. To jest zgodne ze sprzętem tylko wtedy, gdy EXEC nie oddaje mu linii w trakcie
  omijania i gdy wywołanie nie wykonuje kodu, którego sprzęt nie wykonał. Pierwszy model (v1, śledzenie
  skutków) łamał się w każdej rundzie review (w tym 6 złych wyników na GPU i programy wieszające GPU),
  więc reguły wymuszają to konstrukcją:
  - w obszarze per linia zapis EXEC musi dać podzbiór linii, które wykonują bieżącą wizytę obszaru
    (`in_visit`); zawężenia (`s_and`/`s_andn2` z EXEC, `s_and_saveexec`, `v_cmpx`) zawsze, przywrócenie
    tylko maską zapisaną w tej samej wizycie najgłębszego obszaru; reszta to nazwany błąd;
  - ramię dla linii spoza EXEC jest puste (wyjątek: test wyjścia pętli z samym `break`); ramię aktywne
    kończy się na scaleniu; `s_endpgm` i powrót z podprogramu w obszarze per linia to nazwany błąd;
  - wartość skalarna zapisana w obszarze jest po nim nieczytelna dla VALU, skoków i komunikatów;
  - if/else z LLVM to dwa kolejne obszary i przechodzi bez kosztu.
  Pokrycie po zmianie (MEASURED): LLVM 60/159, unemups4 131/201, każdy przetłumaczony program zgodny
  z interpreterem; reszta to nazwane błędy (najczęściej SCC maski per linia przy `kill`, op-3yj.3).
  Program, który na sprzęcie się nie kończy, nie kończy się też w tłumaczeniu; ograniczenie czasu
  dyspozycji należy do wykonawcy (op-3yj.4).
- **Pamięć w rekompilatorze (port 8d, `docs/research/port-gcn-spirv-8d.md`).** Shader sam przechodzi
  tablicę stron wykonawcy (`mem::map_walk`): strona 16 KiB, VA 40 bitów, L1 16 384 wpisów `u64`
  (`va[39:26]`, najniższe 3 bity zero), L2 4 096 wpisów (`va[25:14]`, bity 0–1 to `PAGE_READ`/
  `PAGE_WRITE`, bity 2–13 zero), VA ≥ 2^40 niezmapowany, L1 zawsze w pełnym rozmiarze. Kontrakt
  wykonawcy jest w sekcji „Kontrakt tablicy stron” notatki. Niezmiennik INV-M wymuszają reguły
  konstrukcyjne:
  - R-M1: odczyt, który może nastąpić po zapisie w tym samym programie, to nazwany błąd;
  - R-M2: każdy dostęp wektorowy tylko pod własnym, dokładnym bitem EXEC;
  - R-M3: odczyt skalarny w obszarze per linia dostaje znacznik obszaru, adres czytany ściśle;
  - R-M4: atomiki to nazwany błąd (do pierwszej gry, która ich potrzebuje);
  - R-M7: w programie z zapisem wektorowym po każdym odczycie skalarnym stoi bariera nad falą;
    poza poziomem 0, po instrukcji mogącej zatrzymać część linii albo w VS/PS to nazwany błąd.
    Stąd **kontrakt wykonawcy: w compute grupa robocza to dokładnie jedna fala 64 wywołań**.
  Granice przyjęte jako założenie (ASSUMED), zgłaszane przez ABI testowe jako „MODEL BOUNDARY”:
  R-M5 (linie nie zapisują tego samego bajtu) i R-M6 (linia nie zapisuje bajtu, który inna linia
  odczytała, i odwrotnie). Zapisy krótsze niż słowo to atomowe AND i OR; konwersje formatów to dokładne
  ścieżki całkowite.
  **Model błędu (review rundy 3–4):** każdy błąd programu idzie przez `HostAbi::fault`, który
  ustawia znacznik fali. Rekompilator czyta go na początku każdej iteracji pętli i po każdym
  wstawionym podprogramie, więc po błędzie każde wywołanie kończy się najpóźniej po jednym obrocie
  (`Fault::Wave`); widoczność atomiku w zasięgu urządzenia jest ASSUMED z modelu pamięci Vulkana.
  Stan po błędzie jest nieokreślony (S2), wykonawca zgłasza błąd dyspozycji. Koszt (MEASURED,
  MoltenVK): około 0,16 µs na obrót pętli bez dostępu do pamięci, na korpusach niewidoczny.
  Pokrycie (MEASURED): unemups4 157/201, `interp_cases` 246 zgodnych, LLVM 60, LLVM bufory 33
  (R-M7 kosztuje tu 26 programów; luzowanie: op-3yj.6).
- **Pozostałe ustalenia portu 8:** skok `s_cbranch_vcc*` po rozbieżnym `v_cmp` dostaje lekką analizę
  jednolitości, a co nieudowodnione, to nazwany błąd; emiter SPIR-V to `rspirv` (Apache-2.0); wejścia
  startowe shadera z `RSRC2` dekoduje `opgpu-drawstate`; test różnicowy działa na MoltenVK, lavapipe
  dochodzi w CI na Legionie.

- **Submit na PS4 nie sprawdza adresów IB (S01, pomiar PS4 11.00 2026-10-19 przez aplikację-gospodarza,
  `tests/experiments/s01_gc_submit.app.expected`):** `/dev/gc` otwiera się w procesie gry, zwykłe
  submity wykonują się na GPU, a IB poza przestrzenią procesu przechodzi przez ioctl bez błędu; GPU
  zgłasza asynchroniczny błąd strony (`GPU_FAULT_PAGE_FAULT_ASYNC`, 0xa0d0c005), a system zabija
  tylko ten tytuł. Wykonawca `opgpu` ma więc tak samo polegać na tłumaczeniu adresów (tablica `MAP`)
  i kończyć błędem tylko proces, który go wywołał, nigdy hosta.

## Spójność pamięci

PS4 ma wspólną pamięć CPU i GPU: gra pisze dane CPU i czyta wyniki GPU bez kopiowania. `opgpu` musi
wykrywać zapisy CPU (hash albo ochrona zapisu stron) i oddawać wyniki GPU do pamięci procesu przy
fence. Kopie można ominąć przez `VK_EXT_external_memory_host`: RADV go ma, a MoltenVK na Macu M5 Pro
też, z `minImportedHostPointerAlignment` 16384, czyli dokładnie stroną Sony (S11, pomiar).
Strategia: S10 (`op-5ry.14`).

## Elementy

| Element | Miejsce |
|---|---|
| Sterowniki `gc` i `dce` | `sys/compat/orbis/dev/gc` (submit, kolejki compute, strona doorbell), `sys/compat/orbis/dev/dce` (VideoOut: port, bufory, flip, obszar etykiet współdzielony z procesem); flip z EOP łączy token `dce` z submitem `gc` (S01) |
| Sterownik virtio (gość) | `kernel/sys/dev/virtio/opgpu` (moduł `opgpu.ko`, LOCAL_MODULES). Typ urządzenia virtio 6 („ioMemory”): stockowe QEMU przyjmuje tylko typy znane z nazwy (1–13, 16–41, 45; wolne ID kończą się asercją), a 6 nie ma specyfikacji, sterownika FreeBSD ani urządzenia w QEMU. Typ to tunable `hw.opgpu.virtio_id`; zapasowo 10 (opgpu-ping) |
| Specyfikacja protokołu | `graphics/protocol/SPEC.md` |
| `opgpu` | `graphics/` (crate'y z unemups4) |
| Tiling GFX7 | `graphics/tiling` (`opgpu-tiling`): sterowane tablicą `GB_TILE_MODE`/`GB_MACROTILE_MODE` Liverpoola, adresy jak AddrLib (182 powierzchnie sprawdzone bitowo względem AddrLib z Mesa); pitch bierzemy z deskryptora; swizzle potoku/banku, PRT i mipy otwarte (port 1) |
| Dekoder PM4 i rejestry cieni | `graphics/pm4` (`opgpu-pm4`): bajty + VA, pamięć przez trait, skoki IB zwracane wywołującemu; 0 nieznanych pakietów w 2,6 mln pakietów z konsoli (Celeste, Little Nightmares); po `CLEAR_STATE` rejestry kontekstu są „niezapisane”, dopóki nie mamy obrazu stanu z PS4 (port 2) |
| Stan rysowania | `graphics/drawstate` (`opgpu-drawstate`): typowany `DrawState` z rejestrów cieni i pakietu rysowania, niezależny od backendu; katalog 1 330 rejestrów generowany z Mesa `gfx7.json` (nota AMD/MIT); brakujący rejestr trafia na jawną listę `missing`, nigdy nie dostaje cichej wartości domyślnej; mapowanie na formaty i topologie hosta należy do backendu (port 3). `drawstate::launch` dekoduje z `*_PGM_RSRC*`, `COMPUTE_NUM_THREAD_*`, `SPI_PS_INPUT_*` i `VGT_PRIMITIVEID_EN` rejestry, z którymi startuje fala (SGPR i VGPR systemowe, grupa robocza, LDS); wejście, którego nie da się rozstrzygnąć, trafia na listę `ambiguous` zamiast zgadywania (port 8-0) |
| Powierzchnie | `graphics/surface` (`opgpu-surface`): CB/DB/T# → zakres VA, format sprzętowy (bez mapowania na host), `Layout` z `opgpu-tiling` na każdy poziom mip; mipy i przejście 2D→1D jak AddrLib; niezerowy swizzle bazy, MSAA i nieobsługiwane tryby są odrzucane z nazwanym powodem (port 4) |
| Dekoder GCN (GFX7) | `graphics/gcn` (`opgpu-gcn`): wszystkie 17 kodowań, 1 189 opcode'ów z przewodnika ISA Sea Islands z erratami potwierdzonymi przez LLVM i ACO; nazwany błąd zamiast „nieznanej instrukcji”; wyrocznia: 20 724 kodowań z `llvm-mc -mcpu=gfx701` (LLVM nie deasembluje GFX7, więc korpus powstaje przez asemblację); interpreter i GCN → SPIR-V to kolejne fragmenty (port 5) |
| Przepływ sterowania GCN | `graphics/gcn::cfg`: zasięg programu z przejścia od offsetu 0 (GNM podaje adres, nie długość), warunki `s_cbranch_*` całofalowe jak w przewodniku ISA (VCCZ = VCC == 0), wywołanie fetch shadera jako terminator `Call` bez sklejania strumieni, drzewo regionów dla SPIR-V; każdy nieobsługiwany kształt to nazwany błąd (port 6) |
| Interpreter GCN | `graphics/gcn::interp`: fala 64 linii po `cfg::Program`, warunki całofalowe, MODE (denormale, IEEE, DX10_CLAMP), pamięć przez trait, obrazy przez trait `Images` (adresowanie tekseli i filtrowanie to jednostka tekstur, poza przewodnikiem); 591 opcode'ów z cytatem strony przewodnika; przypadki testowe w `tests/data/interp_cases.txt` do odtworzenia na PS4; 35 otwartych pytań semantycznych (port 7) |
| Rekompilator GCN → SPIR-V | `graphics/gcn-spirv` (`opgpu-gcn-spirv`, `rspirv`): jedno wywołanie na linię, rejestry bez wartości domyślnych, wąski `HostAbi` należący do wykonawcy; 8a: SALU, `exp`, `v_interp`; 8b: VALU z maskami per linia (`Spread`: Wave/Lane/Any; maska linii czytana jako wartość to nazwany błąd), polityka float z S21, statyczna kontrola indeksów rejestrów względem przydziału, wspólna z interpreterem tablica typów operandów; 8c: przepływ sterowania z drzewa regionów, skoki całofalowe, analiza jednolitości VCC, model per linia „tylko zawężanie”, wklejone wywołanie fetch shadera; 8d: SMRD i bufory przez VA z tablicą stron w shaderze, formaty, reguły pamięci R-M1–R-M7, znacznik błędu fali; reszta to nazwany `CompileError`; testy na MoltenVK (`spirv-val`, test różnicowy z interpreterem) |
| Transport vhost-user (host) | `graphics/transport/vhost` (`opgpu-vhost`, Rust, tylko libc); po stronie QEMU urządzenie `vhost-user-test-device-pci` z naszym ID, pamięć gościa `memory-backend-shm,share=on` (S09) |
| Transport lokalny (bare metal) | `graphics/transport/local` |
| AGC (M7) | `graphics/agc/` |

## Testy

- Korpus GNM: mesa-ps4 (RADV na libSceGnmDriver) i port VK-GL-CTS (6590 testów) generują znane dobre
  strumienie PM4 przez oryginalny sterownik.
- Wyrocznie: zrzuty PM4 z konsoli (`ps4-gnm-scrape`) i interpreter GCN z unemups4.
- Integracja: homebrew z orbsdk, potem gry.

## Czego nie robimy

- Nie forkujemy QEMU. Na Linuksie używamy stockowego QEMU. Na macOS potrzebny jest własny build
  (`--enable-vhost-user`, bo Homebrew wyłącza vhost-user poza Linuksem) z jedną łatką z rejestru
  ADR-011 (`tools/qemu/patches/vhost-user-kick-pipe.patch`, 3 linie), dopóki nie przyjmie jej
  upstream (S09).
- Nie piszemy drugiego renderera (Metal) ani drugiego runtime.
- Nie wkładamy dekodera PM4 ani kompilatora shaderów do kernela.

## Niewiadome

- Ioctl GPU, submit i flip: S01 (`op-5ry.5`).
- Direct memory i eksport mapowań: S02 (`op-5ry.6`).
- Zdarzenia EOP i flip w equeue: S03 (`op-5ry.7`).
- vhost-user na macOS: S09 (`op-5ry.13`).
- Spójność pamięci: S10 (`op-5ry.14`).
- Wydzielenie runtime z unemups4: S11 (`op-5ry.15`).

## Źródła

- mesa-ps4 `src/amd/common/ac_orbis_drm.c`, `src/vulkan/wsi/wsi_orbis.c`; ps4-mesa-docs `docs/PLAN.md`,
  `docs/research/01-submission.md`, `cts.md`.
- unemups4 `crates/gnm`, `crates/gcn`, `crates/gpu`, `core/src/tiling.rs`, `tools/ps4-gnm-scrape`.
