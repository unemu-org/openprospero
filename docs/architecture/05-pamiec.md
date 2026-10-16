# 05 — Pamięć

## Cel

Proces Sony widzi model pamięci Sony: strony 16 KiB, direct memory jako pulę fizyczną, którą proces
sam mapuje, flexible memory z limitem, JIT przez pamięć współdzieloną z dwoma widokami i wspólną
przestrzeń adresową CPU/GPU. Pod spodem jest zwykły `vm` FreeBSD; model Sony to polityka i
księgowość nałożona na jego obiekty, a nie drugi podsystem pamięci.

## Decyzje

- **Direct memory to obiekt `vm` z fizycznie ciągłymi stronami** (`OBJT_PHYS` albo podobny), z
  własną księgowością przydziałów. Rozmiar puli zgodny z konsolą:
  `sceKernelGetDirectMemorySize` zwraca 0x120000000 (orbsdk doc-8). Granulacja 16 KiB; wyrównanie
  2 MiB to tylko konwencja SDK (orbsdk `abi/orbis_abi.h`).
- **Flexible memory to zwykła pamięć anonimowa z limitem.** Limit jest semantyką obserwowalną
  (około 417 MiB zmierzone przez orbsdk; unemups4 używa 448 MiB, więc wartość wymaga potwierdzenia).
- **Strona 16 KiB jest kontraktem personality, nie zmianą `PAGE_SIZE` (S07 (`op-5ry.11`)).**
  Kernel zostaje przy 4 KiB, a `vm` ma wszystko, czego trzeba (`MAP_ALIGNED`, `kern_mmap`,
  `kern_munmap`, `kern_mprotect`). Adaptery 477, 73 i 74 stosują reguły FreeBSD przy stronie
  16 KiB: zakresy rozszerzają się do pełnych stron 16 KiB, miejsca wybierane przez kernel są
  wyrównane do 16 KiB (`MAP_ALIGNED(14)`), a `EINVAL` jest tylko dla niewyrównanego `MAP_FIXED` i
  długości 0. Zgadza się to z pomiarem orbsdk: `mprotect` na fragmencie strony zmienia całą stronę
  16 KiB i nie zwraca błędu. `hw.pagesize` = 16384 przez adapter `__sysctl` (202), bo `getpagesize`
  to kod libkernel czytający ten sysctl; `AT_PAGESZ` = 16384 i `AT_PAGESIZES` zaczynające się od
  16384 w auxv. Kod: `sys/compat/sce/sce_vm.c`, około 125 linii.
- **Bity `mmap` Sony** (flagi 0x80, 0x100, 0x2000, 0x200000, 0x400000; ochrona 0x10 i 0x20;
  mapowanie anonimowe bez `MAP_SHARED` i `MAP_PRIVATE`) należą do kontraktu pamięci flexible i
  direct (S02). Adapter je **tłumaczy**, a nie przepuszcza: 0x2000 to u Sony `MAP_SYSTEM`, a we
  FreeBSD `MAP_GUARD`. Do czasu S02 nieznane bity dają wpis w logu i `EINVAL`; mapowanie anonimowe
  bez obu flag jest traktowane jak `MAP_PRIVATE`.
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
