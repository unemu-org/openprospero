# ADR-008 — unemups4, oracles i sigprobe (przyjęte)

Status: przyjęte

Data: 2026-10-17 (decyzja po S04 i S11)

## Kontekst

unemups4 to emulator HLE PS4 w Rust na licencji GPL-3.0-only. Cały kod ma jednego autora
(właściciela tego projektu), więc licencję wybranych crate'ów można zmienić. Zastępuje libkernel w
całości i nie modeluje syscalli po numerach, więc nie jest specyfikacją kernela Orbis i nie rozstrzyga
ADR-004.

Proponowane role:

- **Wyrocznia loadera w M2.** Ten sam moduł ładują unemups4 i OpenProspero, a test porównuje
  relokacje, rozwiązane symbole, TLS i kolejność inicjalizacji. Po zmianie licencji na BSD kod
  loadera może trafić także do wariantu kernelowego ADR-004.
- **Baza backendu GPU hosta w M5.** Dekoder PM4 i rejestry cieni (`crates/gnm`), tiling
  (`core/tiling.rs`), interpreter i rekompilator GCN→SPIR-V (`crates/gcn`) oraz backend Vulkan
  (`crates/gpu`). Te crate'y przechodzą na BSD (ADR-007).
- **Prawda referencyjna GPU.** Zrzuty PM4 z konsoli (`tools/ps4-gnm-scrape`) i interpreter GCN jako
  wyrocznia poprawności.
- **oracles i sigprobe (MIT).** Przypięte źródła pierwotne (FreeBSD 9 `syscalls.master`, Mesa/AMD,
  specyfikacje) i odzyskiwanie kontraktów libkernel.

Do ustalenia przed przyjęciem: punkt przechwycenia. unemups4 przechwytuje HLE `sceGnmSubmit*`, a w
OpenProspero oryginalny libSceGnmDriver idzie przez ioctl na urządzeniu GPU, którego unemups4 nie
modeluje.

## Decyzja

Decyzja (2026-10-17, po S04 i S11): przyjęte. Runtime GPU powstaje z kodu unemups4 (dekoder PM4,
tiling, GCN → SPIR-V, backend Vulkan), ale kod jest **przenoszony** do `graphics/` w OpenProspero na
licencji BSD, kawałek po kawałku, i **każdy przenoszony fragment przechodzi review**: unemups4
powstał ze starszym modelem i nie jest traktowany jak kod sprawdzony.

Refaktor z S11 (tłumaczenie adresów, wierne etykiety fence, render bez okna, wąski interfejs pamięci)
odbywa się w trakcie przenoszenia.

## Konsekwencje

Rola wyroczni loadera jest drugorzędna: lepszą wyrocznią okazał się własny skrypt (S04).

Zmiana licencji obejmuje tylko własny kod; pliki danych ze źródeł zewnętrznych (np.
`data/wiki_syscalls.txt`, `data/ps5_names.txt`) zachowują licencję źródła.

Reguła clean-room unemups4 jest ostrzejsza niż metodyka ADR-005. Kod może więc płynąć z unemups4 do
OpenProspero, ale zmiany w drugą stronę wymagają sprawdzenia pochodzenia.

## Ponowna ocena

Jeśli review pokaże, że przenoszony fragment kosztuje więcej niż napisanie go od nowa.

## Poprawki

- 2026-10-18: punkt przechwycenia rozstrzygnięty: ioctl `/dev/gc` w sterowniku `gc` i komunikaty protokołu `opgpu`, nie HLE `sceGnmSubmit*` (S01, [rozdział 09](../architecture/09-grafika.md)).

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [09 Grafika](../architecture/09-grafika.md), [README architektury](../architecture/README.md)
  (jakość kodu w repozytorium).
- Spike S04 (`op-5ry.8`): [s04-dynlib.md](../research/s04-dynlib.md).
- Spike S11 (`op-5ry.15`): [s11-gpu-runtime.md](../research/s11-gpu-runtime.md).
- [ADR-004](ADR-004-kontrakt-dynlib.md), [ADR-005](ADR-005-komponenty-sony-ewidencja.md),
  [ADR-007](ADR-007-licencje-bsd.md).
