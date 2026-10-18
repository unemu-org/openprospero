# Port z unemups4: analiza przepływu sterowania GCN (`graphics/gcn`, moduł `cfg`)

Szósty fragment portu runtime GPU (`op-bmr.7`, ADR-008). Leży między dekoderem (fragment 5) a
interpreterem i rekompilatorem GCN→SPIR-V. Data: 2026-10-17. Gałąź `port/gcn-cfg` od `7fdd8c6`.
Moduł `cfg` w crate `opgpu-gcn` (Rust, BSD-2-Clause, bez zależności, bez `unsafe`).

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, LLVM 21.1.8, kod unemups4 skompilowany poza repo);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek albo wiedza nieczytana w tej sesji.

## Wynik w skrócie

**Moduł przeniesiony: 1852 linie (`src/cfg/*.rs`, w tym 50 linii testów jednostkowych); 18
ustaleń przeglądu (14 poprawionych, 4 usunięte lub zmienione).**

**Korpus unemups4: 203 programy, 203 ustrukturyzowane, 0 odrzuconych** (MEASURED).

Pozostałe testy (MEASURED):

| Korpus | Programy | Wynik |
|---|---|---|
| unemups4 (`crates/gcn/tests/corpus`, `.code.bin` i `.sb`) | 203 | 203 ustrukturyzowane |
| LLVM 21.1.8 `llc -mcpu=gfx701`: 9 ręcznych IR i 150 losowych | 159 | 159 ustrukturyzowanych |
| ręczne programy `.s` (każda forma skoku i zagnieżdżenia) | 50 | 31 drzew zgodnych z oczekiwanym, 19 nazwanych błędów zgodnych z oczekiwanym |
| losowy kod (property test) | 20 000 | 8594 ustrukturyzowane, reszta to nazwane błędy |

Dla porównania (MEASURED): kod `cfg.rs` z unemups4, skompilowany w scratchpadzie bez zmian,
strukturyzuje 59 ze 159 programów LLVM (65 po `fold_exec_rooted_scc`). Odrzuca 90 jako
`IrreducibleLoop`, choć są redukowalne.

Dla każdego ustrukturyzowanego programu z korpusów LLVM, ręcznego i losowego drzewo regionów
przechodzi test równoważności śladów (MEASURED): dla 4 do 64 ziaren losowych wyników skoków
przejście po drzewie odwiedza dokładnie te same bloki w tej samej kolejności co przejście po CFG.

## Co jest w module

- **`Program::build(code, Kind)`:**
  - zasięg programu przez rekurencyjne przejście od offsetu 0 (dekodowane jest tylko to, do czego
    dochodzi sterowanie);
  - bloki podstawowe i terminatory: `Fall`, `Jump`, `Branch{cond, taken, fall}`,
    `Call{ret, target, next}`, `End`, `Return{pair}`;
  - `Kind::Shader` albo `Kind::Subroutine` (shader fetch GNM).
- **`Graph::of`:** poprzednicy, RPO, dominatory (Cooper, Harvey, Kennedy 2001), krawędzie
  cofające się w DFS.
- **`structurize(&Program) -> Structure`:**
  - drzewo `Region`: `Block`, `Seq`, `If{header, cond, taken, fall, merge}`,
    `Loop{header, body, continue_block, merge}`, `Break`, `Continue`;
  - lista pętli;
  - lista bloków emitowanych drugi raz (`duplicated`);
  - `Region::describe` daje zwartą postać tekstową do testów.
- **`check_call(caller, block, callee)`:** czy podprogram pasuje do miejsca wywołania.
- **`exec::scalar_writes(&Instruction)`:** które rejestry skalarne i SCC instrukcja może zapisać.
- **`exec::scc_mask_tests(&Program)`:** które `s_cbranch_scc0/1` testują pustość maski
  wywiedzionej z EXEC (fakt, bez przepisywania CFG).
- **`CfgError`:** każdy kształt spoza modelu ma nazwę i miejsce, a `reason()` służy do zliczania.
  - Budowa programu:
    - `Decode`, `TargetOutOfRange`, `Overlap`, `RunsOffEnd`;
    - `Unsupported{ForkJoin, DebugBranch, Trap, IndirectJump, NestedCall, EndInSubroutine,
      PcOperand}`.
  - Struktura:
    - `Irreducible`, `LoopWithoutExit`, `LoopExits`;
    - `Unstructured{CrossEdge, Escape, Duplication}`.
  - Wywołanie: `Call{NotACall, NotASubroutine, ReturnPair, Clobbered}`.

## Pochodzenie i licencja

- **Źródło portu:** unemups4 w commicie `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gcn/src/cfg.rs` (2343 l.) i `fetch_call.rs` (323 l.);
  - dla kontekstu: wywołania w `interp.rs` (`execute`, `run_region_tree`, `run_if_region`,
    `run_loop_region`) i `recompile.rs`.
- **Licencja:** port na BSD-2-Clause przez właściciela (zapis u koordynatora).
- **Co przeszło z unemups4:**
  - podział na bloki;
  - typ drzewa regionów (`Block/Seq/If/Loop/Break/Continue`);
  - scalanie wyboru przez post-dominator;
  - pętle naturalne przez dominację;
  - definicja „maski wywiedzionej z EXEC” (port bez zmian reguł);
  - kształt wywołania shadera fetch (`s_swappc_b64` / `s_setpc_b64` przez parę SGPR).
- **Testy unemups4 przeniesione:** 31 testów z `cfg.rs`. Trzy testy `branch_target_*` są testem
  jednostkowym w `src/cfg/mod.rs`. Pozostałe 28 to programy `tests/data/cfg/*.s` złożone przez
  llvm-mc; każdy plik podaje w nagłówku nazwę testu unemups4. Testy
  `fetch_call.rs` są w `call.s`, `fetch*.s` i w teście korpusu.
- **Wyrocznie i dane:**
  - LLVM 21.1.8 (Homebrew `llvm@21`): `llc` kompiluje IR do GFX7 (`-mcpu=gfx701`), `llvm-mc`
    składa, `llvm-objcopy` wyciąga `.text`;
  - `tests/data/cfg_corpus.txt` to wyjście tych narzędzi z naszych źródeł (`.s`, `.ll`, losowe
    IR z `oracle/cfg_corpus.py`, ziarno 20261017);
  - regeneracja daje identyczne bajty (MEASURED: `cmp`).
- **Mesa ACO** (`fbae286fd75`) tylko czytane (READ); ACO nie było uruchamiane.

## Model maszyny (READ: przewodnik AMD Sea Islands ISA, 2013)

- **3.2:** „Branches jump to (PC_of_the_instruction_after_the_branch + offset)”. Rozdział 12:
  `PC = PC + signext(SIMM16 * 4) + 4`. SOPP ma jeden dword, więc w dwordach cel to
  `offset + 1 + simm16` (`branch_target`).
- **3.3:** EXEC „does not affect scalar execution or branches”. Skok jest decyzją całej fali.
  Rozbieżność wątków wyraża się wyłącznie zapisami do EXEC. CFG w module jest więc CFG fali, a
  każdy `Cond` jest własnością fali.
- **Rozdział 12, warunki:**
  - `s_cbranch_vccz`: „if(VCC == 0)”;
  - `s_cbranch_execz`: „if(EXEC == 0)”;
  - `s_cbranch_scc0`: „if(SCC == 0)”;
  - tabela 3.1: VCCZ to „VCC is zero”.

  Warunek VCCZ to cały 64-bitowy VCC, nie `VCC & EXEC`. Po `V_CMP` to bez różnicy, bo sekcja
  3.9 mówi `VCC[n] = EXEC[n] & test`. Różnica pojawia się po skalarnym zapisie VCC.
- **4.2 i rozdział 12:**
  - `S_SETPC_B64`: „PC = S0.u”;
  - `S_SWAPPC_B64`: „D.u = PC + 4; PC = S0.u”;
  - `S_GETPC_B64` nie jest skokiem;
  - `S_CBRANCH_G_FORK/I_FORK/JOIN` używają stosu w SGPR (rozdz. 4, „Arbitrary Divergent
    Control Flow”: „intended for more complex, irreducible control flow graphs”);
  - `S_CBRANCH_CDBG*` zależą od bitów debuggera;
  - `S_TRAP` i `S_RFE_B64` to wejście do procedury pułapki i powrót z niej.
- **Zapisy SCC:** na podstawie opisów instrukcji SALU w rozdziale 12. Lista instrukcji, które
  SCC nie piszą, jest w `exec.rs`; wyciągnięto ją skryptem z tekstu przewodnika (READ).

## Zasięg programu i wywołania

- **Zasięg:** GNM podaje adres, nie długość, a za kodem bywają dane (`s_getpc_b64` pozwala
  czytać własny kod). Dlatego zasięg wyznacza przejście rekurencyjne.
  - Zatrzymuje się na `s_endpgm`, `s_branch` (po dopisaniu celu) i `s_setpc_b64` w podprogramie.
  - Bajty, do których nie prowadzi żadna ścieżka, nie są dekodowane.
  - `data_after_end.s` (MEASURED): martwe słowo `0xffffffff` między ramionami i słowo
    `0xbf9b0000` za końcem nie dekodują się, a program buduje się; `extent` 6, 1 martwy dword.
- **Wywołanie (READ: `fetch_call.rs`):** GNM wywołuje shader fetch przez
  `s_swappc_b64 s[0:1], s[0:1]`, a fetch wraca przez `s_setpc_b64 s[0:1]`.
  - Moduł modeluje to jako `Terminator::Call` z następnikiem w następnej instrukcji. Kod
    wywoływany nie jest częścią programu: jego adres to dane.
  - Podprogram (`Kind::Subroutine`) kończy się `Return` i nie może ani wywoływać (`NestedCall`),
    ani kończyć fali (`EndInSubroutine`).
  - `check_call` sprawdza, że każdy powrót czyta parę, w którą wywołanie zapisało adres, i że
    podprogram tej pary nie nadpisuje.
  - MEASURED: `inline_fetch_vs` i `inline_multi_fetch_vs` z korpusu unemups4 pasują do
    `fetch_pos_vs`.

## Strukturyzacja: zasady i źródła

Cel to strukturalny przepływ SPIR-V (specyfikacja 2.11, „Structured Control Flow”; ASSUMED, nie
czytane w tej sesji):

- wybór ma nagłówek i blok scalenia;
- pętla ma nagłówek, blok kontynuacji i blok scalenia;
- konstrukcję można opuścić przez `break`, `continue` albo zakończenie programu.

Zasady w kodzie:

1. **Pętle.**
   - Pętle są naturalne w redukowalnym CFG: każda krawędź cofająca się w DFS musi iść do bloku,
     który dominuje jej źródło. W przeciwnym razie błąd `Irreducible`.
   - Krawędzie wsteczne do jednego nagłówka tworzą jedną pętlę.
   - Pętla może zaczynać się na wejściu programu.
2. **Scalenie pętli.**
   - Scalenie to jedyny cel wyjścia, który nie kończy programu.
   - Wyjścia do bloków kończących program są terminalnymi ramionami w ciele pętli.
   - Gdy wszystkie wyjścia kończą program, scaleniem jest ten blok, do którego prowadzi
     zatrzask.
   - Gdy jest kilka kontynuujących wyjść, scaleniem jest to, do którego prowadzą wszystkie
     pozostałe, bez wchodzenia do pętli. Te pozostałe ścieżki to ogony wyjścia, wykonywane przed
     `break`.
   - W pozostałych przypadkach błąd `LoopExits`.
3. **Blok kontynuacji.** Jest nim jedyny zatrzask (różny od nagłówka), który prowadzi tylko do
   nagłówka albo scalenia. Przy kilku zatrzaskach każda krawędź wsteczna to `Continue` prosto do
   nagłówka.
4. **Scalenie wyboru:** kolejno trzy próby (`Pass`), na grafie przyciętym do bieżącej
   konstrukcji. Krawędzie do nagłówka, bloku kontynuacji i scalenia pętli idą do wirtualnego
   wyjścia.
   - **(a)** Najbliższy post-dominator, gdy pominięte są krawędzie do bloków kończących program
     oraz `break`/`continue`. Daje miejsce, w którym spotykają się ścieżki idące dalej.
   - **(b)** Najbliższy post-dominator, gdy pominięte są tylko wczesne wyjścia (blok kończący
     program, którego nagłówek nie dominuje) i bloki, z których nie da się dojść do końca
     regionu.
   - **(c)** Pierwszy w RPO blok osiągalny z obu ramion.
   - Bez wyniku: oba ramiona kończą się `break`, `continue` albo końcem programu, a wybór nie ma
     scalenia.
5. **Każdy blok należy do jednego regionu.** Wyjątek to ogon: blok osiągnięty z drugiego
   regionu, z którego każda ścieżka dochodzi do końca bieżącego regionu, do końca programu albo
   do `break`/`continue`, bez nagłówka pętli. Taki ogon jest emitowany drugi raz.
   - To rozszczepienie węzłów w acyklicznej części grafu, więc jest dokładne.
   - Pętli nigdy się nie powiela (`CrossEdge`).
   - Limit powielenia: 4× liczba instrukcji programu (`Duplication`).
   - MEASURED: 35 ze 159 programów LLVM ma powielony ogon; łącznie 179 z 7001 instrukcji, w
     jednym programie najwyżej 0,26×.

Dlaczego te kształty występują (MEASURED na wyjściu `llc` 21.1.8; READ w ACO):

- **LLVM układa bloki pętli „obrócone”:** wejście `s_branch` do testu na dole, ciało powyżej.
  Bloki if/else stoją w pamięci w odwrotnej kolejności (`llc_early_return`).
- **LLVM `kill`:** każde miejsce skacze `s_cbranch_scc0` do jednego wspólnego bloku
  `s_mov_b64 exec, 0; exp null; s_endpgm` (`llc_kill`, `kill_shared.s`).
- **LLVM `s_cbranch_execz`:** z jednego ramienia potrafi skoczyć do drugiego ramienia albo do
  wspólnego ogona (losowe programy; przykład `random_001`).
- **ACO** (`aco_isel_cfg.cpp`):
  - wybór rozbieżny: `begin_divergent_if_then` → blok „invert” → `end_divergent_if`;
  - pętla ma jedno wyjście `loop_exit` (`begin_loop`, `end_loop`);
  - `break` jednolity skacze wprost do wyjścia, rozbieżny przez blok `break`
    (`emit_loop_break`).
- **ACO** (`aco_lower_branches.cpp`):
  - `try_rotate_latch_block` obraca pętlę i dodaje `s_branch` z bloku przed pętlą;
  - `try_merge_break_with_continue` daje test `s_andn2_b64 ...; s_cbranch_scc0` wewnątrz pętli
    (`scc_loop.s`);
  - `can_remove_branch` usuwa skoki `execz` nad krótkimi blokami.

  Kod ACO nie był uruchamiany; krok na Legionie niżej.
- **Nazwy przebiegów LLVM** (`StructurizeCFG`, `SILowerControlFlow`) jako źródło kształtów:
  ASSUMED. Sprawdzone jest wyjście, nie źródła.

## Model EXEC (`exec.rs`)

unemups4 wpisał decyzję jednego wywołania (per-invocation) w CFG. `fold_exec_rooted_scc`
zamienia `s_cbranch_scc*`, którego SCC to „maska wywiedziona z EXEC ≠ 0”, na skok bezwarunkowy
do krawędzi „maska niepusta”, i robi to przed strukturyzacją.

Uzasadnienie w komentarzu unemups4 jest wnioskiem o rekompilatorze, nie faktem o sprzętcie
(ASSUMED): ścieżka ogólna kompilatora jest poprawna dla każdego pasa, więc wybór krawędzi jest
nieobserwowalny.

Tu zostaje sam fakt: `scc_mask_tests` z tą samą definicją „wywiedzenia”. Rekompilator może go
użyć, interpreter nie musi. Strukturyzacja tego nie potrzebuje: `kill_shared.s` i
`discard_overlap.s`, które unemups4 strukturyzował tylko po przepisaniu, tu strukturyzują się bez
zmian.

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| 1 | `cfg.rs` `build_cfg` (`end_index`) i `decode_all` z `Inst::Unknown` | Kod dekodowany liniowo od 0, koniec zgadywany („pierwszy `s_endpgm` za najdalszym celem w przód”). Nieznane słowa i dane idą do bloków. MEASURED: `decode_error.s` przechodzi | **poprawione**: przejście rekurencyjne, `Decode` w osiągalnym kodzie |
| 2 | `cfg.rs` `Terminator::Return` („`s_endpgm` or end of stream”), `fall: usize::MAX` | Koniec strumienia traktowany jak `s_endpgm`, a `s_cbranch` na końcu ma „nieosiągalny” fall. MEASURED: `runs_off_end.s` przechodzi | **poprawione**: `RunsOffEnd` |
| 3 | `cfg.rs` `classify_terminator` | `s_cbranch_g_fork/i_fork/join`, `s_cbranch_cdbg*`, `s_trap`, `s_rfe_b64`, `s_setpc_b64` w shaderze, `s_swappc_b64` (bez splotu) i zły operand PC to zwykłe instrukcje. MEASURED: 10 takich programów `.s` przechodzi jako kod liniowy | **poprawione**: `Unsupported{…}` |
| 4 | `cfg.rs` `validate_target` | Cel w środku instrukcji zgłaszany jako `TargetOutOfRange`; cel ujemny zgłaszany jako `target: 0`. MEASURED: `overlap.s`, `negative_target.s` | **poprawione**: `Overlap{offset}`, dokładny cel |
| 5 | `cfg.rs` `analyze_loops` (`off(v) <= off(u)`) | Krawędź „wsteczna w pamięci”, której cel nie dominuje źródła, odrzucana jako nieredukowalna. Pętle obrócone i odwrócony układ if/else są redukowalne. MEASURED: 90 ze 159 programów LLVM odrzuconych (`IrreducibleLoop`), w tym `llc_early_return` bez żadnej pętli; `rotated_loop.s` | **poprawione**: DFS i dominacja |
| 6 | `cfg.rs` `analyze_loops` (`header == 0`) | Nagłówek pętli na wejściu programu odrzucany („no pre-header”). To ograniczenie emisji SPIR-V, nie CFG | **usunięte** (`loop_at_entry.s`) |
| 7 | `cfg.rs` `analyze_loops` (`seen_headers`) | Dwa zatrzaski jednego nagłówka odrzucane. Drzewo z liśćmi `Continue` wyraża je wprost | **poprawione** (`two_latches.s`) |
| 8 | `cfg.rs` `Region::Loop` | Brak bloku kontynuacji: zatrzask osiągany dwiema ścieżkami jest `NonStructured`. MEASURED: `scc_loop.s` (kształt ACO); pętle LLVM | **poprawione**: `continue_block` |
| 9 | `cfg.rs` `analyze_loops` (wyjścia) | Wyjście do bloku kończącego program liczone jako drugie scalenie. MEASURED: `loop_exit_to_end.s`, `llc_kill_in_loop` | **poprawione**: terminalne ramiona i ogony wyjścia |
| 10 | `cfg.rs` `build_region` | Wczesny koniec w ramieniu i wspólny blok `kill` dają `NonStructured`, chyba że skok SCC zostanie przepisany. MEASURED: `kill_shared.s`, `discard_overlap.s`, `cross_edge_dup.s` odrzucone | **poprawione**: trzy próby scalenia i dokładne powielanie ogonów |
| 11 | `cfg.rs` `fold_exec_rooted_scc` | Przepisuje wspólny CFG decyzją rekompilatora (argument ASSUMED) przed strukturyzacją; interpreter dostaje inny program niż rekompilator | **zmienione**: fakt `exec::scc_mask_tests`, bez przepisywania |
| 12 | `cfg.rs` `fold_exec_rooted_scc` | Każdy program z krawędzią wsteczną w pamięci jest pomijany (zwraca 0). MEASURED: `scc_loop.s` niewidoczny | **poprawione**: punkt stały na całym CFG |
| 13 | `cfg.rs` `mask_transfer` | Zbiór zapisów pomija SGPR-y celu `v_readfirstlane_b32`/`v_readlane_b32` (dekoder unemups4 czyta je jako VGPR, ustalenie 9 z przeglądu dekodera); `s_movreld` traktowany jak zapis `sdst`, nie dowolnego SGPR | **poprawione**: `scalar_writes` z typowanego dekodera, sprawdzone na `writes.s` (31 instrukcji) |
| 14 | `fetch_call.rs` `resolve_fetch_call` | Splot wstawia kod fetch i numeruje offsety od nowa. Skoki programu głównego przez miejsce wywołania mają `simm16` liczone od starego układu, więc ich cel przesuwa się o długość kodu fetch minus 1 (READ, arytmetyka) | **poprawione**: bez splotu; `Terminator::Call` |
| 15 | `fetch_call.rs` `is_fetch_return` | `s_swappc_b64` w kodzie fetch przyjmowany jako powrót (wywołanie zagnieżdżone wzięte za powrót) | **poprawione**: `NestedCall` |
| 16 | `fetch_call.rs` `resolve_fetch_call` | Nie sprawdza, że powrót czyta parę zapisaną przez wywołanie ani że fetch jej nie nadpisuje; kod za pierwszym powrotem znika bez słowa | **poprawione**: `check_call` (`ReturnPair`, `Clobbered`), `Kind::Subroutine` |
| 17 | `fetch_call.rs` (`MultipleCalls`, „RE'd from the 5 real Celeste VS”) | Reguła „dokładnie jedno `s_swappc_b64`” z pięciu shaderów jednej gry siedzi w warstwie wspólnej | **usunięte** z CFG (dowolna liczba wywołań; liczba to decyzja warstwy GNM) |
| 18 | `cfg.rs` `CfgError::UnsupportedCondBranch`, `TermKind::Cond{cond: None}` | Martwy kod: nic go nie wytwarza | **usunięte** |

Liczba: 18 ustaleń. Poprawione: 1–5, 7–10, 12–16 (14). Usunięte lub zmienione: 6, 11, 17, 18 (4).

Skróty i kształty z gier (MEASURED, `grep` po `LN`, `Celeste`, `task-`):

- w `cfg.rs` gry występują tylko w komentarzach i testach („LN 0x91658ba00 shape”, „LN's
  composite shader”);
- kod nie ma gałęzi zależnych od gry;
- jedyna reguła wzięta z jednej gry to nr 17.

## Uwagi do podziału interpreter/rekompilator (zakres 4)

1. **Interpreter unemups4 nie wykonuje CFG, tylko drzewo regionów** (READ: `interp.rs`
   `execute` woła `build_cfg` i `structurize`, potem `run_region_tree`).
   - W `run_if_region` skok `s_cbranch_vcc*` rozdziela pasy: ramię „taken” dostaje
     `exec & !vcc`, „fall” resztę.
   - Sprzęt robi co innego: skok jest decyzją fali (3.3: EXEC „does not affect ... branches”),
     więc wykonuje się jedno ramię z pełnym EXEC.
   - Do tego VCCZ liczone jest jako `(vcc & exec) == 0`, a przewodnik mówi `VCC == 0`.
   - Komentarz unemups4 sam opisuje wynikającą asymetrię VCC („KNOWN ASYMMETRY”).
   - Ponieważ interpreter i rekompilator dzielą `structurize`, test różnicowy nie może wykryć
     błędu strukturyzacji.

   **Propozycja:** interpreter wykonuje falę po `cfg::Program` (PC, bloki, `Terminator`, warunki
   całej fali) i nie używa `structurize`. Rekompilator używa `structurize` i sam obniża EXEC do
   modelu jednego wywołania. Wtedy test różnicowy niezależnie sprawdza strukturyzację i
   obniżenie. W tym porcie odpowiednikiem strukturalnym jest test równoważności śladów
   (`tests/cfg_support`).
2. **Decyzje jednego wywołania należą do rekompilatora.** Dotyczy to `fold` SCC i „statycznego
   EXEC” (`s_cbranch_execz` nigdy niebrany), nie wspólnego CFG. CFG podaje fakty
   (`scc_mask_tests`, `scalar_writes`).
3. **Wywołania:**
   - interpreter wykonuje osobny `Program` podprogramu w miejscu `Call`;
   - rekompilator wstawia go w region albo emituje jako funkcję SPIR-V;
   - splot strumieni instrukcji (unemups4) przestawia cele skoków (ustalenie 14).
4. **Powielone ogony** (`Structure::duplicated`) emituje tylko rekompilator. Interpreter po CFG
   ich nie widzi.

## Testy (MEASURED)

`cargo test`: 28 testów i 2 ignorowane. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` i `cargo doc` (z `-D warnings`) są czyste.

- `tests/cfg.rs`:
  - 50 ręcznych programów z oczekiwanym drzewem albo błędem, w tym duplikaty i `scc_mask_tests`;
  - miejsca błędów;
  - wywołanie fetch;
  - zapisy skalarne (`writes.s`);
  - 159 programów LLVM: struktura, równoważność śladów (32 ziarna), liczba pętli nie większa niż
    w źródle. LLVM usuwa pętle, które dowodzi martwymi (`kill` wszystkich pasów przed nimi):
    247 z 251; sprawdzone `print<loops>` na IR i ręcznie na `random_058`/`random_117`.
- `tests/cfg_props.rs`: 20 000 losowych programów.
  - Zawsze albo `Ok` ze wszystkimi własnościami grafu i drzewa oraz równoważnością śladów, albo
    nazwany błąd.
  - Wynik: 8594 ustrukturyzowane; `target out of range` 3180; `irreducible` 2616;
    `loop without exit` 2403; `overlap` 1652; `loop exits` 911; `decode` 587; `cross edge` 48;
    `fork/join` 6; `runs off end` 3.
  - Własności grafu:
    - każdy blok osiągalny;
    - każda krawędź trafia na granicę instrukcji, która zaczyna blok;
    - instrukcje się nie nakładają.
  - Własności drzewa:
    - każdy blok w drzewie;
    - każde powtórzenie jest na liście `duplicated`;
    - bloki ze skokiem warunkowym tylko jako nagłówki `If`.
- `tests/shaders.rs` (`#[ignore]`, wymaga `UNEMUPS4`): korpus unemups4.
  - 203 programy;
  - 50 z więcej niż jednym blokiem, 2 podprogramy;
  - 59 wyborów, 10 pętli;
  - 2 z powielonym ogonem;
  - 6 skoków SCC testujących maskę EXEC.

Odtworzenie:

- korpus: `LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/cfg_corpus.py` (około 9 s);
- korpus unemups4:
  `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test shaders -- --ignored --nocapture`.

## Otwarte

- **Shadery z gier:** żadnego lokalnie. Krok na Legionie: zrzucić VS/PS/CS z działającej gry
  (adresy `SPI_SHADER_PGM_*`, opgpu-drawstate), przepuścić przez `Program::build` i `structurize`
  i policzyć odrzucenia według `reason()`.
- **Binaria ACO dla GFX7:** krok na Legionie (albo każdej maszynie z Mesą):
  - zbudować testy ACO (`src/amd/compiler/tests`) albo RADV z `ACO_DEBUG`/`RADV_DEBUG=shaders`
    dla GFX7;
  - zrzucić kod;
  - przepuścić przez ten sam test co korpus LLVM.
- **Pętle z kilkoma kontynuującymi wyjściami** (`LoopExits`): wymagają zmiennej strażnika.
  Żaden program LLVM ani korpusu go nie potrzebował.
- **`s_setvskip`:** wyłącza instrukcje wektorowe, ale nie jest skokiem. Moduł traktuje go jak
  zwykłą instrukcję; semantyka należy do interpretera i rekompilatora.
- **`s_sethalt`:** to samo.
