# S21: błąd wewnętrzny kompilatora Metal przy presji rejestrów; floaty hosta a MODE GCN

Spike `op-5ry.53`. Data: 2026-10-18. Gałąź `spike/s21` od `caccf1c`. Karmi fragment 8b portu
rekompilatora (`op-bmr.33` i następne; projekt: `docs/research/port-gcn-spirv-design.md`) oraz
rozdział 09 („Shadery”).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (Apple M5 Pro, macOS 27, MoltenVK 1.4.2, SPIRV-Cross z MoltenVK,
  glslangValidator, SPIRV-Tools v2026.4);
- **READ**: przeczytane w źródle pierwotnym (przewodnik ISA Sea Islands, tabela 3.3 „MODE”;
  specyfikacja Vulkan);
- **ASSUMED**: wniosek bez pomiaru.

## Wynik w skrócie

| Pytanie | Odpowiedź |
|---|---|
| Gdzie jest ICE? | W backendzie AGX Apple (AIR → kod GPU), nie w MoltenVK (MEASURED) |
| Próg | Brak awarii poniżej 135 żywych wartości 32-bitowych; od 135 awarie rzadkie (≈ 6–9 % modułów w 135–700), niemonotoniczne i deterministyczne na moduł (MEASURED) |
| Potrzeby gier | Przydział RSRC1 do 128 VGPR + 88 SGPR = 216 w jednym shaderze (LN, VS); Celeste ≤ 40 (MEASURED) |
| Strategia | Najpierw natywnie; przy `VK_ERROR_INITIALIZATION_FAILED` ponowna kompilacja z rejestrami w tablicy Function indeksowanej dynamicznie (3,3–6,0× wolniej, ratuje 128/128 awarii); interpreter jako ostatni szczebel (≈ 3 500× wolniej) |
| Floaty f32 | Arytmetyka spłaszcza denormale na wejściu i wyjściu, RTE, NaN kanoniczny `0x7fc00000`, `0 × −1 = +0`; tryby wykonania float-controls nic nie zmieniają (MEASURED) |
| MODE w grach | `FLOAT_MODE 0xC0`, `DX10_CLAMP 1`, `IEEE 0` w każdym zapisie poza 64 zapisami CS z `FLOAT_MODE 0x00` (MEASURED) |
| f64 | `shaderFloat64 = false`; brak f64 w korpusie unemups4 (MEASURED) |
| Zmiana architektury | Tak, mała: rozdział 09 powinien zapisać drabinę kompilacji (natywnie → spill → interpreter) i politykę floatów 8b; mapa ryzyk dostaje wiersz ICE. Nie edytowałem `docs/architecture/` |

## Pytanie 1: ICE pod presją rejestrów

### Gdzie powstaje błąd

- **MEASURED.** Przy dużej liczbie żywych wartości `vkCreateComputePipelines` zwraca
  `VK_ERROR_INITIALIZATION_FAILED`. Log MoltenVK podaje błąd Metal „Internal compiler error”.
- **MEASURED.** MSL wyrzucony przez MoltenVK (moduły N = 256, 296, 500) skompilowałem
  bezpośrednio przez `MTLDevice` (`spike-s21/info.swift`, `spike-s21/stage.swift`). Etapy są
  rozdzielone:
  - `makeLibrary` (MSL → AIR) przechodzi dla wszystkich trzech;
  - `makeComputePipelineState` (AIR → AGX) dla N = 296 i 500 kończy się błędem
    `AGXMetalG17X` kod 3 „Internal compiler error”, dla N = 256 przechodzi.
- Wniosek: błąd jest w kompilatorze AGX Apple. SPIRV-Cross daje poprawny MSL. Obejście musi
  zmienić kształt programu, a nie tłumaczenie.
- **MEASURED.** `xcrun metal` jest niedostępny bez pobrania komponentu („missing Metal Toolchain;
  use xcodebuild -downloadComponent MetalToolchain”). Nie pobierałem go; ścieżka przez
  `MTLDevice` daje tę samą odpowiedź.
- `maxTotalThreadsPerThreadgroup` udanego potoku wynosi zawsze 1024, więc nie mówi nic o
  zużyciu rejestrów (MEASURED).

### Generator i próg

Test `graphics/gcn-spirv/tests/s21_pressure.rs` (tylko na gałęzi, `#[ignore]`) buduje moduł
przez `Spv` z 8a:

1. N rejestrów 32-bitowych ładowanych z bufora (na pas: `lane·N + i`; skalarnie: indeks `i`);
2. `mix` losowych operacji xor/add między rejestrami (ziarno `seed`);
3. zapis wszystkich N.

Warianty przechowywania: osobne zmienne Private (tak robi 8a), tablica Private, tablica Function,
SSA, tablica Function indeksowana `i ^ zero` (`zero` to 0 wczytane z bufora, więc kompilator nie
zna indeksu). Każdy moduł przechodzi `spirv-val` i budowę potoku.

Wyniki (MEASURED):

| Skan | Moduły | Awarie |
|---|---|---|
| N 8–140 krok 1, osiem konfiguracji `mix`/`seed`, zmienne Private | ≈ 1 060 | tylko N = 135 (mix 8, seed 3) |
| N 135–700 krok 1, mix 8, seed 3, zmienne Private | 566 | 32 (5,7 %), najniższe 135, 150, 201 |
| N 135–700 krok 1, mix 16, seed 11 | 566 | 53 (9,4 %), najniższe 193, 227 |
| N 135–700 krok 1, mix 16, seed 13 | 566 | 43 (7,6 %), najniższe 189, 210 |
| mix 4, seed 17 | skan gęsty | najniższe 142 |
| mix 0 i mix 256, N do 640 | skan gęsty | 0 |
| Wszystkie ładowania skalarne (jednolite) | skan gęsty | pierwsza przy 584 |
| SSA | skan gęsty | pierwsza przy 396 |

- Awaria jest deterministyczna dla danego modułu, ale niemonotoniczna w N: moduł N = 135 pada,
  a 136–149 przechodzą. Bisekcja nie działa; potrzebny jest gęsty skan.
- Tablica Private i tablica Function dają identyczną listę awarii jak osobne zmienne. Kompilator
  promuje stałe indeksy do rejestrów, więc zwykła tablica nic nie daje.
- Wartości jednolite (skalarne) bolą mniej: kompilator AGX trzyma je najpewniej w rejestrach
  jednolitych (ASSUMED, wniosek z progu 584).
- **Próg roboczy: ≈ 134 żywe wartości 32-bitowe na wywołanie.** Poniżej nie widziałem awarii.
  To dolna granica obserwacji, a nie gwarancja (ASSUMED).

### Ile potrzebują prawdziwe shadery

Test `graphics/drawstate/tests/s21_rsrc1.rs` (tylko na gałęzi, `#[ignore]`) dekoduje każdy
zapis `SPI_SHADER_PGM_RSRC1_*` (przez `Rsrc1::decode` z 8-0) w przechwyconych buforach poleceń.
Pliki czytane są z checkoutu unemups4 i nie trafiają do repozytorium.

| Przechwycenie | Maks. VGPR | Maks. SGPR | Maks. VGPR + SGPR w jednym shaderze |
|---|---|---|---|
| Celeste (`celeste-real-dcb`) | VS 16, PS 12 | VS 24, PS 16 | 40 |
| Little Nightmares `ln` | VS 68, PS 60, GS 24, CS 12, ES 12 | PS 104, VS 88, CS 32 | 164 (PS 60 + 104) |
| Little Nightmares `ln-rings` | VS 128, CS 48 | PS 104, CS 56 | 216 (VS 128 + 88) |

(MEASURED; liczby to przydział `(VGPRS+1)·4` i `(SGPRS+1)·8`.)

- Przydział to górna granica żywych wartości. Rzeczywista liczba żywych wartości w danym punkcie
  programu jest zwykle niższa; bez kodu shaderów gier nie da się jej zmierzyć (ASSUMED).
- W rekompilatorze 8a SGPR-y są osobnymi zmiennymi Private na wywołanie, więc liczą się do presji
  razem z VGPR-ami. Do tego dochodzą tymczasowe wartości lowering (EXEC, VCC, SCC, M0).
- Korpus unemups4 (`crates/gcn/tests/corpus`, 116 ręcznie pisanych `.s`) używa najwyżej v17 i
  s27 (MEASURED). Pliki nie mają RSRC1 ani zapisów MODE.
- Korpus LLVM (`graphics/gcn/tests/data/llvm_corpus.txt`) to pojedyncze kodowania instrukcji,
  a nie shadery. Nie ma w nim przydziału ani MODE. Znane z 8-0: PS amdpal LLVM zapisuje RSRC1
  `0x2f0000` (FLOAT_MODE `0xF0`, DX10 1, IEEE 0), jądra HSA `0xaf0000` (IEEE 1) (MEASURED
  wcześniej).

**Wniosek:** Celeste mieści się z dużym zapasem. Little Nightmares przekracza próg 134 w części
shaderów (do 216 przydziału), więc natywna ścieżka może trafić na ICE w realnej grze (ASSUMED,
wniosek z porównania przydziału z progiem).

### Strategie i koszt

Benchmark `spike-s21/gen_live.py` + `spike-s21/run.c`: shader GLSL z N żywymi wartościami,
`mix 64`, 64 iteracje, 1 024 grupy × 64 wywołania. Najlepszy czas z powtórzeń, znaczniki czasu
GPU (MEASURED):

| N | Zmienne (ms) | Tablica z indeksem dynamicznym (ms) | Stosunek |
|---|---|---|---|
| 64 | 0,68 | 2,27 | 3,3× |
| 128 | 0,65 | 2,63 | 4,0× |
| 160 | 0,68 | 2,69 | 4,0× |
| 192 | 0,64 | 2,99 | 4,7× |
| 256 | 0,79 | 3,46 | 4,4× |
| 320 | 0,95 | 5,54 | 5,8× |
| 384 | 0,95 | 5,66 | 6,0× |
| 512 | 1,43 | 7,00 | 4,9× |

1. **Spill do tablicy Function z indeksem dynamicznym.** Każdy z 128 modułów, które padły jako
   zmienne Private w trzech skanach 135–700, buduje się po tej zmianie (128/128, MEASURED).
   Skan samej tablicy dynamicznej N 8–700 krok 4 (mix 16, seed 7): 0 awarii na 174 (MEASURED).
   Koszt: 3,3–6,0× wolniejszy shader (MEASURED). Koszt kompilacji pojedynczego modułu ≈ 0,05 s
   (MEASURED dla zmiennych; dla tablicy podobny, nie mierzyłem osobno).
2. **Spill do pamięci workgroup.** `maxComputeSharedMemorySize = 32 768` B (MEASURED). Fala 64
   pasów daje 128 słów na pas, przy kilku falach w grupie mniej (arytmetyka). To nie mieści
   przydziału 216 i konkuruje z LDS shadera. Nie mierzyłem; odrzucam jako główną ścieżkę (ASSUMED).
3. **Podział zakresów życia** (przenoszenie tylko części rejestrów do tablicy, np. SGPR-ów
   jednolitych albo rejestrów nieużywanych w gorącej pętli). Nie mierzyłem. Wymaga analizy
   żywotności w rekompilatorze; to optymalizacja ścieżki 1, a nie osobna ścieżka (ASSUMED).
4. **Interpreter (`gcn::interp`) na CPU.** Test `graphics/gcn/tests/s21_interp.rs` (gałąź,
   `#[ignore]`, `--release`): 2 000 fal × 1 024 instrukcji VALU f32 na pełnym EXEC, jeden rdzeń:
   2,1 M instrukcji fali/s = 136 M operacji pasa/s (MEASURED). Natywny shader z `fbench.comp`
   robi 2,15·10⁹ operacji w 4,48 ms = 479 G operacji/s (MEASURED). Interpreter jest więc
   ≈ 3 500× wolniejszy na jednym rdzeniu (arytmetyka). Do testów i diagnozy, nie do grania.

**Rekomendacja dla 8b:** zostawić 8a bez zmian (osobne zmienne Private) jako ścieżkę natywną.
Błąd potoku `VK_ERROR_INITIALIZATION_FAILED` jest wykrywalny (MEASURED), więc executor robi to:

1. buduje potok natywny;
2. przy błędzie emituje moduł ze spillem (wszystkie rejestry w tablicy Function, indeks `i ^ zero`)
   i buduje go ponownie;
3. przy drugim błędzie zgłasza nazwany błąd shadera; interpreter zostaje narzędziem diagnozy.

Wybór następuje per shader i bez polityk per gra (zasada S11). Rekompilator zapisuje wybór w
cache shaderów (ASSUMED, projekt cache należy do 8c).

## Pytanie 2: zachowanie floatów i polityka VALU 8b

### Co mówi GCN (READ, przewodnik, tabela 3.3)

- `FP_ROUND[3:0]`: bity [1:0] f32, [3:2] f64 i f16; 0 = najbliższe parzyste, 1 = +∞, 2 = −∞,
  3 = do zera.
- `FP_DENORM[7:4]`: bity [5:4] f32, [7:6] f64 i f16; 0 = spłaszczaj wejście i wyjście,
  1 = zachowaj wejście / spłaszczaj wyjście, 2 = spłaszczaj wejście / zachowaj wyjście,
  3 = zachowaj oba.
- `DX10_CLAMP` (bit 8): przy `clamp` NaN daje 0; bez bitu NaN przechodzi.
- `IEEE` (bit 9): uciszanie sygnalizujących NaN i min/max według IEEE.
- RSRC1 `FLOAT_MODE` to początkowe MODE[7:0].

### Co robi host (MEASURED, `spike-s21/float.comp` + `gen.c`, 48 przypadków z wartością CPU)

Cechy Vulkan: `shaderDenormPreserveFloat32 = false`, `shaderSignedZeroInfNanPreserveFloat32 = true`,
`shaderRoundingModeRTZFloat32 = false`, `shaderFloat64 = false`, `shaderFloat16 = true`.

| Zachowanie | Host | IEEE / CPU |
|---|---|---|
| f32 add/mul/fma/div z denormalem na wejściu lub wyjściu | 0 (spłaszczone wejście i wyjście) | denormal |
| Kopia, `neg`, `abs` denormala lub NaN | bity zachowane | to samo |
| NaN z arytmetyki (add, mul z NaN o ładunku) | `0x7fc00000` (kanoniczny) | ładunek wejścia, uciszony |
| `inf − inf`, `0 × inf`, `sqrt(−1)` | `0x7fc00000` | to samo |
| `min`/`max` z jednym NaN | drugi argument | to samo |
| `min(−0, +0)` / `min(+0, −0)` | `+0` / `−0` (zależne od kolejności) | `−0` / `−0` |
| `0 × −1` | `+0` | `−0` |
| `−0 + −0`, `+0 + −0`, `1 − 1` | `−0`, `+0`, `+0` | to samo |
| Zaokrąglanie add (remisy, oba znaki) | RTE | RTE |
| `1/3`, `rcp(3)`, `sqrt(2)` | poprawnie zaokrąglone | to samo |
| `fma()` | fused | fused |
| `precise` mul + add | nie łączone | to samo |
| f16 add/mul z denormalem | denormal zachowany (`0x0001 + 0x0001 = 0x0002`) | to samo |
| `packHalf2x16` denormala, `unpackHalf2x16(0x0001)` | zachowane (`0x0001`, `0x33800000`) | to samo |
| f16 NaN z arytmetyki, pack NaN | `0x7e00` (kanoniczny) | ładunek |

- Tryby wykonania `SignedZeroInfNanPreserve 32`, `DenormPreserve 32`, `RoundingModeRTZ 32`,
  `DenormFlushToZero 16`, `DenormPreserve 16` (`spike-s21/patch.py`) nie zmieniają żadnego
  wyniku (MEASURED). `MVK_CONFIG_FAST_MATH_ENABLED = 0/1/2` też nie (MEASURED).
- Uwaga: urządzenie zgłasza `shaderSignedZeroInfNanPreserveFloat32 = true`, a mimo to
  `0 × −1 = +0` z trybem i bez niego (MEASURED). Na deklarację tej cechy nie można liczyć.
- `clamp` z NaN (`DX10_CLAMP`) nie był w przypadkach. Lowering przez jawne `select` jest dokładny
  z konstrukcji (ASSUMED).

### MODE w grach (MEASURED, `s21_rsrc1.rs`)

| Przechwycenie | FLOAT_MODE | DX10_CLAMP | IEEE | Zapisy |
|---|---|---|---|---|
| Celeste, `ln`, `ln-rings` (wszystkie etapy) | `0xC0` | 1 | 0 | wszystkie poza poniższymi |
| `ln-rings`, CS | `0x00` | 1 | 0 | 64 |

- `0xC0`: RTE wszędzie; f32 spłaszcza denormale na wejściu i wyjściu (tryb 0); f64/f16 zachowują
  oba (tryb 3). To domyślne MODE kompilatora shaderów PS4 (ASSUMED, wniosek z jednolitości).
- `0x00`: jak `0xC0`, ale f64/f16 też spłaszczają.
- Zaokrąglanie inne niż RTE, f32 z zachowaniem denormali i `IEEE = 1` nie wystąpiły ani razu.
- `s_setreg` na MODE w kodzie shaderów gier: nie do zmierzenia bez kodu shaderów. Korpus
  unemups4 nie ma `s_setreg` (MEASURED).

### Koszt dokładnej emulacji (MEASURED)

`spike-s21/soft.glsl`: mnożenie i dodawanie f32 IEEE wyłącznie na liczbach całkowitych
(denormale, RTE, propagacja ładunku NaN). Weryfikacja `verify.comp` + `vgen.c` na 262 144
losowych parach (denormale, ∞, NaN, przepełnienie): bit w bit zgodne z CPU poza 1 532 parami, w
których oba argumenty to NaN. ARM wybiera wtedy najpierw sygnalizujący NaN; GCN tego nie
dokumentuje (READ: przewodnik milczy).

`spike-s21/fbench.comp`: 4 096 grup × 64, 1 024 iteracje × 4 łańcuchy × (mul + add):

| Wariant | ms | Względem natywnego |
|---|---|---|
| Natywny | 4,48 | 1× |
| Pełny soft-float | 40,5 | ≈ 9× |
| Natywny + poprawka ładunku NaN (gdy wynik NaN, wybierz uciszony NaN wejścia) | 5,70 | 1,27× |
| Natywny + straż denormali, wolna ścieżka na żądanie, dane normalne | 8,35 | 1,86× |
| To samo, dane pełne denormali | 47,5 | 10,6× |
| Natywny + poprawka znaku zera mnożenia | 4,77 | 1,07× |

### Polityka dla 8b

Decyzja na podstawie MODE z RSRC1 (stała dla shadera); `s_setreg`/`s_setreg_imm32` na MODE w
treści shadera to błąd nazwany, dopóki nie pojawi się w prawdziwym kodzie.

| Przypadek | Ścieżka |
|---|---|
| f32, `FP_DENORM[5:4] = 0`, RTE (`0xC0`, `0x00`, każdy zapis w grach) | natywnie; host spłaszcza tak jak GCN |
| f32, denormale zachowane w dowolnym kierunku (tryb 1, 2, 3; np. LLVM `0xF0`) | straż + soft-float na żądanie (1,86× na zwykłych danych, 10,6× na denormalach) |
| f16, denormale zachowane (tryb 3) | natywnie; host zachowuje |
| f16, spłaszczanie (tryb 0, np. `0x00`) | natywnie + jawne spłaszczenie wyniku i wejść (`abs(x) < 2⁻¹⁴ ? ±0 : x`); kosztu nie mierzyłem, rząd straży znaku zera (ASSUMED) |
| Zaokrąglanie ≠ RTE (dowolna precyzja) | błąd nazwany; host nie ma RTZ (`shaderRoundingModeRTZFloat32 = false`) |
| `IEEE = 1` | błąd nazwany do czasu pierwszego wystąpienia; różnica dotyczy tylko sNaN i min/max |
| Ładunek NaN z arytmetyki | domyślnie poprawka (1,27×) albo nazwane odstępstwo; decyzja właściciela, patrz niżej |
| `0 × −x` (znak zera) | poprawka w `v_mul_*`/`v_mad_*`/`v_fma_*` (1,07×) |
| `min`/`max` z ±0 | poprawka przez porównanie bitów znaku; koszt jak znak zera (ASSUMED) |
| `DX10_CLAMP` przy modyfikatorze `clamp` | jawne `select`, dokładne |
| Instrukcje f64 | patrz pytanie 3 |

Do decyzji właściciela: ładunek NaN. Ładunek nie wpływa na obraz poza shaderami, które pakują dane
w NaN. Poprawka kosztuje 27 % na każdej operacji f32. Proponuję poprawkę domyślnie wyłączoną i
nazwane odstępstwo w rozdziale 09, z przełącznikiem w testach różnicowych (ASSUMED, ocena).

## Pytanie 3: f64

- **MEASURED.** `shaderFloat64 = false` na M5 Pro przez MoltenVK. `shaderInt64 = true`.
- **MEASURED.** Korpus unemups4 nie ma instrukcji `v_*_f64`. Przechwycenia nie zawierają kodu
  shaderów, więc częstości w grach nie znam.
- Ścieżka: instrukcje VALU f64 (`v_add_f64`, `v_mul_f64`, `v_fma_f64`, `v_cvt_*_f64`, `v_rcp_f64`
  itd.) to w 8b błąd nazwany (proponowana nazwa wariantu: `Float64`). Gdy pojawią się w grze, soft-float f64 na
  `uint64` jest możliwy (Int64 jest). Koszt będzie wyższy niż ≈ 9× pełnego soft-float f32
  (ASSUMED). Konwersje f32↔f64 bez arytmetyki da się zrobić bitowo taniej (ASSUMED).
- Alternatywnie shader z f64 idzie od razu do interpretera (≈ 3 500×). To ma sens tylko dla
  shaderów wywoływanych rzadko (ASSUMED).

## Co zmienia się w architekturze

Proponuję, nie edytowałem:

1. Rozdział 09 („Shadery”): drabina kompilacji per shader: natywnie → spill do tablicy Function z
   indeksem dynamicznym po `VK_ERROR_INITIALIZATION_FAILED` → błąd nazwany. Interpreter jako
   narzędzie diagnozy, a nie ścieżka gry.
2. Rozdział 09: polityka floatów 8b z tabeli wyżej. Ważny fakt: host spłaszcza denormale f32 i nie
   da się tego wyłączyć, a gry używają trybu, który spłaszcza.
3. `docs/architecture/15-ryzyka.md`: wiersz „ICE AGX przy > ≈ 134 żywych wartościach; łagodzenie:
   spill 3–6×; prawdopodobieństwo: dotyczy shaderów LN”, oraz „brak f64 na hoście”.

## Pliki

Na gałęzi `spike/s21` (kod spike'a zostaje na gałęzi, zasada B):

- `graphics/gcn-spirv/tests/s21_pressure.rs`: generator presji rejestrów. Uruchamianie:
  `S21_SCAN=mode:from:to:step:scalar:mix:seed`, `S21_FALLBACK=from:to:step:mix:seed`,
  `S21_N`/`S21_MODE`/`S21_MIX`/`S21_SEED`/`S21_SCALAR`;
- `graphics/drawstate/tests/s21_rsrc1.rs`: spis RSRC1 w przechwyceniach (`UNEMUPS4=…`);
- `graphics/gcn/tests/s21_interp.rs`: przepustowość interpretera;
- `graphics/gcn-spirv/spike-s21/`: harness Vulkan w C (`run.c`), przypadki floatów (`float.comp`,
  `gen.c`, `float_cases.txt`), soft-float (`soft.glsl`, `verify.comp`, `vgen.c`), benchmarki
  (`fbench.comp`, `gen_live.py`), łatka trybów wykonania (`patch.py`), kompilacja MSL przez
  `MTLDevice` (`info.swift`, `stage.swift`).

Kandydaci do `main` jako przypadki wielokrotnego użytku: 48 przypadków floatów
(`float.comp`/`gen.c`) oraz `soft.glsl` z weryfikacją, jako test różnicowy polityki floatów 8b.
Wymagają przepisania na harness `ash` z `tests/support/vk.rs` (ASSUMED, decyzja przeglądu).
