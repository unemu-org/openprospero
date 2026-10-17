# Port z unemups4: tiling GFX7 (`graphics/tiling`)

Pierwszy fragment portu runtime GPU (`op-bmr.7`, ADR-008). Data: 2026-10-17. Gałąź `port/tiling`
od `20ccd40`. Crate `opgpu-tiling` w `graphics/tiling` (Rust, BSD-2-Clause, bez zależności).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, AddrLib);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek.

## Wynik w skrócie

**Tiling przeniesiony: 870 linii biblioteki (z komentarzami) i 22 ustalenia przeglądu (11
poprawionych, 7 usuniętych, 4 zostawione jako jawne założenia albo otwarte punkty).**

- **Adresy są zgodne z AMD AddrLib co do bitu** (MEASURED). AddrLib z Mesy jest skompilowany jako
  CIK z tablicami Liverpoola i daje znane odpowiedzi dla 182 powierzchni:
  - wszystkie sloty liniowe, 1D i 2D: 0–5, 8, 9, 10, 13, 14, 27, 28;
  - rozmiary elementu 1–16 B, po 2 warstwy;
  - powierzchnie głębi z tile splitem;
  - render target 1920×1080.
  Test porównuje hash adresu każdego elementu, próbki, wiersz makro, pola banków, split i
  wyrównanie bazy.
- **Model unemups4 był zbudowany pod kilka gier, a nie pod tablicę.** Indeksy 1–7 były
  traktowane jako „1D thin” (dowód: Celeste), a według tablicy sterownika 0–4 to 2D głębia, 5 to
  1D głębia, 6–7 to PRT. Indeks 9 był „makro”, a jest 1D display. Rząd makro był znany tylko dla
  slotu 14 przy 2/4/8 B. Port rozwiązuje każdy slot z tablicy i liczy rząd tak jak AddrLib.
- **Sama arytmetyka makro w unemups4 była poprawna**: wszystkie ręcznie policzone wartości z jej
  testów przechodzą w nowym kodzie. Błędy były w klasyfikacji, heurystykach pitchu i założeniu
  „mała powierzchnia 2D = 1D”.

## Pochodzenie i licencja

- **Źródło portu:**
  - unemups4 `crates/core/src/tiling.rs` w commicie
    `677473512722cbbd675858418a4ca0a111344197` (HEAD repo; plik ostatnio zmieniony w `5482be4`);
  - w drzewie roboczym były niezatwierdzone zmiany, ale w innych plikach (`crates/libs`), nie w
    `tiling.rs`.
- **Co przeszło z unemups4:**
  - kolejność non-displayable w mikrokafelku (`micro_tile_index`);
  - wzory pipe i bank dla `P8_32x32_16x16`;
  - składanie adresu makro (splice pipe/bank);
  - testy z ręcznie policzonymi adresami i zmierzonymi rozmiarami.
  Resztę napisałem od nowa według AddrLib.
- **Licencja:** właściciel, jedyny autor unemups4, licencjonuje ten kod na BSD-2-Clause przez ten
  port (decyzję zapisuje koordynator; tu podaję tylko commit źródłowy).
- **Mesa / AMD:**
  - z AddrLib (MIT) nie skopiowałem kodu; algorytmy są opisane własnymi słowami z odnośnikami do
    funkcji;
  - słowa rejestrów tablicy w `src/table.rs` to wartości z `cik_tiling_mode_table_init()` (Linux
    radeon `cik.c`, AMD, licencja MIT/X11); plik zawiera tę notę;
  - te same wartości są w mesa-ps4 `src/amd/common/orbis_tile_tables.h` (MIT); porównałem je
    skryptem: identyczne, a wariant 4 KiB różni się tylko slotami 4 i 7.
- **Generator znanych odpowiedzi** `graphics/tiling/oracle/addrlib_dump.cpp` jest nasz (BSD):
  - linkuje AddrLib z checkoutu Mesy po ścieżce (`oracle/build.sh`, `MESA=…`) i niczego z niej nie
    kopiuje;
  - jego wynik `tests/data/addrlib_cik.txt` to liczby (adresy i rozmiary), z nagłówkiem z commitem
    Mesy (`fbae286fd75`).

## Źródła prawdy

| Fakt | Źródło |
|---|---|
| Zawartość `GB_TILE_MODE0..31` / `GB_MACROTILE_MODE0..15` | Linux `drivers/gpu/drm/radeon/cik.c`, `cik_tiling_mode_table_init()`, gałąź `num_pipe_configs == 8` (kopia: unemups4 `oracles/amd/kernel-cik.c`) |
| Pozycje pól | `cikd.h` (`GB_TILE_MODE0`, `GB_MACROTILE_MODE0`); Mesa `src/amd/registers/gfx7.json` |
| Że to tablica Liverpoola | `DB_DEPTH_INFO = 0x001d0c41` z konsoli (przechwycenie GoldHEN `sceGnmSubmit*`, cytowane przez unemups4 i mesa-ps4): PIPE_CONFIG 12 i pola banków = slot 0 + wiersz makro 0 (test `console_db_depth_info_is_slot_0_and_macro_row_0`); mesa-ps4 notuje też „rung 2 passing on the console” z tymi tablicami |
| Dekodowanie słów | AddrLib `CiLib::ReadGbTileMode`, `ReadGbMacroTileCfg` |
| Wybór wiersza makro | AddrLib `CiLib::HwlComputeMacroModeIndex` |
| Adresy | AddrLib `EgBasedLib::ComputeSurfaceAddrFromCoordLinear/MicroTiled/MacroTiled`, `SiLib::ComputePipeFromCoord`, `EgBasedLib::ComputeBankFromCoord`, `Lib::ComputePixelIndexWithinMicroTile` |

Wszystkie pliki AddrLib czytałem w mesa-ps4 (`~/src/orbis-ports/mesa-ps4/src/amd/addrlib`,
`fbae286fd75`).

## Review log

| # | Miejsce w unemups4 (`tiling.rs`) | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `tile_kind`, l. 197–238; dok. modułu l. 28–38 | Indeksy 1..=7 → `Thin1d` (dowód z jednej gry). Tablica: 0–4 `ARRAY_2D_TILED_THIN1` z kolejnością głębi, 5 `ARRAY_1D_TILED_THIN1`, 6–7 PRT 2D. Tekstura z takim indeksem (np. odczyt bufora głębi) byłaby czytana złym wzorem. | **poprawione**: rodzina z `ARRAY_MODE` slotu |
| 2 | `tile_kind`: `_ => Macro2d` | Indeks 9 to 1D thin w kolejności display, nie makro; 27 to 1D rotated | **poprawione** |
| 3 | `tile_kind`: `_ => Macro2d` | Sloty PRT (6, 7, 11, 12, 16, 17, 29, 30) i nieprogramowane (15, 18–26, 31) wpadały do „makro, odłóż” bez nazwy | **poprawione**: `UnsupportedArrayMode` / `UnprogrammedSlot` |
| 4 | `micro_tile_index`, l. 47–63 | Jedna kolejność (non-displayable) dla wszystkiego. AddrLib ma osobne kolejności display i rotated zależne od rozmiaru elementu (`ComputePixelIndexWithinMicroTile`) | **poprawione**: `micro.rs`, wszystkie cztery |
| 5 | `macro2d_params`, l. 604–716 | Wiersze makro wpisane ręcznie tylko dla `(14, 2/4/8 B)`, wyprowadzone z pomiarów jednej gry; reszta „odłóż” | **poprawione**: wiersz z `HwlComputeMacroModeIndex` dla każdego slotu 2D i 1–16 B |
| 6 | `depth_macro2d_params`, l. 864–893 | Powierzchnia z tile splitem (np. Z32 na slocie 1) odrzucana | **poprawione**: gałąź split AddrLib (`slicesPerTile`, `tileSplitSlice`, rotacja banku), zgodna z AddrLib |
| 7 | `effective_tile_kind`, l. 240–264 | „Powierzchnia makro ≤ 8×8 = 1D thin” bez względu na rozmiar elementu. Prawda tylko do 256 B na mikrokafelek; przy 8/16 B adres przechodzi przez pipe/bank. Hak pod atrapę 1×1 z UE4 | **usunięte**; ścieżka 2D adresuje te powierzchnie dokładnie (test `a_one_micro_tile_2d_surface_is_not_always_1d`) |
| 8 | `linear_aligned_pitch*`, l. 113–163 | Wyrównanie pitchu 256 B / element i „pitch z deskryptora wygrywa, jeśli ≥ szerokości” to heurystyki pod jedną grę. AddrLib (SI/CI, bez `interleaved`) daje `max(8, 64 / bajty)`, a alokator dodaje własne zaokrąglenia (np. 17 → 64 przy 32 bpp, MEASURED). Pitch to decyzja alokatora (biblioteki GNM), nie sprzętu | **usunięte**: pitch przychodzi z deskryptora; `Layout::new` sprawdza tylko wyrównanie potrzebne adresowi |
| 9 | `macro2d_pitch_or`, l. 446–458 | Ta sama heurystyka dla makro | **usunięte** (jak 8; zły pitch to `PitchNotAligned`) |
| 10 | `thin1d_texel_offset`, l. 65–75 | Kafelki na wiersz z `width.div_ceil(8)` zamiast z pitchu deskryptora. AddrLib używa `pitch / 8`. Zgadzało się tylko, gdy pitch = `align(width, 8)` | **poprawione** |
| 11 | `thin1d_texel_offset` | Brak warstw: AddrLib dodaje `slice * pitch * height * bpp` | **poprawione** |
| 12 | `macro2d_element_offset`, l. 492–602 | Stały składnik warstwy zostawiony wołającemu (udokumentowany), a rotacja liczona w środku | **poprawione**: pełny `sliceOffset` AddrLib w funkcji |
| 13 | `PipeConfig`, l. 281–333 | Tylko `P8_32x32_16x16`; sloty PRT używają `P8_32x32_8x16` | **poprawione**: oba wzory (`SiLib::ComputePipeFromCoord`); PRT nadal odrzucane |
| 14 | `LINEAR_ALIGNED_PITCH_TEXELS = 64`, `LINEAR_ALIGNED_PITCH_BYTES = 256` | Uzasadnione przeplotem kanałów, ale AddrLib nie używa tej wartości dla linear aligned (patrz 8) | **usunięte** |
| 15 | `MACRO_TILE_MIN_WIDTH_TEXELS`, `THIN1D_PITCH_ALIGN_TEXELS`, testy `ln_index_13…` | Stałe istniały tylko po to, by uzasadnić klasyfikację indeksów 13/14 z pitchy jednej gry | **usunięte** jako logika; zmierzone pary (szerokość, pitch) zostały w testach jako potwierdzenie tablicy |
| 16 | `macro2d_surface_params`, l. 460–483 | Adres liczony tylko dla bazy wyrównanej do `base_align` (zerowy pipe/bank swizzle). Swizzle jest w bitach bazy; jego obsługa jest niesprawdzona | **zostawione**: `Layout::base_align()`, wołający odrzuca niewyrównaną bazę; **otwarte** |
| 17 | `MACRO2D_ROW_SIZE_BYTES = 2048` | Row size 2 KiB wyprowadzony z gałęzi sterownika. mesa-ps4 trzyma też wariant 4 KiB za przełącznikiem. Dotyczy tylko slotów 4 i 7 | **zostawione** jako `RowSize::Kib2` (domyślny) z `RowSize::Kib4`; **otwarte**: potwierdzić na konsoli |
| 18 | Dok. modułu i funkcji (Celeste, Little Nightmares, UE4, TASK-…) | Uzasadnienia per gra w kodzie | **usunięte** z kodu; liczby z przechwyceń są w `tests/from_unemups4.rs` jako dowody |
| 19 | `bank_from_coord`: `_ => 0` | Ciche zero dla nieznanej liczby banków | **poprawione**: banki pochodzą zawsze z dekodu tablicy (2/4/8/16) |
| 20 | — (nowe) | Display przy 128 bpp: alokator AddrLib zmienia typ na thin („128 bpp tiling must be non-displayable”), ale funkcja adresu, dostając slot, używa wiersza 128-bit kolejności display. Ta sprzeczność dotyczy tylko slotów 9/10 przy 16 B | **zostawione**: jak funkcja adresu (zgodne z AddrLib); ASSUMED, że GNM nie używa display przy 128 bpp |
| 21 | — (nowe) | AddrLib przy liczeniu powierzchni koryguje `bankHeight`/`macroAspect` i może zmniejszyć banki (`ComputeSurfaceAlignmentsMacroTiled`, `HwlReduceBankWidthHeight`). Dla tablicy Liverpoola to nic nie zmienia: info AddrLib = surowe wiersze we wszystkich 182 przypadkach (MEASURED) | **zostawione**: nie zaimplementowane; test `addrlib.rs` pilnuje |
| 22 | `macro2d_micro_tile_is_contiguous`, l. 718–737 | Predykat optymalizacji w publicznym API | **usunięte** z API; własność („mikrokafelek = jeden adres + offset elementu do 256 B”) jest testem |

Liczba: 22 ustalenia; poprawione 1–6, 10–13, 19 (11); usunięte 7–9, 14, 15, 18, 22 (7); zostawione
jako założenie albo otwarte 16, 17, 20, 21 (4).

Rzeczy sprawdzone i zgodne (bez ustaleń):

- przeplot X/Y kolejności non-displayable;
- wzór pipe `P8_32x32_16x16`;
- wzór banku dla 16/8/4/2 banków;
- rotacja banku per warstwa `(banks/2 − 1) · slice`;
- `macroTileBytes`;
- splice adresu;
- formuła wiersza dla głębi.

## Drugi przegląd (koordynator, `63deaf7`)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| S-1 | `layout.rs`, `macro_geometry` | Brak wiersza makro zastępowany zmyśloną geometrią (`banks: 2`, reszta 1). Z dzisiejszą tablicą nieosiągalne (indeks ≤ 4), ale sprzeczne z zasadą „odmowa po nazwie” | **poprawione**: `Error::NoMacroRow(index)` z `Layout::new`; test `a_missing_macro_row_is_an_error` na tablicy z samymi wierszami 0–1 (konstruktor tylko dla testów `Tables::with_macro_rows`) |
| S-2 | `layout.rs`, `pipe_from_coord` | `PipeConfig::Other(_) => 0`: ciche zero, nieosiągalne, bo `Layout::new` odrzuca konfiguracje bez liczby potoków | **poprawione**: `unreachable!` z uzasadnieniem w kodzie (wybrałem to zamiast osobnego enuma P8, żeby nie mnożyć typów dla dwóch wariantów) |

## API

- `Tables::liverpool(RowSize)`: tablice; `tile_mode(i)`, `macro_tile_mode(i)` zdekodowane.
- `Surface { tile_index, element_bytes, pitch, height }`: pitch i wysokość wypełnione, w
  elementach (bloki 4×4 dla BCn).
- `Layout::new(&tables, surface) -> Result<Layout, Error>`, potem:
  - `offset(x, y, slice)`;
  - `detile(…)` / `tile(…)`;
  - `pitch_align()`, `height_align()`, `base_align()`, `slice_bytes()`.
- `element_index(order, bytes, x, y)`: kolejność w mikrokafelku.
- Odmowy po nazwie (`Error`), nigdy domysł:
  - PRT, sloty nieprogramowane;
  - rotated 128-bit;
  - pitch albo wysokość niewyrównane;
  - zbyt krótki bufor.

## Testy (MEASURED)

`cargo test`: 22 testy (po drugim przeglądzie), `cargo clippy --all-targets -D warnings` i `cargo fmt --check` czyste.

- `tests/addrlib.rs`: 182 powierzchnie z AddrLib, każdy adres (przez hash) plus próbki, wiersz,
  banki, split, `base_align`, rozmiar warstwy.
- `tests/independent.rs` (z pierwotnych źródeł):
  - dekod każdego slotu względem pól ze sterownika, a wariant 4 KiB tylko w slotach 4 i 7;
  - `DB_DEPTH_INFO` z konsoli = slot 0 + wiersz 0;
  - każdy obsługiwany slot × rozmiar: bijekcja na całą powierzchnię i round trip tile → detile;
  - znane odpowiedzi 1D;
  - odmowy.
- `tests/from_unemups4.rs`: przeniesione testy unemups4 (adresy liczone ręcznie, wymiary z
  przechwyceń, slot 5 na powierzchni `ps4/depth`, rotacja warstw, ciągłość mikrokafelka).
- `src/micro.rs`: bijekcja każdej kolejności, znane odpowiedzi.

Odtworzenie danych AddrLib: `MESA=~/src/orbis-ports/mesa-ps4 graphics/tiling/oracle/build.sh`
(clang++ na Macu, około 1 minuty przy pierwszym buildzie; obiekty w `~/src/orbkit-dev/obj/addrlib`).

## Otwarte

- Swizzle pipe/bank zakodowany w bazie (ustalenie 16): sprawdzić, jak GNM zapisuje bazę w T#
  powierzchni 2D. Mesa koduje `tile_swizzle` w bitach adresu.
- Row size konsoli (ustalenie 17): sloty 4 i 7.
- PRT (sloty 6, 7, 11, 12, 16, 17, 29, 30): odrzucane; AddrLib ma tu osobne wiersze (+8) i redukcję
  współrzędnych.
- Mipmapy: crate adresuje jeden poziom. Przesunięcia poziomów i degradację 2D → 1D przy małych
  mipach (AddrLib `checkLast2DLevel`/`degrade`) przyniesie port czytania T#.
