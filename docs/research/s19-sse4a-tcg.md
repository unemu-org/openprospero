# S19: SSE4a, XSAVEC i misalignsse w TCG a kod Sony

Spike `op-5ry.24`. Data: 2026-10-17. Mac (M5 Pro, macOS 27), QEMU 11.1.2 z Homebrew (TCG),
`-cpu EPYC-Rome` z `tools/qemu/run.sh`. FreeBSD stable/15 `03d26200a`. Gałąź `spike/s19` od
`811cde5`.

Oznaczenia:

- **MEASURED**: uruchomione tutaj;
- **READ**: przeczytane w kodzie QEMU albo FreeBSD, z odnośnikami `plik:linia`;
- **ASSUMED**: wniosek.

## Sprzeczności z architekturą

Brak sprzeczności. Jedno uzupełnienie do rozdziału 13: lista wyłączonych cech CPU zawiera
`misalignsse`. Na KVM sam bit CPUID niczego nie wyłącza. Procesor hosta nadal honoruje bit
MXCSR.MM, więc TCG i KVM mogą się różnić dla kodu, który go ustawia. Szczegóły w sekcji 3.

## Wynik w skrócie

**TCG nadaje się do testów ABI Sony, z jednym wyjątkiem: tryb misaligned SSE (MXCSR.MM).**

- **SSE4a w TCG zgadza się z podręcznikiem AMD** we wszystkich przypadkach, które podręcznik
  definiuje (MEASURED): 8320 przypadków formy rejestrowej i 16 formy z immediate, `movntss` i
  `movntsd` dla 16 przesunięć.
- **Kod Sony używa SSE4a rzadko i tylko w zdefiniowanych przypadkach** (MEASURED, statycznie):
  - PS4 11.00: `extrq` 3, `insertq` 11, `movntsd` 16, w 4 modułach na 413;
  - PS5 7.00: `extrq` 11, `insertq` 26, `movntsd` 16, w 14 modułach na 537;
  - `movntss`: 0;
  - w każdym trafieniu indeks + długość ≤ 64.
- **`xsavec`, `xsaves`, `xrstors` i `clzero`: 0 wystąpień** w obu firmware'ach (MEASURED).
  Trafienia `xsaveopt` i `xrstor` w PS4 (WebKit, JSC, ICU) leżą w danych, nie w kodzie.
- **Kernel FreeBSD nie używa XSAVEC** do zapisu kontekstu (READ). Wybiera `xsaveopt`, gdy CPUID go
  ogłasza, a TCG go ogłasza. Brak XSAVEC nic nie kosztuje.
- **Wyjątek: MXCSR.MM.** W TCG `ldmxcsr` z bitem 17 przechodzi bez #GP, ale bit nic nie zmienia.
  Niewyrównany `addps xmm, m128` dalej daje SIGBUS. Na sprzęcie AMD z MM=1 ta instrukcja się
  wykona. Statycznie nie znalazłem kodu Sony, który ustawia MM. Nie wiem jednak, z jakim MXCSR
  kernel Sony startuje wątki (propozycja beada).

## 1. Statycznie: instrukcje w modułach

### Metoda (MEASURED)

`tools/diagnostics/insn_census.py` (nasz kod, capstone 5.0.7 w venv poza repo):

```
~/src/orbkit-dev/venv-s19/bin/python -I tools/diagnostics/insn_census.py \
  --hits ~/src/orbkit-dev/obj/s19/ps4-11.00.hits ~/ps4-abi-store/ps4/firmware/11.00 \
  > ~/src/orbkit-dev/obj/s19/ps4-11.00.tsv
```

- Liniowy sweep po każdym `PT_LOAD` z `PF_X`. Niedekodowalny bajt jest pomijany.
- Wynik: tylko liczby na moduł (TSV) i adresy trafień. Bajty Sony nie trafiają do repo.
- Wyniki leżą w `~/src/orbkit-dev/obj/s19/{ps4-11.00,ps5-7.00}.{tsv,hits,plaus}`.

Zastrzeżenie: segmenty wykonywalne PS4 zawierają dane. Każdy z 413 modułów PS4 ma niedekodowalne
bajty, razem 13,05 mln przy 154,1 mln instrukcji. PS5 jest czysty: 61 tys. takich bajtów w 4
modułach na 537. Dlatego każde trafienie rzadkiej instrukcji sprawdziłem osobno: odległość do
najbliższego niedekodowalnego bajtu i sąsiednie mnemoniki.

### Wyniki

| Instrukcja | PS4 11.00 (413 modułów) | PS5 7.00 (537 modułów) | Ocena trafień |
|---|---|---|---|
| `extrq` | 3 w 1 module | 11 w 5 modułach | kod (otoczenie AVX, daleko od danych) |
| `insertq` | 11 w 3 modułach | 26 w 8 modułach | kod |
| `movntss` | 0 | 0 | — |
| `movntsd` | 16 w 1 module | 16 w 1 module | kod (`libSceRazorCpu`, obok `movnti`) |
| `xsavec`, `xsaves`, `xrstors` (i 64) | 0 | 0 | — |
| `clzero` | 0 | 0 | — |
| `xsaveopt` | 5 w 5 modułach | 0 | dane (1–15 B od śmieci, otoczenie `adc`/`jo`) |
| `xrstor` | 14 w 5 modułach | 0 | dane (jw.) |
| `fxsave` / `fxrstor` | 33 / 373 | 4 / 4 | nie sprawdzałem; TCG je ma |
| `ldmxcsr` / `vldmxcsr` | 102 / 5 | 18 / 4 | patrz sekcja 3 |
| legacy SSE z operandem m128 wymagającym wyrównania | 34 709 w 126 modułach | 6 516 w 10 modułach | patrz sekcja 3 |

Moduły z SSE4a:

- PS4: `libmono-btls-shared` (extrq 3, insertq 7), `libSceVrTracker` (insertq 3),
  `libSceNKWebKit` (insertq 1), `libSceRazorCpu` (movntsd 16).
- PS5: `System.Data.dll` (extrq 6), `libcairo` (extrq 2), `libSceVdecShevc` i jego `.native`
  (extrq po 1), `libSceVshWebP` (extrq 1), `libSceVrTracker` (insertq 7), `libwebrtc` (insertq 7),
  `libSceVisionManager` (insertq 3), `ScePlayReady2`, `libSceFreeTypeOl`, `libSceFreeTypeOt`,
  `libScePsm` (insertq po 2), `libharfbuzz` (insertq 1), `libSceRazorCpu` (movntsd 16).

Wszystkie trafienia `extrq`/`insertq` używają form z immediate. Pary (długość, indeks) to: (40, 0),
(56, 0), (8, 8), (32, 16), (8, 40), (8, 24), (32, 24), (56, 8), (8, 56), (16, 48). Indeks + długość
≤ 64 w każdym przypadku, czyli zawsze zachowanie zdefiniowane. To wzorce, które LLVM generuje dla
`-march=btver2`/`znver2` z tasowań wektorów (ASSUMED).

## 2. Dynamicznie: testy w gościu (MEASURED, TCG)

Test: `tests/cpu/sse4a.c`, statyczny program FreeBSD, budowany clangiem z sysroot obrazu.
Uruchamia go `tests/cpu/run_s19.py`, który podaje binarkę gościowi przez drugi dysk virtio, bez
przebudowy obrazu:

```
python3 tests/cpu/run_s19.py            # TCG: obj/s19/sse4a-tcg-EPYC-Rome.txt
```

Wynik: `SUMMARY pass=19 fail=0`.

| Test | Wynik w TCG | Podręcznik AMD |
|---|---|---|
| `extrq` imm: długość 0 (=64), 1@0, 1@63, 8@4, 16@48, 63@1, 32@32 | PASS | zgodne |
| `extrq`/`insertq` imm z ustawionymi bitami 7:6 (0xc8, 0xc4) | PASS: ignorowane | bity 5:0 |
| `insertq` imm: te same przypadki | PASS | zgodne |
| `extrq`/`insertq` xmm: wszystkie 64×64 pary, ze śmieciami w nieużywanych bitach i bez | 4160 + 4160 zdefiniowanych OK, 0 błędów | zgodne |
| indeks + długość > 64 | wynik deterministyczny (hash `0x2331ff4eda749ceb`) | niezdefiniowane |
| górny qword po `extrq`/`insertq` | zachowany (8192/8192) | niezdefiniowany |
| `movntss`/`movntsd`, 16 przesunięć adresu | 0 złych bajtów | zgodne |
| `movaps`, `addps xmm, m128` niewyrównane | SIGBUS | #GP przy MM=0 |
| `vaddps xmm, m128` niewyrównane | bez błędu | VEX bez wymogu wyrównania |
| `vmovaps` niewyrównane | SIGBUS | #GP |
| `ldmxcsr` z bitem 17 (MM) | bez błędu, MXCSR=0x21f80 | #GP, gdy bit 17 poza MXCSR_MASK |
| `movaps`/`addps` niewyrównane przy MM=1 | SIGBUS | `addps`: bez błędu na CPU z misalignsse |
| `xsavec` | SIGILL | #UD bez cechy |
| `clzero` | SIGILL | #UD bez cechy |
| `xsaveopt` | działa | — |

CPUID gościa w TCG: `sse4a=1`, `misalignsse=0`, `xsaveopt=1`, `xsavec=0`, `xsaves=0`, `clzero=0`,
`MXCSR_MASK=0xffff`. Dmesg: `XSAVE Features=0x5<XSAVEOPT,XINUSE>`.

Kod QEMU, który to wyjaśnia (READ):

- `target/i386/ops_sse.h:894-936`: `helper_extrq` i `helper_insertq`. Długość 0 to maska pełna,
  pole jest maskowane `& 63`, górny qword nie jest ruszany.
- `target/i386/tcg/emit.c.inc:2021-2027, 2234-2240`: immediate maskowane `& 63`, długość w
  pierwszym bajcie, indeks w drugim.
- `target/i386/tcg/emit.c.inc:223-240` (`sse_needs_alignment`): legacy SSE z operandem 128-bit
  dostaje `MO_ALIGN`, bez względu na MXCSR.MM.
- `target/i386/tcg/fpu_helper.c:3302`: `helper_ldmxcsr` nie sprawdza zarezerwowanych bitów.
- `target/i386/cpu.c:1012`: `TCG_XSAVE_FEATURES` = XSAVEOPT i XGETBV1; XSAVEC i XSAVES są wprost
  opisane jako brakujące.

## 3. MXCSR.MM: jedyna znana rozbieżność

- Na AMD z `misalignsse` ustawienie MXCSR.MM (bit 17) wyłącza #GP dla niewyrównanych operandów
  legacy SSE (np. `addps xmm, m128`). Wyjątkiem są instrukcje jawnie wyrównane, jak `movaps`
  (ASSUMED z podręcznika AMD, Vol. 1; do sprawdzenia testem na KVM).
- TCG zawsze wymaga wyrównania i nie zgłasza #GP przy zapisie MM.
- Na KVM bit CPUID `misalignsse` można ukryć (rozdział 13 tak robi), ale procesor hosta i tak
  honoruje MM (ASSUMED; test na Legionie to rozstrzygnie: `mxcsr_mask` i `fault_MM`).
- Kod Sony (statycznie):
  - żaden `mov` immediate o kształcie MXCSR z bitem 17 nie stoi w pobliżu `ldmxcsr`: 0 z 84 (PS4)
    i 0 z 202 (PS5) trafień;
  - przed żadnym z 107 (PS4) i 22 (PS5) `ldmxcsr`/`vldmxcsr` nie ma w poprzednich 15 instrukcjach
    `or ..., 0x20000` ani `bts ..., 17`. Moduły: `libc`, `libSceLibcInternal` (fenv), `libSceFiber`
    (przełączanie kontekstu), `libSceJpegEnc`, `libSceNgs2`, `libSceRazorCpu`, WebKit/JSC/ICU,
    Mono. Fiber i libc ładują zapisany wcześniej MXCSR, więc przenoszą to, co ustawił kernel.
- Wniosek: kod Sony nie włącza MM sam (MEASURED, z zastrzeżeniem liniowego sweepu). Otwarte jest
  jedno pytanie: z jakim MXCSR kernel Sony startuje proces i wątki. Jeśli z MM=1, gry mogą
  bezwiednie polegać na niewyrównanych operandach. Wtedy w TCG dostaną SIGBUS, a na KVM i konsoli
  nie. Nasz kernel startuje z FreeBSD-owym `__INITIAL_MXCSR__` = 0x1f80 (zmierzone w gościu).

## 4. Zapis kontekstu w FreeBSD stable/15 (READ)

- `sys/amd64/amd64/fpu.c:230-243` (`DEFINE_IFUNC fpusave`):
  - bez XSAVE: `fxsave`;
  - z XSAVE: `xsaveopt`, gdy `CPUID(0xd,1).EAX` bit 0, w przeciwnym razie `xsave`;
  - `fpurestore`: `xrstor` albo `fxrstor`.
- `sys/amd64/amd64/cpu_switch.S:113-126`: przełączanie kontekstu woła `xsave64`, łatane na
  `xsaveopt64`, gdy CPU go ma.
- XSAVEC i XSAVES nie są używane do kontekstu FPU. `xsaves` występuje tylko w sterowniku Intel PT
  (`sys/amd64/pt/pt.c:238`, wymaga obu cech, `pt.c:928-932`).
- Gość w TCG ma `XSAVEOPT`, więc idzie ścieżką `xsaveopt`, tą samą co na Zen 2.
- Koszt braku XSAVEC: brak. Format skompaktowany oszczędza miejsce tylko przy rzadkich
  komponentach. EPYC-Rome ma x87, SSE i AVX, więc oba formaty mają 832 bajty (ASSUMED z układu
  XSAVE, nie mierzone).

## 5. Decyzja per instrukcja

| Instrukcja / cecha | Użycie przez kod Sony | Decyzja |
|---|---|---|
| `extrq`, `insertq` | rzadko (PS4 14, PS5 37), tylko zdefiniowane przypadki | bezpieczne w TCG |
| `movntsd` | `libSceRazorCpu` (16) | bezpieczne w TCG |
| `movntss` | brak | nieużywane |
| `xsavec`, `xsaves`, `xrstors` | brak; kernel też nie używa | nieużywane |
| `clzero` | brak | nieużywane |
| `xsaveopt` | kernel (nasz) | bezpieczne w TCG |
| misaligned SSE (MXCSR.MM) | kod nie ustawia MM; MXCSR startowy w kernelu Sony nieznany | tylko KVM, dopóki nie sprawdzimy konsoli |
| przypadki niezdefiniowane SSE4a, górny qword | nieużywane przez kod Sony | nie testować; porównanie TCG/KVM tylko informacyjnie |

## Proponowany tekst do rozdziałów 12 i 13

Rozdział 12 (tabela poziomów testów, przypis do „ABI: TCG na Macu”):

> Testy ABI w TCG są miarodajne dla SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) w przypadkach
> zdefiniowanych przez AMD; kod Sony używa tylko takich (S19). Testy, które zależą od trybu
> misaligned SSE (MXCSR.MM), od niezdefiniowanych wyników SSE4a albo od #GP przy zapisie
> zarezerwowanych bitów MXCSR, idą tylko na KVM.

Rozdział 13 (po liście wyłączonych cech):

> Wyłączenie `misalignsse` w CPUID nie wyłącza trybu MM na KVM: procesor hosta nadal go honoruje.
> TCG nigdy go nie honoruje. `xsavec`, `xsaves` i `clzero` nie występują w modułach PS4 11.00 i
> PS5 7.00, a kernel FreeBSD zapisuje kontekst przez `xsaveopt`, więc ich brak w TCG nie ma
> wpływu (S19).

## Kroki na Legionie (do listy S08b, `op-5ry.23`)

Legion ma Ryzen 7 7840HS (Zen 4), czyli SSE4a i misalignsse w sprzęcie.

1. `ACCEL=kvm CPU=EPYC-Rome python3 tests/cpu/run_s19.py --cc clang --sysroot <stage obrazu>`;
   wynik w `obj/s19/sse4a-kvm-EPYC-Rome.txt`.
2. To samo z `CPU=host`.
3. `diff` z `sse4a-tcg-EPYC-Rome.txt` z Maca. Oczekiwane (ASSUMED):
   - te same linie `PASS`;
   - różnice w `INFO`: hash przypadków niezdefiniowanych, górny qword, `mxcsr_mask`
     (na AMD `0x2ffff`), `ldmxcsr_with_MM` i `fault_MM addps` (bez błędu);
   - przy `CPU=host` także `xsavec`, `clzero`: `none`.
4. Każda różnica w linii `PASS`/`FAIL` to błąd TCG albo testu. Zgłosić.

## Pliki

- `tools/diagnostics/insn_census.py`: liczenie instrukcji w modułach (tylko liczby).
- `tests/cpu/sse4a.c`: testy w gościu.
- `tests/cpu/run_s19.py`: build, boot, uruchomienie, zapis wyniku.
- Wyniki: `~/src/orbkit-dev/obj/s19/` (poza repo).
