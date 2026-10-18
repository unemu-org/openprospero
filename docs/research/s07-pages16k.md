# S07: strona 16 KiB na FreeBSD amd64

Spike `op-5ry.11`. Data: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @
`03d26200a599`, gałąź `spike/s07` od `2f5036d`.

Oznaczenia:

- **MEASURED**: konsola albo dane zmierzone.
- **READ**: deasemblacja libkernel 11.00 albo źródła.
- **ASSUMED**: wniosek.

Adresy dotyczą `libkernel.sprx` 11.00. Odczyt deasemblacji zrobił lokalnie agent badawczy; nie
ma tu kodu ani bajtów Sony.

## Wynik w skrócie

**16 KiB tylko w `sys/compat`: tak.** Nie trzeba haka w `vm` ani nowej łatki w drzewie FreeBSD.

- `PAGE_SIZE` kernela zostaje 4 KiB. Personality stosuje w syscallach te same reguły, które
  FreeBSD stosuje przy swojej stronie, tylko ze stroną 16 KiB (`kernel/sys/compat/sce/sce_vm.c`,
  125 linii kodu).
- Wszystko, czego to wymaga, `vm` FreeBSD już ma: `MAP_ALIGNED(n)` dla wyrównanego przydziału
  adresu, `VMFS_ALIGNED_SPACE` dla loadera, `kern_mmap`/`kern_munmap`/`kern_mprotect` z dowolnym
  zakresem wyrównanym do 4 KiB. Własny aktywator obrazu (`imgact_sce`) i własny zapis auxv dają
  `AT_PAGESZ`.
- **Przesłanka spika jest nieaktualna.** `sv_pagesize` nie istnieje w `stable/15`. Strony nie
  ustawia się per ABI w `sysentvec`; ustawia się ją w miejscach, przez które proces ją widzi.
- **Kod Sony bierze rozmiar strony z sysctl `hw.pagesize`** (READ: `getpagesize` w libkernel;
  ścieżka przez auxv wygląda na martwą). Konsola wypisała 16384 (MEASURED, klog
  orbis-porting-kit). Personality odpowiada 16384 przez adapter syscalla 202.
- **Wrappery libkernel nie wyrównują niczego dla kernela.** `mmap`, `munmap`, `mprotect` i
  `mtypeprotect` przechodzą bez zmian (READ). Dlatego to kernel (u nas personality) musi stosować
  reguły 16 KiB.
- `mprotect` na fragmencie strony 16 KiB **rozszerza zakres do całej strony i nie zwraca błędu**:
  orbsdk doc-8 zmierzył zapis na +8K, który dostał fault po `mprotect(+4K…+8K)` (MEASURED). To
  reguła FreeBSD przy stronie 16 KiB, a nie `EINVAL`. Prototyp robi to samo. Robocze założenie
  koordynatora („EINVAL dla munmap/mprotect na połowie strony”) jest więc sprzeczne z pomiarem:
  `EINVAL` daje tylko `MAP_FIXED` z adresem niewyrównanym do 16 KiB (reguła FreeBSD).

## 1. Jak stable/15 obsługuje rozmiar strony

Sprawdzone `grep` po `sys/`:

| Miejsce | Zachowanie | Per ABI? |
|---|---|---|
| `sv_pagesize` | **nie ma** w `struct sysentvec` (stable/15) | — |
| `AT_PAGESZ` | `imgact_elf.c:1453` `elf_auxargs->pagesz = PAGE_SIZE`; zapisuje `sv_copyout_auxargs` | tak, przez własny aktywator i auxargs |
| `AT_PAGESIZES` | `kern_exec.c:1844` kopiuje globalne `pagesizes[]` na stos; wskaźnik w auxv | tak, przez nadpisanie tablicy w `sv_copyout_auxargs` |
| `hw.pagesize` | `kern_mib.c:177` `SYSCTL_INT … PAGE_SIZE`, stała globalna | nie; potrzebny adapter `__sysctl` w personality |
| `hw.pagesizes` | `kern_mib.c:258`, globalne (z wariantem 32-bit) | nie (prototyp go nie zmienia) |
| `kern_mmap` | `pageoff` z `pos & PAGE_MASK`; długość zaokrąglana; `MAP_FIXED` z niezgodnym offsetem → `EINVAL`; `MAP_ALIGNED(n)` z `n ≥ PAGE_SHIFT` | adapter liczy to samo dla 16 KiB i woła `kern_mmap` z zakresem wyrównanym do 16 KiB |
| `kern_munmap`, `kern_mprotect` | adres zaokrąglany w dół, koniec w górę do `PAGE_SIZE`; bez `EINVAL` za brak wyrównania | adapter robi to samo dla 16 KiB |
| `imgact_elf` | `maxsalign` i ASLR z `pagesizes[]` | nie dotyczy; obrazy Sony ładuje `imgact_sce`/`sce_dynlib` |

Co per-ABI rozmiar strony daje „za darmo”: nic, bo mechanizmu nie ma. Co daje tylko
personality: wszystko, co proces widzi (auxv, sysctl, wyniki i błędy syscalli pamięci).

Czego personality nie zmienia i co jest niewidoczne:

- Wewnętrzna granulacja 4 KiB: faulty, rozrost stosu, strona współdzielona 4 KiB na górze
  przestrzeni.
- Mapowania tworzone przez kernel poza syscallami personality: stos z `exec_map_stack`, strona
  współdzielona.

Proces nie dostaje do nich adresu, który mógłby zinterpretować inaczej (ASSUMED; zakresy stosu
i strony współdzielonej są wyrównane do 4 KiB, ale proces Sony ich nie unmapuje).

## 2. Czego oczekuje kod Sony

Szczegóły i adresy są w raporcie agenta (podsumowanie niżej).

- **`getpagesize`** (`k+AXqu2-eBc`, 0xfbd0, READ) robi to samo co algorytm FreeBSD:
  1. zwraca zapamiętaną wartość, jeśli jest;
  2. inaczej woła `_elf_aux_info(AT_PAGESZ)`;
  3. inaczej woła **sysctl {6, 7}** (202).

  Wskaźnika auxv, który czyta `_elf_aux_info` (0x8e460), nikt w libkernel nie zapisuje. Ścieżka
  auxv jest więc martwa, a działa sysctl (READ z braku zapisującego; ASSUMED, że nic spoza tekstu
  go nie ustawia).
- `sysconf(_SC_PAGESIZE)` woła `getpagesize`; `_SC_THREAD_STACK_MIN` to stałe 0x4000. Wątki
  odrzucają stos < 16 KiB (READ; MEASURED w orbsdk doc-8).
- rtld w libkernel sam używa masek 0x3fff przy rezerwacji i mapowaniu własnej pamięci (READ).
- **Wrappery bez kontroli:** `mmap`, `munmap`, `mprotect`, `sceKernelMmap/Munmap/Mprotect`,
  `sceKernelMtypeprotect` (READ).
- **Wrappery z kontrolą (odrzucają 0x80020016):** `MapFlexibleMemory`, `MapNamedFlexibleMemory`,
  `ReleaseFlexibleMemory`, `MapDirectMemory`, `ReserveVirtualRange`, `MapSanitizerShadowMemory`.
  Sprawdzają długość, a większość także adres. `MapFlexibleMemory` nie sprawdza adresu.
  `ReserveVirtualRange` przepuszcza długość 0 (READ).
- **Flagi i ochrona Sony w 477** (READ; nazwy w cudzysłowie to konwencja społeczności):
  - 0x80 „NO_OVERWRITE”;
  - 0x100 „VOID” (z fd −1, bez `MAP_ANON`);
  - **0x2000 „SYSTEM” (koliduje z `MAP_GUARD` FreeBSD)**;
  - 0x200000;
  - 0x400000 „NO_COALESCE”;
  - ochrona 0x10 i 0x20 (GPU);
  - `MAP_ALIGNED(≥14)` z `ReserveVirtualRange` i `MapDirectMemory`;
  - `MAP_ANON` bez `SHARED` i bez `PRIVATE` z wrapperów flexible memory.
- **Obrazy Sony** (READ, wszystkie 413 modułów `/system/common/lib` 11.00):
  - każdy `PT_LOAD` (826) i `PT_SCE_RELRO` (413) ma `p_align = 0x4000` oraz `vaddr` i offset
    wyrównane do 16 KiB;
  - żaden segment nie dzieli strony 16 KiB z innym;
  - `p_memsz` prawie nigdy nie jest wielokrotnością 16 KiB, a następny segment zaczyna się
    dokładnie od zaokrąglenia w górę;
  - komunikat „rtld: segment #2 … is not page aligned” (doc-9, MEASURED) wskazuje, że loader
    konsoli wymaga 16 KiB (ASSUMED: kernel).
- **unemups4** (READ): wyrównuje tylko przydział „gdziekolwiek”, unmap robi w 4 KiB, mprotect nic
  nie egzekwuje, `sysconf` zwraca 4096, a auxv jest pusty. Jako wyrocznia dla 16 KiB się nie
  nadaje.

## 3. Prototyp

`kernel/sys/compat/sce/sce_vm.c` (125 linii kodu):

- **477 `orbis_mmap`:**
  - `len == 0` → `EINVAL`;
  - bez `SHARED`/`PRIVATE` → `PRIVATE`;
  - `pageoff = pos & 0x3fff`, długość zaokrąglona do 16 KiB;
  - `MAP_FIXED` z adresem minus `pageoff` niewyrównanym → `EINVAL`;
  - bez `MAP_FIXED` dodaje `MAP_ALIGNED(14)` (chyba że proces poprosił o większe), a podpowiedź
    zaokrągla w górę;
  - wynik + `pageoff`.

  Bity Sony z listy wyżej (w tym 0x2000) są logowane i dają `EINVAL` do S02. Nie są przekazywane
  jako ich znaczenie we FreeBSD.
- **73 `orbis_munmap`, 74 `orbis_mprotect`:** zakres rozszerzony do całych stron 16 KiB, potem
  `kern_munmap`/`kern_mprotect`. `munmap` z długością 0 → `EINVAL` (jak FreeBSD).
- **202 `orbis_sysctl`:** `{CTL_HW, HW_PAGESIZE}` → 16384, reszta przez `sys___sysctl`. Asercja
  sprawdza, że struktury argumentów są te same.
- **auxv:** `imgact_sce` daje `Elf_Auxargs` z `pagesz = 16384`. Personality opakowuje natywny
  `sv_copyout_auxargs` i nadpisuje tablicę `AT_PAGESIZES` na `{16384, 2 MiB, 0}`.
- **Loader S04** (`sce_dynlib.c`): zakres obrazu i ochrona segmentów są liczone w stronach 16 KiB,
  a moduły trafiają pod adres wyrównany do 16 KiB (`VMFS_ALIGNED_SPACE(14)`). Obrazy Sony mają
  `p_align` 0x4000 i nie dzielą stron (wyżej), więc ochrona per segment w stronach 16 KiB jest
  jednoznaczna.

Zmiany w drzewie FreeBSD poza ADR-011: **żadne**.

### Testy (`tests/orbis/run.py`: 32/32, było 28)

`tests/orbis/images/pages.c` (14 sprawdzeń, wszystkie ok):

- auxv `AT_PAGESZ` = 16384, `AT_PAGESIZES[0]` = 16384, sysctl `hw.pagesize` = 16384;
- 8 × mmap bez `MAP_FIXED` daje adresy wyrównane do 16 KiB;
- mmap(0x1000) mapuje całą stronę 16 KiB (bajt 0x3fff można zapisać);
- `MAP_FIXED` na +0x1000 → `EINVAL`;
- munmap 4 KiB w środku strony usuwa całą stronę 16 KiB (`MAP_FIXED|MAP_EXCL` w tym miejscu się
  udaje);
- mprotect 16 bajtów i powrót do RW działają;
- długość 0 → `EINVAL`;
- `MAP_ANON` bez `SHARED`/`PRIVATE` działa;
- flaga 0x2000 → `EINVAL`.

`pages_mprotect.c`: `mprotect(+0x2000, 0x10, R)`, potem zapis na bajt 0 kończy się SIGBUS (kod
wyjścia 138), czyli ochrona objęła całą stronę 16 KiB. Tak samo zachowała się konsola w doc-8.

Eksperymenty konsolowe uruchomione też w VM przez exp-loader:

- `pages16k` daje klog w formacie konsoli (`runs/<data>-pages16k/run.klog`): P1 `value 16384`,
  P2 `low14 0x0` ×8, P3 `rc 22`, P6 `rc 22` ×2, P7 zapis bajtu 0x3fff się udaje;
- `pages16k_unmap` dostaje fault przy odczycie bajtu 0 po munmap(+0x1000, 0x1000), czyli usunięta
  została cała strona.

Wszystkie 28 wcześniejszych sprawdzeń zostaje zielone. Jedna nazwa sondy się zmieniła, bo munmap
jest teraz adapterem: `syscall:orbis:orbis_munmap` (op-bmr.6).

## 4. Interakcja z loaderem S04

- Obrazy Sony mają `p_align` 0x4000 i segmenty wyrównane do 16 KiB (READ, 413 modułów). Loader
  musi: (1) mapować w całych stronach 16 KiB (robi); (2) dawać modułom bazę wyrównaną do 16 KiB
  (robi); (3) odrzucać segment niewyrównany do 16 KiB tak jak konsola. Tego jeszcze nie robi:
  komunikat z doc-9 sugeruje błąd 0x80aa001a przy spawn. To M2 (op-s98.1).
- Ostatnia częściowa strona 16 KiB modułu należy do niego. Nic innego nie może tam trafić; loader
  to zapewnia, rezerwując całe strony.

## 5. Eksperymenty na konsolę (`tests/experiments/`, `.expected` puste)

- `pages16k.c`:
  - P1: sysctl `hw.pagesize`;
  - P2: wyrównanie 8 mmapów;
  - P3: niewyrównany `MAP_FIXED`;
  - P4: munmap połowy strony plus mprotect (słaby test: FreeBSD 15 nie zgłasza błędu mprotect na
    dziurze);
  - P5: mprotect 16 bajtów;
  - P6: długość 0;
  - P7 (ostatni, może zakończyć run): zapis bajtu 0x3fff po mmap(0x1000).

  W VM zgodne z założeniami, a wynik VM jest zapisany w formacie klogu do porównania.
- `pages16k_unmap.c`: munmap(+0x1000, 0x1000), potem odczyt bajtu 0. Fault oznacza 16 KiB
  (zachowanie VM); wartość 0x5a oznaczałaby 4 KiB.
- Dalsze pomiary od agenta (opisane, niezaimplementowane):
  - zrzut auxv z własnego crt (czy kernel daje `AT_PAGESZ`);
  - `MAP_ALIGNED(12/13)` (`EINVAL` oznacza, że wewnętrzny `PAGE_SHIFT` to 14);
  - mmap pliku z offsetem 0x1000;
  - które bity Sony kernel przyjmuje;
  - `ReserveVirtualRange` z długością 0;
  - `MapDirectMemory2` z długością 0x1000;
  - `sceKernelGetPhysPageSize` (677).

## 6. Konflikty z architekturą

1. **Rozdział 05, Decyzje, „Personality wyrównuje adresy i długości mmap/munmap/mprotect do
   16 KiB i zwraca 16384 z getpagesize i sysctl hw.pagesize. Jak dokładnie, ustala S07”.**
   Proponowane zdanie: „Personality stosuje w 477, 73 i 74 reguły FreeBSD z rozmiarem strony
   16 KiB: długości i zakresy rozszerzane do całych stron 16 KiB, przydział adresu wyrównany do
   16 KiB (`MAP_ALIGNED(14)`), `EINVAL` tylko dla niewyrównanego `MAP_FIXED` i długości 0
   (mprotect: MEASURED doc-8). `hw.pagesize` = 16384 przez adapter 202 (z niego czyta
   `getpagesize` libkernel), `AT_PAGESZ` = 16384 w auxv. Bez zmian w `vm`.”
2. **Rozdział 05, „getpagesize”.** `getpagesize` to funkcja libkernel w userspace, a nie syscall.
   Kontraktem jest sysctl `{CTL_HW, HW_PAGESIZE}`.
3. **Bead S07, „sv_pagesize”.** Takie pole nie istnieje w stable/15; trzeba to poprawić w opisie,
   jeśli bead będzie cytowany.
4. **Rozdział 05 i S02.** Bity Sony w 477 (0x80, 0x100, 0x2000, 0x200000, 0x400000; ochrona
   0x10/0x20) i brak `SHARED`/`PRIVATE` należą do kontraktu flexible i direct memory.
   **0x2000 = „MAP_SYSTEM” koliduje z `MAP_GUARD`**, więc adapter musi tłumaczyć bity, a nie je
   przepuszczać. Prototyp odrzuca je z logiem.
5. **Rozdział 04 (loader).** Segment niewyrównany do 16 KiB powinien dawać błąd spawn jak na
   konsoli (0x80aa001a, doc-9), a nie mapowanie.
6. **ADR-011.** Brak nowych haków.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`.

## Czas

Około 1,5 godziny przy limicie 3 dni.
