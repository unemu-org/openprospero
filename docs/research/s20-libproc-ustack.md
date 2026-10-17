# S20: libproc, provider pid i ustack() dla procesów Sony

Spike `op-5ry.25`. Data: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD stable/15
`03d26200a`. Gałąź `spike/s20` od `e57ab6e`.

Oznaczenia:

- **MEASURED**: uruchomione w VM (`tests/orbis/run_s20.py`, transkrypt w
  `~/src/orbkit-dev/obj/s20/s20.txt`);
- **READ**: przeczytane w źródłach stable/15, z odnośnikami `plik:linia`;
- **ASSUMED**: wniosek.

## Sprzeczności z architekturą

Brak sprzeczności. Dwie poprawki faktów w rozdziale 10, „Ograniczenia”:

- **`dtrace -c` działa z `-x evaltime=exec`** (MEASURED). Bez tej opcji kończy się „failed to
  control pid”, bo czeka na zdarzenie rtld, które nie przychodzi (sekcja 1).
- **`dtrace -p` działa** (MEASURED): przyłącza się do procesu Sony, a `ustack()` i `profile` dają
  stosy.

## Wynik w skrócie

**ustack() dla procesów Sony działa po zmianie w naszym repo; kod FreeBSD bez zmian.**

- Kernel i tak zbiera stosy: `ustack()` idzie po `rbp`. Brakowało tylko mapy modułów.
- Zmiana:
  - sonda SDT `sce:::dynlib-map` i sysctl `kern.sce.dynlib_maps`, oba w `sys/compat/sce`
    (`sce_dbg.c`);
  - filtr `tools/diagnostics/sce-ustack` (sh + awk + `nm`), który zamienia adresy na
    `moduł`symbol+offset`.
- Natywna symbolizacja w samym dtrace (bez filtra) i provider `pid` wymagałyby zmiany w
  `lib/librtld_db` FreeBSD. To byłby wpis do ADR-011; opis i koszt są w sekcji 3.
- `truss` wymagałby zmiany w `usr.bin/truss` i `libsysdecode`. Nie warto: `syscall:orbis` daje
  to samo.
- **gdb przez gdbstub też działa** (MEASURED): `bt` z nazwami funkcji w procesie Sony po
  `add-symbol-file` z bazą z `kern.sce.dynlib_maps`. To narzędzie do interaktywnego
  debugowania, DTrace do śledzenia.

| Narzędzie | Dziś (bez zmian) | Po zmianie w repo (ta gałąź) | Wymaga zmiany FreeBSD |
|---|---|---|---|
| `ustack()` w `-n …` | gołe adresy (MEASURED) | `moduł`symbol+off` przez `sce-ustack` | natywnie: librtld_db |
| `dtrace -p PID` | przyłącza się, `ustack()` i `profile` działają, adresy gołe | symbolizowane przez `sce-ustack -p` | — |
| `dtrace -c` | „failed to control pid” | działa z `-x evaltime=exec` (bez zmian w kodzie) | domyślny `evaltime`: zdarzenia rtld_db |
| provider `pid` | „does not match any probes”, także po adresie | bez zmian | librtld_db + mapowanie z vnode |
| `truss` | „ABI Orbis ELF64 … is not supported” | bez zmian | `usr.bin/truss` + `libsysdecode` |
| gdb (gdbstub) | działa po ręcznym `add-symbol-file` | baza z `kern.sce.dynlib_maps` | — |

## 1. Gdzie narzędzia odrzucają albo źle czytają proces Sony (READ, MEASURED)

### libproc

- `proc_init()` (`lib/libproc/proc_create.c:72-123`) sprawdza tylko klasę ELF pliku z
  `kern.proc.pathname`. Plik wykonywalny Sony to ELF64, więc libproc go przyjmuje.
  `proc_getmodel` zwraca `PR_MODEL_LP64`.
- `proc_attach()` (tamże, 126-171) to `PT_ATTACH` i `waitpid`. Działa dla procesu Sony: `dtrace -p`
  się przyłącza (MEASURED).
- Obiekty procesu libproc bierze z librtld_db: `_proc_addr2map()` → `proc_rdagent()` → `rd_new()`
  (`lib/libproc/proc_sym.c:423-436`, `proc_rtld.c:110-127`). Gdy `rd_new` zwraca NULL, libproc
  nie ma żadnych mapowań. Wtedy:
  - `Plookup_by_addr` i `Pobjname` zawodzą, więc dtrace drukuje gołe adresy;
  - `Pname_to_map("a.out")` i `Pobject_iter` zawodzą, więc provider `pid` nie tworzy sond.

### librtld_db

To jest właściwa blokada.

- `rd_new()` woła `rd_reset()` i zwraca NULL, gdy ten zawiedzie (`lib/librtld_db/rtld_db.c:230-246`).
- `rd_reset()` (tamże, 352-395) wymaga trzech rzeczy:
  1. `AT_BASE` w auxv;
  2. wpisu `kern.proc.vmmap` zaczynającego się pod `AT_BASE`, z plikiem;
  3. w tym pliku globalnych funkcji `r_debug_state` i `_r_debug_postinit` w `.dynsym`, czyli
     rtld FreeBSD (`rtld_syms`, 262-341).
- Proces Sony nie ma rtld FreeBSD. `AT_BASE` = 0 (MEASURED, `procstat -x`; `imgact_sce.c` go nie
  ustawia), więc `rd_reset` zawodzi zawsze.
- Na konsoli w `AT_BASE` byłby libkernel, który i tak nie ma tych symboli (ASSUMED).
- `rd_loadobj_iter()` (tamże, 156-219) nie czyta `r_debug`: bierze obiekty z `kern.proc.vmmap` i
  ścieżki z `kve_path` wpisów `KVME_TYPE_VNODE`. Nasz loader (S04) mapuje moduły w pamięci
  anonimowej (`sce_dynlib.c`: `vm_map_find` z obiektem NULL i `vn_rdwr`). `procstat -v` pokazuje
  więc wpisy `sw` bez ścieżki (MEASURED). Nawet z działającym `rd_reset` libproc nie znalazłby
  plików do symboli.

### dtrace

- `dtrace -c`: domyślny `evaltime` to `preinit` (`dt_open.c:1180`).
  - Wątek kontrolny czeka na zdarzenie `RD_PREINIT` z rtld_db (`dt_proc.c:298-302`), które przy
    braku agenta nigdy nie przychodzi.
  - Proces dobiega do końca, a dtrace pisze „failed to control pid N: process exited with status 0”
    (`dt_proc.c:715-723`; MEASURED).
  - `-x evaltime=exec` zatrzymuje proces przy exec (`DT_PROC_STOP_CREATE`, `dt_options.c:398`) i
    działa: 47 wywołań `syscall:orbis` w `dynlib_test` (MEASURED).
- Provider `pid`: `pid$target:a.out:spin_inner:entry` i `pid$target::-:400170` (adres) dają „does
  not match any probes” (MEASURED). Forma z adresem też wymaga mapowania `a.out` w libproc
  (`dt_pid.c:515-528`).
- `ustack()`: zbiera kernel (`dtrace_getupcstack`, `sys/cddl/dev/dtrace/amd64/dtrace_isa.c:168-221`,
  idzie po `rbp`), bez sprawdzania ABI. Działa, gdy kod ma wskaźniki ramek:
  - kod Sony je ma (S16: `push rbp; mov rbp, rsp` w libkernel);
  - testy budujemy teraz z `-fno-omit-frame-pointer`;
  - dla `spin` dostajemy 5 ramek do `_start` (MEASURED).
- Komunikaty „dtrace: sysctl(kern.proc): No such process” przy krótkich procesach to próba
  symbolizacji po zakończeniu procesu. Są nieszkodliwe.

### truss

`usr.bin/truss/setup.c:240-258`: ABI z `kern.proc.sv_name` porównywane z tablicą (`FreeBSD`,
`FreeBSD32`, `Linux`, `Linux32`); „Orbis ELF64” daje „not supported” (MEASURED). Dodanie ABI to
nowy wpis w truss i tablica nazw syscalli w libsysdecode, czyli zmiana poza repo.

## 2. Zmiana w repo i prototyp (MEASURED)

`kernel/sys/compat/sce/sce_dbg.c` (część `orbis.ko`):

- `sce:::dynlib-map(pid, handle, path, base, text_start, text_end)`: odpala się w
  `sce_dynlib_load()` dla pliku wykonywalnego przy exec i dla każdego modułu;
- `sysctl kern.sce.dynlib_maps`: tekst, wiersz na obiekt każdego procesu Sony, który wołający
  może debugować (`p_candebug`); kolumny pid, handle, base, text_start, text_end, size, path.

`tools/diagnostics/sce-ustack` (sh + awk + `nm` z systemu bazowego; trafia do obrazu przez
`tests/orbis/build.py`):

- czyta wiersze `SCEMAP` (z sondy) albo, z `-p PID`, mapę z sysctl;
- adres z `ustack()` zamienia na `moduł`symbol+0xoff`, a bez tablicy symboli na `moduł`+0xoff`.

Wynik, `dtrace -n 'sce:::dynlib-map {…}' -n 'syscall:orbis::entry /execname == "dynlib_test"/ {
ustack(); }' | sce-ustack`:

```
SCEMAP 1253 0 /root/orbis/dynlib/dynlib_test 0x400000 0x400000 0x404000
SCEMAP 1253 1 /root/orbis/dynlib/testmod.prx 0x800000000 0x800000000 0x800004000
dynlib_get_info_ex                     (dtrace, raw)
              0x40045f
              0x40000b
dynlib_get_info_ex                     (after sce-ustack)
              dynlib_test`s04_rtld+0x2df
              dynlib_test`_start+0xb
dynlib_dlsym                           (after sce-ustack, a later call from main)
              dynlib_test`main+0x64c
              dynlib_test`_start+0x10
```

`dtrace -p` na działającym `spin` (proces Sony bez końca; `kern.sce.dynlib_maps`:
`1264 0 0 0x400000 0x400220 0x8000 /root/orbis/spin`):

```
syscall:orbis::entry, ustack()    sce-ustack -p
  0x400190                        spin`spin_inner+0x20
  0x400169                        spin`spin_middle+0x9
  0x400159                        spin`spin_outer+0x9
  0x400145                        spin`main+0x35
  0x4000fc                        spin`_start+0xc

profile-997, @[ustack()] przez 3 s: 2880 próbek spin_inner+0x30 ← spin_middle ← spin_outer ← main
← _start, 71 próbek w spin_inner+0x20 (po syscallu)
```

Ograniczenia prototypu:

- Symbole są tylko tam, gdzie plik ma `.symtab`: nasze testy i buildy orbsdk. Moduły Sony mają
  tylko eksporty po NID, więc dostaną `moduł`+off`. Nazwy eksportów można by dodać z tablicy
  eksportów w kernelu i bazy NID (propozycja beada).
- Filtr działa w gościu, więc pliki modułów muszą tam być pod ścieżką z mapy.
- Proces, który już się skończył, symbolizuje się tylko z wierszy `SCEMAP` w tym samym wyjściu
  dtrace.

## 3. Minimalna zmiana FreeBSD dla natywnej symbolizacji i providera pid (ADR-011, niezrobione)

Gdyby natywne `ustack()`, provider `pid` i `dtrace -c` bez opcji były potrzebne, minimum to
(ASSUMED, z lektury):

1. **`lib/librtld_db/rtld_db.c`, `rd_new()`**: nie zwracać NULL, gdy `rd_reset()` zawiedzie (brak
   rtld FreeBSD). Agent bez zdarzeń; `rd_loadobj_iter` i tak działa z `kern.proc.vmmap`. Około 5
   linii, wpis do ADR-011.
2. **W repo: mapowanie tekstu modułów z vnode** (obiekt vnode, COW, jak `imgact_elf`), żeby
   `kern.proc.vmmap` miało ścieżki. To zmienia loader S04: relokacje piszą przez COW. Wtedy libproc
   bierze symbole z `.symtab` (nasze buildy), a `a.out` to mapowanie z `execpath`.
   - Alternatywa bez zmiany loadera: w librtld_db brać obiekty z `kern.sce.dynlib_maps`. To
     około 40 linii w `lib/` i większy wpis do ADR-011.
3. `dtrace -c` z domyślnym `evaltime` dalej by czekał na `RD_PREINIT`. Zostaje
   `-x evaltime=exec` albo emulacja zdarzeń w rtld_db (większa zmiana).

Moja rekomendacja (ASSUMED): nie robić tego teraz. Prototyp z repo pokrywa `ustack()` i `-p`; brak
providera `pid` dla kodu Sony nie blokuje żadnego kamienia milowego. Wrócić do tego, jeśli M3+
będzie potrzebować sond na funkcjach w modułach.

## 4. gdb przez gdbstub (MEASURED)

`tests/orbis/run_s20.py` uruchamia QEMU z `-s`. Gdy `spin` działa, gdb z hosta
(`/opt/homebrew/bin/gdb`):

1. `thread apply all p/x $rip`: vCPU 2 ma `rip = 0x4001a0`, czyli tekst `spin`; pozostałe są w
   `hlt` kernela.
2. `thread 3`, `add-symbol-file spin.gdb.elf -o 0`. Bazę bierze się z `kern.sce.dynlib_maps`;
   kopia pliku ma `e_type` zmienione na `ET_EXEC`, bo BFD gdb nie zna 0xFE10.
3. `bt`: `spin_inner ← spin_middle ← spin_outer ← main ← _start`.

Wnioski:

- gdb nie wczyta sam listy modułów. Bazy podaje `kern.sce.dynlib_maps`, a skrypt gdb (Python)
  mógłby je wczytywać automatycznie (propozycja).
- gdbstub zatrzymuje całą VM i widzi proces tylko wtedy, gdy któryś vCPU go wykonuje.
  Breakpointy na adresach użytkownika trafiają każdy proces z tym VA.
- Do interaktywnego debugowania jednego procesu wystarcza, do śledzenia nie.

## Kroki na Legionie

1. `tools/build/build.sh kernel`, `python3 tests/orbis/run.py` (32 sprawdzenia, obraz z `spin` i
   `sce-ustack`).
2. `ACCEL=kvm python3 tests/orbis/run_s20.py`. Na KVM gdbstub działa tak samo
   (`-s`); gdb hosta musi znać `i386:x86-64`.
3. Porównać `s20.txt`, zwłaszcza głębokość stosów z `profile-997` (na KVM więcej próbek).

## Pliki

- `kernel/sys/compat/sce/sce_dbg.c`, `sce_dynlib.c` (wywołanie sondy), `sce_dynlib.h`,
  `kernel/sys/modules/orbis/Makefile`.
- `tools/diagnostics/sce-ustack`.
- `tests/orbis/images/spin.c`, `tests/orbis/build.py` (`spin`, `-fno-omit-frame-pointer`,
  kopia `sce-ustack`).
- `tests/orbis/run_s20.py`.
