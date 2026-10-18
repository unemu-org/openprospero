# Port z unemups4: stan rysowania z rejestrów (`graphics/drawstate`)

Trzeci fragment portu runtime GPU (`op-bmr.7`, ADR-008). Data: 2026-10-17. Gałąź `port/drawstate`
od `4756668`. Crate `opgpu-drawstate` w `graphics/drawstate` (Rust, BSD-2-Clause, bez `unsafe`).
Jedyna zależność to `opgpu-pm4`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, wyrocznia Mesy, przechwycenia);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek.

## Wynik w skrócie

**Stan rysowania przeniesiony: 1738 linii biblioteki pisanej ręcznie (bez testów) plus 5272 linie
generowane z gfx7.json; 22 ustalenia przeglądu (14 poprawionych, 8 usuniętych).**

**Przechwycenia: 71 329 rysowań, 0 kompletnych, 71 329 niekompletnych** (MEASURED):

- 71 317 z nich brakuje wyłącznie rejestrów, których nagranie nigdy nie zapisuje, czyli wartości
  clear-state;
- najczęstsze braki:
  - `PA_SC_WINDOW_OFFSET`: wszystkie rysowania;
  - `VGT_MULTI_PRIM_IB_RESET_EN`: 59 145 rysowań indeksowanych;
  - `PA_SC_WINDOW_SCISSOR_*`, `PA_SC_GENERIC_SCISSOR_*`: 2456 rysowań Celeste.

Co robi crate:

- **`DrawState` z `ShadowRegs` i pakietu rysowania.** Snapshot zawiera:
  - etapy shaderów jako VA programu z `RSRC1/2` i słowami user SGPR (LS, HS, ES, GS, VS, PS według
    `VGT_SHADER_STAGES_EN`);
  - viewport 0, cztery scissory i offset okna, rasteryzację;
  - głębię i stencil z celem DB, blend;
  - do 8 celów kolorów;
  - interfejs VS/PS (`SPI_*`).
  Wartości zostają słowami rejestrów z typowanymi akcesorami. Tłumaczenia na API hosta nie ma.
- **Brakujący rejestr jest jawny.** `DrawState::missing` wymienia rejestry i wartości pakietów,
  których rysowanie potrzebuje, a których cień nie ma. W snapshocie czytają się jako 0. Nie ma
  ukrytych wartości domyślnych.
- **`DrawState::unknown`** wymienia pola z wartością spoza enuma gfx7.json. W przechwyceniach: 0.
- **Rejestry, pola i enumy są generowane z Mesa gfx7.json** (`gen/gen_regs.py`), nie przepisywane
  ręcznie:
  - katalog 1330 rejestrów SH, kontekstu i uconfig;
  - 80 typów rejestrów, 60 enumów.
- **Deskryptory V#, T#, S#** dekodowane są czysto bitowo. Odczyt pamięci idzie tylko przez
  `opgpu_pm4::Memory`.
- **Wyrocznia Mesy** (`oracle/mesa_fields.c`, MEASURED) sprawdza 1574 linie:
  - 136 adresów rejestrów;
  - każdą maskę pola i każdą wartość enuma względem makr `R_`/`S_`/`V_` z `amdgfxregs.h`;
  - 28 słów zbudowanych makrami tak, jak robią to radeonsi/radv.

## Pochodzenie i licencja

- **Źródło portu:** unemups4 w commicie `677473512722cbbd675858418a4ca0a111344197`. Pliki ostatnio
  zmienione w `a6371af`, bez niezatwierdzonych zmian w `crates/gnm/src`.
  - `crates/gnm/src/pm4/opcodes.rs`: katalog rejestrów (`sh_reg`, `context_reg`, `uconfig`,
    `vgt_stages`, `pgm_rsrc`, `di_pt`, pomocnicze `*_itemsize`; l. 63–480);
  - `crates/gnm/src/derive.rs` (2824 l.);
  - `crates/gnm/src/state.rs`: `derive_bound_shaders`, `gcn_ref_from_regs`, `geometry_pipeline`,
    `es_ref_from_regs`, `gs_ref_from_regs`, `pgm_high_dword` (l. 686–1135);
  - `crates/gnm/src/vbuf.rs`: `decode_v_sharp`, `decode_t_sharp`, `decode_s_sharp`, `UserData`
    (l. 195–1100);
  - `crates/gnm/src/shader/sb.rs`: `pgm_addr`.
- **Co przeszło z unemups4:**
  - zakres stanu (które rejestry składają się na rysowanie);
  - arytmetyka:
    - pitch i wysokość CB/DB z `TILE_MAX`;
    - zakres warstw `*_VIEW` z inkluzywnym `SLICE_MAX`;
    - viewport `offset ∓ scale` i znak wysokości jako odbicie Y;
    - zakres Z;
    - VGPR i SGPR z `RSRC1`;
    - wskaźnik z pary user SGPR, młodsze słowo pierwsze;
    - dekod V#, T# i S#;
  - kontrola spójności `DB_DEPTH_SLICE` z `DB_DEPTH_SIZE` (teraz raportowana, nie odrzucająca);
  - reguła `CB_COLOR_CONTROL.MODE ≠ CB_NORMAL` ⇒ brak zapisu koloru;
  - testy (`tests/from_unemups4.rs`, 26), z wartościami zmierzonymi na konsoli (Little Nightmares
    `DB_*`, pitche Celeste).
- **Co jest nowe, z Mesy:**
  - generator katalogu, pól i enumów z `src/amd/registers/gfx7.json`;
  - wyrocznia z `amdgfxregs.h`;
  - pozostałe etapy (LS, HS), cele MRT1–7, scissory okna, ogólny i viewportu;
  - lista braków i nieznanych wartości;
  - śledzenie stanu pakietów (`INDEX_TYPE`, `INDEX_BASE`, `NUM_INSTANCES`, `SET_BASE`);
  - reguła „cel z maską, ale `INFO.FORMAT = COLOR_INVALID` nie istnieje” (radeonsi
    `si_emit_framebuffer_state` pisze `COLOR_INVALID` dla pustego slotu, READ).
- **Licencja:** właściciel, jedyny autor unemups4, licencjonuje ten kod na BSD-2-Clause przez ten
  port; decyzję zapisuje koordynator.
- **Mesa:**
  - kodu nie kopiowałem;
  - `src/regs.rs` i `oracle/fields.inc` to fakty (nazwy, adresy, pozycje bitów, wartości enumów)
    wygenerowane z gfx7.json (MIT), z nagłówkiem z commitem Mesy `fbae286fd75`;
  - wyrocznia kompiluje się z `amdgfxregs.h` w checkoutcie (`oracle/build.sh`, `MESA=…`,
    `MESA_BUILD=build-orbis`).

## Źródła prawdy

| Fakt | Źródło |
|---|---|
| Adresy, pola, enumy GFX7 | Mesa `src/amd/registers/gfx7.json` (generator) |
| To samo, druga ścieżka | `build-orbis/src/amd/common/amdgfxregs.h` (`R_`, `S_`, `V_`), wyrocznia |
| Kodowanie `TILE_MAX` CB/DB, `SLICE_TILE_MAX` | Mesa `ac_descriptors.c` (READ, za unemups4); testy Mesy w `tests/mesa.rs` |
| Viewport `offset ± scale`, włączniki `PA_CL_VTE_CNTL` | Mesa `ac_guardband.c`, gfx7.json `PA_CL_VTE_CNTL` |
| Adres programu = `(PGM_HI.MEM_BASE:PGM_LO) << 8` | gfx7.json (`SPI_SHADER_PGM_HI_*` → typ z polem `MEM_BASE` [7:0]) |
| Rozmiar VGPR/SGPR | radeonsi `S_00B128_VGPRS((n-1)/4)`, `SGPRS((n-1)/8)` (przypadek w wyroczni) |
| Pusty slot CB | radeonsi `si_emit_framebuffer_state` (`COLOR_INVALID`) |

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `derive.rs` dok. modułu i komentarze pól | Układy bitów cytowane z **gfx6.json**, a Liverpool to GFX7 | **poprawione**: wszystko z gfx7.json. Wyrocznia potwierdza każdą maskę. 11 pól ma w `amdgfxregs.h` szersze makro (wspólne dla generacji). gfx6/7/8.json mają tam szerokość GFX7, szersze są gfx9/10 (MEASURED): scissory okna, ogólny i viewportu `*_X`/`BR_Y`, `CB_COLOR0_VIEW.SLICE_START`, `SQ_IMG_RSRC_WORD4.PITCH` |
| 2 | `opcodes.rs` `sh_reg`, `context_reg`, `uconfig` (l. 63–420) | Około 60 stałych przepisanych ręcznie, każda przypięta osobnym testem | **poprawione**: katalog generowany (1330 rejestrów) z polami i enumami; rodziny (`CB_COLORn_*`, `CB_BLENDn`, `SPI_PS_INPUT_CNTL_n`, `USER_DATA_*_n`) sprawdzone z nazwami katalogu |
| 3 | `derive_viewport` | Ignoruje włączniki X/Y w `PA_CL_VTE_CNTL` (uwzględnia tylko Z) | **poprawione**: `Viewport::rect` stosuje wszystkie cztery |
| 4 | `derive_depth_range` | Dla przestrzeni GL (`DX_CLIP_SPACE_DEF = 0`) zwraca tożsamość, a wynik obcina do [0, 1] pod walidację Vulkana: polityka API hosta w dekodzie rejestrów | **poprawione**: `depth_range()` zwraca transformację sprzętu dla obu przestrzeni; obcinanie należy do backendu |
| 5 | `derive_scissor` | Tylko screen scissor, współrzędne rozszerzane ze znakiem 16 bit (w gfx7.json bez znaku). Brak okna, ogólnego i viewportu oraz `PA_SC_WINDOW_OFFSET` | **poprawione**: cztery prostokąty bez znaku według gfx7.json + offset okna (ze znakiem, ASSUMED) + `Rect::intersect` |
| 6 | `derive_target` | Tylko MRT0 (`CB_COLOR0_*`, `CB_BLEND0`) | **poprawione**: 8 celów z `CB_TARGET_MASK` i `INFO.FORMAT` |
| 7 | `derive_target`, `offscreen_content_extent`, `lookup_display_buffer`, `render_targets.array_total` | Wybór videoout/offscreen, rozmiar treści z viewportu, liczba warstw z rejestru T# konsumenta: polityka HLE i backendu | **usunięte** |
| 8 | `color_format`, `color_fmt`/`color_num`/`color_swap` | Mapowanie na formaty hosta z białą listą „trójek, które programuje korpus”; 8888 ignoruje `NUMBER_TYPE` (SRGB jako UNORM) | **usunięte**: surowe `FORMAT`/`NUMBER_TYPE`/`COMP_SWAP` z nazwami enumów; mapowanie należy do backendu |
| 9 | `derive_blend`, `derive_depth` | Niezapisane `CB_TARGET_MASK` = wszystko włączone, niezapisane `CB_COLOR_CONTROL` = tryb normalny, pozostałe niezapisane = 0, po cichu | **poprawione**: brak trafia do `missing` |
| 10 | `derive_depth_surface` | `DB_Z_READ_BASE` zastępuje brakujący albo zerowy `WRITE_BASE` (obserwacja z gier). Rozmiar treści brany z screen scissora. Niezgodny `DB_DEPTH_SLICE` wyrzuca powierzchnię. `Z_24` odrzucany, bo brak formatu hosta | **poprawione**: `DepthTarget` trzyma oba adresy i surowe rejestry; `size_consistent()` raportuje niezgodność; format surowy |
| 11 | `derive_topology` | Rozróżnia tylko `RECTLIST`/`TRISTRIP`, reszta → lista trójkątów (przybliżenie dla backendu) | **usunięte**: surowe `PRIM_TYPE` |
| 12 | `shader_hash`, `derive_pipeline`, `ShaderRef`, `PsInputMap`, `VsMiscMap`, `VolumeBindings` | Klucze potoku i rekompilatora | **usunięte** (backend i warstwa shaderów) |
| 13 | `shader/sb.rs` `pgm_addr` | Całe `PGM_HI` przesuwane o 40 bitów; adresem jest tylko `MEM_BASE` [7:0] | **poprawione**: `program_addr` maskuje (test) |
| 14 | `state.rs` `derive_bound_shaders` (+ `es_/gs_ref_from_regs`) | Tylko VS/PS (ES/GS osobno, brak HS/LS); osadzone shadery HLE mają pierwszeństwo przed rejestrami | **poprawione**: aktywne etapy z `VGT_SHADER_STAGES_EN`, wszystkie sześć. Ścieżka HLE usunięta |
| 15 | `gcn_ref_from_regs` | `RSRC1/2` brakujące = 0; niezapisany `SPI_PS_INPUT_CNTL_n` = tożsamość; niezapisany `SPI_VS_OUT_CONFIG` = 32 eksporty | **poprawione**: braki w `missing`; wymagane tylko `NUM_INTERP` wejść |
| 16 | `gcn_ref_from_regs` (`fetch_addr`) | Para user SGPR `s[0:1]` VS/ES traktowana jako wskaźnik fetch shadera (konwencja GNM) już w dekodzie rejestrów | **usunięte** stąd: user data surowe + `Shader::user_pointer(slot)`; konwencja ABI należy do warstwy shaderów |
| 17 | `vbuf.rs` `UserData::from_regs` | Czyta zawsze 16 slotów, brakujące = 0 | **poprawione**: `RSRC2.USER_SGPR` słów, braki w `missing` |
| 18 | `vbuf.rs` `decode_t_sharp` | `PITCH` surowe 0 traktowane jako „nieznany” (`0`), żeby zadziałała heurystyka `align(width, 64)` | **poprawione**: `pitch() = PITCH + 1` zawsze (test na słowie Celeste `0xf3e000` → 1952) |
| 19 | `vbuf.rs` `GpuVaAperture`, `NON_CACHED_APERTURE` | Bit 46 adresu (widok non-cached) zwijany w dekodzie V#/T#; to tłumaczenie adresu (S11: tablica MAP) | **usunięte**: `base()` zwraca 48-bitowy VA z deskryptora |
| 20 | `vbuf.rs` `decode_s_sharp`, `clamp_mode` | Tryby adresowania mapowane na Vulkan ze stratą (border → edge) | **usunięte**: surowe pola i enumy |
| 21 | `vbuf.rs` `BufferDesc::is_null`, `byte_span`, `is_esgs/gsvs_ring_view`, `unmodelled_address_term` | Polityka executora | **usunięte** |
| 22 | `state.rs` `geometry_pipeline`, `gs_ref_from_regs` | Rejestry GS (`VGT_GS_*`, pierścienie) brakujące = 0 | **poprawione**: wymagane, gdy `GS_EN`; braki w `missing` |

Liczba: 22 ustalenia; poprawione 1–6, 9, 10, 13–15, 17, 18, 22 (14); usunięte 7, 8, 11, 12, 16, 19–21
(8).

### Nowe reguły (nie z unemups4)

- **Pusty slot CB:**
  - slot z bitami w `CB_TARGET_MASK`, ale `INFO.FORMAT = COLOR_INVALID`, nie jest celem;
  - Celeste: `CB_TARGET_MASK` włącza cele 1–3, ale ich `INFO` jest `COLOR_INVALID`, a
    `BASE/PITCH/…` nigdy nie są zapisane (MEASURED);
  - zgodne z radeonsi (READ).
- **Pusty PS (ASSUMED):**
  - PS pod adresem 0 to pusty pixel shader GNM. Jego rejestry wejścia i wyjścia nie są wymagane
    (pole `null_ps`);
  - LN: 4188 rysowań tylko z głębią, `CB_COLOR_CONTROL.MODE = CB_DISABLE`, `PGM_LO_PS = 0`,
    `SPI_PS_*` po `CLEAR_STATE` niezapisane (MEASURED);
  - otwarte: czy SPI w ogóle uruchamia wtedy fale PS.
- **Stałe blendu** (`CB_BLEND_RED…ALPHA`) są wymagane tylko wtedy, gdy któryś włączony blend używa
  współczynnika `*CONSTANT*`.
- **Enumy-maski:** gfx7.json używa enumów także dla masek bitów (`EXCP_EN`, `FLOAT_MODE`). Pole,
  którego wpisy są rozłącznymi maskami, sprawdzane jest jako maska.

## Drugi przegląd (koordynator, `81bb471`)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| S-1 | `gen/gen_regs.py` → `src/regs.rs`, `oracle/fields.inc`, `tests/data/mesa_fields.txt` | Pliki pochodzą z bazy rejestrów Mesy `gfx7.json`. Własny generator Mesy dla tej bazy (`src/amd/registers/makeregheader.py`, `COPYRIGHT`) stempluje każdy nagłówek pochodny: „Copyright 2015-2019 Advanced Micro Devices, Inc. / SPDX-License-Identifier: MIT”. Nasze pliki pochodne nie miały tej noty | **poprawione**: generator wypisuje pod naszym nagłówkiem BSD blok mówiący, że dane rejestrów pochodzą z Mesa gfx7.json, z notą AMD, SPDX MIT i pełnym tekstem zgody MIT, jak w tablicy tilingu. Blok trafia do `src/regs.rs` (`//`) i `oracle/fields.inc` (`/* */`), a przez `gen_regs.py --notice` do `tests/data/mesa_fields.txt` (`#`). Ponowne generowanie daje identyczne bajty (MEASURED, `cmp` po drugim `oracle/build.sh`) |

## API

- `Tracker::step(&Item) -> Result<Option<DrawState>, RegError>`: stosuje rejestry i stan pakietów,
  a dla pakietu rysowania zwraca `DrawState`.
- `derive(&ShadowRegs, &PacketState, DrawPacket) -> DrawState` daje snapshot:
  - `draw`: rodzaj, liczba, instancje, typ indeksu, adresy;
  - `stages_en`, `shaders`;
  - `primitive_type`, `index_offset`, `restart_index`, `geometry`;
  - `viewport` (`rect()`, `depth_range()`), `scissors`, `raster`;
  - `depth` (z `target: Option<DepthTarget>`), `blend`, `targets`, `io`, `null_ps`;
  - `missing`, `unknown`, `is_complete()`.
- `regs` (generowane):
  - `reg::*` (indeks dword), `CATALOG`, `fields::<typ>::<POLE>`, `enums::<enum>::*`;
  - `FIELDS_BY_INDEX`, `DECODED_TYPES`.
- `catalog::{name, index, fields}`, rodziny `cb_color`, `cb_blend_control`, `spi_ps_input_cntl`.
- `descriptor::{BufferRsrc, ImageRsrc, Sampler, fetch}`.

## Testy (MEASURED)

`cargo test`: 38 testów i 2 ignorowane. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` i `cargo doc` są czyste.

- `src/*` (9):
  - pola i enumy-maski;
  - katalog i rodziny z nazwami gfx7.json;
  - V#/T#/S# (słowo T# z Celeste);
  - `fetch` przez `Memory`;
  - `Tracker` z pakietami PM4.
- `tests/mesa.rs` (3):
  - 136 adresów, każda maska pola i każda wartość enuma względem `amdgfxregs.h`;
  - 28 słów Mesy zdekodowanych do swoich wejść;
  - akcesory pochodne (1920 × 1088, 6 warstw, 24 VGPR / 16 SGPR / 4 user SGPR) na słowach Mesy.
- `tests/from_unemups4.rs` (26): testy z `derive.rs`, `state.rs` i `opcodes.rs`. Testy o zmienionym
  zachowaniu (zakres Z poza DX, niezgodny `DB_DEPTH_SLICE`, adres programu) sprawdzają nowe
  zachowanie z komentarzem.
- `tests/captures.rs` (2, `#[ignore]`):
  - uruchomienie: `UNEMUPS4=… cargo test --release --test captures -- --ignored --nocapture`;
  - zła ścieżka albo brak zmiennej kończą test błędem (MEASURED: `UNEMUPS4=/nonexistent` → 2
    porażki);
  - jeden `Tracker` na nagranie, pliki w porządku naturalnym (`sub2` przed `sub10`). Porządek
    leksykograficzny dawał 20 fałszywych braków GS w `ln-rings`.

### Przechwycenia (MEASURED)

| Nagranie | Pliki DCB | Rysowania | Kompletne | Tylko braki clear-state | Inne braki |
|---|---|---|---|---|---|
| Celeste, prawdziwa PS4 (`data/celeste-real-dcb`) | 600 | 2456 | 0 | 2456 | 0 |
| Little Nightmares `dumps/ln` | 1520 | 33 134 | 0 | 33 122 | 12 |
| Little Nightmares `dumps/ln-rings` | 1142 | 35 739 | 0 | 35 739 | 0 |
| **Razem** | 3262 | **71 329** | **0** | **71 317** | **12** |

Brakujące rejestry (liczba rysowań bez danego rejestru):

- **Celeste:**
  - `PA_SC_WINDOW_OFFSET`, `PA_SC_WINDOW_SCISSOR_TL/BR`, `PA_SC_GENERIC_SCISSOR_TL/BR`: po 2456;
  - `VGT_MULTI_PRIM_IB_RESET_EN`: 1798 (każde rysowanie indeksowane);
  - żadnego z nich gra nigdy nie zapisuje.
- **LN `ln`:**
  - `PA_SC_WINDOW_OFFSET`: 33 134; `VGT_MULTI_PRIM_IB_RESET_EN`: 25 740 (nigdy nie zapisywane);
  - 12 rysowań z `GS_EN` bez `VGT_GS_*` i pierścieni, w tym 1 bez programów ES/GS. Te rejestry są
    zapisywane gdzie indziej w nagraniu. ASSUMED: `dumps/ln` nie jest ciągłym strumieniem.
- **LN `ln-rings`:** `PA_SC_WINDOW_OFFSET`: 35 739; `VGT_MULTI_PRIM_IB_RESET_EN`: 31 607.
- **Nieznane wartości enumów:** 0 we wszystkich trzech.

Wniosek (ASSUMED): z obrazem clear-state PS4 (bead z PM4) prawie wszystkie rysowania byłyby
kompletne. Gry polegają na domyślnych wartościach CP dla:

- offsetu i scissorów okna;
- ogólnego scissora;
- wyłączonego restartu prymitywów.

## Otwarte

- **Obraz clear-state PS4:** bez niego żadne rysowanie nie jest kompletne. To ten sam bead co w PM4.
- **Pusty PS:** czy GNM z `PGM_LO_PS = 0` faktycznie nie uruchamia PS. Do sprawdzenia na konsoli albo
  w dokumentacji SPI.
- **Znak `PA_SC_WINDOW_OFFSET`** (i16, ASSUMED).
- **Viewporty 1–15 i scissory viewportów 1–15:** nie są czytane. GNM w przechwyceniach używa tylko
  viewportu 0 (ASSUMED, nie liczyłem).
- **Tłumaczenie `ATTRIB.TILE_MODE_INDEX` / `DB_Z_INFO.TILE_MODE_INDEX` na układ `opgpu-tiling`:**
  należy do następnego kroku (powierzchnie). Ten crate podaje tylko indeks.
- **Gdzie GNM trzyma tablice deskryptorów:** konwencja user SGPR (np. `s[0:1]` = fetch shader)
  należy do portu warstwy shaderów.
