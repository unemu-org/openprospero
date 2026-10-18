# Port z unemups4: rekompilator GCN → SPIR-V, fragment 8b (VALU i maski)

Drugi kawałek portu 8 (`op-bmr.34`, razem z `op-3yj.1`; projekt:
`docs/research/port-gcn-spirv-design.md`; decyzje: rozdział 09, „Arytmetyka zmiennoprzecinkowa
hosta…” i „Drabina kompilacji”; pomiary hosta: `docs/research/s21-metal-float.md`). Data:
2026-10-18. Gałąź `port/gcn-spirv-8b` od `98e1231`. Crate `opgpu-gcn-spirv` i interpreter w
`opgpu-gcn` (zmiany po obu stronach, jak w 8a).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: przeczytane w źródle pierwotnym (przewodnik ISA Sea Islands, unemups4 `6774735`);
- **ASSUMED**: wniosek albo wybór bez pomiaru.

## Wynik w skrócie

**Biblioteka: 5 451 linii (`src/**/*.rs`; 8b dodaje 3 316, w tym `valu/` 2 824). 32 ustalenia
(8 poprawionych w kodzie, 20 rozbieżności unemups4 zastąpionych semantyką interpretera, 4
zapisane jako ASSUMED albo luki).**

| Wyrocznia | Wynik (MEASURED, oba tryby NaN) |
|---|---|
| `spirv-val --target-env vulkan1.1` na każdym wyemitowanym module | 221/221 przypadków, 39/39 programów LLVM, 100/100 programów unemups4, każdy moduł testów właściwości |
| Test różnicowy z `gcn::interp` na `interp_cases.txt` (275) | **221/221** uruchomionych zgodnych; 7 odrzuconych przez obie strony; 47 nazwanych odmów (8c/8d/8f 41, IEEE 2, W1 4) |
| Właściwości VALU: każdy opcode VOP1/VOP2/VOPC/VOP3 z tablic dekodera, losowe operandy (denormale, ±0, NaN z ładunkiem, cichy i sygnalizujący, ∞, normalne przy krawędziach, losowe bity), losowe ABS/NEG/CLAMP/OMOD i SGPR docelowy, 8 wartości MODE, oba tryby NaN | **264 opcody zgodne w 1 993 próbach**; 776 prób odrzuconych przez obie strony; 154 odmowy „MODE zachowuje denormale f32, brak dokładnego lowering”, 9 odmów W1; poza zgodnymi tylko opcody `_f64`, trzy międzypasowe i sześć, których interpreter nie ma |
| Programy masek (14 programów, po 24 próby, tryby NaN na przemian) | 315 zgodnych, 21 odrzuconych (FMA i dzielenie przy MODE z denormalami) |
| Przypadki float z S21 jako instrukcje GCN (40, oba tryby NaN) | 40/40, każdy z wartością zapisaną w teście i sprawdzoną najpierw na interpreterze |
| Korpus LLVM (159 PS) | 39 przetłumaczonych, 39 zgodnych w MODE 0xC0 i 0; 120 to przepływ (8c) |
| Korpus unemups4 (201, `#[ignore]`, `UNEMUPS4`) | 100 przetłumaczonych, 100 zgodnych (9 przebiegów: błąd interpretera = błąd czasu wykonania modułu); 101 odmów: przepływ 50, pamięć 28, obrazy 20, LDS 3 |

Projekt przewidywał 224 przypadki, 97 programów unemups4 i 39 LLVM. Przypadków jest 221: dwa z
IEEE = 1 i cztery międzypasowe są nazwanymi odmowami zgodnie z polityką rozdziału 09 i sekcją 5
projektu, a `s_setvskip.skips_valu` doszedł (VSKIP jest teraz dokładny). unemups4 ma 100, bo
VSKIP i maski z wartości startowych przechodzą.

## Model

### Maski per pas

- **Rejestr 64-bitowy (EXEC, VCC, para SGPR) ma rozkład** (`abi::Spread`):
  - `Wave`: wartość jest taka sama w każdym wywołaniu fali, jak w 8a (zapis jednostki
    skalarnej, wartość startowa);
  - `Lane`: maska per pas. Wywołanie `L` trzyma poprawny bit `L`, reszta bitów nic nie znaczy.
    Tak pisze porównanie, przeniesienie i `v_div_scale_f32`: wartość `1 << lane` albo 0, tylko
    dla pasów w EXEC (VCC[n] = EXEC[n] & test, przewodnik 3.9, jak interpreter);
  - `Any`: SCC operacji bitowej na masce per pas. Każde wywołanie trzyma bit własnego pasa
    wyniku, a wartość to OR po pasach („wynik ≠ 0”).
- Rozkład jest śledzony statycznie (`Ctx::spread`), bo program jest liniowy.
- **Konsument bitu własnego pasa czyta dokładnie obie formy:** `v_cndmask_b32`, przeniesienie
  `v_addc_u32`/`v_subb*`, VCC `v_div_fmas_f32`, test EXEC przy zapisie VGPR, `exp`, `v_interp`.
  Wartość `Wave` też ma poprawny bit własnego pasa, więc maski z wartości startowych (np. VCC
  z `init`) działają bez osobnej ścieżki.
- **Operacje bitowe SALU 64-bitowe zachowują maskę** (`mask.rs`): `s_and/or/xor/andn2/orn2/
  nand/nor/xnor/mov/not/cmov/cselect_b64` i osiem `s_*_saveexec_b64`. Bit `L` wyniku zależy tylko
  od bitów `L` źródeł. Ich SCC staje się `Any`.
- **Każdy inny odczyt takiej maski to nazwany błąd** w `Ctx::get`:
  - wartość (`s_mov_b32 s0, vcc_lo`, `s_bcnt1`, `s_cmp`, `v_mbcnt` z maską per pas,
    `s_sendmsg` z EXEC per pas): W2;
  - SCC typu `Any` (`s_cselect`, `s_addc`, skoki SCC): W3.
- **ABI testowe zrzuca słowa każdego pasa**, a test składa wartość (`support::gather`): dla
  `Lane` OR bitów własnych pasów połówki, dla `Any` OR słów. Zrzut porównuje się z
  interpreterem tak samo jak inne rejestry.

### MODE i polityka float

- **MODE na starcie fali jest faktem uruchomienia:** `HostAbi::initial_mode`, czyli
  FLOAT_MODE, DX10_CLAMP i IEEE z `PGM_RSRC1`.
  - Rejestr MODE startuje z tej wartości; rekompilator nie pyta już `initial(Mode)`.
  - Pola float (9:0) są znane statycznie. `s_setreg_imm32_b32` je zmienia, a
    `s_setreg_b32` z rejestru czyni nieznanymi. Instrukcja float przy nieznanych polach to
    nazwany błąd; zapis samego VSKIP (bit 28) ich nie dotyka.
- **Rozkład według rozdziału 09** (`valu/mod.rs::env`):
  - FP_DENORM f32 = 0 (spłaszczanie w obie strony, w tym 0xC0 gier i 0x00) to ścieżka
    natywna. Wejścia są spłaszczane na bitach przed operacją, a wynik przechodzi regułę
    NaN i spłaszczanie wyjścia (`fp::out`). Znak zera i spłaszczonego wyniku mnożenia i
    dodawania ustawia się z operandów (`mul_flushed`, `add_flushed`): to poprawka znaku zera z
    S21 i zarazem dokładne `±0` po spłaszczeniu;
  - FP_DENORM f32 = 1, 2, 3: dodawanie, odejmowanie, mnożenie, `mad`/`mac` (także legacy) i
    OMOD idą przez strażnika i soft float (`fp::soft_mul`, `fp::soft_add`, `fp::pack`, port
    `soft.glsl` z S21). Strażnik to operand denormalny albo wynik zerowy lub denormalny; wolna
    ścieżka jest w osobnym bloku (`Spv::guarded`, `OpSelectionMerge` + `OpPhi`). Opcody
    dokładne niezależnie od trybu też przechodzą: porównania, min/max, `ldexp`, `frexp`,
    konwersje, kostka, `v_div_fixup`. Pozostałe (`v_fma_f32`, transcendentalne, zaokrąglenia,
    `v_div_scale/fmas`) to nazwany błąd;
  - zaokrąglenie ≠ RTE i IEEE = 1 to nazwany błąd dla każdej instrukcji float;
  - opcody `_f64` to nazwany błąd („double precision: the host has no f64”). Interpreter też ich
    nie ma, więc obie strony odmawiają.
- **Dokładne z konstrukcji, na liczbach całkowitych** (`valu/fp.rs`): porównania IEEE (klucz
  porządku, `-0 = +0`, NaN nieuporządkowany), min/max w regule interpretera, CLAMP z
  DX10_CLAMP, f32↔f16 (port `interp::fp::f32_to_f16`/`f16_to_f32`), `ldexp` (jedno zaokrąglenie
  przez `pack`), `frexp`, `v_cmp_class`.
- **Bity NaN** (decyzja właściciela): `NanMode::Gcn` domyślnie, czyli pierwszy operand NaN,
  wyciszony, inaczej `DEFAULT_NAN` interpretera. `Options { nan: NanMode::Host }` wyłącza
  poprawkę i daje nazwane odstępstwo z bitami NaN hosta. To jeden przełącznik `compile_with`,
  bez wariantu per gra. Testy biorą go z `OPGPU_NAN=host` i każdy binarny test wypisuje tryb
  („NaN mode: …”). W trybie `Host` porównanie przyjmuje dowolny NaN tam, gdzie interpreter ma
  NaN, i nic poza tym.
- **f16** zgodnie z S21: konwersje są na liczbach całkowitych, więc host nie ma wpływu.
  Interpreter ignoruje FP_DENORM[7:6] i rekompilator też (ASSUMED, pytanie 4 niżej).

### Pozostałe decyzje

- **VSKIP jest dokładny po obu stronach.** Instrukcja wektorowa jest emitowana w bloku pod
  testem MODE.VSKIP, gdy VSKIP może być ustawiony, czyli gdy MODE zapisano wcześniej albo bit
  28 startowego MODE jest ustawiony. W 8a był to błąd czasu wykonania. `Fault::VectorSkip`
  zniknął; zostały `DivScale` i `DivFmas`.
- **Wartości trzymane między instrukcjami** (pas, VA kodu) emitowane są w bloku wejścia
  (`Ctx::in_entry`), żeby dominowały bloki warunkowe VSKIP i strażników.
- **`v_movrel*`:** indeks z M0 w zakresie przydziału VGPR (`HostAbi::vgpr_allocation`). Źródło
  poza nim czyta VGPR0, a cel poza nim nie jest pisany (3.6.1), jak w interpreterze. Rejestry
  wybiera się po jednym, sekwencyjnie, a nie z wektora wszystkich wartości, bo próg ICE z S21
  to około 135 żywych wartości.
- **Statyczna kontrola indeksów (`op-3yj.1`), po obu stronach:**
  - rekompilator: każdy dostęp do `Sgpr(n)`/`Vgpr(n)` (bezpośredni i drugie słowo pary)
    poza przydziałem to nazwany błąd (`Ctx::check`);
  - interpreter: `sgpr_ok`/`vgpr_ok` w `sread`/`sread64`/`swrite`/`swrite64`, źródłach i
    zapisach VALU, parach 64-bitowych, `exp`, VINTRP i operandzie bezpośrednim
    `s_movrel*`/`v_movrel*`; nowe pole `Wave::vgprs` (domyślnie 256);
  - instrukcje pamięci interpretera nie są jeszcze sprawdzane (luka, 8d–8f).
- **VINTRP po obu stronach wykonuje regułę `v_mad_f32` pod MODE** (ASSUMED, pytanie 1 niżej):
  - interpreter spłaszcza wejścia i iloczyn, stosuje regułę NaN po `P, S, D` i spłaszcza wynik;
  - ABI testowe liczy to tą samą funkcją co VALU (`opgpu_gcn_spirv::float::mad`, nowy moduł
    publiczny dla ABI, które same liczą wynik float);
  - `Interp` niesie `FloatEnv` (pola MODE i tryb NaN).
- **Funkcje przestępne, `1/x` i `sqrt` są natywne** z jawnymi wynikami dla wejść, gdzie
  funkcje hosta są niezdefiniowane: zero, ujemne, ∞. `sin`/`cos` mają redukcję obrotów
  `t − round(t)` (dokładną) przed `Sin(u·2π)` i domenę ±256 z przewodnika.

## Fakty o hoście (MEASURED, Apple M5 Pro, MoltenVK 1.4.2)

1. **`OpFDiv` i `Sqrt` nie są poprawnie zaokrąglone:** 1 ULP od wartości poprawnie
   zaokrąglonej na losowych danych (testy właściwości). Poprawia to zdanie S21 „1/3, rcp i sqrt
   poprawnie zaokrąglone w testowanych przypadkach”: tamte przypadki były trzy.
2. `Exp2`, `Log2` i `1/Sqrt`: najwyżej 1 ULP. `sin`/`cos` po redukcji: błąd bezwzględny
   ≤ 2⁻²⁰ (przy zerach funkcji ULP nic nie mówi).
3. Fused `Fma`, konwersje int→float i zaokrąglenia (`Floor`, `Trunc`, `RoundEven`, `Ceil`) dają
   wyniki interpretera na wszystkich próbach przy spłaszczonych wejściach.
4. Budżet w testach (`Q-transcendental-precision`): `rcp*`, `sqrt` 1 ULP; `exp`, `log*`,
   `rsq*` 2 ULP; `sin`, `cos` 2⁻²⁰ bezwzględnie. Interpreter liczy poprawnie zaokrąglone
   wartości, a precyzja sprzętu jest pytaniem do konsoli (pytanie 2).

## Pochodzenie i licencja

- **Przeglądany kod unemups4** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs`:
    - 7376–7652 (`emit_vop1`);
    - 7654–7987 (`emit_vop2`, kostka);
    - 7989–8750 (`emit_vop3`);
    - 8824–9019 (modyfikatory, `fract`, pkrtz, konwersje do int);
    - 9021–9375 (predykaty i maski);
    - 9377–9512 (VOPC);
  - `crates/gcn/src/uop.rs` w całości (349).
- **Semantyka każdego opcodu jest z `opgpu_gcn::interp`** (`interp/valu.rs`, `interp/fp.rs`),
  z tymi samymi odpowiedziami na pytania Q-….
- **Co przeszło z unemups4:**
  - maska jako bit własnego pasa i bramkowanie przeniesień przez EXEC;
  - przeniesienie w dwóch krokach równoważne `u64`;
  - `OpSelect` dla zapisów VGPR;
  - wzory `bfe`, `mad_u64` na połówkach.
- **Licencja:** BSD-2-Clause, jak 8a. Kod soft float to port własnego `soft.glsl` ze spike'a S21.

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| U1 | `uop.rs` `eval_vop2`/`eval_vop3` | Arytmetyka f32 to natywne `FAdd`/`FMul`/`Fma` bez MODE: denormale i NaN takie, jakie da host | **poprawione**: spłaszczanie, reguła NaN i znak zera na bitach; soft float przy MODE z denormalami |
| U2 | `uop.rs` `f_min`/`f_max` | `FMin`/`FMax` GLSL.std.450: wynik niezdefiniowany przy NaN, ±0 zależne od hosta | **poprawione**: min/max na liczbach całkowitych według interpretera |
| U3 | `uop.rs` `apply_clamp` | CLAMP przez `FMax`/`FMin`: NaN niezdefiniowany, brak DX10_CLAMP | **poprawione**: dokładny CLAMP z DX10_CLAMP |
| U4 | `uop.rs` `apply_omod` | OMOD także na NaN i bez spłaszczania | **poprawione**: jak interpreter (pomija NaN, `output`) |
| U5 | `uop.rs` `median3` | `v_med3_f32` przez min/max: inny wynik przy NaN | **poprawione**: ścieżka NaN interpretera |
| U6 | 8839–8868 `emit_fract` | Wynik obcinany do 0x3f7fffff („Metal Fract can return 1.0”) | **zmienione**: `x − floor(x)` jak interpreter (1.0 dla małych ujemnych; ASSUMED, pytanie 3) |
| U7 | 7550–7640 (`v_rcp`, `v_rsq`, `v_sqrt`) | „Exact OpFDiv … correctly rounded, matching the oracle”: nieprawda na M5 Pro (fakt 1). Ujemne wejście `sqrt`/`rsq` zostawione sterownikowi | **zmienione**: natywnie z jawnymi wynikami dla 0, ujemnych, ∞; budżet 1 ULP w testach |
| U8 | 7620–7640 (`v_sin`, `v_cos`) | `Sin(x·τ)` w f32 bez redukcji: dla \|x\| do 256 błąd rzędu 10⁻⁴; brak domeny ±256 | **poprawione**: dokładna redukcja obrotów, domena z przewodnika |
| U9 | 7520–7545 (`v_exp`, `v_log`) | `Log2(0)`, `Log2(<0)` niezdefiniowane w GLSL, brak `log_clamp`/legacy | **poprawione**: jawne −∞/NaN/+∞, wszystkie warianty |
| U10 | 8950–9007 `emit_cvt_f_to_int` | Nasycenie ujemne do `i32::MIN`, interpreter do `−0x7fffffff` | **zmienione**: jak interpreter (pytanie Q z portu 7 zostaje) |
| U11 | 8870–8948 `emit_pack_half_2x16_rtz` | `packHalf2x16` hosta i korekta RTZ porównaniem modułów: zaokrąglenie i NaN zależne od hosta | **poprawione**: konwersja na liczbach całkowitych |
| U12 | 9407–9465 `emit_f32_compare` | `FOrd*`/`FUnord*` hosta: przy MODE z denormalami host je spłaszcza; brak `lg`, `o`, `u`, `f`, `tru`, `class` | **poprawione**: porównania IEEE na bitach, 16 operacji + `class`, `cmps`/`cmpsx` |
| U13 | 9467–9503 `emit_int_compare` | Brak `f`/`t` | **poprawione** |
| U14 | 9305–9333 `read_mask_bool` | Maska nigdy nie zapisana w shaderze (np. VCC startowe) → błąd; stałe tylko 0/−1 | **poprawione**: wartość `Wave` ma bit własnego pasa; dowolna stała |
| U15 | 9030–9038 `mask_pred_key` | `exec_hi`/`vcc_hi` traktowane jak cała maska | **poprawione**: 32-bitowy odczyt maski per pas to W2 |
| U16 | 9232–9250 `set_lane_predicate` | Przeniesienie bramkowane EXEC (pasy poza EXEC dają 0) | **potwierdzone**: jak interpreter |
| U17 | 7654–7955 `emit_vop2` | Brak `v_subrev_i32`, `v_subb*`, `v_bfm`, `v_bcnt`, `v_mbcnt`, `v_ldexp`, `v_cvt_pk*` i innych | **poprawione**: 264 opcody zgodne z interpreterem |
| U18 | 8752–8822 `emit_div_idiom`, 7957–7987 kostka | Idiomy (dzielenie → `OpFDiv`, kostka → kierunek) | **usunięte** (projekt, sekcja 4): każda instrukcja osobno; przypadek skalowania `v_div_scale` i VCC w `v_div_fmas` to błąd czasu wykonania |
| U19 | 7384–7422 `v_readfirstlane` | Analiza jednolitości w grupie roboczej | **usunięte**: W1 to nazwany błąd (projekt) |
| U20 | całość | Brak MODE i VSKIP, `_f64` jako `UnsupportedInst` bez powodu | **poprawione**: polityka rozdziału 09, nazwane odmowy |

**Ustalenia w porcie (w tym błędy interpretera):**

| # | Ustalenie | Akcja |
|---|---|---|
| P1 | Interpreter: `v_cmpsx_*` nie zapisywał EXEC (`starts_with("v_cmpx")` nie łapie `v_cmpsx`) | **poprawione** po obu stronach; program `cmpsx` w testach |
| P2 | Interpreter: `v_sad_u16` przepełniał się (panika w debug) przy dużym akumulatorze | **poprawione** (`wrapping_add`), złapane przez test właściwości |
| P3 | Interpreter: VINTRP ignorował MODE; ABI testowe liczyło natywnie, więc spłaszczanie hosta przeciekało (rozjazd na `vcube_ps` unemups4) | **poprawione**: reguła `v_mad_f32` po obu stronach, `float::mad` w ABI testowym (ASSUMED, pytanie 1) |
| P4 | Interpreter: para VGPR poza plikiem czytała VGPR0, zapis drugiego słowa poza plikiem znikał | **poprawione**: nazwany błąd przydziału |
| P5 | Obie strony: bezpośredni operand `s_movrel*` poza przydziałem po cichu pomijany | **poprawione**: nazwany błąd (`op-3yj.1`) |
| P6 | 8a: VSKIP jako błąd czasu wykonania, interpreter pomija instrukcję (`s_setvskip.skips_valu` rozjeżdżał się, gdy VALU weszło) | **poprawione**: dokładne pominięcie przez blok warunkowy |
| P7 | Wartości pasa i VA kodu z pierwszego użycia mogły trafić do bloku warunkowego i nie dominować dalszych użyć | **poprawione**: emisja w bloku wejścia |
| P8 | `support::compare` porównywało eksporty bez tolerancji trybu `Host` | **poprawione** |
| P9 | Interpreter ignoruje tryb zaokrąglenia w operacjach bez `rne()` (np. `v_rcp`, `v_min`) i FP_DENORM[7:6] | **zapisane**: rekompilator odmawia każdej instrukcji float przy RTZ (ostrzej niż interpreter); f16 jak interpreter (ASSUMED, pytania 4 i 10) |
| P10 | `min`/`max` interpretera zależą od kolejności dla ±0 (`min(−0, +0) = +0`, `min(+0, −0) = −0`) | **zapisane** (ASSUMED, pytanie 5); rekompilator robi to samo bitowo |
| P11 | Kopia EXEC z `s_and_saveexec_b64` po czytaniu maski per pas jest oznaczana jako maska per pas, choć poprawna byłaby jako wartość | **zapisane**: zachowawcze; późniejszy odczyt jako wartość da błąd W2 zamiast wyniku |
| P12 | Projekt: `v_mbcnt` jako W1 | **zmienione**: ze źródłem `Wave` (EXEC z uruchomienia) jest dokładny per pas; z maską per pas W2 |

Liczba: 32. Poprawione w kodzie: P1–P8 (8). Rozbieżności unemups4 zastąpione semantyką
interpretera: U1–U20 (20; w tym potwierdzone U16, usunięte U18, U19). Zapisane jako ASSUMED albo
luki: P9–P12 (4).

## Luki (każda to nazwany błąd)

- **Rodziny instrukcji:**
  - przepływ i podprogramy (8c);
  - SMRD, MUBUF, MTBUF (8d);
  - MIMG (8e);
  - DS i operand LDS direct (8f);
  - FLAT.
- **Opcody:**
  - `_f64` (brak f64 na hoście);
  - `v_readlane_b32`, `v_writelane_b32`, `v_readfirstlane_b32` (W1);
  - przy MODE z denormalami f32: FMA, funkcje przestępne, zaokrąglenia,
    `v_div_scale/fmas`;
  - sześć opcodów, których interpreter nie ma (`v_cvt_pkaccum_u8_f32`, `v_mqsad_*`,
    `v_msad_u8`, `v_mullit_f32`, `v_qsad_pk_u16_u8`).
- **MODE:** IEEE = 1, zaokrąglenie ≠ RTE, pola float nieznane po `s_setreg_b32` z rejestru.
- **Maski per pas** czytane jako wartość (W2) albo przez SCC (W3).
- **Opcja rekompilatora dla drabiny kompilacji** (rejestry w tablicy o indeksie dynamicznym,
  rozdział 09) nie wchodzi w 8b; należy do `op-3yj.2` (wykonawca), gdy ten dostanie
  `VK_ERROR_INITIALIZATION_FAILED`.
- **Statyczna kontrola przydziału** nie obejmuje jeszcze instrukcji pamięci interpretera
  (8d–8f).

## Testy (MEASURED)

`cargo test` (`graphics/gcn-spirv`): 14 testów i 1 `#[ignore]` (`unemups4_programs_agree`,
`UNEMUPS4=…`); około 1 min na M5 Pro (debug), z czego testy właściwości VALU około 30 s. Oba
tryby NaN przechodzą (`OPGPU_NAN=host`). `graphics/gcn`: testy przechodzą bez zmian liczb.
`cargo fmt` i `cargo clippy --all-targets -- -D warnings` uruchomione na końcu, czyste w obu
crate'ach.

- `tests/differential.rs`: 275 przypadków, lista odmów według powodu w teście.
- `tests/valu_props.rs`: `every_vector_opcode_agrees` (opcody z tablic, oba tryby NaN, budżet
  funkcji przestępnych) i `mask_programs` (14 programów llvm-mc).
- `tests/float_cases.rs`: 40 przypadków S21 z wartościami GCN i trybu `Host`.
- `tests/corpora.rs`: LLVM (zwykły test) i unemups4 (`#[ignore]`).
- `tests/errors.rs`: nazwane odmowy 8b (f64, W1, W2, W3, przydział, IEEE, RTZ, denormale bez
  lowering, MODE z rejestru).
- `tests/salu_props.rs`, `tests/io_props.rs`: bez zmian liczb (719 i 118 zgodnych).

## Pytania do konsoli (dopisane do F1, `op-5ry.40`)

1. VINTRP a MODE: czy `v_interp_p1/p2_f32` spłaszczają denormale i stosują regułę NaN jak
   `v_mad_f32`?
2. Precyzja sprzętu `v_rcp`, `v_rsq`, `v_sqrt`, `v_exp`, `v_log`, `v_sin`, `v_cos` (ULP od
   wartości poprawnie zaokrąglonej).
3. `v_fract_f32` małej liczby ujemnej: 1.0 czy 0x3f7fffff?
4. Konwersje f16 przy FP_DENORM[7:6] = 0 (MODE 0x00, 64 zapisy CS w LN).
5. `v_min/max_f32` z ±0 i z dwoma NaN: który operand i który ładunek?
6. `v_cvt_i32_f32` przy ujemnym przepełnieniu: 0x80000000 czy 0x80000001?
7. VSKIP: czy pominięta instrukcja nie pisze też VCC ani EXEC?
8. Bezpośredni indeks SGPR/VGPR poza przydziałem: odczyt SGPR0/VGPR0 czy coś innego? Oba
   porty dają nazwany błąd.
9. `v_cmpsx_*`: zapis EXEC (oczekiwany: tak).
10. Tryb zaokrąglenia w operacjach, gdzie interpreter go ignoruje (`v_rcp`, `v_sqrt`,
    konwersje).

## Otwarte pytania

1. **O-1: przełącznik NaN w wykonawcy.** `Options::nan` jest parametrem kompilacji. Wykonawca
   (port 9) musi go mieć jako jedno globalne ustawienie runtime i podawać tryb w raportach.
2. **O-2: koszt wolnej ścieżki.** Pomiar S21 (×1,86 i ×10,6) dotyczył benchmarku, nie
   wyemitowanego kodu. Pomiar na shaderze z gry jest możliwy dopiero z przepływem i pamięcią.

## Review koordynatora (2026-10-18)

Dwóch recenzentów; część błędów była wspólna dla rekompilatora i interpretera, więc test różnicowy
ich nie widział. Cytaty z przewodnika Sea Islands (`oracles/amd/ci-isa.pdf`, READ).

| # | Uwaga | Akcja | Commit |
|---|---|---|---|
| 1 | `vccz`/`execz` jako źródło 64-bitowe instrukcji bitowej czytało maskę per pas i dawało wynik jednego pasa | **poprawione**: W2, chyba że obie połówki są `Wave` (VCCZ to „VCC mask is all zeros”, tabela 3.1, s. 3-1); test w `errors.rs` i program `execz_vccz_sources` | `453c5d6` |
| 2 | `s_not_b64` na masce per pas: SCC z wartości własnego wywołania, błędne przy wszystkich pasach ustawionych | **poprawione**: `mask::scc_of` („SCC = 1 if result non-zero”, s. 12-27); program `not_all_ones` pada bez poprawki (MEASURED) | `453c5d6` |
| 3 | `v_cmpx`: tylko EXEC czy też VCC? | **potwierdzone**: oba. „All V_CMPX instructions write the result of their comparison … to both an SGPR (or VCC) and the EXEC mask” (6.2.2, s. 6-3); `V_CMPSX`: „Signal on any NaN. Also write EXEC.” (tabela 12.1, s. 12-111). Zmiana `v_cmpsx` w interpreterze zostaje | `453c5d6` |
| 4 | `types()`: `v_cvt_flr_i32_f32` jako wynik float, CLAMP/OMOD na bitach całkowitych | **poprawione po obu stronach**: jawna tablica typów konwersji (s. 12-77 do 12-87) w `gcn::interp`, używana przez rekompilator | `6912294` |
| 5 | `v_cvt_f16_f32` z OMOD/CLAMP na połówce jak na f32 | **poprawione po obu stronach**: nazwany błąd; przewodnik określa OMOD/CLAMP dla wyniku float tylko w f32 (6.2.2, s. 6-3) | `6912294` |
| 6 | `v_fma_f32`, `v_div_fmas_f32`: brak reguły znaku zera | **poprawione**: iloczyn dokładnie zerowy → `sign(a^b) & sign(c)`; kasowanie → +0; niedomiar → znak dokładnego wyniku (rozpoznany fma przeskalowanym o 2^128); przypadki z S21 i nowe w `float_cases.rs`. Host dawał już te znaki na próbach (MEASURED); reguła nie zależy od tego | `0d39067` |
| 7 | `sin(-0)` i `sin` ujemnych całkowitych obrotów → +0 | **poprawione po obu stronach**: dokładna redukcja obrotów (`t - round(t)`) i znak `t` przy całkowitej liczbie obrotów (s. 12-107; ASSUMED, przewodnik nie podaje precyzji); test właściwości nie przyjmuje już zera w budżecie bezwzględnym | `0d39067` |
| 8 | `fract/trunc/ceil/floor/rndne` bez reguły znaku zera | **zmierzone**: host daje `ceil(-0.5) = trunc(-0.5) = rndne(-0.4) = floor(-0) = -0` i `fract(-0) = fract(-1) = +0` (MEASURED); **poprawione** mimo to na bitach (s. 12-75, 12-91, 12-103, 12-107) | `0d39067` |
| 9 | `v_div_fmas` z błędem przy każdym denormalu, także w trybie spłaszczania | **poprawione po obu stronach**: wejścia według MODE jak `v_fma_f32` (s. 12-121 milczy o denormalach; ASSUMED, zdanie z przewodnika RDNA2 nie dotyczy GFX7); błąd czasu wykonania tylko przy VCC | `0d39067` |
| 10 | ABS/NEG na źródle f16 (`v_cvt_f32_f16`) z maskami f32, NEG ignorowany | **poprawione po obu stronach**: nazwany błąd; przewodnik umieszcza ABS/NEG dla wejść float bez określenia bitu znaku f16 (6.2.1, s. 6-3) | `6912294` |
| 11 | `v_lerp_u8`, bit zaokrąglenia | **potwierdzone**: S2.u[24], [16], [8], [0], czyli bit 0 każdego bajtu (s. 12-123) | `0d39067` |
| 12 | `mask_programs` bez asercji zgodności | **poprawione**: każdy program musi mieć co najmniej jedną zgodną próbę, każda odmowa musi być w `NAMED` | `453c5d6` |
| 13 | `same()` czytało `OPGPU_NAN` zamiast trybu kompilacji | **poprawione**: `compare(.., nan)`; test `strict_mode_rejects_a_nan_payload_difference` buduje oba tryby w jednym binarnym | `a7c3863` |
| 14 | błąd interpretera + błąd w dowolnym pasie = zgodność | **poprawione**: każdy pas w EXEC uruchamiany osobno na interpreterze; moduł musi mieć błąd dokładnie w tych pasach i z bitem klasy błędu (`support::check_faults`) | `a7c3863` |
| 15 | pokrycie: src2 VOP3 jako maska per pas, `vccz`/`execz`, maski z samymi jedynkami | **dodane**: programy `src2_lane_masks`, `all_ones_src2`, `execz_vccz_sources`, `not_all_ones`; pełny EXEC w co trzeciej próbie | `453c5d6` |
| 16 | zakres VSKIP i odmowa RTZ w interpreterze | **zacytowane**: VSKIP pomija „valu, vmem, export, lds, gds” (tabela 3.3, s. 3-5; S_SETVSKIP s. 12-37); VINTRP nie jest wymieniony i jest pomijany jako instrukcja wektorowa (ASSUMED). FP_ROUND jest zdefiniowany (tabela 3.3, s. 3-5), ale nie sposób zaokrąglania każdego opcodu, więc odmowa przy RTZ to wybór modelu, nie zachowanie z przewodnika (ASSUMED). Oba punkty dopisane do F1 | ten commit |

Liczby po poprawkach (MEASURED, oba tryby NaN): test różnicowy 221/221; właściwości VALU 264
opcody w 1 993 próbach; programy masek 18, każdy zgodny; przypadki float 58/58; LLVM 39/39;
unemups4 100/100; właściwości I/O 118 zgodnych i 35 błędów sprawdzonych pas po pasie.

## Review koordynatora, runda 3 (2026-10-18)

| # | Uwaga | Akcja | Commit |
|---|---|---|---|
| 1 | `fma_flushed`: przeskalowana reszta mogła być podnormalna i spłaszczona przez hosta | **poprawione**: znak małego wyniku na liczbach całkowitych. Dla niezerowych normalnych `a, b, c` o przeciwnych znakach iloczynu i `c` porównujemy dokładnie `\|a*b\| = ma*mb * 2^(ea+eb-300)` (48 bitów) z `\|c\| = mc * 2^(ec-150)`; równe kasują się do +0, inaczej wygrywa znak większego. Przykład z recenzji ma `c = (1+2^-22)·2^-252`, czego nie da się zapisać w f32 (poniżej zakresu podnormalnych); możliwe przypadki z resztą około 2^-172 są w testach po obu stronach. Interpreter liczy je dokładnie (`f32::mul_add` na CPU i spłaszczanie MODE), bez zmian. Testy: 5 przypadków (fma, div_fmas); 2 048 pasów bliskiego kasowania na GPU (995 × −0, 1 053 × +0; sam fused wynik hosta ma już te znaki, MEASURED); reguła na CPU wobec dokładnego znaku na 1 153 830 małych wynikach, w tym 10 967 dokładnych kasowań | `9908409` |
| 2 | Sprawdzenie błędu per pas przyjmowało częściowe pokrycie (`got & want`) | **poprawione**: słowo błędu pasa musi być równe bitowi klasy dokładnie | `1c7cc1d` |
| 3 | SCC typu `Any` po `s_not_b64`: czy każdy konsument odmawia? | **sprawdzone**: każdy odczyt SCC idzie przez `Ctx::get`, które odmawia W3. Test dla `s_cselect_b32/b64`, `s_cmov_b32/b64`, `s_cmovk_i32`, `s_addc_u32`, `s_subb_u32` i `src_scc` jako operandu skalarnego i wektorowego. `s_cbranch_scc0/1` to przepływ (8c musi odmawiać `Any`). `s_cmp` przywraca SCC `Wave`. Żaden konsument nie przyjmował `Any` po cichu | `2ed468a` |
| 4 | `sin` dla \|x\| > 256 daje +0 | **potwierdzone przewodnikiem**: „Out of range input results in float 0” (V_SIN_F32, s. 12-107), „float 1” (V_COS_F32, s. 12-77). Znaku „float 0” przewodnik nie podaje, zostaje +0 (ASSUMED). Komentarz o zerze ze znakiem zawężony do domeny. 4 przypadki poza domeną | `130d08f` |
| 5 | Domyślny typ całkowity w `vop_types` dla nieznanej nazwy | **poprawione**: tablica wymienia jawnie 171 nazw spoza porównań, a porównania parsuje według gramatyki tabel 12.1–12.3. Nieznana nazwa daje `None` i nazwany błąd po obu stronach. Test `graphics/gcn/tests/vop_types.rs` sprawdza wszystkie 676 pozycji tablic VOP1/VOP2/VOPC/VOP3 dekodera | `12c7386` |
