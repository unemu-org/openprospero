# S11: runtime GPU z unemups4 (i F4: odtwarzacz zrzutów)

Spike `op-5ry.15` i fundament `op-5ry.4`. Data: 2026-10-17. Mac (M5 Pro, macOS 27, MoltenVK
z Homebrew, Vulkan 1.4.363), unemups4 @ `6774735`. Gałąź `spike/s11` od `201a265`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj;
- **READ**: przeczytane w kodzie unemups4, z odnośnikami `plik:linia`;
- **ASSUMED**: wniosek.

Analizę splątania przeczytał agent badawczy; prototyp zbudowałem i uruchomiłem sam.

## Wynik w skrócie

**Kod GPU z unemups4 nadaje się na runtime, ale po refaktorze. Na samodzielny proces
(`opgpu`) potrzeba około 2–3 tys. linii zmian w unemups4; do samego prototypu wystarczyła jedna
11-liniowa poprawka.**

- **Crate'y GPU nie zależą od reszty emulatora** (READ, Cargo.toml + Cargo.lock):
  - `ps4-gnm`, `ps4-gcn` i `ps4-gpu` zależą tylko od `ps4-core` i od siebie nawzajem;
  - nic nie sięga do `memory`, `kernel`, `libs`, `cpu`, `syscalls` ani `loader`;
  - całe sprzężenie idzie przez około 8 globalnych „szwów” w `ps4-core` (`Registered<dyn T>`),
    które host rejestruje przy starcie;
  - między dekoderem PM4 a Vulkanem jest już czysta granica: lista `Vec<BackendCmd>`.
- **Prototyp działa na Macu (MEASURED).** Własny zrzut (komunikaty protokołu i obrazy stron) zawiera
  shader GCN VS i PS z korpusu unemups4, bufor wierzchołków z V#, bufor wyświetlania i PM4. Ścieżka:
  1. `opgpu-replay` podaje go `Executor`owi z `ps4-gnm`;
  2. executor rekompiluje oba shadery GCN do SPIR-V i wysyła 10 komend backendu;
  3. `AshBackend` z `ps4-gpu` renderuje na **MoltenVK**, a flip prezentuje obraz.

  Kolor pikseli `ff 40 80 ff` to dokładnie stała `flat_color_ps` (1.0, 0.25, 0.5, 1.0).
- **Prawdziwa klatka Celeste się nie wyrenderuje**, bo zrzuty z konsoli (`data/celeste-real-dcb`,
  `ps4-gnm-scrape`) zawierają tylko bajty DCB. Brakuje shaderów, buforów, tekstur i celów
  renderowania. Konwerter i odtwarzacz przechodzą wszystkie 600 submitów Celeste prawdziwym
  executorem: 600 flipów, 5 draw i 1 EOP na klatkę. Draw są odraczane z braku pamięci.
- **Trzy blokery na drodze do czystego runtime:**
  1. założenie „adres gościa == adres hosta”;
  2. polityka fence dostrojona pod gry (domyślnie wstrzymuje etykiety);
  3. backend Vulkan wymaga okna.

  Pierwszy bloker jest **sprzeczny z rozdziałem 09** (niżej). Kod GPU nie buduje się też na macOS
  bez poprawki w `ps4-core` (`guestwatch.rs`).

## Najpierw: sprzeczności z rozdziałem 09

1. **Wspólna pamięć: runtime czyta pamięć procesu pod jego własnymi adresami (READ, MEASURED).**
   - `IdentityMem` (`gnm/src/idmem.rs:20-77`, `get_host_ptr(a) == a`), widok PM4 w miejscu
     (`gnm/src/pm4/decode.rs:292-318`), etykiety (`exec.rs:9303-9345`), shadery
     (`exec.rs:2496,4021,4272,6251`) oraz `AshBackend` (`gpu/src/backend.rs:3779,4615,4683,5301`)
     zakładają adres hosta == adres gościa.
   - W emulatorze to prawda. W `opgpu` jako osobnym procesie (vhost-user) oznaczałoby to
     mapowanie każdej strony GPU-visible procesu Sony **pod tym samym adresem** w procesie
     runtime. Na macOS arm64 jest to niemożliwe:
     - wszystko poniżej 4 GiB to `__PAGEZERO`, a pliki wykonywalne Sony ładują się pod 0x400000
       (S04);
     - biblioteki i sterty hosta leżą pod losowymi adresami. Zmierzone: `0x2_0000_0000`,
       `0x7d_0000_0000` i `0x7e_4000_0000` były zajęte w kolejnych uruchomieniach prototypu;
       `0xf0_0000_0000` przeszło 5 z 5 razy.
   - Na Linuksie (Legion) jest łatwiej, ale nadal nie ma gwarancji.

   Wniosek: rozdział 09 („kernel eksportuje mapowania VA → strona”) zostaje, ale **runtime musi
   tłumaczyć VA na offset w regionie** (zmiana 1 niżej). To nie jest opcja. Prototyp lustruje VA
   tylko dlatego, że sam wybiera bazę zrzutu.
2. **Kształt submitu (READ).** Executor przyjmuje jedną parę DCB + CCB na submit
   (`SubmitRange`, `gnm/src/driver.rs:14`). `IT_INDIRECT_BUFFER` jest śledzony tylko na kolejkach
   compute; na grafice jest logowany jako nieobsłużony (`exec.rs:625-638`). „Submit (lista IB)”
   z rozdziału 09 wymaga, żeby runtime podążał za łańcuchami IB na grafice (zmiana 6). Szkic 0
   protokołu niesie więc co najwyżej jeden DCB i jeden CCB.
3. **Fence (READ).**
   - Rozdział 09 mówi: „po sygnale opgpu zapisuje etykietę i wysyła fence zakończony”.
   - unemups4 domyślnie **wstrzymuje** etykiety EOP/EOS, a zapisuje je dopiero, gdy uzna, że gra
     odpytuje (`gnm/src/fence_policy.rs:188-270`). Do tego dochodzą ratunkowe ścieżki dla Little
     Nightmares (`throttle_completion.rs`, `chunk_retire.rs`, łącznie około 1,5 tys. linii).
   - Dla OpenProspero to trzeba zastąpić wiernym zapisem przy zakończeniu (zmiana 4).
   - Dziś każda lista komend czeka synchronicznie na swój fence Vulkana (`backend.rs:3544-3563`).
     Etykieta jest więc „po GPU” trywialnie, ale bez równoległości.
4. **Prezentacja i CI (READ, MEASURED).**
   - `VulkanContext::new(window)` (`gpu/src/vulkan.rs:240`) zawsze tworzy powierzchnię okna, więc
     backend nie ma trybu bez ekranu. Legion bez ekranu („render do pliku” z rozdziału 09)
     wymaga zmiany 5.
   - Prezentacja jest sterowana zdarzeniem odrysowania okna. W prototypie flip ze zrzutu nie dał
     prezentu przed końcem procesu; dopiero dwa dodatkowe flipy wymusiły odczyt (`render.rs`).
5. **MoltenVK (MEASURED).** Działa. Dodatkowo MoltenVK ma `VK_EXT_external_memory_host`
   z `minImportedHostPointerAlignment = 16384`. To odpowiada na „MoltenVK do sprawdzenia”
   z rozdziału 09 (spójność, S10): import pamięci procesu bez kopii jest możliwy także na Macu,
   a granulacja 16 KiB zgadza się ze stroną Sony (S07).
6. **Ścieżka boczna shaderów wbudowanych (READ).** HLE libSceGnmDriver wiąże shadery „embedded”
   poza PM4 (`tl.bind_embedded`, `libs/.../shader_bind.rs:194,213`). Z oryginalnym sterownikiem
   Sony tej ścieżki nie ma i nie powinno być w protokole. Prototyp jej nie używa.

## 1. Splątanie z emulatorem

### Graf zależności (READ; `cargo tree` nie działa, bo workspace unemups4 wymaga x86jit z `file:///home/mikolaj/src/x86jit`)

| crate | zależności w workspace | zależności zewnętrzne |
|---|---|---|
| `ps4-core` | — | bitflags, libc, thiserror, tracing |
| `ps4-gcn` | ps4-core | rspirv 0.13, half, thiserror, tracing |
| `ps4-gnm` | ps4-core, ps4-gcn | tracing (świadomie bez ash/winit) |
| `ps4-gpu` | ps4-core, ps4-gnm, ps4-gcn | ash 0.38, ash-window, gpu-allocator, winit 0.29, softbuffer, gilrs, crossbeam, rayon, half, rspirv |

Nie ma naga, shaderc ani glslang: SPIR-V jest emitowany przez rspirv.

Odwrotne zależności (kto sięga po GPU):

- `ps4-libs` → `ps4-gnm`;
- `app/unemups4` → `ps4-gnm`, `ps4-gpu`;
- `ps4-memory` → `ps4-gnm` (tylko dev);
- kernel emulatora tylko przez szwy z `ps4-core`.

### Punkty styku z emulatorem

| Punkt | Mechanizm | Głębokość |
|---|---|---|
| Odczyt pamięci | `BoundedRead` (`core/src/bounded_read.rs:31`), 76 użyć w gnm | szeroki, ale jednolity: jeden trait |
| Odczyt „identity” | `IdentityMem`, `from_raw_parts` | około 15 miejsc; **główny bloker** |
| Zapis pamięci | `WriteGuest` (`core/src/write_guest.rs:38`), etykiety przez identity | wąski |
| Śledzenie zapisów CPU | `DirtySource` (`core/src/dirty.rs:25`), domyślnie `AlwaysDirty` | jeden trait, opcjonalny |
| Zwolnienie pamięci | `MemoryFreeSink::notify_free` | wąski |
| Wątki | gnm ma własny wątek `gpu-timeline`; ps4-gpu ma wątek wyświetlania z urządzeniem Vulkan (kanał `GpuCommand`) | samodzielne |
| Zakończenia | `CompletionSink {emit_label, submit_done}` (`gnm/src/engine.rs:111`) | trait, ale polityka fence zależy od liczników equeue z kernela emulatora |
| VideoOut/flip | `VideoOutSink`, `PresentSink`, `DisplayBufferSource` | wąskie traity |
| HLE libSceGnmDriver | `libs/src/libscegnmdriver/` (3033 linie): odczyt tablic DCB/CCB, `driver().submit*`, `GpuTimeline::submit` | cienki klient publicznego API gnm |
| Diagnostyka | `guestwatch` (mprotect, SIGSEGV), `smoke`, około 53 przełączniki `UNEMUPS4_*` i wizualne hacki per gra (`exec.rs:1901-1925`) | opcjonalne |

`KernelInterface` (`core/src/kernel.rs:30`) nie jest używany przez crate'y GPU; jedynym wyjątkiem
jest `arena_bounds()` w `pm4/decode.rs:306`. Z `VirtualMemoryManager` używane są tylko
`get_host_ptr`, `read_bytes_ranged` i `write_bytes`.

### Minimalny interfejs (szkic)

```rust
/// Co runtime dostaje od hosta (kernel przez protokół, albo odtwarzacz).
pub trait ProcessMemory: Send + Sync {
    fn read(&self, va: u64, out: &mut [u8]) -> Result<(), Fault>;          // przez MAP → backing
    fn write(&self, va: u64, data: &[u8]) -> Result<(), Fault>;            // etykiety, DMA_DATA
    fn host_ptr(&self, va: u64, len: u64) -> Option<NonNull<u8>>;          // import bez kopii, stabilny póki zmapowany
    fn mapping(&self, va: u64) -> Option<Mapping>;                         // base, len, attr (GPU-R/W, typ pamięci)
}
pub trait DirtyTracker: Send + Sync {                                      // S10; brak = wszystko brudne
    fn take_dirty(&self) -> Vec<(u64, u64)>;
}
pub trait GpuEvents: Send + Sync {                                         // → komunikaty LABEL / SUBMIT_DONE / FLIP_DONE
    fn label(&self, ctx: u32, va: u64, value: u64, width: u8);
    fn submit_done(&self, ctx: u32, submit_id: u64);
    fn flip_done(&self, ctx: u32, videoout: u32, index: u32, arg: u64);
}
pub struct GpuRuntime { /* kontekst na proces */ }
impl GpuRuntime {
    pub fn new(mem: Arc<dyn ProcessMemory>, dirty: Option<Arc<dyn DirtyTracker>>,
               events: Arc<dyn GpuEvents>, present: Present /* Window | Headless{png} */) -> Self;
    pub fn map(&self, m: Mapping); pub fn unmap(&self, va: u64, len: u64);   // MAP / UNMAP / ATTR
    pub fn register_videoout(&self, vo: u32, index: u32, buf: VideoOutBuffer); // VIDEOOUT_REGISTER
    pub fn submit(&self, submit_id: u64, ibs: &[Ib], flip: Option<Flip>);     // SUBMIT (+ FLIP)
}
```

Odpowiedniki w unemups4:

- `BoundedRead` + `WriteGuest` → `ProcessMemory` (już pasują);
- `DirtySource` → `DirtyTracker`;
- `CompletionSink` → `GpuEvents`, przy czym zapis etykiety przechodzi do runtime;
- `VideoOutSink` + `PresentSink` → `register_videoout`/flip;
- `PresentSink::run_command_list` + `BackendCmd` zostaje wewnętrzną granicą gnm → backend.

Protokół wynikający z tego interfejsu jest w `graphics/protocol/SPEC.md` (szkic 0):

- HELLO, CONTEXT_CREATE/DESTROY, MAP/UNMAP/ATTR/DIRTY, SUBMIT, FLIP, VIDEOOUT_REGISTER w stronę
  runtime;
- LABEL, SUBMIT_DONE, FLIP_DONE, ERROR w stronę kernela;
- format zrzutu: te same komunikaty plus obrazy stron, oczekiwane odpowiedzi i obrazy referencyjne.

## 2. Prototyp `opgpu-replay` (F4)

Kod jest w `graphics/tools/replay/`: własny crate na BSD-2-Clause, 956 linii Rust. Crate'y unemups4
są zależnościami po ścieżce przez dowiązanie `graphics/third_party/unemups4`
(`graphics/tools/link-unemups4.sh`, w gitignore). Nic z unemups4 nie jest skopiowane do
repozytorium, ale zbudowana binarka to dzieło łączone na GPL-3.0, dopóki właściciel nie zmieni
licencji (`graphics/third_party/README.md`).

| Polecenie | Co robi | Wynik (MEASURED) |
|---|---|---|
| `convert-scrape <dir> <out>` | zrzuty `ps4-gnm-scrape` → zrzut OpenProspero; każdy bufor pod syntetycznym VA (zrzut konsoli nie ma adresów) | Celeste: 600 submitów, 2,4 MB stron |
| `run <dump>` | tylko dekoder PM4 (`ps4_gnm::pm4::decode`) i odpowiedzi protokołu (LABEL z `EVENT_WRITE_EOP`, SUBMIT_DONE, FLIP_DONE) | Celeste: 5 draw i 1 EOP na klatkę, 1800 odpowiedzi (600 LABEL) |
| `make-triangle <corpus> <out>` | syntetyczny zrzut: `passthrough_vs.sb` i `flat_color_ps.sb` z korpusu unemups4 (shadery własne autora, czytane w czasie uruchomienia), V#, 3 wierzchołki, bufor wyświetlania 256×256 BGRA8, PM4 z `SET_SH_REG`/`SET_CONTEXT_REG` (CB_COLOR0, viewport, scissor), `DRAW_INDEX_AUTO`, flip | 7 rekordów, 320 KiB |
| `exec <dump>` | prawdziwy `Executor` z `ps4-gnm`; mapuje regiony zrzutu pod ich VA, rejestruje szwy `BoundedRead`/`WriteGuest`, zapisuje listy `BackendCmd` | trójkąt: `CreateRenderTarget CreatePipeline BindPipeline CreateBuffer UploadBuffer BindStorageBuffer SetRenderTarget SetViewport SetScissor DrawAuto`; Celeste: 600 flipów, 0 list (draw odroczone, brak pamięci shaderów) |
| `render <dump> <png>` | jak `exec`, a sink to `GpuManager` z `ps4-gpu` (`AshBackend`, okno winit, MoltenVK); PNG z odczytu łańcucha wymiany backendu | trójkąt w kolorze `ff 40 80 ff` (`flat_color_ps`), `kind=Videoout fmt=B8G8R8A8Unorm`, `videoout_drawn=true` |

Uruchomienie na Macu wymaga `DYLD_LIBRARY_PATH=/opt/homebrew/lib`, żeby ash znalazł
`libvulkan.dylib`. Pełny potok:

```sh
graphics/tools/link-unemups4.sh                        # UNEMUPS4=<checkout z poprawką macOS>
cd graphics/tools/replay && cargo build
opgpu-replay make-triangle $UNEMUPS4/crates/gcn/tests/corpus tri.opgpu
DYLD_LIBRARY_PATH=/opt/homebrew/lib opgpu-replay render tri.opgpu frames/
```

Błędy znalezione po drodze:

- Obrazy stron mogą przyjść po komunikacie `MAP`, więc odtwarzacz wypełnia mapowanie przy
  późniejszym rekordzie stron.
- Bez `VIDEOOUT_REGISTER` i `CB_COLOR0_*` wskazującego na bufor flip prezentuje czarny ekran.
- Flip ze zrzutu nie zdążył wywołać odrysowania okna przed końcem procesu.

### Co jest potrzebne do prawdziwej klatki Celeste

Zrzut konsoli musi zawierać pamięć, którą PM4 adresuje: shadery `.sb` (`SPI_SHADER_PGM_*`),
deskryptory V# i T#, bufory wierzchołków i indeksów, tekstury (`0x9afc28000` itd.), cele
renderowania i etykiety, a do tego prawdziwe VA buforów DCB. Plugin `ps4-gnm-scrape` ma już
rekordy `VBUF` z adresem bazowym (zrzuty `dumps/scrape2`, 191 MB). Brakuje shaderów i tekstur.
Najprościej rozszerzyć plugin o zrzut stron wskazanych przez PM4 (propozycja beada).

### Test regresji (zalążek)

Format zrzutu ma rekordy z oczekiwaną odpowiedzią i oczekiwanym obrazem, ale porównywanie nie jest
jeszcze zaimplementowane. Brakuje też trybu bez okna (zmiana 5). To kolejny krok F4.

## 3. Liczby

### Kod unemups4, który przyszedłby do `opgpu` (READ, `wc -l`)

| crate | src | testy |
|---|---|---|
| `ps4-gnm` | 26 545 | 21 517 |
| `ps4-gcn` | 28 964 (w tym interpreter 5278, używany tylko jako wyrocznia testów) | 26 823 |
| `ps4-gpu` (lib) | 12 339 | 989 |
| `ps4-core` (część GPU: `gpu.rs` 2730, `tiling.rs` 894, `memory.rs`, szwy) | około 5 000 | — |
| **Razem rdzeń runtime** | **około 70 tys.** | około 50 tys. |

Binarki narzędziowe `ps4-gpu` (5,6 tys.) są opcjonalne.

### Klej OpenProspero (MEASURED)

| Plik | Linie |
|---|---|
| `protocol.rs` | 258 |
| `main.rs` | 196 |
| `run_exec.rs` | 145 |
| `synth.rs` | 108 |
| `guest.rs` | 86 |
| `scrape.rs` | 85 |
| `render.rs` | 78 |
| **Rust razem** | **956** |
| `SPEC.md` | 89 |

Docelowy `opgpu` z transportem vhost-user to szacunkowo dodatkowe 1,5–2 tys. linii (ASSUMED).

### Zmiany w unemups4 (do planu relicencji i refaktoru)

| # | Zmiana | Rozmiar |
|---|---|---|
| 0 | **Build na macOS:** `core/src/guestwatch.rs` czyta `uc_mcontext.gregs` (tylko Linux) i podaje zły typ do `mincore`. Poprawka: `cfg(target_os = "linux")` i rzutowanie (zrobione w klonie `~/src/orbkit-dev/unemups4-s11`, łatka w `obj/unemups4-s11-macos.patch`). | 11 linii |
| 1 | **Usunięcie założenia VA gościa == VA hosta:** `IdentityMem` zastąpiony tłumaczeniem przez `ProcessMemory::host_ptr`; widok PM4, etykiety, rozwiązywanie shaderów, `cs_ring`, miejsca `get_host_ptr` w `AshBackend`. **Obowiązkowe dla `opgpu`.** | S–M (około 15 miejsc, około 300 linii) |
| 2 | Wąski trait pamięci zamiast `VirtualMemoryManager` w `ShaderProvider`, `ResourceCache` i `AshBackend::new`/`run_display_loop` | M (około 40 sygnatur plus mocki w testach) |
| 3 | Szwy przypięte do instancji zamiast globalnych (`bounded_read()`, `TIMELINE`, `driver()`, `cs_ring::QUEUES`, `fence_policy::POLICY`); potrzebne przy wielu procesach Sony na jeden runtime | M–L (około 150 miejsc, mechanicznie) |
| 4 | Wierny zapis etykiet zamiast `fence_policy`; usunięcie `throttle_completion`/`chunk_retire` i liczników equeue z `core/src/gpu.rs` | S do przepięcia, około 1,5 tys. linii do usunięcia |
| 5 | Prezentacja bez okna: `VulkanContext` bez powierzchni, cel offscreen plus PNG; pętla winit, softbuffer i gilrs w osobnym crate frontendu | M (około 500–800 linii; kod bez okna już jest w binarkach `tex_quad`/`layer_quad`) |
| 6 | Łańcuchy `IT_INDIRECT_BUFFER` na kolejce graficznej | S–M |
| 7 | Podział `ps4-core` na typy GPU i resztę emulatora | S–M (głównie przenoszenie plików) |
| 8 | Ścieżka boczna shaderów embedded jako jawne API albo usunięcie | S |
| 9 | Usunięcie części tylko-HLE (`pm4::emit`, `GnmDriver`), diagnostyki per gra i przełączników `UNEMUPS4_*` (albo przeniesienie ich za feature) | S–M |

Minimum na czystą bibliotekę: zmiany 0, 1, 2, 4, 5 i 7, około 2–3 tys. linii zmian. Minimum na
prototyp z lustrem VA: tylko zmiana 0.

## Kroki na Legionie

Bez ekranu nie da się dziś uruchomić `render`, bo potrzebna jest zmiana 5. `exec` i `run`
działają:

```sh
cargo build
opgpu-replay make-triangle … && opgpu-replay exec tri.opgpu
```

Na Linuksie `ps4-core` buduje się bez poprawki 0. Render z oknem (X/Wayland) przez RADV/lavapipe
należy sprawdzić, gdy będzie ekran albo zmiana 5 (ASSUMED, że działa jak na Macu).

## Co jest zmierzone, a co założone

- Zmierzone (Mac):
  - build crate'ów GPU z poprawką 0;
  - konwersja i dekodowanie 600 submitów Celeste;
  - przebieg executora (Celeste i trójkąt);
  - render trójkąta przez MoltenVK z oczekiwanym kolorem;
  - `VK_EXT_external_memory_host` w MoltenVK;
  - kolizje adresów przy lustrze VA.
- Przeczytane: graf zależności, punkty styku, rozmiary, łańcuch wywołań (raport agenta,
  odnośniki w tekście).
- Założone: rozmiar transportu `opgpu`; zachowanie na Linuksie.

## Czas

Około 2,5 godziny przy limicie 4 dni.
