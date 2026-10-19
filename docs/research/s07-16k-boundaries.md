# S07: granice mapowań procesu Sony a strony 16 KiB (`op-s98.14`)

Data: 2026-10-19. Mac, QEMU TCG, obraz z `main` (`16240c2`) i z gałęzi `m2/16k-boundaries`.
Uzupełnia [s07-pages16k.md](s07-pages16k.md). Oznaczenia: **MEASURED** (zmierzone w VM), **READ**
(przeczytane w źródłach FreeBSD `stable/15` albo naszych), **ASSUMED** (wniosek).

## Pytanie

Personality daje procesom Sony strony 16 KiB tylko na granicy syscalli (`sce_vm.c`): `munmap` i
`mprotect` rozszerzają zakres do całych stron 16 KiB, a `PAGE_SIZE` kernela zostaje 4 KiB. To
rozszerzanie jest bezpieczne tylko wtedy, gdy żadne dwa różne mapowania nie dzielą jednej strony
16 KiB. Mapowania z `mmap` procesu tego pilnują. Pytanie dotyczy mapowań, które tworzy sam kernel.

Model rozszerzania potwierdza konsola: `pages16k` i `pages16k_unmap`
([console-2026-10-19.md](console-2026-10-19.md)).

## Metoda

- `procstat -v` procesu `spin` (obraz z `tests/orbis/images`) i procesu `dynlib_test` z
  załadowanym `testmod.prx`. `dynlib_test` jest zatrzymany przez DTrace (`stop()`) na wejściu do
  `exit`, więc jego mapowania są jeszcze na miejscu.
- Nowy obraz testowy `tests/orbis/images/boundaries.c` czyta własną mapę przez
  `kern.proc.vmmap` i sprawdza ją sam (sekcja „Test”).

## Pomiar przed poprawką (MEASURED, `main` `16240c2`)

`dynlib_test` (moduł testowy i TLS) i `spin` mają te same wpisy stosu i strony współdzielonej:

| Początek | Koniec | Ochrona | Typ | Co | Początek / koniec mod 0x4000 |
|---|---|---|---|---|---|
| 0x400000 | 0x408000 | r-x | sw | tekst obrazu (`imgact_sce`, `sce_dynlib`) | 0 / 0 |
| 0x408000 | 0x414000 | r-- | sw | dane tylko do odczytu obrazu | 0 / 0 |
| 0x414000 | 0x418000 | rw- | sw | dane obrazu | 0 / 0 |
| 0x800000000 | 0x800020000 | r-x/r--/rw- | sw | dwie kopie `testmod.prx` (594), po trzy segmenty | wszystkie 0 |
| 0x54957e200000 | 0x54957e204000 | rw- | sw | anonimowe `mmap` samego testu (blok TLS) | 0 / 0 |
| 0x7fffdfffe000 | 0x7ffffffde000 | --- | gd | rezerwacja stosu (guard) z `exec_map_stack` | **0x2000 / 0x2000** |
| 0x7ffffffde000 | 0x7fffffffe000 | rwx | sw | stos | **0x2000 / 0x2000** |
| 0x7fffffffe000 | 0x7ffffffff000 | r-x | ph | strona współdzielona (sigcode, vdso, timekeep) | **0x2000 / 0x3000** |

- Obraz, moduły dynlib i `mmap` są wyrównane do 16 KiB.
- Kernel nie tworzy osobnego mapowania dla TLS: `sce_dynlib` liczy tylko przesunięcia, a blok
  TLS przydziela `mmap` procesu (READ `sce_dynlib.c`, MEASURED powyżej).
- **Stos i strona współdzielona nie są wyrównane.** Szczyt stosu (0x7fffffffc000–0x7fffffffe000)
  i strona współdzielona leżą w jednej stronie 16 KiB, 0x7fffffffc000–0x800000000000.
- Stack gap nie istnieje: `AT_PS_STRINGS` = 0x7fffffffdfe0, tuż pod szczytem stosu.
- ASLR nie dotyczy procesów Sony. Adresy są te same w kolejnych uruchomieniach, mimo
  `kern.elf64.aslr.stack=1` i `shared_page=1`. Powód: `imgact_sce` nie ustawia `MAP_ASLR*` ani
  `IMGP_ASLR_SHARED_PAGE` (READ).

### Dwie przyczyny (READ)

1. Natywny sysvec amd64 kładzie stronę współdzieloną 4 KiB pod `sv_maxuser`
   (`SHAREDPAGE_LA48 = VM_MAXUSER_ADDRESS_LA48 - PAGE_SIZE`, obniżone jeszcze o stronę przez
   `amd64_lower_shared_page`), a stos kończy się tam, gdzie ona się zaczyna (`USRSTACK =
   SHAREDPAGE`). Sysvec Orbis był kopią natywnego.
2. **`imgact_sce` ustawiał `p_sysent` dopiero po `exec_map_stack()`.** `exec_map_stack()` bierze
   adres stosu i strony współdzielonej z `p->p_sysent`, więc proces Sony dostawał je według ABI
   rodzica (natywnej powłoki). `imgact_elf` ustawia `p_sysent` przed tym wywołaniem
   (`imgact_elf.c:1354` i `:1436`). Bez poprawki 2 poprawka 1 nie działa (MEASURED: po samej
   zmianie sysvec mapa była taka sama).

### Skutek (MEASURED, `boundaries` przed poprawką)

- `mprotect(szczyt stosu - 0x1000, 0x1000, RW)`, czyli 4 KiB stosu tuż pod stroną współdzieloną,
  zostaje rozszerzone na stronę współdzieloną. Sprawdzenie „leaves the shared page r-x” nie
  przechodzi.
- `munmap(najniższe 4 KiB stosu)` usuwa też 8 KiB rezerwacji guard pod stosem: wpis `gd` kończy
  się na 0x7ffffffdc000 zamiast na 0x7ffffffde000.
- `mprotect(strona współdzielona + 0x10, 0x8000, PROT_READ)` nie daje błędu. Rozszerzony zakres
  wychodzi ponad `sv_maxuser`, `kern_mprotect` sprawdza tylko zawinięcie, a `vm_map_protect`
  przycina zakres do mapy (`VM_MAP_RANGE_CHECK`). Szczyt stosu zostaje tylko do odczytu, a proces
  kończy się SIGBUS (kod 138).

### Runda 2: MAP_STACK i mały RLIMIT_STACK (MEASURED, gałąź przed poprawkami rundy 2)

- **`mmap(0, 0x20000, RW, MAP_STACK, -1, 0)`** w procesie Sony daje region FreeBSD 15 z
  rosnącym w dół stosem: guard 4 KiB (`---`, baza–baza+0x1000) i 124 KiB stosu nad nim
  (`vm_map_stack_locked`: `init_ssize = max_ssize - sgp`). Oba leżą w jednej stronie 16 KiB.
  `munmap(baza + 0x1000, 0x1000)` usunęło też guard.
- **Stos główny przy `ulimit -s 200`:** po dotknięciu 190 KiB pod szczytem stos urósł do
  szczyt − 0x32000 (200 KiB). Granica stos/guard 0x7ffffffca000 jest przesunięta o 0x2000 od
  granicy 16 KiB. `vm_map_growstack` przycina przyrost do `trunc_page(lim_cur(RLIMIT_STACK))`
  (READ, `vm_map.c:4770` i `:4830`).
- **Kto używa MAP_STACK** (orbdata `f35563c2`, tylko przez git przy locku,
  `measured/ps4/libkernel/kernel.json`): libkernel 11.00 w funkcji 0xd550 woła
  `mmap(adres, długość, ochrona, 0x400, -1, 0)` (0xd71c; adres, długość i ochrona liczone), potem
  `mmap(adres, długość, 0, 0x110, -1, 0)` (0xd745, `MAP_FIXED` z bitem Sony 0x100) i
  `sceKernelSetVirtualRangeName(wynik pierwszego mmap, …, "stack guard")` (0xd76c). To przydział
  stosu wątku z własnym, nazwanym guardem libkernel. Ten sam wzorzec jest w `libkernel_web` i
  `libkernel_devtoollog` (PS4 i PS5). Poza nimi żaden zmierzony moduł nie podaje 0x400 do 477
  (366 wywołań `mmap` w 1364 plikach; dla 63 flagi nie są ustalone).

## Poprawka (gałąź `m2/16k-boundaries`)

Każda zmiana dotyczy tylko procesów Sony. Niżej przy każdej: dlaczego proces FreeBSD jej nie
widzi.

1. **`orbis_sysvec.c`, strona współdzielona i stos:** baza strony współdzielonej zaokrąglona w
   dół do 16 KiB; `sv_usrstack` i `sv_psstrings` przesunięte o tę samą różnicę. Rozmiar
   rezerwacji stosu (`maxssiz`) i przyrost (`sgrowsiz`, 128 KiB) to wielokrotności 16 KiB.
   Pozostałe 12 KiB strony 16 KiB ze stroną współdzieloną zostaje puste. Adresy w stronie
   współdzielonej (sigcode, vdso, timekeep, RNG) to przesunięcia od `vm_shp_base` (READ).
   *Natywne:* zmieniana jest kopia sysvec (`orbis_sysvec`); `elf64_freebsd_sysvec_la48/la57` są
   nietknięte.
2. **`imgact_sce.c`, kolejność:** `p_sysent = sv` przed `exec_map_stack()`, tak jak w
   `imgact_elf` (zaakceptowane przez koordynatora). `sce_proc_free` jest idempotentne (READ).
   *Natywne:* kod działa tylko dla obrazu Sony (`imgact_sce`).
3. **`sce_vm.c`, zakresy:** `sce_page_range` odrzuca z `EINVAL` tylko zakres, którego długość
   albo koniec zawija się po rozszerzeniu. Resztę robi FreeBSD: `kern_munmap` odrzuca zakres spoza
   mapy, a `kern_mprotect` przycina go do mapy (`vm_map_protect`). Przycięcie jest bezpieczne, bo
   strona 16 KiB ze stroną współdzieloną nie zawiera niczego innego: `mprotect` ponad szczyt
   zmienia tylko nazwaną stronę współdzieloną. (Runda 1 dawała tu `EINVAL` także dla `mprotect`;
   po wyrównaniu nie było już powodu, a odrzucało nawet `mprotect(0x7fffffffc000, 0x1000, R)`.)
   *Natywne:* `sce_vm.c` obsługuje tylko syscalle tablicy Orbis.
4. **`sce_vm.c`, MAP_STACK:** `mmap` Sony z MAP_STACK sprawdza argumenty jak FreeBSD (fd −1,
   ochrona RW, inaczej `EINVAL`), a potem mapuje zakres jako jedno zwykłe mapowanie anonimowe,
   bez rosnącego w dół regionu i guardu kernela. Uzasadnienie:
   - jedyny zmierzony użytkownik (libkernel 0xd550) mapuje całą długość stosu, a guard stawia sam
     drugim `mmap` `MAP_FIXED` z nazwą „stack guard”. Guard kernela jest więc zbędny;
   - region FreeBSD 15 łamie niezmiennik: guard 4 KiB i stos w jednej stronie 16 KiB, przyrost
     przycinany o guard;
   - odrzucenie MAP_STACK zepsułoby tworzenie wątków;
   - guard 16 KiB tylko dla Sony wymagałby własnej wersji `vm_map_stack` (rozmiar guardu jest
     globalnym `security.bsd.stack_guard_page`, którego nie zmieniamy).

   Różnica widoczna dla procesu: cały region jest od razu RW (strony i tak przychodzą leniwie), a
   pod nim nie ma guardu kernela. Konsola (FreeBSD 9) nie miała guardu stosu z 2017 r. (ASSUMED,
   do eksperymentu op-5ry.56).
   *Natywne:* zmiana jest w `sys_orbis_mmap`; natywny `mmap` (`sys_mmap`) jest nietknięty.
5. **Stos główny (runda 4, zastępuje `sv_fixlimit` z rundy 2):** stały stos 2 MiB z guardem
   16 KiB, bez przyrostu; opis w sekcji „Runda 4”. `sv_fixlimit` z rundy 2 jest usunięty.

Wyrównania nie poprawiono przez zawężanie `munmap` ani `mprotect`. Nic globalnego się nie
zmienia: ani `security.bsd.stack_guard_page`, ani wartości domyślne `vm_map`.

## Pomiar po poprawce (MEASURED, runda 4, `ulimit -s 200`, z regionem MAP_STACK)

| Początek | Koniec | Ochrona | Co |
|---|---|---|---|
| 0x400000 | 0x41c000 | r-x, rw- | obraz `boundaries` |
| 0x2b24b366c000 | 0x2b24b3674000 | rw-, r-- | dwa mapowania `MAP_ALIGNED_SUPER` po 16 KiB |
| 0x2b8776200000 | 0x2b8776220000 | rw- | region MAP_STACK: jedno mapowanie |
| 0x7fffffdf8000 | 0x7fffffdfc000 | --- | guard 16 KiB |
| 0x7fffffdfc000 | 0x7fffffffc000 | rwx | stos główny: jeden wpis, 2 MiB, bez `KVME_FLAG_GROWS_DOWN` |
| 0x7fffffffc000 | 0x7fffffffd000 | r-x | strona współdzielona; 0x7fffffffd000–0x7ffffffff000 puste |

Wszystkie granice są wielokrotnościami 0x4000, poza końcem strony współdzielonej (obiekt ma
4 KiB), po którym do końca jej strony 16 KiB nie ma niczego.

Ten sam układ przy `ulimit -s 8192`: limit nie wpływa na stos Sony.

Proces FreeBSD w tym samym obrazie (`boundaries_native`, ASLR wyłączony przez `proccontrol`,
`ulimit -s 200`): MAP_STACK daje guard 4 KiB i 124 KiB stosu, stos rośnie do dokładnie 200 KiB
(szczyt − 0x32000), a strona współdzielona to natywne 4 KiB pod `sv_maxuser`
(0x7fffffffe000–0x7ffffffff000). Układ i zachowanie natywne bez zmian.

## Test (`tests/orbis/images/boundaries.c` i `boundaries_native.c`, sprawdzenia w `run.py`)

`boundaries` uruchamiany dwa razy, jako `sh -c 'ulimit -s 200; ulimit -d 4100; exec ./boundaries $$'`
i z `ulimit -s 8192`: `getpid` (20) nie jest jeszcze w tablicy Orbis, a pid jest potrzebny do
`kern.proc.vmmap`. (Rundy 2 i 3 uruchamiały go z `grow`, dotknięciem stosu 190 KiB pod szczytem;
stały stos nie rośnie, więc runda 4 sprawdza tylko mapę.) Każde „bez zmian” porównuje dwie pełne, udane migawki mapy. Nieudana
migawka oblewa sprawdzenie.

Sprawdzenia sąsiadów (`neighbour`) dowodzą skutku: przed wywołaniem w rozszerzonych stronach
16 KiB leży tylko nazwane mapowanie; po wywołaniu jego część w tych stronach zniknęła (`munmap`)
albo ma nową ochronę (`mprotect`), jego części poza nimi i wszystkie inne mapowania są jak były,
a liczba wpisów się zgadza. Implementacja, która nic nie robi, oblewa.

| Sprawdzenie | Przed rundą 1 | Przed rundą 2 | Po |
|---|---|---|---|
| każde mapowanie zaczyna się na granicy 16 KiB | FAIL | FAIL (MAP_STACK, stos przy limicie) | ok |
| żadne dwa mapowania nie dzielą strony 16 KiB | FAIL | FAIL | ok |
| stos urósł 190 KiB pod szczyt (limit 200 KiB) | — | FAIL (granica niewyrównana) | (runda 2–3) ok; runda 4: zastąpione niżej |
| stos główny: jeden wpis 2 MiB pod szczytem, bez `GROWS_DOWN`, guard 16 KiB pod nim, przy limicie 200 KiB i 8 MiB | — | — | ok (runda 4) |
| `munmap` drugich 4 KiB regionu MAP_STACK zmienia tylko jego pierwszą stronę 16 KiB | — | FAIL (usunięty guard) | ok |
| `mprotect` górnych 4 KiB stosu zmienia tylko górną stronę 16 KiB stosu | FAIL | ok | ok |
| `munmap` najniższych 4 KiB stosu zmienia tylko jego najniższą stronę 16 KiB | FAIL | ok | ok |
| `mprotect` od strony współdzielonej ponad szczyt jest przycięty i zmienia tylko ją | SIGBUS | FAIL (`EINVAL`) | ok |
| zawijające się zakresy `munmap` i `mprotect` (po 4), `munmap` ponad szczyt | EINVAL, bez zmian | to samo | to samo |
| proces FreeBSD: MAP_STACK, limit stosu i strona współdzielona natywne | — | — | ok |

Przepełnienie: `size < len` i `addr + size < addr` w `sce_page_range` łapią zawinięcie. Koniec
zakresu sprawdza dla `munmap` `kern_munmap`; `mprotect` przycina go do mapy jak FreeBSD.

## Runda 3: umiejscowienie przez kernel i kolejność sprawdzeń MAP_ANON

### Umiejscowienie z MAP_ALIGNED_SUPER (MEASURED przed poprawką, READ)

- `sce_vm.c` przepuszczał `MAP_ALIGNED_SUPER` bez zmian. Sprawdzenia:
  - `MAP_ALIGNED_SUPER` daje `VMFS_SUPER_SPACE` bez wyrównania. `pmap_align_superpage` nic nie robi
    poniżej 2 MiB (`amd64/pmap.c:10340`), a powyżej wyrównuje według offsetu i koloru obiektu.
  - Podpowiedź `kern_mmap` i zapasowy adres `vm_map_find_min` to
    `round_page(vm_daddr + lim_max(RLIMIT_DATA))`, wyrównane tylko do 4 KiB (`vm_mmap.c:357`,
    `:1658`). Dla procesu Sony `vm_daddr` jest 0, bo `imgact_sce` go nie ustawia.
  - `vm_map_find_locked` stosuje jawne wyrównanie (`VMFS_ALIGNED_SPACE(n)`, przez
    `vm_map_alignspace`) po każdym wyszukaniu, także z tamtymi podpowiedziami
    (`vm_map.c:2269`).
- Pomiar: dwa mapowania `MAP_SHARED|MAP_ANON|MAP_ALIGNED_SUPER` po 0x1000 (RW i R), przy
  `ulimit -d 4100`, trafiły pod 0x…63000 i 0x…67000, czyli do jednej strony 16 KiB.
- **Poprawka (tylko ścieżka Sony):** `MAP_ALIGNED_SUPER` staje się `MAP_ALIGNED(21)` od 2 MiB
  wzwyż (adres wyrównany do 2 MiB jest wyrównany do 16 KiB; superstrony anonimowe z offsetem 0
  zostają) i `MAP_ALIGNED(14)` poniżej. Każde umiejscowienie wybrane przez kernel ma więc jawne
  wyrównanie co najmniej 16 KiB. Plikowe mapowanie ≥ 2 MiB z offsetem niewyrównanym do 2 MiB traci
  przystawanie adresu do offsetu modulo 2 MiB (koszt: brak superstron dla takiego pliku).
  *Natywne:* `sys_mmap` bez zmian.
- Po poprawce: 0x…ac000 i 0x…b0000, osobne strony 16 KiB (MEASURED).

### MAP_STACK|MAP_ANON z offsetem

- FreeBSD odrzuca jawne `MAP_ANON` z fd ≠ −1 albo offsetem ≠ 0, zanim spojrzy na MAP_STACK
  (`vm_mmap.c:240`). Adapter z rundy 2 zerował offset dla MAP_STACK wcześniej, więc
  `mmap(MAP_STACK|MAP_ANON, offset 0x4000)` się udawało (MEASURED).
- Poprawka: to samo sprawdzenie, w tej samej kolejności, przed obsługą MAP_STACK. Po poprawce
  `EINVAL`, mapa bez zmian (MEASURED).

### Test

`boundaries` sprawdza też:

- `AT_USRSTACKBASE` musi istnieć i być wyrównany do 16 KiB; brak oblewa, a nie pomija;
- stos po przyroście ma dokładnie oczekiwany rozmiar (szczyt − 0x30000);
- dwa mapowania SUPER;
- MAP_STACK|MAP_ANON z offsetem.

`boundaries_native` wymaga szczytu stosu i dokładnie 200 KiB.

## Runda 4: stały stos główny procesu Sony (punkty 4 i 5 przeglądu, wdrożone)

### Dwie wady, które usuwa

- **Guard 4 KiB przy końcu rezerwacji.** `vm_map_growstack` ogranicza przyrost do wolnego miejsca
  w rezerwacji minus guard `stack_guard_page` (`vm_map.c:4787`, `:4827`). Przy `maxssiz` 512 MiB
  i limicie co najmniej tak dużym stos mógł dojść do podstawy rezerwacji B + 4 KiB, a wtedy
  `munmap(B + 4K, 4K)` rozszerzone do strony 16 KiB obejmowało guard. Przyrost `sgrowsiz`
  niebędący wielokrotnością 16 KiB psuł wyrównanie wcześniej.
- **Trwałe zaokrąglenie przez `sv_fixlimit` (runda 2).** `kern_proc_setrlimit` przepuszcza nowy
  limit przez `sv_fixlimit` przed zapisem (`kern_resource.c:750`), więc zapisany twardy limit był
  zaokrąglany i dziedziczony, także po natywnym `exec`; także przez przekazywany sysctl 202
  (luka op-s98.11).

### Fakty (MEASURED)

- PS4 11.00, `m2_s07_stack` (`tests/experiments/m2_s07_stack.expected`,
  [s07-stack.md](s07-stack.md)), proces systemowy SceSpZeroConf, nie gra:
  - `kern.usrstack` = 0x7eeffc000;
  - stos główny: **jeden wpis 2 MiB RW**, 0x7eedfc000–0x7eeffc000, flagi 0 (bez oznaczenia
    wzrostu), tuż pod `usrstack`;
  - pod nim 16 KiB bez praw, nad nim 16 KiB r-x (typ 5: strona współdzielona albo sigcode);
  - `RLIMIT_STACK` cur = max = 2 MiB;
  - stosy wątków mają ten sam kształt (2 MiB, niektóre 128 i 64 KiB, pod każdym 16 KiB bez praw);
    wszystkie 81 granic to wielokrotności 16 KiB.
- PS4, `pthread_attr_get_np` wątku głównego: 2 MiB (orbsdk doc-8); zgodne z mapą.

### Implementacja (`imgact_sce.c`, `sce_fixed_stack`)

Po udanym `exec_map_stack()`, w procesie Sony:

1. `vm_map_remove` rezerwacji FreeBSD `[vm_maxsaddr, vm_stacktop)` (stos rosnący w dół i stack gap
   z guardem 4 KiB);
2. `vm_map_fixed` guardu `[szczyt − 2 MiB − 16 KiB, szczyt − 2 MiB)` z `MAP_CREATE_GUARD`;
3. `vm_map_fixed` zwykłego mapowania anonimowego `[szczyt − 2 MiB, szczyt)` z ochroną, którą
   nadałby `exec_map_stack` (`imgp->stack_prot` albo `sv_stackprot`; od rundy 5 RW); `vm_map_insert`
   rezerwuje swap dla całego zakresu, więc stos jest „w całości zarezerwowany”;
4. `vm_maxsaddr = szczyt − 2 MiB`, `vm_ssize = btoc(2 MiB)`.

Warunek: `vm_stacktop == sv_usrstack`, wyrównany do 16 KiB; inaczej `ENOEXEC`. Proces Sony nie
dostaje `MAP_ASLR_STACK`. `sv_fixlimit` z rundy 2 usunięty (runda 5 wprowadza inny, przypinający
limit; niżej). Runda 5 zmienia też kroki 2–3: `vm_map_insert` pod blokadą zamiast `vm_map_fixed`,
z limitami i `racct` (niżej).

### Każda interakcja z `exec_map_stack` i resztą FreeBSD (READ, `kern_exec.c`, `vm_map.c`)

- `exec_map_stack` dalej robi wszystko poza stosem: rozmiar rezerwacji (`maxssiz`, bez zmiany
  `RLIMIT_STACK`, bo `imgp->stack_sz` = 0), mapuje stronę współdzieloną (bez ASLR pod
  `sv_shared_page_base`), ustawia `vm_stacktop`, `vm_shp_base`, `vm_maxsaddr`, `vm_ssize`. My
  podmieniamy tylko mapowanie stosu i dwa pola.
- `p_sysent` jest już Sony przed `exec_map_stack` (runda 1), więc adresy pochodzą z `orbis_sysvec`.
- `exec_copyout_strings` (napisy, `ps_strings`, auxv) pisze później pod `vm_stacktop`, już do
  nowego mapowania (MEASURED: `AT_USRSTACKBASE`, `AT_TIMEKEEP`, testy auxv w `pages` i reszta
  `run.py` przechodzą).
- `AT_USRSTACKBASE` = `round_page(vm_stacktop)`, `kern.usrstack` = `round_page(vm_stacktop)`: bez
  zmian.
- `vm_map_growstack` nie dotyczy już stosu Sony: wpis nie ma `MAP_ENTRY_GROWS_DOWN`, a pod nim leży
  guard. Fault pod stosem trafia w guard (SIGSEGV), nie w przyrost.
- `racct` (`RACCT_STACK`) i `ki_ssize`: `vm_ssize` = 2 MiB po `exec`. Po `fork` `vmspace_fork`
  liczy `vm_ssize` dziecka tylko z wpisów `GROWS_DOWN` (`vm_map.c:4369`), więc dziecko Sony ma
  `vm_ssize` 0. To tylko księgowanie (`ki_ssize`, `RACCT_STACK`); układ dziecka jest ten sam.
- `kern.proc.vmmap`/`procstat -v` pokazują stos jako zwykły wpis `sw` i guard `gd`.
- `exec_free_abi_mappings`, `vm_shp_base` i strona współdzielona: bez zmian.

### Zewnętrzny `setrlimit(RLIMIT_STACK)`

Runda 4 opisywała to jako „to samo co natywnie”. To było błędne (przegląd rundy 4, MEASURED niżej):
natywny stos ma rezerwację `maxssiz`, w której nic innego nie może leżeć, a stały stos Sony jej nie
ma. Poprawka w rundzie 5, niżej.

### Koszty i różnice

- Pamięć: 2 MiB zarezerwowanej przestrzeni anonimowej na proces, strony przychodzą leniwie (wcześniej
  128 KiB plus 512 MiB samej przestrzeni adresowej).
- Program, który na stosie głównym potrzebuje więcej niż 2 MiB, dostaje SIGSEGV na guardzie, jak na
  PS4.
- `RLIMIT_STACK` nie ogranicza ani nie zmienia stosu Sony (MEASURED: 200 KiB i 8 MiB, ten sam
  układ); od rundy 6 proces Sony widzi go jako min(limit, 2 MiB) w krokach 16 KiB.
- *Natywne:* kod działa tylko w `imgact_sce`. `exec_map_stack`, `vm_map_growstack`,
  `stack_guard_page`, `maxssiz` i `sgrowsiz` są nietknięte. `boundaries_native` dalej widzi przyrost
  do limitu (200 KiB) i natywny MAP_STACK.

### Otwarte różnice układu

- **Szczyt stosu:** PS4 `kern.usrstack` 0x7eeffc000, u nas 0x7fffffffc000. Zostawiamy nasz adres
  stosu i strony współdzielonej; układ przestrzeni adresowej procesu Sony to osobne pytanie.
- **Ochrona stosu:** zamknięte w rundzie 5 (RW jak na PS4).
- Pomiar PS4 pochodzi z procesu systemowego; gra (aplikacja S54, op-5ry.55) może się różnić.

### Alternatywy (odrzucone przed decyzją)

| Wariant | Pkt 4 (guard 4 KiB) | Pkt 5 (limit) | Tylko Sony | Powód odrzucenia |
|---|---|---|---|---|
| przyrost + `sv_fixlimit` (runda 2) | nie | nie (trwałe zaokrąglenie) | tak | przegląd |
| `P2_STKGAP_DISABLE` dla procesu Sony | tak | nie | **nie**: kasowane w `do_execve` (`kern_exec.c:922`, po imgact z `:768`); przeżywa tylko `P2_STKGAP_DISABLE_EXEC`, które przechodzi na natywny `exec` dziecka | też brak guardu |
| globalny `stack_guard_page = 4` | tak | nie | **nie** | zakaz właściciela |
| własna obsługa przyrostu (hak w `vm`, ADR-011) | tak | tak | tak | nowy hak w `vm` dla jednego przypadku; ADR-010 |
| **stały stos 2 MiB + guard 16 KiB** | tak | tak | tak | wybrany, zgodny z PS4 |

## Runda 5: limity, wstawianie wyłączne, `setrlimit` z zewnątrz, stos RW

### Limity i `racct` stałego stosu

- Przed: `vm_map_fixed` nie sprawdza `RLIMIT_AS` (`RLIMIT_VMEM`) ani `RACCT_VMEM`/`RACCT_STACK`, a
  ustawienie `vm_ssize` nie obciąża `RACCT_STACK`. MEASURED (stan rundy 4):
  `sh -c 'ulimit -v 1024 && exec ./syscalls'` uruchomił obraz z 2 MiB stosu przy limicie 1 MiB.
- Teraz `sce_fixed_stack` pod blokadą mapy:
  1. usuwa rezerwację (`vm_map_delete`);
  2. woła `kern_mmap_racct_check(td, map, 2 MiB)`: `RLIMIT_VMEM` względem `map->size` oraz
     `RACCT_VMEM` (i `RACCT_MEMLOCK` przy `MAP_WIREFUTURE`), jak `vm_mmap`;
  3. przy `racct_enable` obciąża `RACCT_STACK` 2 MiB; przy odmowie cofa `RACCT_VMEM` do
     `map->size`;
  4. wstawia guard i stos przez `vm_map_insert`;
  5. przy błędzie usuwa wstawiony guard i cofa obie opłaty.

  Guard nie wlicza się do `map->size` (`MAP_ENTRY_GUARD`, `vm_map.c:1830`).
- Błąd kończy `exec` (przestrzeń adresowa jest już zniszczona, więc proces ginie). `imgact_sce`
  wypisuje `imgact_sce: the main stack cannot be mapped (error N)`. MEASURED po poprawce: przy
  `ulimit -v 1024` komunikat z błędem 12 i „Abort trap”; przy `ulimit -v 65536` obraz działa; system
  działa dalej.

### Wstawianie wyłączne

`vm_map_fixed` bez `MAP_CHECK_EXCL` najpierw usuwa to, co leży w zakresie. Przy `kern.maxssiz`
mniejszym niż 2 MiB + 16 KiB nowy stos sięga poza usuniętą rezerwację i mógłby skasować segment
obrazu. `vm_map_insert` pod blokadą odmawia przy nakładaniu (`KERN_NO_SPACE`), więc kolizja kończy
`exec` błędem `ENOMEM`. `maxssiz` to tunable z loadera; testu w VM nie ma (nie zmieniamy go w
obrazie).

### `setrlimit(RLIMIT_STACK)` z zewnątrz

- Problem (READ, `kern_resource.c:768`–`:795`): przy zmianie bieżącego limitu
  `kern_proc_setrlimit` wywołuje `vm_map_protect` na `[round_page(vm_stacktop) − limit, …)`.
  `vm_map_protect` przechodzi po wpisach przez dziury. Natywnie zakres leży w rezerwacji stosu, w
  której nic innego nie leży. Stały stos Sony rezerwacji nie ma, więc zakres może objąć niezwiązane
  mapowania, a stos podzielić na granicy 4 KiB.
- MEASURED (stan rundy 4): `spin` uruchomiony przy `ulimit -s 8192`, natywny pomocnik
  `rlimit_native` ustawia mu 200 KiB przez `kern.proc.rlimit`. Stos 0x7fffffdfc000–0x7fffffffc000
  rozpadł się na `---` 0x7fffffdfc000–0x7ffffffca000 i `rwx` 0x7ffffffca000–0x7fffffffc000:
  podział na granicy 4 KiB i odebrane prawa dolnej części stosu.
- Runda 5: przypięty limit. `sv_fixlimit` Orbis podawał `RLIMIT_STACK` jako 2 MiB/2 MiB, więc
  gałąź z `vm_map_protect` nigdy się nie wykonywała. **Odrzucone w rundzie 6**, bo pozwalało
  podnieść twardy limit bez uprawnień (niżej).

### Runda 6: monotoniczny widok limitu zamiast przypięcia

- **Obejście uprawnień w rundzie 5 (MEASURED).** `kern_proc_setrlimit` sprawdza uprawnienia dla
  *żądania* względem zapisanego twardego limitu (`kern_resource.c:694`), a dopiero potem woła
  `sv_fixlimit` i zapisuje wynik (`:750`). Przypięcie zamieniało każde żądanie na 2 MiB/2 MiB.
  Pomiar na kernelu rundy 5, proces `nobody`, odziedziczony twardy limit 200 KiB:
  - żądanie 64 KiB przeszło i zapisało 2 MiB/2 MiB;
  - następne żądanie 2 MiB przeszło (`raise-setrl-errno=0`).

  Twardy limit wzrósł z 200 KiB do 2 MiB, a dzieci dziedziczyłyby ten wyższy limit.
- **Poprawka (`orbis_sysvec.c`, `orbis_fixlimit`):** każde z `rlim_cur` i `rlim_max` to
  min(wartość, 2 MiB) zaokrąglone w dół do 16 KiB (wartość ujemna i `RLIM_INFINITY` dają 2 MiB).
  - Funkcja jest monotoniczna i nigdy nie podnosi wartości: v(x) ≤ x, a x ≤ y ⇒ v(x) ≤ v(y),
    więc `cur ≤ max` zostaje zachowane.
  - Zapisana wartość to v(żądanie) ≤ żądanie, a żądanie przeszło sprawdzenie uprawnień.
    Nieuprzywilejowany proces nie zapisze więc nic ponad to, czego mógł zażądać: twardy limit może
    tylko maleć.
  - Wartości ≥ 2 MiB czyta się jako 2 MiB, jak na PS4.
- **Co robi wtedy gałąź ochrony `kern_proc_setrlimit`:** porównuje stary i nowy limit widziane przez
  v. Oba są wielokrotnościami 16 KiB nie większymi niż 2 MiB, więc zakres
  `[szczyt − większy, szczyt − mniejszy)` leży w stałym stosie i jest wyrównany do 16 KiB:
  - obniżenie limitu odbiera prawa części stosu pod nowym limitem;
  - podniesienie przywraca RW (`sv_stackprot`).

  To semantyka FreeBSD dla obniżenia limitu i uznaję ją za akceptowalną: proces sam (albo jego
  właściciel) ogranicza sobie stos, a zmiana nie dotyka żadnego innego mapowania i nie łamie
  niezmiennika 16 KiB. Stos przy `exec` zostaje stały, 2 MiB niezależnie od limitu (na PS4 limit to
  zawsze 2 MiB). Odziedziczony limit poniżej 2 MiB nie odbiera więc praw przy `exec`, tylko widok
  limitu jest mniejszy, dopóki ktoś limitu nie zmieni. Rozważyłem dopasowanie rozmiaru stosu do
  limitu przy `exec`, ale odrzuciłem: zmieniłoby układ względem PS4 bez potrzeby.
- **Co jest zapisywane i dziedziczone:**
  - zapis zachodzi tylko przy jawnym ustawieniu limitu procesowi Sony i jest nie wyższy niż
    żądanie (2 MiB dla żądań ≥ 2 MiB, 16 KiB w dół dla mniejszych);
  - limit odziedziczony, którego nikt nie ustawia, zostaje bez zmian;
  - dzieci (dziś ich nie ma: fork Orbis daje `ENOSYS`) dziedziczyłyby zapisaną wartość, która nigdy
    nie jest wyższa od żądania, a więc i od twardego limitu settera.
- **AT_USRSTACKLIM:** natywny zapis auxv bierze surowy `pl_rlimit[RLIMIT_STACK].rlim_cur`
  (`imgact_elf.c:1551`). `orbis_copyout_auxargs` po natywnym zapisie przepisuje ten wpis na wartość
  widzianą przez v. MEASURED: przed poprawką 0x32000 (200 KiB) i 0x800000 (8 MiB); po poprawce
  0x30000 i 0x200000.
- MEASURED po poprawce:

  | Przypadek | Wynik |
  |---|---|
  | root, `spin` z 8 MiB, ustawienie 200 KiB | odczyt 192 KiB; mapa: tylko `[szczyt − 2 MiB, szczyt − 192 KiB)` ma `---`, reszta stosu `rw-`, guard i inne wpisy bez zmian |
  | `nobody`, twardy 200 KiB: żądanie 8 MiB | `EPERM`, odczyt 192 KiB |
  | `nobody`, po tym obniżenie do 64 KiB | odczyt 64 KiB |
  | `nobody`, po tym podniesienie do 2 MiB | `EPERM`, odczyt dalej 64 KiB |

### Stos RW

- `orbis_sysvec.sv_stackprot` = `VM_PROT_READ | VM_PROT_WRITE`. Stos jest RW jak na PS4 (`p=3`),
  a `AT_STACKPROT` za tym idzie (`imgact_sce` nie ustawia `stack_prot`). MEASURED: `spin`
  `AT_STACKPROT` z EXECUTABLE na NONEXECUTABLE, stos `rw-`.
- Nic nie potrzebuje stosu wykonywalnego: trampoliny sygnałów są w stronie współdzielonej
  (`sv_sigcode` w vdso, `SV_DSO_SIG`), a obrazy testowe nie wykonują kodu ze stosu (`run.py`
  przechodzi w całości).
- *Natywne:* `sv_stackprot` natywnych sysvec bez zmian.

### `vm_ssize` po fork

`vmspace_fork` liczy `vm_ssize` dziecka tylko z wpisów `GROWS_DOWN` (`vm_map.c:4369`), więc
dziecko Sony miałoby 0. Dziś to uśpione (fork Orbis daje `ENOSYS`); wpisane do op-s98.9. Poprawka
nie jest trywialna (sysentvec nie ma haka po `vmspace_fork`).

### Test

- `boundaries` porównuje w migawkach także `kve_flags` i `kve_type` (typ niezwiązanych mapowań;
  części nazwanego mapowania bez typu, bo obcięcie nietkniętego wpisu anonimowego daje mu obiekt
  i typ zmienia się z NONE na SWAP).
- Guard pod stosem musi mieć `KVME_TYPE_GUARD` (wpis z `MAP_CREATE_GUARD`, a nie zwykłe
  `PROT_NONE`).
- Stos `rw-`. Sonda zmiany ochrony górnej strony stosu zmienia ją na `rwx` i z powrotem: `R`
  odebrałoby zapis ramkom samego testu, argv i auxv, które leżą w tej stronie.
- `run.py`:
  - ustawienia `ulimit` łączy `&&`;
  - nowe sprawdzenia: `kern.proc.rlimit` na działającym `spin` (mapa bez zmian, odczyt 2 MiB) i
    `ulimit -v 1024` / `65536`.

## Co zostaje

- Gdyby procesy Sony dostały kiedyś ASLR, `exec_map_stack` losuje stos i stronę współdzieloną z
  granulacją 4 KiB, a `sce_fixed_stack` odmówi (`vm_stacktop != sv_usrstack`). Trzeba będzie
  wtedy wyrównać i tamte adresy.
- Strony współdzielonej nie da się usunąć `munmap` adresu z jej strony 16 KiB: rozszerzony zakres
  kończy się na 0x800000000000, ponad `sv_maxuser` (0x7ffffffff000), więc `kern_munmap` daje
  `EINVAL` (MEASURED: „munmap past the top of user space”). `mprotect` tego zakresu jest
  przycinany i zmienia tylko stronę współdzieloną, jak na PS4 (`s07-more.md`).
- Limit stosu ustawiony procesowi Sony zapisuje się jako min(żądanie, 2 MiB) zaokrąglone w dół do
  16 KiB, nigdy wyżej niż żądanie; obniżenie odbiera prawa części stałego stosu (runda 6, wyżej).
- `kern.maxssiz` < 2 MiB + 16 KiB: kolizja kończy `exec` błędem, bez testu w VM.
- `vm_ssize` dziecka po fork (op-s98.9).
- Otwarta różnica układu względem PS4: szczyt stosu (0x7eeffc000 kontra 0x7fffffffc000).

## Dla rozdziału 05 (koordynator)

Proponowane zdania (przyjęte w rozdziale 05 z dwiema poprawkami review rundy 6: „monotoniczne” dotyczy znormalizowanych limitów, a „nigdy inne mapowanie” znaczy „tylko pierwotny przedział stosu”; `MAP_FIXED` procesu może tam podmienić stronę):

- Żadne dwa mapowania procesu Sony nie dzielą strony 16 KiB, bo tylko wtedy rozszerzanie
  `munmap`/`mprotect` w `sce_vm.c` jest bezpieczne.
- Strona współdzielona leży na granicy 16 KiB (`orbis_sysvec.c`), stos główny to stałe 2 MiB RW z
  guardem 16 KiB bez przyrostu, a `RLIMIT_STACK` czyta się jako min(limit, 2 MiB) w krokach 16 KiB
  (`imgact_sce.c`, `orbis_sysvec.c`; na PS4 2 MiB), MAP_STACK jest zwykłym mapowaniem
  anonimowym, a każde umiejscowienie wybrane przez kernel ma wyrównanie co najmniej 16 KiB.
- Zakres spoza mapy: `munmap` daje `EINVAL`, a `mprotect` przycina, jak FreeBSD i PS4.

Przypadki dla konsoli (przycięcie `mprotect` ponad szczyt, MAP_STACK, RLIMIT_STACK) są w notatce
beadu op-5ry.56.
