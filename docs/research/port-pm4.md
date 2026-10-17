# Port z unemups4: dekoder PM4 i rejestry cieniowe (`graphics/pm4`)

Drugi fragment portu runtime GPU (`op-bmr.7`, ADR-008). Data: 2026-10-17. Gałąź `port/pm4` od
`5dfa963`. Crate `opgpu-pm4` w `graphics/pm4` (Rust, BSD-2-Clause, bez zależności, bez `unsafe`).
Zakres: dekodowanie i stan rejestrów. Wykonawcy (executor) tu nie ma.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, wyrocznia Mesy, przechwycenia);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek.

## Wynik w skrócie

**PM4 przeniesiony: 1879 linii biblioteki (bez testów, z komentarzami) i 18 ustaleń przeglądu
(15 poprawionych, 3 usunięte). Celeste z konsoli: 122 612 pakietów, 0 nieznanych.**

- **Celeste (600 DCB z prawdziwej PS4) dekoduje się w całości** (MEASURED):
  - 122 612 pakietów Type-3, 16 opcodów, wszystkie nazwane i otypowane;
  - 0 nieznanych, 0 za krótkich, 0 uciętych, 0 Type-0/1/2;
  - 0 błędów rejestrów cieniowych: każdy `SET_*_REG` mieści się w swoim oknie.
- **Little Nightmares i dwa inne zestawy przechwyceń unemups4 też** (MEASURED):
  - LN: 2662 pliki DCB/CCB, 2 292 880 pakietów, 17 opcodów, 0 nieznanych;
  - `scrape2` + `yellow-sky-scrape`: 395 DCB, 190 006 pakietów, 0 nieznanych.
- **Pakiety zbudowane emiterami Mesy dekodują się pole w pole** (MEASURED): 25 przypadków.
  - 19 przypadków woła funkcje z `ac_cmdbuf_cp.c` (14) i makra z `ac_cmdbuf.h` (5), skompilowane z
    checkoutu mesa-ps4.
  - 6 przypadków (razem 20 pakietów) powtarza sekwencje `radeon_emit` z radeonsi/radv tymi samymi
    makrami `sid.h`.
- **Główne zmiany względem unemups4:**
  - nie ma mapowania tożsamościowego (wskaźnik gościa jako wskaźnik hosta). Walker dostaje
    bajty i VA, a skoki `INDIRECT_BUFFER` rozwiązuje wołający przez trait `Memory`;
  - pole `INDEX` w `SET_*_REG` nie wchodzi już do offsetu rejestru;
  - `CLEAR_STATE` nie zeruje wszystkich banków;
  - `PKT3_NOP_PAD` nie zatrzymuje dekodowania.

## Pochodzenie i licencja

- **Źródło portu:** unemups4 w commicie `677473512722cbbd675858418a4ca0a111344197`. Pliki ostatnio
  zmienione w `a6371af`, bez niezatwierdzonych zmian w `crates/gnm/src`.
  - `crates/gnm/src/pm4/decode.rs` (774 linie);
  - `crates/gnm/src/pm4/opcodes.rs` (1364);
  - `crates/gnm/src/pm4/mod.rs` (10);
  - `crates/gnm/src/state.rs` (1842; przeszło tylko `RegFile` i `GpuState::apply_set_reg`/`clear_regs`).
- **Co przeszło z unemups4:**
  - pętla walkera z kontrolą granic: Type-1 bez rekursji, ucięty pakiet kończy przejście;
  - nazwy i wartości 26 opcodów;
  - podstawy okien rejestrów;
  - zasada rejestru cieniowego: indeks absolutny, ostatni zapis wygrywa;
  - testy (`tests/from_unemups4.rs`: 20 testów, przepisane na nowe API).
- **Co jest nowe, z Mesy i AMD:**
  - typowane pakiety (`src/packet.rs`): układy ciał i pola z `sid.h`, `amdgfxregs.h` (`S_371_*`,
    `S_3F3_*`, `S_501_*`, `S_415_*`), `ac_cmdbuf_cp.c`, radeonsi (`si_state_draw.cpp`,
    `si_cp_dma.c`, `si_state.c`), radv (`radv_cmd_buffer.c`, `radv_dgc.c`) oraz z komentarzy
    `cikd.h`;
  - pełna tablica opcodów CIK (66 pozycji z `cikd.h`, nazwy zgodne z `sid.h`);
  - okna rejestrów z `sid.h`;
  - zakres `CLEAR_STATE` z `cik_get_csb_buffer` w `cik.c`;
  - semantyka skoków z `cik_ring_ib_execute` i `ac_emit_cp_indirect_buffer`.
- **Nie przeniesione:**
  - `emit.rs` (1407 linii): testy używają `pkt3`/`pkt0` i wyroczni Mesy;
  - `trace.rs` (238 linii): widok debugowy wróci, jeśli będzie potrzebny, razem z executorem.
- **Licencja:** właściciel, jedyny autor unemups4, licencjonuje ten kod na BSD-2-Clause przez ten
  port; decyzję zapisuje koordynator.
- **Mesa / AMD:**
  - kodu nie kopiowałem;
  - wartości opcodów, pozycje bitów i nazwy to fakty z nagłówków MIT (Mesa `sid.h`, generowany
    `amdgfxregs.h`, Linux radeon `cikd.h`).
- **Wyrocznia** `graphics/pm4/oracle/mesa_pm4.c` jest nasza (BSD):
  - kompiluje `ac_cmdbuf_cp.c` z checkoutu Mesy po ścieżce (`oracle/build.sh`, `MESA=…`,
    `MESA_BUILD=build-orbis` dla generowanych nagłówków) i niczego z niej nie kopiuje;
  - jedyny stub to `mesa_log`;
  - wynik `tests/data/mesa_pm4.txt` to liczby z nagłówkiem z commitem Mesy (`fbae286fd75`).

## Źródła prawdy

| Fakt | Źródło |
|---|---|
| Nagłówek: typ [31:30], count [29:16], opcode [15:8], predicate bit 0, shader type bit 1, reset filter CAM bit 2, `PKT3_NOP_PAD`, `PKT2_NOP_PAD` | Mesa `src/amd/common/sid.h` (`PKT_*`, `PKT3_*`); Linux radeon `cikd.h` (`CP_PACKET_GET_*`, `PACKET0`, `PACKET3`, `PACKET3_COMPUTE`) |
| Lista opcodów GFX7 | `cikd.h` `PACKET3_*` (66); `sid.h` `PKT3_*` z oznaczeniami „GFX6 only” / „GFX7+” |
| Okna `SET_*_REG` | `sid.h` `SI_CONFIG_REG_*`, `SI_SH_REG_*`, `SI_CONTEXT_REG_*`, `CIK_UCONFIG_REG_*`; `cikd.h` `PACKET3_SET_*_REG_START/END` |
| `INDEX` w [31:28] pierwszego słowa `SET_*_REG` | `ac_cmdbuf.h` `__ac_cmdbuf_set_reg_seq` |
| `IB_CONTROL`, `IB_BASE_LO` [1:0] = swap | `amdgfxregs.h` `S_3F3_*`; `cik.c` `cik_ring_ib_execute` (`gpu_addr & 0xFFFFFFFC`, `upper & 0xFFFF`, `VALID`, `vm_id << 24`) |
| `WRITE_DATA`, `WAIT_REG_MEM`, `EVENT_WRITE*`, `DMA_DATA` | `cikd.h` (komentarze pól), `amdgfxregs.h` (`S_371_*`, `S_501_*`, `S_415_*`), `ac_cmdbuf_cp.c` |
| `ACQUIRE_MEM`, `SURFACE_SYNC` (GFX7) | `ac_emit_cp_acquire_mem`; jednostki 256 B: `gfx7.json` `COHER_SIZE_HI_256B`, `COHER_BASE_HI_256B` |
| `RELEASE_MEM` na GFX7 = ring compute | `ac_emit_cp_release_mem` (`is_mec`), `sid.h` |
| Ciała rysowań i dispatchy | radeonsi `si_emit_draw_packets`, radv `radv_emit_dispatch_packets`, `radv_dgc.c` (`DRAW_INDEX_OFFSET_2`) |
| `CLEAR_STATE` przywraca tylko rejestry kontekstu | `cik.c` `cik_get_csb_buffer`: bufor clear-state zawiera wyłącznie sekcje `SECT_CONTEXT` |

## Review log

Miejsca w unemups4 podaję jako plik i linię w commicie źródłowym.

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `decode.rs` `guest_words` (l. 292), `decode_guest` (l. 338), `decode_submit_range` (l. 356); zależność od `ps4_core::kernel::arena_bounds` | Mapowanie tożsamościowe: VA gościa traktowany jako wskaźnik hosta (`unsafe`), granice z globalnej areny. Łamie regułę S11 (rozdz. 09: adres gościa przez tablicę MAP) | **poprawione**: `Walker::new(bytes, base_va)`; VA tylko etykietuje elementy. Odczyt pamięci jest za traitem `resolve::Memory`, a w crate nie ma `unsafe` |
| 2 | `decode.rs` `Decoder::next` (l. 116–194) | `PKT3_NOP_PAD` (`0xFFFF1000`, `sid.h`: „header-only version”) czytany jako NOP z ciałem 16 384 słów. W buforze krótszym niż 64 KiB daje `Truncated` i koniec przejścia, czyli gubi resztę pakietów | **poprawione**: `Item::NopPad`, jedno słowo |
| 3 | `decode.rs` `Pm4Packet::Type3` (l. 45–60) | Bity nagłówka 0–2 ignorowane: predicate, shader type (compute), reset filter CAM. W LN 16 647 pakietów ma bit compute: `SET_SH_REG` 10 466, `DISPATCH_DIRECT` 3918, `EVENT_WRITE_EOS` 2263 (MEASURED) | **poprawione**: `Header::predicate`, `shader_type`, `reset_filter_cam`, `reserved_bits` |
| 4 | `decode.rs` l. 141–155 (Type-1) | Słowo Type-1 pomijane po cichu. Uzasadnienie dotyczy jednej gry (LN, zużyty ring) | **poprawione**: `Item::Type1` jest zgłaszany, a przejście idzie dalej o jedno słowo. Polityka należy do wołającego, bez wyjątków per gra |
| 5 | `decode.rs` `Pm4Packet::{Type3,Type0}::count` | Pole `count` trzyma długość ciała (`COUNT + 1`), a nazwa sugeruje pole `COUNT` nagłówka. Łatwo o pomyłkę o jeden | **poprawione**: `Header::count()` to surowe pole, a `Header::body_len()` to długość |
| 6 | `decode.rs` `decode_bytes` (l. 203) | Ogon bufora krótszy niż słowo znika bez śladu | **poprawione**: `Item::TrailingBytes` |
| 7 | `decode.rs` `GuestWords::{InPlace,Copied}` | Ciała jako `&[u32]` wymagają wyrównania hosta, więc niewyrównany bufor jest kopiowany. Kolejność bajtów jest niejawna | **poprawione**: `Words` nad `&[u8]`, odczyt jawnie little-endian, bez kopii |
| 8 | `opcodes.rs` `mod op` (l. 23–61), `name` (l. 487) | Tylko 26 z 66 opcodów GFX7. Poprawne pakiety (`SET_BASE`, `DRAW_INDIRECT`, `COPY_DATA`, `SURFACE_SYNC`, `INDIRECT_BUFFER_CONST`, `ATOMIC_MEM`…) wyglądały jak nieznane. Wartości tych 26 są poprawne (READ, `cikd.h`) | **poprawione**: pełna tablica `cikd.h`. Opcody tylko GFX6 (`CP_DMA`, `ONE_REG_WRITE`…) zostają nieznane, celowo |
| 9 | `state.rs` `apply_set_reg` (l. 633) | Offset = całe `body[0]` (`wrapping_add`). Pole `INDEX` [31:28] nie jest maskowane: Mesa `ac_cmdbuf_set_ctx_reg_idx(…, 2, …)` daje `0x200002a5` (MEASURED), a unemups4 zapisałby rejestr `0x2000_A2A5` zamiast `0xA2A5` | **poprawione**: `SetReg { offset: [15:0], index: [31:28], reserved: [27:16] }` |
| 10 | `state.rs` `apply_set_reg` | Brak kontroli końca okna: zapis za końcem okna SH (np. offset `0x3FF` i 2 wartości) ląduje w banku SH pod indeksem z innego okna | **poprawione**: `RegError::PastWindow`, bez zapisu |
| 11 | `state.rs` `bank_mut` (l. 655) | Nieznana baza po cichu trafia do CONFIG | **poprawione**: typ `Window`, bez gałęzi domyślnej |
| 12 | `state.rs` `clear_regs` (l. 644) | `CLEAR_STATE` zeruje cztery banki. CP przywraca obraz clear-state, a ten obejmuje tylko rejestry kontekstu (READ: `cik_get_csb_buffer` wychodzi przy pierwszej sekcji innej niż `SECT_CONTEXT`). Wartości to nie zera (np. `PA_SC_RASTER_CONFIG` per chip) | **poprawione**: dotyczy tylko okna kontekstu. Domyślnie rejestry stają się niezapisane (`None`), bo obrazu PS4 nie znamy; `ShadowRegs::set_clear_state` go instaluje |
| 13 | `state.rs` / `exec.rs` l. 431, 8596 | Pakiety Type-0 są dekodowane, ale nigdzie nie trafiają do stanu (tylko przesuwają licznik) | **poprawione**: `ShadowRegs::apply` stosuje Type-0 po indeksie absolutnym. Indeks spoza okien daje `RegError::OutsideWindows` |
| 14 | `state.rs`: `RenderTargetRegistry`, `DepthTargetRegistry`, `CpDmaWrites`, `BoundShaders` (+ `bind_embedded_shader` dla `sceGnmSetEmbedded*`), `GeometryPipeline`, recorder snapshotów, `htile_cleared` | Stan HLE i executora, nie rejestry. Część istnieje tylko dla ścieżek HLE | **usunięte** z tego fragmentu. Wróci, jeśli w ogóle, z executorem i własnym przeglądem |
| 15 | `opcodes.rs` `sh_reg`, `context_reg`, `uconfig`, `vgt_stages`, `di_pt`, `pgm_rsrc`, `reg::ALL_PIPELINE_REGS`, `reg_name`, pomocnicze `gsvs_*` | Katalog rejestrów dla ścieżki rysowania z HLE. Nie dotyczy dekodera | **usunięte** z tego fragmentu. Przyjdzie z portem wyprowadzania stanu rysowania (propozycja beada) |
| 16 | `emit.rs`, `trace.rs` | Builder PM4 (1407 l.) i widok śladu | **usunięte**: testy budują pakiety przez `pkt3`/`pkt0` i wyrocznię Mesy |
| 17 | `exec.rs` `Walk::indirect_buffer` (l. 222), `MAX_IB_DEPTH = 8` | Skok czyta cały snapshot bez względu na `IB_SIZE`. `CHAIN` zawsze działa jak wywołanie z powrotem. Głębokość 8, a GFX7 ma dwa poziomy IB. `INDIRECT_BUFFER_CONST` nieodróżniany | **poprawione** w nowym projekcie: `Op::Jump` z `size_dw`, `chain`, `valid`, `swap`, `Engine::{Draw,Constant}`; `resolve()` rozróżnia wywołanie i łańcuch, `Limits::max_depth = 1` (IB1 → IB2) i budżet słów przeciw pętlom |
| 18 | `state.rs` `apply_set_reg` (pusty `body`) | Ciało `SET_*_REG` bez słowa offsetu to cichy no-op | **poprawione**: `Op::Short { need: 1 }` (każdy typowany pakiet z za krótkim ciałem) |

Liczba: 18 ustaleń; poprawione 1–13, 17, 18 (15); usunięte 14–16 (3).

Sprawdzone i zgodne (bez ustaleń):

- maski pól nagłówka;
- Type-2 jako jedno słowo;
- Type-0 z indeksem dword w [15:0];
- wartości 26 opcodów;
- podstawy okien (`0x2000`, `0x2C00`, `0xA000`, `0xC000`);
- ograniczona pętla dla serii Type-1.

### Przegląd nowych pól względem Mesy i jądra

| Pakiet | Ustalenie | Decyzja |
|---|---|---|
| Okna rejestrów | Jądro sprawdza kontekst do `0x29000` i uconfig do `0x31000`, Mesa do `0x30000` / `0x40000`. `gfx7.json` ma rejestry uconfig do `0x31084` | końce z Mesy |
| `EVENT_WRITE_EOP` | Słowo 3 łączy `ADDR_HI` [15:0] z `DST_SEL`, `INT_SEL` [25:24] i `DATA_SEL` [31:29]. Adres musi być maskowany. `INT_SEL`: jądro opisuje 2 jako „po potwierdzeniu zapisu”, Mesa emituje 3 dla tego samego. Celeste używa 2 (MEASURED) | pola surowe, opis obu |
| `RELEASE_MEM` (GFX7) | Tylko ring compute. Układ: event, sel, adres lo/hi, dane lo/hi (6 słów, MEASURED z `ac_emit_cp_release_mem`) | `Op::EndOfPipe { release_mem: true }` |
| `EVENT_WRITE_EOS` | Słowo 3: `ADDR_HI` [15:0] + `DATA_SEL` [31:29]. GFX7 graficzny zamienia `PS_DONE`/`CS_DONE` na `BOTTOM_OF_PIPE_TS`, więc wyrocznia bierze ten przypadek z GFX8 (ten sam układ GFX6–8). LN emituje EOS z `CS_DONE` (2263×, MEASURED) | typ `EndOfShader` |
| `INDIRECT_BUFFER` | `IB_CONTROL` [31:24]: jądro wpisuje `vm_id << 24`, a `cikd.h` definiuje też `CACHE_POLICY << 28`. Te definicje są ze sobą sprzeczne | znaczenie mają tylko `IB_SIZE`, `CHAIN`, `PRE_ENA`, `VALID`; reszta zostaje surowa w `control` |
| `DMA_DATA` | Komentarz `cikd.h` podaje `DST_ADDR_HI [7:0]`, Mesa wpisuje pełne 32 bity | pełne słowo, bez maskowania |
| `DISPATCH_INDIRECT` | Dwa układy: ring graficzny (2 słowa, offset od `SET_BASE`) i MEC (3 słowa, adres) | `DispatchArgs::{Offset,Addr}` po długości |
| `ACQUIRE_MEM` vs `SURFACE_SYNC` | Mesa na GFX7 w ringu graficznym emituje `SURFACE_SYNC`, a GNM `ACQUIRE_MEM` bez bitu compute (Celeste 600/600, LN 43 531; MEASURED). Rozmiar i baza w jednostkach 256 B. Bazy z LN (`0x221ca00` → `0x2_21CA_0000`) leżą w zakresie VA buforów z tych samych zrzutów (MEASURED) | oba typowane |
| `EVENT_WRITE` | LN używa `EVENT_INDEX = 7` dla `FLUSH_AND_INV_CB_META` (46) i `FLUSH_AND_INV_DB_META` (44) (5260×, MEASURED). Jądro opisuje indeksy 0–6, a Mesa emituje te zdarzenia z indeksem 0 | zgłaszane surowo; **otwarte** |
| `DMA_DATA` w Celeste | Wszystkie 2516: `SRC_SEL = 3` (L2), `DAS = 1`, `DAIC = 1`, cel `0x3022C` = `CP_DMA_READ_TAGS` (`gfx7.json`), 92–196 B (MEASURED). To zapis do rejestru-ujścia, czyli prawdopodobnie prefetch do L2 (ASSUMED) | shadow tego nie stosuje (to nie `SET_*_REG`); uwaga dla executora |

## Drugi przegląd (koordynator, `4791f2f`)

| # | Miejsce | Ustalenie | Akcja |
|---|---|---|---|
| S-1 | `tests/captures.rs` | Testy przechwyceń przechodziły po cichu, gdy brakowało danych, co daje fałszywą pewność w CI | **poprawione**: trzy testy mają `#[ignore = "needs UNEMUPS4 (local captures)"]`, więc `cargo test` pokazuje je jako ignorowane. Uruchomienie: `UNEMUPS4=… cargo test --test captures -- --ignored` (opis w `src/lib.rs` i w pliku testu). Brak `UNEMUPS4`, ścieżka niebędąca katalogiem albo katalog bez plików przechwyceń kończą test błędem (MEASURED: `UNEMUPS4=/nonexistent` daje 3 porażki) |
| S-2 | `src/packet.rs`, `decode_type3` | `Window::of_set_opcode(opcode).unwrap_or(Window::Config)`: ciche zastępstwo, choć nieosiągalne (ta sama zasada co S-2 w tilingu) | **poprawione**: `expect("of_set_opcode covers the four SET_*_REG opcodes")` |

## API

- `Walker::new(bytes, base_va)` / `Walker::at(bytes, base_va, start_dw)`: iterator `Item`:
  - `Type3 { va, header, op }`, gdzie `op: Op` jest typowane;
  - `Type0`, `Type2`, `NopPad`, `Type1`;
  - `Truncated` i `TrailingBytes` kończą przejście.
- `decode_type3(header, body)` daje jeden pakiet. `Op` ma 28 wariantów, w tym:
  - `Other` dla znanych opcodów bez układu;
  - `Unknown` dla opcodów spoza GFX7;
  - `Short` dla za krótkiego ciała;
  - `Jump` dla `INDIRECT_BUFFER`/`_CONST`.
- `ShadowRegs` to cztery okna z flagą „zapisany” na rejestr:
  - `apply(&Item)` przyjmuje `SET_*_REG`, Type-0 i `CLEAR_STATE`;
  - `get(index)`, `get_in(window, off)`, `iter(window)`, `set_clear_state(&[(off, val)])`.
- `resolve(mem, va, size_dw, &Limits, visit)` podąża za skokami przez `Memory::read(va, &mut [u8])`.
  - Wywołanie wraca do pakietu po skoku. Łańcuch zastępuje bieżący bufor na tej samej głębokości.
  - `INDIRECT_BUFFER_CONST` jest zgłaszany, ale pomijany, chyba że `follow_constant`.
  - Błędy: `Memory`, `TooDeep`, `Budget`.
- `Window`: okna z `sid.h`, `locate(index)`, `of_set_opcode(op)`.

## Testy (MEASURED)

`cargo test`: 67 testów i 3 ignorowane (przechwycenia, patrz S-1); z
`UNEMUPS4=… -- --ignored` wszystkie 70 przechodzą. `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` i
`cargo doc` są czyste.

- `src/*` (32): pola nagłówka, okna, `Words` na niewyrównanych bajtach, typowane pakiety, walker z
  VA, shadow (`INDEX`, koniec okna, Type-0, `CLEAR_STATE`), resolver:
  - wywołanie wraca;
  - łańcuch nie wraca;
  - limit głębokości;
  - pętla łańcucha kończy się na budżecie;
  - nieczytelny cel daje błąd;
  - IB stałych jest pomijany.
- `tests/from_unemups4.rs` (20): przeniesione testy dekodera, opcodów i `apply_set_reg`. Testy
  mapowania tożsamościowego są pominięte z uzasadnieniem w pliku. Testy o zmienionym zachowaniu
  (Type-1, pusty SET, `CLEAR_STATE`) sprawdzają nowe zachowanie.
- `tests/mesa.rs` (15): 25 buforów z wyroczni Mesy; każde pole porównane z parametrem, który
  poszedł do emitera. Test pilnuje też, że każdy przypadek z pliku ma sprawdzenie.
- `tests/captures.rs` (3): Celeste z konsoli (dokładne liczby powyżej), LN, `scrape2` +
  `yellow-sky-scrape`. Pliki są czytane w miejscu z checkoutu unemups4 (`UNEMUPS4=…`). Testy są
  `#[ignore]` i bez danych kończą się błędem, nie pominięciem (S-1). Zrzuty nie zawierają VA, więc etykiety liczone są od 0.

Spis opcodów Celeste (MEASURED, 600 DCB):

| Opcode | Liczba |
|---|---|
| `SET_CONTEXT_REG` 0x69 | 73 086 |
| `SET_SH_REG` 0x76 | 20 196 |
| `NOP` 0x10 | 15 902 |
| `SET_UCONFIG_REG` 0x79 | 3 056 |
| `DMA_DATA` 0x50 | 2 516 |
| `DRAW_INDEX_OFFSET_2` 0x35 | 1 798 |
| `DRAW_INDEX_AUTO` 0x2D | 658 |
| `CLEAR_STATE`, `INDEX_BUFFER_SIZE`, `INDEX_BASE`, `CONTEXT_CONTROL`, `INDEX_TYPE`, `NUM_INSTANCES`, `WAIT_REG_MEM`, `EVENT_WRITE_EOP`, `ACQUIRE_MEM` | po 600 |

LN dodaje `DRAW_INDEX_2`, `DISPATCH_DIRECT` (wszystkie z bitem compute), `EVENT_WRITE` i
`EVENT_WRITE_EOS`. W żadnym zestawie nie ma `INDIRECT_BUFFER`, Type-0 ani `PKT3_NOP_PAD`
(MEASURED). Resolver jest więc sprawdzony tylko na syntetycznych buforach i na kodowaniu Mesy.

Zrzuty DCB z samej mesa-ps4: nie znalazłem żadnych na Macu (szukałem w `mesa-ps4`, `ps4-mesa-docs`,
`ps4-abi-console-run`, `orbis-compat`). Kodowanie Mesy pokrywa wyrocznia.

Odtworzenie danych Mesy: `MESA=~/src/orbis-ports/mesa-ps4 graphics/pm4/oracle/build.sh` (clang,
kilka sekund; obiekty w `~/src/orbkit-dev/obj/pm4-oracle`).

## Otwarte

- **Obraz clear-state PS4** (ustalenie 12): `CLEAR_STATE` zostawia kontekst „niezapisany”, dopóki
  nie znamy wartości, które jądro Orbis ładuje do CP.
- **Skoki na prawdziwych danych:** żadne przechwycenie nie zawiera `INDIRECT_BUFFER`. GNM ma
  `callCommandBuffer`/`chainCommandBuffer`; potrzebny zrzut z VA bufora.
- **Liczba poziomów IB na Liverpoolu** (`Limits::max_depth = 1`): ASSUMED z GFX7 (IB1 z ringu,
  IB2 z IB1); do potwierdzenia.
- **`EVENT_INDEX = 7`** w LN: znaczenie nieznane.
- **Znaczniki w ciałach NOP** (`0x6875000d`, `0x68752000`, `0x68750777`, `0x04380780`, ciała z
  osadzonymi nagłówkami Type-3) są zachowane surowo; znaczenie nieznane.
- **`DMA_DATA` do `CP_DMA_READ_TAGS`:** jak potraktować go w executorze (prefetch, ASSUMED).
