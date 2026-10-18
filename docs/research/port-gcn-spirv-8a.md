# Port z unemups4: rekompilator GCN → SPIR-V, fragment 8a (`graphics/gcn-spirv`)

Pierwszy kawałek portu 8 (`op-bmr.33`; projekt: `docs/research/port-gcn-spirv-design.md`;
decyzje: rozdział 09, „Shadery”). Data: 2026-10-18. Gałąź `port/gcn-spirv-8a` od `04b1293`.
Crate `opgpu-gcn-spirv` (Rust, BSD-2-Clause, bez `unsafe` w bibliotece). Zależności: `opgpu-gcn`,
`rspirv` 0.13.0 (decyzja O-4); tylko w testach `ash` 0.38.0. Obie wersje są przypięte, bo
`Cargo.lock` nie jest trzymany (jak w pozostałych crate'ach `graphics/`).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek bez pomiaru.

## Wynik w skrócie

**Biblioteka: 2 135 linii (`src/*.rs`, 1 723 bez komentarzy i pustych); testy i harness: 1 778.
22 ustalenia przeglądu (16 poprawionych, 2 zmienione, 2 usunięte, 2 potwierdzone).**

| Wyrocznia | Wynik (MEASURED) |
|---|---|
| `spirv-val --target-env vulkan1.1` na każdym wyemitowanym module | 1 578/1 578 |
| Test różnicowy z `gcn::interp` na `interp_cases.txt` (275 przypadków) | 69/69 uruchomionych zgodnych; 1 przypadek z zakresu 8a odrzucony przez obie strony (`s_getreg.other_register`); 6 kolejnych odrzuconych przez obie strony spoza zakresu; 199 nazwanych odmów (VALU 159, pamięć i bufory 24, LDS 12, przepływ 4) |
| Właściwości SALU: każdy opcode SOP2/SOP1/SOPC/SOPK z tablic dekodera, losowe oba źródła (SGPR, inline int/float, literał; jeden literał na instrukcję) i losowy stan, 6 prób; do tego krawędzie `s_bfe` (szerokość 0, 1, 31–33, 63–65, 127; 6 klas offsetu) | 122 opcody, 719 prób zgodnych, 14 prób odrzuconych przez obie strony; pominięte dokładnie 6 opcodów sterowania (lista w teście, 8c); 180 prób krawędzi `s_bfe` i 456 prób `s_movrel` przy przydziale SGPR poniżej 104 zgodnych |
| Właściwości `exp`/`v_interp_*`: 200 losowych programów (1–4 instrukcje), losowe EXEC, M0, ATTR 0–63, LDS 64 B – 64 KiB (także za małe) | 509 instrukcji; 118 programów zgodnych, 35 to błąd interpretera = błąd czasu wykonania w module (bit błędu ABI testowego), 47 odrzuconych przez obie strony (ATTR > 32, VSRC = VDST) |
| Znana odpowiedź z układu parametrów przewodnika (rys. 10.3), liczona ręcznie | interpreter i moduł zgodne z ręcznym wynikiem dla 64 pasów w trzech prymitywach |

Oczekiwane w zleceniu 68 przypadków to teraz 70: `s_wqm_b64` i `s_quadmask_b32` są w 8a dokładne
(sekcja „Model”). Jeden z 70 (`s_getreg.other_register`) oczekuje błędu i obie strony go dają.

Runner Vulkan działa na MoltenVK bez okna (MEASURED); `cargo test` trwa około 15 s.

## Model

- **Jedno wywołanie SPIR-V = jeden pas fali.**
  - Stan skalarny (SGPR, EXEC, VCC, SCC, M0, MODE) liczy każde wywołanie fali identycznie.
  - VGPR są na wywołanie.
- **Rejestry:** każdy `StateReg` to zmienna `Private` `u32`, tworzona przy pierwszym użyciu.
  - Jeden widok `u32`, a nie dwa sloty `u32`/`f32` jak w unemups4.
  - Rejestr czytany przed zapisem dostaje wartość startową z `HostAbi::initial`.
  - Blok 0 funkcji `main` jest wypełniany na końcu, gdy wiadomo, które rejestry są czytane
    przed zapisem; program to blok 1.
  - Nic nie startuje z zera domyślnie: ABI, które nie zna wartości, daje
    `AbiError::Undefined`, a kompilacja nazwany błąd.
- **EXEC i VCC w 8a to 64-bitowe wartości skalarne**, a nie predykaty pasa.
  - W tym fragmencie pisze je tylko jednostka skalarna, więc są jednakowe w całej fali.
  - Dlatego każda operacja SALU na masce jest dokładna, także `s_bcnt1_i32_b64 exec`,
    `s_ff1`, `s_wqm`, `s_quadmask`, `saveexec` z dowolnym literałem.
  - Bit EXEC pasa to `EXEC >> lane & 1`, z pasem z `HostAbi::lane`.
  - Maski per pas z porównań wektorowych dochodzą w 8b.
  - Doprecyzowanie projektu: klasa W1 dotyczy masek per pas, nie wartości skalarnych.
- **Liczby 64-bitowe przez `Int64`** (`OpTypeInt 64`, deklarowane przy pierwszym użyciu).
  - Wymaga `shaderInt64`: MoltenVK ma (MEASURED `vulkaninfo`), RADV ma (ASSUMED).
  - Pytanie O-1 niżej.
- **Operacje bitowe na 32 bitach.** Vulkan dopuszcza `OpBitCount`, `OpBitReverse`,
  `FindILsb`/`FindUMsb` i `BitFieldSExtract` tylko dla 32 bitów, więc wersje 64-bitowe składają
  się z połówek.
- **`compile(&Program, &mut dyn HostAbi) -> Result<Vec<u32>, CompileError>`.**
  - Program musi mieć jeden blok zakończony `s_endpgm`; przepływ to 8c.
  - Podział na `analyze`/`emit` z projektu przyjdzie z zasobami (8d/8e), gdy będzie co
    analizować.
- **`HostAbi`** (`src/abi.rs`) ma 11 metod: `begin`, `initial`, `lane`, `code_va`, `export`,
  `interpolate`, `message`, `barrier`, `fault`, `end`, `entry`.
  - Rdzeń nie zna wiązań, push constants, builtinów ani modelu wykonania.
  - `entry` deklaruje punkt wejścia, więc model wykonania i interfejs należą do ABI.
  - `State` w `end` daje odczyt rejestrów i informację, czy program je zapisał.
- **Błąd czasu wykonania** (`Fault`): warunek, którego rekompilator nie tłumaczy, a który
  znany jest dopiero przy uruchomieniu, idzie do `HostAbi::fault`.
  - W 8a jest jeden: instrukcja wektorowa przy ustawionym MODE.VSKIP. Sprzęt ją pomija, a
    pominięcia nie modelujemy.
  - ABI testowe zapisuje bity błędów; wykonawca ma je zgłosić (pytanie O-3).
- **Eksport i interpolacja wyłącznie przez ABI:**
  - `exp` przekazuje pola instrukcji, cztery surowe słowa VGPR (niezależnie od EN, jak
    interpreter) i bit EXEC pasa;
  - `v_interp_*` przekazuje opcode, ATTR, ATTRCHAN, M0, S, D i bit EXEC pasa, a rdzeń zostawia
    wartość pasów poza EXEC;
  - ABI testowe liczy parametry z LDS dokładnie jak interpreter (układ `Q-interp-layout`);
    wykonawca weźmie je z rasteryzera.
- **`s_sendmsg`** idzie przez `HostAbi::message`, a **`s_barrier`** przez `HostAbi::barrier`.
  W ABI testowym grupa to jedna fala, więc bariera nie ma skutku, jak w interpreterze.

## ABI testowe i runner

`tests/support/state_abi.rs`: compute, `LocalSize` 64×1×1, jedna grupa = jedna fala.

- **Wiązanie 0:** stan startowy, 368 słów na pas.
- **Wiązanie 1:** LDS.
- **Wiązanie 2:** stan końcowy w tym samym układzie, słowo błędów, do 8 eksportów (po 8 słów)
  i do 4 komunikatów na pas.
- **Porównanie z interpreterem obejmuje cały stan:** wszystkie SGPR i 256 VGPR każdego pasa,
  EXEC, VCC, SCC, M0, MODE, każdy eksport z bitem EXEC i danymi, każdy komunikat i słowo błędów.
- **Runner** (`tests/support/vk.rs`, 350 linii): `ash` z loaderem systemowym; na macOS
  dodatkowo `/opt/homebrew/lib/libvulkan.1.dylib` albo `OPGPU_VULKAN_LIB`.
  - Portability enumeration, `shaderInt64`, bufory host-visible, jedna grupa, odczyt.
  - Bez sterownika albo `spirv-val` testy kończą się błędem z nazwą tego, czego brakuje.

## Fakty o hoście (MEASURED, Apple M5 Pro, MoltenVK 1.4.2)

1. **Błąd wewnętrzny kompilatora Metal przy dużej presji rejestrów.**
   - Pierwsza wersja ABI testowego ładowała wszystkie 368 rejestrów na starcie i trzymała je
     żywe do końca. Niektóre programy (`s_flbit_i32`, opcody saveexec, `s_ashr_i64`) kończyły
     się wtedy `VK_ERROR_INITIALIZATION_FAILED`: Metal „Internal compiler error.”
     (`AGXMetalG17X` code 3).
   - Zrzut MSL (`MVK_CONFIG_DEBUG=1`) skompilowany przez `MTLDevice.makeLibrary` daje ten sam
     błąd.
   - Usunięcie kilkunastu z 367 zapisów do bufora wyjściowego albo dowolna drobna zmiana
     przepływu danych błąd usuwa (bisekcja na MSL, skrypt w scratchpadzie). Decyduje presja,
     nie opcode: trzy różne sformułowania `s_flbit_i32` padały, a po zmianie ABI każde
     przechodzi.
   - Obejście w ABI testowym: rejestr, którego program nie zapisał, jest kopiowany z bufora
     wejściowego, a nie ładowany ze zmiennej (`State::written`).
   - Dla prawdziwych shaderów z wieloma żywymi VGPR to ryzyko: spike S21 (`op-5ry.53`).
2. **Arytmetyka f32 hosta spłaszcza denormale i kanonizuje NaN.**
   - Sprawdzone na `v_interp_p1_f32`:
     - `P10 = 0x00400000`, `S = 1.0` daje 0 (interpreter `0x00400000`);
     - `P10 = 0x7fa00001` daje `0x7fc00000` (interpreter `0x7fe00001`).
   - Tak samo przy `MVK_CONFIG_FAST_MATH_ENABLED=0`.
   - `vulkaninfo`: `shaderDenormPreserveFloat32 = false`, `shaderSignedZeroInfNanPreserveFloat32
     = true`.
   - Właściwości `exp`/`v_interp` używają więc wyłącznie normalnych liczb (otwarte pytania
     `Q-denorm-ops`, `Q-nan-bits`).
   - Wniosek dla 8b (notatka w `op-bmr.34`): MODE.FP_DENORM i bity NaN trzeba realizować jawnie
     albo dać nazwany błąd; arytmetyka hosta tego nie zapewni.
3. **`NoContraction` jest przestrzegane.** `v_interp_p1/p2` (`P10 * S + P0` z dwoma
   zaokrągleniami) zgadzają się co do bitu na każdym `v_interp` testów właściwości.

## Pochodzenie i licencja

- **Przeglądany kod unemups4** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs`:
    - 1–92 (nagłówek, GLSL);
    - 4078–4546 (stan);
    - 6306–6981 (rejestry, operandy);
    - 6983–7372 (SOPK, SOP1, getpc, `s_mov_b64`, saveexec);
    - 9021–9368 (maski);
    - 9505–9884 (SOP2, SOPC);
    - 5526–5764 (rozdział instrukcji, SOPP);
    - 12370–12425 (VINTRP);
    - 14168–14422 (EXP);
  - semantyka każdego opcodu jest z `opgpu_gcn::interp` (`interp/salu.rs`, `interp/mod.rs`),
    z tymi samymi odpowiedziami na pytania Q-….
- **Co przeszło z unemups4:**
  - model jednego wywołania;
  - zmienne rejestrów tworzone przy pierwszym użyciu;
  - odczyt wszystkich źródeł przed zapisem (`s_mov_b64` na nakładających się parach);
  - maskowanie przesunięć do [4:0]/[5:0];
  - wzory przepełnienia `s_add_i32`/`s_sub_i32`.
- **Licencja:** port na BSD-2-Clause przez właściciela. `rspirv` jest Apache-2.0, `ash` MIT lub
  Apache-2.0 (tylko testy); kodu z nich nie kopiowano.

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `recompile.rs` 6983–7047 `emit_sopk` | Tylko `s_movk_i32`; pozostałe 18 opcodów SOPK to `UnsupportedInst` | **poprawione**: 19 (bez `s_cbranch_i_fork`, który idzie do 8c; 12 `s_cmpk_*`, `s_cmovk`, `s_addk`, `s_mulk`, `s_getreg`/`s_setreg`/`s_setreg_imm32` dla MODE) |
| 2 | 7049–7148 `emit_sop1` | Tylko `s_mov_b32`, `s_getpc`, `s_mov`/`s_wqm_b64`, `s_not_b64`, saveexec | **poprawione**: 44 (bez 4 opcodów sterowania `s_setpc`/`s_swappc`/`s_rfe`/`s_cbranch_join`, które idą do 8c) |
| 3 | 9505–9837 `emit_sop2` | Około 20 z 42 opcodów (brak `s_bfe*`, `s_bfm*`, `s_absdiff`, `s_nand/nor/xnor/orn2_b32`, 64-bitowych przesunięć i innych) | **poprawione**: 42 (bez `s_cbranch_g_fork`) |
| 4 | 9839–9884 `emit_sopc` | Tylko `s_cmp_*`; brak `s_bitcmp*`, `s_setvskip` | **poprawione**: 17/17 |
| 5 | 7134–7136 | `s_mov_b32 vcc_*` sprawdzane i porzucane poza `vcc_value_mode` (cichy no-op) | **poprawione**: VCC jest zwykłym stanem skalarnym |
| 6 | 7205–7346, 9300–9368 | Maski w SALU jako `bool` pasa: literał inny niż 0/-1 to `InvalidOperand`, odczyt maski jako wartości odrzucany, `s_bcnt`/`s_ff1` na EXEC niemożliwe | **poprawione**: EXEC/VCC jako 64-bitowa wartość skalarna (8a); bit pasa z ABI |
| 7 | 7207–7240 | `s_wqm_b64 exec, exec` jako tożsamość („fully covered quad”) | **poprawione**: dokładna algebra czwórek |
| 8 | 9553–9580 | `s_andn2_b64 X, exec` przy statycznym EXEC to stała `false` (świadek: LN PS) | **usunięte**: ogólna algebra, bez reguły |
| 9 | 9640–9689 (`s_cselect`, `s_addc`) | Niezapisane SCC czytane jako `false` | **poprawione**: SCC czytane przed zapisem to wartość startowa z ABI |
| 10 | 6382–6418 | Wszystkie sloty inicjalizowane zerem (task-134) | **poprawione**: wartości startowe z `HostAbi::initial`, `Undefined` jako błąd |
| 11 | 6402–6474 | Dwa sloty `u32`/`f32` na rejestr, zapis do obu | **zmienione**: jeden slot `u32`, bitcast przy użyciu |
| 12 | 7150–7203 `emit_getpc` | Wymaga osadzonego obrazu i stałej z kompilacji; zapis do kraty stałych | **zmienione**: `HostAbi::code_va` + offset w czasie wykonania, bez kraty |
| 13 | 9505–9540, `scalar_const`, `scalar_scc_const` | Krata stałych (getpc → add → mov) dla foldu MTBUF | **usunięte** (fold MTBUF nie wchodzi, projekt sekcja 4) |
| 14 | cały plik, `.expect(...)` przy każdym wywołaniu buildera | Panika na błędzie buildera wbrew „never a panic” | **poprawione**: `Result` wszędzie (`CompileError::Spirv`) |
| 15 | 12370–12425 `emit_vintrp` | Odczyt wejścia `Location`; M0, barycentryki i akumulacja `p2` ignorowane (`DIVERGENCE(interp)`) | **poprawione**: `HostAbi::interpolate` z S, D, M0, ATTR, ATTRCHAN i bitem EXEC; ABI testowe = semantyka interpretera |
| 16 | 14168–14300 `emit_exp` | Rozdział po etapie (`pos0` → `Position` itd.), rozpakowanie `compr` do f32 w rekompilatorze, wyłączony kanał jako 0.0, `done`/`vm` ignorowane, cel `null` porzucany, `exp` w CS/ES/GS odrzucany przez rekompilator | **poprawione**: wszystko do `HostAbi::export` (surowe słowa, pola, bit pasa) |
| 17 | 14376–14422 `store_output` | Polityka „predicated-off” w rekompilatorze | **poprawione**: ABI dostaje bit EXEC pasa i decyduje |
| 18 | 5526–5764 | `s_barrier` tylko w CS i odrzucany w rozbieżnym przepływie; `s_sendmsg` tylko emit/cut GS | **poprawione**: `HostAbi::barrier`, `HostAbi::message` (każdy komunikat z M0 i EXEC) |
| 19 | 7652–7955, 9505–9837 (przesunięcia) | Przesunięcie maskowane do [4:0] | **potwierdzone** (też [5:0] dla 64 bitów) |
| 20 | 7212–7273 `emit_smov_b64` | Obie połówki źródła czytane przed zapisem | **potwierdzone**: ogólna reguła, źródła przed zapisami |
| 21 | całość | Brak rejestru MODE (`s_getreg`/`s_setreg` nieobsługiwane) | **poprawione**: MODE jako stan, `s_getreg`/`s_setreg`/`s_setvskip` |
| 22 | całość | Brak `s_movrels`/`s_movreld` | **poprawione**: indeks z M0 w czasie wykonania (wybór spośród 104 SGPR), poza zakresem jak w interpreterze |

Liczba: 22. Poprawione: 1–7, 9, 10, 14–18, 21, 22 (16). Zmienione: 11, 12. Usunięte: 8, 13.
Potwierdzone: 19, 20.

**Własne błędy złapane przez testy przed commitem (MEASURED):**

- `s_movreld_b64`: drugie słowo zapisywane w osobnym przejściu po rejestrach cofało pierwsze.
  Złapał to test właściwości SALU; poprawione na jedno przejście.
- Indeks `s_movrel` liczony w `u32` zawijał się przy dużym M0. Poprawione na `u64`, jak
  `usize` interpretera.

Gry występują w przeglądanym kodzie tylko w komentarzach (LN, Celeste). Żadna reguła z gry nie
przeszła.

## Luki (każda to nazwany błąd)

- **Rodziny instrukcji:**
  - VALU i VOPC (8b);
  - przepływ i podprogramy (8c);
  - SMRD, MUBUF, MTBUF (8d);
  - MIMG (8e);
  - DS i operand LDS direct (8f);
  - FLAT (bez modelu apertur, jak w interpreterze).
- **Operandy `flat_scratch`, TBA, TMA, TTMP:** interpreter je czyta, tu są odrzucane. Żaden
  przypadek ani korpus ich nie używa.
- **MODE.VSKIP:** instrukcja wektorowa przy ustawionym bicie to błąd czasu wykonania; interpreter
  ją pomija. Pominięcie wymaga przepływu (8c).
- **`s_sendmsghalt`, `s_sethalt`, `s_setkill`:** odrzucane, jak w interpreterze.
- **Limity ABI testowego:** 8 eksportów i 4 komunikaty na program. Nadmiar to `AbiError`.

## Testy (MEASURED)

`cargo test`: 7 testów; około 60 s na M5 Pro. `cargo clippy --all-targets -- -D warnings`
uruchomione na końcu, `cargo fmt --check` i `cargo doc` (`-D warnings`) są czyste.

- `tests/differential.rs`: 275 przypadków.
- `tests/salu_props.rs`: 122 opcody SALU, 713 prób; krawędzie `s_bfe`, 180 prób; ziarno stałe.
- `tests/io_props.rs`: 200 programów `exp`/`v_interp`, ziarno stałe; znana odpowiedź z rys. 10.3.
- `tests/errors.rs`: nazwane odmowy kształtu, rodzin i ABI (`Unsupported`, `Undefined`).

Potrzebne: sterownik Vulkan (MoltenVK) i `spirv-val` w `PATH` albo w `SPIRV_VAL`. Testy GPU nie są `#[ignore]`: bez sterownika albo `spirv-val` kończą się jednym komunikatem, który mówi, czego brakuje (`support::gpu`).

## Otwarte pytania

1. **O-1: `Int64` w modułach.**
   - Wykonawca musi włączać `shaderInt64` (MoltenVK i RADV mają).
   - Alternatywa: 64-bitowe SALU na połówkach 32-bitowych, około 150 linii, bez wymagania.
2. **O-2: presja rejestrów a kompilator Metal** (S21, `op-5ry.53`): próg i kształt emisji, który
   go omija, przed 8b.
3. **O-3: błąd czasu wykonania w produkcji:** jak wykonawca zgłasza `Fault` (słowo w buforze
   błędów i zdarzenie `ERROR` protokołu?). To decyzja portu 9.
4. **O-4: denormale i NaN hosta** (fakt 2): decyzja w 8b. Wejście: `Q-mode-default`,
   `Q-denorm-ops`, `Q-nan-bits`.
5. **O-5: układ parametrów `v_interp` w LDS** (`Q-interp-layout`, ASSUMED): ABI testowe dzieli
   założenie z interpreterem, więc test różnicowy go nie sprawdza. Szczegóły: pytanie K10 niżej.

## Review koordynatora (2026-10-18)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| K1 | `salu.rs` `bfe` (ze znakiem) | Przy szerokości 0 przesunięcie `w - 1` = 0xffffffff na `u64` (UB w SPIR-V, choć wynik jest potem odrzucany) | **poprawione**: najpierw `keep = full ∨ w == 0`, potem `wm1_safe = select(keep, 0, w - 1)`; test krawędzi `s_bfe_i32/u32/i64/u64` z szerokością 0 (`91cf0e1`) |
| K2 | `salu.rs` ścieżka 64-bitowa SOP1 | `write_scc(c, 0, scc, false)`: id 0 i zły znacznik szerokości | **poprawione**: prawdziwy wynik i `wide` zgodny z wynikiem (`50e6615`) |
| K3 | `regs.rs` `src` | `unreachable!` | **poprawione**: nazwany `CompileError::Unsupported` (`50e6615`) |
| K4 | `regs.rs` `live` | Przesunięcie o niemaskowany pas | **poprawione**: `lane & 63`; kontrakt opisany przy `HostAbi::lane` (`50e6615`) |
| K5 | `lib.rs` `compile` | `insts.len() - 1` przepełnia się dla pustego bloku; ostatnia instrukcja porzucana bez sprawdzenia | **poprawione**: `split_last`, nazwane błędy `empty program` i `the program does not end with s_endpgm` (`50e6615`) |
| K6 | `tests/support/vk.rs` | Wynik `wait_for_fences` sprawdzany po odczycie i zwolnieniu | **poprawione**: najpierw płot, potem `device_wait_idle`, odczyt i zwolnienie; przy błędzie obiekty są porzucane, nie zwalniane pod działającym dispatchem (`07317fa`) |
| K7 | `salu_props.rs` | `_ => continue` po cichu pomijało opcody | **poprawione**: pominięte nazwy zbierane i porównywane z jawną listą `EXCLUDED`; każdy pozostały opcode musi się zgodzić (`91cf0e1`) |
| K8 | `salu_props.rs` | `ssrc0` zawsze `s0` | **poprawione**: oba źródła z `source()` (inline, float, literał, także 64-bitowy literał ze znakiem) (`91cf0e1`) |
| K9 | `io_props.rs` | ATTR tylko 0–3 | **poprawione**: 0–63, LDS do 64 KiB (`9782395`) |
| GPU | testy różnicowe i właściwości | — | Nie są `#[ignore]`; `support::gpu` sprawdza sterownik Vulkan i `spirv-val` na początku i kończy test jednym komunikatem (`ee9bcb1`) |

### Odpowiedzi na pytania

**K10: układ parametrów `interpolate()` (ASSUMED w stosunku do sprzętu).**

- Przewodnik (READ, Sea Islands 10.3.2, tabela 10.1, rysunek 10.3) podaje:
  - M0 = `{ 1'b0, new_prim_mask[15:1], lds_param_offset[15:0] }`;
  - `new_prim_mask` ma jeden bit na czwórkę, a pierwsza czwórka fali zawsze zaczyna prymityw;
  - rekord to `P0`, `P10`, `P20` po cztery kanały (+0, +16, +32 bajty);
  - rekordy idą per prymityw w obrębie atrybutu: „Prim 0, Attribute 0”, „Prim 1, Attribute 0”,
    „Prim 2, Attribute 0”, potem „Prim 0, Attribute 1”.
- Wzór interpretera i ABI testowego `base + (attr · prims + prim) · 48 + chan · 4` jest odczytem
  tego rysunku. Przewodnik nie podaje przykładu liczbowego.
- Dodałem znaną odpowiedź wyprowadzoną ręcznie z rysunku (`interp_layout_from_figure_10_3`,
  `763e69a`): trzy prymitywy, ATTR 2, kanał W, `v_interp_mov` P0 i `v_interp_p1`. Interpreter i
  moduł dają wynik liczony ręcznie dla wszystkich 64 pasów.
- Rysunek jest jednak schematem, nie specyfikacją rozmiaru. Prawdę ustali konsola (pytanie
  dopisane do F1, `op-5ry.40`).
- Przy okazji (READ): przewodnik podaje ATTR „0 to 32” w polu 6-bitowym. Interpreter i 8a liczą
  wzór także dla 33–63 (ASSUMED; pytanie do F1).
- Przewodnik wymaga też `VSRC ≠ VDST` dla `v_interp_p1`; ani interpreter, ani 8a tego nie
  odrzucają (otwarte).

**K11: `S_CMP_EQ_U64`/`S_CMP_LG_U64` na GFX7.** Nie ma ich (READ):

- tabela opcodów SOPC przewodnika Sea Islands (rozdz. 13) ma opcody 0–16: `S_CMP_{EQ,LG,GT,GE,
  LT,LE}_{I32,U32}`, `S_BITCMP0/1_B32/B64`, `S_SETVSKIP`;
- zestawienie SALU (rozdz. 4) wymienia tylko `S_CMP_{EQ,NE,GT,GE,LE,LT}_{I32,U32}`;
- w tablicy dekodera (`opcodes.rs`, SOPC: 17 nazw) też ich nie ma.

64-bitowe porównania skalarne pojawiają się później (GFX8, według pamięci koordynatora;
nie sprawdzałem przewodnika GFX8). Słowo z takim opcodem dekoder odrzuca jako niezdefiniowany
opcode.

**K12: `s_movrel` poza zakresem.**

- Przewodnik (READ, 3.6.1 „Out-of-Range Behavior”, SGPR): „Source or destination out-of-range
  = (sgpr < 0 || (sgpr >= sgpr_size))”, „Source out-of-range: returns the value of SGPR0 (not the
  value 0)”, „Destination out-of-range: instruction writes no SGPR result”.
- Odczyt jako SGPR0 i pominięty zapis zgadzają się więc z przewodnikiem.
- Różnica: przewodnik liczy zakres względem `sgpr_size`, czyli przydziału fali
  (`PGM_RSRC1.SGPRS`), a interpreter i 8a względem 104 rejestrów architektury. Dla programu, który
  przydziela mniej niż 104 SGPR, indeks między przydziałem a 104 daje u nas odczyt/zapis
  zwykłego rejestru, a na sprzęcie SGPR0 / brak zapisu (READ, nie sprawdzone).
- Zachowanie 64-bitowego `s_movrel` częściowo poza zakresem przewodnik pomija (ASSUMED:
  każde słowo osobno).
- Pytanie dopisane do F1 (`op-5ry.40`). Poprawka wymaga przydziału SGPR w ABI (`Launch::rsrc1`
  z portu 8-0); zostawiam ją na decyzję.

## Review koordynatora, runda 3 (2026-10-18)

Trzy ustalenia poboczne z rundy 2 poprawione według przewodnika, po obu stronach: interpreter
(`graphics/gcn`) i 8a. Test różnicowy dalej porównuje to samo.

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| R1 | `interp/salu.rs` `movrel`, `salu.rs` `movrel` | Zakres liczony względem 104 SGPR; przewodnik 3.6.1: `sgpr >= sgpr_size`, czyli przydziału fali | **poprawione**: interpreter dostaje przydział jako stan startowy (`Wave::sgprs`, domyślnie 104), 8a przez `HostAbi::sgpr_allocation` (jedna liczba, `Launch::rsrc1.sgprs` z portu 8-0). 64-bitowy ruch częściowo poza zakresem jest obsługiwany słowo po słowie (ASSUMED, pytanie w F1). Właściwości: połowa losowych fal ma 8–96 SGPR, osobny test 456 prób na sześciu przydziałach z M0 przy końcu przydziału (`ac9a29e`, `3e7e4b5`, `4d278cc`) |
| R1a | `interp/salu.rs` `movrel` | Test właściwości złapał niezgodność: interpreter w 64-bitowym `s_movrels` czytał drugie słowo źródła po zapisaniu pierwszego (`s_movrels_b64 s[4:5], s[2:3]` przy M0 = 1 czyta s3, s4 i pisze s4), 8a czytał oba przed zapisem | **poprawione** w interpreterze: oba słowa źródła przed zapisem, jak każdy 64-bitowy ruch skalarny (`s_mov_b64`, saveexec). Test w `interp_api.rs` (`3179bfa`) |
| R2 | `interp/mod.rs` `vintrp`, `io.rs` `vintrp` | ATTR powyżej zakresu przewodnika liczony wzorem | **poprawione**: ATTR > 32 to nazwany błąd (`v_interp attribute above 32`) w interpreterze i w 8a (w kompilacji) (`ac9a29e`, `3e7e4b5`) |
| R3 | jak R2 | `VSRC = VDST` nie odrzucane | **poprawione**: nazwany błąd (`v_interp with VSRC = VDST`) po obu stronach dla `v_interp_p1_f32` i `v_interp_p2_f32`; `v_interp_mov_f32` wyłączony, bo jego VSRC to selektor, nie rejestr (`ac9a29e`, `3e7e4b5`) |
| R4 | `tests/support/mod.rs` `spirv_val` | Testy biegną równolegle i walidowały programy o tej samej nazwie w jednym pliku (fałszywy błąd „Id is defined more than once”) | **poprawione**: plik unikalny na wywołanie (`4d278cc`) |

**Granica ATTR: ≤ 32 czy < 32** (READ, przewodnik Sea Islands):

- „0 to 32” w 10.3.2 (tekst i tabela 10.1) oraz „The ATTR field indicates which attribute (0-32)
  to interpolate” przy każdym z trzech opcodów VINTRP (rozdz. 12) i w opisie formatu.
- Pięć miejsc, wszystkie włącznie, więc ≤ 32 (33 wartości).
- Wbrew temu `SPI_PS_INPUT_CNTL` ma 32 sloty (0–31). „32” może być błędem przewodnika (ASSUMED);
  pytanie zostaje w F1 (`op-5ry.40`). Do jego rozstrzygnięcia obie strony przyjmują ATTR 32.

**`VSRC = VDST`:** przewodnik podaje regułę w opisie pola VSRC („VSRC must not be the same register
as VDST because 16-bank LDS chips implement v_interp_p1 as a macro of two instructions”).

- Uzasadnienie dotyczy `p1`, ale reguła stoi przy polu, które dla `p1` i `p2` jest rejestrem I/J.
  Dlatego dotyczy obu (ASSUMED w części `p2`).

**Poza zakresem tej rundy** (READ, 3.6.1):

- Ta sama reguła zakresu dotyczy każdego SGPR poza przydziałem („Out-of-range can occur through
  GPR-indexing or bad programming”) i VGPR (`vgpr_size`, `v_movrel*`, 8b).
- 8a i interpreter stosują ją dziś tylko do `s_movrel`. Zwykły operand `s50` przy 16
  przydzielonych SGPR czyta u nas s50, a według przewodnika SGPR0. Do decyzji przy 8b.

Liczby po rundzie 3:

- biblioteka 2 153 linie (1 732 bez komentarzy i pustych), testy i harness 1 899;
- `cargo test` w `gcn-spirv`: 9 testów; w `gcn`: wszystkie zielone, `interp_api` 7;
- clippy `-D warnings` uruchomione na końcu w obu crate'ach.
