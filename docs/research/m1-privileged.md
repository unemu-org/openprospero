# M1: polityka wywołań uprzywilejowanych dla procesów Sony (`op-5xv.8`) — projekt

Stan: **zaakceptowany i zaimplementowany** (decyzje, wyniki konsoli i implementacja w punkcie 7). Oznaczenia: **MEASURED** (zmierzone),
**READ** (przeczytane w źródle), **ASSUMED** (założone). Dane: orbdata `f35563c` (tylko odczyt przez
git), FreeBSD `03d26200a599`, OpenProspero `main` przy `2f7d0d8`. Zakres: tylko polityka wywołań
uprzywilejowanych; `fork`/`vfork`/`rfork` z `p_emuldata` to `op-s98.9`.

## 1. Lista numerów (MEASURED: rekordy, `syscalls.master` FreeBSD pod pinem, orbdata)

„Osiąga” oznacza:

- **libkernel:** stub w `kernel.json` albo eksport, który wykonuje numer (`core.json`);
- **inne biblioteki:** import eksportu libkernel w `kernel.json` jednej z 22 zmierzonych bibliotek
  albo 391 obrazów (`measured/ps4/images`), szukany po NID (`external/ps4libdoc/known-names.json`)
  w całym `measured/ps4` poza katalogami libkernel.

### Lista z rozdziału 03

| Grupa | nr | Rekord (klasa, status) | Wpis FreeBSD | Kto osiąga w orbdata |
|---|---|---|---|---|
| kld | 304 `kldload`, 305 `kldunload`, 306 `kldfind`, 307 `kldnext`, 308 `kldstat`, 309 `kldfirstmod`, 337 `kldsym` | `freebsd`, `missing` | `STD` | tylko eksport libkernel o tej samej nazwie i stub w `libkernel_devtoollog`. **Żadna inna biblioteka ani obraz nie importuje tych eksportów** |
| kld | 444 `kldunloadf` | `freebsd`, `missing` | `STD` | tylko nieeksportowane stuby (`libkernel` 0x1670, `libkernel_devtoollog`) |
| mount | 21 `mount`, 22 `unmount`, 378 `nmount` | `freebsd`, `missing` | `STD` | jw.: eksport o tej samej nazwie, devtoollog; brak importów |
| reboot | 55 `reboot` | `freebsd`, `missing` | `STD` | eksporty libkernel `reboot` i `sceKernelReboot` (oraz `2wKjID0iGVM`). `sceKernelReboot` nie jest importowany przez żaden obraz (występuje tylko w `libkernel_web`, wariancie libkernel) |
| swap | 85 `swapon` | `freebsd`, `missing` | `STD` | eksport `swapon`, devtoollog; brak importów |
| swap | `swapoff` (424 `COMPAT13`, 582 `STD`) | **brak rekordu** (S06 go nie klasyfikuje) | | nikt |
| chroot | 61 `chroot` | `freebsd`, `missing` | `STD` | eksport `chroot`, devtoollog; brak importów |
| ktrace | 45 `ktrace` | `freebsd`, `missing` | `STD` | eksport `ktrace`, devtoollog; brak importów |

### Inne wywołania uprzywilejowane

| nr | Rekord | Kto osiąga w orbdata | Uwagi |
|---|---|---|---|
| 390 `kenv` | `freebsd`, `missing` | eksport `kenv`; brak importów | zapis i reset wymagają uprawnień (READ) |
| 50 `setlogin` | `freebsd`, `missing` | eksport `setlogin`; brak importów | `PRIV_PROC_SETLOGIN` |
| 26 `ptrace` | `freebsd`, `missing` | eksport `ptrace`; brak importów | debugowanie innego procesu |
| 122 `settimeofday` | `freebsd`, `missing` | **`libSceRtc` importuje `sceKernelSettimeofday` (2 wywołania)** | `PRIV_SETTIMEOFDAY` |
| 233 `clock_settime` | `freebsd`, `missing` | **`libSceRtc` importuje `clock_settime` (2), `libSceSystemService` importuje `sceKernelNotifySystemSuspendStart` (1), który osiąga 233** | `PRIV_CLOCK_SETTIME` |
| 140 `adjtime` | `freebsd`, `missing` | tylko nieeksportowane stuby | `PRIV_ADJTIME` |
| 23, 126, 127, 182, 183 (`setuid` i rodzina) | `freebsd`, `missing` | `libSceLibcInternal` importuje `seteuid`/`setegid`; `libkernel_web` resztę | dane uwierzytelniające; procesy Sony biegną dziś jako root |
| 329 `sched_setscheduler` | `freebsd`, `missing` | `libSceLibcInternal` | priorytety czasu rzeczywistego wymagają uprawnień |
| 203/204/324/325 (`mlock`…) | `freebsd`, `missing` | `libSceFont*`, `libSceAvcap`, `libScePsm` i inne (`sceKernelMlock`) | uprawnienie tylko ponad `RLIMIT_MEMLOCK` |
| `jail*` (338, 436, 506–508), `acct` (51), `quotactl` (148), `ntp_adjtime` (176), `mknod` (14, 498) | brak rekordu | nikt (14 i 498: tylko nieeksportowane stuby devtoollog) | zostają `UNIMPL` |
| 559 | `sony` `set_vm_container` | `sceKernelSetVmContainer` | we FreeBSD to `mknodat`, ale numer jest Sony; poza polityką |

### Wywołania żywe dziś, przez które proces Sony ma uprawnienia (luka G-P1)

- **202 `__sysctl` (adapter, `partial`):** wszystko poza `hw.pagesize` idzie do `sys___sysctl`
  FreeBSD (READ `sce_vm.c:166–190`). Zapis do sysctl bez `CTLFLAG_ANYBODY` wymaga
  `PRIV_SYSCTL_WRITE` (READ `kern_sysctl.c:2388–2400`).
  - MEASURED: proces Orbis ma to uprawnienie. `events.c` zapisuje `debug.sce_event_post`
    (`CTLFLAG_WR`, bez `ANYBODY`) i sprawdzenie przechodzi w każdym `check.sh`, bo testy biegną
    jako root.
  - Proces Sony może więc dziś zapisać dowolny sysctl.
- **165 `sysarch` (`freebsd`, `implemented`):** obejmuje `I386_SET_IOPERM`, które wymaga tylko
  `PRIV_IO` (READ `sys_machdep.c:471`). Root w procesie Sony dostaje dostęp do portów I/O.
  (`dynlib/main.c` używa tylko `AMD64_SET_FSBASE`.)

## 2. Mechanizm: co zwraca wywołanie wstrzymane i gdzie żyje polityka

### Co zwraca PS4

**Brak faktów.** MEASURED: nie ma przebiegu sprzętowego ani wyniku w orbdata `hardware/`, w
`ps4-abi-console-run/hardware` ani w `orbsdk` (`abi/`, `docs/`), który wołałby którekolwiek z tych
wywołań. Nazwy pojawiają się tylko w listach eksportów i deklaracjach. Nie wiemy, czy PS4 zwraca
`EPERM`, `ENOSYS`, czy coś innego.

**Propozycja:** wywołania wstrzymane zostają `UNIMPL`, czyli `ENOSYS`, linia
`orbis: pid … unknown syscall N` i sonda `orbis:::nosys`.

- To jest stan dzisiejszy (wszystkie są `missing`) i zasada rozdziału 03 („reszta zwraca `ENOSYS`
  z wpisem diagnostycznym”).
- Wartość z konsoli zmienia to tylko wtedy, gdy pomiar pokaże inną. Eksperyment konsolowy
  (później, z właścicielem) woła każdy numer z argumentami, które niczego nie zmieniają:
  - `kldstat(-1, NULL)`, `kldfind("")`;
  - `unmount("", 0)`, `nmount(NULL, 0, 0)`;
  - `chroot("")`, `ktrace("", 0, 0, 0)`, `swapon("")`;
  - **bez** `reboot`, bo nie ma dla niego argumentu bez skutków.
- Wynik zapisze, czy proces gry dostaje `ENOSYS`, `EPERM` czy błąd argumentu.

### Gdzie żyje polityka

- **(A) Tablica i kontrakt (propozycja na M1).**
  - Wywołanie wstrzymane nie ma wpisu żywego, więc w kernelu nie ma żadnego mechanizmu: numer
    trafia do `orbis_nosys`.
  - Kontrakt zapisuje decyzję (punkt 3), a `check` nie pozwala jej obejść.
  - Zero ruchomych części w czasie działania.
- **(B) priv(9) przez MAC dla luki G-P1.** Hak `mpo_priv_check` w module personality: proces z
  `p_sysent == sce_exec_sysvec` nie dostaje uprawnień spoza listy dozwolonych.
  - READ: `options MAC` jest w GENERIC (linia 87), a `priv_check_cred` woła `mac_priv_check`
    (`kern_priv.c:104`).
  - Jedno miejsce pokrywa wszystkie drogi do uprawnień: zapisy sysctl, `sysarch IOPERM` i każde
    przyszłe wywołanie żywe (ioctl, `setuid` gdy ożyje, `mlock` ponad limit).
  - Hak dostaje `cred`, nie proces; rozpoznanie przez `curthread->td_proc->p_sysent` jest
    przybliżeniem (uprawnienia sprawdza zwykle bieżący wątek; ASSUMED dla wszystkich ścieżek).
    Alternatywa to etykieta MAC na `ucred` nadawana przy `exec`.
- **(C) Więzienie (`jail`) przy `exec`.** Odrzucam.
  - Zmienia więcej, niż polityka wymaga: hostname, widoczność montowań i sysctl, sieć, devfs.
  - Nie pokrywa listy: `chroot` i `ktrace` są w więzieniu dozwolone (READ
    `prison_priv_check`).
  - To więcej ruchomych części niż (A) i (B) razem (ADR-010).
- **(D) Adaptery dla 202 i 165:** 202 odrzuca zapis poza listą dozwolonych, a 165 przepuszcza
  tylko operacje `FSBASE`/`GSBASE`/`TLSBASE`/`XFPUSTATE`/`PKRU`. Mniej kodu niż (B), ale każde
  przyszłe wywołanie żywe trzeba przejrzeć osobno.

**Rekomendacja:**

- (A) teraz, dla listy z rozdziału 03 i `kenv`, `setlogin`, `ptrace`.
- Dla G-P1 decyzja między (B) a (D) (D3 niżej). Wolę (B): jeden hak FreeBSD zamiast przeglądu
  każdego wywołania, zgodnie z ADR-010.
- G-P1 to zmiana kernela, więc bez zgody jej nie robię.

## 3. Jak kontrakt zapisuje politykę

- **Nowe pole rekordu** `withheld = "<powód w jednej linii>"`. Wymagania:
  - tylko klasa `freebsd`;
  - statusy żywe (`partial`, `implemented`) są błędem nazwanym (`withheld`), tak jak żywy rekord
    na sondzie `ENOSYS`;
  - powód jest wymagany (jedna linia, bez znaków sterujących, jak `override_reason`).
- **Generator:** wyjście bez zmian. Wpis zostaje `UNIMPL`, więc `syscalls.master` i `orbis_*.c/h`
  są bajt w bajt jak dziś (do zmierzenia przy implementacji).
- **Raport:** nowa suma „wstrzymane (polityka)” z listą numerów.
- **Rekordy z `withheld`:** 304–309, 337, 444, 21, 22, 378, 55, 85, 61, 45, 390, 50 i 26.
  - Razem 18 numerów. Powody: „moduły kernela” (kld*), „montowanie” (mount),
    „restart systemu” (55), „swap” (85), „zmiana korzenia” (61), „śledzenie kernela” (45),
    „środowisko kernela” (390), „login sesji” (50), „debugowanie innych procesów” (26).
  - Czy zostawić 26 `ptrace` w tej grupie: D2.
- **Bez `withheld`, decyzja osobno (D4):** 122, 233 i 140 (ustawianie czasu), bo `libSceRtc` i
  `libSceSystemService` je osiągają.
- **Sonda 304:** zostaje sondą `ENOSYS` w `parallel_orbis.c`. `withheld` i sonda niezależnie
  zabraniają ożywienia, co jest spójne.

## 4. Testy w gościu (bez skutków ubocznych)

- **Obraz `tests/orbis/images/privileged.c`:** dla każdego z 18 numerów wywołanie z argumentami
  bez skutków (jak w eksperymencie konsolowym; dla 55 zero argumentów). Wywołanie nigdy nie
  dochodzi do kodu FreeBSD, bo numer jest `UNIMPL`, więc `reboot` też jest tu bezpieczny.
  - Sprawdzenie na grupę: „kld*: 304–309, 337, 444 fail ENOSYS” i analogicznie; proces przeżywa.
  - `run.py` sprawdza po pidzie obrazu linię `unknown syscall N` w `dmesg` dla każdego numeru.
    `ppsratecheck` 10/s: obraz woła 18 numerów, więc potrzebny jest krótki odstęp między grupami
    albo limit dziennika podniesiony w teście (do decyzji przy implementacji; bez `sleep` jako
    synchronizacji).
- **G-P1 (po decyzji D3):**
  - zapis `kern.hostname` przez 202 (przywrócony od razu) ma dać `EPERM`, a odczyt działa;
  - `sysarch(I386_SET_IOPERM)` ma dać `EPERM`;
  - natywny proces (z `op-5xv.4`) robi to samo i dostaje sukces;
  - `debug.sce_event_post` (test `events.c`) trzeba wtedy oznaczyć `CTLFLAG_ANYBODY` albo dodać do
    listy dozwolonych.
- **Kotwice:** rekordy `withheld` nie są żywe, więc nie potrzebują kotwic. Sprawdzenia z
  `privileged.c` są dowodem polityki, a nie rekordów.

## 5. Założenie rozdziału 03 wobec faktów

- **Potwierdzone (MEASURED)** dla `kld*`, `mount`/`unmount`/`nmount`, `reboot`, `swapon`, `chroot`
  i `ktrace`: żadna z 22 bibliotek ani żaden z 391 obrazów w orbdata nie importuje ich eksportów.
  Osiągają je tylko eksporty libkernel o tej samej nazwie (cienkie opakowania) i
  `libkernel_devtoollog`. Wstrzymanie ich nie odbiera nic, czego biblioteki Sony używają.
- **Rozszerzone:** `kenv`, `setlogin` i `ptrace` mają ten sam kształt (tylko eksport o tej samej
  nazwie).
- **Zmienione:**
  - Ustawianie czasu (122, 233, 140) nie może być wstrzymane w ciemno, bo `libSceRtc` i
    `libSceSystemService` je wołają. To decyzja D4.
  - Rozdział 03 nie mówi o uprawnieniach osiągalnych przez wywołania już żywe (202 i 165, G-P1),
    a to dziś realna droga do uprawnień root dla procesu Sony.

## 6. Decyzje

- **D1:** mechanizm (A), czyli pole `withheld` w kontrakcie, `UNIMPL` w tablicy i odmowa w
  `check`, dla 18 numerów.
- **D2:** czy 26 `ptrace` wstrzymać (debugowanie innych procesów), czy zostawić `missing` bez
  polityki do czasu potrzeby (np. debugger Sony).
- **D3:** G-P1 przez hak MAC `mpo_priv_check` w personality (B), przez adaptery 202 i 165 (D), czy
  odłożyć do M2. To zmiana kernela.
- **D4:** ustawianie czasu: zostawić `missing` (`ENOSYS`, `libSceRtc` dostanie błąd), oznaczyć
  `withheld` mimo importów, czy zaplanować adapter (np. `EPERM` jak na PS4, gdy pomiar to pokaże).
- **D5:** eksperyment konsolowy z punktu 2 jako wpis w `tests/experiments/` teraz (do uruchomienia
  z właścicielem), czy później.

## 7. Decyzje, wynik konsoli i implementacja

### Decyzje

- **D1:** mechanizm (A). Pole `withheld` (jednolinijkowy powód, tylko klasa `freebsd`); żywy
  status z `withheld` to błąd nazwany `withheld`. Wyjście generatora bez zmian, raport z sumą.
- **D2:** 26 `ptrace` wstrzymane. Lista ma 18 numerów: 304–309, 337, 444, 21, 22, 378, 55, 85,
  61, 45, 390, 50 i 26.
- **D3:** G-P1 naprawione adapterami (D), nie hakiem MAC.
  - Powody: adaptery są wąskie i łatwe do przejrzenia, nie wymagają założenia o `cred` i
    `curthread`, a personality już ma adaptery.
  - **Hak `mac_priv_check` staje się kandydatem, gdy pojawi się trzecie żywe wywołanie z drogą do
    uprawnień.**
- **D4:** ustawianie czasu (122, 233, 140) zostaje `missing` (`ENOSYS`), bez `withheld`. Rozstrzyga
  konsola.
- **D5:** eksperyment `tests/experiments/m1_privileged.c` napisany i uruchomiony.

- **Amendment 2026-10-21 (owner decision, replaces D3; `op-gf6.24`,
  [m3-sony-jail.md](m3-sony-jail.md)):** G-P1 and every later live path to a privilege are closed by
  a FreeBSD jail, not by adapters (D3 as decided) and not by a MAC hook (the abandoned `op-gf6.23`,
  branch `m3/mac-priv`). `imgact_sce` refuses to exec a Sony image in prison0 (`EPERM`), so every Sony
  process is jailed; the jail `sony` (`tools/build/jail.conf`) denies what `prison_priv_check` denies,
  hides prison0 processes and allows sysctl writes only for `CTLFLAG_PRISON`/`CTLFLAG_ANYBODY` OIDs.
  This closes the 202 write gap (`op-s98.11`) with the probes `sysctl-write` and `sysctl-hostname` as
  evidence. The 165 adapter stays as the operation contract; `debug.sce_event_post` became
  `CTLFLAG_PRISON` (the hook acts on the caller only). The "third live call" trigger for a
  `mac_priv_check` hook above no longer applies. Follow-up, not done here: inside the jail most of
  the 18 `withheld` numbers are denied by the jail itself, so D1/D2 could shrink to kld*, chroot and
  ktrace (plus a decision on setlogin and ptrace); m3-sony-jail.md §9.

### Wynik konsoli (MEASURED, PS4 11.00, 2026-10-19, `tests/experiments/m1_privileged.expected`)

**Zastrzeżenie:** GoldHEN uruchamia payload w demonie systemowym (`ScePartyDaemon`), któremu sam
podnosi uprawnienia (`docs/research/console-2026-10-19.md`). Odpowiedzi `EPERM` i sukces opisują
więc ten podniesiony proces, a nie zwykłą grę.

| Wywołanie | PS4 | Odczyt |
|---|---|---|
| `kldstat(-1)`, `kldfind("")`, `kldnext(0)` | `ENOSYS` (78) | **Kernel PS4 sam odpowiada na kld* `ENOSYS`, nawet procesowi z podniesionymi uprawnieniami. Zgodne z `UNIMPL` z D1** |
| `mount("","")` | `ENOENT` | wywołanie istnieje; kolejność inna niż FreeBSD 15 (`EINVAL`) |
| `nmount(NULL,0)` | `EINVAL` | istnieje (kontrola `iovcnt`) |
| `unmount("")` | `EINVAL` | istnieje; kontrola uprawnień przeszła (proces podniesiony) |
| `swapon("")` | `EPERM` | odmowa uprawnień nawet w procesie podniesionym |
| `chroot("")` | `EPERM` | odmowa; FreeBSD 15 dałby `ENOENT` (wyszukiwanie przed uprawnieniem), więc PS4 sprawdza uprawnienie wcześniej albo blokuje `chroot` osobno |
| `ktrace("",SET,0)` | `EINVAL` | istnieje (brak facility) |
| `kenv(GET,missing)` | `ENOENT` | istnieje, odczyt działa |
| `setlogin(long)` | `EINVAL` | kontrola uprawnień przeszła, nazwa odrzucona |
| `ptrace(READ_D,99999)` | `EPERM` | odmowa przed wyszukaniem pid (FreeBSD: `ESRCH`) |
| `settimeofday(NULL,NULL)` | 0 | uprawnienie do ustawiania czasu jest (proces podniesiony) |
| `clock_settime(MONOTONIC)` | `EINVAL` | uprawnienie przeszło albo id zegara sprawdzane pierwsze |
| `adjtime(NULL,&old)` | 0 | odczyt działa |

- **Wnioski:**
  - kld* to `ENOSYS` także na PS4, co potwierdza wstrzymanie wprost.
  - Pozostałe wstrzymane wywołania istnieją w kernelu PS4, a część odmawia nawet procesowi
    podniesionemu (`swapon`, `chroot`, `ptrace`).
  - Co dostaje zwykła gra, nie jest zmierzone. `ENOSYS` w OpenProspero zostaje decyzją D1.
  - Ustawianie czasu działa w procesie podniesionym. Dla gry pomiar dalej otwarty (D4).

### Co zrobiono

- **Kontrakt:**
  - `withheld` na 18 rekordach (powody: moduły kernela, montowanie, restart, swap, zmiana korzenia,
    śledzenie kernela, środowisko kernela, login sesji, debugowanie innych procesów);
  - `check_records` odrzuca żywy status (`withheld: syscall N: withheld from Sony processes …`),
    inną klasę niż `freebsd` i pusty albo wielolinijkowy powód;
  - raport: „withheld from Sony processes (policy, op-5xv.8): 18 (…)”.
  - MEASURED: z samymi polami `withheld` (165 w pamięci jak na `main`) wygenerowany
    `syscalls.master` jest bajt w bajt taki jak na `main`; wpisy zostają `UNIMPL`.
- **202 `__sysctl` (`kernel/sys/compat/sce/sce_priv.c`, `sce_vm.c`):**
  - odczyty bez zmian;
  - żądanie z nową wartością przechodzi tylko dla drzewa meta `CTL_SYSCTL` (`name2oid` i inne
    zapytania, które biorą wejście jako nową wartość i niczego nie zmieniają) oraz dla OID z listy
    `sce_sysctl_writable`;
  - reszta: `EPERM` i linia `sce: … unsupported sysctl: write to …`.
  - Lista ma jeden wpis: `debug.sce_event_post`, punkt zaczepienia testów. Innego OID nie
    potrzebuje żaden żywy rekord: orbdata nie ma faktów o zapisach sysctl, a jedyny zapis w
    testach to `events.c` (MEASURED).
  - Nazwy z listy tłumaczy na OID kernelowe `sysctl.name2oid` (`kernel_sysctl`), bez wewnętrznego
    API sysctl.
- **165 `sysarch`:** rekord zmieniony z `freebsd` na `adapter` (`overrides_freebsd`, prototyp
  `int orbis_sysarch(int op, _In_z_ char *parms);`); S06 klasyfikuje go jako `freebsd`, ale
  polityka ogranicza operacje.
  - **Wybór:** przechodzą tylko `AMD64_GET_FSBASE` (128) i `AMD64_SET_FSBASE` (129).
    - MEASURED w orbdata: jedyną stałą operacji przekazywaną do 165 jest 0x81 (`AMD64_SET_FSBASE`,
      przez `amd64_set_fsbase` w libkernel);
    - żaden obraz nie importuje `sysarch` ani `amd64_set_fsbase`;
    - nasze testy używają tylko `AMD64_SET_FSBASE` (`dynlib/main.c`); odczyt to para tylko do
      odczytu.
  - `GSBASE`, `TLSBASE`, `XFPUSTATE` i `PKRU` nie są osiągane, więc dają `EINVAL`.
  - `I386_SET_IOPERM` daje `EPERM`; każda inna operacja `EINVAL`, jak nieznana we FreeBSD
    (zgodne z `s06_edge`: `sysarch(999)` `EINVAL`).
  - Kotwica 165: „sysarch(AMD64_SET_FSBASE)” w `dynlib/main.c`.
- **Testy w gościu (`tests/orbis/images/privileged.c`, `run.py`):**
  - 4 sprawdzenia grup wstrzymanych (`ENOSYS`; `reboot` jest bezpieczny, bo numer to `UNIMPL`);
  - `name2oid` i odczyt `kern.hostname` działają, zapis daje `EPERM`, a nazwa się nie zmienia;
  - `sysarch(I386_SET_IOPERM)` daje `EPERM`, `AMD64_GET_FSBASE` działa, operacja 999 daje
    `EINVAL`;
  - w `run.py` powłoka FreeBSD ustawia hostname (sukces), potem przywraca poprzedni
    (`restored=yes`);
  - `events.c` (zapis `debug.sce_event_post`) dalej przechodzi.
- **Znalezisko w trakcie (MEASURED):** pierwsza wersja odrzucała też zapis `events.c`.
  `kernel_sysctl()` podaje długość wyniku przez `retval`, a nie przez `oldlenp` (READ
  `kern_sysctl.c`), więc porównanie długości OID zawsze się nie zgadzało. Sprawdzenie
  `events.c` to wykryło. Poprawione: długość z `retval`.

### Bramki (MEASURED)

- `unittest -W error`: OK (nowy test `Withheld`).
- `contracts.py check`: ok.
- Wyjście bajt w bajt dla rekordów `withheld`: jak wyżej.
- Pełny `tools/check.sh` (po rebase na `main` z `a7849e1`): PASS w 326 s, `run.py` 65/65, w tym
  `privileged image: every check passes` i sprawdzenie hostname; kotwice 5 żywych rekordów.


## Przegląd, runda 1, i decyzja właściciela (2026-10-19)

- Review odrzuciło filtr zapisu 202: **TOCTOU**. Adapter kopiował nazwę OID z pamięci procesu i
  sprawdzał tę kopię, a potem wołał `sys___sysctl`, który kopiuje nazwę drugi raz
  (`kern_sysctl.c:2445–2455` przy przypięciu). Drugi wątek mógł podmienić nazwę między kopiami.
- Poprawka (jedna kopia nazwy przekazana do `userland_sysctl`) nie powstała: agent został dwa razy
  zatrzymany przez klasyfikator bezpieczeństwa i zgodnie z zasadą nie próbował dalej. Test wyścigu
  też odpadł.
- **Decyzja właściciela:** scalić bez filtra 202. Wchodzą: 165 `sysarch` (tylko FSBASE, IOPERM
  `EPERM`) i 18 rekordów `withheld`. 202 zostaje jak przed zadaniem: proces Sony może zapisać
  dowolny sysctl. Luka jest w `op-s98.11`, do zamknięcia przed M3.
- Test `privileged.c` nie sprawdza już 202; `run.py` nie ustawia hostname.
