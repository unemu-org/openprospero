# 05 — Pamięć

## Cel

Proces Sony widzi model pamięci Sony: strony 16 KiB, direct memory jako pulę fizyczną, którą proces
sam mapuje, flexible memory z limitem, JIT przez pamięć współdzieloną z dwoma widokami i wspólną
przestrzeń adresową CPU/GPU. Pod spodem jest zwykły `vm` FreeBSD; model Sony to polityka i
księgowość nałożona na jego obiekty, a nie drugi podsystem pamięci.

## Decyzje

- **Direct memory to urządzenia `/dev/dmem0..2`, nie rodzina syscalli** (S02 (`op-5ry.6`), odczyt
  libkernel 11.00, prototyp na gałęzi `spike/s02`). libkernel przy pierwszym użyciu woła 586 (wybór
  kontenera), otwiera trzy urządzenia i czyta rozmiar puli ioctlem 0x4008800a; jeśli coś zawiedzie,
  proces kończy się. Przydział, zwolnienie, typ, dostępny rozmiar i zapytanie to ioctl na `/dev/dmem`
  (tabela w `docs/research/s02-direct-memory.md`); mapowanie to `mmap` (477) na deskryptorze
  urządzenia z offsetem w puli jako „adresem fizycznym” i `MAP_SHARED | MAP_ALIGNED`. Walidację
  (wyrównanie 16 KiB, dozwolone bity, kod 0x80020016) robi już userspace.
- **Pula nie wymaga fizycznie ciągłych stron:** jeden obiekt `OBJT_PHYS` na typ pamięci (typ wyznacza
  tryb cache), księgowość przydziałów co 16 KiB, adres „fizyczny” to offset w puli. Rozmiar puli jak na
  konsoli: 0x120000000 (orbsdk doc-8); wyrównanie 2 MiB to tylko konwencja SDK. Bez haka w `vm` (S02).
- **Flexible memory to zwykła pamięć anonimowa z limitem.** `MapFlexibleMemory` to anonimowy `mmap`
  bez `MAP_SHARED` i `MAP_PRIVATE`, a zwolnienie to `madvise(MADV_FREE)`, nie `munmap`. Budżet Sony
  czyta z sysctl `vm.budgets.mlock_total`/`mlock_avail`. Wartość: 448 MiB (założenie z unemups4,
  zgodne z pomiarem orbsdk: 439 MiB wolnego na starcie); pomiar na konsoli: eksperyment `s02_budget`.
- **Strona 16 KiB jest kontraktem personality, nie zmianą `PAGE_SIZE` (S07 (`op-5ry.11`)).**
  Kernel zostaje przy 4 KiB, a `vm` ma wszystko, czego trzeba (`MAP_ALIGNED`, `kern_mmap`,
  `kern_munmap`, `kern_mprotect`). Adaptery 477, 73 i 74 stosują reguły FreeBSD przy stronie
  16 KiB: zakresy rozszerzają się do pełnych stron 16 KiB, miejsca wybierane przez kernel są
  wyrównane do 16 KiB (`MAP_ALIGNED(14)`), a `EINVAL` jest tylko dla niewyrównanego `MAP_FIXED` i
  długości 0. Zgadza się to z pomiarem orbsdk: `mprotect` na fragmencie strony zmienia całą stronę
  16 KiB i nie zwraca błędu. `hw.pagesize` = 16384 przez adapter `__sysctl` (202), bo `getpagesize`
  to kod libkernel czytający ten sysctl; `AT_PAGESZ` = 16384 i `AT_PAGESIZES` zaczynające się od
  16384 w auxv. Kod: `sys/compat/sce/sce_vm.c`, około 125 linii.
- **Żadne dwa mapowania procesu Sony nie dzielą strony 16 KiB** (op-s98.14,
  `docs/research/s07-16k-boundaries.md`), bo tylko wtedy rozszerzanie `munmap`/`mprotect` jest
  bezpieczne. Wszystko tylko dla procesów Sony, układ natywny bez zmian:
  - shared page leży na granicy 16 KiB (`orbis_sysvec.c`), a `imgact_sce` ustawia `p_sysent` przed
    `exec_map_stack`;
  - stos główny to stałe 2 MiB RW z 16-KiB guardem, bez przyrostu, jak na PS4 (pomiar
    `m2_s07_stack`: jeden wpis 2 MiB, guard 16 KiB, `RLIMIT_STACK` 2 MiB); mapowanie sprawdza
    `RLIMIT_AS` i racct i nie nadpisuje innych wpisów;
  - `RLIMIT_STACK` procesu Sony czyta się jako min(limit, 2 MiB) w krokach 16 KiB (nigdy nie rośnie,
    więc bez obejścia uprawnień), także w `AT_USRSTACKLIM`; obniżenie limitu zmienia ochronę tylko w
    obrębie pierwotnego przedziału stosu, w krokach 16 KiB;
  - `MAP_STACK` to zwykłe mapowanie anonimowe (strażnika stawia libkernel), a każde umiejscowienie
    wybrane przez kernel, także `MAP_ALIGNED_SUPER`, ma co najmniej 16 KiB;
  - zakres poza mapą: `munmap` daje `EINVAL`, `mprotect` przycina, jak FreeBSD i PS4 (pomiar
    `m2_s07_mprotect_top`).
  Otwarte: szczyt stosu na PS4 to 0x7eeffc000, u nas 0x7fffffffc000 (układ przestrzeni adresowej).
- **Bity `mmap` Sony adapter 477 tłumaczy** (S02): ochrona 0x10/0x20 (GPU) jest zapisywana dla
  eksportu `MAP`; 0x80 z `MAP_FIXED` to `MAP_EXCL`; 0x100 to rezerwacja zakresu, czyli `MAP_GUARD`;
  0x2000 (`MAP_SYSTEM`) nie liczy się do budżetu gry; 0x200000 i 0x400000 nie zmieniają mapowania;
  mapowanie anonimowe bez obu flag to `MAP_PRIVATE`. Uwaga: 0x2000 u Sony to `MAP_SYSTEM`, a we FreeBSD
  ta wartość to `MAP_GUARD`, więc bitów nie wolno przepuszczać bez tłumaczenia.
  Stan (op-gf6.14, `docs/research/m3-mmap-bits.md`): adapter 477 ma jawną tabelę bitów; nieznany bit
  daje `EINVAL` z wpisem w logu. `MAP_SYSTEM` daje zwykłą pamięć anonimową, na razie bez licznika
  budżetu (budżet i direct memory: `op-gf6.7`). Atrybuty GPU i `MAP_SYSTEM` są przechowywane obok
  mapowania i czyszczone przy `munmap`, `exec` i po nieudanym `MAP_FIXED` (stan sprawdzany z mapy
  `vm`). `MAP_GUARD` sprawdza wartości wejściowe przed zaokrągleniem do 16 KiB. Skutek bitów 0x200000
  i 0x400000 to założenie.
  588 (`mname`, op-gf6.15, `docs/research/m3-mname.md`) zapisuje nazwę zakresu w tych samych
  metadanych mapowania. Zakres rozszerza się do granic 16 KiB, musi być w całości zmapowany, a nazwa
  ma do 32 bajtów z kończącym zerem; te reguły to założenia, ale obejmują wszystkie stałe nazwy
  z libkernel i libc 11.00 (najdłuższa ma 31 bajtów). Nazwy nic jeszcze nie odczytuje (572 nie jest
  zaimplementowane).
- **Direct memory, krok 1 (op-gf6.7, `docs/research/m3-dmem-design.md`, `sce_dmem.c`):** tylko dla
  procesów Sony. Pula na proces z trzema urządzeniami `/dev/dmem0..2` (0: 768 MiB, pomiar dla tego
  profilu; 1 i 2 otwierają się, ale są puste), 586(-1) daje pulę 0. Każda pula i typ pamięci ma jeden
  leniwie tworzony `vm_object` `OBJT_PHYS`; „adres fizyczny” zwracany aplikacji to przesunięcie
  w puli (założenie, przeliczane w jednym miejscu). ioctl: rozmiar, przydział (cofany w całości,
  gdy `copyout` wyniku zawiedzie), zwolnienie (najpierw odpina wszystkie mapowania, potem usuwa
  strony), wolna pamięć; nieznany ioctl daje `ENOTTY`. Mapowanie idzie przez adapter 477 i
  `d_mmap_single`, a metadane w tych samych przedziałach co op-gf6.14/.15. Proces natywny jest
  odrzucany przy `open`, `ioctl` i `mmap`. W tablicy Orbis dochodzą 5 (`open`), 54 (`ioctl`
  przez adapter) i 586. Bez budżetu flexible memory, 572 i fork (kolejne kroki projektu).
- **Typy pamięci (garlic/onion, WB/WC) i flaga GPU-visible** są atrybutami mapowania. Pomiar mesa-ps4
  używa ochrony `0x33` (CPU_RW | GPU_RW) i typu WB_ONION. W kernelu to atrybuty `pmap` (cache mode)
  plus bit „GPU-visible” w danych personality, eksportowany do runtime GPU (rozdział 09).
- **JIT:** `sceKernelJitCreateSharedMemory` (syscall 533) i `JitCreateAlias` (534) tworzą jeden
  obiekt `vm` z dwoma mapowaniami: zapis i wykonanie. orbsdk zmierzył, że mapowanie direct memory od
  razu jako RX daje `EACCES`, a działa RW, potem `mprotect` na RWX.
- **Syscalle pamięci zmierzone na 11.00:** `mmap` 477, `mtypeprotect` 379, `virtual_query` 572,
  `virtual_query_all` 674, `is_stack` 547, `enable_dmem_aliasing` 643, pule pamięci 654/655/657/673,
  statystyki tablic stron 671. Rodzina `sceKernel*DirectMemory` nie trafiła na zmierzonej ścieżce w
  żaden własny syscall; prawdopodobnie to ioctl na urządzeniu (S02 (`op-5ry.6`)).
- **Wspólna przestrzeń CPU/GPU.** GPU używa tych samych adresów wirtualnych co proces (mesa-ps4
  zgłasza RADV okno adresów równe arenie direct memory). Kernel eksportuje runtime GPU mapowania
  VA → strona fizyczna dla stron GPU-visible.

## Elementy

| Element | Miejsce |
|---|---|
| `sce_dmem.c`: pula, przydziały, mapowania direct memory | `sys/compat/sce` |
| `sce_vm.c`: 16 KiB, flexible budget, typy pamięci, JIT | `sys/compat/sce` |
| Eksport mapowań GPU | `sys/compat/orbis/gc` (rozdział 09) |

## Interfejsy

- Syscalle i ioctl z tabeli wyżej, z semantyką błędów zgodną z konsolą.
- Do runtime GPU: strumień zdarzeń „zmapowano / odmapowano / zmieniono atrybuty” dla stron
  GPU-visible danego procesu (rozdział 09).

## Czego nie robimy

- Nie zmieniamy globalnego `PAGE_SIZE` kernela.
- Nie piszemy własnego alokatora fizycznego obok `vm_page`.
- Nie emulujemy fizycznych adresów konsoli; adres „fizyczny” direct memory jest offsetem w puli.

## Niewiadome

- Mechanizm direct memory i jego ioctl: S02 (`op-5ry.6`).
- Strona 16 KiB: S07 (`op-5ry.11`).
- Spójność CPU/GPU w runtime: S10 (`op-5ry.14`).

## Źródła

- orbsdk `abi/orbis_abi.h`, `runtime/liborbis/src/orbis_jit.c`, `.backlog/docs` doc-8, doc-25.
- mesa-ps4 `src/amd/common/ac_orbis_drm.c` (arena, ochrona 0x33, WB_ONION).
- ps4-abi `measured/libkernel.json`; unemups4 `crates/libs/src/libkernel/mman.rs`.
