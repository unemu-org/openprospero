op-s98.17 A: done

# S98.17 A — blokery uruchomienia gospodarza `hello601`

Analiza statyczna z 2026-10-19, gałąź `spike/s98-17-eboot`, kod
`5c2c35e43b1cf74d2a324861d8fe58482615864d`. Celem jest **ten istniejący build**, uruchomiony
z `/data/opexp.cfg` zawierającym `hello601`, i sześć linii z
[`hello601.app.expected`](../../tests/experiments/hello601.app.expected), po podstawieniu
`{commit}`. Dodatkowe notatki `ps4-abi:` i logi inicjalizacji trzeba odfiltrować jak w S54;
porównanie całego strumienia konsoli bajt po bajcie nie jest tym kontraktem.

## Wynik i pierwsze dziesięć przeszkód

Kolejność jest kolejnością odblokowywania startu, nie obietnicą dokładnego miejsca następnego
faultu. Szczegółowy backlog M2/M3 i rozmiary są w p. 6.

1. **Wejście SELF:** `eboot.bin` nie jest ELF-em na offsecie 0. Obecny aktywator go nie rozpozna.
   Najkrótsza próba diagnostyczna B użyje istniejącego `exp_host.oelf`; obsługa oryginalnego
   `eboot.bin` wymaga osobnej granicy odpakowania fake SELF.
2. **Wejście przez libkernel:** exec musi zmapować libkernel i rozpocząć w jego `e_entry`,
   z `AT_ENTRY` aplikacji. Dziś skacze od razu do niezrelokowanego crt aplikacji.
3. **Pełne 599 i wiązanie:** objąć zależności libkernel załadowanego przez exec; rozstrzygnąć
   dziesięć silnych importów libc, których libkernel nie eksportuje. Dziś każdy daje `ENOENT`.
4. **Podstawowe syscalle startowe:** m.in. `getpid`, sygnały, `thr_self`, `rtprio_thread`,
   `open`/`read`/`ioctl` są nadal `missing`. Sam numer i klasyfikacja FreeBSD nie czynią ich żywymi.
5. **Sysctl startu i identyfikacja firmware:** appinfo `{1,14,35,pid}`, `{1,14,41}` oraz
   `kern.sdk_version`; dzisiejszy adapter specjalizuje tylko `hw.pagesize`.
6. **557/558 namedobj:** libc tworzy nazwane muteksy. S05 zatrzymywał się na braku 557.
7. **477 z `MAP_SYSTEM`:** libc potrzebuje sterty systemowej; bit 0x2000 jest dziś odrzucany.
8. **588 mname:** nazywanie mapowań sterty/stosu. Brak był krytyczny w S05.
9. **Direct memory podczas init:** 586, `/dev/dmem0..2`, ioctl rozmiaru/przydziału,
   mapowanie i ochrona z bitami GPU. S05 bez tego kończył się przed `main`.
10. **Crt OpenOrbis i droga do wyniku:** natywne auxv z typem 23 wymusza w statycznym musl
    wywołanie nieżywego dziś `poll(209)` jeszcze przed `main`. Dalej potrzebne są moduły
    init/preload, spójny sandbox, `/app0`, zapisywalne `/data`, I/O konfiguracji i logu oraz
    592/659 → 591 dla stempla firmware. Sam 601 op 7 już wystarcza do zapisu tekstu.

**Nie ma dowodu, że trzeba implementować GPU, cały HTTP/NP ani wszystkie 77 importowanych
funkcji przed tym eksperymentem.** Trzeba związać wszystkie relokacje, ale wiele funkcji nie
jest wywoływanych przez `hello601`. Załadowanie Gnm/VideoOut wynika z zależności libkernel,
nie z renderowania przez gospodarza.

## 0. Co zostało zmierzone, a co pozostaje założeniem

- **MEASURED (statycznie)** oznacza odczyt lokalnego pliku: nagłówki, tabele dynamiczne,
  symbole, relokacje i kod OpenProspero. Nie oznacza nowego uruchomienia na PS4 ani w VM.
- **MEASURED (wcześniejszy przebieg)** ma jawne źródło: S05/VM, konsola z 2026-10-19 albo
  plik `.expected`. S05 uruchamiał **inny, pusty program orbsdk**, nie ten build OpenOrbis.
- **ASSUMED** oznacza przeniesienie tamtego przebiegu na ten tytuł, przypuszczenie o warunku
  wykonywania albo nieustaloną semantykę Sony. Statyczne domknięcie importów nie jest śladem wykonania.

Odczytano rozdziały architektury README, 03, 04, 05 i 14 (14 opisuje Prospero, nie osobny format
PS4), CLAUDE.md, ADR-000/004, S04, S05, sesję konsoli, S54, źródła gospodarza i loadera.
Źródłem statusów jest wyłącznie `contracts/orbis/syscalls.toml` tej rewizji. Fakty orbdata czytano
**wyłącznie** przez `git -C ~/src/orbkit-dev/orbdata show
f35563c2bf5ff4bf8baf0e474a01c445674bab7f:<ścieżka>` — commit z `contracts/orbdata.lock`.
Użyte ścieżki: `measured/ps4/libkernel/{core,kernel,values}.json`.

Nie wykonano `bd`, sieci, kontaktu z konsolą, VM, builda ani `tools/check.sh`. W tym worktree
**nie ma `.beads/issues.jsonl`**. Nie da się więc zweryfikować aktualnych tytułów/statusów
`op-s98`, `.1`, `.2`, `.3` ani `op-gf6.*`. Przypisania niżej są odwołaniami z istniejących
dokumentów, nie wynikiem `bd show`; nie zmieniono stanu zadania w Beads.

Badane artefakty (poza repozytorium):

| Plik w `~/src/orbkit-dev/obj/exp-host` | Rozmiar | SHA-256 |
|---|---:|---|
| `eboot.bin` | 787776 | `072fe9765d84e9df4761a9702c7a56efd5b7567d2475e37d8e0d07af84e39d0e` |
| `exp_host.oelf` | 1141672 | `e2c444955afedd257dfa6ce2ac34205ff86ed63b1a48cffe5fe7225f31b93d96` |

Buildowy `stamp.h` zawiera `e53bd78+op430fce5`; to wartość do podstawienia w `{commit}`, nie
HEAD obecnego worktree. Odczyt `CMakeFiles/exp_host.dir/link.txt` potwierdza statyczne archiwa
libc/C++ i `orbis-compat` oraz SDK `crt1.o`. Tabela gospodarza obejmuje 24 eksperymenty.

## 1. Kontener i obraz wykonywalny

### Fake SELF z zestawu właściciela

MEASURED: `cmake/ps4-openorbis.cmake:ps4_create_eboot` lokalnego zestawu wywołuje SDK
`bin/macos/create-fself-macos`, z wejściem `exp_host`, wyjściami `exp_host.oelf` i `eboot.bin`
oraz PAID `0x3800000000000011`. Źródła **tego binarnego create-fself** nie są dostarczone w
lokalnym SDK ani zestawie. Dostępne i przeczytane są dokumentacja SDK
`docs/MD/OELF Specification/` oraz referencyjny `scripts/make_fself.py`.
Ten skrypt objaśnia układ SELF; zgodność konkretnego pliku sprawdzono niezależnie od niego,
parsując nagłówki i porównując segmenty z `.oelf`. Nie zakładam identyczności implementacji
starego skryptu i użytego narzędzia.

| Offset SELF | Pole i rozmiar | Odczyt tego pliku |
|---|---|---|
| 0x00 | magic u32 | `0x1d3d154f` |
| 0x04–0x07 | version, mode, endian, attributes: po u8 | 0, 1, 1, 0x12 |
| 0x08 | key type u32 | 0x101 |
| 0x0c / 0x0e | header size / metadata size: u16 | 0x400 / 0x3d0 |
| 0x10 | file size u64 | 787776 |
| 0x18 / 0x1a | liczba wpisów / flags: u16 | 8 / 0x22 |
| 0x1c | pole zarezerwowane u32 | 0 |
| 0x20 | 8 wpisów po 0x20: properties, offset, filesz, memsz, po u64 | cztery pary metadata + dane |
| 0x120 | ELF header + 10 program headers | zgodne z pierwszymi 0x270 B `.oelf` |
| 0x390 | extended info: PAID, typ, app version, fw version, digest | PAID jw.; typ 1; wersje 0 |

W `properties` bit 1 oznacza szyfrowanie, bit 3 kompresję, bit 11 dane blokowe, bit 16 digests,
a pole od bitu 20 wskazuje indeks PHDR dla wpisu danych. W tym pliku dane są jawne,
nieskompresowane; signed/digest metadata nie są dowodem autentyczności Sony.

| PHDR wskazany przez wpis danych | Offset danych w SELF | Rozmiar | Relacja z `.oelf` |
|---:|---:|---:|---|
| 0, kod | 0xd10 | 0xa8000 | identyczny cały segment |
| 1, RELRO | 0xa8d70 | 0xc000 | identyczny cały segment |
| 2, dane | 0xb4d90 | 0x750 | identyczny cały segment |
| 9, DYNLIBDATA | 0xb5540 | 0xb000 | identyczny cały segment |

To **nie** jest ELF doklejony jako jeden ciągły plik po stałym prefiksie. Samo odcięcie 0x120
bajtów nie odtworzy offsetów plikowych. Czytnik musi tłumaczyć zakres PHDR/ELF na odpowiedni
wpis SELF, a podnagłówki (procparam, TLS, INTERP, EH_FRAME, DYNAMIC) na zakres w segmencie
nadrzędnym. `PT_DYNAMIC` leży wewnątrz DYNLIBDATA, choć żaden segment pamięci go nie obejmuje.
Nie trzeba odtwarzać section headers ani danych debug; obecny loader ich nie używa.

### ELF po odpakowaniu

MEASURED: ELF64 LE, AMD64, OSABI FreeBSD, `ET_SCE_EXEC_ASLR=0xfe10`, wejście `0x6f168`,
`e_phoff=0x40`, 10 PHDR po 0x38 B. Wszystkie zakresy plikowe mieszczą się w `.oelf`.

| # | PHDR | Offset ELF | VA względem obrazu | filesz / memsz | Prawa / align |
|---:|---|---:|---:|---:|---|
| 0 | PT_LOAD | 0x4000 | 0 | 0xa8000 / 0xa8000 | RX / 0x4000 |
| 1 | PT_SCE_RELRO | 0xac000 | 0xa8000 | 0xc000 / 0xc000 | R / 0x4000 |
| 2 | PT_LOAD | 0xb8000 | 0xb4000 | 0x750 / 0x733f0 | RW / 0x4000 |
| 3 | PT_SCE_PROCPARAM | 0xb8000 | 0xb4000 | 0x50 / 0x50 | R / 8 |
| 4 | PT_DYNAMIC | 0x1169c8 | 0x1169c8 | 0x1e0 / 0x1e0 | RW / 8 |
| 5 | PT_INTERP | 0x738f0 | 0x6f8f0 | 0x15 / 0x15 | R / 1 |
| 6 | PT_INTERP | 0x4000 | 0 | 0x15 / 0x15 | R / 1 |
| 7 | PT_TLS | 0xaf918 | 0xab918 | 0 / 8 | R / 0x20 |
| 8 | PT_GNU_EH_FRAME | 0xa5d50 | 0xa1d50 | 0x516c / 0x516c | R / 4 |
| 9 | PT_SCE_DYNLIBDATA | 0x10bba8 | 0 | 0xb000 / 0 | R / 0x10 |

Oba INTERP zawierają wskazanie `/libexec/ld-elf.so.1`; `imgact_sce`/dynlib ich nie interpretują.
Nie należy uruchamiać natywnego rtld FreeBSD dla tego obrazu. Nagłówki SCE określają inny kontrakt.

Procparam: 0x50 B, magic ORBI, liczba wpisów 3, SDK `0x01000051` (odczyt **tego artefaktu**).
Wskaźniki na libc/mem/fs są na +0x38/+0x40/+0x48, z relokacjami RELATIVE o addendach
`0xab5c8`, `0xab658`, `0xab688`. Po obecnym mapowaniu pod `B=0x400000` będą to
`0x4ab5c8`, `0x4ab658`, `0x4ab688`. Nie są brakujące: zera na dysku są miejscami na relokacje.
Blok libc ma rozmiar 0x90. 598 już zwraca adres/rozmiar PHDR procparam; kernel nie powinien
konwertować go na procparam 0x60 B z procesu GoldHEN ani wpisywać wersji firmware w pole SDK tytułu.

### Co przyjmuje kernel teraz

MEASURED z `imgact_sce.c:imgact_sce` i `sce_dynlib.c:sce_dynlib_load`:

- Aktywator wymaga ELF na offsecie 0, typu `0xfe00` lub `0xfe10` i obecności PROCPARAM;
  PHDR musi się zmieścić w pierwszych 4 KiB. Ten `.oelf` spełnia warunki rozpoznania.
- Loader już mapuje LOAD i SCE_RELRO, zeruje resztę anonimowej rezerwacji, czyta DYNAMIC
  i DYNLIBDATA z pliku, zapisuje procparam/TLS/EH_FRAME i egzekwuje granice oraz strony 16 KiB.
  Układ tego `.oelf` nie wymaga nowego typu PHDR ani rozluźniania wyrównania.
- Dla obrazu z najniższym VA 0 wybiera stałe `B=0x400000`, również dla typu ASLR.
  Wejście tego pliku wyniesie `0x46f168`. Losowanie bazy nie jest warunkiem wydrukowania hello,
  choć nazwa ET_SCE_EXEC_ASLR nie oznacza, że obecna implementacja ASLR już istnieje.
- Exec nie ładuje libkernel, nie relokuje aplikacji i ustawia `entry_addr=obj->entry`;
  `AT_ENTRY` wskazuje aplikację, `AT_BASE` pozostaje 0.

Dokument architektury 04 jawnie ogranicza wejście do odszyfrowanego ELF i wyklucza parser SELF.
Opcje do decyzji M2: odpakować **wyłącznie jawny fake SELF** na granicy narzędzia uruchomieniowego
poza repo albo dodać ograniczony czytnik kontenera do loadera. Druga opcja wymaga zmiany tej
decyzji architektury; nie jest potrzebą odszyfrowywania oryginalnych SELF. Część A niczego tu nie zmienia.

## 2. Importy i domknięcie modułów

### Bezpośrednie importy tytułu

MEASURED z **SCE** tablic, nie z pozostałych sekcji zwykłego ELF:

| Tabela | Wpis |
|---|---|
| DT_NEEDED | `libkernel.prx` |
| DT_SCE_MODULE_INFO | `exp_host`, id 0, wersja 0x0101 |
| DT_SCE_NEEDED_MODULE | `libkernel`, id 1 (`B`), wersja 0x0101 |
| DT_SCE_IMPORT_LIB | `libkernel`, id 1 (`B`), wersja 1 |
| DT_SCE_SYMTAB | 79 wpisów: zerowy, lokalny i **77 nazwanych importów** |
| Wiązanie | 76 GLOBAL, 1 WEAK; wszystkie 77 mają JUMP_SLOT |

Każda nazwa ma postać `NID#B#B`. Jedyny WEAK to
`sceKernelInternalMemoryGetAvailableSize` / `rjEuM0nb8xg` — eksport w lokalnym libkernel istnieje.
Wszystkie 77 importów da się znaleźć w eksporcie właściwej biblioteki tego libkernel.
Tytuł bezpośrednio importuje **0** symboli z pozostałych modułów. Nie ma dynamicznej zależności
od OpenOrbis `libc.prx`, `libSceFios2.prx` ani osobnego libc++; skrypt pakujący może je dołączać,
ale lista plików PKG nie jest listą importów.

| Symbol tytułu (dostawca każdego: libkernel) | NID |
|---|---|
| `sceKernelDebugOutText` | `9JYNqN6jAKI` |
| `raise` | `0t0-MxQNwK4` |
| `write` | `FN4gaPmuFV8` |
| `pthread_mutex_lock` | `7H0iTOciTLo` |
| `pthread_cond_wait` | `Op8TBGY5KHg` |
| `pthread_mutex_unlock` | `2Z+PpY6CaJg` |
| `pthread_cond_broadcast` | `mkx2fVhNMsg` |
| `pthread_once` | `Z4QosVuAsA0` |
| `pthread_getspecific` | `0-KXaS70xy4` |
| `pthread_setspecific` | `WrOLvHU0yQM` |
| `pthread_key_create` | `mqULNdimTn0` |
| `sceKernelGettimeofday` | `ejekcaNQNq0` |
| `sceKernelGetProcessTimeCounter` | `fgxnMeTNUtY` |
| `sceKernelGetProcessTime` | `4J2sUJmuHZQ` |
| `sceKernelGetProcessTimeCounterFrequency` | `BNowx2l588E` |
| `sceKernelUsleep` | `1jfXLRVzisc` |
| `pthread_cond_signal` | `2MOy+rUfuhQ` |
| `pthread_cond_timedwait` | `27bAgiJmOh0` |
| `sceKernelAvailableFlexibleMemorySize` | `aNz11fnnzi4` |
| `sceKernelGetDirectMemorySize` | `pO96TwzOm5E` |
| `sceKernelAvailableDirectMemorySize` | `C0f7TJcbfac` |
| `sceKernelInternalMemoryGetAvailableSize` (WEAK) | `rjEuM0nb8xg` |
| `mmap` | `BPE9s9vQQXo` |
| `munmap` | `UqDGjXA5yUM` |
| `sceKernelAllocateDirectMemory` | `rTXw65xmLIA` |
| `sceKernelMapDirectMemory` | `L-Q3LEjIbgA` |
| `sceKernelMunmap` | `cQke9UuBQOk` |
| `sceKernelReleaseDirectMemory` | `MBuItvba6z8` |
| `madvise` | `Jahsnh4KKkg` |
| `getpid` | `HoLVWNanBBc` |
| `sceKernelGetAppInfo` | `G-MYv5erXaU` |
| `mkdir` | `JGMio+21L4c` |
| `_open` | `6c3rCVE-fTU` |
| `sceKernelUnlink` | `AUXVxWeJU-A` |
| `sceKernelRename` | `52NcYU9+lEo` |
| `sceKernelRmdir` | `naInUjYt3so` |
| `ktimer_create` | `SFjw4+HOVOQ` |
| `ktimer_delete` | `Uyss1eAFtWo` |
| `ktimer_settime` | `ZWNwgNgglzA` |
| `ktimer_gettime` | `mZlElqorITk` |
| `ktimer_getoverrun` | `tj-nUlJCp-8` |
| `pthread_join` | `h9CcP3J0oVM` |
| `_fstat` | `A0O5kF5x4LQ` |
| `sceKernelStat` | `eV9wAD2riIA` |
| `pthread_attr_getstacksize` | `0qOtCR-ZHck` |
| `pthread_attr_init` | `wtkt-teR1so` |
| `scePthreadCreate` | `6UgtwV+0zb4` |
| `pthread_attr_getdetachstate` | `VUT1ZSrHT0I` |
| `pthread_attr_setdetachstate` | `E+tyo3lp5Lw` |
| `pthread_attr_getguardsize` | `JNkVVsVDmOk` |
| `pthread_attr_setguardsize` | `JKyG3SWyA10` |
| `pthread_attr_setstacksize` | `2Q0z6rnBrTE` |
| `pthread_attr_destroy` | `zHchY8ft5pk` |
| `pthread_self` | `EotR8a3ASf4` |
| `pthread_attr_get_np` | `Ucsu-OK+els` |
| `sigaltstack` | `sHziAegVp74` |
| `read` | `AqBioC2vF3I` |
| `close` | `bY-PO6JhzhQ` |
| `fsync` | `juWbTNM+8hw` |
| `sceKernelGetModuleList` | `IuxnUuXk6Bg` |
| `sceKernelDlsym` | `LwG8g3niqwA` |
| `getrlimit` | `Wh7HbV7JFqc` |
| `cpuset_getaffinity` | `Pdgml4rbxYk` |
| `__error` | `9BcDykPmo1I` |
| `_exit` | `6Z83sYWFlA8` |
| `_fcntl` | `t0fXUzq61Z4` |
| `_ioctl` | `wW+k21cmbwQ` |
| `_readv` | `+WRlkKjZvag` |
| `_read` | `DRuBt2pvICk` |
| `_writev` | `YSHRBRLn2pI` |
| `_write` | `FxVZqBAA7ks` |
| `_nanosleep` | `NhpspxdjEKU` |
| `lseek` | `Oy6IpwgtYOk` |
| `pthread_rwlock_wrlock` | `sIlRvQqsN2Y` |
| `pthread_rwlock_rdlock` | `iGjsr1WAtI0` |
| `poll` | `ku7D4q1Y9PI` |
| `pthread_rwlock_unlock` | `EgmLo6EWgso` |

Nazwy uzyskano z undefined symbols poprzedzającego konwersję `exp_host`; dla każdej sprawdzono
hash NID i obecność w tabeli `.oelf`. Lista obejmuje cały gospodarz i `--whole-archive`
orbis-compat, **nie** 77 funkcji wywołanych w przebiegu hello.

### Domknięcie statyczne 599

Każdy wiersz odczytano z własnej tabeli `DT_SCE_NEEDED_MODULE` modułu w read-only store 11.00;
`DT_NEEDED` zawiera te same nazwy z `.prx`. Poniżej skróty `K=libkernel`, `C=libSceLibcInternal`;
inne nazwy też mają prefiks `libSce`. Zachowano kolejność wpisów pliku, a nie porządek init.

| Moduł | Własne needed (kolejność) | Rola | Importy tego modułu według dostawcy |
|---|---|---|---|
| `libkernel` | C, GnmDriver | wejście procesu, rtld userspace, syscall wrappers i pthread | GnmDriver: 2, C: 60 |
| `libSceLibcInternal` | K, C | systemowa libc i jej init, także dla K | K: 140 |
| `libSceGnmDriver` | VideoOut, K, C | inicjalizacja interfejsu GNM, zależność K | C: 10, VideoOut: 2, K: 23 |
| `libSceVideoOut` | AvSetting, Mbus, K, RegMgr, Sysmodule, C | wyjście wideo, zależność GNM | AvSetting: 16, C: 10, RegMgr: 1, Sysmodule: 1, K: 50 |
| `libSceAvSetting` | Ipmi, Mbus, K, C | ustawienia audio/wideo | Ipmi: 4, C: 11, K: 34 |
| `libSceMbus` | Ipmi, K, C | komunikacja z usługami systemu | Ipmi: 4, C: 8, K: 33 |
| `libSceRegMgr` | K, C | ustawienia systemowe | C: 5, K: 5 |
| `libSceSysmodule` | K, C | polityka ładowania i preload modułów | C: 12, K: 43 |
| `libSceIpmi` | K, C | IPC do usług systemowych | C: 9, K: 18 |

Domknięcie to **9 modułów Sony + executable = 10 obiektów**, a nie 10 modułów Sony.
W tym zbiorze wszystkie pliki są dostępne. Jest cykl K ↔ C oraz potrzebowanie samego C przez C;
algorytm musi rozpoznawać obiekty już w grafie. S05 podaje „10 modułów” — tutaj liczba jest
przeliczona z plików, z rozróżnieniem uchwytu 0.

Dziesięć importów C → K nie ma eksportu w odpowiedniej bibliotece K (wszystkie GLOBAL):
`Qsxbb+aty0U` (S05 identyfikuje jako `fork`), `cjt-4ySmYTs`, `t6haf4s-eE0`,
`Pd7KtJ1gybk`, `oc98+zOImus`, `pd02UI9TbOA`, `8fryvN6BDtY`, `edJoqV2FIWs`,
`ngZnQWyUvGI`, `9jJTRrWCWK0`. Reszta importów tego domknięcia znajduje dostawcę.
S05 wiązał brakujące symbole z 0; **zachowanie konsoli dla takich importów nie jest zmierzone**.
Nie należy zamieniać tego obejścia na bezwarunkowy „sukces” produkcyjnego loadera.

### Moduły doładowywane po 599

To drugi graf. K ładuje Sysmodule przez 594, następnie uruchamia jego politykę preload.
Sam `DT_NEEDED` tytułu jej nie opisuje. Odczytano istniejący, lokalny ślad
`~/src/orbkit-dev/obj/s05-r4/s05.txt` (VM S05, 18 października): ma **27 żądań 594**, wliczając
Sysmodule i powtórne żądania obiektów już załadowanych. Sformułowanie S05 „27 modułów preload”
nie dowodzi 27 nowych modułów. Kolejność żądań:

`Sysmodule, DiscMap, Fios2, libc, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut,
AudioOut, AudioIn, Ajm, Pad, Camera, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi,
SaveData, SystemService, UserService, CommonDialog, SysUtil`.

`libc` tu oznacza Sony `libc.sprx`, nie statyczny musl tytułu. Poniżej pełne needed-listy
**dodatkowych** modułów tego wariantu i jego domknięcia (wiersze wcześniejszej tabeli obowiązują
również tutaj). Role są opisem funkcji API, nie dowodem aktywnego używania danej usługi.

| Dodatkowy moduł | Własne needed (kolejność) | Rola |
|---|---|---|
| `libSceDiscMap.sprx` | K, C | mapowanie plików/nośnika tytułu |
| `libSceFios2.sprx` | DiscMap, Sysmodule, K, C | warstwa operacji plikowych FIOS |
| `libc.sprx` | K, Fios2, C, Sysmodule | wariant libc systemowej |
| `libSceNet.sprx` | K, C | sieć |
| `libSceRtc.sprx` | K, C | zegar i kalendarz |
| `libSceAudioOut.sprx` | Ipmi, Mbus, AvSetting, SysUtil, K, C | wyjście audio |
| `libSceAudioIn.sprx` | Ipmi, AudioOut, Mbus, K, C | wejście audio |
| `libSceAjm.sprx` | K, C | zadania dekoderów audio |
| `libScePad.sprx` | Mbus, K, C | kontrolery |
| `libSceCamera.sprx` | Mbus, RegMgr, K, C | kamera |
| `libSceNetCtl.sprx` | Ipmi, K, C | stan i konfiguracja sieci |
| `libSceHttp.sprx` | Net, NetCtl, Rtc, K, C, Ssl, RegMgr, Sysmodule | HTTP |
| `libSceSsl2.sprx` | Rtc, K, Net, RegMgr, Sysmodule, C | TLS/SSL |
| `libSceNpCommon.sprx` | K, C, Dipsw, Ipmi, RegMgr, Rtc, Net, NetCtl, Http, Ssl, UserService, SysUtil | wspólne mechanizmy usług NP |
| `libSceNpManager.sprx` | K, C, Ipmi, Rtc, Net, NetCtl, Ssl, Http, Http2, NpCommon, SysUtil, UserService, SystemService, RegMgr | zarządzanie usługami NP |
| `libSceNpWebApi.sprx` | SystemService, K, C, Rtc, Net, Http, Ssl, NpCommon, NpManager, SysUtil, RegMgr | sieciowe API NP |
| `libSceSaveData.sprx` | Ipmi, Rtc, UserService, SystemService, SysUtil, K, C, NpManager | zapisy gry |
| `libSceSystemService.sprx` | Ipmi, K, C, RegMgr, Rtc, Mbus, SysCore, VideoOut, Hmd, SysUtil | usługi cyklu życia aplikacji |
| `libSceUserService.sprx` | Ipmi, K, C, RegMgr | użytkownicy |
| `libSceCommonDialog.sprx` | K, C, SystemService, RegMgr, UserService | wspólne dialogi |
| `libSceSysUtil.sprx` | RegMgr, K, C | narzędzia/usługi systemowe |
| `libSceSsl.sprx` | Rtc, K, C, Net, RegMgr, Sysmodule | TLS/SSL |
| `libSceDipsw.sprx` | brak pliku — nieustalone | przełączniki diagnostyczne; zależność NpCommon |
| `libSceHttp2.sprx` | Rtc, K, Http, Net, NetCtl, Ssl, RegMgr, Sysmodule, C | HTTP, nowszy interfejs |
| `libSceSysCore.sprx` | Ipmi, K, C | usługi rdzenia systemu |
| `libSceHmd.sprx` | Usbd, Sysmodule, GnmDriver, Mbus, VideoOut, RegMgr, SysUtil, K, C | zestaw VR |
| `libSceUsbd.sprx` | K, C | USB |

Ten wariant obejmuje 35 dostępnych plików modułów oraz brakujący `libSceDipsw.sprx`; jego własnej
needed-listy nie można odczytać. S05 rejestrował błąd ładowania NpCommon i mimo niego doszedł do
`main`. **ASSUMED:** podobny zestaw będzie próbowany dla tego SDK/procparam/appinfo; dokładny
zbiór i powodzenie init wymagają B. Nie są bezpośrednimi importami tytułu ani wszystkie
bezwzględnymi warunkami hello. Do B należy udostępnić lokalny katalog systemowych bibliotek
poza repo, a nie wybiórczo dziewięć plików, i zapisywać błędy preload.

Ważne dla wyboru dostawcy: `libSceSsl.sprx` ma MODULE_INFO `libSceSsl` v0x0101, natomiast
`libSceSsl2.sprx` tę samą nazwę v0x0201. Oba eksportują bibliotekę `libSceSsl` v1.
Http i NpCommon potrzebują modułu `libSceSsl` **v0x0201**. Dlatego prosty graf nazwa→plik
opisuje wszystkie odczytane needed-listy, ale nie rozstrzyga właściwej wersji pliku.
Obecne wyszukiwanie nazwy z dopisanym `.sprx` może wybrać starszy wariant; późniejsze jawne
594 Ssl2 może zostawić obu dostawców. To zmierzony przypadek kolizji tożsamości w preload,
nie tylko hipotetyczna przyszła luka wersjonowania. Nie wiadomo bez B, czy błąd doładowania
zatrzyma ten start, czy zostanie obsłużony jak błąd NpCommon w S05.

## 3. Dynlib: rzeczywiste braki i mechanizmy już obecne

| Obraz | RELATIVE (8) | 64 (1) | GLOB_DAT (6) | JUMP_SLOT (7) | DTPMOD64 (16) |
|---|---:|---:|---:|---:|---:|
| `exp_host.oelf` | 1629 | 0 | 2 | 77 | 0 |
| `libkernel.sprx` | 195 | 10 | 0 | 58 | 0 |
| `libSceLibcInternal.sprx` | 702 | 1169 | 0 | 136 | 3 |
| `libSceGnmDriver.sprx` | 7 | 4 | 0 | 32 | 0 |
| `libSceVideoOut.sprx` | 26 | 3 | 0 | 76 | 0 |
| `libSceAvSetting.sprx` | 3 | 3 | 0 | 47 | 0 |
| `libSceMbus.sprx` | 3 | 3 | 0 | 43 | 0 |
| `libSceRegMgr.sprx` | 3 | 3 | 0 | 8 | 0 |
| `libSceSysmodule.sprx` | 589 | 3 | 0 | 53 | 0 |
| `libSceIpmi.sprx` | 5 | 102 | 0 | 25 | 0 |

MEASURED: zestaw typów w statycznym domknięciu to `64(1), GLOB_DAT(6), JUMP_SLOT(7),
RELATIVE(8), DTPMOD64(16)`. Dodatkowy graf preload jw. używa 1/7/8/16.
Obecny `sce_apply` obsługuje wszystkie te typy, a także NONE, DTPOFF64 i TPOFF64.
**Nie znaleziono COPY, IRELATIVE, TLSDESC ani PC32** w tych zbiorach; brak ich implementacji
nie jest wykazanym blokerem tego tytułu. 596 zwraca sukces bez kopiowania i dla tych tabel
nie potrzebuje dodatkowej pracy. Hash SCE zamiast skanowania liniowego oraz COW to usprawnienia
M2, nie pierwszy warunek hello.

Wymagania i stan:

| Element | MEASURED: implementacja / brak | Znaczenie dla celu |
|---|---|---|
| 599 po zmianie exec | dzisiaj `sce_load_needed` tylko od uchwytu 0; znaleziony już moduł jest pomijany razem z jego rekurencją | obecny graf od tytułu ładuje K i dalej jego zależności; **po** preładowaniu K przez exec ta ścieżka ominie jego zależności. Trzeba przejść wszystkie korzenie exec, nie tylko znaleźć K |
| Nierozwiązany import | `sce_resolve`/`sce_apply` kończy błędem także dla WEAK bez eksportu | dziesięć silnych importów C blokuje relokację; polityka w op-s98.6 |
| Identyfikacja symbolu | dekoduje `NID#lib#module`, tłumaczy lokalne id na nazwy i szuka w właściwym module/bibliotece | mechanizm już istnieje; nie wolno zastąpić globalnym szukaniem pierwszego NID |
| Wersje i atrybuty SCE | `sce_libref` odczytuje wersję, ale resolver porównuje tylko nazwy, nie wersje/atrybuty | w grafie 599 wersje modułów 0x0101, wyjątek VideoOut 0; biblioteki importowane v1. W preload występuje kolizja Ssl/Ssl2 opisana wyżej; potrzebny dobór zgodnego dostawcy, wpływ na hello do sprawdzenia |
| TLS uchwytu 0 | PT_TLS 8 B, align 32, init size 0; kernel wyliczy `tls_offset=0x20` | 608 i relokacje już mają mechanizm; libkernel musi zaalokować TCB/DTV i ustawić FS przez 165 |
| TLS C | init 0x180, mem 0x560, align 0x10, trzy DTPMOD64 | dynamiczny TLS obsługuje userspace libkernel; kernel podaje indeks i metadane. Nie dodawać drugiego alokatora TLS w kernelu |
| Puste PT_TLS modułów | K i siedem pozostałych mają filesz=memsz=0, align 1 | obecny kod nadaje indeks również takim PHDR; zgodność flag/indeksów 608 sprawdzić w B, brak dowodu blokady |
| Init/fini | parser rozróżnia brak DT_INIT od wartości 0; 608/649 zwracają adresy | wszystkie dziewięć modułów mają init pod offsetem 0; nie wolno potraktować zera jako braku init |
| Kolejność 592 | aktualnie kolejność wstawiania do TAILQ, przed rekurencją zależności | libkernel wykonuje init w tej kolejności, pomija uchwyt 0; nie ma dowodu, że trzeba narzucić sortowanie od liści. Cykle wykluczają naiwny sort topologiczny |
| Konwencja init | S04: libkernel woła `init(args,argp,module_start)`; fini przy unload/wyjściu odwrotnie | kernel mapuje i udostępnia adresy; nie wykonuje konstruktorów sam |
| Konstruktory aplikacji | DT_INIT=DT_FINI=0x6f194, DT_INIT_ARRAY=0xab7b0, rozmiar 8 B | wykonuje crt/statyczny musl, nie kernel ani call_preloaded_init pomijający handle 0 |
| 591 | haszuje nazwę; naprawiony w op-s98.10 | poprawna forma dla `sceKernelGetSystemSwVersion`; nie dodawać fallbacku po tekście NID wbrew pomiarowi konsoli |
| 608/649 | rozmiar 0x1a8 i wyjściowe size=0; indeksy 1/2/8 są obecne; niepełne unwind/flags | pola potrzebne do startu w większości już są; brakujące pola nie są same w sobie dowodem blokady hello |
| 659 | zwraca dziś tę samą listę co 592, konsola ma węższą | wrapper `sceKernelGetModuleList` używa obu (orbdata `IuxnUuXk6Bg.stub_calls`); B musi sprawdzić, czy host widzi K i znajduje eksport |

S04 zawiera starsze twierdzenie o dlsym również po tekście NID; pierwszeństwo ma pomiar konsoli
z 19 października i bieżący kod po op-s98.10. Podobnie ogólne rozdziały opisują już docelowe
MAP_SYSTEM/appinfo, których **nie ma jeszcze** w odczytanym `sce_vm.c`.

## 4. Syscalle od startu do wyniku

Fakty orbdata potwierdzają, **do jakiego numeru dochodzi eksport/stub na zmierzonych ścieżkach**;
nie dowodzą, że init wywoła go zawsze. `core.json.functions.<NID>.syscalls` i `.stub_calls.calls`
należy czytać łącznie. Przykład: `IuxnUuXk6Bg` ma stub calls 659 i 592 mimo pustej listy
`syscalls`; ścieżka ioctl pamięci bywa w stub calls mimo śladu abort/log w `syscalls`.
Nie wyciągnięto więc syscalli init wyłącznie z unii eksportów.

Przykładowe kotwice z przypiętej rewizji:

- `9JYNqN6jAKI` → 601, stub 0x1dd0, wywołanie 0x22d8c; op 7 potwierdzony konsolą.
- `6c3rCVE-fTU` → 5, `AqBioC2vF3I`/`DRuBt2pvICk` → 3,
  `FN4gaPmuFV8`/`FxVZqBAA7ks` → 4, `t0fXUzq61Z4` → 92,
  `juWbTNM+8hw` → 95, `HoLVWNanBBc` → 20.
- `Mv1zUObHvXI` → 202; `kernel.json.kernel.calls.found` przy 0x1a88c podaje
  `kern.sdk_version`. Odczyt funkcji 0x1a850–0x1a90f potwierdza odczyt 4 B, formatowanie wersji
  do bufora i zapis liczby na +0x24 (własny opis, bez listingu Sony).
- `959qrazPIrg` i `WB66evu8bsU` → 598; `cmo1RIYva9o` (mutex init) → 557,
  dodatkowo ścieżki 598/20/587; `xeu-pV8wkKs` → 585, `JGfTMBOdUJo` → 602.
- Pierwsze 599 i 596 nie wymagają eksportu: stuby z `kernel.json.kernel.stubs.found`
  przy 0x1d90 i 0x1d50; ich miejsce w init pochodzi z S05, nie ze zgadywania nazwy syscalla.

Poniższa tabela rozróżnia pewność wejścia na ścieżkę:

- **P** — pewne z kodu gospodarza albo bezwarunkowych kroków init opisanych w S05, po
  odblokowaniu poprzednich etapów. Nie oznacza konieczności sukcesu każdego wywołania.
- **S** — zarejestrowane w VM S05, lecz dla tego tytułu/konfiguracji nadal **ASSUMED**.
- **M** — możliwe: import istnieje lub jest ścieżka warunkowa/błędu; brak dowodu wykonania.
- **E** — wyjście/finalizacja po liniach celu; nie blokuje samego wydruku sześciu linii.

Status **missing** oznacza nieżywy slot i ENOSYS. `withheld` w kontraktach jest polityką;
454 ma inny przypadek: znajduje się w `undecided`, **nie ma rekordu status=withheld**, też
nie jest żywy. Żaden z 18 politycznie withheld syscalli nie jest wykazanym warunkiem hello.

| Nr | Nazwa | Pewność | Dlaczego potrzebny / możliwy | Status dziś | Znane zachowanie i granica dowodu |
|---:|---|:---:|---|---|---|
| 1 | exit | E | zakończenie crt | implemented | aplikacja S05 zakończyła się 7; nie nowy pomiar tego hosta |
| 3 | read | P | host: konfiguracja, ewentualnie pliki overlay | missing | brak odrębnego pomiaru błędów zwykłej gry |
| 4 | write | P | host: kopia każdej linii logu; logi init | implemented | 601 to drugi kanał, nie zastępuje write pliku |
| 5 | open | P | host: cfg i log; init: urządzenia | missing | S05/VM brak open zatrzymał dmem |
| 6 | close | P | zamknięcie cfg; finalizacja logu | implemented | żywe |
| 10 | unlink | M | sceKernelUnlink w overlay | missing | import nie dowodzi wywołania |
| 20 | getpid | P | init: pid, appinfo, pthread | missing | S05/VM ENOSYS doprowadził do błędnego pid i pułapki |
| 53 | sigaltstack | M | sigaltstack z overlay/ścieżki awarii | missing | import, brak dowodu wykonania hello |
| 54 | ioctl | P | init dmem: rozmiar i przydział przez ioctl | missing | kontrakt dmem w S02/S05; nie natywna semantyka urządzenia |
| 73 | munmap | S | zwalnianie mapowań w init | implemented | konsola pages16k_unmap potwierdza granulat 16 KiB |
| 74 | mprotect | S | ochrona mapowania dmem | implemented | podstawowe 16 KiB obecne; GPU prot brak |
| 75 | madvise | M | zwolnienie pamięci elastycznej, libc/overlay | missing | brak dowodu dla hello |
| 92 | fcntl | P | host: F_DUPFD, overlay: FD_CLOEXEC | missing | komentarz hosta: zwykła gra, próby F_DUPFD EINVAL; host toleruje błąd |
| 95 | fsync | E | host fsync po run.end | missing | porażka daje notatkę; nie warunek wydruku |
| 99 | netcontrol | S | próba init sieci z preload | missing | S05/VM ENOSYS tolerowane |
| 113 | socketex | S | próba init socketex | missing | S05/VM ENOSYS tolerowane |
| 116 | gettimeofday | M | czas rzeczywisty overlay | missing | eksport ejekcaNQNq0; import nie oznacza wywołania |
| 120 | readv | M | readv statycznej libc | missing | buforowany odczyt może wybrać tę drogę |
| 121 | writev | S | writev libc/logowania | missing | S05 wskazuje jako potrzebny FreeBSD; nie ma w końcowym śladzie 838 wejść |
| 128 | rename | M | rename w overlay | missing | brak wywołania w samym hello |
| 136 | mkdir | M | mkdir, przygotowanie względnych ścieżek overlay | missing | cfg/log używają absolutnych ścieżek |
| 137 | rmdir | M | rmdir w overlay | missing | brak wywołania w samym hello |
| 165 | sysarch | P | TLS głównego wątku: SET_FSBASE | implemented | S04/S05; adapter ograniczony do FSBASE |
| 188 | stat | M | sceKernelStat/overlay | missing | wymaga układu sprzed ino64 |
| 189 | fstat | M | _fstat statycznej libc | missing | możliwy przy buforowanym I/O; COMPAT11 |
| 194 | getrlimit | M | odczyt limitów w libc/overlay | missing | import; stos 2 MiB już opisany kontraktem |
| 202 | __sysctl | P | arandom, appinfo, MIB 41, pagesize, firmware | partial | konsola: 64 B, 72 B, MIB41=0; kern.sdk_version potrzebne dla dokładnego stempla |
| 209 | poll | P | statyczny musl: kontrola fd 0–2 przez interpretację auxv[23] jako AT_SECURE | missing | odczyt tego ELF i writer FreeBSD: przy obecnym auxv wywołanie przed main; błąd prowadzi do instrukcji zatrzymującej |
| 232 | clock_gettime | S | czas init i overlay | partial | konsola potwierdza id 15 dla process time; adapter jest częściowy |
| 235 | ktimer_create | M | ktimer_create, pozostałe eksperymenty/overlay | missing | nie jest wykazanym warunkiem hello |
| 236 | ktimer_delete | M | ktimer_delete | missing | jw. |
| 237 | ktimer_settime | M | ktimer_settime | missing | jw. |
| 238 | ktimer_gettime | M | ktimer_gettime | missing | jw. |
| 239 | ktimer_getoverrun | M | ktimer_getoverrun | missing | jw. |
| 240 | nanosleep | M | usleep/nanosleep, oczekiwanie | missing | brak dowodu, że hello musi spać |
| 253 | issetugid | S | issetugid podczas init libc/preload | missing | S05/VM ENOSYS tolerowane |
| 331 | sched_yield | M | sched_yield podczas synchronizacji | missing | S05 wymienia w zestawie, nie ma w końcowym śladzie |
| 340 | sigprocmask | P | maskowanie sygnałów wokół init/pthread/dynlib | missing | konsola: how=99 dawało 0, brak ogólnego dowodu identyczności FreeBSD |
| 362 | kqueue | S | inicjalizacja kolejki przez biblioteki | implemented | S05/VM dwa wejścia; żywe |
| 416 | sigaction | P | ustawienie obsługi sygnałów podczas init | missing | S05/VM jedno wejście |
| 431 | thr_exit | M | zakończenie dodatkowego wątku | missing | nie w końcowym śladzie S05 |
| 432 | thr_self | P | identyfikator głównego wątku | missing | S05/VM jedno wejście |
| 433 | thr_kill | M | raise → thr_kill, ścieżka błędu | missing | konsola: zły tid dawał 0; hello bez błędu nie wywołuje raise |
| 454 | _umtx_op | M | wolna ścieżka mutex/cond, init i konstruktory | brak rekordu; undecided | undecided; eksperyment eksportu zawisł/padł; bezpośrednie ENOSYS nie określa ABI wrappera |
| 455 | thr_new | M | tworzenie dodatkowego wątku przez scePthreadCreate | missing | import nie dowodzi stworzenia wątku przez hello |
| 464 | thr_set_name | M | nazwa procesu/wątku w ścieżce S05 | missing | S05 odczyt; konsola zły tid: 0; nie w końcowym śladzie |
| 466 | rtprio_thread | P | priorytet wątku głównego | missing | S05/VM jedno wejście |
| 477 | mmap | P | sterta libc i TLS/stos; później dmem | partial | S05/VM MAP_SYSTEM 0x2000 było krytyczne; podstawowe 16 KiB obecne |
| 478 | lseek | M | lseek statycznej libc/overlay | missing | import; cfg odczytywany sekwencyjnie |
| 482 | shm_open | S | shm_open w init | missing | S05/VM ENOSYS tolerowane; w stable/15 COMPAT12 |
| 487 | cpuset_getaffinity | S | afinicja konstruktora libc | missing | S05/VM ENOSYS tolerowane |
| 532 | regmgr_call | S | regmgr w init/preload | missing | S05/VM ENOSYS tolerowane |
| 538 | evf_create | S | evf_create z preload | missing | S05/VM ENOSYS tolerowane |
| 557 | namedobj_create | P | mutexy namedobj libc/K | missing | S05/VM ENOSYS krytyczne; prototyp id był ASSUMED |
| 558 | namedobj_delete | S | sprzątanie namedobj w init i później | missing | S05/VM 20 wejść; pełna semantyka konsoli nieustalona tutaj |
| 585 | is_in_sandbox | P | wybór wariantu ścieżek systemowych | missing | konsola GoldHEN 0; nie pomiar tej gry |
| 586 | dmem_container | P | wybór kontenera dmem | missing | konsola GoldHEN 0; S02 inny przebieg 0x30000000 — nie jedna stała uniwersalna |
| 587 | get_authinfo | S | authinfo, wybory trybów i uprawnień | missing | S05/VM 147 ENOSYS, start przechodził |
| 588 | mname | P | nazwy mapowań systemowych | missing | S05/VM ENOSYS krytyczne |
| 591 | dynlib_dlsym | P | init modułów i host: wyszukanie wersji firmware | partial | konsola: po nazwie; nie tekst NID; module_start może dać ESRCH |
| 592 | dynlib_get_list | P | lista do init oraz fallback GetModuleList hosta | partial | konsola GoldHEN 33 wpisy; nie oczekiwana liczba tej gry |
| 593 | dynlib_get_info | S | zapytanie modułu z inicjalizacji | missing | S05/VM ENOSYS tolerowane; konsola zapisuje 0x160 B |
| 594 | dynlib_load_prx | P | Sysmodule i późniejszy preload | partial | konsola Random: eksport działa przed DT_INIT |
| 595 | dynlib_unload_prx | M | rollback/init failure lub unload | partial | konsola: ten sam handle po drugim load, refs 2, dwa unload |
| 596 | dynlib_do_copy_relocations | P | etap copy relocations w init | partial | brak COPY w badanych obrazach; no-op wystarcza tym tabelom |
| 598 | dynlib_get_proc_param | P | procparam i compiled SDK | implemented | 598 istnieje; nie mylić SDK tytułu z firmware |
| 599 | dynlib_process_needed_and_relocate | P | pierwsza czynność wejścia K | partial | błąd powoduje pułapkę; S05/VM SIGBUS |
| 601 | mdbg_service | P | każda linia: DebugOutText, op 7 | partial | konsola i hello.app.expected; potrzebny podzbiór już działa |
| 602 | randomized_path | S | randomized_path, zależne od sandbox/wyboru ścieżki | missing | konsola GoldHEN sukces, pusty tekst; S05/VM ENOSYS tolerowane |
| 605 | workaround8849 | P | sonda workaround8849 w init | missing | konsola EINVAL; S05 użył ASSUMED 0; sukces nie jest dowiedzionym warunkiem |
| 608 | dynlib_get_info_ex | P | lista info/TLS/init dla modułów | partial | konsola size=0x1a8, wynikowe size=0; aktualny kod zgodny w tym zakresie |
| 610 | budget_get_ptype | S | ptype w libc/init | missing | S05/VM ENOSYS tolerowane |
| 612 | get_proc_type_info | S | typ procesu przy wyborach Sysmodule | missing | konsola EINVAL dla sondy; S05/VM ENOSYS tolerowane |
| 649 | dynlib_get_obj_member | P | adres init/fini i moduleparam | partial | konsola obsługuje więcej indeksów; 1/2/8 potrzebne tutaj już istnieją |
| 652 | process_terminate | M | awaryjne zakończenie przy błędzie init | missing | nie jest numerem wymagającym sukcesu na zdrowej ścieżce |
| 653 | blockpool_open | S | próba otwarcia blockpool w init dmem | missing | S05/VM ENOSYS tolerowane |
| 659 | dynlib_get_list2 | P | GetModuleList hosta wybiera wariant i fallback 592 | partial | konsola GoldHEN 1 wpis wobec 33 z 592; selekcja wciąż nieustalona |

Nie należy kopiować z S05 całej listy numerów do NOPROTO bez kontraktów/testów. Szczególnie
188/189 potrzebują ABI stat sprzed ino64 (`COMPAT_FREEBSD11`), 482 COMPAT12, a 454 odrębnego
rozstrzygnięcia ABI. Samotny surowy `_umtx_op` z payloadu dawał ENOSYS; nie dowodzi to,
że można pominąć obsługę muteksów wykonywanych przez oryginalne `scePthread*`.

Lokalny ślad S05 ma 838 wejść i 43 różne nazwy/numery. Tabela obejmuje również dodatkowe
operacje gospodarza oraz importy możliwe; **nie jest nowym pomiarem 43 numerów tego eboot**.
Wywołania 235–239 i funkcje direct memory innych eksperymentów są zaimportowane, ale wybór
`hello601` nie uruchamia ich eksperymentów. Nie są przez sam import pewną częścią ścieżki.

## 5. Środowisko procesu i wymagany wynik

| Element | Wymaganie / fakt | Co daje dziś kernel |
|---|---|---|
| Stos wejściowy | K dostaje `rdi=&argc`, dalej argv, NULL, envp, NULL, auxv; K przekazuje aplikacji `rdi=ap`, `rsi=cleanup` | sysvec dziedziczy format stosu amd64 FreeBSD; jest stały stos 2 MiB i guard 16 KiB. Brakuje wejścia przez K |
| AT_ENTRY | adres wejścia **aplikacji**, K wymaga niezerowego | obecnie poprawne obj->entry, ale proces startuje pod tym samym adresem zamiast w K |
| AT_BASE | baza zmapowanego K; nie wejście K | dziś 0; S05: K bezpośrednio konsumuje tylko AT_ENTRY spośród zebranych typów 0–23 |
| AT_PAGESZ / AT_PAGESIZES | 16384 / pierwsza wartość 16384 | obecne w `imgact_sce` i `orbis_copyout_auxargs`; również hw.pagesize=16384 |
| AT_PHDR/PHENT/PHNUM | rzetelny opis, jeśli konsument go użyje | phent/phnum ustawiane, phdr nieustawiony w aa; natywny writer emituje AT_PHDR=0. Własny PHDR jest poza mapowanym obrazem. K według S05 tego nie czyta; nie deklarować kompletnego auxv Sony |
| Auxv statycznego musl | dodatkowy konsument po skoku do aplikacji; typy SDK OpenOrbis nie są w całości typami FreeBSD | typ 23 to w kernelu AT_STACKPROT=3, a w musl AT_SECURE; wymusza kontrolę standardowych fd przez poll. Typ 16 to canary zamiast HWCAP, 32 to PS_STRINGS zamiast SYSINFO; znaczenie późniejszych użyć wymaga osobnego sprawdzenia |
| Procparam | adres PHDR tytułu przez 598, po RELATIVE poprawne wskaźniki parametrów libc/mem/fs | pobranie obsługiwane; sukces 599 musi poprzedzać konsumpcję wskaźników |
| Appinfo | 72 B dla `{1,14,35,pid}`; K używa m.in. flag, overlay może pytać o TitleId | dziś MIB idzie do natywnego FreeBSD, gdzie 35 oznacza środowisko procesu. Brak adaptera Sony |
| `{1,14,41}` | 4 B; w przebiegu konsoli 0 | dziś natywne znaczenie SIGTRAMP, nie wartość Sony |
| Entropia | `{1,37}`, dokładnie 64 B; inaczej K abortuje | przepuszczane do FreeBSD; nie stwierdzono braku, zweryfikować długość w B |
| Firmware | `kern.sdk_version` ma dać 0x11008001, aby K utworzył tekst `11.008.001` | brak nazwy Sony w adapterze; natywna wersja FreeBSD nie zastąpi tej wartości |
| Inne sysctl | kern.smp.cpus, kern.sched.cpusetsize, machdep.tsc_freq; ptc i trcmem miały tolerowane błędy w S05 | obecnie poza pagesize natywny passthrough; dostępność/format odpowiedzi zależą od kernela bazowego |
| `/system/common/lib` | dziewięć modułów grafu oraz późniejsze żądania preload, oryginalne odszyfrowane ELF-y 11.00 | loader ma fallback tej ścieżki, nie instaluje zawartości; moduły muszą być w obrazie VM poza repo |
| `/app0` | katalog tytułu, executable i ewentualne sce_module; DiscMap próbuje sce_discmap*.plt | żaden exec w odczytanym kodzie nie montuje ani nie remapuje /app0. Potrzebny układ obrazu/jaila; brak discmap może być tolerowany |
| `/data` | czytelne opexp.cfg, zapisywalne opexp.log; log otwierany O_WRONLY\|O_CREAT\|O_TRUNC\|O_APPEND przed run.begin | brak tworzenia katalogu przy exec; VFS zadziała dopiero z żywym open/read i prawami. Niepowodzenie log-open kończy host przed eksperymentem |
| Sandbox | K pyta 585/602; wybiera `/system/common/lib` albo `/<random>/common/lib` | oba syscalle missing; loader nie tworzy aliasu randomized ani sandboxa. Spójny wariant niesandboxowany jest pierwszym kandydatem B, zgodnym z pomiarem S05/GoldHEN; nie jest pomiarem zwykłej gry |
| `/dev` | dmem obowiązkowe w S05; console przy init libc; null jeśli musl znajdzie nieprawidłowe fd 0–2; gc/dipsw/notification/camera/rng mogą zwracać błąd | brak sce_dmem w obecnym katalogu; console/null można udostępnić devfs. GPU nie jest potrzebne do tekstu |
| CPU VM | init i stempel K zawierają operacje AVX oraz BMI1; wymagany właściwy model i stan rozszerzeń | run.sh domyślnie EPYC-Rome, architektura 13 opisuje profil; brak powodu używać qemu64. Rzeczywiste ustawienia i XCR0 sprawdzi dopiero B |

MEASURED wcześniej na konsoli przez `s05_init_values.expected` (proces GoldHEN, podniesione
uprawnienia): arandom sukces 64 B; appinfo sukces 72 B; MIB 41 sukces 4 B, wartość 0;
585=0; 602 sukces z pustym tekstem; 586(-1)=0; 612 i 605 dawały EINVAL. Procparam gospodarza
GoldHEN miał 0x60 B i compiled SDK 0x11008001. Surowe V5/598 zwróciło EFAULT przy zachowanym
adresie wyjściowym; nie wolno wyprowadzać z tego reguły „598 zawsze ma się nie udać” — eksport
i bieżący kontrakt mają dwa wskaźniki wyjściowe. Te wartości **nie opisują appinfo/procparam
TMPS10054**. W szczególności nie należy kopiować do nowej gry identyfikatora procesu GoldHEN.

**Dodatkowy, pewny statycznie etap tego buildu, którego pusty program S05 nie pokrywa:**
odczytano `_start`/`__init_libc`/`libc_start_init` z własnego `exp_host` (0x6f168–0x6f3b3),
SDK `include/elf.h` oraz lokalną bazę FreeBSD `03d26200a`,
`sys/{sys/elf_common.h,kern/imgact_elf.c}`. Musl zbiera auxv do indeksu 37 i traktuje niezerowy
typ 23 jako sygnał sprawdzenia fd 0,1,2 przez `poll(...,3,0)`. Dziedziczony writer FreeBSD
zawsze zapisuje typ 23 z prawami stosu; Orbis ustawia RW, czyli 3. Przy dzisiejszym 209=ENOSYS
musl zatrzyma proces przed konstruktorem i `main`. To nie jest już wyłącznie „import poll”.
Najmniejszy kandydat B to prawidłowy kontrakt/slot poll i dostępne fd 0–2 lub `/dev/null`,
z zachowaniem kontroli błędów. Usuwanie AT_STACKPROT albo arbitralne zerowanie typu 23 wymaga
ustalenia auxv Sony, bo ten sam stos trafia także do modułów Sony.

Jedyny wpis `.init_array` inicjalizuje pusty `std::string` overlay i rejestruje jego destruktor
(funkcja 0x8a20); nie jest dowodem tworzenia dodatkowego wątku. Crt tego buildu przekazuje
do musl zerowy argument cleanup, więc ogólna reguła fini libkernel z S04 nie dowodzi wywołania
tego callbacku przez ten crt przy wyjściu. Wydruk można zaliczyć wcześniej niż pełną finalizację.

MEASURED z kodu hosta: sukces wymaga następującej sekwencji po dojściu do `main`:
odczyt konfiguracji aż do EOF → znalezienie hello → otwarcie logu → próby F_DUPFD (porażka
dopuszczalna) → run.begin i stempel buildu → lista modułów/dlsym → firmware → dwie linie
eksperymentu (formatowanie i SHA-1 NID w statycznym kodzie) → run.end. Wszystkie linie idą
przez `sceKernelDebugOutText` i osobno `write` do pliku. Nieudany zapis przed wejściem do
eksperymentu blokuje jego wykonanie. `fsync` i close są później.

NID drukowany w hello to obliczone lokalnie `9JYNqN6jAKI`; sam eksperyment nie robi lookupu
tego symbolu. Już wykonane wiązanie importu DebugOutText i 601 op 7 wystarczą dla tej części.
S54 i `tests/orbis/klog.py` opisują usuwanie prefiksu kernela przed `<118>`; oczekiwane sześć
linii pomija notatki hosta. Zgodność treści firmware jest osobnym warunkiem, nie efektem
normalizacji logu.

## 6. Backlog według M2 i M3

Rozmiary: **S** — mała, lokalna zmiana; **M** — kilka współpracujących ścieżek i sprawdzenia
zgodności; **L** — podsystem lub znaczna semantyka ABI. To szacunki inżynierskie (ASSUMED),
bez deklaracji czasu. Przypisania beads są odczytane z S05/harden-dynlib/architektury; brak
eksportu Beads uniemożliwia potwierdzenie obecnego zakresu. Dla `op-s98.3` nie znaleziono
opisu w dostępnych plikach — nie przypisuję mu wymyślonego tytułu.

| Priorytet | M2 — loader/dynlib | Rozmiar | Istniejący bead / podstawa |
|---:|---|:---:|---|
| 1 | Granica wejściowa fake SELF: jawne odpakowanie z walidacją zakresów; decyzja narzędzie vs aktywator. B najpierw `.oelf` | M | op-s98.17 jako ustalenie spike'a; realizacja pod op-s98.1, dokładny podbead nieznany |
| 2 | Exec mapuje K, wejście K, AT_ENTRY aplikacji, AT_BASE K, poprawny stos i rollback | M | op-s98.1, S05 p. 5 |
| 3a | 599 obejmuje wszystkie korzenie z exec, ich zależności i cykle; zachować idempotencję | M | op-s98.2, S05/harden-dynlib |
| 3b | Ustalić i wdrożyć politykę dziesięciu unresolved GLOBAL i brakujących WEAK; diagnostyka z NID i dostawcą | M | op-s98.6, harden-dynlib (starsze S05 wskazuje jeszcze .2) |
| 10a | Dostęp do kompletu lokalnych modułów, dobór wersji Ssl/Ssl2 i obserwacja błędów preload, lista umożliwiająca dlsym firmware | M | op-s98.2; ścieżki sandbox współdzielone z M3 |
| 10c | Auxv wspólne dla K i statycznego musl: rozstrzygnąć kolizje typów i sprawdzić secure-start, bez usuwania potrzebnych danych Sony | M | op-s98.1; brak osobnego potwierdzonego podbeada |
| po hello | Walidacja wersji/atrybutów moduł/biblioteka, kolejność init wobec konsoli, flags 608/659, unload/COW/hash | L łącznie | epic op-s98; brak potwierdzonego przypisania dalszych podzadań; nie wszystko jest blokerem hello |

| Priorytet | M3 — init libkernel i gospodarz | Rozmiar | Istniejący bead / podstawa |
|---:|---|:---:|---|
| 4 | Kontrakty i żywe sloty FreeBSD rzeczywiście używane na starcie: pid, sygnały, wątek główny, I/O; zgodne układy COMPAT | M | M3.1 wskazane w S05; id podbeada niezweryfikowane |
| 5 | Adapter 202: appinfo, MIB 41, kern.sdk_version=11.00, pozostałe wymagane odczyty; nie zamienić passthrough w fałszywy sukces | M | op-gf6.5 dla appinfo; kern.sdk_version/41 wymagają doprecyzowania zakresu. Ochrona zapisów 202: op-s98.11 |
| 6 | 557/558 namedobj, powiązanie z mutexami i poprawne błędy | M | op-gf6.6 |
| 7 | MAP_SYSTEM i pozostałe faktycznie osiągane bity mmap, zachować izolację stron 16 KiB | M | op-gf6.7, S02/S05 |
| 8 | 588 mname, poprawna obsługa zakresów | S | op-gf6.8 |
| 9 | 586 + urządzenia dmem + ioctl rozmiaru/przydziału + mmap/mprotect z GPU prot | L | op-gf6.7 |
| 10b | Poll 209 dla obecnego auxv, fd 0–2 lub devfs null; spójne 585/602, układ /app0 i /data, cfg i log | M | M3.1 dla poll, op-gf6.3 dla /app0; osobnego id 585/602 brak w dostępnych dokumentach |
| warunkowo | 454 i kontekst wątków, gdy ślad B wykaże wolną ścieżkę mutexa; 558/finalizacja | L | S06/undecided; op-gf6.6 dla namedobj nie jest dowodem objęcia całego umtx |
| po diagnozie B | 587/610, regmgr, blockpool, IPC i pozostałe próby init z tolerowanymi błędami | M–L | op-gf6.5, .8; S05 nie wymagał sukcesu tych wywołań do main |

Nie zamyka to żadnego milestone'u. Brak COPY/pełnego unload, niepełne wersjonowanie czy brak
usług NP pozostają lukami zgodności, ale ta analiza nie podnosi ich automatycznie do warunków
tego jednego wydruku.

## 7. Co część B powinna zrobić najpierw

**Pierwsza próba: istniejący `exp_host.oelf` na aktualnym kernelu, bez zmiany tytułu**, w
izolowanym obrazie z modułami poza repo i `/data/opexp.cfg=hello601`. Cel pierwszego przebiegu
to uchwycić rozpoznanie obrazu, entry/AT_ENTRY oraz pierwsze zatrzymanie, nie oczekiwać hello.
Statyczna prognoza: `.oelf` przejdzie parser, proces wejdzie w crt bez wykonanego 599 i bez
libkernel. Osobny negatywny exec oryginalnego `eboot.bin` powinien pokazać brak rozpoznania
SELF. Nie traktować próby `.oelf` jako zaliczenia uruchomienia oryginalnego kontenera.

Potem B powinno najpierw dodać/wykorzystać poprawne wejście przez libkernel oraz objęcie jego
zależności przez 599, zapisując listę obiektów, pierwszą nierozwiązaną relokację i RIP. Bez
tego tracing syscalli dalszego init nie mierzy właściwej ścieżki. Po rozstrzygnięciu unresolved
imports przechodzić kolejne bariery 4–10, odtwarzając dowody S05, ale z tym buildem i jego
procparam. Zachować wszystkie ENOSYS/błędy; nie wdrażać zbiorczo zwracania zera ze stubów.

Przechwycenie powinno odróżniać: błąd exec/parsera, 599 i relokacje, init przed AT_ENTRY,
wejście do `main`, konfigurację/log oraz stempel firmware. Końcowe kryterium: sześć linii
`.app.expected` po normalizacji prefiksu i `{commit}`, zgodne `/data/opexp.log`, a następnie
osobne sprawdzenie wyjścia. Do sukcesu pełnego zadania należy wrócić z `.oelf` do niezmienionego
`eboot.bin` przez uzgodnioną granicę fake SELF.

## 8. Weryfikacja części A i ograniczenia

Nagłówki `.oelf` sprawdzono także `llvm-readelf -h -l`, nazwy importów `llvm-nm --undefined-only`
na wejściowym ELF. Niezależny od kernela odczyt struct/offsetów w Pythonie zliczył SCE symbole
i RELA/JMPREL, odtworzył mapy lokalnych id, domknął graf modułów i sprawdził dostawców NID.
Porównano nagłówki oraz cztery **całe** segmenty danych SELF z `.oelf`; nie zapisano ich kopii
do repo. Własny czytnik i wyniki robocze pozostają w `/tmp`, dokument zawiera tylko liczby,
adresy/NID jako odnośniki i opisy zachowania. Nie zapisano kodu, listingu ani bajtów Sony.

Stan runtime tego tytułu, dokładna selekcja preload dla jego SDK i appinfo, porządek init
wymagany przez konsolę, kontrakt unresolved GLOBAL oraz zachowanie 454 nadal wymagają pomiaru.
To jawne granice analizy statycznej, nie wyniki części B. Nie wykonano testów kernela ani VM.

Źródła w repo: [S04](s04-dynlib.md), [S05](s05-init-libkernel.md),
[sesja konsoli](console-2026-10-19.md), [S54](s54-experiment-host.md),
[utwardzenie dynlib](harden-dynlib.md), [architektura loadera](../architecture/04-loader-dynlib.md),
[ADR-000](../adr/ADR-000-pochodzenie-binariow-sony.md),
[imgact_sce](../../kernel/sys/compat/sce/imgact_sce.c),
[dynlib](../../kernel/sys/compat/sce/sce_dynlib.c),
[syscalle dynlib](../../kernel/sys/compat/sce/sce_dynlib_sys.c),
[adaptery VM/sysctl](../../kernel/sys/compat/sce/sce_vm.c),
[kontrakty](../../contracts/orbis/syscalls.toml).

## 9. Część B, przebieg 1

Diagnostyka hostowa 2026-10-19, gałąź `spike/s98-17-b`, baza `cff49d0`.
Źródło obserwacji VM: raport nadzorcy `/tmp/op-s98.17-partB-run1.txt`; w tej sesji
nie uruchamiano VM ani konsoli, nie używano sieci i nie wykonywano commitów.
Ponownie odczytano **własne homebrew** `obj/exp-host/{exp_host.oelf,eboot.bin}`;
rozmiary i oba SHA-256 są identyczne z tabelą części A. Nie czytano modułów Sony
i nie dodano żadnych ich bajtów do repozytorium.

### Przebieg zgłoszony przez nadzorcę

VM TCG, deklarowane źródła `main cff49d0`, `orbis.ko` ładowany przy starcie.
W gościu `/system/common/lib` zawierało odszyfrowane moduły 11.00 spoza repo,
`/app0` oba pliki homebrew, a `/data/opexp.cfg` wybierał `hello601`.

- `.oelf`: SIGSEGV, rc 139, sysvec `Orbis ELF64`, brak wejść Orbis w DTrace.
  Mapy aplikacji: RX `0x400000–0x4a8000`, R `0x4a8000–0x4b4000`,
  RW `0x4b4000–0x528000`; stały stos i shared page; brak libkernel.
  Core: RIP `0x6f8d6`, RSP `0x7fffffffb998`, RDI `0x7fffffffb9a0`, RSI 3, RDX 0.
- `eboot.bin`: `Exec format error`, rc 126, bez linii sce/imgact w kernel log.
- `/data/opexp.log` nie powstał.

### 1. Obraz jest dynamiczny; brak libkernel nie dowodzi ścieżki statycznej

W `cff49d0` aktywator rozpoznaje FE00/FE10 i PROCPARAM, a decyzję o formacie
podejmuje `sce_dynlib_load`, **nie tagi skanowane przez `imgact_sce`**:
`dyn == NULL && obj->dynlib == NULL && is_exec` ustawia `relocated=true`
dla obrazu statycznego. Brak tylko jednego z segmentów daje ENOEXEC.
Przy obu segmentach wykonywany jest `sce_parse_dynamic`, obiekt pozostaje
niezrelokowany/pending, a `imgact_sce` przy `!obj->relocated` ładuje libkernel.
Typ FE10 sam w sobie nie przesądza o dynamice; `PT_INTERP` nie wybiera rtld FreeBSD.

**Ten `.oelf` nie spełnia warunku statycznego.** Ma FE10, wejście `0x6f168`,
10 PHDR, `PT_DYNAMIC` (#4) na offsecie `0x1169c8`, filesz `0x1e0`, oraz
`PT_SCE_DYNLIBDATA` (#9) na `0x10bba8`, filesz `0xb000`, memsz 0.
Pierwszy zakres kończy się dokładnie na końcu drugiego. Są dwa LOAD, SCE_RELRO,
PROCPARAM, dwa INTERP, TLS i EH_FRAME — pełna tabela w sekcji 1 pozostaje aktualna.
Memsz 0 dla DYNLIBDATA nie usuwa jego danych: loader czyta je z pliku według filesz.
SCE string/symbol/RELA/JMPREL i tożsamość modułu przechodzą istniejący parser.

Harness kompilujący rzeczywisty C parsera obrazu oraz funkcje analizy tabel i blok
decyzji static/dynamic z `sce_dynlib.c` potwierdził dla **obu plików**, na kodzie
`cff49d0` i po poprawkach: preflight 0, parsowanie dynamiczne 0, static 0.
Każdy niepusty PHDR odczytany przez czytnik SELF daje identyczne dane jak `.oelf`.
To poprawne wejście dla naszego loadera; opakowanie SELF nie naprawia ani nie
przebudowuje jego tabel. Ogólne podejrzenie o pośredniej postaci OpenOrbis nie
wyjaśnia tego konkretnego pliku. Zalecenie części A „najpierw `.oelf`” było poprawne
jako próba izolująca kontener; nie obiecywało jeszcze przejścia inicjalizacji.

RIP można wyjaśnić bez zgadywania odczytu instrukcji z auxv: crt czyta argc z RDI,
wyznacza argv, a musl w `__init_libc` interpretuje auxv[23] jako AT_SECURE.
Writer FreeBSD daje pod 23 AT_STACKPROT=3; stąd wywołanie `poll(fds,3,0)` z
offsetu `0x6f2cb`. `poll@plt` jest na `0x6f8d0`; jego skok pośredni czyta GOT
o VA `0xb0270` (offset plikowy `0xb4270`). Wartość na dysku to **`0x6f8d6`**,
niezrelokowany adres kolejnej instrukcji PLT. Przy bazie `0x400000` wywołanie
z `0x46f8d0` skacze więc pod niezmapowane `0x6f8d6`. RSI=3, RDX=0 oraz
RDI=RSP+8 odpowiadają buforowi poll i adresowi powrotu na stosie. Nie dochodzi
do syscalla poll, co wyjaśnia pusty DTrace. To silna zgodność statyczna z raportem;
nie analizowano samego pliku core ani zawartości auxv z gościa.

### 2. SELF nie oblewa żadnego sprawdzenia profilu w `cff49d0`

Nagłówek ponownie sparsowany niezależnie przez `struct`: magic `0x1d3d154f`,
version/mode/endian/attributes `0/1/1/0x12`, key `0x101`, header `0x400`,
metadata `0x3d0`, filesize `787776`, entries `8`, flags `0x22`, reserved `0`.
ELF jest na `0x120`, extended info na `0x390`, ptype 1. Tabela wpisów:

| # | Properties | Offset SELF | filesz = memsz | Powiązanie |
|---:|---:|---:|---:|---|
| 0 | `0x110004` | `0x7d0` | `0x540` | metadata → SELF 1 |
| 1 | `0x2804` | `0xd10` | `0xa8000` | PHDR 0 |
| 2 | `0x310004` | `0xa8d10` | `0x60` | metadata → SELF 3 |
| 3 | `0x102804` | `0xa8d70` | `0xc000` | PHDR 1 |
| 4 | `0x510004` | `0xb4d70` | `0x20` | metadata → SELF 5 |
| 5 | `0x202804` | `0xb4d90` | `0x750` | PHDR 2 |
| 6 | `0x710004` | `0xb54e0` | `0x60` | metadata → SELF 7 |
| 7 | `0x902804` | `0xb5540` | `0xb000` | PHDR 9 |

**Lista niespełnionych kontroli jest pusta.** Sprawdzono wszystkie grupy warunków:
profil i długość pliku; parzystą liczbę wpisów i envelope
(`8*0x50+0x150=0x3d0`, `exinfo+0x70=0x400`); ELF64 LE AMD64 i granice PHDR;
ptype; brak encrypted/compressed/nieznanych bits; wyrównanie fizyczne 16 B,
rozłączność i granice wszystkich zakresów; równość filesz/memsz; metadata links
oraz rozmiary `ceil(filesz/0x4000)*0x20`; indeksy, typy i rozmiary providerów;
limit i rozłączność zakresów logicznych; pokrycie wszystkich PHDR, w tym DYNAMIC
w DYNLIBDATA; wyrównanie mapowań 16 KiB, filesz≤memsz, granice VA i entry w tekście.
Nie należy zmieniać masek properties, oczekiwać wyrównania payloadu SELF do 16 KiB
ani uznawać DYNLIBDATA memsz 0 za brak segmentu.

Wspólnie oba objawy pasują do uruchomienia **orbis.ko sprzed M2**: tam nawet
dynamiczny executable startował bezpośrednio, a SELF nie był rozpoznawany
(fallthrough −1, końcowe ENOEXEC bez logu SCE). To hipoteza o wdrożeniu, nie dowód
tożsamości modułu w gościu. HEAD hosta i napis `Orbis ELF64` nie identyfikują
załadowanego `.ko`. Alternatywą są inne bajty plików w gościu. Raport nie zawiera
hashy modułu/pliku gościa, więc nie da się uczciwie przypisać odmowy do konkretnego
warunku parsera. Przed kolejnym przebiegiem nadzorca powinien porównać hash
zbudowanego, zainstalowanego i faktycznie ładowanego modułu oraz obu wejść w gościu.

### Poprawki i walidacja hostowa

Nie ma uzasadnionej poprawki formatu dla tych dwóch poprawnych plików. Wprowadzono
minimalne poprawki diagnostyki i jawności wyboru ścieżki:

- `imgact_sce` wybiera libkernel po obecności `obj->dynlib`, niezależnie od cyklu
  życia flagi `relocated`. Dla badanych plików decyzja jest taka sama jak w M2.
- `sce_image_structure` przed `exec_new_vmspace` odrzuca niepełną parę segmentów
  dynamicznych, duplikaty, puste tablice i częściowy wpis Elf64_Dyn. Oba segmenty
  nieobecne nadal pozwalają uruchamiać własne statyczne fixture.
- W `sce_image_open` wszystkie ENOEXEC przechodzą jednym wyjściem logującym.
  Wcześniej brakowało logu dla nieregularnego pliku oraz krótkich/błędnych odczytów
  tabeli SELF, ELF, PHDR i extended info (`goto out` omijało `bad`). Początkowy
  krótki nagłówek już miał diagnostykę. `sce_image_read` loguje teraz również
  niepokryty zakres logiczny i błędny/krótki odczyt fizyczny. Każda odmowa daje
  jedną nazwaną linię przez istniejący `sce_dynlib_refused` (limit 50/s);
  oryginalne błędy I/O, np. EIO, pozostają zachowane.

Testy `tests/orbis/test_sce_image.py` i adapter `host/sce_image_shim.h` kompilują
produkcyjny C na hoście, budują własny freestanding executable z `images/`,
dodają opisany wyżej układ OpenOrbis i generują SELF algorytmem `fake_self`
z `build.py` (osobne nagłówki i pary metadata/data jak create-fself).
Nie kopiują binarnego gospodarza do fixture. Obejmują FE00/FE10, static/dynamic,
oba kontenery, odczyt każdego PHDR, brakujące/puste/powtórzone nagłówki, odrzucanie
encrypted/compressed i wadliwych metadata oraz wymuszone krótkie odczyty,
ENOEXEC/EIO na każdym wyjściu I/O parsera; liczą dokładnie jedno wywołanie loggera.
Adapter nie testuje blokad vnode, limitera czasu, mapowania VM ani wykonania crt.

Wyniki: 7 nowych testów hostowych i 5 istniejących testów `test_run.py` — sukces
(`python3 -m unittest discover -s tests/orbis -p 'test_*.py' -v`). Czytnik przeszedł
także wcześniejsze 30 negatywnych i 3 poprawne fixture własnych buildów
z `/tmp/op-s98-round3`. Harness oryginalnego parsera `cff49d0` odtworzył ENOEXEC
bez logu po wymuszeniu krótkiego odczytu tabeli SELF; poprawiony loguje raz.
Cross-kompilacja 14 jednostek modułu przez Clang 21 i link `ld.lld -r` do
`/tmp/op-s98-B-kmod-qdgh41c1/orbis.ko` — sukces z istniejącymi nagłówkami
OPENPROSPERO; to nie pełny build kernela ani próba załadowania modułu.
Pierwsze ręczne wywołanie zatrzymało się na istniejącym pointer-sign w SHA1
w niezmienionym `sce_dynlib.c`; powtórzenie użyło dla tej jednostki
`-Wno-pointer-sign`, zgodnie z `sys/conf/kern.mk` FreeBSD. Zmienione jednostki
przeszły pełne `-Werror`. Beads: `bd prime/show/update op-s98.17 --claim`
zgłosiły `openat LOCK: operation not permitted` (update/show także workspace gate
poza worktree); stan zadania pozostał bez zmian. Nie wykonywano sync ani push.

## 10. Część B, przebieg 2

Źródło: odczytany raport nadzorcy `/tmp/op-s98.17-partB-run2.txt`, 2026-10-19,
gałąź `spike/s98-17-b`, commit `5204346` zbudowany w jego worktree.
Poniższe obserwacje wykonania pochodzą z tego raportu; w tej sesji wykonano
wyłącznie kontrole hostowe, bez VM, `check.sh`, konsoli, sieci i commitów.
Nie odczytywano ani nie dodawano bajtów modułów Sony.

### Wynik wykonania i korekta przebiegu 1

Rzeczywisty OpenOrbis fake SELF `./eboot.bin` oraz `./exp_host.oelf` przechodzą
teraz exec i wejście przez **rzeczywisty libkernel**. Executable jest mapowany
pod `0x400000`, libkernel i osiem dalszych modułów od `0x800000000`
(27 referencji); stały stos i shared page są zgodne z założeniami.

Pierwszy syscall Orbis to **599 `dynlib_process_needed_and_relocate`**.
Zwraca errno 2 (`ENOENT`); kernel zgłasza:

```text
sce: pid N (eboot.bin): unsupported dynlib: libSceLibcInternal: cannot bind cjt-4ySmYTs#A#B (error 2)
```

Następnie libkernel kończy się `SIGBUS` (sygnał 10), RIP `0x800028742`,
wewnątrz pierwszego modułu mapowanego pod `0x800000000`, RSP około
`0x7fffffffbb20`. `/data/opexp.log` nie powstaje. Exec, kontener fake SELF
i wejście przez libkernel działają; następną blokadą jest **3b: nierozwiązany
import w libSceLibcInternal (`op-s98.6`)**, a następnie obsługa błędu 599
przez libkernel, która w tym przebiegu prowadzi do SIGBUS.

Raport potwierdza hipotezę z przebiegu 1: użyto wówczas **starego `orbis.ko`
z wcześniejszego buildu głównego drzewa**. Pułapka: ścieżka obiektowa pod
`MAKEOBJDIRPREFIX` odwzorowuje ścieżkę drzewa źródłowego; build z worktree
ma inny katalog wynikowy modułu niż build głównego drzewa. Skopiowanie `.ko`
ze starej ścieżki może więc wdrożyć stary moduł mimo udanego nowego buildu.
Należy sprawdzać ścieżkę i hash konkretnego artefaktu budowanego, instalowanego
i ładowanego. Wyników przebiegu 1 nie należy przypisywać parserowi `5204346`.

### Poprawki po niezależnym przeglądzie

- Wspólny `sce_dynlib_refused` ogranicza odczyt i długość każdego pola
  tekstowego: `p_comm`, ścieżki/nazwy oraz powodu odmowy. Bajty sterujące
  poniżej `0x20` oraz `0x7f`, w tym newline i ESC, zapisuje jako `\xHH`;
  obcięcie pola nie rozcina sekwencji escape. Obejmuje to wszystkich
  wywołujących helper, w tym odmowy `sce_image_open/read`.
- Mutex chroni wspólne `last/curpps` przez całe `ppsratecheck`; limit pozostaje
  50/s dla wszystkich procesów łącznie. Samo logowanie odbywa się po zwolnieniu
  mutexu.
- Klasyfikator hostowy kompiluje teraz także produkcyjne przypadki
  `PT_DYNAMIC` i `PT_SCE_DYNLIBDATA` z `sce_dynlib_load`, wraz z walidacją
  i odczytem, zamiast własnej kopii pętli odczytu. Własne fixture ELF i SELF
  obejmują DYNAMIC 65520/65536/65552 B (pełne wpisy `Elf64_Dyn`) oraz
  DYNLIBDATA 16777215/16777216/16777217 B. Wszystkie przechodzą preflight
  obrazu; wartości ponad limit odrzuca właściwy kod loadera.

Walidacja hostowa: `python3 -m unittest discover -s tests/orbis -p 'test_*.py' -v`
— 17 testów, sukces. Harness loggera kompiluje rzeczywisty helper; sprawdza
wszystkie niezerowe bajty sterujące ASCII w każdym polu, długie pola oraz
obcinanie escape. Adapter pthread i stały zegar sprawdzają ochronę limitera
oraz 50 dopuszczonych logów przy 1600 odmowach z 16 wątków, w dwóch kolejnych
oknach czasu. To test kontraktu blokady i limitu na hoście, nie pomiar czasu
ani wykonania blokad w kernelu. Hostowe harnessy kompilują C z `-Wall -Werror`.
Zmieniony `sce_dynlib.c` przeszedł również hostową cross-kompilację dla FreeBSD
amd64 z rzeczywistymi nagłówkami OPENPROSPERO i `-Wall -Werror`, z istniejącym
wyjątkiem `-Wno-pointer-sign` dla SHA1. Wynik:
`/tmp/op-s98-B-run2-kmod-ic2elb05/sce_dynlib.o`; nie ładowano go do kernela.
`git diff --check` — sukces. Beads nadal niedostępny: `bd prime`,
`bd show op-s98.17` i `bd update op-s98.17 --claim` zgłaszają
`openat LOCK: operation not permitted`; stan zadania pozostaje bez zmian.

## 11. Część B, przebieg 3

2026-10-20, `main` w `9ff938c` (po op-s98.6), obraz zbudowany z tego samego drzewa co kernel
(`tools/check.sh all`, potem `IMAGE_EXTRA=… tools/build/mkimage.sh`). Moduły Sony tylko w obrazie VM.

- 599 kończy się sukcesem: brakujące importy `libSceLibcInternal` dostają wartownika (op-s98.6).
- Dalej libkernel woła kolejno: sysctl, 608 dla każdego modułu, 600 (`get_proc_param`), 340, 592
  (`get_list`), znowu 340 i 608, potem **20 (`getpid`)**. 20 i 340 (`sigprocmask`) nie ma w tablicy
  Orbis: zwracają `ENOSYS` (errno 78), kernel loguje `unknown syscall`. Sysctl przed i po 599 zwraca
  raz errno 3 (do sprawdzenia, który MIB).
- Po 20 libkernel woła funkcję z wynikiem `getpid` jako argumentem; ta zwraca wartość ujemną
  i libkernel kończy się własną asercją (komunikat z linią 1488, potem `int $0x44`). `int $0x44`
  bez bramki w IDT daje #GP, więc proces ginie z SIGBUS: `rip 0x800029962` w libkernel, ten sam
  w `eboot.bin` i `exp_host.oelf`. `/data/opexp.log` nie powstaje; `main` nie zostaje osiągnięty.
- Wniosek: następna przeszkoda to syscalle FreeBSD ze startu libkernel (lista z S05, bead
  `op-gf6.10`), zaczynając od 20 i 340. Doładowanie modułów (31 w grze wobec 9 u nas) jeszcze nie
  zostało osiągnięte.

## 12. Część B, przebieg 4

2026-10-20, `main` w `7f18ea9` (po op-gf6.10). 20 (`getpid`) i 340 (`sigprocmask`) działają.
Start staje teraz na pierwszym sysctl po `getpid`: `{1,14,35,pid}` (appinfo) z buforem 72 B
zwraca `ENOMEM`. MIB idzie do natywnego FreeBSD, gdzie `{1,14,35}` to `KERN_PROC_ENV`
(środowisko procesu), więc bufor jest za mały. Libkernel kończy się tą samą asercją
(`int $0x44`, `rip 0x800029962`, SIGBUS) w `eboot.bin` i `exp_host.oelf`. Sysctl z `namelen` 4 przed
599 to ten sam MIB z `pid` (wcześniej -1, stąd `ESRCH` w przebiegu 3).

Następna przeszkoda: adapter 202 dla appinfo i pozostałych sysctl Sony ze startu (`op-gf6.9`,
część odczytu z `op-gf6.5`).

## 13. Część B, przebieg 5

2026-10-20, `main` w `6c8c5ab` (po op-gf6.9). Oba sysctl appinfo `{1,14,35,pid}` kończą się
sukcesem. Dalej libkernel woła 600, **610** (`ENOSYS`), 600, **532** `regmgr_call` (`ENOSYS`), 600,
`getpid`, **587** `get_authinfo` (`ENOSYS`), a ostatnie wywołanie przed błędem to **557**
`namedobj_create` (`ENOSYS`). Proces ginie z SIGBUS w `libSceLibcInternal` pod `rip 0x8000c5954`
(offset 0x35954 tego modułu: funkcja z samym `int $0x44`, czyli pułapka libc), w `eboot.bin` i
`exp_host.oelf` tak samo. To zgadza się z S05: brak 557 jest krytyczny (mutex libc), a 532 był
tolerowany.

Następna przeszkoda: 557/558 (`op-gf6.6`). 587 i 610 (`op-gf6.5`) idą zaraz po nim.

## 14. Część B, przebieg 6

2026-10-20, `main` w `06ce4ce` (po op-gf6.6). 557 zwraca id 1 (nazwa z libc, typ 0x101). Kolejne
wywołanie to 477 `mmap(0x880000000, 16 MiB, RW, 0x3000)`: 0x3000 = `MAP_SYSTEM` (0x2000) |
`MAP_ANON` (0x1000), adres jako wskazówka. Adapter odrzuca bit 0x2000 z `EINVAL` (`unsupported
mmap`). Potem libc woła 601 `mdbg_service` z op 3 (`ENOSYS`, `unsupported mdbg_service: op 3`)
i kończy się instrukcją niedozwoloną: SIGILL pod `rip 0x8000bf383` w `libSceLibcInternal`
(offset 0x2f383), w `eboot.bin` i `exp_host.oelf` tak samo. 610, 532 i 587 nadal dają `ENOSYS`
bez skutków na tej ścieżce.

Następna przeszkoda: tłumaczenie bitu `MAP_SYSTEM` w adapterze 477 (rozdział 05; część
`op-gf6.7`). Op 3 w 601 to najpewniej zgłoszenie błędu sterty przed przerwaniem, do potwierdzenia
po naprawie `mmap`.

## 15. Część B, przebieg 7

2026-10-20, `main` w `38c8c6c` (po op-gf6.14). `mmap(0x880000000, 16 MiB, RW, MAP_SYSTEM|MAP_ANON)`
kończy się sukcesem pod adresem wskazówki 0x880000000 (dtrace drukuje dolne 32 bity wyniku jako
-2147483648). Następne wywołanie libc to **588** (`mname`, nazwa zakresu pamięci), `ENOSYS`; zaraz po
nim libc woła 601 op 3 (`sceKernelDebugRaiseException`) i kończy się SIGILL pod tym samym
`rip 0x8000bf383`, co w przebiegu 6. Libc traktuje więc niepowodzenie 588 dla swojej sterty jako błąd
krytyczny.

Następna przeszkoda: 588 (część `op-gf6.8`).

## 16. Część B, przebieg 8 — `main` osiągnięty

2026-10-20, `main` w `270fbb4` (po op-gf6.15). **Start libkernel i libc przechodzi do końca, a
aplikacja-gospodarz wchodzi w `main`:** pisze na stdout `**** Base Mode ****` i
`Gnm Initialize() error:0`, a potem na stderr
`eboot.bin: failed to choose direct memory pool: Function not implemented` i kończy się
`exit(1)` (bez sygnału, bez rdzenia). To samo w `exp_host.oelf`. Tekst błędu pochodzi z samej
aplikacji: wybór puli direct memory woła **586** (`ENOSYS`).

Po drodze `ENOSYS` dają też, bez skutku dla startu: 610, 532, 587, 585, 602, **5** (`open`),
**54** (`ioctl`); 591 (`dlsym`) zwraca `ESRCH` dla dwóch symboli, a sysctl
`kern.proc.ptc` i `vm.ps4dev.trcmem_total` dają `ENOENT` (wartości nie są zmierzone). libc tworzy
kolejne obiekty nazwane (id 2–14).

Następna przeszkoda: direct memory, czyli 586 i `/dev/dmem*` (`op-gf6.7`); zaraz po nim 5 i 54
(`open`/`ioctl` urządzeń, z których korzysta Gnm), a do wyniku eksperymentu `/data/opexp.cfg`.

## 17. Część B, przebieg 9

2026-10-20, `main` w `192b5dd` (po kroku 1 direct memory, op-gf6.7; pierwszy przebieg z nowym
kanałem wyników op-57b). Wybór puli direct memory przechodzi (586, `open` `/dev/dmem*`, ioctl
rozmiaru). Aplikacja pisze dalej, aż do błędu sterty systemowej Sysmodule:

```
**** Base Mode ****
Gnm Initialize() error:0
eboot.bin: failed to initialize blockpool: Function not implemented
sce::Gnm::Initialize Error: Get CU Mask Fails (0)
dipsw [0x06]: open failed, err = 0x80020002
[Sysmodule(1263) 1080] sceKernelGetModuleInfo() fails (80020000)
[Sysmodule(1263) 414] ps4GetProcessInfo() fails (ffffffff)
Bus error (core dumped)
```

Ślad syscalli po starcie: 653 `blockpool_open` (`ENOSYS`, tylko log), `/dev/dipsw` nie istnieje
(`ENOENT`), **593** (`ENOSYS`; w sesji konsoli 593 pisze 0x160 B, czyli `sceKernelGetModuleInfo`),
605 (`ENOSYS`), sysctl z `namelen` 3, a potem **594 `dynlib_load_prx`** zwraca `ENOENT` (ścieżka
modułu do odczytania w następnym przebiegu). Proces ginie z SIGBUS pod `rip 0x80002a1fa`
w libkernel (najpewniej asercja po nieudanym ładowaniu modułu), w `eboot.bin` i `exp_host.oelf`
tak samo. „Get CU Mask Fails” to Gnm bez `/dev/gc` — nie zatrzymuje startu.

Następne przeszkody: 593 (`get_module_info`) i ładowanie modułów przez Sysmodule (594 z modułami
spoza obrazu, preload 31 modułów gry, część A §2); potem `/dev/dipsw`, blockpool 653 i GPU.

### Rozpoznanie z obrazem gałęzi `m2/module-info` (593)

Z działającym 593 komunikaty Sysmodule o `sceKernelGetModuleInfo` znikają. dtrace z `copyinstr`
pokazuje ścieżkę nieudanego 594: **`/(null)/common/lib/libSceSysmodule.sprx`**. libkernel składa ją
z szablonu `/%s/common/lib/...` (wariant sandbox, S05 krok 10), bo 585 `is_in_sandbox` daje `ENOSYS`,
a 602 `randomized_path` też `ENOSYS`, więc słowo sandboxa to `NULL`. Proces gospodarza GoldHEN na
konsoli dostał 585 = 0 i 602 = sukces z pustym tekstem (`s05_init_values.expected`), czyli wariant
`/system/common/lib`. Następna przeszkoda: 585 i 602 dla procesów Sony (`op-gf6.11`), spójnie
z niesandboxowanym układem plików.

## 18. Część B, przebieg 10 — preload modułów działa

2026-10-20, `main` w `32a7b07` (po 593 i 585/602). libkernel ładuje Sysmodule z
`/system/common/lib`, a Sysmodule doładowuje przez 594 **24 moduły** (lista z dtrace `copyinstr`:
libc, DiscMap, Fios2, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut, AudioOut, AudioIn, Ajm, Pad,
Camera, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi, SaveData, SystemService, Sysmodule),
zgodnie z kolejnością S05 (§2). Jedyny nieudany: `libSceNpCommon` potrzebuje `libSceDipsw`, którego
nie ma w obrazie ani w lokalnym store (store ma tylko `system/common/lib`; Dipsw leży na konsoli
w `system/priv/lib`).

Aplikacja idzie dalej i loguje kolejne braki (żaden sam nie zatrzymuje startu):
`/dev/dipsw` nie istnieje (`isDevelopmentMode dipsw open failed`, wiele razy),
`[DiskMap BitmapInfo] socket() failed` (97 `socket` nie jest żywe), 653 blockpool, Gnm bez `/dev/gc`.
Ostatnie przed błędem:

```
[IPMI(1263) 153] sceIpmiMgrCreateClient, pServiceName[SceLncService], pClient=…, m_clientKid=0x8002004E
[IPMI(1263) 115] ClientImpl::~ClientImpl(), m_clientKid(0x8002004e:) has not been destroyed.
Illegal instruction (core dumped)
```

Klient IPMI do usługi `SceLncService` (launcher) nie powstaje: 622 (wywołanie IPMI) daje `ENOSYS`
(0x8002004E = `ENOSYS`), a moduł kończy się SIGILL pod `rip 0x80026c318`. To pierwszy punkt, w którym
tytuł potrzebuje **usługi systemowej** przez IPC — obszar rozdziału 08 (S15, `op-5ry.19`).

Następne przeszkody, od największej: IPMI 622 i usługa `SceLncService` (projekt, rozdział 08);
`libSceDipsw` i inne moduły z `system/priv/lib` (dane od właściciela); `/dev/dipsw`; 97 `socket`.

## 19. Część B, przebieg 11

2026-10-20, `main` w `55c3b83` (po op-s98.20), obraz z modułami `system/priv/lib` z dumpu 11.00
(poza repo). `libSceDipsw` ładuje się (brak błędu `NpCommon needs libSceDipsw`). Start dochodzi
do pierwszych wywołań usług przez IPMI i na nich staje:

```
[NpMgrSdkInit   ] sceNpManagerPrxStart() sceNpManagerIntInit failed. ret = 0x8002004e
[SceLncUtil] …lnc_util_ipc_client.cpp(418) getAppStatus: LNC_ISOK::0x80940001
Bus error (core dumped)
```

Oba błędy to brak 622 (`ENOSYS`): NpManager nie łączy się z `SceNpMgrIpc`, a LncUtil nie dostaje
statusu aplikacji od `SceLncService` (`0x30013`, S22 §5). Dalszy postęp wymaga IPMI (`op-gf6.16`,
czeka na pomiar `op-5ry.58`) i oryginalnych usług SysCore/ShellCore (`op-gf6.19`, rozdział 08).

## 20. Część B, przebiegi 12 i 13

2026-10-21. Przebieg 12, `main` w `a55fae8` (po IPMI krok 1): od op-gf6.5 proces dostaje
zmierzony profil tytułu, więc Sysmodule ładuje `libSceFios2` i `libc` z `/app0/sce_module`
(jak na konsoli), a nie z `/system/common/lib`. Obraz VM nie miał tego katalogu; po dodaniu
modułów z paczki OpenOrbis (poza repo) loader odrzucał je jako `overlapping SELF logical
ranges`. Poprawione w op-s98.22 (`7602195`, `docs/research/m2-self-overlap.md`).

Przebieg 13, `main` w `7602195`: preload 26 modułów kończy się sukcesem, start dochodzi do tego
samego miejsca co przebieg 11 (komunikaty NpMgr `0x8002004e` i LncUtil `0x80940001`, potem
SIGBUS w `eboot.bin` pod `rip 0x46f2d4`). Ślad dtrace parujący każde `ENOSYS` z numerem
pokazuje, że **eboot nie woła 622 ani razu**; wniosek z przebiegu 11 (brak 622) był błędny.
`ENOSYS` dostają kolejno: 532 `regmgr_call`, 653 `blockpool_open`, 612, 605, **97 `socket`**,
99 `netcontrol`, 113 `socketex`, **538 `evf_create`**, **480 `ftruncate`**, **209 `poll`**.

- Komunikat NpMgr pada zaraz po 538 (`evf_create`): `0x8002004e` to `ENOSYS` z event flag,
  nie z IPMI (`op-gf6.17`).
- Komunikat LncUtil nie ma przed sobą żadnego `ENOSYS` od 538; jego przyczyna jest do
  ustalenia, gdy klient IPMI dojdzie do 622.
- Ostatnie wywołania przed SIGBUS: `shm_open` (sukces), 480 `ftruncate` (`ENOSYS`), 209 `poll`
  (`ENOSYS`). Obiekt pamięci współdzielonej zostaje z rozmiarem 0, a dostęp do jego mapowania
  daje SIGBUS.

Następne przeszkody: syscalle klasy `freebsd` z kontraktu, które nadal są `missing` (189 z 364,
m.in. 97, 209, 480), oraz 538 i reszta event flag (`op-gf6.17`).
