# Port z unemups4: wejścia startowe shadera z `PGM_RSRC1/2` (`graphics/drawstate`, moduł `launch`)

Fragment 8-0 portu runtime GPU (`op-bmr.32`; projekt: `docs/research/port-gcn-spirv-design.md`,
decyzja O-7 w rozdziale 09). Data: 2026-10-18. Gałąź `port/rsrc2` od `3853c5d`. Moduł `launch` w
crate `opgpu-drawstate` (Rust, BSD-2-Clause, bez nowych zależności, bez `unsafe`).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, LLVM 21.1.8, przechwycenia z unemups4);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek bez pomiaru.

## Wynik w skrócie

**Moduł: 727 linii (`src/launch.rs`, 515 bez komentarzy i pustych), 13 ustaleń przeglądu
unemups4 (9 poprawionych, 1 zmienione, 2 usunięte, 1 otwarte) i 11 poprawek po review
koordynatora (sekcja „Review koordynatora”).**

**Wyrocznie (MEASURED):**

| Wyrocznia | Wynik |
|---|---|
| LLVM 21.1.8 `-mcpu=gfx701`: 224 kernele compute (`amdgcn-amd-amdhsa`), 72 pixel shadery i 16 pixel shaderów ze scratch (`amdgcn--amdpal`), `tests/data/launch_llvm.txt` | 312/312 programów. Kernele: pełna lista SGPR/VGPR równa liście z dyrektyw `.amdhsa_*` LLVM, wymiary grupy z `reqd_work_group_size`, przydział z `SGPRBlocks`/`VGPRBlocks`. 1 060/1 060 wartości oznaczonych znacznikiem w rejestrze, z którego czyta je LLVM |
| Słowa zbudowane makrami `S_xxx_` Mesy (`fbae286fd75`) tak jak radeonsi/radv, `tests/data/mesa_fields.txt` | 7/7 nowych słów; pozycje pól nowych 6 rejestrów zgodne z `amdgfxregs.h` (142 rejestry w teście `mesa`). To sprawdza **kodowanie**, nie mapę rejestrów: makra Mesy i nasze pola pochodzą z tego samego `gfx7.json` |
| Przechwycenia (`tests/captures.rs`, `#[ignore]`, `UNEMUPS4`) | Celeste: 4 912/4 912 startów VS i PS zdekodowanych. LN: każdy start PS zdekodowany; VS zdekodowane 30 476/33 134 (`ln`) i 35 283/35 739 (`ln-rings`), razem 65 759/68 873. Reszta (2 658 i 456) to GS copy shader (`CopyShader`). W 27 800 i 33 015 zdekodowanych startach `v2` jest `PrimitiveIdOrInstanceStep1` w `Launch::ambiguous`, bo LN nigdy nie pisze `VGT_PRIMITIVEID_EN` |

Mutacje (MEASURED): przeniesienie offsetu scratch przed ID grup w `compute` wywraca test LLVM i
test słów Mesy; przeniesienie scratch przed maskę prymitywu w `pixel` wywraca test LLVM (PSS).

## Co jest w module

- **`launch::compute(rsrc1, rsrc2, num_thread)`**, **`launch::vertex(rsrc1, rsrc2, Option<primitiveid_en>)`**,
  **`launch::pixel(rsrc1, rsrc2, ena, addr)`** → `Launch` albo `LaunchError`.
- **`DrawState::launch(stage)`**: to samo z rejestrów rysowania. Rejestr, którego start potrzebuje,
  a którego nie ma w cieniu (`DrawState::missing`), daje `LaunchError::Missing`, nie zero.
  Wyjątek: brak `VGT_PRIMITIVEID_EN` nie odrzuca startu, tylko robi z `v2` wejście niejednoznaczne
  (`Launch::ambiguous`). Rekompilator odrzuca wyłącznie shader, który `v2` czyta.
- **`Launch`:**
  - `user_sgprs`: `s0..s{n-1}` to dane użytkownika;
  - `sgprs`: wartości systemowe w kolejności rejestrów (`WorkgroupId(X/Y/Z)`, `TgSize`,
    `ScratchWaveOffset`, `PrimMask`, `StreamoutConfig`, `StreamoutWriteIndex`,
    `StreamoutOffset(n)`);
  - `vgprs`: od `v0` (`ThreadId(X/Y/Z)`, `VertexId`, `InstanceIdStepRate0`, `PrimitiveId`,
    `InstanceIdStepRate1`, `PrimitiveIdOrInstanceStep1`, `InstanceId`, `Ps{input, component}`,
    `PsUnwritten{…}`);
  - `rsrc1`: przydział VGPR (`(VGPRS+1)·4`) i SGPR (`(SGPRS+1)·8`), `FLOAT_MODE`, `DX10_CLAMP`,
    `IEEE_MODE`;
  - `group`: wymiary grupy i bajty LDS (compute).
  - `sgprs_outside_allocation()`, `vgprs_outside_allocation()`: wartości systemowe poza
    przydziałem (niżej);
  - `ambiguous`: VGPR, których znaczenie zależy od niezapisanego rejestru (`vgpr`, `input`,
    `missing`).
- **Nazwane błędy:** `UserSgprs` (> 16), `TidigCompCnt` (= 3), `NoThreads`, `PartialThreads`,
  `Lds` (> 64 KiB), `StreamoutBase` (`SO_BASEn_EN` bez `SO_EN`), `PsInputEna` (ENA poza ADDR),
  `PsInputReserved` (bity ENA/ADDR powyżej 16 grup), `Stage` (LS/HS/ES/GS), `DomainShader`
  (`VS_EN = VS_STAGE_DS`), `CopyShader` (`VS_EN = VS_STAGE_COPY_SHADER`), `OffchipLds`
  (`OC_LDS_EN` na VS), `Inactive`, `Missing`; `reason()` do zliczania.
- **`Missing::UserData`** (w `state.rs`): `USER_SGPR` > 16 jest wpisem w `missing` zamiast
  cichego obcięcia.
- **Rejestry dodane do generatora** (`gen/gen_regs.py`, Mesa `gfx7.json`): `COMPUTE_PGM_RSRC1/2`,
  `COMPUTE_NUM_THREAD_X/Y/Z`, `VGT_PRIMITIVEID_EN`. `ShaderIo` ma nowe pole `primitive_id_en`,
  wymagane tylko wtedy, gdy VS ładuje `v2`.

## Kolejność rejestrów i jej źródła

Pozycje pól są w `gfx7.json`. **Kolejności** wartości systemowych żaden opis rejestru nie podaje.
Kolumna „Źródła” mówi, co ma niezależną wyrocznię (MEASURED), a co tylko Mesę (ASSUMED).

| Etap | SGPR po danych użytkownika | VGPR od `v0` | Źródła |
|---|---|---|---|
| CS | `TGID_X`, `TGID_Y`, `TGID_Z` (każdy tylko z `TGID_*_EN`), `TG_SIZE` (`TG_SIZE_EN`), offset scratch (`SCRATCH_EN`) | ID wątku x, y, z: `TIDIG_COMP_CNT + 1` sztuk, po jednym VGPR (GFX7 nie pakuje) | READ: radeonsi `si_shader_args.c` (`MESA_SHADER_COMPUTE`, gałąź `gfx_level < GFX12`), `si_compute.c` (te same predykaty w `COMPUTE_PGM_RSRC2`). MEASURED: LLVM `amdhsa` (ID grup y/z, scratch, ID wątków). ASSUMED (tylko radeonsi): miejsce `TG_SIZE`, `TGID_X_EN` = 0 |
| VS | config i indeks zapisu streamoutu (`SO_EN`), offset bufora `n` dla każdego `SO_BASEn_EN`, offset scratch | `VertexID`, `InstanceID / StepRate0`, `PrimID` albo `InstanceID / StepRate1` (gdy `VGT_PRIMITIVEID_EN.PRIMITIVEID_EN` = 0), `InstanceID`: `VGPR_COMP_CNT + 1` sztuk | **ASSUMED** (brak niezależnej wyroczni; LLVM `amdpal` nie robi streamoutu ani nie zapisuje `VGPR_COMP_CNT`). READ: radeonsi `declare_streamout_params`, `declare_vs_input_vgprs` (gałąź GFX6–9, nie LS); radv `radv_shader.c` 2437–2449 (komentarz „VGPR0-3: (VertexID, InstanceID / StepRate0, PrimID, InstanceID). If PrimID is disabled. InstanceID / StepRate1 is loaded instead”) |
| PS | maska prymitywu (zawsze), offset scratch | grupy z `SPI_PS_INPUT_ADDR` w kolejności bitów, 2/2/2/3/2/2/2 i po 1 VGPR; `SPI_PS_INPUT_ENA` mówi, które z przydzielonych SPI zapisuje | READ: radeonsi (`SI_PARAM_PRIM_MASK`, kolejność argumentów VGPR), `ac_compact_ps_vgpr_args` (układ według ADDR); `PsUnwritten`: radv `nir/radv_nir_lower_opt_fs_frag_pos.c` („SPI_PS_INPUT_ENA is used to disable VGPR initialization … while SPI_PS_INPUT_ADDR keeps them at the same VGPR locations”), radeonsi `si_shader.c` (asercja ENA ⊆ ADDR). MEASURED: LLVM `amdpal` (pozycje wejść; offset scratch zaraz po argumentach SGPR, 16 programów). ASSUMED: maska prymitywu jako ostatni z tych argumentów (konwencja radeonsi; LLVM nie wie, który argument to maska) |

Czego wyrocznie nie pokrywają (MEASURED na korpusie LLVM):

- LLVM zawsze włącza `TGID_X` (atrybut `amdgpu-no-workgroup-id-x` nie działa dla `amdhsa`), więc
  `TGID_X_EN = 0` sprawdzają tylko słowa Mesy.
- LLVM nie wytwarza `TG_SIZE_EN`. Jego miejsce (po ID grup, przed scratch) ma radeonsi i program
  Tempest z bitem ustawionym, opisany w unemups4 (`recompile.rs` 236–252, READ; programu nie
  uruchamiałem).
- VS: LLVM `amdpal` nie zapisuje `VGPR_COMP_CNT`, więc układ VS ma tylko radeonsi i radv. Na
  przechwyceniach LN (MEASURED) `VGPR_COMP_CNT = 3` ma 84% (`ln`) i 92% (`ln-rings`) startów
  VS, w Celeste żaden.
- `TIDIG_COMP_CNT` 0, 1, 2 pokrywa LLVM przez `reqd_work_group_size` 64×1×1, 8×8×1 i 4×4×4
  (32, 64 i 128 kerneli). Każdy kernel ma teraz rozmiar grupy, a test porównuje go z
  `group.threads`.
- Dla PS pełna lista VGPR to grupy ADDR z rozmiarami Mesy, czyli reguła samego dekodera;
  niezależne są tylko pozycje oznaczonych składowych.

### Wartości systemowe poza przydziałem (MEASURED)

LLVM liczy do `PGM_RSRC1.SGPRS` tylko rejestry, których program używa (`TotalNumSgprs`, które
LLVM sam drukuje, mieści się w przydziale). W 8 z 224 kerneli włączona, ale nieczytana wartość
systemowa leży za przydziałem; test sprawdza tę liczbę. Przykład: 8 SGPR użytkownika i `TGID_X`
w `s8` przy przydziale 8. Odrzucenie takiego startu odrzuciłoby poprawne programy. Dlatego
`Launch` podaje te wartości (`sgprs_outside_allocation`), a decyzję podejmuje konsument:
rekompilator odrzuca program, który taki rejestr czyta.

## Pochodzenie i licencja

- **Przeglądany kod unemups4** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs` 146–306 (`ComputeLaunch`, `LDS_GRANULARITY_BYTES`), 308–413
    (`GfxLaunch`), 3739–3808 (`check_compute_launch`, kontekst);
  - `crates/gnm/src/state.rs` 940–1000 (`cs_ref_from_regs`), 800–830 (ancillary PS);
  - `crates/gnm/src/exec.rs` 5066–5110 (`ps_ancillary_vgpr`);
  - `crates/gnm/src/pm4/opcodes.rs` 457–470 (`pgm_rsrc`);
  - `crates/gcn/src/interp.rs` 131–200, 727–800 (`LaunchAbi`, `init_launch`, kontekst: ten port
    7 przeniósł do warstwy SPI).
- **Co przeszło:**
  - kolejność CS (dane użytkownika, ID grup, `TG_SIZE`);
  - jednostka LDS 512 B;
  - przydział `(VGPRS+1)·4`, `(SGPRS+1)·8`;
  - kolejność grup wejść PS dla ancillary, uogólniona na wszystkie 16.
- **Licencja:** port na BSD-2-Clause przez właściciela. Pozycje pól pochodzą z Mesa `gfx7.json`
  (MIT, nota AMD w `src/regs.rs`, jak w porcie 3). Z Mesy i LLVM nie ma kodu, tylko fakty
  (kolejność, rozmiary).
- **Wyrocznie i dane:**
  - `oracle/launch_corpus.py` kompiluje IR przez `llc`, składa `llvm-mc` i czyta deskryptor kernela
    (bajty 48 i 52) albo metadane PAL;
  - rejestr każdej wartości wskazuje znacznik: mnożenie przez stałą, unikalną w programie;
    szukane są tylko formy z tym znacznikiem i każda musi wystąpić dokładnie raz;
  - offset scratch to rejestr dodawany do bazy prywatnego bufora, prześledzony wstecz przez
    kopie `s_mov_b32`;
  - dyrektywy `.amdhsa_*` (co LLVM włączył) i komentarze `SGPRBlocks`/`VGPRBlocks`/`NumSgprs`/
    `NumVgprs` (co przydzielił) idą do korpusu razem ze słowami;
  - regeneracja daje identyczne bajty (MEASURED, `cmp`).

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `recompile.rs` `ComputeLaunch::from_rsrc2` | Pozycje pól wpisane ręcznie (`>> 1 & 0x1F`, `1 << 7`, `>> 11 & 3`, `>> 15 & 0x1FF`). Zgodne z `gfx7.json`, ale to druga kopia faktu | **poprawione**: pola z generowanego `regs` (`compute_pgm_rsrc2`) |
| 2 | `state.rs` `cs_ref_from_regs` | Do `from_rsrc2` idzie surowe `COMPUTE_NUM_THREAD_*`, razem z `NUM_THREAD_PARTIAL` [31:16]. Niezapisany rejestr to `unwrap_or(0)`, a wymiar 0 nie jest sprawdzany | **poprawione**: `NUM_THREAD_FULL`; `PartialThreads`, `NoThreads` |
| 3 | `recompile.rs` `user_sgpr_count`, `tgid_sgprs` (`saturating_add`) | `USER_SGPR` do 31 (pole 5-bitowe), choć GFX7 ma 16 rejestrów danych użytkownika; nasycanie zamiast błędu | **poprawione**: `UserSgprs` dla > 16 |
| 4 | `recompile.rs` `tidig_vgprs` | `TIDIG_COMP_CNT = 3` daje `v3` jako składową 3, której nie ma | **poprawione**: `TidigCompCnt` |
| 5 | `recompile.rs` `ComputeLaunch` | `scratch_en` jest dekodowane, ale SGPR offsetu scratch nie ma miejsca | **poprawione**: `ScratchWaveOffset` po `TG_SIZE` (MEASURED LLVM) |
| 6 | `recompile.rs` `MAX_LDS_BYTES` = 16 384, `check_compute_launch` | Limit Vulkana (minimum `maxComputeSharedMemorySize`) sprawdzany przy dekodowaniu startu | **zmienione**: dekodowanie odrzuca tylko > 64 KiB (limit GFX7, Mesa `ac_gpu_info.c`); limit hosta należy do wykonawcy |
| 7 | `recompile.rs` `GfxLaunch::from_rsrc2` | VS i PS mają tylko `USER_SGPR`. Maski prymitywu, streamoutu, scratch i układu VGPR brak; rekompilator i interpreter zakładają VS `v0` = indeks wierzchołka, PS `v0`/`v1` = barycentryki | **poprawione**: pełny układ VS i PS |
| 8 | `recompile.rs` `GfxLaunch::from_rsrc2`, `GfxLaunch::es` | Brak wywołań w całym unemups4 (martwy kod) | **usunięte** |
| 9 | `interp.rs` `LaunchAbi::Vertex` | `v1` = 0 zamiast ID instancji („would silently see instance 0”) | **poprawione**: `v1`–`v3` nazwane według `VGPR_COMP_CNT` i `VGT_PRIMITIVEID_EN` |
| 10 | `state.rs` 820–826 (`SPI_PS_INPUT_ADDR` `unwrap_or(0)`) | Niezapisany rejestr wejść PS czytany jako „brak ancillary” | **poprawione**: `DrawState::launch` daje `Missing` dla brakującego ENA, ADDR, `VGT_PRIMITIVEID_EN` i `PGM_RSRC1/2` |
| 11 | `exec.rs` `ps_ancillary_vgpr` | Układ liczony tylko z ADDR. ENA, które mówi, co SPI zapisuje, jest pominięte; ENA poza ADDR nie jest wykrywane | **poprawione**: `PsUnwritten` dla grup przydzielonych bez zapisu, `PsInputEna` |
| 12 | `interp.rs` `PixelLaunch` (`bary_i` → `v0`, `bary_j` → `v1`) | Barycentryki zawsze w `v0`/`v1`, niezależnie od ADDR. MEASURED na LN: 11 różnych układów VGPR w PS nagrania `ln`, w tym `LinearCenter` + `Ancillary` i `PerspCenter` + `Pos*` + `FrontFace` | **usunięte** (interpreter dostaje `Wave`; układ podaje `Launch`) |
| 13 | `recompile.rs` `tg_size_sgpr` (komentarz) | Zawartość słowa `TG_SIZE`: Mesa rozpakowuje [5:0] i [11:6] tylko przy `ORDERED_APPEND` = 0 w `DISPATCH_INITIATOR` | **otwarte**: `Launch` nazywa tylko miejsce (`TgSize`) |

Liczba: 13. Poprawione: 1–5, 7, 9–11 (9). Zmienione: 6. Usunięte: 8, 12. Otwarte: 13.

Gier w przeglądanym kodzie nie ma poza komentarzami: świadkowie LN w `ComputeLaunch` (kernel
histogramu) i Tempest. Reguły zależnej od gry nie ma.

## Review koordynatora (2026-10-18)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| K1 | `launch.rs` `DrawState::launch` | `VS_EN = VS_STAGE_COPY_SHADER` przyjmowane jak zwykły VS | **poprawione**: `CopyShader` (`98aae3b`) |
| K2 | `launch.rs` `vertex` | `OC_LDS_EN` na VS ignorowane | **poprawione**: `OffchipLds` (`95ddece`) |
| K3 | `launch.rs` `pixel` | Bity ENA/ADDR powyżej 16 grup ignorowane | **poprawione**: `PsInputReserved` (`0b27f4e`) |
| K4 | `launch.rs` `DrawState::launch` | Brak `VGT_PRIMITIVEID_EN` odrzucał cały start VS z `v2` | **poprawione**: `v2` = `PrimitiveIdOrInstanceStep1` w `Launch::ambiguous`, bez zgadywania wartości po `CLEAR_STATE`; notatka w `op-bmr.13` (`0fee4b3`) |
| K5 | `state.rs` (port 3) | `user_data` po cichu obcinane do 16 słów | **poprawione**: `Missing::UserData`, test `user_sgpr_beyond_the_user_data_registers` (`e5ba2f1`) |
| K6 | `tests/launch.rs` `llvm_programs` | Sprawdzane tylko wartości oznaczone; `outside` tylko drukowane | **poprawione**: pełna lista `user_sgprs`/`sgprs`/`vgprs` z dyrektyw LLVM, przydział z bloków LLVM, asercja 8 poza przydziałem (`91d7f47`) |
| K7 | `tests/launch.rs` | Wymiary grupy stałe (64, 1, 1), nie sprawdzane | **poprawione**: z `reqd_work_group_size` korpusu, asercja `group.threads` (`41ebb41`, `91d7f47`) |
| K8 | `launch_corpus.py` | Wyrażenie dla ID wątków miało wariant bez znacznika | **poprawione**: tylko formy ze znacznikiem, dokładnie jedno trafienie (`41ebb41`) |
| K9 | kolejność PS i VS | Bez niezależnej wyroczni | **poprawione**: 16 PS ze scratch (offset zaraz po argumentach SGPR, MEASURED); miejsce maski prymitywu i cały układ VS oznaczone ASSUMED tu, w nagłówku testu i w dokumentacji modułu (`41ebb41`, `91d7f47`, `44d7abe`) |
| K10 | nagłówek `tests/launch.rs` | Nie mówił, że słowa Mesy sprawdzają kodowanie, nie mapę | **poprawione** (`91d7f47`) |
| K11 | `PsUnwritten` | Brak źródła | **poprawione**: radv `radv_nir_lower_opt_fs_frag_pos.c`, radeonsi `si_shader.c` (`44d7abe`) |

## Testy (MEASURED)

`cargo test`: 45 testów i 2 ignorowane. `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check` i `cargo doc` (`-D warnings`) są czyste. `opgpu-surface` (zależy od `opgpu-drawstate`):
testy i clippy czyste.

- `tests/launch.rs`:
  - słowa Mesy dla CS, VS i PS;
  - nazwane błędy;
  - 312 programów LLVM (CS, PS, PSS).
- `tests/from_unemups4.rs`:
  - `draw_state_launch`: `DrawState::launch` na fixturze, niejednoznaczne `v2` bez
    `VGT_PRIMITIVEID_EN`, `Missing` dla niezapisanego `SPI_PS_INPUT_ENA`, `DomainShader`,
    `CopyShader`, `Inactive`;
  - `user_sgpr_beyond_the_user_data_registers`: `Missing::UserData`.
- `tests/mesa.rs`: 142 rejestry, 35 słów `CASE`.
- `tests/captures.rs` (`#[ignore]`): spis układów startu dla każdego rysowania.
  - Celeste: 5 układów, bez błędów.
  - LN: 28 układów na nagranie; jedyny błąd to `CopyShader` dla VS.

Odtworzenie:

- `LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/launch_corpus.py` (około 10 s);
- `MESA=~/src/orbis-ports/mesa-ps4 MESA_BUILD=build-orbis oracle/build.sh`;
- `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test captures -- --ignored --nocapture`.

## Otwarte

1. **Wartość `VGT_PRIMITIVEID_EN` po `CLEAR_STATE`.** LN jej nie pisze, więc `v2` jego VS jest
   nieznane: `PrimID` albo `InstanceID / StepRate1` (teraz `Launch::ambiguous`). Tabela cieni
   Mesy dla GFX9 ma 0 (READ, `ac_shadowed_regs.c`), ale dla GFX7 to nie jest dowód. Rozstrzyga
   obraz stanu po `CLEAR_STATE` z PS4 (`op-bmr.13`, notatka dopisana).
2. **`VGT_INSTANCE_STEP_RATE_0/1`:** `v1` i `v2` VS to ID instancji podzielone przez krok. Rejestrów
   kroku tu nie dekoduję. Zachowanie przy kroku 0 (wartość Mesy w tabeli cieni GFX9) do
   sprawdzenia na konsoli.
3. **Zawartość `TG_SIZE`** (ustalenie 13) i jego miejsce bez LLVM: zrzut na konsoli kernela z
   `TG_SIZE_EN`.
4. **LS, HS, ES, GS, VS jako domain shader lub GS copy shader, `OC_LDS_EN`:** nazwany błąd, dopóki port 8 nie potrzebuje tych
   etapów (ES/GS odłożone w projekcie).
5. **`SPI_PS_INPUT_ENA` bez żadnej grupy PERSP/LINEAR:** sprzęt wymaga co najmniej jednej
   (ASSUMED, wiedza o Mesie, nie czytana w tej sesji). Tu nie jest to sprawdzane.
