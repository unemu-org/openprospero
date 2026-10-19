# Port z unemups4: rekompilator GCN → SPIR-V, fragment 8d (pamięć skalarna i bufory)

Czwarty kawałek portu 8 (`op-bmr.36`).
- Projekt: `docs/research/port-gcn-spirv-design.md`, zasada 5 i tabela kawałków.
- Decyzje: rozdział 09, „Shadery”: bufory przez adres (O-1, decyzja właściciela 2026-10-18) i
  model per pas v2 „shrink-only” (`docs/research/port-gcn-spirv-8c.md`).
- Data: 2026-10-18. Gałąź `port/gcn-spirv-8d` od `c02c87a`.

Status: **projekt zaakceptowany przez koordynatora i wdrożony.** Decyzje koordynatora:

- R-M5 zostaje granicą ASSUMED. Test ABI zgłasza ją zamiast zgodności.
- R-M4: atomiki są nazwanym błędem (osobny bead koordynatora).
- Tablica stron przyjęta z warunkami (a)–(c).
- Zestaw LLVM z buforami wchodzi w 8d.
- Poprawki interpretera idą osobnymi commitami.

Wyniki: sekcja „Wdrożenie i pomiar” na końcu.

Oznaczenia:
- **MEASURED**: uruchomione tutaj (M5 Pro, MoltenVK 1.4.2, korpusy z repo i unemups4);
- **READ**: przeczytane w źródle (przewodnik ISA Sea Islands `ci-isa.pdf`, `gcn::interp`,
  protokół `graphics/protocol/SPEC.md`);
- **ASSUMED**: wniosek albo hipoteza bez pomiaru.

## Zakres

| Grupa | Instrukcje | 8d |
|---|---|---|
| SMRD | `s_load_dword{,x2,x4,x8,x16}`, `s_buffer_load_dword{,x2,x4,x8,x16}`, przesunięcie IMM (dword), SGPR (bajt) i literał CI (dword) | tak |
| SMRD | `s_dcache_inv`, `s_dcache_inv_vol` | tak, bez skutku (niżej) |
| SMRD | `s_memtime` | nazwany błąd |
| MUBUF | `buffer_load/store_{byte,ubyte,sbyte,short,ushort,sshort,dword,dwordx2,x3,x4}`, `buffer_load/store_format_{x,xy,xyz,xyzw}` | tak, jak `gcn::interp` |
| MTBUF | `tbuffer_load/store_format_{x,xy,xyz,xyzw}` | tak, formaty z tabeli niżej |
| MUBUF | `buffer_atomic_*` | nazwany błąd w 8d (uzasadnienie niżej) |
| MUBUF | `buffer_wbinvl1`, `buffer_wbinvl1_vol` | tak, bez skutku |
| Tryby | `addr64`, `lds`, `tfe` | nazwany błąd (jak interpreter) |
| Tryby | `glc`, `slc` przy load/store | bez skutku (polityka pamięci podręcznej) |

- READ: GFX7 nie ma zapisów skalarnych. Lista opcodów SMRD (przewodnik 7.1, tabela 7.1)
  obejmuje tylko odczyty, `s_dcache_inv*` i `s_memtime`; `s_buffer_store` pojawia się dopiero
  w GFX8.
- Jedynym skutkiem „raz na falę” są więc odczyty skalarne. Nie mają skutków ubocznych, a ich
  wynik ma już znacznik obszaru (8c, R-f).

## Niezmiennik pamięci (najpierw)

**INV-M.** Pamięć po programie (i każdy wynik, który program z niej czyta) jest taka jak po
wykonaniu fali w sprzęcie, pod czterema warunkami:

- każde wywołanie wykonuje dostępy do pamięci swojego pasa w kolejności programu;
- żaden pas nie czyta tego, co zapisał inny pas fali w tym samym programie (R-M1);
- żaden pas nie zapisuje bajtu, który inny pas wcześniej w programie odczytał odczytem
  wektorowym (R-M6, review A1; detektor zgłasza oba kierunki, runda 2 T6);
- odczyt skalarny kończy się we wszystkich wywołaniach fali, zanim któreś z nich zapisze
  (R-M7, review A1).

Wymuszają to reguły konstrukcyjne R-M1–R-M4 i R-M7. Granice przyjęte jako założenie, nazwane
i zgłaszane przez ABI testowe, to R-M5 i R-M6.

- **R-M1: odczyt po zapisie to nazwany błąd.** Odczyt skalarny, odczyt wektorowy i atomik, który
  może wykonać się po zapisie wektorowym albo atomiku w tym samym programie, to nazwany błąd.
  - Mechanizm: fakt `Flow::stored` (bool). Ustawia go każdy zapis, złączenie łączy go przez
    OR, a `covers` porównuje go w nagłówku pętli (zapis w pętli dociera też do odczytu na
    początku obrotu).
  - Powód: w sprzęcie wszystkie pasy wykonują zapis przed odczytem, a wywołania w modelu nie
    mają między sobą porządku. Odczyt innego pasa mógłby zobaczyć stare dane.
  - Przy odczycie skalarnym jest jeszcze gorzej: wywołania mogłyby odczytać różne wartości
    SGPR, który model uważa za wspólny dla fali, a to łamie INV z 8c.
  - Koszt (MEASURED, skan korpusów): 0 programów. W 60 programach z pamięcią (25 przypadków
    `interp_cases`, 35 programów unemups4) żaden odczyt nie następuje po zapisie.
- **R-M2: zapis wektorowy tylko pod własnym, dokładnym bitem EXEC.** To samo dotyczy każdego
  dostępu wektorowego, także odczytu, bo odczyt może się zakończyć błędem.
  - Pas spoza EXEC nie dotyka pamięci, jak w interpreterze, który pomija pasy spoza EXEC.
  - W obszarze bit jest dokładny z INV (8c). Poza obszarem EXEC jest wspólny dla fali albo
    `Lane` z dokładnym bitem, a EXEC obcy jest nazwanym błędem (reguła C6).
- **R-M3: odczyt skalarny w obszarze.** Wynik dostaje znacznik obszaru (już działa: `Ctx::done`).
  - Adres bazy, V#, SOFFSET i M0 są czytane ściśle. SMRD nie jest konsumentem skalarnym
    (`Ctx::at`), więc obcy SGPR jako adres to nazwany błąd.
  - Zamierzona nadmierna odmowa (8c): każde wywołanie liczyłoby adres z własnej, nieaktualnej
    kopii i mogłoby dostać błąd, którego sprzęt nie ma.
- **R-M4: atomiki to nazwany błąd w 8d.**
  - Atomik z powrotem (`glc`) oddaje każdemu pasowi wartość zależną od kolejności pasów, której
    przewodnik nie określa. Interpreter bierze pasy po kolei 0..63.
  - Atomiki bez powrotu z jednym przemiennym działaniem dałoby się udowodnić, ale korpusy ich nie
    mają (MEASURED: tylko dwa przypadki `interp_cases`, oba z `glc`).
  - Zgodnie z ADR-010 odkładam je do pierwszej gry, która ich potrzebuje.
- **R-M5 (ASSUMED, nazwana granica): pasy nie zapisują tego samego bajtu.**
  - Dwa pasy, które w jednej albo w dwóch instrukcjach zapisują ten sam bajt, to w języku
    źródłowym shadera wyścig bez bariery. Jego kolejność w jednej instrukcji jest w sprzęcie
    nieokreślona (ASSUMED; pytanie do konsoli).
  - Tłumaczenie zachowuje kolejność w obrębie pasa, a nie między pasami.
  - Wersja ścisła do decyzji: zapis, który może wykonać się po innym zapisie (także przez
    krawędź wsteczną), to nazwany błąd. Koszt dziś (MEASURED): 0. Jedyne programy z wieloma
    zapisami (`ds_b64_cs`, `ds_lds_cs`, `divergent_lds_cs`, `wave_reduce_cs`) i tak padają na
    LDS (8f) albo na operacjach między pasami. W grach koszt byłby duży (wiele wyjść UAV).
- **R-M6 (ASSUMED, nazwana granica; review A1 (a), runda 2 T6): pas nie zapisuje bajtu, który
  inny pas odczytuje wcześniej w programie odczytem wektorowym.** Na hoście para może się
  wykonać w dowolnej kolejności, więc detektor zgłasza oba kierunki: zapis bajtu, który inny pas
  już odczytał (WAR), i odczyt wektorowy bajtu, który inny pas już zapisał (RAW na hoście: zapis
  wykonał się pierwszy).
  - Na hoście wywołania z różnych grup SIMD (pasy 0–31 i 32–63) nie mają kolejności, a w
    sprzęcie każdy pas czyta przed tym, jak którykolwiek zapisze.
  - Bez bariery to w języku źródłowym wyścig, więc to granica, nie reguła.
  - Mapa właścicieli w ABI testowym zapisuje też czytających (maska pasów na bajt). Zapis bajtu
    odczytanego przez inny pas albo odczyt bajtu zapisanego przez inny pas to „MODEL BOUNDARY”.
    Sprawdzają obie strony pary, więc kolejność na hoście nie ma znaczenia.
- **R-M7 (reguła; review A1 (b)): odczyt skalarny w programie z zapisem wektorowym.**
  - Odczyt skalarny musi dać wartość fali w każdym wywołaniu (INV 4 z 8c). Jedna fala czyta
    `s_load`, a potem jeden pas zapisuje: to w sprzęcie poprawny program, nie wyścig.
  - W programie, który ma zapis wektorowy (`Ctx::stores_possible`, przegląd programu i
    podprogramów), po każdym odczycie skalarnym stoi bariera sterowania i pamięci nad falą
    (`HostAbi::wave_barrier`).
  - Warunki, inaczej nazwany błąd:
    - poziom 0, czyli poza obszarem per pas;
    - żadna instrukcja, która może zatrzymać tylko część pasów, przed odczytem
      (`Flow::lane_fault`: dostęp wektorowy do pamięci, `v_div_scale`, `v_div_fmas`, a od
      review rundy 3 (C1) także odczyt skalarny pod sterowaniem per pas);
    - etap z barierą nad falą: compute, w którym grupa robocza to dokładnie jedna fala 64
      wywołań. VS i PS nie mają bariery, więc tam to nazwany błąd.
  - **Dowód:**
    - Na poziomie 0 każde wywołanie idzie tą samą drogą (decyzje fali), więc każde wykonuje
      odczyt i dochodzi do bariery.
    - Wcześniejszy błąd czasu wykonania mógł zatrzymać tylko wszystkich naraz (odczyt skalarny
      na poziomie 0, wywołanie podprogramu), bo `lane_fault` wyklucza resztę. Odczyt skalarny
      zatrzymuje wszystkie pasy naraz tylko na poziomie 0; w obszarze per pas wykonują go tylko
      wywołania tego obszaru (review rundy 3, C1: wcześniej tego zdania brakowało i
      `s_barrier` za takim obszarem był emitowany).
    - Bariera z semantyką acquire-release na pamięci buforów w zasięgu grupy roboczej porządkuje
      więc każdy odczyt przed każdym zapisem po niej.
    - Zapis przed odczytem jest odrzucany przez R-M1.
    - Wybrałem barierę po każdym odczycie skalarnym, a nie przed pierwszym zapisem, bo zapis
      może stać w obszarze per pas, gdzie bariery nie wolno postawić.
- **Błąd czasu wykonania w trakcie dostępu.** Wywołanie zgłasza błąd przez słowo błędów i staje
  (`Ctx::fault_stop`, 8c). Interpreter zatrzymuje wtedy całą falę.
  - Inne wywołania tej fali mogły już coś zapisać, a zaparkowane wznawiają się za obszarem.
  - Dlatego pamięć i stan po błędzie są nieokreślone (polityka S2 z 8c). Wykonawca zgłasza błąd
    dyspozycji.
  - Test różnicowy porównuje wtedy tylko słowa błędów: każdy pas osobno, z jednopasowym
    przebiegiem interpretera, czyli tym samym modelem per pas.
  - Pas zaparkowany w obszarze nie wykonuje tam odczytu skalarnego, więc nie zgłasza jego błędu.
    Jednopasowy przebieg interpretera też go nie wykona (EXEC = 0 przy teście), więc obie strony
    się zgadzają.

## Jak VA staje się wskaźnikiem

**Tłumaczenie w shaderze przez tablicę stron, przez `bufferDeviceAddress`.**

- W chwili kompilacji V# nie jest znany (O-1), więc adres powstaje w czasie wykonania. Host nie
  wie, jakich zakresów użyje dyspozycja.
- Wykonawca buduje z komunikatów `MAP`/`UNMAP` tablicę stron i daje shaderowi jej adres BDA
  (`u64`). Wpisy tablicy to adresy BDA stron pamięci gościa. Wykonawca już trzyma tę pamięć jako
  bufor (rozdział 09: runtime czyta pamięć procesu tylko przez `MAP`).
- **Ziarno: 16 KiB**, strona Orbis (S07, READ). Zakresy `MAP` z `gc` mają takie wyrównanie
  (ASSUMED; S07 mierzy zachowanie `mmap` i `MAP_FIXED` przy 16 KiB).
- **Dwa poziomy nad 40-bitowym VA GPU** (protokół: 40-bitowa przestrzeń adresowa GPU, READ):
  - L1: indeks `va[39:26]`, 16 384 wpisy `u64` (128 KiB); wpis to BDA tablicy L2 albo 0;
  - L2: indeks `va[25:14]`, 4 096 wpisów `u64` (32 KiB na 64 MiB VA); wpis to BDA strony 16 KiB
    z bitem 0 = odczyt GPU i bitem 1 = zapis GPU (atrybut `MAP`: bity 4 i 5). 0 oznacza brak.
  - BDA strony jest wyrównane co najmniej do 4 B, więc bity 0–1 są wolne (ASSUMED: wykonawca
    trzyma strony w buforze z wyrównaniem przesunięć 16 KiB).
- **Dostęp po słowach.** Shader tłumaczy każde 32-bitowe słowo osobno: `va & !3` na wskaźnik
  `PhysicalStorageBuffer` do `u32`.
  - Słowo wyrównane do 4 B nigdy nie przekracza strony.
  - Dostęp bajtowy i 16-bitowy bierze jedno albo dwa słowa (`short` pod adresem nieparzystym na
    granicy słowa). Tak samo `dwordx4` i SMRD do 16 słów: każde słowo ma własne tłumaczenie.
  - Optymalizacja „jedno tłumaczenie na instrukcję, gdy wszystkie słowa są na jednej stronie”
    przyjdzie później, z pomiarem kosztu.
- **Brak w tablicy** (wpis 0, VA ≥ 2^40, brak prawa zapisu przy zapisie) to `Fault::Memory` i
  koniec wywołania, jak `InterpError::Memory`, przy którym interpreter kończy falę.
  - Odczyt tablicy nigdy nie wychodzi poza nią: indeksy wynikają z bitów VA, a VA ≥ 2^40 jest
    sprawdzane przed odczytem.
  - Wpisy pisze zaufany host, więc wskaźnik z wpisu jest ważny.
- **Zapis poniżej słowa** (`byte`, `short`, `tbuffer` 8/16 bit) to dwa atomiki 32-bitowe na
  słowie: `OpAtomicAnd`, które czyści bajty, i `OpAtomicOr`, który wpisuje nowe.
  - Dwa pasy zapisujące różne bajty jednego słowa nie gubią się wzajemnie. Taki zapis nie jest
    wyścigiem w języku źródłowym, więc musi być dokładny.
  - Działania na rozłącznych bitach są przemienne, więc wynik nie zależy od kolejności.
  - ASSUMED: MoltenVK wykonuje atomiki 32-bitowe przez wskaźnik `PhysicalStorageBuffer`. Krok 1
    wdrożenia mierzy to małym modułem, zanim powstanie reszta.
- **Pomiar warunku (a), MEASURED:** atomiki 32-bitowe przez wskaźnik `PhysicalStorageBuffer`
  działają na MoltenVK 1.4.2 / M5 Pro.
  - Moduł GLSL (`GL_EXT_buffer_reference`, `atomicAnd`/`atomicOr`): 64 wywołania, po 4 na słowo,
    każde pisze swój bajt.
  - Wszystkie 16 słów ma bajty wszystkich pasów, a zwykły odczyt i zapis przez wskaźnik też
    działają.
  - Zapis poniżej słowa jest więc zrobiony, a nie odrzucany.
- **Moduł:** `OpCapability PhysicalStorageBufferAddresses` i `Int64`, rozszerzenie
  `SPV_KHR_physical_storage_buffer`, `OpMemoryModel PhysicalStorageBuffer64 GLSL450`.
  `vulkaninfo` (MEASURED w projekcie 8): `bufferDeviceAddress = true`.
- **Spójność z CPU gościa** (S10) należy do wykonawcy: zapisy z dyspozycji są widoczne po jej
  zakończeniu.

### Dodatki do `HostAbi` (minimalne)

1. `fn mem_word(&mut self, spv: &mut Spv, va: Word, write: bool) -> Result<Word, AbiError>`.
   - Dla 64-bitowego VA słowa (wyrównanego do 4 B) zwraca `u64` BDA tego słowa albo 0 (brak,
     zakres, prawo).
   - Wskaźnik (`OpConvertUToPtr`), sam dostęp i błąd emituje rekompilator.
   - Układ tablicy należy do wykonawcy (właściciel ABI).
   - Rekompilator daje gotowy przejazd po tablicy dwupoziomowej (`map_walk`) jako funkcję
     pomocniczą. Używa go ABI testowe, a później wykonawca, więc obie strony testują ten sam kod.
2. Trzy nowe `Fault`:
   - `Memory` (16): brak tłumaczenia albo brak prawa;
   - `Resource` (32): V# z `TYPE ≠ 0`; interpreter: „resource TYPE is not a buffer”;
   - `Format` (64): format z V# spakowany albo nieprawidłowy w `buffer_*_format`, albo NFMT nie
     do odczytu lub zapisu dla tej szerokości. Interpreter: „packed or invalid data format”,
     „number format not readable”, „number format not writable”.

   Pola V# są znane dopiero w czasie wykonania, więc ich błędy interpretera są tu błędami czasu
   wykonania, nie kompilacji.

Nic więcej: bez pól V# w push constants, bez wiązań buforów. Adres tablicy L1 przekazuje ABI.
W ABI testowym jest to stała albo SSBO, a wykonawca wybiera między push constant a SSBO.

## Semantyka (jak `gcn::interp`, przypadek po przypadku)

Wszystko poniżej to READ z `graphics/gcn/src/interp/vmem.rs`. Wybory interpretera oznaczone tam
ASSUMED (otwarte pytania z `port-gcn-interp.md`) obowiązują obie strony.

- **Pola V#** (tabela 8.5): baza 48 bitów, `stride` 14 bitów, `swizzle`, `num_records`,
  `dst_sel`, `nfmt`, `dfmt`, `element_size = 2 << n`, `index_stride = 8 << n` (kodowanie ASSUMED),
  `add_tid`, `type`.
- **SMRD:**
  - `s_load`: `addr = (base + off) & !3`, bez kontroli zakresu.
  - `s_buffer_load`: rozmiar bufora to `num_records` (gdy `stride == 0`) albo
    `num_records × stride`; słowa poza nim nie są ładowane (7.4) i SGPR zachowuje starą wartość.
    Przewodnik 7.2.2 podaje `offset > stride × num_records` dla całości, a interpreter sprawdza
    każde słowo; to otwarte pytanie interpretera, wspólne dla obu stron.
  - Zapis 1–2 słów do rejestru specjalnego (VCC, EXEC) jak w interpreterze. Zapis EXEC w obszarze
    nie jest na liście R-a, więc jest nazwanym błędem (8c).
- **Adres bufora** (8.1.1, 8.1.5): `index = vindex (idxen) + tid (add_tid)`, `off = voffset
  (offen) + ioffset`.
  - `buffer_offset` liniowo `index × stride + off` (mod 2^32) albo z swizzle (8.1.5.1/2).
  - `va = base + soffset + buffer_offset`, w `u64`, bez przepełnienia: 48 + 33 bity.
- **Kontrola zakresu** (8.1.5.3):
  - `stride == 0`: cały dostęp musi się zmieścić w `num_records − soffset` (ASSUMED w
    interpreterze);
  - `stride ≠ 0`: poza zakresem, gdy `index ≥ num_records` albo `(idxen ∨ add_tid) ∧ off ≥ stride`;
  - format: cały element naraz; dword: każda składowa osobno;
  - poza zakresem odczyt daje 0 (format: cały element 0 przed `dst_sel`), a zapis odpada, **bez
    dostępu do pamięci i bez błędu**.
- **V# niepowiązany** (same zera albo `dfmt == 0`): odczyt zapisuje 0 w pasach EXEC, zapis odpada.
- **`dst_sel`** dla `buffer_*_format`: 0 → 0, 1 → 1,0 (float i znormalizowane) albo 1 (uint/sint),
  4–7 → R, G, B, A (ASSUMED w interpreterze).
- **`s_dcache_inv*`, `buffer_wbinvl1*`, `s_waitcnt`, `glc`/`slc`: bez skutku.** Wywołanie czyta
  i pisze pamięć bez pamięci podręcznej. Odczyt SPIR-V kończy się, zanim wywołanie pójdzie dalej,
  więc licznik `vmcnt`/`lgkmcnt` nie ma czego czekać. W interpreterze jest tak samo
  (`NO_EFFECT`).

### Poprawki w `gcn::interp` (część 8d, wyrocznia)

- `buffer_offset` z swizzle mnoży w `u32` bez zawijania (`imsb * stride`). Wrogi V# daje
  przepełnienie, czyli panikę w debug. Poprawka: `wrapping_*`, jak w ścieżce liniowej, z testem.
- SMRD `base + off` w `u64` dla bazy z pary SGPR bliskiej 2^64: przepełnienie. Poprawka:
  `wrapping_add` (VA ≥ 2^40 i tak daje błąd pamięci).
- Kontrola przydziału SGPR i VGPR dla operandów pamięci: `sdst`, `sbase`, `srsrc`, `soffset`,
  `vaddr`, `vdata`. Dziś „Memory instructions are not checked yet (ports 8d to 8f)” (READ,
  `Wave::vgprs`). Nazwany błąd po obu stronach, jak dla ALU w 8a.
- `Memory` w testach: `Regions` z ziarnem strony 16 KiB (rozmiar i wyrównanie), żeby błąd pamięci
  w interpreterze był tym samym zdarzeniem co brak wpisu w tablicy stron.

## Formaty i dokładność wobec arytmetyki hosta

- Polityka z S21 i 8b: host f32 spłaszcza denormale, kanonizuje NaN i dzielenie nie musi być
  poprawnie zaokrąglone. Konwersje formatów robię więc **na liczbach całkowitych** albo
  operacjami, które host liczy dokładnie (mnożenie i dodawanie RTE, `RoundEven`, konwersje
  int ↔ float małych liczb).
- Gdzie interpreter liczy dzieleniem f32 CPU (poprawnie zaokrąglonym), shader odtwarza ten sam
  wynik.

| DFMT | Składowe | Odczyt (NFMT → rejestr) | Zapis (rejestr → pamięć) |
|---|---|---|---|
| 1 `8`, 3 `8_8`, 10 `8_8_8_8` | 8 bit | unorm `x/255`, snorm `max(sx/127, −1)`, uscaled, sscaled, uint, sint, snorm_ogl `(2sx+1)/255`; float 8 bit: błąd `Format` | unorm, snorm, uint, sint; uscaled, sscaled, snorm_ogl, float: błąd `Format` |
| 2 `16`, 5 `16_16`, 12 `16_16_16_16` | 16 bit | jak wyżej z 65535/32767, float = f16 → f32 | jak wyżej + float (f32 → f16, RNE) |
| 4 `32`, 11 `32_32`, 13 `32_32_32`, 14 `32_32_32_32` | 32 bit | bez konwersji (bity), każdy NFMT | bez konwersji |
| 6–9 (10_11_11, 11_11_10, 10_10_10_2, 2_10_10_10), 15 | spakowane | błąd: MTBUF w czasie kompilacji, `buffer_*_format` jako `Fault::Format` | jak odczyt |
| 0 | INVALID | V# niepowiązany: zera / brak zapisu; MTBUF z `dfmt = 0`: jak interpreter | |

Uwagi o dokładności:

- **unorm, snorm, snorm_ogl przy odczycie.** Interpreter liczy `raw as f32 / max` z poprawnym
  zaokrągleniem.
  - Shader liczy ten iloraz małych liczb całkowitych na `u64`: mantysa przez dzielenie z resztą,
    zaokrąglenie RNE z reszty, potem złożenie bitów f32. Wynik jest bitowo równy (do sprawdzenia
    wyczerpująco: 256 i 65 536 kodów po obu stronach testu).
  - Wynik nigdy nie jest denormalny (najmniejszy niezerowy: 1/65535), więc spłaszczanie nie ma
    wpływu.
  - `max(…, −1)` dla snorm: porównanie całkowite (kod −2^(n−1) daje −1).
- **uscaled, sscaled:** `int → f32` dla |x| < 2^16 jest dokładne na hoście.
- **f16 → f32:** całkowita funkcja `valu::fp::f16_to_f32` z 8b, bitowo jak `fp::f16_to_f32`
  interpretera. Denormale f16 dają normalne f32, NaN zachowuje bity (`man << 13`, bez
  wyciszania, jak interpreter).
- **Zapis unorm/snorm:** `NaN → 0`, `clamp`, mnożenie przez `max` (RTE, poprawne na hoście),
  `RoundEven`, konwersja do int.
  - Denormalne wejście host spłaszcza do 0, a interpreter daje `tiny × max < 0,5 → 0`, czyli ten
    sam wynik.
  - `clamp` na NaN nie występuje, bo NaN jest wcześniej.
- **f32 → f16 przy zapisie:** całkowita `valu::fp::f32_to_f16(x, rtz = false)` z 8b, bitowo jak
  interpreter.
- **32 bit:** same bity, bez operacji zmiennoprzecinkowych, więc NaN i denormale przechodzą
  nietknięte.

## Interakcja z INV (8c)

- Instrukcje pamięci wektorowej są VALU dla reguł 8c: czytają EXEC przez `live` (wyjątek C6 tylko
  w instancji, która zapisała EXEC). VSKIP je pomija (`lib.rs::step`), jak interpreter.
- SMRD jest instrukcją skalarną dla VSKIP i dla znaczników (zapis ma znacznik obszaru), ale czyta
  ściśle (R-M3).
- `s_buffer_load` i `s_load` w ramieniu per pas wykonują dokładnie wywołania z `X_A` (INV 1).
  Sprzęt wykonuje odczyt tylko wtedy, gdy wchodzi w ramię, więc wywołania czytają tylko to, co czyta
  sprzęt (INV 3: zaparkowane nic nie robią).
- Zapis EXEC z pamięci (`s_load_dwordx2 exec`) w obszarze to nazwany błąd R-a, bo nie jest na
  liście zawężeń.
- Pula stałych przez `s_getpc` (unemups4 `getpc_fold*`) czyta pamięć kodu shadera. Wykonawca musi
  mieć strony kodu w tablicy (są w `MAP`, czytelne dla GPU). ABI testowe mapuje słowa programu pod
  `code_va`.

## Nazwane błędy 8d

W czasie kompilacji:
- `addr64`, `lds = 1`, `tfe = 1` (jak interpreter);
- `buffer_atomic_*` (R-M4);
- `s_memtime` (ABI nie ma zegara);
- MTBUF ze spakowanym albo nieprawidłowym `dfmt`, albo z NFMT nie do odczytu lub zapisu dla tej
  szerokości;
- opcody MUBUF, których interpreter nie ma (`Unimplemented`);
- SMRD szerszy niż 2 słowa do rejestru specjalnego;
- rejestry poza przydziałem;
- odczyt po zapisie (R-M1);
- (wariant ścisły R-M5) zapis po zapisie.

W czasie wykonania (słowo błędów, koniec wywołania):
- `Fault::Memory`, `Fault::Resource`, `Fault::Format`, jak wyżej.

## Wyrocznie

- `spirv-val` dla każdego modułu.
- **Test różnicowy z pamięcią w stanie.**
  - ABI testowe buduje stertę (jeden bufor BDA) i tablicę stron z `Regions`.
  - Po przebiegu porównuje stertę bajt po bajcie z `Regions` interpretera; po błędzie porównuje
    tylko słowa błędów.
  - Runner `ash` dostaje `bufferDeviceAddress`.
- **Losowe V#** w generatorze `flow_props` i w nowym `buffer_props`: `stride`, `num_records`,
  `swizzle`, `add_tid`, `dfmt`/`nfmt` (także niepowiązane i spakowane), bazy w regionach, na ich
  krańcach i poza nimi.
  - Adresy zapisów pasów są rozłączne (R-M5), adresy odczytów dowolne.
  - Nigdy nie uruchamiam na GPU programu podejrzanego o zawieszenie.
- **Wyczerpujący test konwersji:** każdy kod 8- i 16-bitowy w każdym NFMT do odczytu, oraz
  wybrane wartości f32 do zapisu (NaN, ±0, denormale, granice, połówki).
- **Korpusy przed i po** (niżej).
- Korpus LLVM `cfg_corpus` nie ma dziś pamięci. Proponuję dopisać do `oracle/cfg_corpus.py`
  zestaw shaderów `llc` z buforami (CS z `buffer_load/store`, PS z cbuffer). To osobny,
  mały krok, do akceptacji.

## Szacunek pokrycia (MEASURED tymczasowym skanem `zz_memscan`, poza commitem)

- **unemups4:** 35 programów ma instrukcje pamięci.
  - Dziś 28 z nich odpada z powodu „scalar memory and buffers (port 8d)”; 2 z tych 28 mają też
    obrazy (8e).
  - Kandydatów jest więc 26, cbuffery i fetch, w tym `getpc_fold*`, `mtbuf_pull_ps`,
    `nonstd_stride_vs`, `reg_vsharp_vs`, `sbuffer_soffset_ps`.
  - **Szacunek: 131 → 150–157 ze 201.** Górna granica, jeśli wszystkie przejdą; mniej, jeśli
    dalej trafią na O-3/W3 albo na `buffer_*_format` ze spakowanym `dfmt` w danych.
- **`interp_cases`:** 25 przypadków z pamięcią, dziś 24 odmowy 8d.
  - Po 8d odpadną `s_memtime` i dwa atomiki (nazwane błędy).
  - **Szacunek: 225 → około 246 zgodnych.**
- **LLVM `cfg_corpus`:** 0 programów z pamięcią, więc bez zmian (60). Pokrycie LLVM daje dopiero
  nowy zestaw (wyżej).
- **Koszt reguł R-M1 i R-M5 (wersja ścisła):** 0 programów w obu korpusach (MEASURED).
- Instrukcje pamięci w korpusach (MEASURED):
  - SMRD: `s_load_dwordx4` 15, `s_buffer_load_*` 12, `s_load_dwordx8` 2, `s_load_dword` 3;
  - `buffer_load_format_xyzw` 10 (głównie `idxen`), `tbuffer_load_format_*` 11 (głównie `d4n7`);
  - `buffer_store_dword` 7; atomiki 2.

## Do decyzji koordynatora

Rozstrzygnięte (2026-10-18):
1. R-M5 jako granica ASSUMED. Test ABI zgłasza dwa pasy w jednym bajcie jako granicę, a pytanie
   trafia do F1.
2. Atomiki jako nazwany błąd.
3. Tablica stron tak, z warunkami (a)–(c).
4. Zestaw LLVM z buforami tak.
5. Poprawki interpretera tak, osobnymi commitami.

Pytania w brzmieniu z projektu:

1. **R-M5:** granica ASSUMED (dziś bez kosztu) czy wersja ścisła „zapis po zapisie to błąd”
   (dziś bez kosztu, w grach drogo)?
2. **R-M4:** atomiki jako nazwany błąd w 8d (koszt 0) czy od razu wariant „bez powrotu, jedno
   działanie przemienne”?
3. **Tablica stron w shaderze** (BDA, 16 KiB, dwa poziomy) jako kontrakt `mem_word`, z
   przejazdem w pomocniczej funkcji rekompilatora wspólnej dla ABI testowego i wykonawcy.
4. **Nowy zestaw LLVM z buforami** w `cfg_corpus.py`: tak czy nie w 8d.
5. **Poprawki interpretera** (zawijanie, przydział, ziarno stron w testach) w tym kawałku.

## Pytania do konsoli (do F1, `op-5ry.40`)

Po review rundy 1 dopisane do `op-5ry.40`: R-M6 (odczyt wektorowy innego pasa przed zapisem),
Q2 (raw stride 0: początek czy cały element), Q5 (`tbuffer` przy V# z DFMT = 0), Q1 (`>` czy
`>=` dla `s_buffer_load` przy stride ≠ 0) oraz stride 1 (raw czy indeksowany).

1. Kolejność zapisów wielu pasów jednej instrukcji MUBUF pod ten sam adres (R-M5).
2. `s_buffer_load` przy częściowym wyjściu poza zakres: per słowo (interpreter) czy całość
   (7.2.2)?
3. Kodowanie `element_size` / `index_stride` (tabela 8.5 podaje tylko wartości).

## Kontrakt tablicy stron dla wykonawcy (warunek (c); do rozdziału 09 przy merge)

- `HostAbi::mem_word(spv, va, access) -> u64`: adres urządzenia słowa pod VA gościa `va` (u64,
  wyrównany do 4 B) albo 0.
  - Rekompilator woła go tylko dla dostępu, który instrukcja wykonuje: w zakresie zasobu, w
    pasie EXEC (dostęp wektorowy).
  - Zamienia wynik na wskaźnik `PhysicalStorageBuffer`, a 0 zgłasza jako `Fault::Memory`.
  - `Access::Read`/`Access::Write` wybiera uprawnienie.
- `HostAbi::mem_witness(spv, va, bytes, write)`, po przetłumaczeniu obu słów dostępu i przed
  nim: wykonawca nic tu nie robi (domyślnie), a ABI testowe sprawdza granice R-M5 i R-M6.
- `HostAbi::wave_barrier(spv)`: bariera sterowania i pamięci nad falą, tylko w compute, gdzie
  **grupa robocza to dokładnie jedna fala 64 wywołań** (kontrakt wykonawcy dla R-M7). VS i PS
  zwracają `Unsupported`.
- `HostAbi::barrier(spv, offset)` (`s_barrier`, review rundy 2, B2): rekompilator emituje go
  tylko tam, gdzie dochodzi każde wywołanie fali (warunki R-M7: poziom 0, bez wcześniejszej
  instrukcji mogącej zatrzymać część pasów); gdzie indziej `s_barrier` to nazwany błąd.
  Implementacja z `OpControlBarrier` może na tym polegać. Etap bez bariery (VS, PS) zwraca
  `Unsupported`, nazwany błąd instrukcji.
- `HostAbi::wave_faulted(spv)` i znacznik fali w `HostAbi::fault` (review rundy 3, C2): każdy
  błąd ustawia znacznik fali; rekompilator czyta go na początku każdej iteracji pętli i po
  każdym wstawionym podprogramie i zatrzymuje wywołanie z `Fault::Wave`. Znacznik musi stać się
  widoczny dla pozostałych wywołań fali (atomik w zasięgu urządzenia; ASSUMED z modelu pamięci
  Vulkana). ABI testowe: słowo `WAVE_FAULT` (słowo `REC + 1` rekordu wyjścia pasa 0), atomowe OR.
- `HostAbi::begin` działa raz na próbę translacji, każda z nowym modułem, więc ABI nie może
  przenosić identyfikatorów między próbami (review A2).
- `opgpu_gcn_spirv::mem::map_walk(spv, root, va, write)`: przejazd po tablicy w tym układzie,
  wspólny dla ABI testowego i wykonawcy.
- **Układ** (stałe w `mem.rs`):
  - strona 16 KiB (`PAGE_BITS = 14`), VA 40 bitów (`VA_BITS`);
  - L1: `L1_ENTRIES = 16384` wpisów `u64` pod adresem `root`, indeks `va[39:26]`; wpis to adres
    urządzenia tablicy L2 albo 0, **bez bitów znaczników: najniższe 3 bity zero** (przejazd i
    tak je maskuje, review A5);
  - L2: `L2_ENTRIES = 4096` wpisów `u64`, indeks `va[25:14]`; wpis to adres urządzenia strony
    (wyrównany co najmniej do 4 B) z bitami `PAGE_READ = 1` i `PAGE_WRITE = 2`, albo 0;
  - wpis L2: bity 0–1 to uprawnienia, bity 2–13 muszą być zerem i są ignorowane (ramka
    strony wyrównana do 16 KiB; review rundy 3, C3: wcześniej maska `!3` i `PAGE | 4` przy
    offsecie 0x3ffc sięgał następnej strony);
  - wpis, którego bity adresu są zerem, to brak wpisu, bez względu na niskie bity (review rundy
    2, B3): zepsuta tablica nie prowadzi przejazdu ani dostępu pod adres urządzenia 0. Wpisu z
    niezerowym, ale błędnym adresem przejazd sprawdzić nie może; to kontrakt wykonawcy;
  - VA ≥ 2^40 nie jest mapowany.
- **Przejazd bez rozgałęzień:** gdy L1 nie ma wpisu, odczyt L2 idzie pod `root`. To ważny adres,
  bo L1 ma więcej wpisów niż L2, a wynik i tak jest odrzucany. Wykonawca musi więc mieć L1 w
  pełnym rozmiarze.
- Atrybuty `MAP` (bity 4 i 5: GPU-R, GPU-W) dają bity uprawnień. Wpisy pisze zaufany host.
- Spójność z CPU gościa (S10) należy do wykonawcy.
- **Późniejsza optymalizacja (warunek (b), nie zrobiona):** jeden przejazd na instrukcję, gdy
  wszystkie jej słowa leżą na jednej stronie. Dziś jest jeden przejazd na słowo, czyli dwa
  dodatkowe odczyty `u64` na słowo (komentarz w nagłówku `mem.rs`).

## Wdrożenie i pomiar (MEASURED, M5 Pro, MoltenVK 1.4.2)

**Kod.**

- `src/mem.rs` (997 linii):
  - `smrd` i `buffer` (MUBUF, MTBUF), krok po kroku jak `interp/vmem.rs`;
  - `map_walk`;
  - konwersje na liczbach całkowitych: `exact_quotient` (iloraz RNE dwóch liczb całkowitych na
    `u64`), `to_reg`, `from_reg`, `dfmt_runtime`.
- `HostAbi::mem_word` i `Access`; `Fault::Memory`, `Fault::Resource`, `Fault::Format`.
- `Spv::physical`, odczyt i zapis przez adres, zapis bajtów atomikami.
- `Flow::stored` (R-M1): w `join` przez OR, w `covers` porównywany.
- Biblioteka ma razem 8 736 linii.

**Poprawki interpretera** (osobne commity, do osobnego review jako wyrocznia):

- Zawijanie w ścieżce swizzle i w adresie SMRD.
- Kontrola przydziału operandów pamięci. SBASE `s[126:127]` i SRSRC `s[124:127]` indeksowały
  poza tablicę SGPR.
- Strony 16 KiB w pamięci testowej.
- Instrukcja bufora bez pasa w EXEC nic nie robi. Błędy V# należą wtedy do pasów, które ją
  wykonują, czyli tam, gdzie zgłasza je rekompilator.
- `tests/interp_memory.rs`: trzy testy kończyły się paniką przed poprawką (`vmem.rs:188, 189,
  435`), test EXEC = 0 nie przechodził.

**Wyrocznie** (oba tryby NaN; liczby przed → po). Bramki: 46 testów + 1 `#[ignore]` w
`gcn-spirv` w obu trybach, `cargo fmt --check`, `cargo clippy --all-targets -D warnings` na
końcu; `graphics/gcn`: testy i clippy.

| Wyrocznia | Przed (8c, `c02c87a`) | Po |
|---|---|---|
| Test różnicowy, `interp_cases` (275) | 225 zgodnych, 7 odrzuconych przez obie strony | **246 zgodnych + 1 błąd interpretera = błąd modułu** (247 modułów); 6 odrzuconych przez obie; odmowy 8d: atomiki 2, `s_memtime` 1; pamięć porównywana bajt po bajcie |
| Korpus unemups4 (201) | 131 | **157 przetłumaczonych, 157 zgodnych** (39 przebiegów z błędem pamięci po obu stronach). Szacunek był 150–157 |
| Korpus LLVM `cfg_corpus` (159) | 60 | 60 (bez pamięci) |
| **Nowy korpus LLVM z buforami** (60, `oracle/cfg_corpus.py`, `buffer_corpus.txt`) | 0 (wszystkie: „port 8d”) | **59 zgodnych** w 472 przebiegach (8 fal na program; losowe V#: krok, rekordy, swizzle, ADD_TID, formaty, niepowiązane, spakowane, krótkie; 14 przebiegów z błędem po obu stronach); 1 odmowa: odczyt skalarny pod warunkiem rozbieżnym czytany potem przez VALU (R-f z 8c) |
| Konwersje przy odczycie (`buffer_formats.rs`) | — | każdy kod 8-bitowy w 7 NFMT i 16-bitowy w 8 NFMT, bitowo jak interpreter (47 przebiegów) |
| Konwersje przy zapisie | — | 3 101 wartości f32 (każdy wykładnik × znak × 6 mantys, ±0, ±inf, NaN, denormale, krańce formatów) we wszystkich 9 zapisywalnych formatach 8/16 bit, bitowo jak interpreter |
| Reguły i wrogie wejście (`buffer_rules.rs`) | — | 12 nazwanych błędów; zgodność albo zgodny błąd: VA ≥ 2^40, strona niemapowana, `short` przez słowo i przez strony, `s_buffer_load` częściowo poza zakresem, `s_load` niemapowany (każde wywołanie), TYPE ≠ 0, spakowany i nieczytelny format w czasie wykonania, V# niepowiązany; zapis do strony tylko do odczytu: `Fault::Memory` w pasach EXEC |
| R-M5 | — | dwa pasy w jednym słowie: zgłoszona granica, nie zgodność; dwa pasy w połówkach słowa: brak granicy i zgodność (zapis atomikami) |
| `flow_props` | 177/300; kształty CFG 8 124 | 177/300; kształty CFG 8 126 (dwa kształty z SMRD tłumaczą się) |

**Uwagi.**

- **R-M1 kosztuje dziś 0, ale shadery obliczeniowe gier na nią trafią** (odczyt po zapisie w tym
  samym programie, choćby do innego bufora). Zniesienie wymaga dowodu kolejności w obrębie pasa
  i rozłączności między pasami; to osobne zadanie, nie teraz.
- Test różnicowy z pamięcią: `support::MemImage` (sterta z tablicą stron), `run_mem`,
  `run_interp_mem`, `compare_memory`.
- `check_faults` zna błąd pamięci odczytu skalarnego. Zgłasza go każde wywołanie, które wykonuje
  odczyt, także pas spoza EXEC. Pas, który interpreter uruchamia sam i który trafia na odczyt,
  musi go mieć; każdy inny pas może go mieć albo nie.
- Korpusy dostają losowe strony 0–3 i program pod `CODE_VA` (pula stałych `s_getpc`), z osobnego
  generatora, więc fale się nie zmieniają.
- **Tryb NaN hosta.** W 11 z 472 przebiegów korpusu LLVM z buforami pamięć różni się tylko
  bitami NaN. To nazwane odstępstwo trybu (S21). Bity NaN zapisane jako bajty (`trunc` do `i8`)
  nie dają się odróżnić od danych, więc w tym trybie test tłumaczy tę samą falę jeszcze raz w
  trybie GCN i wymaga dokładnej zgodności (MEASURED: wszystkie 11 zgodne). W trybie GCN takich
  przebiegów jest 0.
- Testy `buffer_formats` trwają około 4 min (moduły po 250 instrukcji pamięci).

## Review koordynatora, runda 1

Wartości „przed” są MEASURED na `c6ac581`: te same testy na nienaprawionym kodzie. Testy
interpretera są w `graphics/gcn/tests/interp_memory.rs`, testy rekompilatora w
`tests/buffer_rules.rs`.

| # | Ustalenie | Przed (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| A1 (a) | Zapis po odczycie innego pasa (WAR): pasy 0–31 i 32–63 to na hoście osobne grupy | `war_vector`: pas 0 `v3 = 0x120`, interpreter `0x5a5b0080` | granica R-M6 (ASSUMED), mapa czytających w ABI testowym | zgłoszona granica (`store_after_load_across_lanes`) |
| A1 (b) | Odczyt skalarny przed zapisem innego pasa łamie INV 4 | `war_scalar`: pas 0 `s12 = 0x128`, interpreter `0x5a5b00a0` | reguła R-M7: bariera nad falą po odczycie skalarnym (compute, jedna fala na grupę), inaczej nazwany błąd | zgodny; VS/PS, po `lane_fault` i w obszarze: nazwane błędy (`scalar_load_before_a_store_rules`) |
| A2 | `StateAbi::begin` nie zerował `mem`: druga próba translacji (zapis w pętli) używała id z pierwszej | `spirv-val`: „ID '371[%371]' has not been defined” | `begin` zeruje; kontrakt w `HostAbi::begin` | zapis w pętli fali i w pętli per pas: zgodne (`stores_in_loops_run`) |
| A3 | UB w operacjach liczonych i odrzucanych | brak objawu na MoltenVK (nie umiem zmierzyć UB) | szerokość konwersji wąskich wymuszona na 8 albo 16; `exact_quotient`: `1 ≤ a < 2^17`, `1 ≤ den ≤ 2^16` (strażnik w shaderze), komentarz poprawiony; NaN → 0 przed `FClamp` i konwersją; wejście `f16_to_f32` maskowane do 16 bitów | konwersje nadal bitowo jak interpreter (47 + 9 przebiegów) |
| A4 | Zapis 16-bit na granicy stron zapisywał pierwsze słowo przed sprawdzeniem drugiego | `a_store_across_pages_is_all_or_nothing`: bajt pierwszej strony zmieniony | oba słowa tłumaczone i sprawdzane przed pierwszym zapisem (także odczyt); świadek (mapa właścicieli) też po sprawdzeniu | żaden bajt nie zmieniony, `Fault::Memory` (strona niemapowana i tylko do odczytu) |
| A5 | Wpis L1 jako baza L2 bez maski | `level_1_entries_are_masked` z bitami 0b101 w L1: rozjazd | `& !7` w `map_walk`; kontrakt: niskie 3 bity zero | zgodny |
| A6 | SMRD: `0xffffffff_ffff0000 + 0x20000` zawija na 0x10000 | interpreter bez błędu, moduł czyta 0x10000 | suma ponad 2^64 to błąd pamięci po obu stronach (ASSUMED: przewodnik 7.2.1 „BASE + OFFSET, truncated to a Dword address” nie mówi o zawinięciu) | błąd pamięci w obu (`smrd_address_overflow_faults`) |
| I1 | MIMG: SRSRC/SSAMP poza tablicą SGPR | panika `vmem.rs:891` | `sgpr_ok`/`vgpr_ok` dla zasobu, samplera, adresu, danych | nazwany błąd |
| I2 | DS bez kontroli przydziału | `ds_read_b32 v5` przy 4 VGPR: `Ok` | `ds_widths` i `vgpr_ok` dla adresu, data0, data1, celu | nazwany błąd |
| I3 | `off + byte`, `at + 4k` w `u32` | panika `vmem.rs:392` (`dwordx2` przy `0xfffffffc`) | `wrapping_add` | bez paniki |
| I4 | SOFFSET sprawdzany dopiero za `EXEC == 0` | `Ok` | kontrola przed bramką | nazwany błąd |
| I5 | Testy swizzle i SMRD sprawdzały tylko brak paniki | — | wartość pod adresem policzonym ręcznie (swizzle: `0xfff01340`) | zgodne |
| I6 | `cfg_corpus.py` bez kontroli wersji `llc` | — | asercja „LLVM 21.1.8” przed zapisem | `llc` 23.1.2: `AssertionError`; z 21.1.8 oba pliki bajt w bajt bez zmian |
| nit | jawne `assert!(t.boundary.is_empty())` w obu testach korpusów | — | dodane | — |

**A3, przegląd operacji nieokreślonych w `mem.rs`:**

- usunięte:
  - przesunięcie o 32 w `to_reg`/`from_reg` dla 32 bitów;
  - przesunięcie o −1 dla formatu nieprawidłowego (bits = 0);
  - dzielenie przez 0 w `exact_quotient` (`max = 0` przy bits = 0);
  - `FindUMsb(0) = −1` i przesunięcia ≥ 64 przy `q = 0`;
  - `ConvertFToS` poza zakresem `i32` dla 32 bitów (`smax = 2^31 − 1`);
  - NaN w `FClamp` i konwersji;
  - śmieci w wyższych bitach wejścia `f16_to_f32`;
- sprawdzone bez zmian:
  - `read_bits` (przesunięcie 32 − sh wybrane na 0 przy sh = 0);
  - `width_mask` (bez przesunięcia o 32);
  - `buffer_offset` (dzielniki ≥ 2);
  - `span` (przesunięcia < 64);
  - `map_walk` (stałe przesunięcia).

**Koszt R-M7 (MEASURED; dla każdego korpusu: programy z odczytem skalarnym i zapisem
wektorowym, potem odmowy w compute i w VS/PS):**

| Korpus | Odczyt skalarny + zapis | Compute: odmowy R-M7 | Compute: tłumaczone z barierą | VS/PS: odmowy |
|---|---|---|---|---|
| `interp_cases` (275) | 0 | 0 | 0 | 0 |
| LLVM `cfg_corpus` (192 z ręcznymi) | 0 | 0 | 0 | 0 |
| unemups4 (201) | 0 | 0 | 0 | 0 |
| LLVM z buforami (60) | 33 | **27** (16 po instrukcji mogącej zatrzymać część pasów, 11 w obszarze per pas) | 6 | **33** |

- Korpus LLVM z buforami spada z 59 na **33 zgodne**. Generator stawia `s_buffer_load` za
  odczytami wektorowymi i pod warunkiem rozbieżnym.
- **Koszt jest duży, więc zgodnie z poleceniem zatrzymuję się przed szukaniem sprytniejszej
  reguły.** Kierunki do decyzji, niewdrożone:
  - błąd per pas przed barierą nie kończyłby wywołania (flaga i pominięcie skutków do bariery);
  - odczyt skalarny przeniesiony przed pierwszą instrukcję mogącą zatrzymać pas (kolejność
    instrukcji skalarnych w programie bez zależności od nich);
  - bariera przed pierwszym zapisem, gdy wszystkie zapisy są na poziomie 0;
  - dowód rozłączności zakresu odczytu skalarnego i zapisów (pochodzenie V#), czyli to, czego O-1
    unika.

**Q1–Q5 (semantyka wspólna dla interpretera i rekompilatora):**

- **Q1, `s_buffer_load` przy stride ≠ 0.** Przewodnik 7.2.2: „Stride is zero: clamp if (offset
  >= num_records)” i „Stride is non-zero: clamp if (offset > (stride * num_records))”. Przewodnik
  7.4: „If the memory address is out-of-range (clamped), the operation is not performed for any
  Dwords that are out-of-range.” (READ)
  - Rozmiar `num_records × stride` i sprawdzanie per słowo to READ.
  - Granica „koniec słowa ≤ rozmiar” zamiast „początek > rozmiar” to ASSUMED. Pytanie jest w F1.
- **Q2, raw (stride 0), element częściowo poza zakresem.** Przewodnik 8.1.5.3: „If ((const_stride
  == 0) && (buffer_offset >= (const_num_records – sgpr_offset))” oraz „Load/store-format-*
  instructions and atomics are either completely in-range or completely discarded.
  Load/store-dword_x2 and x4 are range-checked per component.” (READ)
  - Według tekstu liczy się tylko początek. Interpreter wymaga, żeby cały element (format) albo
    całe słowo (dword) się zmieściły: to ostrzejsze odczytanie, ASSUMED, pytanie w F1.
  - Komentarz w kodzie cytuje warunek na początku; odczytanie zostaje do F1, bez zmiany
    semantyki.
- **Q3, stride ≠ 0.** Tekst przewodnika (8.1.5.3, wyżej): `index >= num_records` albo
  `(idxen | add_tid) && offset >= stride`. (READ)
  - `offset` to `vgpr_offset + inst_offset` przed swizzle (8.1.5). Długość i swizzle nie
    występują, a przy `idxen = add_tid = 0` nie ma sprawdzenia `offset`. Kod robi dokładnie to.
  - Osobno: 8.1.5 mówi „num_records … (if stride<=1, this is bytes)” i „raw = (const_stride <=
    1)”, a kontrola zakresu mówi o `const_stride == 0`. Stride 1 jest więc niejednoznaczny. Kod
    (jak interpreter) traktuje go jako indeksowany. ASSUMED, pytanie w F1.
- **Q4, `dfmt == 0` przy `buffer_load/store_dword`.** Przewodnik 8.1.4, NOTE: „The resource's data
  format must not be INVALID; that format has special meaning (unbound resource), and for that
  case the data format is not replaced by the instruction's implied data format.” (READ) Dotyczy
  właśnie formatów wyprowadzonych z opcodu.
- **Q5, `tbuffer_*` przy V# z DFMT = 0.** Tabela 8.4 i 8.1.4: format instrukcji zastępuje format
  zasobu. Czy DFMT = 0 w zasobie dalej znaczy „niepowiązany”, przewodnik nie mówi. ASSUMED (jak
  interpreter: tak), pytanie w F1.

**Wyrocznie po rundzie 1** (oba tryby NaN):

- test różnicowy: 246 zgodnych + 1 błąd interpretera, któremu odpowiada błąd modułu (247
  modułów);
- unemups4: 157/157;
- LLVM `cfg_corpus`: 60;
- LLVM z buforami: **33** (R-M7: 27 odmów);
- konwersje: bez zmian, bitowo zgodne;
- `flow_props`: 177/300, kształty CFG 8 126.

## Review koordynatora, runda 2

Wartości „przed” są MEASURED na `11c428e` (te same testy na nienaprawionym kodzie; dla B5 po
stronie rekompilatora: z naprawionym interpreterem i nienaprawionym `mem.rs`). Testy interpretera
są w `graphics/gcn/tests/interp_memory.rs`, testy rekompilatora w `tests/buffer_rules.rs`,
`tests/flow_props.rs`, `tests/page_walk.rs` i `tests/buffer_formats.rs`.

| # | Ustalenie | Przed (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| B1 | Instrukcja mogąca zakończyć wywołanie (`fault_stop`: `OpReturn`) w bloku zatrzasku pętli GCN była tłumaczona w konstrukcji kontynuacji SPIR-V; `compile_full` zwracał `Ok` dla nieprawidłowego modułu | `fault_capable_instructions_in_a_latch`: 6 z 6 przypadków (`s_buffer_load`, `s_load`, `buffer_load`, `buffer_store`, `v_div_scale`, `v_div_fmas`) odrzuca `spirv-val` („continue construct … not structurally post dominated by the back-edge block”); test własności: 111 z 3627 modułów nieprawidłowych | zatrzask w ciele pętli, za pętlą jednokrotną (niżej) | 6 z 6 zgodnych z interpreterem, oba `s21`; pętla jednoblokowa zgodna; test własności: 0 z 3321 nieprawidłowych |
| B2 | `s_barrier` emitowany wszędzie; `OpControlBarrier` pod sterowaniem per pas albo po błędzie per pas zawiesza | `s_barrier_rules`: tłumaczony w ramieniu EXEC, po `v_div_scale`/`v_div_fmas` i w etapie bez bariery | warunki R-M7 dla `s_barrier` (poziom 0, bez `lane_fault`, etap z barierą), inaczej nazwany błąd; kontrakt w `HostAbi::barrier` | trzy nazwane błędy; na poziomie 0 zgodny |
| B3 | `map_walk`: `has1` z wpisu przed maską `& !7`; wpis L2 z bitami uprawnień i ramką 0 dawał stronę pod adresem 0 | `page_walk::a_broken_table_maps_nothing`: „level-1 flags only: load at device address 0x8”; „frame 0: access at device address 0x124” | `has1` z wpisu po masce; `page != 0` w `ok` | odczyty tylko w L1 i L2, wynik 0 |
| B4 | Atomiki mapy właścicieli w ABI testowym relaksowane (wzorzec store-buffering) | `owner_map_atomics_are_acquire_release`: semantyka 0 | `AcquireRelease | UniformMemory`, zasięg urządzenia, po obu stronach | semantyka 0x48 we wszystkich atomikach na `StorageBuffer` |
| B5 | `s_buffer_load` do VCC/M0/EXEC bez kontroli `num_records` po obu stronach | interpreter: `scalar_buffer_loads_to_special_registers_are_range_checked` pada; rekompilator: „lane 0: Vcc(Lo) = 0x5a5b0000, interpreter 0xdddddddd” | kontrola per słowo po obu stronach, słowo poza zakresem zostaje | zgodne dla `num_records` 0, 4 i 8 |
| I1 | `v_interp_mov_f32` czytał `vgpr[vsrc]` przed sprawdzeniem selektora; `v_movrel*` czytał VGPR0 przy pustym pliku | panika `mod.rs:744` (słowa `c8060d62`, 8 VGPR, plik ucięty), panika `valu.rs:563` | selektor przed pętlą pasów, VSRC nigdy nie jest czytany jako VGPR; `vgpr_ok(0)` w `v_movrel*` | nazwane błędy; fuzzer recenzenta z `ZZ_TRUNC` (i `ZZ_MULTI`): 0 różnych panik (przed: 1) |
| I2 | `ds_widths` bez nazw `f64` | `ds_max_rtn_f64 v[7:8]` przy 8 VGPR: liczony jako 1 VGPR, dochodzi do opkodu | `f64` liczy 2 VGPR | nazwany błąd |
| T1 | `dword_offsets_wrap` sprawdzał tylko brak paniki | test z wartością przechodzi też przed (zachowanie było dobre) | słowo 0 (offset 0xfffffffc) poza `num_records`, słowo 1 (offset 0 po zawinięciu) to słowo spod bazy | `(0, 0x0badcafe)` w każdym pasie |
| T2 | Reguła „DFMT = 0 to zasób niepowiązany” (Q4, Q5) bez testu rozstrzygającego | — (test, nie poprawka) | baza, rekordy i pozostałe pola niezerowe, DFMT = 0: `buffer_load_dword`, `tbuffer_load_format_x`, `buffer_store_dword`, `tbuffer_store_format_x` | zera, żaden zapis, po obu stronach |
| T3 | Brak testu odmowy R-M7 po `v_div_scale` i `v_div_fmas` | — | test z dokładnym komunikatem | oba odrzucone |
| T4 | `a_store_across_pages_is_all_or_nothing` bez strony interpretera | — | interpreter z pamięcią, której strony tylko do odczytu odrzucają zapis w całości | błąd pamięci po obu stronach, pamięć bajt w bajt równa |
| T5 | A3 bez testu | na `c6ac581` (przed A3) test pada: dzielnik `OpUDiv` w `exact_quotient` bez dowodu ≥ 1 | test strukturalny modułu | 11 dzieleń w module odczytu 32-bit i w module formatu z czasu wykonania, każdy dzielnik ≥ 1 |
| T6 | Tekst R-M6 mówił tylko o WAR | — | tekst w `mem.rs` i wyżej w notatce: oba kierunki | — |
| T7 | Q1–Q5 bez dokładnych cytatów | — | cytaty niżej, ze stronami | — |

### B1: dlaczego sam blok w ciele nie wystarczył

- Polecenie: tłumaczyć instrukcje zatrzasku w bloku ciała, do którego skacze każdy `continue`;
  cel kontynuacji SPIR-V trzyma tylko skok wstecz.
- Po tej poprawce test własności (niżej) dalej znajdował 17 z 3627 modułów nieprawidłowych
  (MEASURED): „block … exits the selection headed by …, but not via a structured exit”.
  - `continue` z wnętrza selekcji może skoczyć tylko do łączenia albo celu kontynuacji
    najbliższej pętli. Zwykły blok w ciele nie jest żadnym z nich.
- Postać ostateczna (`flow.rs`, `Emitter::lp`), gdy pętla GCN ma blok kontynuacji:
  - ciało biegnie w pętli SPIR-V jednokrotnej (jak wywołanie podprogramu), której łączeniem jest
    blok `latch`; `continue` GCN to skok do `latch` (wyjście strukturalne z każdej głębokości
    selekcji);
  - `break` GCN nie może opuścić pętli jednokrotnej do łączenia pętli zewnętrznej. Ustawia więc
    zmienną `Private` `bool` (`flag`) i skacze do `latch`. Pierwsza instrukcja `latch` to test
    flagi, który wysyła takie wywołanie do łączenia pętli. Flaga jest zerowana na początku każdej
    iteracji. Zmienna powstaje tylko, gdy ciało ma `break` (`exits(body).brk`);
  - w `latch` (już w ciele pętli zewnętrznej) idą instrukcje bloku kontynuacji i jego skok;
    `header` GCN to teraz cel kontynuacji SPIR-V, który zawiera tylko `OpBranch` do nagłówka;
  - cel kontynuacji pętli jednokrotnej jest nieosiągalny i skacze do jej nagłówka.
- Pętla bez bloku kontynuacji i pętla podprogramu bez zmian: ich cel kontynuacji już był samym
  skokiem wstecz.

**Dowód, że B4 i reguły pasów nieaktywnych dalej obowiązują (READ z kodu):**

1. Instrukcje zatrzasku wykonują dokładnie te wywołania co przed: te, które doszły do
   `continue` GCN albo spadły z końca ciała. Wywołanie po `break` przechodzi przez `latch`, ale
   test flagi jest tam pierwszy, przed jakąkolwiek instrukcją zatrzasku. Flaga jest prawdą tylko
   po `break` w tej iteracji.
2. Fakty statyczne w `latch` to, jak przed, złączenie `cont_states`. Stany przy `break` są
   zapisywane w chwili `break`, jak przed. Translacja zatrzasku stoi, jak przed, przed
   `c.leave()`, więc pętla per pas tłumaczy zatrzask w swojej instancji.
3. B4 to ten sam kod na tym samym terminatorze, z tym samym `way`. Następnik dynamiczny skoku
   wstecz się nie zmienia: cel kontynuacji skacze tylko do nagłówka.
4. R-c, R-h i R-e to decyzje `selection()` z drzewa regionów i `exits()`; drzewo się nie
   zmienia. Pętla jednokrotna nie jest pętlą GCN: nie dokłada `LoopCtx`, więc głębokość
   `self.loops` (sprawdzenie powrotu z podprogramu) i `lp_tag` (R-e) są te same. Pas, który
   wychodzi testem wyjścia (R-e), wykonuje `break`, czyli flagę, `latch` i łączenie, bez żadnej
   instrukcji po drodze.

**Audyt wczesnych wyjść (READ z kodu):**

- Cel kontynuacji każdej pętli SPIR-V to teraz sam `OpBranch` do nagłówka: pętla GCN z blokiem
  kontynuacji, bez niego, pętla podprogramu (`inline`) i pętla jednokrotna. W konstrukcji
  kontynuacji nie ma więc ani `OpReturn`, ani selekcji.
- `fault_stop` (`regs.rs`): selekcja z `OpReturn` w ramieniu i łączeniem zaraz za nią; stoi w
  ciele pętli albo poza pętlą, co jest dozwolone.
- `s_endpgm` (`Emitter::block`): `OpReturn`; blok kontynuacji kończący się `s_endpgm` to błąd
  kształtu („a continue block that does not branch”).
- Powrót z podprogramu: skok do łączenia pętli podprogramu, tylko gdy jest ona najbliższą pętlą
  (`self.loops.len() == depth`); powrót z pętli podprogramu to nazwany błąd.
- `break`: do łączenia najbliższej pętli albo (z flagą) do `latch`, łączenia pętli
  jednokrotnej. `continue`: do `latch` albo do celu kontynuacji. Oba to wyjścia strukturalne z
  każdej głębokości selekcji.
- Selekcja bez łączenia GCN dostaje nieosiągalne łączenie (`OpUnreachable`).
- Wywołanie (`call`): łańcuch selekcji po kandydatach, łączenia zamykane w odwrotnej kolejności,
  `fault_stop` (NoSubroutine) w ostatnim ramieniu „else”.

**Test własności** (`flow_props::every_module_returned_is_valid_spirv`): generator grafów
`cfg_program` z instrukcjami z `FAULTING` w losowych blokach (7 rodzajów: oba odczyty skalarne,
odczyt i zapis wektorowy, `v_div_scale`, `v_div_fmas`, `s_barrier`), bez zapisu w co drugim
programie (inaczej R-M7 odrzuca odczyty skalarne), i podprogram z `v_div_scale`, selekcją,
odczytem wektorowym i powrotem w każdym ramieniu dla wywołań. `spirv-val` dla każdego modułu,
który `compile_full` zwraca. MEASURED: 12 000 programów, 3321 przetłumaczonych, 0
nieprawidłowych (przed B2: 3627 przetłumaczonych; na `11c428e`: 111 nieprawidłowych, z samym
blokiem w ciele: 17). Test recenzenta `latch_fault`: 7 z 7 zgodnych; `rm7_fuzz`, `rm6_*`:
bez rozjazdów.

### B2–B5 i interpreter: szczegóły

- **B2.** Komunikaty:
  - „s_barrier under per-lane control flow (the host barrier would not be met by every
    invocation; port 8d, rule R-M7)”;
  - „s_barrier after an instruction that may stop some lanes (the host barrier would not be
    met by every invocation; port 8d, rule R-M7)”;
  - z ABI testowego przy `wave_barrier = false`: „s_barrier in a stage without a barrier
    (vertex, pixel)”.
  - Korpusy bez zmian liczb (żaden nie ma `s_barrier` w takim miejscu). Przewodnik 4.3, strona
    4-2: „When multiple wavefronts are in a work-group, the S_BARRIER instruction can be used to
    force each wavefront to wait until all other wavefronts reach the same instruction”.
    Bariera dotyczy fal; w modelu interpretera (jedna fala na grupę) nie robi nic, a wykonawca z
    `OpControlBarrier` czeka na wywołania, stąd warunki R-M7.
- **B3.** Granica: wpisu z niezerowym, ale błędnym adresem przejazd nie sprawdzi; to kontrakt
  wykonawcy (sekcja kontraktu wyżej). Test na GPU byłby UB, więc `tests/page_walk.rs` liczy
  przejazd na CPU: mały ewaluator jedynego bloku `map_walk` zapisuje każdy odczytany adres.
- **B4.** Każdy dostęp do mapy to read-modify-write. RMW czyta ostatnią wartość przed sobą w
  porządku modyfikacji miejsca, a z acquire-release porządkuje się za nią. Dla pary „pas A:
  zamiana słowa zapisującego, potem odczyt maski czytających; pas B: ustawienie bitu w masce,
  potem odczyt słowa zapisującego” jedna ze stron widzi więc drugą. Relaksowane RMW tego nie
  dają. Objawu na MoltenVK nie zaobserwowałem, więc test sprawdza moduł.
- **B5.** Przewodnik 7.4, strona 7-3: „Memory Address – If the memory address is out-of-range
  (clamped), the operation is not performed for any Dwords that are out-of-range.” Tekstu, który
  wyłączałby VCC, M0 albo EXEC, w rozdziale 7 nie znalazłem (READ: 7.1–7.4). Słowo poza zakresem
  zostaje po obu stronach. Stara wartość jest czytana jak każde źródło skalarne, więc maska per
  pas jako stara wartość dalej jest nazwanym błędem W2 (MEASURED: `v_cmp_lt_u32_e64 s[10:11]`,
  potem `s_buffer_load_dwordx2 s[10:11]`: „a per-lane mask read as a value”).
- **I1, audyt indeksów rejestrów w `gcn::interp` (READ):** każde `vgpr[...]` i `sgpr[...]` w
  `interp/*.rs` stoi za `vgpr_ok`/`sgpr_ok` (te używają `min(przydział, długość)`) albo czyta
  przez `get`. Wyjątki przed poprawką: `vintrp` (VSRC selektora) i `vmovrel` (VGPR0 przy pustym
  pliku). SGPR to tablica 104 słów, a `cfg` przyjmuje pary wywołań tylko parzyste < 103, więc
  `pair`/`set_pair` mieszczą się w tablicy. Wywołanie i powrót nie sprawdzają przydziału SGPR
  (nie długości): stan bez zmian, poza zakresem tego punktu.

### T7: Q1–Q5 z dokładnymi cytatami

Źródło (READ): AMD „Sea Islands Series Instruction Set Architecture” (grudzień 2013, 316 stron),
plik lokalny `~/src/unemu-org/oracles/amd/ci-isa.pdf` (poza repozytorium; SHA-256
`a62ed1c0c1fb3f3215ed6cf45218c70d4caf059398906f645d6a366a70abde98`), tekst z `pdftotext
-layout`. Strony podaję jako numer przewodnika i numer strony PDF.

- **Q1, `s_buffer_load` przy stride ≠ 0.**
  - 7.2.2, strona 7-2 (PDF 58): „The address is clamped if: • Stride is zero: clamp if (offset
    >= num_records) • Stride is non-zero: clamp if (offset > (stride * num_records))”.
  - 7.4, strona 7-3 (PDF 59): „Memory Address – If the memory address is out-of-range
    (clamped), the operation is not performed for any Dwords that are out-of-range.”
  - Tabela 8.5, przypis 1, strona 8-9 (PDF 69): „Buffer Size (in bytes) = (stride==0) ?
    num_elements : stride * num_elements.”
  - READ: rozmiar `num_records × stride` (przy stride ≠ 0) i decyzja per słowo. ASSUMED:
    słowo jest w zakresie, gdy jego koniec ≤ rozmiar (tekst porównuje sam `offset`). Pytanie w F1.
- **Q2, raw (stride 0), element częściowo poza zakresem.**
  - 8.1.5.3, strona 8-8 (PDF 68): „If ((const_stride == 0) && (buffer_offset >=
    (const_num_records – sgpr_offset)) – If op is a write or atomic, drop the write. – If op is
    a read or atomic, return 0.”
  - Tamże: „Load/store-format-* instructions and atomics are either completely in-range or
    completely discarded. Load/store-dword_x2 and x4 are range-checked per component.”
  - READ: sprawdzany jest początek. ASSUMED (jak interpreter): cały element (format) albo całe
    słowo (dword) musi się zmieścić. Pytanie w F1.
- **Q3, stride ≠ 0.**
  - 8.1.5.3, strona 8-8 (PDF 68): „If (const_stride != 0 && ((index >= const_num_records) ||
    ((inst_idxen | const_add_tid_enable) && (offset >= const_stride)))”.
  - 8.1.5, strona 8-7 (PDF 67): „offset = (inst_offen ? vgpr_offset : 0) + inst_offset” oraz
    „raw = (const_stride <= 1)”.
  - 8.1.5, strona 8-6 (PDF 66): „const_num_records[31:0] – Number of records in the buffer of
    size stride (if stride<=1, this is bytes).”
  - READ: warunek jak w kodzie. ASSUMED (jak interpreter): stride 1 jest indeksowany (kontrola
    zakresu mówi `const_stride == 0`, adresowanie `<= 1`). Pytanie w F1.
- **Q4, `dfmt == 0` przy `buffer_load/store_dword`.**
  - 8.1.4, strona 8-6 (PDF 66): „Data format derived – The data format is derived from the
    opcode and ignores the resource definition.” oraz „NOTE: The resource’s data format must not
    be INVALID; that format has special meaning (unbound resource), and for that case the data
    format is not replaced by the instruction’s implied data format.”
  - Tabela 8.5, przypis 1, strona 8-9 (PDF 69): „A resource set to all zeros acts as an unbound
    texture or buffer (return 0,0,0,0).”
  - READ: DFMT = 0 w zasobie to niepowiązany zasób także dla formatu wyprowadzonego z opkodu.
    Test T2 rozstrzyga to po obu stronach.
- **Q5, `tbuffer_*` przy V# z DFMT = 0.**
  - Tabela 8.4, strona 8-5 (PDF 65): `TBUFFER_LOAD_FORMAT_*` i `TBUFFER_STORE_FORMAT_*`: Data
    Format „instruction”, Num Format „instruction”. Tamże: „Instruction – The instruction’s dfmt
    and nfmt fields are used instead of the resource’s fields.”
  - NOTE z 8.1.4 (cytat w Q4) mówi o „instruction’s implied data format”, czyli o formacie
    wyprowadzonym, nie o polach `tbuffer`. ASSUMED (jak interpreter): DFMT = 0 w zasobie i tu
    znaczy niepowiązany. T2 sprawdza, że obie strony robią to samo; czy sprzęt też, rozstrzygnie
    F1.

### Uwagi na późniejsze fragmenty (tylko notatka)

- `Ctx::stores_possible` (`lib.rs`) liczy tylko nazwy MUBUF/MTBUF z „store”. 8e musi dodać
  `image_store*` i atomiki obrazów (R-M1 i R-M7 opierają się na tej fladze).
- Komunikat H-pas dla odczytu wartości rozbieżnej przez SMRD (adres albo offset) mówił „vector
  instruction”. Teraz SMRD ma własny tekst: „a scalar value written under per-lane control flow
  is read by a scalar memory instruction outside that region (H-pas, not proven)”
  (`smrd_reading_a_diverged_value_names_itself`). Pozostałe komunikaty bez zmian.

**Wyrocznie po rundzie 2** (MEASURED, oba tryby NaN, bez zmian wobec rundy 1):

- test różnicowy: 246 zgodnych + 1 błąd interpretera, któremu odpowiada błąd modułu; 6 odrzuconych
  po obu stronach;
- unemups4: 157/157;
- LLVM `cfg_corpus`: 60;
- LLVM z buforami: 33 (R-M7 bez zmian);
- konwersje: bitowo zgodne;
- `flow_props`: 177/300, kształty CFG 8 126; nowy test własności: 3321 modułów, 0 nieprawidłowych.

## Review koordynatora, runda 3

Wartości „przed” są MEASURED na `acd3df4` (te same testy na nienaprawionym kodzie), poza C2,
gdzie kod przed poprawką zawiesza GPU (pomiar recenzenta: przekroczony czas) i zgodnie z zasadą o
zawieszeniach nie uruchamiałem go ponownie. Testy: `tests/buffer_rules.rs` (sekcja rundy 3),
`tests/page_walk.rs`, `tests/flow_props.rs`, `tests/support/mod.rs` (`check_faults_with`,
`lanes_end`).

| # | Ustalenie | Przed (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| C1 | Odczyt skalarny w ramieniu per pas nie ustawiał `Flow::lane_fault`; `s_barrier` za ramieniem był emitowany | `scalar_load_in_an_arm_may_stop_some_lanes` (przypadek recenzenta b01 i jego wariant z `s_buffer_load`): `Ok`, moduł przetłumaczony | `smrd` ustawia `lane_fault`, gdy `c.divergent() > 0` (ramię EXEC i pętla per pas); zdanie dowodu R-M7 poprawione | nazwany błąd „s_barrier after an instruction that may stop some lanes …”; test własności: 3320 modułów (o 1 mniej), 0 nieprawidłowych |
| C2 | Błąd per pas zatrzymuje tylko swoje wywołania; pozostałe biegną dalej, aż do zawieszenia albo do błędu, którego interpreter (zatrzymujący całą falę) nie widzi | recenzent: 51 rozjazdów „ORACLE-GAP” w ok. 4200 przebiegach, 1 przekroczony czas GPU | znacznik fali (niżej) | `a_fault_stops_the_wave_within_one_iteration`: pasy 0–31 `DivScale`, pasy 32–63 `Wave`, koniec w czasie; przebiegi recenzenta: 0 rozjazdów (niżej) |
| C3 | `map_walk` maskował ramkę tylko `!3` | `page_entry_low_bits_are_ignored`: „bit 2 set: access at device address 0x30000004000” | maska `!(2^14 − 1)`; kontrakt: bity 2–13 wpisu L2 zero i ignorowane | dostęp w stronie; ABI testowe układa strony pod adresami urządzenia wyrównanymi do 16 KiB (przesunięcie w `MemImage::fix`) |
| C4 | Odczyt skalarny do VCC czytał starą wartość także bez kontroli zakresu | `scalar_load_into_vcc_after_a_compare` (b. recenzenta c01, c02): „a per-lane mask read as a value” | stara wartość tylko przy `limit.is_some()` (`s_buffer_load`) | zgodne z interpreterem |
| C5 | Ramię nieaktywnych pasów jako `continue` do zatrzasku (a03) | odmowa R-c | bez zmiany (niżej) | odmowa R-c, kandydat |

### C2: model błędu fali

- **Znacznik.** `HostAbi::fault` po zgłoszeniu błędu ustawia znacznik fali; `HostAbi::wave_faulted`
  go czyta. W ABI testowym to osobne słowo `WAVE_FAULT` (słowo `REC + 1` rekordu wyjścia pasa 0,
  wcześniej nieużywane), atomowe OR w zasięgu urządzenia i atomowy odczyt (relaksowany).
  Osobne słowo, bo słowa błędów są per pas, a odczyt musiałby przejść 64 słowa.
- **Sprawdzenia.** Na początku każdej iteracji każdej pętli GCN (blok `first`, tuż za nagłówkiem
  `OpLoopMerge`, czyli za każdym skokiem wstecz i przy wejściu) i po każdym wstawionym
  podprogramie (w ramieniu wywołania, przed łączeniem). Ustawiony znacznik: `fault_stop` z
  nowym `Fault::Wave` (bit 128, „zatrzymane, bo inne wywołanie fali zgłosiło błąd”).
  `s_endpgm` kończy wywołanie i tak.
- **Dowód zakończenia (READ z kodu).**
  1. Każdy cykl w grafie przepływu modułu przechodzi przez skok wstecz pętli SPIR-V, a ten
     prowadzi do nagłówka, który bezwarunkowo skacze do `first`. Pętle jednokrotne (zatrzask B1,
     podprogram) mają nieosiągalny cel kontynuacji, więc nie tworzą cykli.
  2. Między dwoma sprawdzeniami wywołanie przechodzi więc ścieżkę bez skoku wstecz, ograniczoną
     rozmiarem modułu (podprogramy są wstawione, bez rekursji).
  3. Gdy znacznik jest widoczny dla wywołania (ASSUMED: zapis atomowy w zasięgu urządzenia staje
     się widoczny w skończonym czasie), wywołanie kończy się na najbliższym sprawdzeniu, błędzie
     albo `s_endpgm`, czyli najdalej po reszcie bieżącej iteracji: po ustawieniu znacznika żadne
     wywołanie nie wykonuje więcej niż jednej iteracji pętli.
  4. Wywołanie poza pętlą kończy się w skończonej liczbie kroków (brak cykli).
  - Strażnik wykonawcy (`op-3yj.4`) zostaje na programy, które wiszą też w sprzęcie.
- **R-M7 i bariery.** Zatrzymanie z `Fault::Wave` nie ustawia `lane_fault`. Znacznik ustawia
  tylko błąd. Błąd per pas już ustawia `lane_fault`, więc za nim bariery i odczyty skalarne z
  barierą są odrzucane do końca programu (łączone przez złączenia i założenie nagłówka pętli).
  Zostaje błąd na poziomie 0 bez `lane_fault`: ten sam warunek w każdym wywołaniu, więc każde
  wywołanie, które dojdzie do tej instrukcji w tej iteracji, kończy się na niej. Wywołanie, które
  ustawi znacznik w iteracji k, minęło wszystkie bariery przed tą instrukcją w iteracji k, więc
  minęły je też wszystkie inne. Żadne wywołanie nie czeka więc na barierze na wywołanie
  zatrzymane znacznikiem.
- **Uprząż.**
  - `check_faults_with`: pas w EXEC zgłasza klasę swojego biegu w pojedynkę albo `Wave`; pas,
    którego bieg w pojedynkę nie kończy się (limit kroków), tylko `Wave`. Pas poza EXEC biegnie
    tylko skalarną ścieżką fali, poza punktem, w którym interpreter zatrzymał falę. Zgłasza nic,
    `Wave` albo błąd ścieżki skalarnej (NoSubroutine, BadReturn, skalarny Memory), nigdy
    wektorowy. Co najmniej jedno wywołanie zgłasza własny błąd (wynik wysyłki to błąd).
  - **Bieg z EXEC = 0 nie jest modelem pasa poza EXEC** (MEASURED, 6 rozjazdów w 40 000
    programach generatora recenzenta przy pierwszej wersji z tym biegiem). Zmienia on decyzje
    fali na EXEC: `s_cbranch_execnz` na EXEC fali (wartość fali na początku programu) przy EXEC = 0
    idzie inną drogą niż wszystkie wywołania modułu, także te poza EXEC (przykład: program 6060,
    `s_cbranch_execnz +1; s_swappc_b64`). Dlatego pas poza EXEC sprawdzam klasą błędu, nie
    biegiem.
  - `lanes_end`: gdy bieg całej fali kończy się błędem, bieg z EXEC = 0 i każdego pasu EXEC w
    pojedynkę muszą się skończyć w limicie kroków, inaczej program nie idzie na GPU. Kształty CFG
    `flow_props`: o 1 przebieg mniej (136 zgodnych, 14 pominiętych zamiast 137 i 13).
- **Przebiegi recenzenta** (`zz_b1.rs` z rundy 3 w kopii lokalnej, bez klasyfikacji
  „ORACLE-GAP”, z nowym `check_faults_with`; MEASURED):
  - `b1_cfg_run`, 20 000 programów (zakres z 51 rozjazdami recenzenta): 2928 zgodnych, 830
    błędów zgodnych, 502 błędy z pasami zatrzymanymi znacznikiem, 26 błędów, w których pas poza
    EXEC spotkał błąd ścieżki skalarnej za pierwszym (per pas) błędem fali, 3405 pominiętych
    (pas w pojedynkę nie kończy się); **0 rozjazdów**. Kryterium „ORACLE-GAP” recenzenta (READ z
    jego `zz_b1.rs`) to pas poza EXEC ze słowem błędu 0x4, 0x8 albo 0x10 przy klasie 0. Listy 51
    przypadków nie odtwarzam przypadek po przypadku. W tym samym zakresie każdy przebieg z błędem
    należy teraz do jednej z trzech klas wyżej: zgodny błąd, pasy zatrzymane znacznikiem, albo
    pas poza EXEC z błędem ścieżki skalarnej (26).
  - `b1_cfg_run`, 2000 programów: 319 zgodnych, 76 + 49 + 6 błędów (jak wyżej), 302 pominięte,
    0 rozjazdów. 40 000 programów: 0 rozjazdów.
  - `b1_fuzz`, 2000 programów: 296 zgodnych, 95 błędów zgodnych, 0 rozjazdów.
- **Koszt** (MEASURED, M5 Pro):
  - korpusy (`corpora` z unemups4, `differential`, release, 3 przebiegi): 17,1/16,6/16,6 s przed i
    17,1/16,1/16,2 s po, czyli bez widocznej różnicy;
  - pętla jednolita 10^6 iteracji (`v_add_f32`, `s_add_u32`, `s_cmp`, skok): ok. 40 ms przed i
    ok. 180–215 ms po. Jeden odczyt atomowy na iterację jest widoczny w ciasnej pętli
    (ok. 0,16 µs na iterację); reguła zostaje, zgodnie z decyzją.

### C5: `continue` jako ramię nieaktywnych pasów (a03)

Zostawiam odmowę R-c. Dowód nie jest krótki. Ramię aktywnych pasów jest instancją regionu
(`c.enter()`), a `continue` z jego wnętrza wychodzi z instancji bez `c.leave()` i bez
`Ctx::exec_out`, więc fakty w zatrzasku musiałyby dostać tę samą obróbkę co łączenie selekcji.
Trzeba by też pokazać, że zatrzask (tu `s_or_b64 exec`) działa jak łączenie dla obu ramion.
Kandydat na później: selekcja per pas, której łączenie GCN to blok kontynuacji pętli,
tłumaczona jako selekcja z łączeniem w `latch`.

**Wyrocznie po rundzie 3** (MEASURED, oba tryby NaN): test różnicowy 246 + 1, unemups4 157,
LLVM 60, LLVM z buforami 33, konwersje bitowo zgodne, `flow_props` 177/300, kształty CFG 8126
(136 zgodnych z 150 przebiegów, 14 pominiętych), test własności 3320 modułów, 0 nieprawidłowych.

## Review koordynatora, runda 4

Wartości „przed” są MEASURED na `ffe9ab4` (te same testy na nienaprawionym kodzie, w kopii
drzewa). Testy: `tests/buffer_rules.rs` (sekcja rundy 4), przeniesione z `zz_r4.rs` recenzenta.

| # | Ustalenie | Przed (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| M1 | Błąd interpolacji ABI testowego (`FAULT_INTERP_LDS`) tylko ustawiał bit w słowie pasa: bez zatrzymania i bez znacznika fali | `an_interpolation_fault_stops_the_invocation` (h2): pas 0 wykonał 200 000 iteracji pętli, której interpreter nie osiąga | `HostAbi::interpolate` zwraca warunek błędu, a rekompilator zgłasza go jako `Fault::Interp` (bit 256, ta sama wartość co `FAULT_INTERP_LDS`) przez `fault_stop` i ustawia `lane_fault`; kontrakt: każdy błąd programu idzie przez `HostAbi::fault` | każdy pas: `Fault::Interp`, v6 = 0, `check_faults` przyjmuje 64 pasy |
| M2 | `check_faults_with` przyjmował błąd wektorowy pasa poza EXEC (`Fault::Memory` to jeden bit dla obu rodzajów) | `a_vector_fault_outside_exec_is_rejected` (h1): „every lane Memory: Ok(64)”; recenzent: także pas 0 `Wave` przy pasie 1 (poza EXEC) `Memory` | poza EXEC `Memory` tylko w programie z odczytem skalarnym (SMRD poza `s_memtime`/`s_dcache_*`, także w podprogramach), `NoSubroutine`/`BadReturn` tylko z `s_swappc`/`s_setpc`; „co najmniej jeden własny błąd” liczony po pasach EXEC, chyba że błąd całej fali stoi na SMRD | oba przypadki odrzucone, poprawny raport przyjęty |
| m1 | `fault()` w ABI testowym robił atomowe OR znacznika bezwarunkowo | pętla 10^5 z `buffer_load_dword`: 130–145 ms | atomik pod `if when` | 127–138 ms |

**M1, przegląd miejsc błędów w ABI testowym (READ):**

- `interpolate` (`FAULT_INTERP_LDS`): był to błąd programu poza mechanizmem C2. Teraz zgłasza go
  rekompilator (`Fault::Interp`).
- `record` (`FAULT_RECORDS`, przepełnienie miejsca na eksporty i komunikaty): nie jest błędem
  programu, tylko granicą pojemności uprzęży. Interpreter nie ma odpowiednika. Porównanie
  odrzuca każdy przebieg z tym bitem (`compare`: niezerowa maska błędów; `check_faults`: bit nie
  należy do żadnej przyjętej klasy), więc taki przebieg nigdy nie jest „zgodny”.
- `mem_witness` (`FAULT_BOUNDARY`, R-M5 i R-M6): granica modelu, przebieg nie jest porównywany.
- Przejazd po tablicy stron, zasób, format, `v_div_*`, wywołania i powroty: wszystkie przez
  `fault_stop` rekompilatora, więc ze znacznikiem.

**M2: dlaczego nie klasyfikacja po offsecie.** Słowo błędu pasa nie niesie offsetu instrukcji,
więc moduł nie mówi, czy `Memory` pasa poza EXEC pochodzi z SMRD. Reguła programu („ma odczyt
skalarny”, „ma wywołanie”) jest najostrzejsza bez zmiany ABI testowego. Offset błędu całej fali
(z interpretera) służy tylko do tego, czy pas poza EXEC może być jedynym zgłaszającym.

**Przebiegi po M2** (MEASURED): kształty CFG `flow_props` bez zmian (8126, 150, 136, 14); test
własności 3320 modułów, 0 nieprawidłowych. Przebiegi recenzenta z błędami (`b1_cfg_run` 20 000:
2928 / 830 / 502 / 26 / 3405 pominiętych; 2000: 319 / 76 / 49 / 6 / 302; `b1_fuzz` 2000: 296 / 95)
bez zmian liczb i **bez rozjazdów**: 26 i 6 przypadków pasa poza EXEC z błędem ścieżki skalarnej
to programy z SMRD albo wywołaniem.

**Koszt po m1** (MEASURED, M5 Pro, 6 przebiegów, pierwszy rozgrzewkowy):

- pętla jednolita 10^6: `acd3df4` ok. 40 ms; `ffe9ab4` i po m1 182–215 ms (pętla nie ma miejsca
  błędu, m1 jej nie dotyczy);
- pętla 10^5 z `buffer_load_dword`: `acd3df4` 112–118 ms; przed m1 130–145 ms; po m1 127–138 ms.

**Kandydat (bez zmiany):** `s_buffer_load_dword vcc_lo` po `v_cmp` jest dalej odrzucany (W2): przy
kontroli zakresu rekompilator czyta starą wartość VCC_LO, a to maska per pas. Luka pokrycia,
zachowawcza.

**Wyrocznie po rundzie 4** (MEASURED, oba tryby NaN): test różnicowy 246 + 1, unemups4 157,
LLVM 60, LLVM z buforami 33, konwersje bitowo zgodne, `flow_props` 177/300, kształty CFG 8126.
