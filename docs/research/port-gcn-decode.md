# Port z unemups4: dekoder instrukcji GCN GFX7 (`graphics/gcn`)

Piąty fragment portu runtime GPU (`op-bmr.7`, ADR-008) i pierwszy fragment stosu shaderów. Data:
2026-10-17. Gałąź `port/gcn-decode` od `3c541b4`. Crate `opgpu-gcn` w `graphics/gcn` (Rust,
BSD-2-Clause, bez zależności, bez `unsafe`). Zakres: dekodowanie i disasembler. Interpreter i
GCN→SPIR-V przyjdą później.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, LLVM, Mesa ACO);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek.

## Wynik w skrócie

**Dekoder przeniesiony: 1812 linii biblioteki pisanej ręcznie (bez testów) plus 1272 linie tablic
generowanych z przewodnika AMD; 15 ustaleń przeglądu (14 poprawionych, 1 usunięte).**

**Korpus LLVM: 20 724 instrukcje, 20 721 zgodnych, 3 różne.** Te 3 to przypadki, w których tekst
LLVM jest stratny, a nasz zostaje.

**Prawdziwe shadery: 2401 instrukcji zdekodowanych, 0 nieznanych.**

- **Typowany dekoder:**
  - `decode(&[u32]) -> Result<Instruction, DecodeError>` zwraca format, opcode, pola typowane per
    format i długość w dwordach;
  - `decode_all` przechodzi cały program;
  - każdy z 17 formatów GFX7: SOP2, SOPK, SOP1, SOPC, SOPP, SMRD, VOP2, VOP1, VOPC, VOP3 (a/b),
    VINTRP, DS, MUBUF, MTBUF, MIMG, EXP, FLAT;
  - stałe inline, literały (także SMRD-literal CI, `s_setreg_imm32_b32`, K w
    `v_madmk/madak`) i wszystkie kody operandów;
  - błąd ma nazwę:
    - `Empty`, `ReservedEncoding`, `UnknownOpcode`, `Truncated`;
    - `ReservedOperand`, `LiteralNotAllowed`, `ReservedExportTarget`;
  - nie ma wartości „nieznana instrukcja” ani domyślnego zera za brakujący dword.
- **Tablice opcodów** (1189 instrukcji) generowane z przewodnika AMD *Sea Islands Series
  Instruction Set Architecture* (grudzień 2013), rozdział 13. Wyjątek: 4 poprawki potwierdzone
  zarówno przez LLVM, jak i przez Mesa ACO (niżej).
- **Disasembler w składni LLVM** (`_e32`/`_e64`, zakresy rejestrów, modyfikatory, `s_waitcnt`,
  `sendmsg`, `hwreg`, formaty buforów, `swizzle`).
- **Wyrocznia LLVM** (MEASURED): LLVM 21.1.8 z Homebrew (`llvm@21`), `llvm-mc -triple=amdgcn
  -mcpu=gfx701`.
  - LLVM nie umie disasemblować GFX6/7 (`LLVM ERROR: disassembly not yet supported for
    subtarget`, MEASURED także dla `bonaire`). Korpus powstaje więc odwrotnie: generator pisze
    asembler dla każdego opcodu w wielu kształtach i szerokościach operandów, LLVM przyjmuje albo
    odrzuca każdą linię i wypisuje tekst kanoniczny z kodowaniem.
  - Test wymaga, by nasz dekoder dał długość LLVM, a nasz disasembler dokładnie tekst LLVM.
  - LLVM przyjął 1185 z 1189 opcodów.
  - Liverpool w LLVM: LLVM nie zna nazwy „Liverpool”. `gfx701` to w LLVM „hawaii”. Kodowanie
    GFX7 jest wspólne dla `gfx700`–`gfx705`; w tym `bonaire`, którego używa korpus unemups4.
- **Mesa ACO** (`aco_opcodes.py`, `fbae286fd75`): 1052 numery GFX7 zgodne z naszymi tablicami.
  Różnice to tylko zmiany nazw (`v_add_co_u32` w miejsce `v_add_i32`) i 3 wpisy wyjaśnione niżej.
- **Prawdziwe shadery:**
  - korpus unemups4 (własny, bez danych Sony): 116 programów `.code.bin` i 87 opakowań `.sb`,
    2401 instrukcji, 142 różne opcody, 0 błędów;
  - shaderów z gier nie ma lokalnie: przechwycenia Celeste i LN to bufory poleceń, kodu shaderów
    nie zawierają.

## Pochodzenie i licencja

- **Źródło portu:** unemups4 w commicie `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gcn/src/decoder.rs` (1020 l.), `inst.rs` (332), `operand.rs` (251),
    `opcodes.rs` (2406), `disasm.rs` (974);
  - testy `crates/gcn/tests/decode.rs` i testy w tych plikach;
  - korpus `crates/gcn/tests/corpus` czytany w miejscu.
- **Co przeszło z unemups4:**
  - podział formatów po bitach kodowania;
  - pola i rozmiary per format;
  - SMRD-literal CI;
  - stała K w `madmk`/`madak`;
  - lista VOP3b (zgodna z naszą);
  - 248 nazwanych stałych opcodów (wszystkie numery zgodne z przewodnikiem, MEASURED);
  - testy (`tests/from_unemups4.rs`, 14; oczekiwany tekst w składni LLVM).
- **Co jest nowe:**
  - tablice z przewodnika;
  - wszystkie typowane pola;
  - nazwane błędy;
  - disasembler LLVM;
  - wyrocznie LLVM i ACO.
- **Licencja:**
  - unemups4: właściciel licencjonuje na BSD-2-Clause przez ten port (zapis u koordynatora);
  - przewodnik AMD jest czytany w miejscu (`oracles/amd/ci-isa.pdf` w unemups4) przez poppler
    `pdftotext`; do repozytorium trafiają tylko numery i nazwy instrukcji (fakty) z notą o źródle
    w `src/opcodes.rs`;
  - `tests/data/aco_gfx7.txt` (dane z `aco_opcodes.py`, MIT, Valve Corporation) niesie notę MIT;
  - `tests/data/llvm_corpus.txt` i `llvm_names.txt` to wyjście narzędzia LLVM (kodowania i tekst),
    nie kod LLVM.

## Źródła prawdy

| Fakt | Źródło |
|---|---|
| Formaty, bity `ENCODE`, położenie pól, kody operandów | AMD Sea Islands ISA, rozdz. 13 (READ) |
| Numery i nazwy opcodów | jw., rozdz. 13; rodziny VOPC z tabeli bazy i przesunięcia; poprawki niżej |
| Długości, pola i tekst każdej formy | LLVM 21.1.8 `llvm-mc -mcpu=gfx701 -show-encoding` (MEASURED, korpus) |
| Numery GFX7 | Mesa ACO `aco_opcodes.py` (MEASURED, `tests/tables.rs`) |
| `flat_scratch_lo/hi` = kody 104/105 | LLVM (przewodnik: „reserved”) |

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `decoder.rs` `decode_one`/`unknown()`, `Inst::Unknown`; `lib.rs` („unrecognized encoding becomes Inst::Unknown … the walk continues”) | Nieznane kodowanie lub opcode to wartość, a przejście idzie dalej o 1 albo 2 dwordy | **poprawione**: `DecodeError::{ReservedEncoding, UnknownOpcode}`; `decode_all` zatrzymuje się na pierwszym błędzie i podaje jego offset |
| 2 | `decoder.rs` `0b110111 => unknown_two_dwords` | FLAT (GFX7, `[31:26] = 110111`) traktowany jako nieznany | **poprawione**: format FLAT, 46 opcodów, wszystkie pola |
| 3 | `operand.rs` `decode_src` | 104/105, 108–123 (TBA/TMA/TTMP), 251/252 (VCCZ/EXECZ), 254 (LDS direct) jako `Raw` | **poprawione**: nazwane operandy (104/105 jak w LLVM: `flat_scratch_lo/hi`) |
| 4 | `operand.rs` (`other => Operand::Raw`) | Kody zarezerwowane (125, 209–239, 248–250, 254 w polu skalarnym) bez błędu | **poprawione**: `ReservedOperand` |
| 5 | `decoder.rs` `decode_vop3` | Kod 255 w VOP3 dawał `Literal(0)` bez czytania dworda. GFX7 nie ma literału w VOP3 (LLVM: „literal operands are not supported”) | **poprawione**: `LiteralNotAllowed` |
| 6 | `decoder.rs` SOPK | `s_setreg_imm32_b32` ma literał 32-bit; unemups4 liczył 1 dword, więc kolejna instrukcja była zła | **poprawione** |
| 7 | `decoder.rs` (`words.get(..).unwrap_or(0)` w literałach, VOP3 w1, DS, MUBUF, MIMG, EXP, K) i `decode_all` (przycinanie `size_dwords`) | Brakujący dword czytany jako 0, a rozmiar przycinany po cichu | **poprawione**: `Truncated { format, need, have }` |
| 8 | `decoder.rs` `decode_smrd` | Literał SMRD tylko przy `words.len() >= 2`, w przeciwnym razie offset 0xFF jako zwykły immediate | **poprawione**: `Truncated` |
| 9 | `decoder.rs` `decode_vop2` | `v_readlane_b32`/`v_writelane_b32`: pola VDST/VSRC1 z kodem SGPR dekodowane jako VGPR | **poprawione**: kody skalarne dla tych pól |
| 10 | `inst.rs` `Mubuf`/`Mtbuf`/`Mimg` | Brak pól GLC, SLC, TFE, LDS (bufory) oraz GLC, SLC, R128, TFE, LWE (MIMG) | **poprawione**: wszystkie pola z przewodnika |
| 11 | `decoder.rs` `decode_mubuf` | SOFFSET = 255 zostawał jako `Raw(255)` | **poprawione**: `LiteralNotAllowed` |
| 12 | `inst.rs` `ExportTarget::Raw` | Cele 10, 11, 16–31 to wartość | **poprawione**: `ReservedExportTarget` |
| 13 | `opcodes.rs` | 248 nazwanych stałych z 1189 opcodów GFX7 (21%). Numery zgodne, nazwy w stylu LLVM (`v_cmp_ne_i32`) | **poprawione**: pełne tablice z przewodnika |
| 14 | `disasm.rs` | Własna składnia: bez `_e32`/`_e64`, 64-bit jako pojedynczy rejestr (`s_mov_b64 s0, exec_lo`), baza `s_buffer_load` jako para (`s[0:1]`; to V#, cztery SGPR) | **poprawione**: składnia LLVM, sprawdzona korpusem |
| 15 | `decoder.rs` `TRACE_ENV`, `trace_enabled`, `tracing::info!` | Śledzenie sterowane zmienną środowiskową w dekoderze | **usunięte** (dekoder jest czysty; śledzenie należy do wołającego) |

Liczba: 15 ustaleń; poprawione 1–14 (14); usunięte 15 (1).

### Różnice przewodnika AMD względem LLVM i ACO

Każda poprawka ma potwierdzenie obu kompilatorów. Oba działają na sprzęcie GFX7.

| Miejsce w przewodniku | Przewodnik | LLVM 21 i ACO | Decyzja |
|---|---|---|---|
| MIMG, rozdz. 12 i 13 | `IMAGE_GATHER4_L/B/B_CL/LZ/C/C_CL` = 66–71 | 68–73. ACO ma przy tym komentarz „following instructions have different opcodes according to ISA sheet” | numery LLVM/ACO (MEASURED: korpus, `tests/tables.rs`) |
| DS, rozdz. 12 i 13 | `DS_WRITE_SRC2_B32/B64` = 140/204 | 141/205 | numery LLVM/ACO |
| VOP3, rozdz. 13 | Brak form VOP3 dla nowości CI w VOP1 (`V_TRUNC/CEIL/RNDNE/FLOOR_F64`, `V_LOG/EXP_LEGACY_F32`) | VOP1 + 384 | dodane |
| VOP3b, rozdz. 13 | `V_MAD_U64_U32`/`V_MAD_I64_I32` nie na liście VOP3b, choć opis mówi `{vcc_out,D.u64}` | układ VOP3b | VOP3b |
| VOPC, rozdz. 12 i 13 | Porównania całkowite `LG`, `TRU` | LLVM: `ne`, `t` (unemups4 też `ne`) | nazwa z przewodnika w tablicy, pisownia LLVM w disasemblerze |
| Kody 104/105 | „reserved” | LLVM: `flat_scratch_lo/hi` | jak LLVM |
| MUBUF, rozdz. 13 | pole `OP` opisane jako `[15:8]` | `[24:18]` (LLVM, ACO, unemups4) | `[24:18]` (literówka przewodnika) |
| DS 24 w tekście PDF | `DS_GWS_SEMA_RELEASE_ALLGDS` | `ds_gws_sema_release_all` | artefakt ekstrakcji, poprawiony w generatorze |

Zostawione bez zmian (MEASURED):

- LLVM nie przyjmuje 4 opcodów z przewodnika:
  - VOP3 `v_readlane_b32` (257), `v_writelane_b32` (258), `v_readfirstlane_b32` (386): LLVM ma
    te instrukcje tylko jako VOP1/VOP2 („e64 variant of this instruction is not supported”);
  - `ds_condxchg32_rtn_b128` (253).
- ACO ma 3 wpisy, których nie mamy:
  - `s_mov_fed_b32` (SOP1 53; nie ma go ani przewodnik, ani LLVM dla GFX7);
  - VOP3 288/289 (`v_madmk/madak_f32`): ACO numeruje każdy VOP2 mechanicznie, a te nie mają formy
    VOP3.

### Pokrycie

| Format | Opcody (przewodnik + poprawki) | Przyjęte przez LLVM | W ACO GFX7 | Instrukcje w korpusie LLVM |
|---|---|---|---|---|
| SOP2 | 43 | 43 | 43 | 1535 |
| SOPK | 20 | 20 | 20 | 66 |
| SOP1 | 48 | 48 | 49 | 965 |
| SOPC | 17 | 17 | 17 | 521 |
| SOPP | 26 | 26 | 26 | 144 |
| SMRD | 13 | 13 | 13 | 85 |
| VOP2 | 50 | 50 | 41 | 534 |
| VOP1 | 65 | 65 | 65 | 650 |
| VOPC | 196 | 196 | 132 | 1862 |
| VOP3 | 365 | 362 | 303 | 7785 |
| VINTRP | 3 | 3 | 3 | 15 |
| DS | 140 | 139 | 140 | 2639 |
| MUBUF | 56 | 56 | 56 | 974 |
| MTBUF | 8 | 8 | 8 | 144 |
| MIMG | 92 | 92 | 92 | 2448 |
| EXP | 1 | 1 | 1 | 104 |
| FLAT | 46 | 46 | 46 | 253 |
| **Razem** | **1189** | **1185** | 1055 | **20 724** |

Każda instrukcja korpusu dekoduje się z długością LLVM. 20 721 disasembluje się dokładnie do
tekstu LLVM. Pozostałe 3 to `ds_swizzle_b32` z offsetem 0x7fff: maski AND, OR i XOR są wszystkie
ustawione i żaden ciąg `swizzle(BITMASK_PERM, ...)` tego nie wyrazi. LLVM pisze `"00000"`, co po
ponownym złożeniu daje offset 0 (MEASURED). My wypisujemy surowy offset.

ACO zna mniej opcodów VOPC i VOP2, bo nie definiuje rodzin `v_cmps*` ani kilku operacji VOP2, a
liczy tylko instrukcje, które generuje. VOP3 w ACO liczy formy mechaniczne.

### Konwencje disasemblera (MEASURED na korpusie)

- **Szerokości rejestrów nie są kodowane.** Wynikają z nazwy instrukcji (`widths::alu`,
  `widths::mem_data`) i są sprawdzone na każdej instrukcji korpusu.
- **Adres MIMG.** Liczba dwordów adresu nie jest zakodowana: sprzęt bierze ją z instrukcji i
  stanu. Wypisujemy ją według konwencji `mimg_addr_dwords`: dwie współrzędne, +1 za `da`, `mip`,
  `o`, `b`, `c`, `l`, `cl`, +4 za `d`/`cd`. LLVM przyjmuje 1–12. Generator korpusu używa tej
  samej konwencji, więc ten jeden szczegół nie jest weryfikowany przez LLVM.
- **Skąd tekst LLVM.** LLVM drukuje część immediate'ów tak, jak je zapisano: offsety skoków SOPP
  i `s_endpgm`. Generator zapisuje je naszą pisownią: skoki ze znakiem, reszta jak drukuje LLVM
  (dziesiętnie do 64, wyżej szesnastkowo).
- **`s_waitcnt`.** Bity spoza trzech liczników są pomijane, jak w LLVM i w sprzęcie.

## API

- `decode(&[u32]) -> Result<Instruction, DecodeError>`.
- `decode_all(&[u32]) -> Result<Vec<(usize, Instruction)>, (usize, DecodeError)>`.
- `Instruction { format, op, body, dwords }` z `name()`; `Body` per format z polami przewodnika.
- `Operand` (SGPR, VGPR, rejestry nazwane, `Int`, `Float`, `Literal`, `Vccz`/`Execz`/`Scc`,
  `LdsDirect`).
- `opcodes::{SOP2, …, FLAT, VOP3B}` i `Format::name(op)`.
- `disasm(&Instruction) -> String`, `disasm::llvm_name`, `disasm::mimg_addr_dwords`.

## Testy (MEASURED)

`cargo test`: 20 testów i 1 ignorowany. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` i `cargo doc` są czyste. Generatory dają identyczne bajty przy ponownym
uruchomieniu (`cmp`).

- `tests/llvm_corpus.rs`: 20 724 kodowania LLVM; wynik per format.
- `tests/tables.rs`:
  - LLVM odrzuca dokładnie 4 opcody;
  - 1052 numery ACO zgodne, z jawną listą aliasów i 3 wyjątkami.
- `tests/errors.rs`:
  - każdy nazwany błąd;
  - 400 000 pseudolosowych strumieni bez paniki, z długością w granicach i niepustym tekstem.
- `tests/from_unemups4.rs` (14).
- `src/operand.rs` (1).
- `tests/shaders.rs` (`#[ignore]`):
  - uruchomienie: `UNEMUPS4=… cargo test --test shaders -- --ignored`;
  - zła ścieżka albo brak zmiennej kończą test błędem.

Odtworzenie:

- tablice: `CI_ISA_PDF=… python3 -I gen/isa_tables.py` (wymaga poppler `pdftotext` z Homebrew i
  `rustfmt`);
- korpus: `LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/llvm_corpus.py`
  (około 1 s);
- ACO: `MESA=~/src/orbis-ports/mesa-ps4 python3 -I oracle/aco_check.py`.

## Otwarte

- **Shadery z gier:** żadnego lokalnie. Krok na Legionie: zrzucić kod VS/PS z adresów
  `SPI_SHADER_PGM_*` (opgpu-drawstate) z działającej gry i przepuścić przez `decode_all`.
- **Druga wyrocznia disasemblera** (CLRX, GPL, tylko jako narzędzie poza repozytorium) potwierdziłaby
  adresy MIMG i konwencje SOPP, których LLVM nie sprawdza.
- **`s_mov_fed_b32`** (ACO: GFX7 0x35): brak w przewodniku i w LLVM. Do sprawdzenia na konsoli.
- **Formy VOP3 `v_readlane`/`v_writelane`/`v_readfirstlane`:** przewodnik je wymienia, LLVM nie.
  Do sprawdzenia, czy sprzęt je przyjmuje.
