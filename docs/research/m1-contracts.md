# M1: generator kontraktów `tools/contracts` (`op-5xv.1`) — projekt

Stan: projekt przyjęty z poprawkami koordynatora i zaimplementowany (sekcja 9). Oznaczenia: **MEASURED** (zmierzone),
**READ** (przeczytane w źródle), **ASSUMED** (założone).

Zadanie wynika z rozdziału 11. Jest pierwszym zadaniem M1, a `op-5xv.2` (tablica 369 numerów z
S06) z niego korzysta.

## 1. Narzędzie i język

- **Python 3, sama biblioteka standardowa** (`tomllib`, `json`, `subprocess`, `unittest`).
  - Repozytorium już używa Pythona bez zależności do narzędzi hosta (`tools/qemu/smoke.py`,
    `tests/orbis/run.py`, `tests/orbis/build.py`), więc to nie jest nowa ruchoma część (ADR-010).
  - `tomllib` wymaga Pythona ≥ 3.11 (READ). Na Macu jest 3.14 (MEASURED); host Linux w CI musi
    mieć ≥ 3.11.
  - Lua 5.4 zostaje tylko dla upstreamowego `sys/tools/syscalls/main.lua` (`tools/build/sysent.sh`).
    Nie piszę w niej własnego kodu.
  - Nie dokładam generatora do OrbAtlas (rozdział 11, ADR-010).
- **Jeden plik** `tools/contracts/contracts.py` z trzema poleceniami:
  - `gen` zapisuje wygenerowane pliki;
  - `check` generuje w pamięci, porównuje z repozytorium i sprawdza fakty; kod różny od zera przy
    każdym dryfie;
  - `report` wypisuje raport pokrycia.
- **Testy:** `tools/contracts/test_contracts.py` (`unittest`).

## 2. Odczyt orbdata przy zablokowanym commicie

- Repozytorium orbdata: `ORBDATA` (domyślnie `~/src/orbkit-dev/orbdata`). Commit:
  `contracts/orbdata.lock`.
- Każdy plik czytam przez `git -C $ORBDATA cat-file --batch` z `<commit>:<ścieżka>`. Nigdy z kopii
  roboczej, więc niezatwierdzone zmiany w `names/` nie mają wpływu (to samo daje `git show`; batch
  dla szybkości).
- Brak commita w repozytorium to nazwany błąd.
- Fakt niesie skrót commita (`orbdata@<skrót>:…`). Skrót musi być prefiksem commita z blokady,
  inaczej to błąd.
- **Przesunięcie blokady jest potrzebne i należy do tego zadania.** Blokada wskazuje `e00305260c5f`,
  a stamtąd do `f35563c` (dziś HEAD orbdata) zmienił się układ danych (READ):
  - `e003052`: `orbatlas/1`, jeden plik na bibliotekę, `measured/libkernel.json` z
    `functions.<NID>.syscalls`;
  - `f35563c`: `orbatlas/2`, katalog na bibliotekę: `measured/ps4/<lib>/{core,kernel,structures,
    values,…}.json`. `kernel.json` (rodzaj `kernel`, ATL-88) ma `stubs` (297 stubów syscalli
    libkernel, 296 numerów, z NID tylko przy eksportowanych), `stub_calls`, `calls`, `strings`.
    `kernel.json` jest w 22 bibliotekach PS4 (MEASURED: 22 pliki `measured/ps4/<lib>/kernel.json`;
    obok są katalogi `callers`, `hardware`, `images`).
  - Tabela 369 numerów S06, wejście dla `op-5xv.2`, powstała z podsumowania ATL-88 przy `f35563c`.
    Tylko tam stuby bez eksportu mają fakty. MEASURED: 596 (`0x1d50`), 599 (`0x1d90`), 455, 586 i
    591 (`0x1cb0`) są w `kernel.stubs` przy `f35563c`. Dzisiejsze fakty `read:` dla 596 i 599
    dostają więc fakt w orbdata.
  - Wniosek: blokada przechodzi na `f35563c2bf5f…` (pełny hash w pliku), a 20 rekordów
    `syscalls.toml` dostaje nowe ścieżki faktów. Każdy przepisany fakt `check` sprawdza względem
    numeru, więc przepisanie nie może niczego cicho zmienić.
- Uwaga: rozdział 11 nazywa format ATL-88 `orbatlas-kernel/1`. W danych to `schema =
  "orbatlas/2"`, `kind = "kernel"` (READ). Notatkę o tym dostanie rozdział przy merge.

## 3. Formaty w `contracts/` (stan po review rundy 1)

### `contracts/orbdata.lock`

`orbdata = "<commit>"`, dokładnie 40 cyfr szesnastkowych (inaczej nazwany błąd).

### `contracts/orbis/syscalls.toml` — pola z rozdziału 11 plus nowe

| Pole | Typ | Znaczenie |
|---|---|---|
| `nr`, `name`, `fact`, `class`, `status` | jak w rozdziale 11 | `nr` 0–1023, unikalny |
| `test` | ścieżka | plik pod `tests/`, bez `..`, musi istnieć |
| `proto` | tekst, wymagany dla `adapter` i `sony`, zakazany dla `freebsd` | jedna linia `<typ> <nazwa>(<parametry>);`; generator pisze parametr na linię; konwencja OpenProspero, nie fakt |
| `freebsd` | tekst, opcjonalny, nie dla `sony` | nazwa wpisu FreeBSD pod pinem, gdy inna niż `name` (nr 1: `_exit`) |
| `audit` | tekst, opcjonalny | `AUE_*` dla `sony` (domyślnie `AUE_NULL`); `adapter` bierze zdarzenie FreeBSD pod tym numerem |
| `overrides_freebsd`, `override_reason` | bool, tekst | wymagane, gdy rekord `adapter`/`sony` zajmuje numer, który FreeBSD pod pinem ma jako żywy wpis `STD` |

Każde inne pole i każdy zły typ to nazwany błąd.

- Klasa `freebsd`: wpis `NOPROTO` z prototypem i zdarzeniem audytu z `sys/kern/syscalls.master`
  FreeBSD przy commicie z `tools/pins`. Przyjmowany jest tylko wpis FreeBSD `STD` z najwyżej
  `CAPENABLED` i `NORETURN`; `CAPENABLED` znika, `NORETURN` zostaje. `COMPATn` (nierozstrzygnięte,
  `op-5xv.2`), `OBSOL`, `UNIMPL`, `RESERVED`, `NOSTD`, `NODEF`, `NOTSTATIC`, `NOLIB`, `SYSMUX` i
  wszystko inne to błąd.
- Klasy `adapter` i `sony`: wpis `STD` z `proto`. Gdy FreeBSD pod pinem ma pod tym numerem żywy
  wpis `STD`, rekord musi mieć `overrides_freebsd = true` z powodem. Dotyczy to dziś 11 z 16
  rekordów (sekcja 10).
- **Fakty wywołań, tylko dwie postaci** (`orbdata@<skrót>:<ścieżka>#<selektor>`):
  - stub: `measured/<platforma>/<lib>/kernel.json#kernel.stubs.found[address=0x…]`; jego `nr`
    musi równać się `nr` rekordu;
  - eksport: `measured/<platforma>/<lib>/core.json#functions.<NID>`; jego `syscalls` musi być
    niepuste i zawierać dokładnie jeden numer, równy `nr` (ABI-5).
  - Selektor na samym sprawdzanym kluczu (np. `[nr=1]`) byłby tautologią, więc innych postaci nie
    ma. Wybrany element musi być rekordem (słownikiem). Selektor pasujący do zera albo do kilku
    elementów to błąd.
  - `read:<obraz>@<firmware>#<adres>` zostaje dozwolone (rozdział 11); raport liczy je osobno.

### `contracts/orbis/types.toml`

```toml
[[struct]]
name = "sce_module_info_ex"          # konwencja
header = "compat/sce/sce_dynlib.h"   # pod kernel/sys; definicja C pisana ręcznie
size = 0x1a8
align = 8
fact = ["orbdata@…:measured/ps4/libkernel/structures.json#structures.libkernel:<NID>:arg2",
        "read:libkernel.sprx@11.00#0x1eb0"]

[[struct.field]]
name = "handle"
offset = 0x108
size = 4
```

- Generator nie pisze definicji struktur. Dla każdego nagłówka `header` generuje
  `<nagłówek>_layout.h` obok niego (tu `kernel/sys/compat/sce/sce_dynlib_layout.h`), dołączany po
  definicji, z `_Static_assert` rozmiaru, wyrównania oraz offsetu i rozmiaru każdego pola.
- Pola: unikalne nazwy, bez nakładania się, w granicach `size`; zły typ to nazwany błąd.
- **Fakt ze `structures.json`:** selektor musi mieć postać `structures.<lib>:<NID>:arg<N>`, a
  `<lib>` musi zgadzać się z katalogiem ścieżki. Rekord musi mieć `from` z tym samym NID i
  argumentem, `access_extent.bytes` i niepustą listę `accesses`. Zakres musi mieścić się w `size`
  i każdy dostęp w strukturze. To dolne ograniczenie rozmiaru; o offsetach pól nie mówi nic.

## 4. Co jest generowane, gdzie i czy commitowane

| Wyjście | Z czego | Gdzie | W repozytorium |
|---|---|---|---|
| `syscalls.master` | `syscalls.toml` + `syscalls.master` FreeBSD pod pinem | `kernel/sys/compat/orbis/` | tak; nagłówek „GENERATED by tools/contracts, do not edit” |
| `orbis_*.c/h` | `syscalls.master` przez upstreamowe `main.lua` (`tools/build/sysent.sh`, bez zmian) | jak dziś | tak, jak w FreeBSD |
| `<nagłówek>_layout.h` | `types.toml` | obok nagłówka z definicją | tak |
| raport pokrycia | `syscalls.toml` + `kernel.json` 22 bibliotek | stdout | nie |

- `syscalls.master` jest generowany w całości. Każdy wpis ma komentarz `; <klasa> <fakt>`, każdy
  numer bez rekordu to `UNIMPL` w zakresie (0–1023).
- Wygenerowane pliki są commitowane, bo build kernela nie zależy od orbdata ani od Pythona.

## 5. Wykrywanie dryfu (`tools/contracts check`)

Każdy punkt to nazwany błąd. `check` jest krokiem `contracts` w `tools/check.sh` przed buildem.

1. **Źródła:** checkout orbdata istnieje, blokada ma 40 cyfr i jej commit jest w repozytorium;
   drzewo FreeBSD jest pod pinem z `tools/pins` (`pin_check`, `OP_PIN_OVERRIDE=1` daje
   ostrzeżenie); `git cat-file` odrzuca ścieżki z nową linią lub NUL, odpowiedź inną niż blob
   odczytuje do końca i dopiero wtedy zgłasza błąd, a śmierć procesu git to nazwany błąd.
2. **Fakt ↔ orbdata:** prefiks commita faktu pasuje do blokady; fakt ma jedną z dozwolonych
   postaci; ścieżka i selektor dają rekord; numer (stub) albo jedyny numer `syscalls` (eksport)
   równa się `nr`; dla typów reguły z sekcji 3.
3. **Kontrakt ↔ kontrakt:** pola i typy, unikalne numery, klasy i statusy, `proto`, nazwa FreeBSD,
   `overrides_freebsd` z powodem, ścieżka testu pod `tests/`; pola struktur.
4. **Kontrakt ↔ `syscalls.master` i `<nagłówek>_layout.h`:** wygenerowany tekst równa się plikowi w
   repozytorium bajt w bajt.
5. **`syscalls.master` ↔ `orbis_*.c/h`:** `tools/build/sysent.sh` (ta sama Lua 5.4) do katalogu
   tymczasowego; każdy plik porównany bajt w bajt, a zbiór plików oznaczonych „automatically
   @generated” w katalogu personality musi równać się zbiorowi, który `sysent.sh` pisze. Brak Lua
   to błąd kroku.
6. **orbdata ↔ kontrakt (pokrycie, nie błąd):** numer osiągany w orbdata bez rekordu to w raporcie
   „missing”.

## 6. Raport pokrycia

Jeden wiersz na numer, który zna orbdata (stuby i `stub_calls` 22 bibliotek) albo kontrakt:

- `nr`, nazwa;
- które biblioteki i ile eksportów go osiąga (z `kernel.json`);
- klasa, status, test;
- rodzaj faktu (`orbdata` / `read:`).

Na końcu sumy: numery w orbdata, z rekordem, wg klasy i statusu; fakty `read:`; testy bez pliku.
Format Markdown na stdout. JSON dopiero, gdy będzie konsument (ADR-010).

## 7. Testy

- **`unittest` na małym repozytorium orbdata w katalogu tymczasowym.** Commit przez `git
  commit-tree --no-gpg-sign`, bo globalny hook podpisu odrzuca tożsamość testową; prawdziwe repo
  nie jest dotykane. Przypadki:
  - fakt stubu i eksportu z poprawnym numerem przechodzi;
  - zły numer, zły prefiks commita, brak ścieżki, brak selektora i eksport z dwoma numerami dają
    błąd;
  - zmiana w kopii roboczej orbdata (plik inny niż w commicie) nie zmienia wyniku.
- **Generator:**
  - test złoty `syscalls.master` z małego kontraktu i małego pliku FreeBSD;
  - wpis `COMPAT11`;
  - zakresy `UNIMPL` na brzegach (0, 1023, sąsiednie numery);
  - `check` wykrywa ręczną zmianę w `syscalls.master`.
- **Typy:**
  - `<nagłówek>_layout.h` kompiluje się z definicjami (`cc -target x86_64-unknown-freebsd
    -ffreestanding -fsyntax-only`);
  - zmieniony offset w kontrakcie daje błąd kompilacji;
  - dostęp ze `structures.json` poza polem daje błąd `check`.
- **Na prawdziwych danych:**
  - `tools/contracts check` przy nowej blokadzie: wszystkie 20 rekordów przechodzi;
  - `gen` daje `syscalls.master` równoważny dzisiejszemu: te same numery, typy i prototypy, inny
    tylko nagłówek i komentarze;
  - `sysent.sh` daje te same `orbis_sysent.c` itd.;
  - pełne `tools/check.sh` przechodzi.

## 8. Poza zakresem i otwarte punkty

- PS5 (Prospero): ta sama budowa, `contracts/prospero/`, gdy przyjdzie M4. Generator przyjmuje
  katalog personality jako argument, bez osobnego kodu.
- ioctl i sysctl jako rekordy: później, gdy przyjdzie konsument.
- **Otwarte dla `op-5xv.2`:** jak dokładnie zapisać wpis `COMPATn` jako `NOPROTO` w tablicy
  personality (`syscalls.conf`, `compat_set`). Rozstrzygnięte testem, gdy pierwszy taki numer
  wejdzie do kontraktu.

## 9. Implementacja (MEASURED, o ile nie zaznaczono inaczej)

Pliki: `tools/contracts/contracts.py` (575 linii), `tools/contracts/test_contracts.py` (23 testy),
`contracts/orbdata.lock`, `contracts/orbis/syscalls.toml`, `contracts/orbis/types.toml` (nowy),
wygenerowane `kernel/sys/compat/orbis/syscalls.master` i `kernel/sys/compat/sce/sce_dynlib_layout.h`,
krok `contracts` w `tools/check.sh`.

### Blokada i fakty

Blokada: `e00305260c5f…` → `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Rekordów jest 21, nie
20: 19 z faktem orbdata i 2 z faktem `read:`. Wszystkie nowe fakty to stuby ATL-88, czyli
`orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=…]`, a
`check` sprawdza, że stub pod tym adresem ma numer rekordu:

| nr | stary fakt | nowy fakt |
|---|---|---|
| 1 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.6Z83sYWFlA8 (`_exit`) | `…kernel.json#kernel.stubs.found[address=0x28b0]` |
| 4 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.FxVZqBAA7ks (`_write`) | `…kernel.json#kernel.stubs.found[address=0x2910]` |
| 6 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.bY-PO6JhzhQ (`close` @0xd950) | `…kernel.json#kernel.stubs.found[address=0x26b0]` |
| 73 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.UqDGjXA5yUM | `…kernel.json#kernel.stubs.found[address=0x9f0]` |
| 74 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.YQOfxL4QfeU | `…kernel.json#kernel.stubs.found[address=0xa10]` |
| 165 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.b7uXQmnfB2s | `…kernel.json#kernel.stubs.found[address=0xf70]` |
| 202 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.k+AXqu2-eBc (`getpagesize`) | `…kernel.json#kernel.stubs.found[address=0x1010]` |
| 362 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.nh2IFMgKTv8 | `…kernel.json#kernel.stubs.found[address=0x1390]` |
| 363 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.RW-GEfpnsqg | `…kernel.json#kernel.stubs.found[address=0x13b0]` |
| 477 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.BPE9s9vQQXo (`mmap` @0x125a0) | `…kernel.json#kernel.stubs.found[address=0x2990]` |
| 591 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.LwG8g3niqwA (`sceKernelDlsym`) | `…kernel.json#kernel.stubs.found[address=0x1cb0]` |
| 592 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.u+mlUkWpU3Y (`sceKernelGetModuleListInternal`; `syscalls` puste!) | `…kernel.json#kernel.stubs.found[address=0x1cd0]` |
| 594 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.nZHk+lpqwVQ | `…kernel.json#kernel.stubs.found[address=0x1d10]` |
| 595 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.GQli4UAXTfQ | `…kernel.json#kernel.stubs.found[address=0x1d30]` |
| 596 | `read:libkernel.sprx@11.00#0x1d50` | `…kernel.json#kernel.stubs.found[address=0x1d50]` |
| 598 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.959qrazPIrg (`sceKernelGetProcParam`) | `…kernel.json#kernel.stubs.found[address=0x1d70]` |
| 599 | `read:libkernel.sprx@11.00#0x1d90` | `…kernel.json#kernel.stubs.found[address=0x1d90]` |
| 601 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.LYbbZxXNAns | `…kernel.json#kernel.stubs.found[address=0x1dd0]` |
| 608 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.HZO7xOos4xc (`sceKernelGetModuleInfoInternal`; `syscalls` puste!) | `…kernel.json#kernel.stubs.found[address=0x1eb0]` |
| 649 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.6eh9QGpaRWw | `…kernel.json#kernel.stubs.found[address=0x2310]` |
| 659 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.P0jjY6bxakI | `…kernel.json#kernel.stubs.found[address=0x2410]` |

- Jedna postać faktu dla wszystkich: stub to bezpośredni dowód, że numer wychodzi z libkernel
  pod tym adresem; eksport, który do niego prowadzi, zostaje w komentarzu rekordu.
- **Znalezione przy przepisywaniu:** stare fakty 592 i 608 wskazywały eksporty, których
  `syscalls` w orbdata jest puste (`e003052` i `f35563c`). Według reguły ABI-5 („eksport
  wykonuje dokładnie ten jeden numer”) te fakty niczego nie dowodziły; teraz to stuby `0x1cd0` i
  `0x1eb0`.
- **596 i 599:** fakty `read:` zastąpione stubami `0x1d50` i `0x1d90` z orbdata. Raport: 0 faktów
  `read:` w `syscalls.toml`.

### `syscalls.master` generowany w całości

- `proto` przeniesione z dzisiejszego `syscalls.master` do 16 rekordów `adapter`/`sony`; 5
  rekordów `freebsd` bierze prototyp i zdarzenie audytu z `sys/kern/syscalls.master` FreeBSD przy
  `03d26200a599` (`tools/pins`). Nr 1 ma `freebsd = "_exit"` (nazwa wpisu FreeBSD).
- Flagi wpisu `freebsd`: `NOPROTO` zamiast `STD`, `CAPENABLED` usunięte (jak dotąd: Sony nie
  dostaje trybu capability), reszta zachowana (`NORETURN` przy 1). `adapter` dostaje zdarzenie
  audytu FreeBSD pod tym numerem, `sony` `AUE_NULL` (albo pole `audit`).
- **Dowód równoważności przed przełączeniem:** `normalized()` (wpisy bez komentarzy, pustych
  linii i wcięć: numer, zdarzenie audytu, flagi, linie prototypu, nazwa funkcji) dla
  dzisiejszego `syscalls.master` i wygenerowanego: 1024 wpisy w obu, **równe**. Różnią się tylko
  nagłówek i komentarze `; <klasa> <fakt>`. `tools/build/sysent.sh` na wygenerowanym pliku daje
  bajt w bajt te same `orbis_proto.h`, `orbis_syscall.h`, `orbis_syscalls.c`, `orbis_sysent.c` i
  `orbis_systrace_args.c` (bez zmian w git).
- Wpis `COMPATn` (a także `OBSOL`, `UNIMPL`) dla klasy `freebsd` to błąd „COMPATn entries are not
  decided yet (op-5xv.2)” (test `test_compat_is_refused`).

### Typy

- `contracts/orbis/types.toml`: `sce_module_info_ex` (rozmiar 0x1a8, wyrównanie 8, pięć pól z
  dotychczasowych ręcznych asercji). Fakty: `structures.json#structures.libkernel:f7KBOafysXo:arg2`
  (`sceKernelGetModuleInfoFromAddr`, argument 2, zakres zapisu 424 = 0x1a8 bajtów) i odczyt
  konwertera 608 (`read:`).
- **Zmiana wobec projektu:** zamiast jednego `orbis_types_assert.h` generuje się
  `<nagłówek>_layout.h` obok nagłówka z definicją (tu `compat/sce/sce_dynlib_layout.h`),
  dołączany na końcu definicji, bo asercja musi stać po definicji struktury. Ręczne asercje w
  `sce_dynlib.h` zastąpił `#include`. Asercja `orbis_sysctl_args` w `sce_vm.c` zostaje: to
  równość dwóch typów, nie układ z faktu.
- **Zmiana reguły faktu ze `structures.json`:** projekt kazał, żeby każdy dostęp leżał w
  jednym zadeklarowanym polu. Rekord `f7KBOafysXo:arg2` to same zapisy zerujące (13 × 32 bajty od
  0 i 8 bajtów pod 0x1a0, wszystkie `zero: true`): czyszczenie bufora, nie zapis pól. Takie dane
  nie wspierają reguły per pole, więc jej nie ma (review rundy 1 poprawił moje pierwsze
  wyjaśnienie „kompilator łączy zapisy”: to ogon `memset`). Reguła sprawdza tylko rozmiar z
  dołu; sekcja 10.

### Odczyt orbdata i testy bez commitów

- `GitReader` (`git cat-file --batch` z `<lock>:<ścieżka>`, `list_dir` przez `git ls-tree`) i
  `DictReader` (słownik w pamięci) mają ten sam interfejs `read(path) -> bytes`. Testy
  jednostkowe używają `DictReader`; żadnego commita testowego nie buduję.
- Ścieżka git: test integracyjny na prawdziwym orbdata przy commicie blokady (porównanie z `git
  show`), plus nazwane błędy: brak katalogu, brak commita. Pomijany, gdy `$ORBDATA` nie ma; w
  `check.sh` brak orbdata to błąd kroku.
- **Kopia robocza nie ma znaczenia:** test podmienia `open` i `os.open` tak, że każde otwarcie
  ścieżki pod `$ORBDATA` przerywa test, i czyta `names/libkernel.yaml`, który w kopii roboczej
  orbdata ma niezatwierdzone zmiany. Reader daje treść z commita (równą `git show`), różną od
  pliku na dysku. Do orbdata nic nie jest zapisywane (test tylko czyta plik z dysku do
  porównania).

### Krok `contracts` w `tools/check.sh` (zamknięty na błąd)

- Brak `$ORBDATA`: „source: no orbdata checkout at …”, kod 1. Brak commita blokady: „orbdata
  commit … is not in …”. Python < 3.11: nazwany błąd (systemowy `/usr/bin/python3` to 3.9.6),
  `check.sh` woła `python3` z `PATH`.
- Lua: `tools/build/sysent.sh` (ta sama Lua 5.4, której używa generowanie tablic), uruchomiony w
  katalogu tymczasowym; `LUA=/nonexistent/lua` daje „sysent: … failed”, kod 1. Bez pomijania.
- Ręczna zmiana `syscalls.master` (`orbis_munmap` → `orbis_munmapx`): „generated: … differs from
  the contracts”, kod 1.

### Raport (stan przy `f35563c`)

Numery osiągane w orbdata (stuby i wywołania przez stuby w 22 bibliotekach): 385; z kontraktem
21; bez kontraktu („missing”) 364; kontrakty na numery, których orbdata nie osiąga: 0; fakty
`read:`: 0. Klasy: freebsd implemented 5, adapter implemented 2, adapter partial 3, sony
implemented 1, sony partial 10.

### Bramki (MEASURED, Mac M5 Pro)

- `python3 tools/contracts/test_contracts.py`: 23 testy OK (`-W error::ResourceWarning`).
- Kompilacja asercji `clang -target x86_64-unknown-freebsd14 -ffreestanding -fsyntax-only`:
  przypadek dobry przechodzi; zły offset i zły rozmiar dają błąd z nazwą asercji.
- `tools/contracts/contracts.py check` na prawdziwych danych: ok (21 syscalli, 1 struktura).
- Build (`tools/check.sh all`, krok build) z `sce_dynlib_layout.h` w modułach: PASS.
- Pełny `tools/check.sh all`: pins 1 s, contracts 0 s, build 61 s, mkimage 69 s, smoke 19 s,
  orbis 151 s (56 PASS); razem 301 s, PASS.

## 10. Review koordynatora, runda 1

### Rozmiar `sce_module_info_ex` (0x1a8) — co mówią dane orbdata przy `f35563c`

- **MEASURED (`structures.json`):**
  - `libkernel:f7KBOafysXo:arg2` (`sceKernelGetModuleInfoFromAddr`, argument 2): 14 dostępów,
    wszystkie zapisy zerujące (`zero: true`): 13 × 32 bajty od 0 i 8 bajtów pod 0x1a0;
    `write_extent` = `access_extent` = 424 = 0x1a8. Funkcja czyści dokładnie 0x1a8 bajtów.
  - Ten sam rekord: `caller_writes` z 3 miejsc wołania to 8 bajtów pod 424 (0x1a8), czyli tuż za
    tym zakresem, `import_value: true`, wartości `0048013900000000`, `0098003900000000`,
    `00f8073900000000`.
  - `libkernel:RpQJJVKTiFM:arg2` (`sceKernelGetModuleInfoForUnwind`): zakres 304 = 0x130;
    wołający piszą 0x130 pod offsetem 0 (pole `size`, które wołający ustawia) i 8 bajtów pod 0x140
    z **tymi samymi** wartościami importu (`0048013900000000`, `0098003900000000`).
  - `libkernel:kUpgrXIrz7Q:arg1`: wołający piszą 0x160 pod offsetem 0 (też pole `size`).
- **Metoda orbdata o `caller_writes`** (READ, `methods.ba5103e33bc9`): „A neighbouring local of
  the caller's is indistinguishable from a field, so a write here may belong to another object …
  Never a size”.
- **Wniosek:** ten sam 8-bajtowy zapis wartości importu stoi tuż za dwoma różnymi strukturami (za
  0x1a8 i 0x10 bajtów za 0x130) u tych samych wołających, więc należy do ramki wołającego, nie do
  pola struktury (MEASURED: równość wartości i offsety). Że to kanarek ochrony stosu (wartość z
  importu `__stack_chk_guard`), to ASSUMED.
- Rozmiar 0x1a8 opiera się na zakresie zapisów zerujących (dolne ograniczenie, MEASURED) i na
  odczycie S04 (READ: wołający ustawia `size` = 0x1a8, konwerter czyta 0x1a8). Że cała struktura
  ma dokładnie 0x1a8, to ASSUMED.
- **Czego orbdata nie rozstrzyga:** konwerter wyniku 608 (`sceKernelGetModuleInfoInternal`,
  `HZO7xOos4xc`) nie ma rekordu w `structures.json`, a kernel PS4 (copy-out 608) nie jest
  zmierzony w orbdata (`measured/ps4/images` to biblioteki userspace). Eksperyment `modlist` w
  `hardware/` dotyczy 592/659, nie 608. Rozmiaru 0x1a8 nie zmieniam.
- **Pytanie na konsolę**, zapisane w `op-5xv.3` (testy układu struktur kernela): bufor 0x1b0 z
  wzorem, `size` = 0x1a8, wywołanie 608 przez stub; które bajty kernel zmienia (czy 0x1a8–0x1af
  zostają nietknięte) i czy `size` = 0x1b0 zmienia wynik.
- Pięć offsetów pól i wyrównanie opierają się wyłącznie na fakcie `read:` (S04); rozmiar wyłącznie
  na zakresie zapisów zerujących. Tak też mówi `types.toml`. Reguły per pole nie przywracam:
  zapisy zerujące nie mówią nic o polach.

### Zmiany w kodzie (MEASURED testami)

- Fakt struktury: tylko rekord `structures.json` z selektorem `structures.<lib>:<NID>:arg<N>`, ta
  sama biblioteka co katalog ścieżki, `from` zgodne z NID i argumentem, wymagane
  `access_extent.bytes` i niepuste `accesses`; inaczej nazwany błąd (wcześniej domyślne wartości
  przepuszczały stub i `#kernel`, a lista dawała `AttributeError`).
- `git cat-file`: ścieżka z `\n`, `\r` albo NUL to błąd; odpowiedź z innym obiektem (drzewo) jest
  odczytana do końca przed błędem; śmierć procesu git to „died”, nie `BrokenPipeError`. Reprodukcja
  `nl.py` jest testem `test_path_framing` (po odmowie następny odczyt daje właściwy plik).
- Fakty wywołań: tylko stub po adresie albo eksport po NID; wybrany element musi być rekordem;
  cel skalarny to „not a record”.
- Flagi FreeBSD: lista dozwolonych (`STD`, `CAPENABLED`, `NORETURN`); test odrzuca `SYSMUX`,
  `OBSOL`, `UNIMPL`, `RESERVED`, `NOSTD` i `COMPAT11`.
- **`overrides_freebsd`:** rekord `adapter`/`sony` na numerze, który FreeBSD pod pinem ma jako żywy
  wpis `STD`, wymaga `overrides_freebsd = true` i `override_reason`. Z 16 rekordów dotyczy to 11,
  każdemu dopisałem flagę z powodem jawnie:

  | nr | klasa | wpis FreeBSD (stable/15) | powód w kontrakcie |
  |---|---|---|---|
  | 73 | adapter | `munmap` | strony 16 KiB (S07) |
  | 74 | adapter | `mprotect` | strony 16 KiB (S07) |
  | 202 | adapter | `__sysctl` | nazwy Sony i `hw.pagesize` (S05, S07) |
  | 477 | adapter | `mmap` | strony 16 KiB i flagi Sony (S02, S07) |
  | 591 | sony | `setcred` | zakres Sony od 532 (rozdział 03) |
  | 592 | sony | `exterrctl` | j.w. |
  | 594 | sony | `inotify_rm_watch` | j.w. |
  | 595 | sony | `getgroups` | j.w. |
  | 596 | sony | `setgroups` | j.w. |
  | 598 | sony | `jail_remove_jd` | j.w. |
  | 601 | sony | `pdwait` | j.w. |

  Nie dotyczy: 363 (FreeBSD `COMPAT11`), 599 (`UNIMPL`), 608, 649, 659 (brak wpisu).
- Blokada: dokładnie 40 cyfr szesnastkowych (małe litery).
- `check` sam uruchamia `pin_check` FreeBSD z `tools/pins` (drzewo z `main.lua`) i porównuje zbiór
  plików „automatically @generated” w katalogu personality ze zbiorem, który pisze `sysent.sh`
  (test: dodatkowy `orbis_old.c` z tym znacznikiem to błąd).
- Pola kontraktu: nieznane pole i zły typ to nazwany błąd; pola struktur bez duplikatów i bez
  nakładania; `test` pod `tests/`, bez `..`.
- Komentarze faktów w `syscalls.toml`: każdy zaczyna się od adresu stubu, eksport (z NID i
  adresem) jest nazwany jako ten, który do stubu prowadzi (6, 202, 477, 591, 592, 598, 608).
- `contracts.py`: 722 linie; testy: 38.

## 11. Review koordynatora, runda 2 (walidacja; MEASURED testami i `ty.py` recenzenta)

- **Klucze i liczby:** `[[struct]]` przyjmuje tylko `name`, `header`, `size`, `align`, `fact`,
  `field`; pole tylko `name`, `offset`, `size` (opcjonalny fakt pola z projektu wypadł, bo nic
  go nie sprawdzało). Literówka (`algin`, `ofset`) to nazwany błąd. `size`, `align` i rozmiar
  pola to liczby całkowite > 0, `offset` ≥ 0; `true`/`false` są odrzucane.
- **Nazwy:** nazwa struktury, pola, wywołania (`name`) i `freebsd` to niepuste identyfikatory C;
  `audit` pasuje do `AUE_[A-Z0-9_]+`.
- **`proto`:** jedna linia (w kontrakcie 16 prototypów przepisanych do jednej linii; generator
  pisze parametr na linię jak FreeBSD, `(void)` w jednej; wygenerowany `syscalls.master` bajt w
  bajt bez zmian). Dozwolone znaki: litery, cyfry, `_`, spacja, `*`, `,`, `(`, `)`, `[`, `]` i
  jeden `;` na końcu; całość parsowana jako `<typ> <nazwa>(<parametry>);` z wyważonymi nawiasami
  i niepustymi parametrami. Nowa linia, tab, klamra ani druga instrukcja nie przejdą, więc
  `proto` nie może dodać wpisu tablicy.
- **`header`:** względna ścieżka `.h` (litery, cyfry, `_`, `/`, `.`, `-`), bez `..`, nie
  bezwzględna; generator pisze pod `kernel/sys`.
- **Fakty:** żadnego `\n`, `\r` ani NUL; klasy znaków bez białych znaków i bez `@`/`#` w środku,
  dopasowanie całego tekstu (`fullmatch`, nie `$`, które przepuszcza końcową nową linię). Fakt
  to jedyny tekst kontraktu kopiowany do komentarza `syscalls.master`, więc komentarz zawsze ma
  jedną linię.
- **Override:** `overrides_freebsd = true` i niepusty, jednoliniowy `override_reason` tylko
  razem; override na numerze bez żywego wpisu `STD` FreeBSD pod pinem (np. `COMPAT11` 363 albo
  brak wpisu jak 599) to błąd.
- `ty.py`: każdy z 11 przypadków odrzucony nazwanym błędem.
- Podział: `contracts.py` przekroczył 800 linii, więc czytniki i fakty są w
  `tools/contracts/facts.py` (234 linie); `contracts.py` (≈ 605 linii) importuje i reeksportuje je,
  polecenie i ścieżka bez zmian. Testy: 44.
