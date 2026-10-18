# Port z unemups4: powierzchnie (`graphics/surface`)

Czwarty fragment portu runtime GPU (`op-bmr.7`, ADR-008). Data: 2026-10-17. Gałąź `port/surface`
od `d3459f1`. Crate `opgpu-surface` w `graphics/surface` (Rust, BSD-2-Clause, bez `unsafe`). Zależy
od `opgpu-tiling`, `opgpu-drawstate` i `opgpu-pm4`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, AddrLib, przechwycenia);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek.

## Wynik w skrócie

**Powierzchnie przeniesione: 920 linii biblioteki i 16 ustaleń przeglądu (12 poprawionych, 4
usunięte). Przechwycenia: 259 różnych powierzchni, 259 rozwiązanych, 0 odrzuconych.**

- **Co robi crate.** Cel koloru (`CB_COLOR<n>_*`), płaszczyzny głębi i stencila (`DB_*`) oraz T#
  zamienia na `Resolved`:
  - zakres VA;
  - format w postaci, jaką podaje sprzęt (bez formatu hosta);
  - `opgpu_tiling::Layout` dla każdego poziomu mip;
  - metadane w użyciu (CMASK fast clear, FMASK, HTILE).
  Wszystko inne to `Refusal` z powodem.
- **Łańcuchy mip zgodne z AddrLib co do bajtu** (MEASURED):
  - 1191 łańcuchów, ponad 9000 poziomów;
  - na każdym poziomie zgodne: slot, pitch, wysokość, warstwy, wyrównanie bazy, rozmiar, offset;
  - w tym ponad 1000 poziomów zdegradowanych z 2D do 1D;
  - 92 łańcuchy (128-bit i BC3 na slotach rotated 27/28) odmawia `opgpu-tiling`, bo nie ma tej
    kolejności mikrokafelka; AddrLib je liczy.
  - To zamyka bead `op-bmr.12` (offsety mip i degradacja 2D → 1D). Zamknięcie zostawiam
    koordynatorowi.
- **Deskryptory zbudowane makrami Mesy rozwiązują się do układów AddrLib** (MEASURED):
  - T# dla każdego z 1099 łańcuchów (bez 92 rotated 128-bit);
  - 250 celów koloru i 84 cele głębi.
  Słowa budowane są tak jak w `ac_build_texture_descriptor` / `ac_set_mutable_tex_desc_fields` /
  `ac_init_cb_surface` / `ac_init_ds_surface`, na nagłówku `amdgfxregs.h`.
- **Przechwycenia** (MEASURED, `tests/captures.rs`): wszystkie powiązane cele, głębia, stencil i
  kandydaci T# z user data VS/PS.
  - Celeste: 9 różnych powierzchni; LN `ln`: 133; LN `ln-rings`: 117.
  - Rozwiązane wszystkie, 0 odmów.
  - **0 baz z niezerowym swizzle** potoku i banku (bead `op-bmr.10` zostaje otwarty, ale w tych
    nagraniach nie występuje).
  - 57 par „cel renderowania, później próbkowany jako tekstura” pod tą samą bazą zgadza się co do
    slotu, pitchu i rozmiaru elementu. To niezależny test na prawdziwych danych.

## Pochodzenie i licencja

- **Źródło portu:** unemups4 w commicie `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gnm/src/cache/tile.rs` (`TexelSize`, `Tiling`, `LayerLayout`, `SurfaceLayout`, rozmiary
    kafelkowe);
  - `crates/gnm/src/cache/format.rs`, `cache/mod.rs`;
  - `crates/gnm/src/vbuf.rs` (`TextureDesc::surface_layout`, `macro2d_params`, `layer_layout`);
  - `crates/gnm/src/exec.rs` (`render_target_key`, `texture_surface_layout`).
- **Co przeszło:**
  - zestaw rozmiarów elementów (z poprawkami);
  - element BCn jako blok 4x4 adresowany po blokach;
  - kolejne warstwy jako równy krok;
  - testy (`tests/from_unemups4.rs`, 6), tam gdzie liczby unemups4 różnią się od AddrLib, z
    liczbami AddrLib i komentarzem.
- **Co jest nowe, z AddrLib i Mesy:**
  - łańcuch mip (`src/mip.rs`):
    - `Lib::ComputeMipLevel`, `SiLib::HwlComputeMipLevel`, `ElemLib::AdjustSurfaceInfo`,
      `Lib::PostComputeMipLevel`;
    - `EgBasedLib::ComputeSurfaceMipLevelTileMode`, `CiLib::HwlPostCheckTileIndex`,
      `CiLib::HwlSetupTileInfo` (128 bpp → non-displayable);
    - `EgBasedLib::ComputeSurfaceInfoLinear/MicroTiled/MacroTiled`,
      `SiLib::HwlGetPitchAlignmentLinear`, `HwlGetSizeAdjustmentLinear`,
      `HwlGetSizeAdjustmentMicroTiled`;
    - offsety poziomów jak w `ac_surface.c` `gfx6_compute_level`;
  - tablica elementów (`src/format.rs`) sprawdzona z `ElemLib` przez wyrocznię;
  - kontrola konfiguracji DB względem slotu;
  - płaszczyzna stencila;
  - odmowy.
- **Licencja:** właściciel, jedyny autor unemups4, licencjonuje ten kod na BSD-2-Clause przez ten
  port; decyzję zapisuje koordynator.
- **AddrLib i Mesa:**
  - kodu nie kopiowałem; reguły opisane własnymi słowami z nazwami funkcji;
  - wyrocznia `oracle/mip_dump.cpp` jest nasza (BSD); linkuje AddrLib z checkoutu po ścieżce,
    obiekty dzieli z wyrocznią tilingu (`~/src/orbkit-dev/obj/addrlib`);
  - słowa tablicy kafelków są te same co w `graphics/tiling` (z notą AMD w `src/table.rs` tego
    crate'u);
  - wynik `tests/data/addrlib_mips.txt` to liczby z nagłówkiem z commitem Mesy (`fbae286fd75`).
    Nie zawiera danych z bazy rejestrów: słowa T#/CB/DB to wartości zbudowane makrami, a nie
    fragmenty gfx7.json, więc bez noty MIT (ASSUMED; do potwierdzenia przez koordynatora).

## Źródła prawdy

| Fakt | Źródło |
|---|---|
| Rozmiar i blok elementu dla każdego `IMG_DATA_FORMAT` i `ColorFormat` | AddrLib `ElemLib` przez `AddrComputeSurfaceInfo` z `format` (wyrocznia, linie `F`) |
| Poziom: szerokość `basePitch >> l`, wysokość `>> l`, BCn poziom 0 do 4 px, potem bloki; `pow2Pad` (Mesa: `levels > 1`) lub poziom > 0 → potęgi dwójki | `Lib::ComputeMipLevel`, `SiLib::HwlComputeMipLevel`, `ElemLib::AdjustSurfaceInfo`, `Lib::PostComputeMipLevel`; `ac_surface.c:1782` |
| Degradacja 2D → 1D | `EgBasedLib::ComputeSurfaceMipLevelTileMode`; nowy slot: `CiLib::HwlPostCheckTileIndex`; 128 bpp nie jest display: `CiLib::HwlSetupTileInfo` |
| Wyrównania i dopełnienia | `EgBasedLib::ComputeSurfaceAlignments*`, `SiLib::HwlGet*` |
| Offsety poziomów, wszystkie warstwy poziomu razem | Mesa `ac_surface.c` `gfx6_compute_level` |
| Baza T# = poziom 0; `TILING_INDEX` = slot `BASE_LEVEL`; `PITCH` w pikselach; `DEPTH` = `last_layer` (tablice, cube) albo `depth - 1` (3D) | Mesa `ac_descriptors.c` (`ac_set_mutable_tex_desc_fields`, l. 656, 794; `ac_tile_mode_index`), radeonsi `si_state.c:3705`, radv `radv_image_view.c:162` |
| DB na GFX7 adresuje według `DB_DEPTH_INFO` + `TILE_SPLIT`; `DB_Z_INFO.TILE_MODE_INDEX` Mesa zostawia 0 | `ac_descriptors.c` `ac_init_ds_surface`, gałąź `gfx_level >= GFX7` |

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `cache/tile.rs` `TexelSize::from_dfmt` | Cytuje gfx6.json. Brak `4_4`, `6_5_5`, `GB_GR`/`BG_RG` (wtedy „brak formatu”) | **poprawione**: pełna tablica, każda pozycja sprawdzona z `ElemLib` (52 formaty). `32_32_32`, 1-bitowe i `32_AS_*` to jawne odmowy |
| 2 | `vbuf.rs` `surface_layout`: `TexelSize::from_dfmt(..).unwrap_or(Bpp32)` | Nieznany format po cichu staje się 32-bitowym | **poprawione**: `Refusal::Format` |
| 3 | `vbuf.rs` l. 966 („the subset does not use mips”), `LayerLayout::Volume` | Brak mipów: `BASE_LEVEL`/`LAST_LEVEL` pomijane, głębokość wolumenu stała. Tekstura z mipami miała zły zakres i nie miała poziomów | **poprawione**: pełny łańcuch AddrLib (wolumen połowiony na poziom, warstwy dopełnione) |
| 4 | `cache/tile.rs` `thin1d_tiled_size` | Rozmiar warstwy 1D = całe mikrokafelki. AddrLib dopełnia pitch, aż warstwa jest wielokrotnością 256 B (`HwlGetSizeAdjustmentMicroTiled`): 8x8 8-bit to 256 B, nie 64 | **poprawione** (test `a_volume_strides_its_slices_exactly_as_an_array_does`) |
| 5 | `ps4_core::tiling::linear_aligned_pitch*`, testy `linear_aligned_*` | Heurystyki pitchu linear aligned (`align(width, 64)`, „pitch z deskryptora wygrywa”, pitch 0 → heurystyka) | **poprawione**: reguły AddrLib (wyrównanie `max(8, 64/bajty)`, warstwa wielokrotnością `max(64, 256/bajty)` tekseli). Pitch T#/CB różny od reguł to `Refusal::Pitch` |
| 6 | `vbuf.rs` `macro2d_params(..).map_or(Tiling::Thin1d, ..)`, `macro2d_pitch_or` | Brak parametrów makro → po cichu 1D; brak pitchu → `align(width, szer. makro)` | **poprawione**: odmowa z `opgpu-tiling` albo `Refusal::Pitch` |
| 7 | `ps4_core::tiling::macro2d_surface_params` (`base`), `Tiling::Macro2d` | Swizzle potoku/banku w bitach bazy przyjmowany jako zero | **poprawione**: baza niewyrównana do `baseAlign` poziomu 0 to `Refusal::BaseSwizzle`. W przechwyceniach: 0 |
| 8 | `cache/tile.rs` `Compression::Off` (jedyny wariant) | CMASK, FMASK i HTILE pomijane | **poprawione**: `Metadata` (fast clear, FMASK, HTILE) przy każdej powierzchni. Nie odmawiam: układ jest określony, ale bajty mogą nie być pełną treścią |
| 9 | `derive.rs` `derive_depth_surface` | Kafelkowanie DB z `DB_Z_INFO.TILE_MODE_INDEX`, a `DB_DEPTH_INFO` i `TILE_SPLIT` pomijane. Mesa na GFX7 programuje tylko te dwa (READ) | **poprawione**: slot z `TILE_MODE_INDEX` użyty tylko wtedy, gdy `ARRAY_MODE`, `PIPE_CONFIG`, `BANK_WIDTH/HEIGHT`, `MACRO_TILE_ASPECT`, `NUM_BANKS` i `TILE_SPLIT` się zgadzają; inaczej `Refusal::TileConfig(pole)` |
| 10 | — (brak w unemups4) | Płaszczyzna stencila nie istniała | **poprawione**: `stencil_plane` (`DB_STENCIL_INFO`, `DB_STENCIL_WRITE_BASE`, ta sama kontrola) |
| 11 | `cache/tile.rs`, `derive.rs` | MSAA niewykrywane (`CB_COLOR_ATTRIB.NUM_SAMPLES`, `DB_Z_INFO.NUM_SAMPLES`, typy T# `2D_MSAA*`) | **poprawione**: `Refusal::Multisample` / `ImageType` |
| 12 | `vbuf.rs` `layer_layout().unwrap_or(LayerLayout::Single)` | Błąd kształtu warstw → po cichu jedna warstwa | **poprawione**: kształt z `TYPE` i `DEPTH` (tablica, cube, wolumen) |
| 13 | `exec.rs` `render_target_key` (`Tiling::LinearGeneral`, `pitch: 0`) | Cel renderowania traktowany jako liniowy w pamięci gościa (polityka hosta: cel żyje na hoście) | **usunięte** z warstwy powierzchni; układ gościa celu jest teraz rozwiązany, a decyzja należy do backendu |
| 14 | `cache/tile.rs` `LayerLayout::Cube` (`host_layers = 8 * n`) | Układ warstw hosta dla `face_id = slice * 8 + face` | **usunięte** (host). Gość przechowuje 6 ścian na cube; od poziomu 1 AddrLib dopełnia warstwy do 8 |
| 15 | `cache/format.rs` `sampled_texture_format`, `component_swizzle` | Mapowanie na formaty i swizzle hosta | **usunięte** (backend); format zostaje jako wartości enumów gfx7 z nazwami |
| 16 | `cache/mod.rs` (cache zasobów, brudne zakresy, import zero-copy) | Polityka backendu | **usunięte** |

Liczba: 16 ustaleń; poprawione 1–12 (12); usunięte 13–16 (4).

### Ustalenia z AddrLib i Mesy (nowe reguły w kodzie)

- **Degradacja przy 128 bpp:** poziom zdegradowany ze slotu display (10) przy elemencie 128-bit
  trafia na slot 1D *thin* (13), nie display (9). AddrLib wymusza non-displayable dla 128 bpp
  (MEASURED: wyrocznia; pierwsza wersja dawała 278 rozbieżności, wszystkie tego rodzaju).
- **`pow2Pad` obejmuje poziom 0:** Mesa ustawia go dla każdej powierzchni z mipami, a T# niesie bit
  `POW2_PAD`. Poziom 0 takiej powierzchni jest dopełniony do potęg dwójki (1920 → 2048).
- **`TILING_INDEX` należy do `BASE_LEVEL`** (Mesa `ac_tile_mode_index(first_level)`). Przy
  `BASE_LEVEL > 0` i slocie 1D poziom 0 mógł być 2D, a jego slot nie jest podany: odmowa
  `BaseLevelTiling` (ASSUMED: GNM postępuje jak Mesa).
- **Liczba warstw z `DEPTH`:** to `last_layer` dla tablic i cube oraz `depth - 1` dla 3D (radeonsi,
  radv). Łańcuch liczy wszystkie warstwy od 0. Widok (`BASE_ARRAY..LAST_ARRAY`) jest podany osobno.
- **DB:** GNM programuje `DB_DEPTH_INFO = 0x1d0c41`, Mesa dla tej samej powierzchni (2048×1152,
  slot 0) `0x1d0c40` (MEASURED). Różnica to `ADDR5_SWIZZLE_MASK`, którego kontrola nie porównuje.

## Drugi przegląd (koordynator, `b2a1396`)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| S-1 | `tests/captures.rs` l. 95, `Report::by_base` | `cargo clippy --all-targets -- -D warnings` nie przechodził (`clippy::type_complexity`: `BTreeMap<u64, BTreeSet<(&str, u8, u32, u32, u32)>>`). Raport mówił „czysto”, bo clippy uruchomiłem przed dopisaniem porównania aliasów cel/tekstura i nie powtórzyłem go po tej zmianie | **poprawione**: struktura `LevelZero` (rodzaj, slot, pitch, wysokość, bajty elementu) z metodą `addressing()`, bez `allow`. Po poprawce, dokładnie `cargo clippy --all-targets -- -D warnings`: 0 ostrzeżeń; testy i oba testy przechwyceń bez zmian w wynikach (MEASURED) |

## API

- `resolve::{color_target, depth_plane, stencil_plane, image}(&Tables, …) -> Result<Resolved,
  Refusal>`.
- `Resolved`:
  - `source`, `base`, `bytes`, `range()`;
  - `format`: `kind`, `data_format`, `num_format`, `element`, nazwy z gfx7.json;
  - `levels`: `Level { tile_index, pitch, height, slices, base_align, size, offset, layout }`;
  - `view_levels`, `view_slices`, `metadata`.
- `Refusal`: `Format`, `Multisample`, `BaseSwizzle`, `NoBase`, `Mip(Tiling | NoDegradeSlot |
  UnsupportedBlock)`, `TileConfig(pole)`, `Pitch`, `BaseLevelTiling`, `ImageType`; `reason()` do
  zliczeń.
- `mip::chain(&Tables, &ChainInput) -> Vec<Level>`, `format::{image_element, color_element,
  depth_element, stencil_element}`.

## Testy (MEASURED)

`cargo test`: 11 testów i 2 ignorowane. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` i `cargo doc` są czyste.

- `tests/addrlib_mips.rs`:
  - każdy poziom 1191 łańcuchów AddrLib, czyli 9 slotów (linear aligned, 1D/2D display, thin,
    rotated, 2 sloty głębi) × 8–128 bpp i BC1/BC3 × 7 rozmiarów × tablica 1/3, cube, wolumen;
  - rozmiary elementów 52 formatów.
- `tests/mesa_descriptors.rs`:
  - T# każdego łańcucha (1099) rozwiązany poziom po poziomie;
  - 250 celów koloru i 84 cele głębi (`DB_DEPTH_INFO` jak w Mesie);
  - zepsuty `BANK_WIDTH` w `DB_DEPTH_INFO` daje `TileConfig("BANK_WIDTH")`.
- `tests/from_unemups4.rs` (6): rozmiar celu 1920×1088 (8 355 840 B i 16 711 680 B), rozmiary
  elementów, BCn po blokach, wolumen jak tablica, pitch linear aligned, T# atlasu Celeste.
- `tests/captures.rs` (2, `#[ignore]`):
  - uruchomienie: `UNEMUPS4=… cargo test --release --test captures -- --ignored --nocapture`;
  - brak zmiennej albo zła ścieżka kończą test błędem;
  - `SURFACE_SHAPES=1` wypisuje rozkład slotów, formatów i poziomów.

Odtworzenie danych AddrLib: `MESA=~/src/orbis-ports/mesa-ps4 MESA_BUILD=build-orbis
graphics/surface/oracle/build.sh`.

### Przechwycenia (MEASURED)

| Nagranie | Rysowania | Kolor (różne) | Głębia | Stencil | Tekstury (różne kandydatki) | Rozwiązane | Odmowy |
|---|---|---|---|---|---|---|---|
| Celeste | 2456 | 2 | 2 | 2 | 3 | 9 | 0 |
| LN `ln` | 33 134 | 56 | 1 | 1 | 75 | 133 | 0 |
| LN `ln-rings` | 35 739 | 65 | 3 | 1 | 48 | 117 | 0 |
| **Razem** | | | | | | **259** | **0** |

Co pokazują przechwycenia:

- **Sloty:**
  - cele: 14 (2D thin), 10 (2D display, Celeste), 13 (1D);
  - głębia i stencil: slot 0 z HTILE;
  - tekstury: 13, 14, 8 (linear), 0 (głębia próbkowana jako `16`/`32`).
- **Formaty:** BC1/BC3/BC5 SRGB/UNORM, `10_11_11`, `16_16_16_16` FLOAT, 64- i 32-warstwowe tablice.
- **Mipy:** łańcuchy do 12 poziomów; w łańcuchach `16` FLOAT na slocie 14 najmniejsze poziomy
  degradują do 1D (do 5 poziomów w łańcuchu 9-poziomowym).
- **Metadane:** 14 celów koloru z fast clear (CMASK), liczone osobno w każdym nagraniu.
- **T# w user data:** rozpoznanie jest heurystyczne (8 słów, `TYPE` 8–15, baza ≠ 0), bo bez
  metadanych shadera nie wiadomo, które sloty niosą T#. T# czytane przez wskaźnik z pamięci nie są
  tu widoczne.

## Otwarte

- **Swizzle potoku i banku** (`op-bmr.10`): odmowa jest gotowa, ale w nagraniach nie wystąpił.
- **`BASE_LEVEL > 0` na slocie 1D:** odmowa (ASSUMED zgodność GNM z Mesą).
- **Kolejność 128-bit rotated** (sloty 27/28): `opgpu-tiling` jej nie ma, AddrLib ma.
- **T# z pamięci i mapowanie slotów user data na T#:** potrzebna warstwa shaderów (metadane
  zasobów).
- **Kafelki grube i 3D-tiled:** tablica Liverpoola ich nie programuje. Gdyby się pojawiły, dostaną
  odmowę z `opgpu-tiling`.
