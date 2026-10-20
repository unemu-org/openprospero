# M3: tożsamość procesu Sony (authinfo, typ procesu, IDPS)

Zadanie `op-gf6.5`. Data: 2026-10-20. Mac, gałąź `m3/authinfo` od `3c0f777`. Poprawki po
przeglądzie Sol i po przebiegu `tests/experiments/m3_authinfo.c` na PS4 11.00 (proces gry,
`tests/experiments/m3_authinfo.app.expected`, commit `084d9cf`).
Podstawa: rozdział 08 („Uprawnienia”), [S16](s16-authinfo.md), [S05](s05-init-libkernel.md),
[S23](s23-syscore-boot.md), [s98-17](s98-17-eboot-blockers.md) §13–§19,
[m3-sysctl-sony](m3-sysctl-sony.md).

Oznaczenia:

- **MEASURED**: pomiar na konsoli albo w VM;
- **READ**: przeczytane w deasemblacji odszyfrowanych modułów 11.00 (lokalnie, capstone 5.0.7,
  tylko do odczytu, poza repozytorium) albo w źródłach FreeBSD przy pinie;
- **ASSUMED**: wybór albo wniosek bez pomiaru.

Adresy to adresy wirtualne modułów PS4 11.00. W repozytorium są tylko opisy zachowania, numery
i stałe liczbowe, nie bajty ani listingi Sony.

## 1. Wynik w skrócie

- Kernel daje procesowi Sony authinfo (0x88 B) i typ procesu przy `exec`, wyłącznie z
  `runtime/policies/authinfo.toml`.
- `tools/contracts` kompiluje plik do `kernel/sys/compat/sce/sce_authinfo_policy.h` (tablica
  inicjalizatorów C, commitowana). `contracts.py check` odrzuca dryf, jak przy `syscalls.master`,
  i porównuje wpisy `fixture:` z rekordami konsoli w repozytorium. Nie ma parsera TOML w kernelu
  ani nowego kroku builda.
- Binarium rozpoznaje ścieżka jego vnode liczona od vnode katalogu głównego jaila. Nieznane
  binarium dostaje profil tytułu, **zmierzony**: authid 0, `caps[0]` = `0x2000000000000000`
  (bit 61), reszta zero, typ 0.
- Żywe są 587 `get_authinfo` i 610 `budget_get_ptype` (tylko tablica Orbis) z konwencjami pid
  zmierzonymi na konsoli, oraz `machdep.idps` (tylko adapter 202 Orbis): `name2oid` działa, a
  odczyt wartości przez tytuł kończy się SIGSYS, jak na konsoli.
- 607 `get_self_auth_info` zostaje `missing` (`ENOSYS`): tytuł na konsoli dostaje `ENOENT` dla
  każdej ścieżki systemowej i `EPERM` dla własnego `eboot.bin`, więc ABI nie jest ustalone.
- appinfo zostaje zerem przy `exec`: wypełnia go proces uruchamiający, nie kernel (§5.4).
- Tożsamości systemowe (SceSysCore, SceShellCore) pozostają jawnymi założeniami: tytuł nie może
  ich odczytać (607), a caps i attrs nie są wymyślane.

## 2. Jak kernel dostaje politykę

### Wybór: generator w `tools/contracts`, nagłówek w repozytorium

| Wariant | Ocena |
|---|---|
| Parser TOML w kernelu | Odrzucony: nowy format w kernelu, nowy kod analizujący dane wejściowe w ring 0. |
| Polityka ładowana z userspace (sysctl, ioctl, plik czytany przez nadzorcę) | Odrzucony na teraz: nowy interfejs i nowy proces, a do tego okno, w którym proces Sony startuje bez polityki. Rozdział 08 mówi „wyłącznie z tego pliku”. |
| Osobny krok builda (generator wołany z Makefile modułu) | Odrzucony: nowy krok i zależność builda od Pythona przy kernelu. |
| **Generator w `tools/contracts`, wynik commitowany, `check` pilnuje zgodności** | **Wybrany.** Ten sam mechanizm co `syscalls.master` i `*_layout.h`: jeden generator po stronie OpenProspero (rozdział 11), jeden krok `contracts` w `tools/check.sh`, kernel kompiluje zwykły nagłówek. |

- Moduł: `tools/contracts/authinfo.py`. `contracts.py gen` pisze nagłówek, `contracts.py check`
  porównuje go z plikiem polityki i sprawdza wpisy `store:` względem store.
- Walidacja pliku: dokładnie `[default]` i `[[binary]]`; każdy wpis ma `authid`, 4 × `caps`,
  4 × `attrs` (u64 jako tekst `0x…`), `ptype` (int 0…0x7fffffff) i `source`.
- `source` to `store:<ścieżka względna w store>`, `fixture:<tests/experiments/….expected>#<rekord>[+<rekord>…][; uwaga]`
  albo `assumed: <powód>`. Pusty powód jest błędem. Profil domyślny nie może mieć `store:` (nie
  opisuje żadnego pliku).
- `fixture:` wskazuje rekordy `sce.authinfo` eksperymentu `m3_authinfo`: rekord `A1 587 …` musi
  być udany (rc 0, ogon zerowy, kanarek nietknięty) i mieć te same authid, caps i attrs; rekord
  `A3 610 …` ten sam typ procesu. Każdy rekord musi wystąpić dokładnie raz, a źródło `fixture:`
  musi pokrywać wszystkie pola (co najmniej jeden rekord A1 i jeden A3); pola niezmierzone
  wymagają wpisu `assumed:`.
- Ścieżka musi być bezwzględna, znormalizowana (bez `.`, `..`, `//`, końcowego `/`), z
  drukowalnych znaków ASCII bez cudzysłowu i backslasha, najwyżej 1023 bajty. Duplikat jest błędem.
- Wpis `store:` wskazuje `<moduł>.authinfo.json` w formacie S16 (`ps4-abi-authinfo/1`).
  `check` porównuje `source_path`, authid, caps i attrs. Store jest poza repozytorium
  (`$PS4ABI_STORE`, domyślnie `~/ps4-abi-store`). Brak store przy istniejącym wpisie `store:` to
  błąd, nie pominięcie. Dziś nie ma żadnego wpisu `store:` (S16: store nie ma authinfo), więc
  `check` nie czyta store.
- Nagłówek trzyma też źródło każdego wpisu jako komentarz.

### Klucz tożsamości: ścieżka vnode w jailu

Kernel idzie w górę drzewa vnode od wykonywanego pliku (`vn_vptocnp(9)`: nazwa i rodzic, z
cache nazw albo `VOP_VPTOCNP`), aż dojdzie do vnode katalogu głównego jaila wołającego
(`cr_prison->pr_root`, pole stałe od utworzenia jaila; `rootvnode` dla prison0). Korzeń
zamontowanego systemu plików przechodzi na przykryty vnode, jak `vn_fullpath_dir()` (z tym samym
sprawdzeniem odmontowania pod blokadą vnode). Złożoną ścieżkę porównuje dokładnie, bajt po bajcie,
ze ścieżkami z polityki. Dojście do `rootvnode` przed `pr_root` znaczy „poza jailem”.

Dlaczego przejście po vnode (przegląd Sol, dwie rundy): napis `pr_path` jest ustalany przy
tworzeniu jaila i nie śledzi zmiany nazwy katalogu na hoście, a dwa osobne wywołania
`vn_fullpath_global` (pliku i `pr_root`) nie mają wspólnej migawki: zmiana nazwy katalogu
głównego między nimi dawała prawidłowemu SysCore profil tytułu. Przejście kończy się na
tożsamości vnode `pr_root`, więc nazwa katalogu głównego i jego przodków nie jest w ogóle czytana.
Wybrałem przejście zamiast ponawiania z walidacją, bo KPI FreeBSD daje je czysto: `vn_vptocnp`,
`VV_ROOT`, `mnt_vnodecovered`/`v_mountedhere`, `VN_IS_DOOMED` i `rootvnode` są eksportowane, a
pętla to ta sama co w `vn_fullpath_dir` (statycznej). Zmiana nazwy składowej *poniżej* korzenia
jaila w trakcie przejścia może dać nazwę mieszaną, jak w każdym `vn_fullpath`; wynikiem jest wtedy
najwyżej profil tytułu.

| Kandydat | Ocena |
|---|---|
| **Przejście po vnode do `pr_root`** | **Wybrany.** Te same ścieżki co na konsoli (`/system/sys/SceSysCore.elf`), działa dla ELF-ów z dumpu i fake SELF, koszt jednego przejścia po cache nazw na `exec`. |
| Napis `pr_path` | Odrzucony (przegląd Sol): nie śledzi zmiany nazwy katalogu głównego jaila. |
| Dwa `vn_fullpath_global` (plik i `pr_root`) i obcięcie przedrostka | Odrzucony (przegląd Sol): brak wspólnej migawki; zmiana nazwy między wywołaniami gubi dopasowanie. |
| Ścieżka podana do `execve` (`imgp->execpath`) | Odrzucony: względna wobec chroot, nie rozwiązuje symlinków, zależy od wołającego. |
| `vn_fullpath_jail` | Odrzucony: dla procesu spoza jaila pierwszy `chroot` ustawia `pwd_jdir` (READ, `pwd_chroot`, `kern_descrip.c`), więc chroot zmieniałby tożsamość. |
| Skrót treści pliku | Odrzucony na teraz: czytanie całego pliku przy każdym `exec`; plik na obrazie (fake SELF) ma inny skrót niż ELF w store; store nie ma skrótów. Może wrócić jako dodatkowe pole wpisu. |
| Pola nagłówka SELF (authid, typ programu) | Odrzucony: ELF-y z dumpu nie mają nagłówka SELF (S16), nagłówek nie niesie caps ani attrs, a w fake SELF authid jest wartością domyślną narzędzia. Nagłówek nie jest uwierzytelniony (`sce_image.c`). |

**Zaufanie.** Rozpoznanie po nazwie jest tylko tak wiarygodne jak drzewo plików. Kto może
utworzyć plik pod ścieżką z polityki (albo podmienić `/system` w jailu), ten dostaje tożsamość
systemową. Warunkiem jest więc `/system` w jailu zamontowany tylko do odczytu przez nadzorcę i
niezapisywalny dla procesów jaila; kernel tego dziś nie sprawdza. Do czasu egzekwowania tego
warunku (zadanie nadzorcy) wpisy systemowe nie mogą być podstawą decyzji bezpieczeństwa w kernelu.

Skutki (sprawdzone testami w gościu i na hoście):

- **Symlink** nie jest tożsamością: liczy się nazwa vnode celu.
- **chroot** nie zmienia ścieżki (przejście kończy się na `pr_root`, nie na katalogu chroot). Proces Sony i tak nie ma
  `chroot` (61 jest wstrzymane, rozdział 03).
- **Jail**: ścieżka liczy się od katalogu głównego jaila, z granicą na składowej (`/j/orbis`
  nie pasuje do `/j/orbisx/...`); zmiana nazwy katalogu głównego albo jego przodków na hoście,
  także w trakcie przejścia, nie zmienia wyniku. Punkty montowania (np. `/system` z nullfs) są
  przechodzone.
- **Twardy link**: cache nazw może zwrócić dowolną nazwę tego samego pliku; link w zapisywalnym
  katalogu daje najwyżej profil tytułu albo ten sam wpis.
- **Nierozwiązana nazwa** (brak wpisu w cache nazw, vnode odzyskany, odmontowanie w trakcie,
  plik poza jailem, vnode niebędący plikiem regularnym): profil tytułu i jedna linia `sce: … unsupported authinfo: … not resolved` w logu
  (z limitem). To bezpieczny kierunek: profil tytułu jest najmniej uprzywilejowany i zmierzony,
  więc błąd nigdy nie podnosi procesu do tożsamości systemowej, a tytuł działa jak na konsoli.
- authinfo **nie daje uprawnień FreeBSD**: nie zmienia `ucred`, nie przechodzi przez `priv(9)`
  ani MAC. Jedyny skutek w kernelu to odczyt `machdep.idps` (§5.5).

## 3. Profil domyślny i wpisy

Profil domyślny (`[default]`) to profil tytułu: każde binarium spoza listy, w tym tytuły
(`/app0/eboot.bin` ma tę samą ścieżkę w każdej grze).

| Pole | Wartość | Podstawa |
|---|---|---|
| authid | 0 | MEASURED: `A1 587 getpid` i `A1 587 pid0` w `m3_authinfo.app.expected` (TMPS10054, PS4 11.00) |
| caps[0] | `0x2000000000000000` (bit 61) | MEASURED, jak wyżej |
| caps[1..3], attrs[0..3], +0x48…+0x87 | 0 | MEASURED („rest-zero 1”, kanarek pod +0x88 nietknięty) |
| ptype | 0 | MEASURED: `A3 610 getpid` i `A3 610 pid-1` |

Skutek bitu 61 i braku bitu 62: libkernel wybiera domyślny rozmiar stosu wątku z drugiej gałęzi
(READ 0x33484–0x334a1); predykaty bitu 61 w libkernel, Sysmodule, Http/Ssl i AudioIn/Camera (S16)
są prawdziwe. Wartości są jednym pomiarem jednej aplikacji (gospodarz eksperymentów, pakiet
deweloperski); że każdy tytuł ma te same, jest ASSUMED.

Wpisy w pliku:

| Ścieżka | authid, caps, attrs | ptype | Źródło |
|---|---|---|---|
| `/system/sys/SceSysCore.elf` | 0 | 2 | `assumed:` SysCore porównuje 610 z 2 (READ SysCore +0x17c06, w dziecku po `rfork`); reszta niezmierzona |
| `/system/vsh/SceShellCore.elf` | 0 | 2 | `assumed:` jak SysCore (proces uruchamiany przez SysCore, S23) |

Zerowe caps procesów systemowych (mniej niż tytuł) są prawie na pewno niezgodne z konsolą, ale
tytuł nie może ich odczytać (607 daje `ENOENT`), a każdy inny wybór byłby zmyślony. Pomiar wymaga
uprzywilejowanego procesu na konsoli (587 dla pid usługi) albo dumpera z 607 (S16 §4).

## 4. Kontrakty i testy

- `contracts/orbis/syscalls.toml`: 587 i 610 mają `status = "partial"`, prototyp i test; 607
  wraca do `missing`. 587 nadpisuje żywy numer FreeBSD (`timerfd_settime`): `overrides_freebsd`.
  610 leży za końcem tablicy stable/15 (605).
- `contracts/orbis/types.toml`: `struct sce_authinfo` (0x88 B, wyrównanie 8, authid +0,
  caps +0x08, attrs +0x28, reszta +0x48) z faktami `read:libkernel.sprx@11.00#…` (§5.1).
- Testy w gościu: `tests/orbis/images/authinfo.c` uruchamiany pięć razy (spod nieznanej ścieżki,
  spod `/system/sys/SceSysCore.elf`, przez symlink, w `chroot`, w jailu). Wartości tytułu są
  wpisane w test z rekordów konsoli, niezależnie od wygenerowanej tablicy; wpis systemowy test
  bierze z tablicy (wartości ASSUMED). Sprawdza konwencje pid 587/610, 16 bajtów strażnika za
  0x88, nietknięty bufor przy każdym błędzie (`ESRCH`, `EFAULT`, `ENOSYS`), 607 jako sondę
  `ENOSYS` (`ENOSYS_PROBE_GET_SELF_AUTH_INFO`, więc kontrakt nie może go ożywić bez zmiany
  testu), drugi proces Orbis, proces natywny i `name2oid` dla `machdep.idps`.
  `tests/orbis/images/authinfo_idps.c` działa we własnym procesie: po udanym `name2oid` czyta
  wartość, a `run.py` sprawdza, że powłoka zgłasza 128 + 12 (SIGSYS). `authinfo_native.c`
  sprawdza, że 587 to nadal `timerfd_settime` (`EBADF`), 607 i 610 dają `ENOSYS`, a natywny
  sysctl nie zna `machdep.idps`.
- Testy na hoście: `tools/contracts/test_authinfo.py` (walidacja pliku, `store:` na profilu
  domyślnym odrzucone, generator, kompilacja nagłówka, porównanie ze store i z rekordami
  konsoli), `tests/orbis/test_sce_authinfo.py` (produkcyjny `sce_authinfo.c` z dublerami:
  dopasowanie ścieżek, granica jaila, zmiana nazwy katalogu głównego i przodka wstrzyknięta
  przed każdym krokiem przejścia, punkty montowania, odmontowanie, nierozwiązane nazwy, licznik
  referencji vnode,
  konwencje pid, nietknięty bufor przy błędach; kompilacja z nagłówkami FreeBSD przy pinie) i
  `test_sysctl_sony.py` (SIGSYS dla tytułu, wartość dla profilu z listy).

## 5. ABI

### 5.1 587 `get_authinfo(pid, info)`

| Element | Wartość | Dowód |
|---|---|---|
| Numer i stub | 587, libkernel 0x1c70 (eksport `igMefp4SAv0`) | MEASURED (orbdata `kernel.json`) |
| Argumenty | `rdi` pid, `rsi` bufor 0x88 B | READ: predykaty 0x1e400–0x1f800 zerują 0x88 B i przekazują swój argument jako pid; libkernel woła je z `getpid()` (0x22b11, 0x33482) |
| `getpid()` i 0 | proces wołający, wynik 0, dokładnie 0x88 B | MEASURED (A1) |
| −1 | `ESRCH`, bufor nietknięty | MEASURED (A1 `pid-1`: rc 3, kanarki) |
| Układ | authid +0, caps[0..3] +0x08, attrs[0..3] +0x28, +0x48…+0x87 zero | READ (S16, predykaty: authid 0x1e620, `caps[0]` bit 62 0x1e500, `attrs[0]` 0x1e400); ogon zerowy MEASURED |
| Inny pid > 0 | widoczny (`p_cansee`) proces Orbis; inaczej `ESRCH`, błąd `p_cansee` przechodzi dalej | ASSUMED, reguła `kern.proc.appinfo` |
| Proces natywny, nieistniejący, pid < −1 | `ESRCH`, bufor nietknięty | ASSUMED |
| Zły bufor | `EFAULT` | ASSUMED (copyout) |

### 5.2 607 `get_self_auth_info` — nie zaimplementowane

| Element | Wartość | Dowód |
|---|---|---|
| Numer i stub | 607, libkernel 0x1e90 (eksport `p2xgfB-30g8`) | MEASURED (orbdata) |
| Pierwszy argument | wskaźnik | READ: SysCore +0x17a48 sprawdza go na NULL i podaje do 607 (+0x8de4c) |
| Tytuł na konsoli | `ENOENT` dla SceSysCore, SceShellCore, libkernel, Sysmodule, `/system` i brakującej ścieżki; `EPERM` dla `/app0/eboot.bin`; bufor nietknięty | MEASURED (A2) |
| U nas | `missing`, `ENOSYS` z wpisem w logu (`orbis_nosys`) | — |

Wynik nie potwierdza, że argument to ścieżka (`ENOENT` dla istniejących plików może znaczyć
sandbox tytułu, inną przestrzeń nazw albo inny rodzaj argumentu), więc implementacja z
ustalonymi ścieżkami byłaby zgadywaniem. Do ustalenia: pomiar z procesu systemowego.

### 5.3 610 `budget_get_ptype(pid)`

| Element | Wartość | Dowód |
|---|---|---|
| Numer i stub | 610, libkernel 0x1ed0 (bez eksportu) | MEASURED (orbdata) |
| Wrapper | `sceKernelGetProcessType(pid)` (0x233e0) zwraca `rax` z 610, błąd jako kod SCE | READ |
| `getpid()` i −1 | typ procesu (tytuł: 0) | MEASURED (A3); libc woła z `getpid()` (0x999) i −1 (0x2e7d1), READ |
| 0 | `ENOSYS`, bez sygnału | MEASURED (A3 `pid0`: rc 78) |
| Wynik | `ptype` z polityki w `rax` | ASSUMED: na konsoli typ należy do budżetu (568/571); do czasu budżetów bierzemy go z polityki |
| Inny pid > 0, pid < −1, natywny | jak 587 | ASSUMED |

### 5.4 appinfo (`kern.proc.appinfo`, 0x48 B)

Bez zmian: zero przy `exec`. `sceKernelSetAppInfo` (libkernel 0x1e0f0, eksport `CkomU+GYCQ8`) to
zapis sysctl `{1, 14, 35, pid}` z 0x48 B (READ), a SysCore woła go dla dziecka przy spawnie
(+0x17234, S23). Wartości daje więc proces uruchamiający, nie kernel. Jedyny pomiar (S05 V2,
proces gospodarza GoldHEN) opisuje proces uruchomiony przez launcher konsoli i nie mówi nic o
wartościach przy samym `exec`. Zapis przez 202 to `op-s98.11`.

### 5.5 `machdep.idps` (16 B)

| Element | Wartość | Dowód |
|---|---|---|
| Kto czyta | `sceKernelIsDevKit`, `IsGenuineDevKit`, `IsTestKit`, `IsGenuineTestKit`, `IsCEX`, `IsGenuineCEX`, `IsGenuineKratosCex`, `IsKratos`, `IsGenuineN`, `GetProductCode`, `GetIdPs`, `IsAllowedToSelectDvdRegion` (0x1ba10–0x1c07c) przez `sysctlbyname`, 16 B | MEASURED (orbdata `kernel.json` `calls`) i READ |
| `name2oid` | sukces, OID 8 B (dwa składniki) | MEASURED (A4) |
| Odczyt wartości przez tytuł | proces ginie od SIGSYS (12) | MEASURED (A4: brak `run.end`, sygnał 12) |
| U nas, tytuł | `tdsignal(td, SIGSYS)` do wołającego wątku tylko dla tego odczytu, wynik `ENOSYS` (jak `nosys()`); `SV_SIGSYS` dla Orbis pozostaje wyłączone | wybór; sygnał zgodny z pomiarem, errno przy zignorowanym sygnale ASSUMED |

Maskowanie SIGSYS i to, do którego wątku konsola kieruje sygnał, nie są zmierzone; nasze
zachowanie to semantyka `tdsignal` FreeBSD (sygnał zablokowany czeka jako oczekujący, wywołanie
zwraca `ENOSYS`).
| U nas, profil z listy (procesy systemowe) | 16 B: bajty 4–5 = `01 83`, reszta zero | ASSUMED: dostęp procesów systemowych niezmierzony; zakładamy, że czytają (rodzina `IsDevKit`/`IsCEX` jest w libkernel każdego procesu). Znaczenie +4 (big-endian): 0x0181 DevKit, 0x0182 TestKit, 0x0183…0x0191 CEX, 0x01a0 Kratos (READ); 0x0183 to najniższy kod CEX, region niezmierzony; żadne IDPS konsoli nie jest kopiowane |
| Metadane, `next` | spójne z adapterem, bez sygnału | — |

Natywne drzewo sysctl FreeBSD się nie zmienia: proces natywny dostaje `ENOENT` dla
`machdep.idps` (test w gościu).

## 6. Izolacja od FreeBSD

- 587 i 610 są tylko w tablicy Orbis (607 nie jest żywe nigdzie). Natywny 587 to
  `timerfd_settime`; 607 i 610 nie istnieją w stable/15 (test w gościu).
- Cel 587/610 musi mieć `p_sysent` Sony; proces natywny daje `ESRCH`.
- authinfo i ptype leżą w `p_emuldata` (`struct sce_proc`, pod `sp->lock`), ustawiane tylko w
  `imgact_sce` (razem z flagą `title`). `fork` z procesu Orbis nie jest jeszcze żywy (`op-s98.9`); gdy będzie, kopia
  `sce_proc` musi skopiować authinfo, ptype i `title` (ASSUMED: dziecko dziedziczy tożsamość do `exec`).

## 7. Interfejsy FreeBSD użyte w tym zadaniu (do tabeli ADR-011)

| Interfejs | Gdzie | Uwagi |
|---|---|---|
| `vn_vptocnp(9)`, `vref`/`vrele`/`vput`, `vn_lock` | `sce_authinfo.c` | przejście w górę do `pr_root`; każda referencja zwalniana |
| `rootvnode`, `VV_ROOT`, `v_mount->mnt_vnodecovered`, `v_mountedhere`, `VN_IS_DOOMED` | `sce_authinfo.c` | przejście przez punkty montowania jak `vn_fullpath_dir` |
| `struct prison` `pr_root` przez `td_ucred->cr_prison` | `sce_authinfo.c` | pole `(c)`: stałe od utworzenia jaila |
| `pfind`, `p_cansee`, `PROC_LOCK`/`PROC_UNLOCK`, `P_WEXIT` | `sce_authinfo.c` | ta sama reguła co `sce_sysctl.c` |
| `tdsignal(9)` z `SIGSYS` | `sce_sysctl.c` | jak `kern_nosys`, pod `PROC_LOCK` |
| `copyout(9)` | `sce_authinfo.c` | po zwolnieniu blokad |
| `sx_assert`, `sx_slock`/`sx_sunlock` | `sce_authinfo.c`, `sce_sysctl.c` | blokada `sce_proc` |

## 8. Czego nie zrobiono

- Tożsamości systemowe niezmierzone (§3); 607 niezaimplementowane (§5.2).
- Brak polityk w kernelu opartych na authinfo, poza odczytem `machdep.idps`.
- appinfo bez zmian (§5.4). 612 `get_proc_type_info` zostaje `missing`.
- Egzekwowanie `/system` tylko do odczytu w jailu: zadanie nadzorcy (§2).
- Rozdziału 08 i ADR nie zmieniałem (robi to nadzorca). Propozycja do 08, punkt „Źródło w
  repozytorium” i „Co kernel musi odpowiadać”: „Kernel nie czyta TOML: `tools/contracts`
  kompiluje plik do `sce_authinfo_policy.h`, a `contracts.py check` pilnuje zgodności, także z
  rekordami konsoli (`fixture:`). Binarium rozpoznaje ścieżka vnode względem katalogu głównego
  jaila (przejście po vnode do `pr_root`), więc polityka jest tak wiarygodna jak `/system` tylko do odczytu, którego pilnuje
  nadzorca. Nieznane binarium dostaje zmierzony profil tytułu (authid 0, `caps[0]` bit 61, typ 0);
  procesy systemowe mają jawne założenia. Kernel odpowiada na 587 i 610 z konwencjami pid konsoli
  (587: 0 = ja, −1 = `ESRCH`; 610: −1 = ja, 0 = `ENOSYS`); 607 pozostaje `ENOSYS` do ustalenia
  ABI; tytuł czytający `machdep.idps` dostaje SIGSYS jak na konsoli
  (`docs/research/m3-authinfo.md`).”

## 9. Pomiar na konsoli

`tests/experiments/m3_authinfo.c`, wynik `tests/experiments/m3_authinfo.app.expected` (PS4 11.00,
proces gry TMPS10054, 2026-10-20):

- A1: 587 `getpid()` i 0: rc 0, authid 0, `caps[0]` = `0x2000000000000000`, reszta zero, nic za
  0x88; −1: `ESRCH`, bufor nietknięty.
- A2: 607: `ENOENT` dla każdej ścieżki systemowej, katalogu i brakującej ścieżki; `EPERM` dla
  `/app0/eboot.bin`; bufor nietknięty.
- A3: 610 `getpid()` i −1: 0; 0: `ENOSYS`.
- A4: `machdep.idps`: `name2oid` rc 0, 8 B; odczyt wartości zabił tytuł sygnałem SIGSYS (brak
  `run.end`).

Otwarte pytania:

1. Authinfo i typ procesów systemowych (SysCore, ShellCore): wymaga pomiaru z uprzywilejowanego
   procesu albo dumpera z 607.
2. ABI 607 (ścieżka czy inny argument; czy `ENOENT` to sandbox tytułu).
3. Czy 587/610 dla cudzego pid wymaga uprawnień albo zeruje caps.
4. Czy procesy systemowe mogą czytać `machdep.idps`, i jaki jest kod regionu CEX.
5. Typy procesów (0/1/2…) i ich związek z budżetami 568–571.
6. Czy każdy tytuł ma ten sam profil co gospodarz eksperymentów (pakiet deweloperski).
