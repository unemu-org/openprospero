# Port z unemups4: rekompilator GCN → SPIR-V, fragment 8c (przepływ sterowania)

Trzeci kawałek portu 8 (`op-bmr.35`; projekt: `docs/research/port-gcn-spirv-design.md`, sekcja 5;
decyzje: rozdział 09, „Shadery”, w tym O-3: lekka analiza jednolitości dla `s_cbranch_vcc*`).
Data: 2026-10-18. Gałąź `port/gcn-spirv-8c` od `570fcb4`. Crate `opgpu-gcn-spirv`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (testy, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: przeczytane w źródle pierwotnym (przewodnik ISA Sea Islands, unemups4 `6774735`);
- **ASSUMED**: wniosek albo hipoteza bez pomiaru.

## Wynik w skrócie

**Biblioteka: 7 587 linii (8c dodaje 2 050, w tym `flow.rs` 1 021). 21 ustaleń portu (6
poprawionych w porcie, 12 rozbieżności unemups4 zastąpionych modelem, 3 zapisane jako ASSUMED),
16 ustaleń pierwszego review koordynatora i 1 znalezione przy nim, 13 ustaleń drugiego review,
potem model per-lane v2 („shrink-only”, sekcja o nim: niezmiennik INV z dowodem zamiast
kolejnych łat). Liczby w tabeli są po wdrożeniu modelu v2.**

| Wyrocznia | Wynik (MEASURED, oba tryby NaN) |
|---|---|
| `spirv-val --target-env vulkan1.1` | każdy uruchomiony moduł: 225 przypadków, 60 programów LLVM, 131 unemups4, 300 programów losowych, 150 kształtów CFG, wywołania |
| Test różnicowy, `interp_cases.txt` (275) | **225/225** uruchomionych zgodnych (8b: 221; +4 przypadki przepływu); 7 odrzuconych przez obie strony; 43 nazwane odmowy (8d/8f 37, IEEE 2, W1 4) |
| Korpus LLVM (159 PS) | **60 przetłumaczonych, 60 zgodnych** (MODE 0xC0 i 0, po dwa przebiegi; przed review 96, po pierwszym 62, po drugim 58); pierwsza odmowa: R-c 55, R-h 17, W3 16, O-3 9, zapis EXEC (R-a/R-b) 1, C6 1; przebiegi w limicie kroków: `random_106` w MODE 0xC0 |
| Korpus unemups4 (201, `#[ignore]`) | **131 przetłumaczonych, 131 zgodnych** (bez zmian); 8 przebiegów: błąd interpretera = błąd czasu wykonania modułu; odmowy: pamięć 28, obrazy 20, O-3 14, LDS 4, W3 4; 0 przebiegów w limicie kroków |
| Losowe programy strukturalne (300, `flow_props.rs`) | **177 zgodnych na całym stanie końcowym i eksportach** (po drugim review 146), 0 rozjazdów; odmowy: O-3 58, odczyt wartości obszaru poza nim 43, R-c 14, R-h 6, C6 2; 217 pominiętych rejestrów Diverged (najwięcej 10 w programie, granica 35). Generator zmieniony w pierwszym review (T1, T2), więc liczby nie są porównywalne z 277 sprzed niego |
| Kształty CFG (20 000, generator `cfg_props.rs`) | 8 124 przetłumaczone (przed review 7 928, po drugim 7 857), reszta to nazwane błędy (w tym R-h 141); 0 paniki; 150 uruchomionych: 137 zgodnych, 13 w limicie kroków |
| EXEC ∧ U w obszarze per pas | 10/10 zgodnych: U ∈ {0, −1}, EXEC pełny, rzadki, jeden pas (41 i 0), 0 |
| O-3 dokładnie (`vcc_branch_is_translated_only_when_proven_uniform`) | 24/24 gałęzi VCC o udowodnionej jednolitości zgodnych (oba kierunki; EXEC pełny, losowy, jeden pas, 0); 2 nieudowodnione odmówione |
| Wywołania (`calls.rs`) | powrót, zły adres powrotu (BadReturn), brak podprogramu (NoSubroutine), powrót z ramienia selekcji, `s_getpc_b64` w podprogramie, stały cel i limit kandydatów: 6/6 |
| Regresje review (`flow_regress.rs`) | runda 1: B1–B5, R3 nazwane błędy, R2 zgodny od modelu v2; runda 2: C1–C6 nazwane błędy, C2 zgodny; warianty B1 (S3): 3 odmówione, `s_mov_b64 vcc` zgodny od v2; błąd czasu wykonania w pętli i w podprogramie zatrzymuje wywołanie; model v2: w1–w5b nazwane błędy (w5, w5b tylko tłumaczone), V1–V3 (punkty dowodu) nazwane błędy, V2 dozwolony zgodny, m1–m3 nazwane błędy, m4 zgodny; test jednostkowy niezgodnych znaczników połówek VCC przy cieniu |

Projekt przewidywał 228 przypadków, LLVM 159/159 i unemups4 145/203. Różnice:

- **Przypadki: 225.** Przewidywanie 224 + 4 z 8b było o 3 za wysokie; to nazwane odmowy z 8b
  (IEEE 2, LDS direct 1).
- **LLVM: 96.** Koordynator zdecydował, że SCC maski per pas przy `s_cbranch_scc*` to nazwany błąd
  (W3). Wszystkie programy LLVM z `kill` mają taki skok (`s_andn2_b64 s[..], s[..], vcc;
  s_cbranch_scc0`). Pomiar alternatywy (MEASURED, kod wycofany): z SCC per pas według reguły H-pas
  jest **115/159 zgodnych**, a nowymi odmowami są skoki na SCC zapisanym w obszarze per pas (23).
  Do decyzji właściciela (pytanie O-1).
- **LLVM, odmowy O-3 (16).** To testy „któryś aktywny pas” na masce z porównania (`v_cmp`
  rozbieżny, potem `s_and_b64 vcc, exec, s[..]`): redukcja po fali, której model jednego wywołania
  nie liczy.
- **LLVM po review: 62.** Spadek z 96 to reguły B3 i R2: 39 programów skacze na EXEC albo VCC
  zapisanym w obszarze per pas, poza nim (READ w wyjściu `CORPORA_TRACE`: wzorzec LLVM if-else
  `s_xor_b64 exec, …` i liczniki pętli rozbieżnej), 9 czyta taką wartość przez VALU. Przed review te programy były zgodne
  (MEASURED), ale tylko dlatego, że losowe fale nie trafiły na przypadki B1–B4 (ASSUMED). Dowód
  ich poprawności to praca H-pas (pytanie O-1 i bead koordynatora), nie tego fragmentu.
- **unemups4: 131.** 14 odmów O-3 to ręcznie pisane `v_cmp` + `s_cbranch_vccz` na danych per pas
  („KNOWN ASYMMETRY” unemups4); 4 to W3.

## Model

### Emisja z drzewa regionów

- Wejście to `opgpu_gcn::cfg::structurize` (bez drugiego strukturyzatora). Każdy `Region` daje
  konstrukcję SPIR-V:
  - `Block`: instrukcje bez skoku; `s_branch` to po prostu następny region;
  - `If`: `OpSelectionMerge` + `OpBranchConditional`; ramię kończące się `break`, `continue`
    albo końcem programu nie skacze do scalenia; selekcja bez scalenia dostaje nieosiągalny blok
    scalenia;
  - `Loop`: blok nagłówka z samym `OpLoopMerge`, ciało od nagłówka GCN, cel `continue`
    wykonujący blok continue GCN (albo sam skok wstecz), blok scalenia;
  - powielone ogony tłumaczą się po prostu drugi raz.
- **`s_endpgm` w dowolnym miejscu** to `OpReturn` funkcji programu. Program jest osobną funkcją;
  `main` ładuje wartości startowe, woła program i uruchamia `HostAbi::end`. Rejestry są
  zmiennymi modułu, więc stan jest widoczny po powrocie.
- **Fakty statyczne** (`regs::Flow`) łączą się na scaleniach. Obejmują rozkład rejestru, rozbieżność,
  jednolite VGPR, MODE, rejestry zapisane na każdej ścieżce, pochodzenie EXEC∧U i maski 0/−1.
  - Nagłówek pętli zakłada fakty z wejścia.
  - Jeśli krawędź wsteczna przynosi mniej precyzyjne fakty, program tłumaczy się jeszcze raz z
    poszerzonym założeniem (`flow::Hints`, najwyżej 8 prób). To punkt stały przez powtórną
    translację, bez drugiej implementacji analizy.
- **Rejestry czytane przed zapisem** liczone są względem zapisów pewnych na każdej ścieżce, a nie
  kolejności emisji (rejestr zapisany w jednym ramieniu dostaje wartość startową).

### Warunki skoków (`flow::cond`)

| Skok | Rejestr | Tłumaczenie |
|---|---|---|
| `s_cbranch_scc0/1` | SCC wspólne dla fali, nie rozbieżne | warunek fali, dokładnie |
| | SCC maski per pas (`Spread::Any`) | **nazwany błąd W3** (decyzja koordynatora) |
| | SCC rozbieżne, w obszarze per pas | per pas (H-pas) |
| | SCC rozbieżne, poza takim obszarem | nazwany błąd |
| `s_cbranch_execz/execnz` | EXEC wspólny dla fali, nie rozbieżny | `EXEC == 0` całej fali, dokładnie |
| | EXEC per pas albo rozbieżny | **bit EXEC własnego pasa (H-pas)**; ramiona i pętla z takim wyjściem to obszar per pas |
| `s_cbranch_vccz/vccnz` | VCC wspólny dla fali, nie rozbieżny | `VCC == 0` całej fali, dokładnie |
| | VCC = EXEC ∧ U, U ∈ {0, −1} wspólne dla fali | „U = −1”, tylko w ramieniu testu EXEC, które biorą pasy w EXEC, przy EXEC niezmienionym od wejścia (review C4): każde wywołanie tam jest pasem w EXEC, więc odpowiedź jest dokładna (przy H-pas) |
| | każdy inny VCC per pas | **nazwany błąd O-3** |

- **Analiza jednolitości (O-3):**
  - VGPR jest jednolity, gdy zapisała go instrukcja VALU, której wszystkie źródła są jednolite:
    stałe, SGPR wspólne dla fali i nierozbieżne, inne jednolite VGPR.
  - Fakt dotyczy „epoki” EXEC (każdy zapis EXEC ją zmienia) i niesie słowo SPIR-V wartości. Każde
    wywołanie liczy je tak samo, więc stoi ono także za pasy spoza EXEC.
  - Nie wchodzą opcody zależne od pasa (`v_mbcnt`, `v_cndmask`, przeniesienia, `v_div_fmas`).
  - Porównanie o jednolitych źródłach przy EXEC wspólnym dla fali zapisuje maskę jako wartość
    fali: `test ? EXEC : 0`. Skok VCC jest wtedy dokładny, a maska nadaje się do każdego odczytu.
  - Fakty nie przechodzą przez nagłówek pętli ani przez blok pod testem VSKIP.
- **EXEC ∧ U** to wzorzec LLVM dla jednolitego skoku wewnątrz kodu rozbieżnego (`s_mov_b64 s[..],
  -1`; `s_and_b64 vcc, exec, s[..]`; `s_cbranch_vccnz`).
  - Odpowiedź „U ≠ 0” zapisywana jest w zmiennej cienia przy `s_and_b64`/`s_andn2_b64`.
  - Każde wywołanie bierze tę odpowiedź, także pas spoza EXEC. Wersja „własny bit VCC” dawała pasom
    spoza EXEC zawsze 0 i zapętlała je w pętli, którą fala opuszcza (MEASURED na `random_027`:
    zawieszony dispatch).

### H-pas i rozbieżność

- **Obszar per pas** to ramiona selekcji z warunkiem per pas oraz cała pętla, której blok ma
  `s_cbranch_execz/execnz`.
- Wartość skalarna zapisana w takim obszarze albo policzona z rozbieżnej jest **rozbieżna**
  (`Spread::Diverged`): każde wywołanie trzyma wartość ścieżki własnego pasa.
- Rozbieżność niesie znacznik instancji obszaru, który ją zapisał (`Flow::diverged`; każde
  wejście w ramię albo w ciało pętli to nowa instancja, a nagłówek pętli zamienia znaczniki
  z poprzednich obrotów w „obce”).
- **Dozwolone:**
  - odczyt przez SALU, które pisze tylko rejestry skalarne (rozbieżność przechodzi dalej; rodzaj
    odczytu wynika z instrukcji w `Ctx::at`, review C1);
  - odczyt w tej samej instancji obszaru, która zapisała wartość, także bitu EXEC jako maski
    zapisu instrukcji wektorowej.
- **Nazwany błąd:** VALU, skok, komunikat, maska pasa (`Lane::mask`), cel wywołania albo adres
  powrotu czytające rozbieżną wartość w każdym innym miejscu, na każdej głębokości (review B2,
  B3, C1); instrukcja wektorowa pod EXEC zapisanym w obszarze, poza nim (review C6); cel
  wywołania albo adres powrotu rozbieżny w ogóle (C1).
- **Pętle:** pas spoza EXEC idzie własnym ramieniem testu EXEC; jeśli to ramię może wrócić do
  pętli (`continue` na dowolnej głębokości albo dalsza część ciała, gdy drugie ramię może
  opuścić pętlę), a blok continue nie wyprowadza pasów spoza EXEC z pętli, to nazwany błąd
  (review B4, C3).
- **Porównanie stanu końcowego** pomija rejestry rozbieżne. Eksporty porównuje się po pasie: ABI
  testowe zapisuje tylko eksporty, w których pas jest w EXEC, licznikiem w czasie wykonania (eksport
  w pętli albo w powielonym ogonie to kilka rekordów). Eksport pasa spoza EXEC nie ma skutku.
- Hipoteza H-pas (ASSUMED w projekcie) przeszła na 58 programach LLVM, 131 unemups4, 146
  losowych i 138 kształtach CFG bez rozjazdu (MEASURED). Przed review przeszła też na 96 LLVM i
  277 losowych, ale oba review pokazały programy, na których jest fałszywa (B1–B4, C1–C6). Nie
  jest udowodniona. Programy, które łamią jej warunki statycznie, dostają nazwany błąd.

### Wywołanie fetch shadera

- `s_swappc_b64 s[r], s[t]`: zapisuje adres powrotu (`code_va + 4·początek następnego bloku`), a
  potem łańcuch `if (target == VA)` po zarejestrowanych podprogramach (`compile_full`). Brak
  dopasowania to `Fault::NoSubroutine`, jak `NoSubroutine` interpretera.
- **Podprogram jest wklejany w pętlę wykonywaną raz; jego `s_setpc_b64` to `break`.** Uzasadnienie
  wobec osobnej funkcji SPIR-V:
  - analiza (rozkład, rozbieżność, jednolitość, MODE) płynie przez wywołanie bez interfejsu;
  - powrót z dowolnej selekcji podprogramu jest strukturalnym `break`;
  - podprogram wołany jest raz na VS (Celeste, unemups4), więc kopia nic nie kosztuje;
  - nie powstaje druga funkcja z parametrami (ADR-010).
  Powrót z pętli podprogramu to nazwany błąd (żaden fetch shader go nie ma, ASSUMED).
- Adres powrotu sprawdzany jest w czasie wykonania (`Fault::BadReturn`, jak `BadReturn`
  interpretera). `cfg::check_call` nie filtruje kandydatów, bo interpreter też tego nie robi.
- `s_getpc_b64` w podprogramie daje jego własny VA.
- Wywołanie w obszarze per pas albo z podprogramu to nazwany błąd.

### Pozostałe

- **VSKIP:** gdy któraś instrukcja programu albo podprogramu może zapisać MODE (`s_setreg*`,
  `s_setvskip`), każda instrukcja wektorowa stoi pod testem. W 8b decydowała kolejność emisji, co
  przy pętlach byłoby błędne.
- **ABI testowe:**
  - liczniki eksportów i komunikatów w czasie wykonania (zmienne `Private` z inicjalizatorem);
  - przepełnienie rekordu to bit błędu `FAULT_RECORDS`;
  - `ExportSite::index` to teraz numer miejsca w kodzie, nie liczba wykonań.
- **Uruchomienia testowe** pomijają falę, której interpreter nie kończy w limicie kroków (pętla z
  losowym ograniczeniem). Na GPU nic jej nie zatrzyma, a zawieszony dispatch psuje kolejne.

## Pochodzenie i licencja

- Przeglądany kod unemups4 (`677473512722`, READ):
  - `recompile.rs`: 5766–6194 (emisja regionów, warunki, pętle), 9021–9135 (rozbieżność
    predykatów, `operand_uniform`, `require_uniform_scc`), 3205–3230 i 5150–5280
    (`s_setpc`/`s_swappc`);
  - `fetch_call.rs` w całości (323).
- Semantyka skoków, wywołań i powrotów pochodzi z `opgpu_gcn::interp` i `opgpu_gcn::cfg`.
- Licencja BSD-2-Clause.

## Review log

| # | Miejsce w unemups4 | Ustalenie | Akcja |
|---|---|---|---|
| U1 | 5766–5781 `emit_cfg` | Własny `cfg::structurize` (drugi strukturyzator) | **zastąpione**: drzewo z `opgpu_gcn::cfg` |
| U2 | 5784–5830 `cond_predicate` | `s_cbranch_execz/execnz` przy nigdy nie zapisanym EXEC składane statycznie do „nigdy/zawsze” | **poprawione**: test pełnego EXEC w czasie wykonania (fala może startować z EXEC = 0) |
| U3 | 5784–5800 | `s_cbranch_vccz/vccnz` na bool własnego pasa bez sprawdzenia jednolitości („KNOWN ASYMMETRY”) | **poprawione**: analiza O-3 albo nazwany błąd |
| U4 | 5800–5830 | `execz` per pas bez śledzenia skutków skalarnych w pominiętym ramieniu | **poprawione**: rozbieżność wartości skalarnych, nazwany błąd przy odczycie po obszarze |
| U5 | 9121–9131 `require_uniform_scc` | SCC z maski rozbieżnej przy skoku to odmowa | **potwierdzone** (W3) |
| U6 | 6185–6194 `cond_bool_for_branch` | Skok na predykacie „never written in this shader” (VCC z uruchomienia) to błąd | **poprawione**: wartość startowa jest wspólna dla fali i dokładna |
| U7 | 9109–9114 `operand_uniform` | SGPR zawsze jednolity, także policzony w kodzie rozbieżnym; VGPR jednolity bez względu na zmiany EXEC | **poprawione**: SGPR wspólny i nierozbieżny; VGPR w epoce EXEC, z wartością liczoną przez każde wywołanie |
| U8 | 5960–5977 | `s_endpgm` jako `OpReturn` z `main` (ABI końca w każdym miejscu albo wcale) | **zmienione**: program jest funkcją, `HostAbi::end` raz w `main` |
| U9 | 6100–6145 `emit_loop_region` | Blok continue zawsze sam skok wstecz; warunek wyjścia w ciele | **zmienione**: blok continue GCN w celu `continue` (pętla do-while bez duplikacji) |
| U10 | 5875–5890, 6118 | Bariery grupy przy LDS w wielu falach | **przeniesione** do 8f |
| U11 | `fetch_call.rs` 122–170 | Wklejenie na poziomie strumienia: adres powrotu nie jest zapisywany do `sdst`, powrót niesprawdzany, jedno wywołanie, rozpoznawany kształt, przenumerowane offsety (`s_getpc_b64` w podprogramie daje zły adres) | **poprawione**: `Call` z `cfg`, zapis pary powrotu, sprawdzenie powrotu, VA podprogramu |
| U12 | 5280–5300 | `s_setpc`/`s_swappc` poza fetch shaderem zamykają region bez nazwy | **poprawione**: `cfg` odrzuca skok pośredni nazwanym błędem |

**Ustalenia w porcie:**

| # | Ustalenie | Akcja |
|---|---|---|
| P1 | VCC = EXEC ∧ U oceniany bitem własnego pasa zapętlał pasy spoza EXEC w pętli, którą fala opuszcza (`random_027`, zawieszony dispatch) | **poprawione**: zmienna cienia z odpowiedzią fali; ASSUMED: któryś pas w EXEC |
| P2 | Uniformity VGPR tylko „w pasach EXEC”: pasy spoza EXEC trzymały stare wartości, a maska porównania przestawała być wartością fali | **poprawione**: fakt niesie słowo wartości, liczone tak samo w każdym wywołaniu |
| P3 | `mask::salu_end` zabierał listę zapisów, zanim zobaczyła ją rozbieżność | **poprawione**: kopia |
| P4 | `cfg::check_call` filtrował kandydatów, a interpreter woła i zgłasza BadReturn | **poprawione**: sprawdzenie powrotu w czasie wykonania |
| P5 | Rejestr czytany przed zapisem liczony w kolejności emisji: zapis w jednym ramieniu ukrywał brak wartości na drugim | **poprawione**: zbiór zapisów pewnych w `Flow` |
| P6 | Losowe dane wejściowe jako ograniczenia pętli wieszały GPU; zawieszony dispatch psuł wszystkie następne | **poprawione** w testach: pomijanie fal przekraczających limit kroków interpretera, rejestry małe częściej |
| P7 | Wymiana VSKIP: test zależny od kolejności emisji | **poprawione**: statyczny przegląd programu i podprogramów |
| P8 | H-pas: wartości skalarne w obszarze per pas | **zapisane** (ASSUMED, zmierzone bez rozjazdu) |
| P9 | EXEC ∧ U: założenie „któryś pas w EXEC” | **zapisane** (ASSUMED, pytanie do konsoli) |

Liczba: 21. Poprawione w porcie: P1–P7 (6 w kodzie, 1 w testach); rozbieżności unemups4: U1–U12;
ASSUMED: P8, P9 i pomiar W3 (pytanie O-1).

## Review koordynatora, runda 1

Każda poprawka ma test regresji, który przed poprawką nie przechodził. Wartości „przed” zmierzono
na kodzie `5eb722c` (MEASURED, M5 Pro), „po” na tej gałęzi. Programy B1–B5, R2 i R3 są w
`tests/flow_regress.rs`; fala ma wszystkie pasy w EXEC, a `v0 < v1` dokładnie w pasach 40–63.
Semantyka skoków: `s_cbranch_*` testuje cały rejestr fali (`S_CBRANCH_EXECZ: if (EXEC == 0)`,
`S_CBRANCH_VCCZ: if (VCC == 0)`; przewodnik Sea Islands, 4.2 i opisy SOPP, READ). Cała fala idzie
jedną drogą, także pasy spoza EXEC. Każda reguła niżej pilnuje, żeby model „jedno wywołanie na
pas” dawał tę samą drogę albo nazwany błąd.

| # | Ustalenie | Przed (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| B1 | Fakty `full`/`exec_and` trzymane na połówce: zapis `s5` po `s_mov_b64 s[4:5], -1` zostawiał „pełną” parę; cień VCC nie sprawdzał rozbieżności górnej połówki | pas 40: `v3 = 0x0`, interpreter `0x3f800000` | fakty kluczowane parą, kasowane zapisem dowolnej połówki; cień wymaga `!diverged(hi)` | odmowa O-3 |
| B2 | `Lane::mask` (np. `v_cndmask` z VCC) czytał rozbieżną maskę bez sprawdzenia | pas 0: `v3 = 0x40000000`, interpreter `0x3f800000` | odczyt maski sprawdza rozbieżność; wyjątek tylko dla bitu własnego pasa EXEC | „…read by a vector instruction outside that region” |
| B3 | Odczyt rozbieżnego SGPR w innym obszarze per pas (rodzeństwo) przechodził, bo liczyła się tylko głębokość | pas 0: `v3 = 0x0`, interpreter `0x5` | znaczniki instancji obszaru (`Ctx::frames`); odczyt tylko w instancji, która zapisała | „…outside that region” |
| B4 | `s_cbranch_execz` per pas na krawędzi wstecznej: pasy spoza EXEC (bit 0) zawsze wracają do pętli, którą fala opuszcza | przetłumaczony (pasy spoza EXEC krążą bez końca; nie uruchomiony, żeby nie zawiesić GPU) | nazwany błąd dla skoku per pas na krawędzi wstecznej i w bloku continue, którym idą pasy spoza EXEC, chyba że pętla ma dla nich wyjście (`inactive_leaves`) | „a per-lane EXEC test sends lanes outside EXEC round a loop again…” |
| B5 | U z EXEC ∧ U zapisane w obszarze per pas brane jako wartość fali | przetłumaczony | `!diverged(U)` zawsze | odmowa O-3 |
| R1 | Odpowiedź cienia „U ≠ 0” nie jest dokładna: GCN pyta `EXEC ∧ U ≠ 0`, czyli o OR po fali | — | dokładność per wywołanie jest niemożliwa przy EXEC per pas (wymaga redukcji fali, W1). Cień dopuszczony tylko w obszarze per pas, gdzie fala weszła z niepustym EXEC; założenie „któryś pas w EXEC” zostaje ASSUMED (P9, pytanie do konsoli) | test cienia: 10/10 przy EXEC pełnym, rzadkim, jednym pasie i 0; test O-3: 24/24 z EXEC = 0 |
| R2 | `s_cbranch_execz` na EXEC rozbieżnym przy głębokości 0 (po pętli rozbieżnej) brany per pas | przetłumaczony | EXEC/VCC nieczytelne poza obszarem to nazwany błąd (ta sama reguła co B3) | „a branch on EXEC or VCC written under per-lane control flow, outside that region” |
| R3 | Brak dowodu, że `s_sendmsg` w obszarze per pas jest odrzucany | odrzucany regułą W2 (EXEC per pas) | własny powód i test w `errors.rs` i `flow_regress.rs` | „s_sendmsg under per-lane control flow” |
| R4 | Dlaczego rozbieżne SGPR w stanie końcowym nie są widoczne | — | `s_endpgm` kończy falę (przewodnik, 4.1, READ); nic nie czyta potem rejestrów. Wyjściem są eksporty, pamięć i komunikaty. Produkcyjnego `HostAbi` jeszcze nie ma (READ: jedyne implementacje to ABI testowe); kontrakt zapisany w komentarzu `HostAbi::end`. ABI testowe pomija rejestry Diverged i liczy je (T3) | dokumentacja |
| R5 | `expect` w `flow.rs` i selekcja bez scalenia z otwartym ramieniem | brak paniki na 20 000 kształtach CFG (MEASURED na `5eb722c`; test nie łapał błędu przed poprawką) | `CompileError::Shape` zamiast paniki; selekcja bez scalenia z otwartym ramieniem to `Shape` | 0 paniki na 20 000 kształtach, asercja liczb |
| R6 | Stały cel wywołania wklejał wszystkie zarejestrowane podprogramy | moduł z 6 podprogramami: 20 038 słów, z 1: 19 253 | stały cel (`consts`) wkleja tylko swój podprogram; nieznany cel: najwyżej 4 kandydaci (`MAX_CANDIDATES`), więcej to nazwany błąd | 19 253 = 19 253; 4 kandydaci zgodni (s5 = 0x2000 i 0x5000), 5 to błąd |
| T1 | Generator bez SALU w obszarach | — | SALU w ramionach i pętlach | 0 rozjazdów; nowe odmowy w losowych: 45 odczytów poza obszarem, 12 B4 |
| T2 | Brak przypadku EXEC ∧ U w generatorze | — | przypadek 6 i osobny test z EXEC rzadkim, jednym pasem i 0 | 10/10 |
| T3 | Liczba pomijanych rejestrów Diverged niewidoczna | — | liczona; granica 39 połówek (rejestry zapisywane w obszarach przez generator) | 204 razem, najwięcej 10 |
| T4 | Asercje liczb `flow_props` niedokładne | — | `EXPECTED_COUNTS` (zgodne, limit kroków, odmowy według powodu, Diverged) i liczby kształtów CFG w asercji | jak w tabeli wyników |
| T5 | Liczby przebiegów w limicie kroków korpusów niesprawdzane | — | liczone osobno dla MODE 0xC0 i 0, asercja; limit badany przez `CORPORA_STEPS` | LLVM [4, 2] przy 10⁵, 10⁶ i 10⁷ krokach (`llc_loop_break` 2+2, `llc_uniform_loop` 1, `random_136` 1: ograniczenie pętli z losowego wejścia); unemups4 [0, 0]. Podniesienie limitu nic nie daje, zostaje 10⁵ |

**Znalezione przy review:**

| # | Ustalenie | Akcja |
|---|---|---|
| P10 | Błąd czasu wykonania (`NoSubroutine`, `BadReturn`, `v_div_*`) ustawiał tylko bit błędu, a wywołanie biegło dalej. Interpreter się zatrzymuje, więc moduł krążył w pętli, którą interpreter przerwał (kształt CFG nr 29: zawieszony dispatch, MEASURED) | **poprawione**: `Ctx::fault_stop`, błąd kończy wywołanie (`OpReturn` programu) |

Decyzja O-1 koordynatora: SCC maski per pas (W3) zostaje nazwanym błędem w 8c; H-pas dla SCC nie
jest implementowany (osobny bead).

## Review koordynatora, runda 2

Koordynator: każda runda znajdowała kolejną dziurę w śledzeniu faktów per pas, więc tam, gdzie
fakt trudno utrzymać poprawnie, wybieram regułę ostrożniejszą. Mniej przetłumaczonych programów
jest w porządku, cicho błędny program nie.

Każdy test regresji uruchomiłem na `8690b59` (kopia gałęzi w osobnym worktree z nowymi testami;
MEASURED, M5 Pro). Programy są w `tests/flow_regress.rs` (`review_round_2_regressions`); fala jak
w rundzie 1: wszystkie pasy w EXEC, `v0 < v1` dokładnie w pasach 40–63. Programów, które
zawieszają GPU (C3), nie uruchamiam: test tylko je tłumaczy.

| # | Ustalenie | Przed, na `8690b59` (MEASURED) | Poprawka | Po (MEASURED) |
|---|---|---|---|---|
| C1 | Odczyt celu wywołania i adresu powrotu (`c.get64`) używał nieaktualnej flagi `scalar_consumer` (ustawiała ją poprzednia instrukcja), więc obcy rozbieżny SGPR przechodził | wywołanie: ramię EXEC pisze `s0 = 0x2000`; pas 0: `v3 = 0x40000000` (podprogram 0x3000), interpreter `0x3f800000`. Powrót: podprogram przesuwa `s2` w ramieniu EXEC; interpreter BadReturn, pas 0: słowo błędów `0x0` | flaga wynika teraz z instrukcji w `Ctx::at` (SALU, które pisze tylko rejestry skalarne; nie `s_setpc`/`s_swappc`), a nie z poprzedniej; cel i adres powrotu czyta `Ctx::control64`, które odrzuca rozbieżną połówkę w każdym obszarze. Przegląd odczytów: VSKIP (MODE), `s_sendmsg` (M0), `v_interp` (M0), eksport i zapis wektorowy (EXEC) są ścisłe, bo nie są SALU | oba: „a call target or return address written under per-lane control flow” |
| C2 | `Flow::covers` pomijał `consts`: nagłówek pętli trzymał stałą z wejścia, a cel wywołania zmieniony na końcu ciała wklejał w drugim obrocie stary podprogram | pętla wołająca 0x2000, potem 0x3000: pas 0: maska błędów `0x4` (NoSubroutine), interpreter bez błędu | nagłówek pętli czyści `consts` (jak `uniform`), a `covers` porównuje `consts` i nowe `exec_kept` | zgodny (obaj kandydaci wklejeni) |
| C3 | Sprawdzenie B4 patrzyło tylko na `continue` na początku ramienia; `Seq[Block(x), Continue]`, zagnieżdżona selekcja i pętla bez bloku continue przechodziły (zawieszenie GPU) | trzy kształty przetłumaczone (`C3_SEQ`, `C3_NESTED`, `C3_LATCH`; nie uruchomione) | `flow::exits` liczy wyjścia regionu (spadek, `continue`, `break`, koniec) po wszystkich ścieżkach, `flow::rounds` dalszą część ciała pętli (stos `Emitter::kont`). Ramię pasów spoza EXEC jest błędem, gdy może dojść do `continue` albo spaść w dalszą część ciała, która wraca do pętli, podczas gdy drugie ramię może ją opuścić, chyba że blok continue wyprowadza pasy spoza EXEC (`inactive_leaves`) | trzy nazwane błędy „…round a loop again…” |
| C4 | Odpowiedź cienia R1 („któryś pas w EXEC”) nie wynikała ze strażnika na wejściu: EXEC może stać się 0 w obszarze (`v_cmpx` bez żadnego pasa) | `v_cmpx_lt_f32 vcc, v1, v1` w ramieniu, potem `s_and_b64 vcc, exec, s[4:5]; s_cbranch_vccz`: pas 40: `v3 = 0x3f800000`, interpreter `0x0` | fakt `Flow::exec_kept`: znacznik ramienia testu EXEC, które biorą pasy w EXEC, ustawiany na wejściu i kasowany każdym zapisem EXEC (`Ctx::set`); cień tylko gdy `Ctx::exec_nonzero` | odmowa O-3 |
| C5 | Aktualizacja maskowana (`s_andn2_b64 d, d, exec` i podobne) zostawiała stary znacznik, także „brak”: `d` wspólne dla fali przed obszarem było nim dalej, choć kopie w obszarze miały `d & ~EXEC` | ramię z `exec = s[40:41]` (EXEC fali) i zagnieżdżone ramię EXEC z `s_andn2_b64 s[20:21], s[20:21], exec`, potem `s_cmp_eq_u32 s20, 0; s_cbranch_scc1`: pas 0: `s20 = 0xffffffff`, interpreter `0x0` | **usunięte w całości**: `masked_update`, `Flow::shrunk`, `saved`, `sub_exec`, `ones`, `keep_tags` i ponowna translacja `nonshrink` (fakt trudny do utrzymania; dawał w rundzie 1 jeden program LLVM). Zapis w obszarze ma znacznik obszaru | „a branch on SCC written under per-lane control flow, outside that region” |
| C6 | Wyjątek „bit EXEC dla zapisu wektorowego” wracał, zanim ustawił `read_diverged`; wynik VALU w parze SGPR/VCC poza obszarem przy rozbieżnym EXEC był wspólny dla fali. Szerzej: ten sam wyjątek ufał bitowi EXEC pasa, który ominął zapis EXEC w obszarze (`s_mov_b64 exec, -1`) | VCC: `v_cmp_lt_f32_e64 s[20:21]` po takim obszarze: `s[20:21]` (Lane) `0x0`, interpreter `0xffffffff`. VGPR: `v_mov_b32 v3, 1.0` po nim: pas 0: `v3 = 0x0`, interpreter `0x3f800000` | wyjątek tylko w instancji obszaru, która zapisała EXEC; poza nią nazwany błąd (ostrożniej niż propozycja koordynatora, która nie łapie wariantu VGPR); `read_diverged` ustawiane przed wyjątkiem | oba: „a vector instruction under an EXEC written under per-lane control flow, outside that region” |

**Mniejsze:**

| # | Ustalenie | Akcja |
|---|---|---|
| S1 | `self.p.blocks[next]`, `[b]`, `[cb]` bez sprawdzenia | `Emitter::term` i `.get()` z `CompileError::Shape`; `divergent_loop` przy bloku spoza programu bierze pętlę jako per pas (bezpieczna strona) |
| S2 | `abi.end` biegnie po błędzie zatrzymującym wywołanie, z faktami zwykłych końców | **udokumentowane** w `HostAbi::end` i `Ctx::fault_stop`: stan końcowy po błędzie nie ma znaczenia; interpreter nie robi wtedy końca, a ABI testowe porównuje tylko słowa błędów (`check_faults`). Nie łączę faktów z miejsca błędu: produkcyjne ABI nie czyta stanu końcowego (R4) |
| S3 | Warianty B1 bez testu; błąd w pętli i w podprogramie | `exec_and_ends_with_any_write_of_the_pair`: `v_cmp` do VCC, zapis samego VCC_HI, `s_mov_b64 vcc, s[8:9]`, `s_and_saveexec_b64 vcc, s[8:9]` po `s_and_b64 vcc, exec, s[4:5]`: wszystkie odmowa O-3 (MEASURED także na `8690b59`). `faults_stop_inside_loops_and_subroutines`: pętla bez końca wołająca podprogram z `v_div_fmas_f32` przy VCC = −1 (DivFmas) i wołająca 0x4000 (NoSubroutine): zgodne z interpreterem |
| S4 | Granica T3 w komentarzu sumowała się do 37, nie 39 | wyprowadzona z `Gen`: s0–s11, s20–s37, VCC, EXEC, SCC = 35; test sprawdza też, że każdy rejestr Diverged jest w tym zbiorze |
| S5 | Odmowa dla późniejszej fali w korpusie wracała bez liczenia | `Tally::refused_later`, asercja pustej listy (oba korpusy: 0) |
| S6 | LLVM 96 → 62: czy odmowy „outside that region” to prawdziwe odczyty między obszarami | ręcznie (lista niżej) |
| Q | Skok cienia VCC sprawdzał tylko `exec_and(lo)` | jawne sprawdzenie: oba znaczniki rozbieżności VCC równe (obie połówki z jednego `s_and_b64`); komentarz w `flow::cond`, czemu nie `!diverged(hi)`: VCC zapisany w obszarze per pas jest tam zawsze rozbieżny |

**C2: pola `Flow` w nagłówku pętli.** Każde pole jest czyszczone albo porównywane przez `covers`:

- porównywane: `spread`, `diverged`, `mode`, `exec_and`, `full`, `within`, `consts`, `exec_kept`;
- czyszczone: `uniform` (i `epoch` zwiększany), `consts`;
- `definite`: nie musi; ścieżki od nagłówka tylko dopisują zapisy, więc krawędź wsteczna ma
  zawsze nadzbiór zbioru z wejścia, a złączenie daje zbiór z wejścia (READ w `Flow::join`).

**S6: ręczny przegląd odmów „outside that region” w korpusie LLVM** (po tej rundzie; `CORPORA_TRACE=1`
i dezasemblacja `opgpu_gcn::disasm`, READ). 11 programów:

| Program | Odmowa | Co czyta | Ocena |
|---|---|---|---|
| `llc_continue` | `s_cbranch_execz` @10, blok continue | `s[4:5]` z `s_orn2_b64 s[4:5], vcc, exec` w ramieniu @24 | prawdziwy odczyt między obszarami (idiom aktualizacji maskowanej z C5) |
| `llc_loop_break` | `s_cbranch_execz` @9 | `s[2:3]` z `s_andn2_b64 s[2:3], s[2:3], exec` w ramieniu @15 | prawdziwy (jak wyżej) |
| `random_047` | `s_cbranch_execz` @11 | `s[2:3]` z `s_andn2_b64` w bloku @4 w ramieniu | prawdziwy (jak wyżej) |
| `random_076` | `s_cbranch_execz` @11 | `s[2:3]` z `s_andn2_b64` w bloku @4 w ramieniu | prawdziwy (jak wyżej) |
| `random_105` | `s_cbranch_execz` @9 | `s[6:7]` z `s_andn2_b64` w ramieniu @15 | prawdziwy (jak wyżej) |
| `random_123` | `s_cbranch_execz` @15 | `s[6:7]` z `s_andn2_b64` w bloku @8 w ramieniu | prawdziwy (jak wyżej) |
| `random_130` | `s_cbranch_execz` @8 | `s[2:3]` z `s_andn2_b64` w ramieniu @14 | prawdziwy (jak wyżej) |
| `random_060` | `s_cbranch_execz` @14 | EXEC zapisany w ramieniu „then” (`s_and_saveexec_b64` @6, `s_or_b64 exec` @12), czytany przez `s_andn2_saveexec_b64` „else” | prawdziwy (EXEC z ramienia) |
| `random_004` | `s_cbranch_vccz` @21 | `s[2:3]` zapisany w obu ramionach selekcji `s_cbranch_scc1` na SCC z `s8` obszaru | **nadmierna odmowa** |
| `random_012` | `s_cbranch_vccz` @10 | `s[4:5]` z obu ramion selekcji SCC na `s1` obszaru | **nadmierna odmowa** |
| `random_118` | `s_cbranch_vccz` @9 | `s[6:7]` z obu ramion selekcji SCC na `s1` obszaru | **nadmierna odmowa** |

Wynik: 8 z 11 to prawdziwe odczyty między obszarami. 3 to nadmierna odmowa ze złączania
znaczników: selekcja `Way::Path` (warunek rozbieżny, ale z aktywnej instancji) też dostaje
osobne instancje ramion, a ich znaczniki łączą się na scaleniu w obcy. Wszystkie wywołania w
instancji liczyły ten sam warunek z tych samych wartości, więc biorą to samo ramię (ASSUMED,
nie zmierzone osobno). Ramiona `Path` mogłyby więc dzielić instancję otaczającą. Tego nie
zmieniam: odmowa jest po bezpiecznej stronie. To pytanie O-4 niżej.

**Pokrycie po rundzie 2 (MEASURED):**

- LLVM 62 → 58. Nowe odmowy: `llc_early_return`, `random_035`, `random_114` (C6: eksport albo VALU
  pod EXEC z ramienia, którego przywrócenie nie jest rozpoznane) i `llc_loop_break` (C5: idiom
  aktualizacji maskowanej). Część odmów zmieniła powód albo miejsce, bo zasady działają
  wcześniej.
- unemups4 bez zmian (131).
- Losowe 154 → 146.
- Kształty CFG 7 866 → 7 857.
- Przebiegi w limicie kroków LLVM [4, 2] → [0, 0]. `llc_loop_break` jest odrzucany.
  `llc_uniform_loop` i `random_136` dostają inne fale: jeden generator idzie przez korpus, a
  przed nimi uruchamia się mniej programów.

**Ryzyko, które zostaje:** pasy spoza EXEC wykonują ramię, którego sprzęt nie wykonał. Pętla w
takim ramieniu z wyjściem `Path` kończy się tylko wtedy, gdy kończy się jej kod przy wartościach
tych pasów. Model tego nie dowodzi (H-pas, ASSUMED).

## Model per-lane v2 (shrink-only)

Status: zaakceptowany przez koordynatora (runda 4, z (a) `in_visit`, (b) R-h, (c) R-f1/R-f2,
(d) usunięciem `continues_early`) i wdrożony; wdrożenie i pomiar na końcu sekcji. Powód: adwersarialny
review `db131ba` (harness `/private/tmp/claude-501/rev3a`, przypadki w1–w5b, MEASURED przez
recenzenta). Model v1 dopuszczał dwa zdarzenia, których nie ma w sprzęcie: pas spoza EXEC
odzyskuje bit, gdy jego wywołanie już coś ominęło (w1, w1b, w1c, w2, w4), i wywołanie
wykonuje kod, którego sprzęt nie wykonał (w3, w5, w5b). Model v2 zabrania obu zdarzeń
konstrukcją, a nie wykrywaniem skutków.

### Pojęcia

- **Instancja per pas** `J`: ramię testu EXEC, które biorą pasy z bitem EXEC 1 (*ramię
  aktywne*), albo pętla per pas (definicja w R-e). Instancje się zagnieżdżają; `Ctx::frames` to
  stos instancji.
- **Wizyta** instancji: jedno wejście w ramię albo jeden obrót pętli per pas.
- `X_J`: zbiór wywołań, które wykonują bieżącą wizytę `J`.
  - Ramię aktywne: wywołania z bitem 1 przy teście, czyli pasy w `EXEC_hw` przy teście.
  - Pętla: w pierwszym obrocie wszystkie wywołania instancji otaczającej. W obrocie `k+1`
    wywołania, które w obrocie `k` przeszły krawędź wsteczną. W trakcie obrotu `X_L` traci też
    pasy, które wychodzą na teście wyjścia (od tego punktu do końca obrotu).
- `EXEC_hw(p)`: EXEC fali w sprzęcie w punkcie `p` tej samej wizyty.
- **Zaparkowane** wywołanie instancji `J`: należy do wizyty instancji otaczającej, ale nie do
  `X_J`. W tłumaczeniu takie wywołanie skacze od razu do wyjścia `J`, czyli do scalenia
  selekcji albo bloku za pętlą. Wywołania nie komunikują się ze sobą, więc kolejność między nimi
  nie ma znaczenia. Liczy się tylko, czy stan zaparkowanego wywołania na wyjściu `J` jest stanem
  jego pasa w sprzęcie w chwili, gdy fala tam dochodzi.

### INV (centralna teza)

Doprecyzowuję wersję koordynatora: po zwykłym zawężeniu bez skoku (`s_and_b64 exec, exec, x` w
środku ramienia) wywołania pasów usuniętych z EXEC dalej wykonują ramię jako zamaskowane.
Równość „wykonujący = EXEC” jest więc prawdziwa na wejściu ramienia, a dalej tylko jako
zawieranie.

> **INV.** W każdym punkcie `p` wizyty instancji `J`:
>
> 1. Wywołania wykonujące `p` to dokładnie `X_J`. Na wejściu ramienia aktywnego `X_J = EXEC_hw`.
> 2. `EXEC_hw(p) ⊆ X_J`.
> 3. Wywołanie zaparkowane w `J` od chwili zaparkowania niczego nie wykonało. Do końca wizyty
>    `J` jego pasa nie ma w `EXEC_hw`. Wznawia się na wyjściu `J`, gdy fala tam dochodzi.
> 4. Każde wywołanie z `X_J` ma w `p` takie wartości jak sprzęt dla swojego pasa:
>    - każdego SGPR, M0, VCC, SCC, MODE, który nie jest obcy (bez znacznika albo ze znacznikiem
>      aktywnej instancji);
>    - bitu własnego pasa EXEC i każdej maski `Spread::Lane`;
>    - wszystkich VGPR swojego pasa.
>
> Poza wszystkimi instancjami (poziom 0) wykonują wszystkie wywołania, każde w kroku ze
> sprzętem, z dokładnym bitem własnego pasa (model masek z 8b).

### Reguły (dopracowane R-a…R-g)

**R-a + R-b: EXEC nie wychodzi poza `X_J`.** Łączę R-a i R-b w jedną regułę.

- W instancji `J`, w tym w podinstancjach, zapis EXEC jest dozwolony tylko wtedy, gdy wynik da
  się udowodnić jako podzbiór `X_J` bieżącej wizyty. Wszystko inne to nazwany błąd.
- Dowód niesie nowy fakt `Flow::in_visit`: maska pary rejestrów (po niższej połówce) → znacznik
  instancji, w której wizycie maska jest podzbiorem `X_J`.
- Źródła faktu:
  - `D` instrukcji `s_*_saveexec_b64` i `s_mov_b64 d, exec` (stary EXEC ⊆ `X_J`);
  - `s_mov_b64 d, s`: kopia maski z faktem dostaje ten sam znacznik;
  - `s_and_b64`/`s_andn2_b64` z jednym argumentem `in_visit(J)` albo EXEC (pierwszym dla
    `andn2`). Gdy oba argumenty `s_and_b64` mają fakt, wynik bierze znacznik pierwszego
    (wystarczy jeden, bo AND daje podzbiór każdego argumentu);
  - `s_or_b64`/`s_xor_b64` z oboma argumentami `in_visit(J)` albo EXEC.
- Fakt jest liczony z argumentów przed instrukcją, a zapisywany po niej (instrukcja może nadpisać
  własny argument, `s_xor_b64 s[2:3], exec, s[2:3]`).
- Zapis dowolnej połówki kasuje fakt (jak `exec_and`).
- Dozwolone zapisy EXEC w `J`:
  - `s_and_b64`/`s_andn2_b64 exec, exec, x`, `s_and_saveexec_b64`, `v_cmpx_*`: zawsze, bo dają
    podzbiór EXEC ⊆ `X_J`;
  - `s_or_b64 exec, exec, s`, `s_or_saveexec_b64`, `s_xor_b64 exec, exec, s`,
    `s_andn2_saveexec_b64`, `s_xor_saveexec_b64`, `s_mov_b64 exec, s`: tylko przy
    `in_visit[s] == J`.
- Każdy inny zapis EXEC w instancji to nazwany błąd, także `s_orn2/s_nand/s_nor/s_xnor_saveexec_b64`,
  `s_not_b64` i zapisy 32-bitowe połówek (reguła działa w trybie fail-closed: lista dozwolonych, a
  nie zakazanych).
- Argument maski musi być czytelny w `J`, czyli nie obcy. Inaczej kopia wywołania nie jest
  wartością sprzętu i wynik nie ma dokładnego bitu.
- Na poziomie 0 nic się nie zmienia: każda operacja bitowa jest dokładna na bicie pasa.
- Odrzucane przypadki: w1 i w1c (`exec = -1`), w1b (maska zapisana poza ramieniem), w2 (maska
  zapisana przed pętlą: `in_visit` tamtej instancji, nie pętli), w4 (zapis EXEC w ramieniu
  nieaktywnym, zob. R-c).

**R-b, przywrócenie na wyjściu.** Przywrócenie na scaleniu, np. `s_or_b64 exec, exec, s0` po
ramieniu, stoi w instancji otaczającej albo na poziomie 0. Podlega więc regule wyżej (w instancji)
albo żadnej (poziom 0). Nie wymaga osobnej reguły „tylko na wyjściu”. Przywrócenie w środku `J`
maski zapisanej w `J` jest dozwolone: dodaje tylko pasy z `X_J`, czyli wykonujące.

**R-c: ramię nieaktywne jest puste.**

- Ramię testu EXEC, które biorą pasy z bitem 0, musi być puste (`Seq[]`, spadek na scalenie).
- Wyjątek: test wyjścia pętli per pas, czyli selekcja na najwyższym poziomie ciała pętli per pas,
  w której ramię nieaktywne to samo `Break` (R-e).
- Wszystko inne to nazwany błąd: `s_endpgm` (w3), pętla (w5, w5b), zapis EXEC (w4), zapisy
  skalarne, `continue`, ogon powielony przez strukturyzator. Ogonów powielonych nie dowodzę, tylko
  odrzucam.
- Uwaga o pokryciu (MEASURED, review v2): strukturyzator robi z pierwszego testu wyjścia selekcję
  bez scalenia (`merge: None`) i zagnieżdża resztę ciała w jej ramieniu aktywnym. Drugi test
  wyjścia w tym samym obrocie (przypadki recenzenta c03, c04) ani test wyjścia po `continue` fali
  nie stoją więc na najwyższym poziomie ciała. Ich ramię `Break` jest niepustym ramieniem
  nieaktywnym i R-c je odrzuca.

**R-h (nowa): ramię aktywne kończy się na scaleniu.**

- Wyjścia ramienia aktywnego (`flow::exits`) mogą być tylko spadkiem na scalenie. `break`,
  `continue`, `s_endpgm` i powrót z podprogramu wychodzące z ramienia to nazwany błąd.
- Powód: fala, która wychodzi z ramienia inaczej niż przez scalenie, nie dochodzi do wyjścia `J`,
  a tam czekają wywołania zaparkowane (INV 3).
- Najmocniejszy przypadek to `s_endpgm`. Sprzęt kończy całą falę razem z pasami zaparkowanymi,
  a w modelu te wywołania szłyby dalej.
- Dlatego `s_endpgm` i powrót z podprogramu gdziekolwiek w instancji per pas, także w
  selekcji fali w niej, to nazwany błąd.

**R-d: if/else z LLVM to dwa kolejne obszary.**

- Idiom: `s_and_saveexec_b64 s0, vcc; s_xor_b64 s0, exec, s0; s_cbranch_execz ELSE; then…;
  ELSE: s_or_saveexec_b64 s0, s0; s_xor_b64 exec, exec, s0; s_cbranch_execz END; else…; END:
  s_or_b64 exec, exec, s0`.
- Ramię „then” to instancja z pustym ramieniem nieaktywnym, bo `execz` skacze na scalenie
  `ELSE`. Blok `ELSE` stoi za tą instancją: na poziomie 0 jest po prostu dokładny. W instancji
  otaczającej `J` jest dozwolony przez R-a+R-b:
  - `s0` z `s_xor_b64 s0, exec, s0`, gdzie `s0` to `D` saveexec, czyli xor dwóch masek
    `in_visit(J)`, więc `in_visit(J)`;
  - `s_or_saveexec_b64 s0, s0` ma `in_visit[s0] == J`;
  - jego `D` (stary EXEC) jest `in_visit(J)`, więc `s_xor_b64 exec, exec, s0` też.
- Ramię „else” to druga instancja.
- Koszt: zero odmów z tego powodu. W pomiarze niżej tylko `random_035` i `random_114` mają
  przywrócenia wewnątrz instancji; oba to ten idiom w ramieniu.

**R-e: pętle per pas.**

- Pętla jest instancją per pas, gdy jej blok continue kończy się testem EXEC albo gdy na
  najwyższym poziomie ciała ma test wyjścia (R-c).
- Blok continue z testem EXEC musi wysyłać pasy z bitem 0 do scalenia pętli (`inactive_leaves`;
  inaczej nazwany błąd, jak B4).
- Inne testy EXEC w pętli to zwykłe instancje ramienia (R-c, R-h).
- Wywołania z bitem 0 przy teście wyjścia albo bloku continue parkują za pętlą.
- Fakty `in_visit` z bieżącej pętli giną:
  - w nagłówku (to fakty z poprzedniego obrotu). Mechanizmem jest złączenie z wejściem: nagłówek
    zakłada `entry.join(hint)`, a stan wejścia nie ma faktu instancji, która powstaje później
    (świeży znacznik). Sprawdza to `debug_assert` w `Emitter::lp`, a test pokazuje przypadek g03
    (review v2, F3);
  - za testem wyjścia, bo część `X_L` właśnie wyszła, a maska zapisana wcześniej w tym obrocie
    mogłaby ją przywrócić.
- Ponowne poszerzenie EXEC w ciele odpada z R-a+R-b. Osobny warunek „EXEC na krawędzi wstecznej ⊆
  EXEC na wejściu” wynika z INV 2 i nie jest potrzebny.

**R-f: wartości skalarne obszaru.** Bez zmian: zapis w instancji ma jej znacznik; poza wizytą,
która zapisała, wartość jest obca. Dwa rozluźnienia, każde z dowodem niżej:

- **R-f1:** selekcja na wartości rozbieżnej, ale z aktywnej instancji (`Way::Path`), albo na EXEC
  wspólnym dla fali (`Spread::Wave`) ze znacznikiem aktywnej instancji, jest decyzją fali. EXEC
  `Lane` zostaje testem per pas (`flow::cond`). Nie tworzy nowych instancji ramion. Usuwa to
  nadmierne odmowy z S6 (pytanie O-4).
- **R-f2:** EXEC na wyjściu instancji (w każdym stanie wyjścia, przed złączeniem) traci znacznik
  tej instancji i dostaje `Spread::Lane`: bit pasa jest dokładny u wszystkich, wartość 64-bitowa
  nie. Odczyt całej wartości jest wtedy nazwanym błędem W2. Przywrócenie rozpoznane przez
  `Flow::within` (`EXEC ⊆ s`) daje dalej `exec = s` jako wartość fali.

**R-g: co usuwam.** Lista w „Fakty i mechanizmy” niżej.

### Szkic dowodu INV

Indukcja po tłumaczeniu drzewa regionów, w kolejności wykonania jednej wizyty.

1. **Poziom 0.** Każda instrukcja wykonuje się we wszystkich wywołaniach w kroku ze sprzętem.
   Wartości skalarne są wspólne i dokładne, maski są dokładne na bicie pasa, VALU jest maskowane
   bitem pasa (8b). Instancji nie ma, INV nie dotyczy.
2. **Wejście w ramię aktywne `A` testu EXEC** (EXEC `Lane` albo rozbieżny obcy).
   - Wywołanie bierze ramię aktywne, gdy jego bit EXEC jest 1. Ten bit jest dokładny (INV 4 albo
     poziom 0).
   - Stąd `X_A = EXEC_hw` przy teście (INV 1, 2). Sprzęt wchodzi w to ramię, gdy `EXEC_hw ≠ 0`.
     Gdy `EXEC_hw = 0`, `X_A` jest puste i nikt nie wykonuje ramienia, a sprzęt idzie ramieniem
     nieaktywnym.
   - Wywołania z bitem 0 idą ramieniem nieaktywnym, które jest puste (R-c), więc parkują na
     scaleniu, niczego nie wykonawszy.
   - Ich pasa nie ma w `EXEC_hw` przy teście. Każdy zapis EXEC w `A` daje podzbiór `X_A` (R-a+R-b,
     indukcja po `in_visit`), więc nie ma go też do końca wizyty (INV 3).
3. **Instrukcja w `J`.**
   - SALU: argumenty są nieobce, więc są wartościami sprzętu (INV 4). Każde wywołanie z `X_J`
     liczy to, co sprzęt, a zapis dostaje znacznik `J`.
   - VALU: każde wywołanie z `X_J` wykonuje ją pod własnym, dokładnym bitem EXEC, czyli jak sprzęt
     dla jego pasa. Pasy zaparkowane są poza `EXEC_hw`, więc sprzęt ich nie zmienia.
   - Zapis EXEC: R-a+R-b utrzymuje INV 2.
   - Eksport i komunikat działają tylko pod bitem pasa; komunikat w obszarze jest już odrzucany
     (R3).
4. **Selekcja fali albo `Path` w `J`.** Warunek jest nieobcy, więc u każdego wywołania z `X_J`
   równy wartości sprzętu. Wszystkie idą ramieniem sprzętu i `X_J` się nie zmienia (R-f1).
   - Dla `Path` to jest dowód R-f1. Wartość ze znacznikiem aktywnej instancji `K ⊇ J` policzyły
     wszystkie wywołania `X_K ⊇ X_J` z wartości sprzętu.
   - To samo dotyczy EXEC wspólnego dla fali (`Spread::Wave`) ze znacznikiem aktywnej instancji:
     jego 64-bitowa wartość jest w `X_J` wartością sprzętu, więc test `EXEC == 0` jest dokładny.
     EXEC `Lane` ma dokładny tylko bit pasa, więc test na nim jest per pas (krok 2).
5. **Wyjście z `A` (scalenie).**
   - Ramię aktywne kończy się spadkiem na scalenie (R-h), więc sprzęt tam dochodzi. Zaparkowane
     wywołania wznawiają się w tej samej wizycie instancji otaczającej.
   - Ich VGPR są wartościami sprzętu (INV 3: sprzęt ich nie ruszał). Bit EXEC: u nich 0, w sprzęcie
     też 0 (INV 3), więc R-f2 jest dokładne.
   - Skalary zapisane w `A` mają u nich wartość sprzed `A`. Mają też znacznik `A`, który po
     wyjściu jest obcy, więc odczyt poza SALU to nazwany błąd, a SALU niesie obcość dalej (R-f).
   - Wszystkie fakty, które nie są znacznikami, łączą się na scaleniu jak dotąd (`Flow::join`).
   - Zbiór wykonujących wraca do `X` instancji otaczającej (INV 1 tam).
6. **Pętla per pas `L`.**
   - Obrót `k+1` biorą wywołania, które przeszły krawędź wsteczną.
   - Blok continue z testem EXEC: wywołanie wraca, gdy jego bit to 1, a wtedy `EXEC_hw ≠ 0` i
     sprzęt też wraca. Wywołanie z bitem 0 idzie do scalenia pętli (`inactive_leaves`) i parkuje.
   - Krawędź wsteczna fali (warunek nieobcy): wszystkie wywołania z `X_L` robią to, co sprzęt.
   - Test wyjścia: wywołania z bitem 0 robią `Break` i parkują za pętlą. Fakty `in_visit(L)` giną,
     więc żaden późniejszy zapis EXEC w tym obrocie nie przywróci ich pasów. W następnych obrotach
     `X_L` już ich nie ma.
   - INV 2 obejmuje więc całe `L` aż do wyjścia. Na wyjściu fala ma `EXEC_hw = 0` (test bloku
     continue albo test wyjścia) albo wychodzi decyzją fali, a zaparkowani są tam od dawna (krok 5,
     z R-f2 dla EXEC).
   - Znacznik pętli może przechodzić przez krawędź wsteczną bez warunku `!continues_early`. Wartość
     zapisaną w obrocie `k` zapisały wszystkie wywołania `X_L(k)`, a `X_L(k+1) ⊆ X_L(k)`. Pominąć
     zapis mogą tylko wszystkie naraz: zapis w ramieniu fali (krok 4) albo za testem wyjścia (wtedy
     tych wywołań już nie ma w `L`).
7. **Zakończenie.**
   - Ciąg punktów wykonanych przez wywołanie to ciąg punktów sprzętu z wyciętymi odcinkami
     parkowania (kroki 2–6). Program, który kończy się w sprzęcie, kończy się więc w każdym
     wywołaniu.
   - Wywołanie nie kończy się wcześniej niż sprzęt, bo `s_endpgm` w instancji jest odrzucany
     (R-h). Na poziomie 0 kończą wszystkie razem.

**Cień VCC (zostaje, dowód z INV).**

- Odpowiedź „U ≠ 0” dla `VCC = EXEC ∧ U` jest dokładna, gdy `EXEC_hw ≠ 0`.
- Fakt `exec_kept(A)` mówi, że od wejścia w ramię aktywne `A` nie było zapisu EXEC. Z INV 1 daje
  to `EXEC_hw = X_A` w tym punkcie.
- Każde wywołanie, które wykonuje `s_and_b64`, należy do `X_A`, więc `EXEC_hw ∋` jego pas i
  `EXEC_hw ≠ 0`.
- W zagnieżdżonej selekcji fali albo `Path` zbiór wykonujących się nie zmienia (krok 4), więc
  fakt nadal działa.
- `exec_kept` musi być porównywany w `covers` i kasowany każdym zapisem EXEC (jak teraz).

### Fakty i mechanizmy

| Co | Decyzja |
|---|---|
| `Flow::diverged`, `Ctx::frames`, `foreignize`, znaczniki instancji (R-f) | **zostają**; ramiona `Path` i selekcje na EXEC aktywnym bez nowych instancji (R-f1) |
| `Ctx::scalar_consumer` z instrukcji, `control64`, cień VCC + `exec_and` + `exec_kept`, `Flow::within` i rozpoznane przywrócenie, `consts` czyszczone w nagłówku, `full`, `uniform`/O-3, `mode`, `definite`, `fault_stop`, `MAX_CANDIDATES` | **zostają** |
| `Flow::in_visit` (R-a+R-b, R-e) | **nowe**; porównywane w `covers`; w nagłówku pętli per pas giną wpisy z jej znacznikiem |
| Konwersja EXEC na `Lane` na wyjściu instancji (R-f2) | **nowa** |
| Sprawdzenia R-c, R-h, `s_endpgm`/powrót w instancji, test wyjścia pętli (R-e) | **nowe**, w `Emitter::selection`/`block` |
| `flow::exits` | **zostaje** w prostej postaci (dla R-h), jedno przejście |
| `flow::rounds`, `Emitter::kont`, sprawdzenie C3 w `selection` | **usuwane**: R-c (ramię nieaktywne puste albo `Break` testu wyjścia) i R-h wykluczają każdą ścieżkę, na której pas spoza EXEC wraca do pętli bez fali; znika też koszt O(n²) |
| Sprawdzenie B4 w bloku continue | **zostaje** jako warunek `inactive_leaves` (R-e) |
| `continues_early` | **usuwane** (krok 6 dowodu) |
| Wyjątek C6 (bit EXEC dla zapisu wektorowego tylko w instancji, która zapisała EXEC) | **zostaje** jako obrona. Po R-f2 EXEC nie bywa rozbieżny poza instancją, chyba że zapisany na poziomie 0 z obcych argumentów |
| `Way::Path` jako obszar per pas | **zmienione**: decyzja fali w instancji (R-f1) |

### Szacunek pokrycia (MEASURED prototypem strukturalnym)

- Tymczasowy test (`tests/zz_scan.rs`, poza commitem) przechodzi drzewo regionów każdego programu
  obu korpusów i sprawdza strukturalne części reguł: R-c, R-h, `s_endpgm`/powrót w instancji,
  zapisy EXEC w instancjach z podziałem na zawężenia i formy wymagające `in_visit`, B4 bloku
  continue, test wyjścia pętli.
- Prototyp zakłada, że każdy test EXEC jest per pas. Faktów `in_visit` nie liczy (przywrócenia
  w instancji tylko liczy), a odmów R-f, W3, O-3 nie zmienia. Wynik zestawiłem z dzisiejszym
  wynikiem tłumaczenia (`CORPORA_TRACE`).
- **LLVM:** z 58 dziś przetłumaczonych 2 łamią reguły strukturalne:
  - `random_084`: ramię nieaktywne zagnieżdżonego testu EXEC to ogon powielony przez
    strukturyzator;
  - `random_117`: ramię aktywne idzie do `exp; s_endpgm`.
- **LLVM, kandydaci do odzyskania:** 4 dziś odrzucane programy są strukturalnie zgodne, a ich
  odmowy biorą się ze znaczników: `llc_nested_loops`, `random_034`, `random_035`, `random_114`.
  `random_035` i `random_114` to C6, które R-f2 i R-d powinny odzyskać.
- **Szacunek LLVM: 56–60 z 159** (dziś 58).
- **unemups4:** 0 ze 131 łamie reguły (`loop_execz_ps` przechodzi dzięki wyjątkowi testu wyjścia),
  0 kandydatów. **Szacunek: 131** (bez zmian).
- Odmowy W3 (34) i O-3 (15) nie ruszam. Strukturalnie zgodnych, ale odrzucanych przez W3 lub O-3
  jest 14 programów LLVM i 18 unemups4.
- Najczęstsze naruszenia wśród wszystkich programów (393 z ręcznymi przypadkami, z tego 99
  łamiących):
  - ramię aktywne wychodzi (194);
  - ramię nieaktywne niepuste (164; głównie `continue` w pętlach LLVM, które już dziś są
    odrzucane przez R-f);
  - `s_endpgm` w instancji (74);
  - `s_mov_b64 exec` w instancji (52).

### Możliwe rozluźnienie (nie proponuję teraz)

- Ramię nieaktywne `continue`, gdy ramię aktywne też kończy się tylko `continue`. Obie drogi
  spotykają się w celu continue, więc to selekcja ze scaleniem w bloku continue.
- Programy z tym kształtem (`llc_continue`, `llc_loop_break`, `random_047`, `random_105`,
  `random_130`) i tak czytają w bloku continue maski zapisane w ramieniu (R-f, S6). Zysk byłby
  zerowy.

### Wdrożenie i pomiar (runda 4, MEASURED)

- Kod jest taki jak w opisie wyżej:
  - `Flow::in_visit`, `Ctx::in_visit`, `Ctx::exec_out` (R-f2);
  - `salu::exec_write_ok` sprawdzany w `lib.rs::step` przed instrukcją, z błędem po niej, gdy
    zapisała EXEC;
  - `Emitter::selection`: R-c, R-h, test wyjścia; `Emitter::loop_body`, `is_exit_test`;
  - R-h dla `s_endpgm` i powrotu w `Emitter::block`;
  - `Way::Path` usunięty (R-f1).
- Usunięte: `rounds`, `kont`, `continues_early`, `divergent_loop`, `LoopCtx::inactive_leaves`
  (B4 w bloku continue zostaje).
- **Błąd znaleziony przy wdrożeniu.** Fakt `in_visit` liczony po instrukcji gubił argument, który
  ta sama instrukcja nadpisywała (`s_xor_b64 s[2:3], exec, s[2:3]`). `random_035` był przez to
  odrzucany. Teraz fakt liczony jest przed instrukcją, a zapisywany po niej.
- **Testy punktów dowodu** (`shrink_only_proof_points`), wszystkie nazwane błędy R-a/R-b:
  - V1: maska ramienia `J` użyta w pętli w `J` (aktualna instancja to najbardziej wewnętrzna);
  - V2: maska zapisana w ciele pętli przed testem wyjścia, użyta po nim. Ta sama maska użyta
    przed testem jest dozwolona i zgodna na GPU.
  - V3: licznik pętli per pas czytany po pętli przez VALU („outside that region”) i przez skok
    (SCC).
- **Przypadki adwersarialne:** w1, w1b, w1c, w2 dają R-a/R-b; w3, w4 dają R-c; w5, w5b dają R-c
  (tylko tłumaczone). m1 i m3 dają „outside that region”, m2 daje W3 (SCC z obszaru złączony z SCC
  maski z saveexec), m4 (zagnieżdżone przywrócenie) jest zgodny na GPU.
- **Zmiany wyników dawnych testów:**
  - R2 (`s_cbranch_execz` po pętli per pas) jest teraz zgodny: EXEC po pętli ma dokładny bit
    (R-f2);
  - wariant B1 `s_mov_b64 vcc, s[8:9]` w ramieniu jest zgodny (R-f1);
  - B4 i trzy kształty C3 dają R-c;
  - C5, C6 i C6 VGPR dają R-a/R-b;
  - sama reguła C6 ma nowy test (`C6 foreign`: EXEC policzony za obszarem z maski obszaru).
- **Cień VCC:** zostaje (dowód z INV). Test jednostkowy
  `flow::tests::shadow_branch_refuses_halves_of_different_instances` buduje stan ręcznie, bo
  żaden program go nie osiąga. Bez sprawdzenia znaczników test nie przechodzi (MEASURED).
- **Korpus LLVM 58 → 60:**
  - stracony `random_084` (R-c, przewidziany);
  - odzyskane `random_035`, `random_114` (straty C6) i `random_122`;
  - `random_117` nie wypadł wbrew szacunkowi: jego test EXEC jest decyzją fali (EXEC wspólny dla
    fali, R-f1), a prototyp brał każdy test EXEC za per pas.
- **O-4 zamknięte (MEASURED):** `random_004`, `random_012`, `random_118` przechodzą miejsce
  nadmiernej odmowy (te same słowa) i zatrzymują się dopiero na O-3 (VCC w bloku continue nie
  jest udowodnioną wartością fali).
- **Pozostałe odmowy z nowych reguł w LLVM:**
  - `random_073`: `s_andn2_b64` zapisujący EXEC w obszarze bez dowodu R-a/R-b (słowo 50; formy
    nie rozbierałem);
  - `llc_nested_loops`: C6, EXEC z obcej maski.
- **Zmiana liczb `cfg_shapes` w `7f49048`** (7 857 → 8 124 przetłumaczonych, zgodne 138 → 137, limit
  kroków 12 → 13; MEASURED przez porównanie numerów uruchomionych programów):
  - Żaden program nie przeszedł ze zgodnych do limitu kroków; limit zależy tylko od programu i
    fali w interpreterze.
  - Zmieniła się próbka: test uruchamia pierwsze 150 przetłumaczonych.
  - Z próbki wypadły 17, 61 i 205 (teraz odrzucane; 205 był w limicie kroków) oraz 347, 349, 350
    (wcześniej przetłumaczonych jest więcej).
  - Weszły 53, 67, 133, 195, 262, 328 (teraz przetłumaczone); 67 i 262 są w limicie kroków.
  - Razem: limit −1 +2, zgodne −1.
- **Korpusy, krok z rundy 3:** fale programu biorą się z generatora zasianego nazwą (FNV-1a),
  więc nie zależą od programów przed nim. Limit kroków jest sprawdzany po nazwie: LLVM
  `random_106` w MODE 0xC0, unemups4 nic.

### Ostatnie review modelu v2 (F1–F6)

Recenzent adwersarialny (harness `/private/tmp/claude-501/rev5`): 16 300 programów fuzz na GPU,
5 513 przetłumaczonych, 0 rozjazdów; około 70 tys. wrogich strumieni słów, 0 paniki. Recenzent
kodu wobec dowodu: bez czerwonych uwag.

- **F1, nie zrobione dosłownie.** Propozycja: w gałęzi testu wyjścia R-e sprawdzać `exits()`
  ramienia aktywnego tak jak w R-h.
  - Pomiar (MEASURED, zmiana cofnięta): odrzuca każdą pętlę z testem wyjścia, bo jej ramię
    aktywne zawsze kończy się `continue`. unemups4 spada 131 → 129 (`loop_execz_ps`), a testy R2,
    V2 dozwolony i V3 przestają się tłumaczyć.
  - Dowód, że `break` i `continue` są tam poprawne: ramię aktywne testu wyjścia nie jest instancją
    z pasami czekającymi na scaleniu, tylko dalszym ciągiem pętli `L`. `continue` i `break` na
    wartości nieobcej to decyzje fali dla wszystkich wywołań z `X_L` (krok 4). Pasy, które wyszły,
    czekają za pętlą, a tam prowadzi każdy `break`.
  - W kodzie zostaje sprawdzenie samego wyjścia z programu (`exits().end`) jako obrona, bo
    `Emitter::block` odrzuca je i tak.
  - Test: `exit_test_arms_back_edge_and_earlier_visits`. Testy wyjścia z `break` na `s8 == 1` i z
    `continue` na nim tłumaczą się i są zgodne na GPU.
- **F2:** sprawdzenie B4 bloku continue jest osiągalne. Blok zatrzaskowy, do którego ciało
  dochodzi dwiema drogami, staje się blokiem continue, a jego `s_cbranch_execz L` wysyła pasy
  spoza EXEC do nagłówka. Test sprawdza dokładny komunikat (tylko tłumaczenie, nie uruchamiam).
- **F3:** usunięte dwa `in_visit.retain` bez skutku (w `Ctx::enter` i w nagłówku pętli; znacznik
  jest świeży). Działa złączenie z wejściem (wyżej, R-e). `debug_assert` w `Emitter::lp` sprawdza,
  że każdy fakt założenia nagłówka jest faktem wejścia. Test g03: maska zapisana w `J` i użyta w
  następnej wizycie `J` przez pętlę fali daje nazwany błąd R-a/R-b. `retain` za testem wyjścia ma
  skutek (V2) i zostaje.
- **F4:** poprawione sformułowania: R-f1 i krok 4 (EXEC `Wave` ze znacznikiem aktywnej instancji),
  `X_L` (pasy wychodzące na teście wyjścia), R-e (złączenie z wejściem), R-c (uwaga o pokryciu:
  c03, c04 i test wyjścia po `continue` fali odrzucane, MEASURED), R-a (fail-closed; źródła faktu
  `s_mov_b64 d, s` i pierwszy argument `s_and_b64`).
- **F5:** zmiana liczb `cfg_shapes`: wyżej, „Wdrożenie i pomiar”.
- **F6:** MoltenVK odrzuca poprawny moduł. `spirv-val` przechodzi, a `vkCreateComputePipelines`
  zwraca `VK_ERROR_INITIALIZATION_FAILED`.
  - Słowa: `befe0400 be942100 7e068704 befe0400 87fe6a7e bf810000` (wywołanie bez podprogramu i
    `v_movrels`), początkowy EXEC `0x0f0f00ffff00fff0`.
  - Błąd jest jawny, nie cichy; to sprawa sterownika, nie rekompilatora. Nie obchodzę go.
- **Zakończenie:** program, który w sprzęcie pętli się bez końca, tłumaczy się na moduł, który też
  pętli się bez końca (przypadek recenzenta e07). To wierne tłumaczenie, więc rekompilator tego nie
  zmienia. Watchdog dispatchu dostaje wykonawca (bead koordynatora).

## Luki (każda to nazwany błąd)

- **Skoki W3:** SCC maski per pas przy `s_cbranch_scc*` (LLVM: 16 jako pierwsza odmowa, unemups4 4).
- **Skoki O-3:** VCC per pas, który nie jest jednolity ani EXEC ∧ (0/−1) w ramieniu z niezmienionym
  EXEC (LLVM: 9 jako pierwsza odmowa, unemups4 14).
- **Model v2:**
  - niepuste ramię pasów spoza EXEC (R-c; LLVM 55, w tym ogony powielone);
  - ramię pasów w EXEC, które wychodzi inaczej niż przez scalenie (R-h; LLVM 17);
  - `s_endpgm` albo powrót w obszarze per pas (R-h);
  - zapis EXEC, który może dodać pasy spoza bieżącej wizyty (R-a, R-b; LLVM 1).
- **Wartość skalarna obszaru per pas** czytana przez VALU, skok, komunikat, maskę pasa, cel
  wywołania albo adres powrotu poza instancją obszaru, która ją zapisała (R-f).
- **Instrukcja wektorowa pod EXEC policzonym z obcej maski** (C6; LLVM 1).
- **Wywołania:** wywołanie w obszarze per pas, wywołanie z podprogramu, powrót z pętli
  podprogramu, nieznany cel przy więcej niż 4 zarejestrowanych podprogramach.
- **`s_sendmsg`** w obszarze per pas (czyta EXEC per pas: W2).
- **Pamięć, obrazy, LDS** (8d–8f).

## Testy (MEASURED)

`cargo test`: 39 testów + 1 `#[ignore]` (w tym 1 jednostkowy), około 4 min na M5 Pro (debug,
`--test-threads 1`), oba tryby NaN. `cargo fmt` i `cargo clippy --all-targets -- -D warnings` uruchomione na końcu.

- `tests/flow_props.rs`: 300 losowych programów strukturalnych, 20 000 kształtów CFG, EXEC ∧ U
  w obszarze, test O-3; dokładne liczby w asercjach.
- `tests/flow_regress.rs`: regresje review B1–B5, R2, R3 (runda 1), C1–C6 i S3 (runda 2),
  w1–w5b, m1–m4, V1–V3 (model v2) i F1–F3, g03 (ostatnie review).
- `tests/calls.rs`: 6 testów wywołania (w tym R6).
- `tests/errors.rs`: nazwane błędy W3 przy skoku, H-pas po obszarze, `s_sendmsg` w obszarze.
- `tests/corpora.rs`: LLVM 60/60 (asercja 60 przetłumaczonych; limit kroków po nazwie:
  `random_106`, MODE 0xC0), unemups4 (`#[ignore]`, asercja 131/201, limit kroków: nic); fale
  zasiane nazwą programu; odmowy dla późniejszej fali: 0.
- `tests/differential.rs`: 225, lista odmów według powodu.
- `tests/salu_props.rs`: `s_swappc_b64` uruchamia się teraz jako wywołanie bez podprogramu (błąd
  czasu wykonania po obu stronach).

## Pytania do konsoli (dopisane do F1, `op-5ry.40`)

1. `s_cbranch_vccz/vccnz` przy VCC = EXEC ∧ U, gdy żaden pas nie jest w EXEC. Po C4 cień działa
   tylko tam, gdzie EXEC ≠ 0, więc pytanie P9 dotyczy już tylko samej H-pas.
2. H-pas na prawdziwych shaderach gier: wartości SGPR zapisane w regionach rozbieżnych. Od
   modelu v2 H-pas nie jest już założeniem tłumaczenia (INV ma dowód); pytanie zostaje jako
   sprawdzenie dowodu na sprzęcie.

## Otwarte pytania

1. **O-1: W3 per pas?** Reguła H-pas dla SCC maski (jak dla EXEC) daje LLVM 115/159 zamiast 96
   (MEASURED). Dziś nazwany błąd, zgodnie z decyzją koordynatora.
2. **O-4: ramiona `Path` we wspólnej instancji?** Zamknięte: R-f1 z dowodem (INV 4); trzy
   programy z S6 przechodzą nadmierną odmowę (MEASURED, „Wdrożenie i pomiar”).
3. **O-2: koszt powtórnej translacji pętli.** Najwyżej 8 prób. Zmierzone na korpusach i programach
   losowych: zawsze wystarczyły (żaden program nie wyczerpał limitu), czasu nie mierzyłem osobno.
