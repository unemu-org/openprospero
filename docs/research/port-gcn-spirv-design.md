# Port z unemups4: projekt rekompilatora GCN → SPIR-V (`graphics/gcn-spirv`)

Ósmy fragment portu runtime GPU (`op-bmr.7`, ADR-008; obniżanie drzewa regionów: `op-bmr.23`). To
notatka projektowa, kodu portu tu nie ma. Zawiera mapę `recompile.rs`, podział na moduły i
podfragmenty oraz jeden pomiar: co MoltenVK na tym Macu daje dla fali 64 pasów. Data: 2026-10-18.
Gałąź `port/gcn-spirv-design` od `e634978`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj (sonda Vulkan, zliczanie po korpusach, `vulkaninfo`);
- **READ**: przeczytane w źródle pierwotnym;
- **ASSUMED**: wniosek albo hipoteza bez pomiaru.

## Wynik w skrócie

- **`recompile.rs` (unemups4 `6774735`, 16 982 linie) ma 15 odpowiedzialności i testy.** Jedna
  trzecia linii (5 486) to komentarze, często z numerami zadań i świadkami z gier. Ze sobą
  ciągnie jeszcze 4 717 linii w innych plikach (`desc_array`, `cube_idiom`, `div_idiom`,
  `esgs_ring`, `gsvs_ring`, `uop`, `sendmsg`) i 16 127 linii testów (`tests/recompile.rs`,
  `differential.rs`, `spirv_eval`).
- **Proponowany crate `opgpu-gcn-spirv`: 20 modułów po 200–1 300 linii, razem około 12 tys.**
  Zależności: `opgpu-gcn`, `opgpu-drawstate`, `rspirv`.
  - Wejście: `cfg::Program` i `cfg::Structure`. Nie powstaje drugi CFG ani druga strukturyzacja.
  - ABI hosta (wiązania, push constants, wejścia etapu, eksport) jest za jednym traitem
    `HostAbi`. Implementację produkcyjną pisze wykonawca (fragment 9), testową harness.
- **Sześć podfragmentów (8a–8f).** Każdy ma własną wyrocznię: `spirv-val` na każdym module i test
  różnicowy z `gcn::interp` na przypadkach z `tests/data/interp_cases.txt`. Pokrycie po 8f
  (MEASURED, zliczenie rodzin instrukcji):
  - 200 z 203 programów unemups4;
  - 159 ze 159 programów LLVM;
  - 264 z 275 przypadków. Pozostałe 11 to operacje całofalowe, które dają nazwany błąd.
- **Fala 64 na M5 Pro z MoltenVK 1.4.2 (MEASURED):**
  - subgroupSize = 32, min 4, max 32;
  - `requiredSubgroupSizeStages` jest puste;
  - subgrupy działają tylko we fragmentach, compute i tess control, **w vertex nie ma ich wcale**;
  - **nie da się wymagać 64.** Gorzej: pipeline z `requiredSubgroupSize = 64` tworzy się z
    `VK_SUCCESS` i po cichu działa z subgrupą 32.
- **Zalecenie dla fali 64:**
  - model jednego wywołania (jak w unemups4);
  - nazwane błędy dla operacji międzypasowych;
  - operacje na czwórkach pasów przez operacje quad w SPIR-V;
  - emulacja 64 pasów (para subgrup 32 + pamięć workgroup) tylko w compute i dopiero wtedy, gdy
    będzie jej potrzebował shader z gry. W obu korpusach nie ma żadnej operacji międzypasowej poza
    `s_wqm_b64 exec, exec` w 3 PS.
- **Harness różnicowy:** mały runner compute na `ash` (bez okna), a nie port ewaluatora SPIR-V na
  CPU.

## 1. Mapa `recompile.rs`

Źródło: `~/src/unemu-org/unemups4/crates/gcn/src/recompile.rs` @ `677473512722` (READ). Zakresy
linii są przybliżone do granic funkcji.

### Model, na którym stoi plik

- **Jedno wywołanie = jeden pas.**
  - Każdy dotknięty rejestr to dwie zmienne `Function`, `u32` i `f32`. Zapis pisze obie przez
    `OpBitcast` (6382–6474).
  - Brak SSA i `OpPhi`; wartości płyną przez load/store.
  - Wszystkie zmienne są inicjalizowane zerem (task-134: RADV padał na niezainicjalizowanych
    odczytach).
- **Maski EXEC, VCC i pary SGPR to jeden `bool` pasa** (`PredKey`, 4558).
  - EXEC jest statycznie `true`, dopóki nikt go nie zapisze.
  - Zapis VGPR przy dynamicznym EXEC to `OpSelect(exec, nowa, stara)` (6483).
  - Odczyt maski jako wartości 32/64-bitowej jest odrzucany (`reject_mask_value_read`, 6810).
- **Żadnych operacji subgrup.** Deklarowana jest tylko `Capability::Shader` (4947), bo zakazywała
  ich „decision-3” w unemups4. `v_readlane`, `v_writelane`, `v_mbcnt`, `ds_swizzle` nie istnieją
  nawet jako nazwy w dekoderze unemups4.
- **Przepływ sterowania:** `cfg::build_cfg` → `cfg::fold_exec_rooted_scc` → `cfg::structurize` z
  unemups4 (5428–5434, 5791).
  - Skoki `s_cbranch_vcc*` i `s_cbranch_exec*` są per pas, bez sprawdzenia jednolitości
    (5830–5838).
  - Skoki SCC przechodzą tylko przy SCC jednolitym (`require_uniform_scc`, 9121).

### Odpowiedzialności

| # | Odpowiedzialność | Linie (główne zakresy) | ≈ linii |
|---|---|---|---|
| 1 | Publiczne API i orkiestracja: `recompile*` (siedem wejść, z czego `recompile_full` ma 9 parametrów), `emit` (kolejność przebiegów), `emit_inst` (rozdział po kodowaniu), `finish` (odmowy kształtu, podniesienie zmiennych do bloku wejścia, złożenie) | 1–92, 1382–1483, 2748–3031, 5362–5764, 6196–6304 | 1 100 |
| 2 | ABI uruchomienia (SPI/VGT): `ComputeLaunch` z `COMPUTE_PGM_RSRC2` (gdzie lądują TGID, TG_SIZE, TIDIG), `GfxLaunch` (rozmiary ringów ES/GS, topologia), sprawdzenia wykonalności | 94–433, 2864–2943, 3739–4076 | 800 |
| 3 | ABI hosta: stałe numerów wiązań (set 0, wiązania 0–144, rozłączność sprawdzana `SET0_LAYOUT`), układ push constants (128 B: VS 0–79, PS 80–127, CS 64 B grup strumieni + 64 B user data, GS bajt 124), `IoLayout`/`IoVar`/`*Binding`, deklaracje SSBO/obrazów/samplerów, okno user data | 684–1380, 1704–2459, 10076–10142, 13852–14166, 15149–15616 | 2 700 |
| 4 | Analizy wstępne: rodzaj definicji SGPR (maska czy wartość, `sgpr_def_of`), VCC jako stała (`shader_reads_vcc_value`), pochodzenie deskryptorów (`index_program_defs`, `descriptor_source_at`), jednolitość VGPR w workgroup dla `v_readfirstlane` (705 linii, buduje własny CFG drugi raz), odczyty user SGPR | 3033–3737, 3810–4070, 4580–4742, 5132–5360 | 1 500 |
| 5 | Rozpoznawanie idiomów: dzielenie (`div_scale`/`fmas`/`fixup` → `OpFDiv`), kostka (`v_cube*` → kierunek), tablice deskryptorów (bindless, `OpSwitch` po elemencie), pula stałych przez `s_getpc` (V# złożony w czasie kompilacji z bajtów obrazu przez `ps4_core::BoundedRead`) | 7150–7203, 7957–7984, 8712–8818, 10179–10594, 11503–11921 (+2 022 w `div_idiom`, `cube_idiom`, `desc_array`) | 1 150 |
| 6 | Model rejestrów i operandów: stan `Recompiler` (około 80 pól), sloty, ładowanie i zapis, materializacja wartości startowych (indeks wierzchołka, ID grupy) przy odczycie i ich „spill” przed pierwszym zapisem, ewaluacja operandów | 4078–4546, 6306–6981, 7348–7372 | 1 150 |
| 7 | Maski i predykaty pasa: algebra 64-bitowych operacji SALU na `bool`, saveexec, CMPX, śledzenie rozbieżności (używane tylko dla SCC) | 7205–7346, 9021–9368 | 500 |
| 8 | Emisja przepływu sterowania z drzewa regionów: `If` z syntetycznym blokiem scalenia, `Loop` z syntetycznym nagłówkiem, ścieżka „statycznego EXEC”, osobna ścieżka liniowa dla jednego bloku (utrzymywana „byte-stable for goldens”) | 1485–1702, 5766–6194 | 650 |
| 9 | Lowering SALU: SOPK (tylko `s_movk_i32`), SOP1, SOP2, SOPC, `s_getpc` | 6983–7148, 9505–9884 | 550 |
| 10 | Lowering VALU: VOP1, VOP2, VOP3, VOPC, wspólna algebra f32 (`uop::AluBuilder`) | 7374–9019, 9370–9503, 9886–9925, 15619–15694 | 1 900 |
| 11 | Pamięć skalarna i bufory: `s_load` (nic nie emituje: deskryptor czyta wykonawca), `s_buffer_load`, MUBUF/MTBUF (pull z polami V# z push constants, fold z puli), konwersja formatów, zapisy | 9927–10074, 10144–10177, 10596–11501, 11923–12368 | 1 900 |
| 12 | Obrazy: sample/gather/`_C`/`_O`/`_L`/`_LZ`, `image_load`, `image_store` | 12427–13177, 13653–13850 | 950 |
| 13 | LDS i bariery: tablica `Workgroup` `uint[]`, granica `min(M0, LDS_SIZE)`, 10 opcodów DS, bariery przesuwane na granicę regionu przy wielu falach | 13179–13651 | 470 |
| 14 | Interpolacja, eksport i I/O etapów VS/PS: mapa `SPI_PS_INPUT_CNTL`, `PA_CL_VS_OUT_CNTL`, `exp pos/param/mrt/mrtz`, `v_interp_*` jako zwykły odczyt `Location` (bez M0 i płaszczyzn), warstwa przekazywana VS→PS przez `Location 15` | 435–682, 12370–12425, 14168–14422, 14787–15147 | 1 050 |
| 15 | Etapy ES/GS jako compute: ringi ESGS/GSVS, argumenty startowe GS, `s_sendmsg` emit/cut, liczenie wyjść GS po drzewie regionów | 1542–1624, 10917–11207 (część), 14457–14785 (+2 346 w `esgs_ring`, `gsvs_ring`, `sendmsg`) | 650 |
| — | Testy w pliku | 2461–2746, 15696–16982 | 1 580 |

**Spostrzeżenia z mapy:**

- **Granice odpowiedzialności przecinają się w jednym typie.**
  - `Recompiler` trzyma naraz stan SPIR-V, rejestry, maski, idiomy, ABI hosta i stan etapów.
  - Prawie każda funkcja lowering zna numery wiązań albo pola push constants: na przykład
    `emit_mubuf` czyta `stride`, `dst_sel` i format z push constants.
  - Dlatego ABI hosta nie da się dziś wymienić bez dotykania lowering. To główny powód podziału.
- **HS i LS nie istnieją** (`ShaderStage` ma VS/PS/CS/ES/GS).
- **Nieaktualne dokumentacje:**
  - nagłówek modułu (1–20) i komentarz 9021–9026 mówią „straight-line only”, a CFG, pętle i GS
    istnieją;
  - komentarze do numerów wiązań (1708, 2017, 2295) opisują stary układ.

## 2. Struktura `graphics/gcn-spirv`

### Zasady

1. **Wejście to `cfg::Program`, `cfg::Structure` i podprogramy wywoływane.**
   - Nie ma drugiego CFG, strukturyzacji ani `fold_exec_rooted_scc`.
   - Rekompilator używa faktów z CFG (`exec::scc_mask_tests`, `exec::scalar_writes`).
   - `Call` wkleja `Program` podprogramu w miejscu wywołania; `check_call` musi przejść.
   - Powielone ogony (`Structure::duplicated`) emituje się po prostu drugi raz.
2. **`opgpu-gcn` zostaje bez zależności** (ADR-010).
   - `rspirv` wchodzi tylko do `opgpu-gcn-spirv`.
   - Deskryptory (V#/T#/S#) dekoduje `opgpu-drawstate::descriptor`. Rekompilator dostaje ich pola
     jako klucz specjalizacji, nigdy jako przesłanki wołającego (unemups4: `VolumeBindings`,
     `StorageFormats`, domyślne wartości przy braku).
3. **ABI hosta za jednym traitem.**
   - Rdzeń nigdy nie nazywa numeru wiązania, zestawu ani offsetu push constants.
   - `HostAbi` ma dwie implementacje:
     - wykonawca (fragment 9): Vulkan, graficzne VS/PS i compute;
     - harness testowy: compute, w którym 64 wywołania = 1 fala, stan startowy z SSBO i zrzut
       stanu końcowego do SSBO.
4. **Semantyka instrukcji jak w `gcn::interp`, przypadek po przypadku.**
   - Co interpreter nazywa błędem (`Unimplemented`, `Unsupported`, `Mode`), rekompilator też
     nazywa błędem w czasie kompilacji.
   - Otwarte pytania Q-… z `port-gcn-interp.md` obowiązują obie strony.
5. **Pamięć buforów przez adres, jak na sprzęcie** (propozycja do decyzji, pytanie O-1).
   - `s_load` V# z pamięci to zwykły odczyt.
   - MUBUF/MTBUF liczą adres, krok, swizzle i kontrolę zakresu z pól V# w czasie wykonania, jak
     interpreter (8.1.x przewodnika).
   - ABI tłumaczy VA na dostęp: przez tablicę `MAP` i `bufferDeviceAddress` (MoltenVK go ma,
     MEASURED `vulkaninfo`) albo przez bufor, który wykonawca wiąże dla zakresu użycia.
   - Dzięki temu nie potrzeba śledzenia pochodzenia V# ani pól V# w push constants. Działają też
     deskryptory wyliczone w shaderze, które unemups4 odrzuca albo po cichu bierze za
     `InlineVSharp`.
   - Pochodzenie statyczne zostaje potrzebne tylko dla T# i S#, bo próbkowanie wymaga
     prawdziwego `VkImage` i samplera.

### Publiczny interfejs (szkic)

```rust
/// Pass 1: facts the executor needs before it can build the key.
pub fn analyze(p: &Program, s: &Structure, subs: &Subroutines, stage: Stage)
    -> Result<Analysis, CompileError>;
// Analysis: inputs (which launch registers are read), image/sampler uses with their source
// (UserSgpr(n) | Pointer { pair, offset } | CodeRelative { offset }), LDS size, exports.

/// Pass 2: SPIR-V for one key (image dims and formats, buffer formats when known statically,
/// MODE from RSRC1, launch layout).
pub fn emit(a: &Analysis, key: &Key, abi: &mut dyn HostAbi) -> Result<Module, CompileError>;

pub trait HostAbi {
    fn begin(&mut self, m: &mut Spv, stage: Stage) -> Result<(), AbiError>;      // entry, execution model
    fn input(&mut self, m: &mut Spv, i: Input) -> Result<Word, AbiError>;       // user/system SGPR, lane VGPR
    fn memory(&mut self, m: &mut Spv, access: &MemAccess) -> Result<Word, AbiError>; // VA -> load/store
    fn image(&mut self, m: &mut Spv, u: &ImageUse) -> Result<ImageHandle, AbiError>;
    fn lds(&mut self, m: &mut Spv, bytes: u32) -> Result<Word, AbiError>;
    fn export(&mut self, m: &mut Spv, e: &Export, live: Word) -> Result<(), AbiError>;
    fn interpolant(&mut self, m: &mut Spv, i: &Interp) -> Result<Word, AbiError>;
    fn end(&mut self, m: &mut Spv, state: &FinalState) -> Result<(), AbiError>; // test ABI dumps registers
}
```

Opis układu wejść startowych (`Input`: które SGPR to user data, TGID, TG_SIZE, które VGPR to
TIDIG, indeks wierzchołka, barycentryki) dostaje rekompilator gotowy. Liczy go warstwa SPI z
`opgpu-drawstate::Shader::rsrc2`, nie rekompilator. To odpowiednik przeniesienia `LaunchAbi` z
interpretera (ustalenie 16 portu 7).

### Moduły

Rozmiary to szacunek (ASSUMED). Port opiera się na: rozmiarze odpowiadających fragmentów
unemups4 bez komentarzy z historią zadań; interpreterze (3 593 linie na 591 opcodów), bo emisja
SPIR-V jest około 2× dłuższa od wykonania na CPU; usunięciach z sekcji 4.

| Moduł | Odpowiedzialność | Interfejs | ≈ linii | Źródło w `recompile.rs` |
|---|---|---|---|---|
| `lib.rs` | `analyze`, `emit`, `Module`, `Stage`, `Key` | publiczny | 250 | 2748–3031, 5362–5513 (kolejność przebiegów) |
| `error.rs` | `CompileError` z offsetem i `reason()` do zliczania, jak `CfgError` | publiczny | 200 | 1398–1483 |
| `abi.rs` | trait `HostAbi`, `Input`, `MemAccess`, `ImageUse`, `Export`, `Interp`, `FinalState` | publiczny; jedyna granica z wykonawcą | 350 | zastępuje 684–1380, 1704–2459, 15149–15616 |
| `spv.rs` | cienka warstwa nad `rspirv`: typy, stałe, GLSL.std.450, zmienne `Function` podnoszone do bloku wejścia, capabilities na żądanie | `Spv` (wewn.) | 450 | 61–92, 4078–4089, 6241–6271, 6306–6333, 14424–14455 |
| `analysis.rs` | fakty o programie: rodzaj definicji SGPR (maska/wartość) z `scalar_writes`, odczyty wejść startowych, rejestry masek czytane jako wartość | `Facts` (wewn.) | 700 | 3810–4070, 4580–4742, 5132–5308 (bez śledzenia V#) |
| `resources.rs` | pochodzenie T#/S# (para user SGPR + offset, user SGPR, względem kodu po `s_getpc`), lista użyć dla wykonawcy; deskryptor wyliczony w shaderze → błąd | `ImageUse` | 600 | 809–869, 5310–5360, 11209–11244 |
| `regs.rs` | plik rejestrów: slot `u32` kanoniczny, widoki typowane, M0, wartości startowe z `HostAbi::input`, ewaluacja operandów (inline, literał) | `Regs` (wewn.) | 700 | 6335–6981, 7348–7372 |
| `mask.rs` | EXEC/VCC/pary SGPR/SCC jako `bool` pasa, algebra b64, saveexec, CMPX, warunki skoków per pas, lista odmów całofalowych (sekcja 5) | `Masks` (wewn.) | 600 | 7205–7346, 9021–9368, 6766–6846 |
| `flow.rs` | `Region` → `OpSelectionMerge`/`OpLoopMerge`, `Break`/`Continue`, powielone ogony, wklejanie `Call`, `s_endpgm` | `emit_region` (wewn.) | 700 | 1485–1702, 5766–6194 |
| `salu.rs` | SOP1, SOP2, SOPK, SOPC, SOPP (bez skoków), `s_getpc`, `s_setreg` MODE | wewn. | 900 | 6983–7203, 9505–9884 |
| `valu/fp.rs` | MODE (denormale, IEEE, DX10_CLAMP), CLAMP, OMOD, modyfikatory, konwersje, NaN, f16 | wewn. | 600 | 8820–9019 |
| `valu/vop.rs` | VOP1 i VOP2 (także ich kodowania VOP3) | wewn. | 1 300 | 7374–7955, 15619–15694 |
| `valu/vop3.rs` | opcody tylko-VOP3: `mad`/`fma`/`bfe`/`bfi`/`alignbit`/`med3`/`sad`/`cube*`/`div_*`/`mul_hi`/`mad_u64` | wewn. | 1 200 | 7986–8818 |
| `valu/cmp.rs` | VOPC i porównania VOP3, `v_cmp_class`, CMPX | wewn. | 450 | 9370–9503, 9886–9925 |
| `smem.rs` | SMRD: `s_load_*` (odczyt pamięci przez ABI), `s_buffer_load` z kontrolą zakresu | wewn. | 350 | 9927–10074 |
| `buffer.rs` | MUBUF/MTBUF: adres (8.1.5, idxen/offen/swizzle), kontrola zakresu, odczyt i zapis, `glc`/`slc` | wewn. | 1 000 | 10596–11501 |
| `format.rs` | dfmt/nfmt/`dst_sel` (tabele 8.4, 12.10, 12.11), statycznie z klucza albo `OpSwitch` z V# | wewn. | 500 | 11947–12368 |
| `image.rs` | MIMG: sample/gather/`_C`/`_O`/`_L`/`_LZ`/load/store, `dmask`, odtworzenie kierunku kostki przy próbce | wewn. | 1 200 | 12427–13177, 13653–13850 |
| `lds.rs` | DS (granica `min(M0, LDS)`), atomiki LDS, `s_barrier`, operacje quad (sekcja 5) | wewn. | 600 | 13179–13651 |
| `io.rs` | EXP i VINTRP przez `HostAbi::export`/`interpolant` | wewn. | 400 | 12370–12425, 14168–14422 |

Razem około 12 100 linii. Największy moduł (`valu/vop.rs`) ma 1 300 linii, więc każdy da się
przeczytać za jednym posiedzeniem. Testy są osobno (sekcja 3 i 6):

- harness Vulkan, około 600 linii;
- ABI testowe, około 500 linii;
- przypadki i korpusy, około 500 linii.

Gdzie trafia reszta unemups4:

- **Do wykonawcy (fragment 9):**
  - numery wiązań i push constants (odp. 3);
  - deklaracje wejść i wyjść VS/PS (część odp. 14);
  - przekazywanie warstwy przez `Location 15`.
- **Do warstwy SPI w `opgpu-drawstate`:** dekodowanie `RSRC2` (odp. 2).
- **Nie teraz:**
  - ES/GS (odp. 15);
  - idiomy (odp. 5);
  - analiza jednolitości (część odp. 4).

Powody są w sekcji 4.

## 3. Podfragmenty

Pokrycie (MEASURED): program jest pokryty po podfragmencie k, gdy każda rodzina jego instrukcji
jest obsłużona w podfragmentach ≤ k. Zliczenie idzie po kodzie osiągalnym z `Program::build`
(narzędzie w scratchpadzie, sekcja 7). Mamy 203 programy unemups4 (177 PS, 20 VS, 6 CS), 159
programów LLVM (wszystkie `amdgpu_ps`) i 275 przypadków.

| | Zakres | Moduły | ≈ linii | unemups4 | LLVM | przypadki |
|---|---|---|---|---|---|---|
| **8a** | Szkielet: `HostAbi`, `spv`, `regs`, SALU, EXP/VINTRP przez ABI, kod liniowy; harness Vulkan i ABI testowe | lib, error, abi, spv, regs, salu, io, analysis (część) | 3 300 + 1 100 testów | 0 | 0 | 68 |
| **8b** | VALU i maski | valu/*, mask | 3 150 | 97 | 39 | 224 |
| **8c** | Przepływ: regiony, pętle, ogony, `Call`, skoki całofalowe per pas | flow | 700 | 145 | 159 | 228 |
| **8d** | Pamięć: SMRD, MUBUF/MTBUF, formaty | smem, buffer, format | 1 850 | 173 | 159 | 253 |
| **8e** | Obrazy: pochodzenie T#/S#, MIMG | resources, image | 1 800 | 196 | 159 | 253 |
| **8f** | LDS, DS, bariery, wiele fal w workgroup | lds | 600 | 200 | 159 | 264 |

Kolumny korpusów są skumulowane. Trzy programy unemups4 i 11 przypadków poza tabelą zawierają
operacje całofalowe (sekcja 5) i w 8a–8f kończą się nazwanym błędem. `s_wqm_b64 exec, exec` w 3 PS
pokrywa 8f przez `gl_HelperInvocation` (sekcja 5), a wtedy unemups4 ma 203/203.

**Wyrocznie każdego podfragmentu:**

1. **`spirv-val --target-env vulkan1.1`** (SPIRV-Tools v2026.4) na każdym wyemitowanym module:
   z korpusów i z przypadków, także z modułów odrzuconych przez test różnicowy.
2. **Test różnicowy z `gcn::interp`.**
   - Dla każdego przypadku z `interp_cases.txt` w zasięgu podfragmentu: interpreter wykonuje falę,
     a moduł z ABI testowym biegnie jako compute (64 wywołania = 1 fala).
   - ABI testowe wczytuje `init` (SGPR, VGPR, EXEC, VCC, M0, MODE, LDS, regiony pamięci) i zrzuca
     rejestry wymienione w `expect`.
   - Porównanie bit w bit. Przypadki z `open Q-…` porównują się tak samo, bo obie strony mają tę
     samą odpowiedź.
   - Przypadek, który rekompilator odrzuca nazwanym błędem, musi być na liście oczekiwanych odmów
     (sekcja 5); każda inna odmowa to porażka.
3. **Korpusy (od 8b):**
   - każdy program unemups4 i LLVM w zasięgu przechodzi `spirv-val`;
   - program LLVM uruchomiony z losowymi wejściami (ziarno stałe) daje te same eksporty i zapisy
     co interpreter;
   - w 8c to jest test hipotezy H-pas (sekcja 5).
4. **Ręczne programy `tests/data/cfg/*.s`** (od 8c): każda forma drzewa regionów, w tym
   `two_latches`, `cross_edge_dup` i `kill_shared`.

Wykonawca (fragment 9) dopisuje drugą implementację `HostAbi` (graficzne VS/PS). Jej test to
render korpusu VS/PS do pliku i porównanie z eksportami interpretera.

## 4. Czego nie przenosić

| Co | Miejsce | Powód |
|---|---|---|
| Wyjątek „legacy LN modules” w liczeniu wyjść GS | 1542–1624 | Reguła z jednej gry we wspólnej warstwie (jak ustalenie 17 portu 6). GS i tak nie wchodzi teraz |
| Kotwica puli stałych `base == image_container_end` („header_addr+28”) | 11691, 11503–11820 | Dokładna równość zmierzona na shaderach LN. Pula przez `s_getpc` staje się zwykłym użyciem `CodeRelative`: wykonawca wiąże strony kodu jak bufor, nie ma składania V# w czasie kompilacji ani `ps4_core::BoundedRead` |
| Limity strumieni 6/4, podział push constants 20/12, `MAX_*` tekstur i obrazów „measured on LN/UE4” | 1720–1840, 2044–2109, 2257 | To limity układu wiązań wykonawcy, a nie fakty o GCN. Przy adresowaniu przez `HostAbi::memory` nie ma ich wcale |
| Osobna ścieżka emisji dla jednego bloku („byte-stable for goldens”, Celeste) | 5452–5462 | Druga ścieżka tej samej semantyki. Jeden blok to `Region::Block` |
| `cfg::fold_exec_rooted_scc` | 5428–5434 | Przepisuje CFG decyzją rekompilatora. Nasz CFG podaje fakt `scc_mask_tests` (port 6, ustalenie 11), a decyzja zostaje w `mask.rs` |
| `InlineVSharp` jako domyślne źródło deskryptora | 5359 | Cichy wybór, gdy pochodzenie jest nieznane. W tym projekcie V# nie potrzebuje pochodzenia, a T#/S# bez pochodzenia to błąd |
| Błąd foldu MTBUF połykany, potem ścieżka pull | 11284–11298 | Cicha zmiana ścieżki |
| Nieznany dfmt czytany jako surowy dword, nieznany nfmt jako unorm, `dst_sel` 2/3 → składowa 0 (komentarz mówi co innego) | 12049, 12078, 12280 | Ciche złe wartości. Tabela 8.4 przewodnika ma znaczenie dla każdego selektora, a format spoza modelu to nazwany błąd (jak w interpreterze) |
| Zerowe pola push constants degenerują odczyt (indeks 0, krok 0, kanały 0.0) | 15383–15388 | Brak danych daje wynik zamiast błędu |
| `STORAGE_IMAGE_FORMAT` Rgba16f przy niepodanym formacie, `stride_bytes` 16 jako „placeholder” | 1055, 1186, 13885 | Wartości domyślne zamiast danych. Format bierzemy z T# przez klucz |
| Nadmiar strumieni składany na ostatni strumień (dopiero `finish` to odrzuca) | 15491–15579 | Stan pośredni jest błędny, a poprawność zależy od późniejszego sprawdzenia |
| Atrybut PS ≥ 32 → tożsamość, „dangling” atrybut → 0 („our choice for hardware-undefined data”) | 580–621 | Wybór bez źródła. `SPI_PS_INPUT_CNTL.DEFAULT_VAL` i `OFFSET` należą do warstwy SPI wykonawcy. Nieopisany przypadek to pytanie do konsoli |
| `s_mov_b32 vcc_*` odrzucane poza „value mode”, `scalar_scc_const.unwrap_or(false)`, nieznane SCC = 0 | 7134, 9531, 9640 | Ciche no-op i domyślne wartości. Niezapisany rejestr ma wartość z zerowej inicjalizacji jawnie, w jednym miejscu (`regs.rs`) |
| Porównanie „waterfall” deskryptora = stała `true` | 8063–8068 | Przybliżenie poprawne tylko w rozpoznanym idiomie bindless. Bindless nie wchodzi teraz |
| `s_andn2_b64 X, exec` = `false` przy statycznym EXEC (świadek: LN PS) | 9553–9580 | Wynika z ogólnej algebry `bool` (`x & !true`), nie potrzeba osobnej reguły |
| `s_wqm_b64` jako tożsamość | 7207–7240 | Poza PS to fałsz. W PS dokładne jest `exec := true` przy `exec₀ = !gl_HelperInvocation` (sekcja 5) |
| VINTRP bez M0 i barycentryk (`DIVERGENCE(interp)`) | 12370–12425 | Inna semantyka niż interpreter, więc test różnicowy jej nie sprawdzi. Interpolację liczy `HostAbi::interpolant`: wykonawca bierze sprzętową (`Location`), ABI testowe liczy `P0 + i·P10 + j·P20` z LDS jak interpreter |
| `image_load`/`store`: wartość warstwy DA sprawdzona i porzucona; `InvocationId` = 0 | 13019–13177, 14526 | Ciche zgubienie współrzędnej. Albo obsłużyć, albo nazwany błąd |
| Idiom dzielenia (`v_div_*` → `OpFDiv`) | 8712–8818, `div_idiom.rs` (599) | Zastępuje trzy instrukcje innym wynikiem (ULP, denormale, VCC). Każdą z trzech lowerujemy jak przewodnik i interpreter (Q-div-scale wspólne) |
| Idiom kostki (dopasowanie sekwencji `v_cube*` → kierunek, gość dostaje 0.5 zamiast addendu) | 7957–7984, `cube_idiom.rs` (506) | Rejestr dostaje wartość inną niż na sprzęcie. Kierunek odtwarzamy lokalnie przy próbce z `(face, s, t)` z tabeli 8.9, bez szukania sekwencji |
| Analiza jednolitości dla `v_readfirstlane` | 3033–3737 | Buduje drugi CFG (`build_cfg` + `structurize`); 0 użyć `v_readfirstlane` w obu korpusach (MEASURED). Na teraz nazwany błąd; wraca razem z emulacją fali 64 (sekcja 5) |
| Tablice deskryptorów (bindless, `OpSwitch` po elemencie) | 10179–10594, `desc_array.rs` (917) | 0 instrukcji `addr64` w korpusach (MEASURED). Wymaga decyzji wykonawcy o tablicach deskryptorów. Odłożone do shadera z gry |
| ES/GS jako compute, ringi | odp. 15, `esgs_ring.rs`, `gsvs_ring.rs`, `sendmsg.rs` (2 346) | 0 programów ES/GS w korpusach. Sposób emulacji geometrii to decyzja wykonawcy. Wraca jako osobny fragment |
| Martwy kod | `predicates` (4429, zapis 9209, brak odczytu); `GfxLaunch::from_rsrc2`/`es` bez wywołań (355, 364); nieużywany parametr `_block` i `offset: 0` w `cond_bool_for_branch` (6176); `let _ = (stage, tgt)` (14292); podwójne `#[allow]` (10935) | Nic go nie używa |
| Nieaktualne komentarze | 1–20, 1708, 2017, 2295, 5425, 9021, 13494 | Opisują stan sprzed CFG i stary układ wiązań |

**Co przechodzi:**

- model jednego wywołania;
- dwa widoki rejestru;
- `OpSelect` dla zapisów VGPR przy dynamicznym EXEC;
- `bool` pasa dla masek;
- przewidywanie zapisu maski jako wartości (`sgpr_def_of`, w `analysis.rs` z typowanego
  `scalar_writes`);
- predykowane zapisy eksportu;
- lowering pojedynczych opcodów tam, gdzie zgadza się z interpreterem;
- zerowa inicjalizacja zmiennych.

## 5. Fala 64 na MoltenVK (pomiar)

### Co daje urządzenie (MEASURED)

Sprzęt: Apple M5 Pro, MoltenVK 1.4.2, loader 1.4.363, `apiVersion` 1.4.357. Źródła: `vulkaninfo`
i sonda (kod w sekcji 7).

| Właściwość | Wartość |
|---|---|
| `subgroupSize` | 32 |
| `minSubgroupSize` / `maxSubgroupSize` | 4 / 32 |
| `requiredSubgroupSizeStages` | brak (0) |
| `subgroupSizeControl`, `computeFullSubgroups` | tak, tak |
| `subgroupSupportedStages` | `TESSELLATION_CONTROL`, `FRAGMENT`, `COMPUTE` (**bez VERTEX**) |
| `subgroupSupportedOperations` | BASIC, VOTE, ARITHMETIC, BALLOT, SHUFFLE, SHUFFLE_RELATIVE, CLUSTERED, QUAD, ROTATE, ROTATE_CLUSTERED |
| `quadOperationsInAllStages` | tak |
| `maxComputeSharedMemorySize` | 32 768 |
| `shaderSharedInt64Atomics` | nie |
| `bufferDeviceAddress`, `vulkanMemoryModel`, `shaderDemoteToHelperInvocation` | tak, tak, tak |

Sonda: compute `local_size_x = 64`, 9 wariantów tworzenia pipeline'u, każdy uruchomiony na 4
grupach:

- **Każdy wariant daje `VK_SUCCESS`**, także `requiredSubgroupSize = 64` i `= 16`. Każdy działa z
  `gl_SubgroupSize` = 32 i 2 subgrupami na grupę.
  - Wymaganego rozmiaru MoltenVK nie odrzuca, ale też nie stosuje.
  - Według specyfikacji (ASSUMED, nie czytana w tej sesji) jest to błędne użycie API: etap nie
    jest w `requiredSubgroupSizeStages`, a 64 > `maxSubgroupSize`.
  - Wniosek: **wymagać 64 się nie da, a próba nie zgłasza błędu.** Rekompilator nie może opierać
    się na tej ścieżce ani na samym sukcesie tworzenia pipeline'u.
- **Układ:** `gl_LocalInvocationIndex = gl_SubgroupID · 32 + gl_SubgroupInvocationID` we
  wszystkich 256 wywołaniach każdego wariantu, a `subgroupBallot` zgadza się z pasami subgrupy.
  Połowa fali GCN to więc jedna subgrupa. Specyfikacja tego nie gwarantuje (ASSUMED), więc
  emulacja musi to sprawdzać przy starcie.

### Które instrukcje potrzebują całej fali (MEASURED)

Zliczenie po kodzie osiągalnym. Rejestry masek śledzone są liniowo w kolejności adresów
(przybliżenie). Klasy:

- **W1:** operacje międzypasowe na danych: `v_readlane`, `v_writelane`, `v_readfirstlane`,
  `v_mbcnt_*`, `ds_swizzle`, `s_quadmask`, `s_wqm`.
- **W2:** maska (EXEC, VCC albo para SGPR zapisana porównaniem) czytana jako wartość, na przykład
  `s_bcnt1_i32_b64 exec`, `v_mov_b32 v0, vcc_lo`, `s_cmp` na połówce maski.
- **W3:** SCC = „maska ≠ 0” (redukcja „któryś pas”) użyte przez skok albo `s_cselect`.
- **W4:** skok na warunku całej fali: `s_cbranch_vccz/vccnz/execz/execnz`.

| Korpus | Programy | W1 | W2 | W3 | W4 |
|---|---|---|---|---|---|
| unemups4 | 203 | 3 programy: `s_wqm_b64 exec, exec` ×3 (PS) | 0 (poza tym samym `s_wqm`) | 6 skoków w 6 programach | 47 skoków w 35 programach: `vccz` 28, `vccnz` 12, `execz` 7 |
| LLVM gfx701 (PS) | 159 | 0 | 0 | 99 skoków w 65 programach | 622 skoki w 100 programach: `execz` 430, `execnz` 9, `vccz` 78, `vccnz` 105 |
| `interp_cases.txt` | 275 | 10 przypadków: `ds_swizzle` 2, `v_mbcnt_lo` 2, `v_mbcnt_hi` 1, `v_readlane` 1, `v_writelane` 1, `v_readfirstlane` 2, `s_quadmask` 1, `s_wqm_b64` 1 | 0 | 0 | 3 przypadki |

Liczba W3 jest równa sumie `exec::scc_mask_tests` po programach (6 + 99), więc zliczenie zgadza
się z CFG.

Skąd VCC przy skokach VCC:

- **LLVM:** wszystkie 183 skoki biorą VCC z `s_and_b64 vcc, exec, s[…]` (104), `s_andn2_b64 vcc,
  exec, s[…]` (78) albo `s_mov_b64 vcc, s[…]` (1). To test „któryś aktywny pas”, a ramiona są
  zamaskowane przez EXEC.
- **unemups4:** wszystkie 40 skoków biorą VCC wprost z `v_cmp_*` (ręcznie pisany korpus).

### Hipoteza H-pas i jej granice

**H-pas (ASSUMED):** w kodzie z kompilatorów strukturalnych (LLVM, ACO, SC Sony) zamiana
warunku W3/W4 na bit własnego pasa daje każdemu pasowi te same obserwowalne wyniki. Powody:

1. ramiona, których pas „nie powinien” wykonać, są dla niego zamaskowane EXEC;
2. wartości SGPR zmienione w pominiętym ramieniu nie są przez ten pas czytane później.

Hipotezę sprawdza 8c testem różnicowym na 159 programach LLVM. Wiadomo, gdzie jest fałszywa:

- **VCC z `v_cmp` o rozbieżnym wyniku.**
  - Sprzęt (VCCZ = całe VCC == 0): gdy któryś pas ma 1, wszystkie pasy idą w ramię fall z
    pełnym EXEC.
  - Wersja per pas wysyła pasy z 0 w ramię taken.
  - Dotyczy 40 skoków unemups4 i przypadku `s_cbranch_vccz.vcc_outside_exec`; unemups4 opisuje to
    jako „KNOWN ASYMMETRY”.
  - Poprawne lowering wymaga dowodu, że VCC jest jednolite, albo redukcji 64 pasów. Inaczej to
    nazwany błąd (pytanie O-3).
- **SALU w ramieniu pominiętym per pas**, którego wynik jest czytany za scaleniem. Sprzęt
  wykonuje SALU w ramieniu z każdym EXEC ≠ 0. Na wyjściu LLVM ASSUMED nieobecne: analiza
  rozbieżności trzyma takie wartości w VGPR. Dla SC Sony nieznane.

### Opcje emulacji

Koszt zmierzony: 16 384 grupy po 64 wywołania, pętla 1 024 iteracji, najlepszy z 5 przebiegów,
znaczniki czasu GPU (MEASURED).

| Wariant | Czas | Narzut ponad ALU | Wynik ballot 64 |
|---|---|---|---|
| tylko ALU (podłoga) | 2,156 ms | — | — |
| `subgroupBallot` (32 pasy, błędny dla fali 64) | 2,084 ms | ≈ 0 | 1 048 576/1 048 576 błędnych |
| ballot 64: `atomicOr` w pamięci workgroup + 3 bariery | 10,960 ms | +8,8 ms (×5,1) | 0 błędnych |
| ballot 64: para subgrup 32 + wymiana w pamięci workgroup + 2 bariery | 5,571 ms | +3,4 ms (×2,6) | 0 błędnych |
| `v_readlane` 64: tablica w pamięci workgroup + 2 bariery | 5,295 ms | +3,1 ms (×2,5) | — |
| `v_readlane` w obrębie subgrupy (`subgroupBroadcast`) | 2,308 ms | +0,15 ms | — |

Ocena opcji:

1. **Pamięć workgroup na maski i wartości.**
   - Działa tylko w compute: VS i PS nie mają pamięci workgroup. Wymaga grupy będącej
     wielokrotnością 64; fala GCN w CS to 64 kolejne `LocalInvocationIndex` (ASSUMED, zgodne z
     ABI SPI).
   - Bariera musi stać w jednolitym przepływie. W modelu jednego wywołania pas z wyłączonym EXEC
     jest już gdzie indziej, więc region z operacją całofalową trzeba emitować bez skoków per
     pas: wszystkie wywołania idą ścieżką fali, a EXEC jest predykatem. Oznacza to drugi tryb
     emisji w `flow.rs` i `mask.rs`.
   - Koszt: ×5 na operację z atomikami.
   - Poprawna dla W1/W2/W3/W4 w CS.
2. **Para subgrup 32.**
   - To samo ograniczenie do compute i jednolitego przepływu.
   - Koszt ×2,6: o połowę taniej niż atomiki, bo ballot w subgrupie jest prawie darmowy, a do
     pamięci idą tylko dwa słowa.
   - Wymaga subgrupy = połówki fali: zmierzone tak, ale bez gwarancji specyfikacji, więc
     sprawdzane przy starcie, z nazwanym błędem przy innym układzie. Plus `REQUIRE_FULL_SUBGROUPS`,
     które przechodzi.
   - Operacje w obrębie połówki (`v_readlane` ze stałym pasem z tej samej połówki, `ds_swizzle` w
     trybie masek bitowych, który przewodnik definiuje w grupach po 32 pasy) są tu dokładne i
     prawie darmowe (+0,15 ms).
3. **Operacje quad SPIR-V** (FS, CS; `quadOperationsInAllStages`).
   - `s_wqm`, `s_quadmask` i `ds_swizzle` w trybie `quad_perm` działają w czwórkach kolejnych
     pasów. Czwórka nigdy nie przekracza granicy subgrupy 32, więc te operacje mapują się dokładnie
     na `OpGroupNonUniformQuad*`.
   - W PS `s_wqm_b64 exec, exec` (3 programy unemups4) jest dokładne nawet bez operacji quad:
     Vulkan uruchamia wywołania pomocnicze w każdej czwórce z żywym pikselem, więc przy
     `exec₀ = !gl_HelperInvocation` wynik WQM to `true` (ASSUMED według semantyki helperów; do
     sprawdzenia testem w 8f).
4. **Nazwane błędy.**
   - Koszt zerowy, poprawność przez odmowę.
   - Strata pokrycia (MEASURED): 0 programów w obu korpusach, bo W1/W2 nie występują poza
     `s_wqm`; 10 przypadków `interp_cases`.
   - W VS jedyna opcja dla W1/W2: brak subgrup i pamięci workgroup.

**Zalecenie:**

- 8a–8f: model jednego wywołania. W3/W4 per pas (H-pas, sprawdzana w 8c). W1/W2 to nazwany błąd
  z listą odmów, z dwoma wyjątkami: `s_wqm_b64 exec, exec` w PS i operacje quad w FS/CS.
- **Emulacja fali 64** (para subgrup 32 + pamięć workgroup, tryb emisji bez skoków per pas) to
  osobny, późniejszy fragment, tylko dla CS. Powstaje dopiero, gdy shader z gry go potrzebuje
  (krok na Legionie: zrzut shaderów z gry i zliczenie tym samym narzędziem).
- **Nigdy** `requiredSubgroupSize = 64` na MoltenVK.

## 6. Harness różnicowy: runner Vulkan czy ewaluator CPU

| | Runner compute na `ash` (bez okna) | Port ewaluatora SPIR-V na CPU |
|---|---|---|
| Rozmiar | ≈ 600 linii (instancja z portability enumeration, urządzenie, bufory host-visible, pipeline compute, dispatch, odczyt) plus ABI testowe ≈ 500. Sonda w C ma 226 linii i robi to samo bez obsługi błędów | `spirv_eval/mod.rs` w unemups4 ma 1 877 linii i 80 opcodów SPIR-V, ale tylko jeden blok liniowy. Doliczyć: `OpBranch*`/`OpLoopMerge`/`OpSwitch` (≈ 300), wiele wywołań z barierami i pamięcią workgroup (≈ 400), obrazy, operacje quad i subgrup (≈ 500). Razem ≈ 3–3,5 tys. linii, które same wymagają review (ADR-008) |
| Co sprawdza | Rzeczywisty sterownik docelowy: MoltenVK → SPIRV-Cross → Metal. Łapie też różnice precyzji, NaN i denormali hosta, czyli to, co zobaczy gra | Strukturę modułu przeciw interpreterowi. Arytmetyka ewaluatora z założenia „mirrors the interp oracle's exact f32 semantics” (nagłówek `spirv_eval`), więc wyrocznia jest częściowo kołowa: nie wykryje, że `FMin` albo `Exp2` zachowuje się na GPU inaczej niż w specyfikacji |
| Środowisko | Mac: MoltenVK (MEASURED: compute bez powierzchni działa). Linux CI: lavapipe albo RADV bez ekranu. Test `#[ignore]` bez sterownika, jak testy korpusów | Wszędzie, w `cargo test` |
| Zależność | `ash` (MIT/Apache-2.0) tylko w dev-dependencies | brak nowych (`rspirv` jest już) |
| Ryzyko | Niedeterminizm transcendentalnych na różnych GPU: porównanie z budżetem ULP dla `v_sin`/`v_exp` itd. (Q-transcendental-precision) | Rozjazd ewaluatora i sterownika ukryty aż do fragmentu 9 |

**Zalecenie: runner na `ash`.**

- Ten sam kod z drugą implementacją `HostAbi` staje się szkieletem wykonawcy (fragment 9), a
  ewaluator CPU zostałby kodem tylko testowym.
- `spirv-val` zostaje wyrocznią statyczną, której CI nie może pominąć.
- Pytanie O-2: czy CI ma sterownik (lavapipe).

## 7. Odtworzenie pomiarów

Kod pomiarów jest jednorazowy, poza repo (nie do merge):

- sonda fali 64: `probe.c`, `info.comp`, `bench.comp`. Kompilacja `glslangValidator -V --target-env
  vulkan1.3 -DMODE=n bench.comp` i `cc probe.c -lvulkan`. Wynik w `probe.out`;
- zliczanie: crate `wavecount` z zależnością path na `graphics/gcn` z tej gałęzi; uruchomienie
  `UNEMUPS4=~/src/unemu-org/unemups4 GCN=…/graphics/gcn wavecount`.

Ścieżki są w raporcie dla koordynatora. Jeśli ma to zostać, sonda pasuje do `tests/experiments/`,
a zliczanie do testu `#[ignore]` w `graphics/gcn-spirv` (8a).

## Otwarte pytania

1. **O-1: bufory przez adres czy przez wiązania?**
   - Zasada 5 proponuje adresowanie VA w shaderze (pola V# w czasie wykonania, tłumaczenie VA
     przez ABI), zamiast śledzenia pochodzenia V# i pól w push constants jak w unemups4.
   - To zmienia kontrakt z wykonawcą i styka się z S10 (spójność pamięci) i z tablicą `MAP`
     (BDA vs wiązanie zakresu). Decyzja koordynatora lub właściciela; ewentualnie zmiana rozdziału
     09.
2. **O-2: sterownik Vulkan w CI** (lavapipe) dla testu różnicowego.
3. **O-3: `s_cbranch_vccz/vccnz` na VCC z rozbieżnego `v_cmp`.** Lekka analiza jednolitości (VGPR
   wywiedzione tylko z SGPR i stałych) czy nazwany błąd? Dotyczy 40 skoków korpusu unemups4; w LLVM
   0.
4. **O-4: `rspirv` (Apache-2.0, trzy zależności przechodnie: `spirv`, `rustc-hash`, `bitflags`)
   czy własny emiter słów SPIR-V** (szacunek ≈ 700 linii)? ADR-010 wymaga uzasadnienia nowej
   zależności. Za `rspirv`: typowane opcody, używa go unemups4. Przeciw: druga zależność
   zewnętrzna w `graphics/` po `libc`.
5. **O-5: SALU w ramionach pominiętych per pas w kodzie SC Sony** (H-pas, punkt 2). Krok na
   Legionie: zrzut shaderów z gry, zliczenie W1–W4 i zapisów SGPR w regionach rozbieżnych.
6. **O-6: kolejność `LocalInvocationIndex` → subgrupa.** Zmierzona liniowa, a gwarancji w
   specyfikacji nie znamy (ASSUMED). Emulacja fali 64 musi ją sprawdzać przy starcie.
7. **O-7: wejścia startowe (`Input`)** liczy warstwa SPI. Moduł w `opgpu-drawstate` (dekodowanie
   `RSRC2` dla CS/VS/PS) potrzebny przed 8a jako mały fragment albo jako część 8a po stronie
   testów.

## Źródła

- unemups4 `crates/gcn/src/recompile.rs`, `uop.rs`, `div_idiom.rs`, `cube_idiom.rs`,
  `desc_array.rs`, `esgs_ring.rs`, `gsvs_ring.rs`, `sendmsg.rs`, `tests/spirv_eval/mod.rs` @
  `677473512722` (READ).
- `docs/research/port-gcn-cfg.md`, `port-gcn-interp.md`, rozdział 09.
- AMD Sea Islands ISA (2013): 3.3 (EXEC i skoki), 8.1 (bufory), 8.9 (kostka), rozdział 12
  (`DS_SWIZZLE`, `S_WQM`), cytowane za notatkami portów 6 i 7.
- `vulkaninfo` (Vulkan-Tools 1.4.363) i sonda na Apple M5 Pro, MoltenVK 1.4.2 (MEASURED,
  2026-10-18).
