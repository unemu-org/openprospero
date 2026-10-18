# Port z unemups4: interpreter GCN (`graphics/gcn`, moduł `interp`)

Siódmy fragment portu runtime GPU (`op-bmr.7`, bead `op-bmr.22`). Przebudowany według decyzji z
rozdziału 09 („Shadery: interpreter i rekompilator”): interpreter wykonuje `cfg::Program` z
licznikiem programu i warunkami całej fali, nigdy `structurize`.

Data: 2026-10-17. Gałąź `port/gcn-interp` od `08a57eb`. Moduł `interp` w crate `opgpu-gcn` (Rust,
BSD-2-Clause, bez zależności, bez `unsafe`).

Oznaczenia:

- **MEASURED**: uruchomione tutaj;
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wybór lub wniosek bez źródła, zwykle z pytaniem do konsoli (Q-…).

## Wynik w skrócie

**Interpreter: 3593 linie (`src/interp/*.rs`, w tym 32 linie testów jednostkowych); 22 ustalenia
przeglądu.**

**Opcody: 159 ze 159 używanych przez korpus unemups4.** Liczone są różne pary (format, nazwa), a
skoki obsługuje CFG. Także 45 z 45 opcodów, których używają 159 programów skompilowanych przez
LLVM (korpus `cfg`).

**Otwarte pytania semantyczne: 35.**

Nie mamy jeszcze wyroczni sprzętowej. Dlatego:

- wartości oczekiwane w testach pochodzą z tekstu przewodnika ISA i z IEEE 754, nie z żadnego
  interpretera;
- przypadki zależne od niejasnego tekstu mają identyfikator pytania (`open Q-…`);
- plik przypadków ma format, który harness na PS4 odtworzy bez zmian.

| Co | Wynik (MEASURED) |
|---|---|
| Przypadki znanych odpowiedzi (`tests/data/interp_cases.txt`) | 275, wszystkie zgodne; 50 związanych z otwartym pytaniem |
| Opcody zaimplementowane (sonda: każde kodowanie korpusu LLVM wykonane osobno) | 591 nazw; SOP1 44/44, SOP2 42/42, SOPC 17/17, SOPK 19/19, SMRD 13/13, VINTRP 3/3, EXP 1/1, MTBUF 8/8, VOP2 49/50, VOP1 47/65, VOP3 262/362, VOPC 130/196, MUBUF 37/56, DS 54/139, MIMG 76/92 (przez trait), SOPP 10/13 (bez skoków), FLAT 0/46 |
| Opcody korpusu unemups4 | 159/159 |
| Programy korpusu unemups4 z zerowymi wejściami | 197 dochodzi do `s_endpgm`; 2 podprogramy; 3 `v_interp` poza LDS (M0 = −1 przy zerowych wejściach); 1 `v_div_scale` w przypadku skalowania (0/0) |
| Różnicowo z interpreterem unemups4 (pomoc przeglądowa) | 118 zgodnych, 14 różnic merytorycznych, 2 artefakty harnessu, 121 błędów po stronie unemups4 (brak opcodu lub formy), 5 błędów po obu stronach, 15 pominiętych |

Brakujące opcody to rodziny, których nie wymaga żaden korpus:

- cała podwójna i połówkowa precyzja (`_f64`, kompresowane `_f16`);
- atomiki 64-bitowe i zmiennoprzecinkowe;
- DS `src2`, GWS i liczniki append;
- FLAT: apertury nie są częścią stanu fali.

Każdy z nich jest błędem `InterpError::Unimplemented` z nazwą.

## Projekt

- **`Wave`**:
  - 104 SGPR i 256 VGPR × 64 pasy;
  - EXEC, VCC, SCC, M0;
  - rejestr MODE;
  - `flat_scratch`, TBA/TMA/TTMP;
  - przydział LDS (`lds`, długość = rozmiar).
- **`run(&mut Wave, &Program, &mut Env) -> Result<Outcome, InterpError>`**:
  - pętla po blokach `cfg::Program`;
  - skok warunkowy wylicza warunek całej fali (`VCC == 0`, `EXEC == 0`, `SCC == 0`; przewodnik
    rozdz. 12, 3.3);
  - `Call` uruchamia podprogram zarejestrowany pod adresem z pary SGPR (`Env::subroutines`), a
    jego `s_setpc_b64` musi wrócić za wywołanie; inaczej `BadReturn`.
- **`Outcome`**:
  - eksporty jako surowe dwordy z EXEC, `en`, `compr`, `done`, `vm`;
  - komunikaty `s_sendmsg` (z M0 i EXEC);
  - liczba instrukcji.
- **Pamięć:** wąski trait `Memory` (`read`/`write` bajtów pod VA), w stylu `opgpu-pm4`. V# jest
  dekodowany w interpreterze według tabeli 8.5 przewodnika. `opgpu-surface` i `opgpu-drawstate`
  nie są potrzebne: bufor to adres, krok i rozmiar.
- **Obrazy:** trait `Images`. Interpreter liczy wszystko, co należy do ISA:
  - pasy w EXEC;
  - adresowe VGPR;
  - T# i S# z SGPR;
  - `dmask` i upakowanie wyników do VDATA.

  Adresowanie tekseli, kafelkowanie, filtrowanie i konwersja formatu należą do jednostki
  teksturującej, której przewodnik nie opisuje (8.2). Implementacja traitu może użyć
  `opgpu-surface`/`opgpu-tiling`. Bez traitu instrukcja obrazu daje błąd `Image`.
- **Błędy** zamiast cichych no-opów:
  - `Unimplemented` (opcode);
  - `Unsupported` (forma: modyfikator na operacji całkowitej, ADDR64, TFE, GDS, spakowany format
    danych, zapis do rejestrów pułapki);
  - `Mode` (tryb zaokrąglania inny niż do najbliższej parzystej);
  - `Memory`, `Image`, `NoSubroutine`, `BadReturn`, `StepLimit`.

  Instrukcje bez skutku dla jednej fali są jawnie wymienione w `interp::NO_EFFECT`: `s_waitcnt`,
  `s_nop`, unieważnienia cache, `s_barrier` dla jednej fali (4.3).
- **MODE** (tabela 3.3, 6.4):
  - FP_DENORM pojedynczej precyzji: spłaszczanie wejść i wyjść;
  - IEEE: min i max według pseudokodu 12-60/12-63;
  - DX10_CLAMP: NaN pod CLAMP;
  - VSKIP przez `s_setvskip`.

  Tryb zaokrąglania inny niż 0 przy operacji, która zaokrągla, daje błąd `Mode`, a nie cichy wynik
  RNE. `s_getreg`/`s_setreg` obsługują MODE; inne rejestry sprzętowe dają `Unsupported`.

## Źródła semantyki

Opis każdego zaimplementowanego opcodu jest w przewodniku AMD Sea Islands ISA (2013), rozdział 12.
`oracle/interp_refs.py` generuje stronę i sekcję każdego opcodu do `tests/data/interp_refs.txt`
(881 nazw; tylko nazwy i numery stron). Test `interp_coverage` wymaga strony dla każdego z 591
zaimplementowanych opcodów.

| Rodzina | Strony przewodnika | Uwagi |
|---|---|---|
| SOP2, SOPK, SOP1, SOPC, SOPP | 12-1 – 12-43; SCC też tabela 5.2 | `s_bfe_*32` według układu z 12-4 (wersja 64-bit), patrz Q-s-bfe-layout |
| SMRD | 12-44 – 12-48, rozdz. 7 | adres `& ~3`; IMM i literał CI w dwordach, SGPR w bajtach (tabela 7.1) |
| VOP2, VOP1 | 12-49 – 12-108 | `v_movrels_b32` nie ma opisu w rozdz. 12: 6.2.4 (6-5) |
| VOPC | 12-109 – 12-111 (tabele 12.1–12.3) | klasy bitów `v_cmp_class` z przewodnika RDNA2 (Q-class-bits) |
| VOP3a/b | 12-112 – 12-139; modyfikatory 6.2.2 | `v_div_scale`/`v_div_fmas` tylko w przypadku bez skalowania (Q-div-scale) |
| VINTRP | 12-140, 10.3.2 (tabela 10.1, rys. 10.3) | układ parametrów w LDS ASSUMED (Q-interp-layout) |
| DS | 12-142 – 12-148, 3.6.1 | limit adresu `min(lds_size, M0)` |
| MUBUF, MTBUF | 12-149 – 12-153, 8.1.3 – 8.1.7, tabele 8.5, 12.10, 12.11 | adresowanie liniowe i swizzle, kontrola zakresu, `dst_sel`, nieprzypięty zasób |
| MIMG | 12-154 – 12-157, 8.2 | przez trait `Images` |
| EXP | 12-158, rozdz. 11 | zapis surowy |
| Bezpośredni odczyt LDS | 10.3.1 | typ danych z `M0[18:16]` |

Pseudokod `V_DIV_SCALE_F32`, `V_DIV_FMAS_F32` i bity `V_CMP_CLASS` są tylko w przewodniku RDNA2
(`unemups4/oracles/amd/rdna2-isa.pdf`, READ). Przewodnik Sea Islands ich nie podaje. RDNA2 to inna
generacja, więc to założenia z pytaniami.

## Format przypadków (dla harnessu na PS4)

Plik `tests/data/interp_cases.txt` generuje `oracle/interp_cases.py`. Asembler to llvm-mc 21.1.8
`-mcpu=gfx701`, a na końcu jest dopisany `s_endpgm`. Każdy przypadek zawiera:

- `code`: bajty programu;
- `init`: EXEC, VCC, SCC, M0, MODE, SGPR, VGPR (wszystkie pasy albo jeden), LDS, regiony pamięci i
  ich zawartość;
- `expect`: rejestry, LDS, pamięć albo nazwany błąd;
- `ref`: strona przewodnika;
- `open`: pytanie, jeśli wynik od niego zależy.

Wartości `nan` (dowolny NaN), `lane`, `lane*N`, `pc+N` są opisane w docstringu generatora.
Oczekiwanie `vN` obejmuje pasy początkowego EXEC; pozostałe pasy muszą zachować wartość
początkową.

Harness na konsoli:

- ustawia stan prologiem (`s_mov`, `v_mov`, `s_setreg`) albo przez rejestry SPI;
- uruchamia `code` bez końcowego `s_endpgm`;
- zrzuca rejestry epilogiem (`buffer_store_dword` do bufora zrzutu);
- porównuje wynik z `expect`.

Przypadki z `open` rozstrzygają pytania z listy niżej.

## Review log (unemups4 `crates/gcn/src/interp.rs`, commit `677473512722`)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `execute`, `run_region_tree`, `run_if_region` | Wykonuje drzewo regionów z `structurize`, nie CFG; dzieli pasy przy `s_cbranch_vcc*` | **poprawione** (decyzja rozdz. 09): PC po `cfg::Program`, warunki całej fali |
| 2 | `run_if_region` | VCCZ liczone jako `(vcc & exec) == 0`; przewodnik: `VCC == 0`. MEASURED: `s_cbranch_vccz.vcc_outside_exec` różni się | **poprawione** |
| 3 | `exec_vintrp`, `PsInputs` | `v_interp_*` ignoruje M0 i LDS i bierze płaszczyzny `P0,P1,P2` z wejścia (komentarz: świadome uproszczenie) | **zmienione**: odczyt parametrów z LDS według 10.3.2 (układ: Q-interp-layout) |
| 4 | całość | MODE nie jest modelowany: brak spłaszczania denormali, bitów IEEE i DX10_CLAMP, trybu zaokrąglania; `s_setreg`/`s_getreg` nieobsługiwane. MEASURED: 10 przypadków pada na prologu `s_setreg` | **poprawione** (tryb zaokrąglania ≠ RNE jest błędem `Mode`) |
| 5 | `exec_sop1` (`S_WQM_B64`) | `s_wqm_b64` jako kopia („We model a wave that is fully covered”). MEASURED: `s_wqm_b64` różni się | **poprawione** |
| 6 | `exec_vop1` (sin/cos) | Brak reguły dziedziny `[-256, 256]` (12-106). MEASURED: `v_sin_f32.out_of_domain` | **poprawione** |
| 7 | `div_fixup_f32` | NaN wyniku zawsze `0x7fc00000`; przewodnik: `quiet(S1/S2)` i `0xffc00000` dla 0/0. MEASURED: 2 przypadki | **poprawione** |
| 8 | VOP3 CLAMP | NaN pod CLAMP zawsze 0, niezależnie od DX10_CLAMP (tabela 3.3). MEASURED: `vop3.clamp_nan_no_dx10` | **poprawione** |
| 9 | `exec_smrd` | Adres z offsetem SGPR bez `& ~3` (12-47). MEASURED: `s_load_dword.sgpr_byte_offset` | **poprawione** |
| 10 | `exec_smrd` (`s_buffer_load`) | Brak kontroli zakresu (7.4). MEASURED: `s_buffer_load_dwordx4.out_of_range` | **poprawione** (reguła: Q-sbuffer-range) |
| 11 | `exec_buffer_store` | Zapis poza zakresem nie jest odrzucany (8.1.5.3). MEASURED: `buffer_store_dword.out_of_range_dropped` | **poprawione** |
| 12 | `exec_mubuf` | `buffer_load_format_*` ignoruje `dst_sel` zasobu (8.1.4, tabela 8.4). MEASURED | **poprawione** |
| 13 | `convert_packed_int` / `exec_mtbuf` | Formaty całkowite (`sint`) zwracane jako float; 8.1.3: „integer formats are returned as integers”. MEASURED: `tbuffer_load_format_xy.sint16` | **poprawione** |
| 14 | `lds_dword` | Adres LDS niewyrównany do dworda traktowany jako poza zakresem (zwraca 0); przewodnik tego nie mówi | **zmienione**: dostęp bajtowy (Q-lds-unaligned) |
| 15 | całość | Wiele opcodów brakuje. MEASURED: 121 z 275 przypadków kończy się w unemups4 „unsupported instruction” (m.in. `v_bfi`, `v_alignbit`, `v_mul_hi_u32`, `v_med3`, `v_sad`, cube, `s_movrel*`, VOPC f32/i64/class) | **poprawione**: 591 nazw, reszta to nazwany błąd |
| 16 | `LaunchAbi`, `init_launch` | Zasiewanie rejestrów VS/PS/CS (ABI SPI) wewnątrz interpretera | **przeniesione**: należy do warstwy GNM/SPI; interpreter dostaje `Wave` |
| 17 | `exec_mimg`, `sample_texture`, `texel`, `UnsupportedTiling` | Próbkowanie, filtrowanie i dekafelkowanie w interpreterze | **przeniesione** za trait `Images` (jednostka teksturująca, nie ISA) |
| 18 | `run_workgroup_logged`, `WorkgroupSched` | Grupy wielu fal z barierą | **usunięte** z tego fragmentu (jedna fala; `s_barrier` dla jednej fali bez skutku); proponowany bead |
| 19 | `ExportRecord` | Eksport jako `[f32; 4]` na pas, bez EXEC, `en`, `compr`, `done` | **zmienione**: surowe dwordy i pola instrukcji |
| 20 | `MemWrite`, `RunLog::writes` | Log zapisów obok pamięci | **usunięte**: zapisy idą przez trait `Memory` |
| 21 | `cfg_error_to_interp` | Błędy CFG przerabiane na „unsupported s_branch” | **usunięte**: błędy CFG zostają błędami CFG |
| 22 | `LOOP_ITER_CAP` | Limit 2^16 iteracji na pętlę | **zmienione**: limit instrukcji `Env::max_instructions` |

Liczba: 22. Poprawione: 1, 2, 4–13, 15 (13). Zmienione: 3, 14, 19, 22 (4). Przeniesione: 16, 17
(2). Usunięte: 18, 20, 21 (3).

### Różnicowo (pomoc przeglądowa, MEASURED)

Interpreter unemups4 skompilowany w scratchpadzie z kopii `crates/{core,gcn}`. Kopii nie ma w repo;
na macOS potrzebne były dwie poprawki kompilacji w `guestwatch.rs`.

Harness:

- ustawia stan prologiem;
- odczytuje wynik epilogiem z eksportami;
- pomija przypadki z LDS, adresem kodu i stanem per pas w VGPR ≥ 2.

Różnice (tekst przewodnika rozstrzyga na naszą korzyść; 3 przypadki to otwarte pytania):

- `s_wqm_b64`, `s_cbranch_vccz.vcc_outside_exec`, `v_sin_f32.out_of_domain`;
- `v_div_fixup_f32.zero_over_zero`, `.nan_numerator`, `vop3.clamp_nan_no_dx10`;
- `s_load_dword.sgpr_byte_offset`, `s_buffer_load_dwordx4.out_of_range` (Q-sbuffer-range);
- `buffer_store_dword.out_of_range_dropped`, `buffer_load_format_xy.dst_sel`,
  `tbuffer_load_format_xy.sint16`;
- otwarte pytania:
  - `v_min_f32.signed_zeros` i `v_max_f32.signed_zeros_not_ieee`: unemups4 bierze zero
    hosta, my dosłownie pseudokod (Q-minmax-zero);
  - `v_cvt_i32_f32.minus_inf`: unemups4 `0x80000000`, my dosłownie „-max_int” = `0x80000001`
    (Q-cvt-min-int).

Artefakty harnessu (nie są ustaleniami):

- `v_cndmask_b32.partial_exec`: prolog pisze VGPR tylko w pasach EXEC;
- `s_load_dword.unmapped`: pamięć harnessu nie ma regionów.

## Otwarte pytania semantyczne (ranking do sesji na konsoli)

Kolejność według liczby shaderów, których dotyczą. Identyfikator w nawiasie łączy pytanie z
przypadkami w `interp_cases.txt`.

1. **Q-mode-default:** jaki MODE ma fala na starcie? FLOAT_MODE/IEEE/DX10_CLAMP z
   `SPI_SHADER_PGM_RSRC1_*`, które ustawia GNM; zrzucić `s_getreg_b32 hwreg(HW_REG_MODE)` w
   shaderze z gry.
2. **Q-denorm-ops:**
   - które opcody podlegają FP_DENORM (min, max, porównania, `v_cmp_class`, konwersje,
     `v_mad`/`v_mac`, `v_interp`)?
   - czy spłaszczony denormal zachowuje znak?
3. **Q-mad-rounding:** `v_mad_f32`/`v_mac_f32`/`v_madmk`/`v_madak` z dwoma zaokrągleniami
   („same result as ADD after MUL_IEEE”) czy jednym?
4. **Q-transcendental-precision:** błąd ULP `v_rcp`, `v_rsq`, `v_sqrt`, `v_exp`, `v_log`,
   `v_sin`, `v_cos` (przewodnik: „< 1 ulp” dla rcp, `Approximate2ToX` dla exp). Tu: wartości
   poprawnie zaokrąglone.
5. **Q-interp-layout:** układ `P0`/`P10`/`P20` w LDS (rys. 10.3), numer prymitywu z
   `new_prim_mask`, przesunięcie atrybutu.
6. **Q-interp-rounding:** `v_interp_p1/p2` (`P10 * S + P0`) z dwoma zaokrągleniami czy jako FMA?
7. **Q-clamp-range:** CLAMP do `[0, 1]` (LLVM, DX) czy `[-1, 1]` (tekst 6.2.2)?
8. **Q-nan-bits:**
   - bity NaN wyniku: pierwszy operand NaN wyciszony czy kanoniczny?
   - jaki NaN dla `inf - inf`, `0 * inf`?
9. **Q-minmax-zero:** `v_min_f32`/`v_max_f32` dla `-0`/`+0`: dosłownie według pseudokodu
   (min(−0, +0) = +0, max bez IEEE (−0, +0) = −0)?
10. **Q-carry-inactive:** bity VCC/SGPR carry-out i `vcc_out` `v_mad_u64` dla pasów poza
    EXEC (tu 0, jak przy porównaniach).
11. **Q-div-scale:** algorytm `V_DIV_SCALE_F32`/`V_DIV_FMAS_F32` (skalowanie, kierunek 2^±64,
    licznik 0). Tu tylko przypadek bez skalowania; inaczej błąd.
12. **Q-pack-rounding:** zaokrąglanie `v_cvt_pknorm_*`, `v_cvt_pk_u8_f32` i zapisów
    unorm/snorm do bufora (tu RNE z nasyceniem).
13. **Q-unorm-convert:** precyzja odczytu unorm (`x / (2^n - 1)` w f32?).
14. **Q-snorm-min:** snorm: czy najbardziej ujemny kod daje −1, czy `x / (2^(n-1)-1)` < −1?
15. **Q-buffer-range:** kontrola zakresu przy kroku 0 (`buffer_offset >= num_records -
    sgpr_offset`): czy dostęp musi się zmieścić cały? Czy krok 1 też jest „raw”?
16. **Q-sbuffer-range:** rozmiar dla `s_buffer_load` (12-44 podaje `m_size = (stride == 0) ? 1
    : num_records`) i co dają dwordy poza nim.
17. **Q-swizzle-fields:** kodowanie `element_size` (2 << n?) i `index_stride` (8 << n?) w V#.
18. **Q-dst-sel-one:** czy `dst_sel = 1` daje 1.0 dla formatów float, a 1 dla całkowitych?
19. **Q-smrd-literal-units:** czy literalny offset SMRD (CI) jest w dwordach?
20. **Q-cvt-min-int:** `v_cvt_i32_f32(-inf)`, `(-2^31)`: `0x80000000` czy dosłowne „-max_int”?
21. **Q-s-bfe-layout:** `s_bfe_u32/i32`: offset `S1[4:0]`, szerokość `S1[22:16]` (tekst 12-4/12-5
    jest skopiowany z V_BFE).
22. **Q-class-bits:** bity maski `v_cmp_class_f32` (wzięte z RDNA2).
23. **Q-cmp-u:** `U` w tabeli VOPC: „!isNaN || !isNaN” (erratum?) czytane jako „unordered”.
24. **Q-legacy-zero-sign:** znak zera z `v_mul_legacy`/`v_mad_legacy` dla `0 * x`.
25. **Q-fract-inf:** `v_fract_f32(inf)`: NaN?
26. **Q-sub-i32-scc:** SCC `s_sub_i32`: przepełnienie (tabela 5.2) czy pożyczka (12-11)?
27. **Q-mulk-scc:** czy `s_mulk_i32` ustawia SCC (12-17 tak, tabela 5.2 nie)?
28. **Q-s-minmax-scc:** SCC `s_min/s_max` przy równych argumentach.
29. **Q-literal-64:** literał dla 64-bitowego operandu SALU: rozszerzenie zerem (6.2.1)?
30. **Q-inline-float-64:** stała inline float w 64-bitowym operandzie SALU jako bity double?
31. **Q-shift64-bits:** `v_lshl_b64`/`v_lshr_b64`/`v_ashr_i64`: `S1[5:0]` (tekst: `[4:0]`).
32. **Q-alignbyte:** `v_alignbyte_b32`: `S2[1:0]` czy `S2[4:0]` (tekst podaje oba).
33. **Q-ds-mskor:** `DS_MSKOR_B32` „(DS ^ ~D0) | D1”: XOR czy AND (tu opcode niezaimplementowany)?
34. **Q-ds-minmax-f32:** `DS_MIN_F32`: „(DS[A] < D1) ? D0” (D1 w porównaniu: literówka?); tu
    niezaimplementowane.
35. **Q-lds-unaligned:** niewyrównane adresy DS i dostęp częściowo poza limitem
    `min(lds_size, M0)`.

## Testy (MEASURED)

`cargo test`: 38 testów i 3 ignorowane. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` i `cargo doc` (`-D warnings`) są czyste.

- `tests/interp_cases.rs`: 275 przypadków znanych odpowiedzi.
- `tests/interp_coverage.rs`: sonda opcodów, strony przewodnika, opcody korpusu LLVM.
- `tests/interp_api.rs`:
  - wywołanie i powrót;
  - brak podprogramu i zły powrót;
  - eksport i `s_sendmsg`;
  - trait obrazów (`dmask`);
  - limit kroków.
- `src/interp/fp.rs`: konwersja połówkowa w obie strony dla wszystkich 65 536 wartości i
  zaokrąglanie.
- `tests/interp_shaders.rs` (`#[ignore]`, `UNEMUPS4`; brak albo zła ścieżka kończy test błędem):
  korpus unemups4.

Odtworzenie:

- przypadki: `LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/interp_cases.py`;
- strony przewodnika: `CI_ISA_PDF=… python3 -I oracle/interp_refs.py`;
- regeneracja daje identyczne bajty.

## Uwagi

- **Podział interpreter/rekompilator** potwierdza się w praktyce: interpreter nie potrzebuje
  `structurize` ani faktów `exec::scc_mask_tests`.
- **Wejście rekompilatora:** decyzje dotyczące pojedynczego wywołania (EXEC, VSKIP, NaN i
  denormale w SPIR-V) powinny mieć tę samą listę pytań. Przypadki `interp_cases.txt` nadają się
  wprost jako test różnicowy rekompilatora.
- **Jednostka teksturująca:** trait `Images` jest miejscem, w którym obrazy opisane przez
  `opgpu-surface` spotkają interpreter. Filtrowanie ma osobną listę pytań, poza tym fragmentem.

## Kroki na Legionie / konsoli

1. Harness na PS4:
   - dla każdego przypadku z `tests/data/interp_cases.txt` złożyć prolog (stan), `code` bez
     `s_endpgm` i epilog zrzucający rejestry wymienione w `expect` do bufora;
   - uruchomić jako compute dispatch jednej fali;
   - porównać i zapisać faktyczne wartości do pliku w tym samym formacie.
2. Rozstrzygnąć pytania 1–35, zaczynając od 1–8; poprawić interpreter i przypadki.
3. Zrzucić MODE i `SPI_SHADER_PGM_RSRC1` z działającej gry (pytanie 1).
