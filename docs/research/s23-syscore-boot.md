# S23 — start SceSysCore → SceShellCore, PS4 11.00

Spike `op-5ry.59`, gałąź `spike/s23`, 2026-10-20. Analiza lokalna; bez uruchamiania
Sony userspace, VM, konsoli, sieci ani `tools/check.sh`. Celem jest oryginalny serwer usług
tytułu, zgodnie z decyzją właściciela w [08](../architecture/08-uslugi-ipc.md).

## 1. Dowody i granice wyniku

- **READ**: statyczny odczyt ELF, importów, relokacji i przepływu sterowania; nie ślad bootu.
  `SysCore+…` = `system/sys/SceSysCore.elf`, `ShellCore+…` = `system/vsh/SceShellCore.elf`;
  pozostałe skróty oznaczają biblioteki `system/common/lib/*.sprx`. Offsety to VA względem
  bazy danego modułu, nie offsety plikowe. Nazwy importów rozpoznano przez NID.
- **MEASURED**: lokalny pomiar plików albo wyraźnie wskazany wcześniejszy pomiar; żaden nowy
  pomiar zachowania konsoli. **ASSUMED**: projekt, interpretacja lub wymagający testu warunek.
- **MEASURED, SHA256 lokalnych ELF 11.00** z `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`:
  SysCore `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`,
  ShellCore `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`,
  `libkernel_sys` `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5`.
- **READ, wejścia projektu:** [S22 §6](s22-ipmi.md#6-koszt-oryginałów), [S05](s05-init-libkernel.md),
  rozdziały [07](../architecture/07-pliki-urzadzenia.md), 08,
  [11](../architecture/11-kontrakty.md), [15](../architecture/15-ryzyka.md).
  Treść S15 `op-5ry.19` dostarczył właściciel: dotyczy PS5 7.00, wymaga statyki F2,
  listy procesów/fd z F1 po S14 i kontroli getpid/getppid; nie zawiera wyniku eksperymentu.
  Hipotezy o dominacji socket/shm i tolerancji PID ≠ 1 nie są dowodami PS4.
- **READ, orbdata:** tylko `git show` commitu z `contracts/orbdata.lock`,
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; `measured/ps4/libkernel/{core,kernel}.json`
  i `external/ps4libdoc/known-names.json`. Numer syscalla nie ustala jego arności ani układu
  argumentów. Np. `core.json#functions.BVafm-M0GNw.syscalls` wskazuje 568 pod `0x258a`,
  `OX9wtyjVAJY` → 609 pod `0x294a`, `5ifAYsFspMM` → 614 pod `0x29ea`, z `kernel_arity=null`.
  Te adresy pasują do lokalnego **libkernel_sys**, nie zwykłego libkernel; nazwa zbioru jest wspólna.

**READ/ASSUMED — wynik:** znamy kolejność wywołań prowadzących do rejestracji Lnc oraz kilka
twardych barier. Nie wykazano pełnego domknięcia zależności ani udanego bootu. SysCore wymaga
stanu przygotowanego przed nim: co najmniej działającego loadera, tożsamości/budżetu i nazwanych
obiektów. Nie ma podstaw do uznania każdego urządzenia z jego importów za barierę startową.
Pierwszy cel: żywy ShellCore obsługuje connect i `GetAppStatus` przez 622; pełna gotowość usług
użytkownika/zapisów to dalszy cel. Sam zarejestrowany endpoint nie wystarcza do żadnego z nich.

## 2. Kolejność startu widoczna statycznie

1. **ASSUMED, nadzorca:** `opsupervisor` przygotowuje jail, nullfs i devfs, uzyskuje
   `procctl(PROC_REAP_ACQUIRE)`, uruchamia Sony init albo kontrolowany start SysCore po odtworzeniu
   jego warunków wejściowych. Nie przejmuje PID 1. Oryginalny init nie był przedmiotem odczytu ELF
   w S23; jego nazwa, tworzenie flag i kontrakt przekazania budżetu pozostają do ustalenia.
2. **READ/MEASURED, loader:** obowiązuje łańcuch S05: libkernel → 599/dependencies/TLS/constructors
   → wejście executable; SysCore+0x34f50 → +0x440, ShellCore+0x624160 → +0x608800.
   S05 zmierzył `main` homebrew, nie SysCore. Tutaj potrzebny jest systemowy wariant libkernel:
   **MEASURED** zwykły ELF nie eksportuje importowanych przez SysCore funkcji Create/Get/SetBudget
   i PrepareToSuspendProcess, a `libkernel_sys.sprx` je eksportuje. `DT_NEEDED=libkernel.prx`
   nie dowodzi wyboru wariantu. **ASSUMED:** wybór systemowego obrazu musi zapewnić loader/profil;
   nie wystarczy przenieść do jaila samego zestawu bibliotek gry.
3. **READ, SysCore+0x45c–0x989:** muteksy alokatora i spawn, wybór konsoli/deci według typu maszyny,
   próba konfiguracji GEOM, wewnętrzne moduły Sysmodule, prefetch, GetBudget, OpenEventFlag
   `SceBootStatusFlags`, utworzenie `SceTraceMemorySem`. Błędy wielu operacji są logowane;
   zwłaszcza błąd otwarcia flagi nie powoduje tu natychmiastowego exit.
4. **READ, SysCore+0x9a2–0xacd:** dalsza diagnostyka, zapis własnego PID przez
   `debug.tentativeppid`, mkdir `/user/data`, nmount nullfs: **źródło `/user/data`, cel `/data`**
   (+0x9fd–0xa83). Obie gałęzie wyniku nmount wracają do +0xacd; nie montuje tu PFS.
5. **READ, SysCore+0xb4a–0xbca:** stan menedżera procesów, +0x31e80 inicjuje Mbus i jego
   `SceMbusIpc` (+0x465d0 → +0x467a5 → +0x7f059), uruchamia wewnętrzną pracę Mbus,
   ustawia boot bit `0x40`; następnie `sceAvSettingInit`, +0xf200 inicjuje app manager
   i oba serwery `SceSysCoreApp`/`SceSysCoreApp2` (+0xf3d3 → +0xbea0/+0xbec0 → +0xc04b).
   +0x9880 próbuje orbis_audiod, potem GnmCompositor; następnie ustawia boot bit `0x2`.
6. **READ, SysCore+0xc29–0xd25:** RegMgr `0x7802c801`: wartość 1 pomija start ShellCore,
   każda niezerowa ustawia bit `0x80`; błąd odczytu daje lokalnie 0. `0x7802c802` może zastąpić
   ścieżkę executable; błąd/pusta wartość wybiera `/system/vsh/SceShellCore.elf` (+0xc64).
   Spawn +0xcb7 używa argv[0] `SceShellCore` i budżetu z kroku 3. Błąd jest logowany,
   ustawia `0x80` i wybiera dalszą ścieżkę obsługi; SysCore nie musi wtedy umrzeć.
7. **READ, SysCore+0xd35–0xeaa:** uruchamia wątki DevPort i SceWaiter. W wariancie udanego,
   zwykłego startu czeka na `0x4000` (40 000 000 µs), wywołuje +0x1180
   (fs_cleaner, warunkowy fmemstats, VdecProxy, VencProxy), czeka na `0x80` (10 000 000 µs),
   potem `0x80000` bez timeoutu. Inny wariant ustawia `0x20000`, czeka na `0x2000`
   (1 000 000 µs), także dochodzi do +0x1180. To synchronizacja równoległego bootu,
   nie dowód, że ShellCore zakończył inicjalizację przed uruchomieniem proxy.
8. **READ, ShellCore+0x608800:** otwiera console, przygotowuje runtime i wykonuje tabelę
   86 rekordów po 24 B pod +0x13aa9f0; funkcja init leży w rekordzie pod +8
   (+0x608867–0x608923). Kolejność poniżej to wywołania głównego wątku, nie zakończenia workerów.

| Indeks tabeli, od 0 (**READ**) | Etapy istotne dla tytułu; funkcja init |
|---|---|
| 0–4 | ModuleLoader, ShellCoreMain, PafJob, ModuleLoaderSync, AppMgr (+0x608cc0) |
| 5–12 | Mdbg, UserService, DataTransferPre, SystemLogger, ErrorReporter, ModuleLoaderSync, LoginMgr, GameLiveStreaming |
| 13 | LnC (+0x608f30): +0x32cb50 inicjuje manager i event handlers, dopiero +0x33b310 tworzy serwer |
| 15, 17 | RunLevel (+0x612560), SystemStateMgr (+0x5824b0) |
| 22–24 | AppMessaging (+0x16dca0), ShellCoreUtil (+0x447560), SystemService (+0x608fd0) |
| 47 | SaveDataServer (+0xa0eb0) |
| 52–56 | DbPreparation_EventFlag, UserServiceServer (+0x5f2360), UserServiceClient, DbPreparation, DbPreparationServer |
| 62 | AppContent (+0x3810) |
| 67, 72 | DecidServer (+0x251b80), SystemStateMgr::PostInit (+0x609c20) |

**READ:** błąd etapu trafia do +0x60fb40 (`UnexpectedErrorJob`); pętla może iść dalej,
ale job queue jest wykonywana między etapami. Nie jest to dowód tolerancji błędu całego systemu.
AppMgr przy błędzie jawnie abortuje (+0x608ce8). `UserService` z indeksu 6 nie oznacza jeszcze
rejestracji `SceUserService`: właściwy server jest uruchamiany z indeksu 53 i pracuje asynchronicznie.
Po tabeli następuje blokujące WaitSema (+0x608936), później pętla callbacków, Lnc keepalive
i heartbeat do SysCore (+0x608a10–0x608b4e). Muszą działać oba procesy i ich wątki.

## 3. Mechanizmy i drzewo plików, z tolerancją błędów

Wiersze **READ** wskazują użycie/reakcję lokalną. „Wymagane” jako warunek całości oznaczono
**ASSUMED**, jeśli nie ma wykazanego fatalnego przejścia. Nie jest to kompletny ślad syscalli.

| Etap | Mechanizm / urządzenie / plik i dowód | Tolerancja i zakres |
|---|---|---|
| Wejście obu procesów | S05: 599, 591/592/594/596/598/608/649/652, TLS, 16 KiB pages, mmap 477/MAP_SYSTEM, namedobj 557/558, mname 588; biblioteki `/system/common/lib` i `/system/priv/lib` | **MEASURED w S05:** loader, TLS i dmem były barierami homebrew; **ASSUMED:** bazowe minimum obu procesów, nie wystarczający zestaw. |
| Zależności modułów | **MEASURED:** 21/47 DT_NEEDED oraz 387/2019 PLT relocations, SysCore/ShellCore; m.in. Ipmi, Mbus, RegMgr, AvSetting, Sysmodule, libc; ShellCore także SysCore, FsInternalForVsh, NP, HTTP/SSL, `libmdbg_syscore` z priv | Obrazy wymagane przez loader dostarczyć nawet przy pominięciu funkcji. **ASSUMED:** osobno sprawdzić pełne domknięcie i późniejsze 594; liczby nie są liczbami syscalli. |
| Pamięć i wątki | `/dev/dmem0..2`, 586, ioctl/pule z S02/S05; 165 FSBASE, 432/433, 454 umtx, 464/466, affinity/cpuset; SysCore+0x33aa0, ShellCore+0x608b60 | **MEASURED S05:** brak wyboru dmem kończył proces. **ASSUMED:** stosy, priorytety i CPU sets muszą być spójne z dostępnymi CPU. |
| Budżet wejściowy i dzieci | 609 GetBudget (SysCore+0x925), 571 SetBudget (+0x229a, +0x17bed), 568 CreateBudget (+0x2e830), 569 DeleteBudget (+0x2eeae); K_sys+0x36720/+0x365b0/+0x364c0/+0x36580 | GetBudget w main loguje błąd; SetBudget w dziecku prowadzi do nieudanego exec. CreateBudget ma gałąź błędu. **ASSUMED:** prawdziwe obiekty, dziedziczenie/typ i cykl życia, nie sukces bez budżetu. |
| Tożsamość | 587/607/610; SysCore+0x8cacc/+0x8cbcc, +0x17c01; sysctl 202 appinfo `{1,14,35,pid}`; SetAppInfo +0x225c/+0x17234 | **READ:** wpływa na klasyfikację, spawn i politykę IPC. **ASSUMED:** wartości z polityki 08/S16, pełne authinfo nadal niezmierzone; ENOSYS tolerowane przez homebrew S05 nie dowodzi tolerancji usług. |
| Spawn ShellCore | rfork_thread: syscall 251, flagi `0x1030` (+0x1f26); 362/363 kqueue/kevent, EVFILT_PROC z maską `0xa0000000` (+0x1f55); execve 59 (+0x23db), semafor spawn, opcjonalnie chroot i 559 VmContainer | **READ:** rodzic rejestruje zdarzenie, sygnalizuje semafor, czeka; dziecko ustawia appinfo/budżet i exec. **ASSUMED:** zachowanie zdarzeń exec/exit musi odpowiadać Sony, inaczej możliwy deadlock lub przedwczesne zwolnienie pamięci współdzielonej przez rfork. |
| Konsola/fd | `/dev/console`, dup2, setsid/getsid/tcsetsid (+0x22ae–0x235e); devkit: `/dev/deci_stdin`, `deci_stdout`, `deci_stderr`; opcjonalny 603 rdup (+0x237d) | **READ:** nieudany open console w dziecku robi exit; błędy otwarć deci także przerywają spawn. **ASSUMED:** zapewnić terminal/console jaila; nie zakładać, że przekierowanie stdout nadzorcy wystarczy. |
| Reaping i metadane procesu | wait4 7, pipe, kqueue; SysCore+0x32686 czeka na dowolne dziecko; sysctl `{1,14,1,pid}` (+0x367, +0x9d67), `debug.tentativeppid` (+0x9d0) | **READ:** brak sysctl tentativeppid jest logowany. **ASSUMED:** sysctl procesu wymaga starego ABI Sony, a semantyka adopcji sierot pozostaje otwarta. |
| RegMgr i tryb maszyny | 532; klucze startu ShellCore z §2, dipsw i predykaty CEX/DevKit/Kratos; SysCore+0xc29, +0x1480 | **READ:** wpływają na wybór ścieżek, nie tylko logi. Nie znaleziono ustawienia „headless”. **ASSUMED:** spójny profil retail i zmierzone wartości, nie jednolite odpowiedzi 0. |
| GEOM | `/dev/geom.ctl`, ioctl `0x80404702` (+0x77f–0x7fb), pomijany przy dodatnim IsKratos | **READ:** błędy open/ioctl są logowane i boot idzie dalej. Dla pierwszego Lnc kandydat do braku urządzenia; nie wymagać hostowego dysku Sony. |
| Dane zapisywalne | `/user/data` → `/data` nullfs (+0xa83), `/user/data/sce_logs` (+0x34a2a), `/system_data/settings`, katalogi temp/TRASH (+0x60b42e–0x60b51a ShellCore) | **READ:** nmount może zawieść bez exit; **ASSUMED:** nadzorca montuje oba widoki przed startem i zapewnia zapis/rename/stat w jailu; błąd mount nie znaczy tolerancji brakujących danych. |
| Stan użytkownika/tytułów | `/user/home/%08x`, savedata/temp, `/system_data/savedata/%08x/db/user/savedata.db` (ShellCore+0x2538c), `/system_data/priv/mms/app.db` (+0xdba1d1), HTTP cache `/system_data/priv/home/` (+0x6095b1) | **READ:** to konsumowane ścieżki, nie dowód minimalnego obrazu DB. **ASSUMED:** potrzebny zgodny schemat i stan użytkownika; nie uznać pustych katalogów za działające UserService/SaveData. |
| Zasoby tylko do odczytu | `/system`, `/system_ex`, `/system/common/cert`, `/system/common/font2` (ShellCore+0x326773/+0x3276df); index `/system/priv/etc/index.dat` (+0x62310b), prefetch NPXS20001 (SysCore+0x2446), `/system_ex/mbus/app_info.dat` (+0x54c2b) | Index i prefetch mają ścieżki błędów/logów. **ASSUMED:** zamontować lokalny dump RO; wymagalność każdego zasobu/fontu/certyfikatu ustalić ze śladu, nie z samego stringa. |
| Mbus | `/dev/mbus` O_RDWR (+0x6f3d9), 362/363 EVFILT_READ i EVFILT_REG_EV (+0x6f451/+0x6f4b5), osobny serwer 622 +0x7f059 | **READ:** brak urządzenia kończy polling thread przez +0x6f510, nie bezpośrednio cały proces. **ASSUMED:** potrzebny dla zdarzeń sprzętu; rejestracja `SceMbusIpc` sama nie oznacza gotowości Mbus. |
| SBL / authmgr | `/dev/sbl_srv` +0x8bdff; ioctl `0x40845301`/+0x8be77, `0xc0845302`/+0x8bf2a; `/dev/authmgr` +0x90406, `0xc0504104`/+0x9043f i `0xc0484102`/+0x904d6 | **READ:** wrappery zwracają błędy braku fd/ioctl. Nie znaleziono bezpośredniego call do tych helperów w odczytanym boot main; nie dowodzi to braku wywołań pośrednich. **ASSUMED:** fake SBL z jawną semantyką per operacja wg 08; potrzebne dla odpowiednich funkcji auth/licencji/zapisów, twardość dla samego Lnc nieustalona. |
| Diagnostyka Kratos | `/dev/kratos_sbram` +0x32859 i +0x32992, ICC power-up cause +0x32980; flash `/dev/sflash0s0x0` +0xf93 | **READ:** sbram jest warunkowy, związany z odzyskiwaniem dump/log; brak ma ścieżkę diagnostyczną. **ASSUMED:** można odroczyć dumpy, zachować zgodność predykatów i błędów; nie zakładać urządzenia obowiązkowego dla Lnc. |
| Pozostały sprzęt | Pad `/dev/hid` +0x286, VideoOut `/dev/dce` +0x2906 (S22); GnmDriver `/dev/gc`, audio/kamera/hmd przez biblioteki | **MEASURED S05:** brak części urządzeń nie blokował homebrew. **ASSUMED:** brak dowodu tolerancji w ShellCore; dostarczać mechanizmy po potwierdzeniu osiąganej ścieżki, nie hurtowo stuba sukcesu. |
| Suspend | 614, K_sys+0x36190 → +0x29e0; SysCore+0x44d7 i +0x321d1 | **READ:** ścieżki zarządzania suspend mają kontrolę błędów; nie wykazano wykonania podczas zwykłego bootu. **ASSUMED:** odroczyć suspend jako funkcję, monitorować ewentualne wywołanie; 614 nie zastępuje mechanizmu spawn. |
| Tytuł / biblioteki | 585=0, biblioteki `/system/common/lib`; `/common`, `/common_temp`, `/priv/home`, `/sqlite`, `/app0`, `/savedata0` wg rozdz. 07 | **ASSUMED, przyjęty projekt:** jail/nullfs, bez losowej ścieżki 602 i bez PFS/PKG. Oddzielić wymagania tytułu od wcześniejszego bootu usług. |

## 4. Flagi, semafory i endpointy

**ASSUMED:** obiekty mają wspólny, właściwy zakres widoczności w jailu, prawa z authinfo,
czas oczekiwania, liczniki i wakeup po śmierci peera. Nie zastępować wait natychmiastowym sukcesem.

| Obiekt (**READ**) | Producent / konsument i dowód; konsekwencja |
|---|---|
| `SceBootStatusFlags` | SysCore tylko otwiera w +0x94c; producent przed SysCore nieustalony. Potrzebne 538–546. Brak flagi psuje późniejsze bramki mimo kontynuacji main. |
| Boot `0x40`, `0x2` | SysCore ustawia po inicjalizacji Mbus (+0x31eca) i po próbach audiod/compositor (+0xbca); pierwszy bit odczytuje ShellCore+0x581a5e. Oznaczają osiągnięcie punktu, nie pełny sukces sprzętu. |
| Boot `0x400` | AvSetting+0x590–0x7dc: do 10 prób WaitEventFlag po 1 000 000 µs, potem błąd; po sukcesie create/connect `SceAvSettingIpc` (+0x90f/+0x930). SysCore+0xb5d ignoruje wynik Init. Producent bitu i serwera nieustalony; nie ustawiać bitu bez usługi. |
| Boot `0x80`, `0x4000`, `0x80000`, `0x2000`, `0x20000` | Gałęzie SysCore §2; `0x80` także ustawiany po błędzie startu/wyłączeniu ShellCore. ShellCore+0x30bc6f/+0x30bc87 ustawia `0x4000`/`0x80` w ścieżce reboot, więc nie nazwać ich po prostu „Lnc ready”. Producenci wszystkich normalnych przejść nieustaleni. |
| `SceTraceMemorySem` | Tworzy SysCore+0x989: attr `0x100`, init/max=1/1. |
| `SceSysCoreProcSpawnSema` | Tworzy SysCore+0x1d5b: attr `0x101`, init/max=0/1; dziecko open/wait +0x2230/+0x2241, rodzic signal +0x1f89. |
| `SceSysCoreProcSema` | Tworzy SysCore+0x16a88; dziecko aplikacyjne open/wait +0x17bb2/+0x17bc2. Błąd tworzenia trafia do fatalnej asercji +0x16aad → +0x2d730 → abort. |
| `SceSysCoreEventSemaphore` | Tworzy SysCore+0x27ee9; libSceSysCore+0x41b musi otworzyć przy InitializeForShellCore; błąd kończy się abort +0x4bf. Potrzebne 549–556, nie tylko lokalny umtx. |
| `SceShellCoreModuleLoader` | ShellCore+0x608b99 tworzy semafor; punkty ModuleLoaderSync czekają +0x608cb2. Bez workera/załadowanych modułów nie dojdzie do LnC. |
| `SceLncSuspendBlock%08x` | Tytuł: SystemService+0x643c–0x64ac, S22; dla rzeczywistego appId poza −1 otwiera semafor. Rejestracja Lnc bez tego nie gwarantuje startu biblioteki gry. |

Mapowanie serwerów **READ**, create z S22, uzupełnione kolejnością tabeli ShellCore:

| Endpoint | Proces + create; zależność |
|---|---|
| `SceMbusIpc` | SysCore+0x7f059; przed ShellCore, osobny transport urządzenia mbus nie zastępuje 622. |
| `SceSysCoreApp`, `SceSysCoreApp2` | SysCore+0xc04b, nazwy +0xd2be/+0xd378; libSceSysCore+0x3cd/+0x3e4 łączy oba przed etapem LnC. |
| `SceLncService` | ShellCore+0x33b438; wątek `SceLncIpcDispatch` +0x33b481. Wymaga sukcesu managera +0x32cb50 i działającego 622. |
| `SceSystemStateMgr` | ShellCore+0x586f09; indeks 17, stan i flagi, dalszy PostInit 72. |
| `SceAppMessaging`, `SceShellCoreUtil` | ShellCore+0x16cca0/+0x4465a5; indeksy 22/23. |
| `SceSaveData` | ShellCore+0xa3e0a; inicjowanie z indeksu 47, gotowość storage osobno. |
| `SceUserService` | ShellCore+0x5f25ca; worker po indeksie 53, nie wcześniejszy etap UserService. |
| `SceAppContent` | ShellCore+0x38c6; indeks 62. |

**ASSUMED, minimalny kernel IPC:** pełne mechanizmy create/connect/dispatch/reply/session-PID,
kopiowanie buforów między procesami, sync/async i kolejki/timeouty/rozłączenie z S22. IPMI KID
nie musi być fd; `procstat -f` nie wyliczy serwerów. Wczesne register wymaga dalszej obsługi:
`GetAppStatus` 0x30013 powinien dać rzeczywiste dane procesu (12 B), wynik metody i actual-size,
nie trzy zera. Późniejsze usługi potrzebują własnych prób API, nie samego connect.

## 5. Co można pominąć bez zmiany executable

| Podsystem | **READ**: warunek lub reakcja; **ASSUMED**: decyzja dla pierwszej próby |
|---|---|
| orbis_audiod | SysCore+0x98da–0x9902: nieudany spawn loguje, idzie do compositor. Brak ELF/ENOENT może posłużyć do próby Lnc bez audio; tolerancja w klientach ShellCore niepotwierdzona. |
| GnmCompositor | +0x9958–0x9994: błąd logowany, helper zwraca 0. Kandydat do pominięcia procesu, ale nie bibliotek GNM/dmem ani dowód trybu bez GPU w ShellCore. |
| SceVdecProxy, SceVencProxy | +0x99fa/+0x9a68: błędy spawn logowane, końcowy wynik helpera 0. Uruchamiane później przez +0x1276; odroczyć dekodowanie/enkodowanie, mierzyć wpływ na boot/wait i odbiorców. |
| decid | +0x159e–0x15b6: gałąź DevKit/AssistMode/warunku link, nie obowiązkowy start retail; helper +0x9b26 loguje błąd i zwraca 0. **MEASURED:** brak `system/sys/decid.elf` w badanym dumpie. Zachować spójny profil retail, nie dodawać sztucznego demona. ShellCore ma osobny DecidServer w tabeli. |
| fs_cleaner, fmemstats | +0x1180–0x1276: drugi warunkowy m.in. DevKit; błędy startu logowane. Kandydaci do odroczenia; testować nadzór, nie mylić z gotowością storage. |
| GEOM/sbram/deci/host fuse | GEOM ma dalszą gałąź po błędzie; sbram ścieżki dump; deci i `/host*` zależą od typu maszyny. Bez implementacji sprzętu debug, jeśli profil do nich nie wchodzi; console nadal wymagane. |
| AvSetting, Mbus, AppMgr, UserService, storage | Nie wykazano bezpiecznego wyłączenia całości. AvSetting ma realną bramkę i IPC, AppMgr fatalny błąd, Mbus własne workery. Muszą działać albo mieć indywidualnie potwierdzoną tolerancję; profil nadzorcy nie wyłącza ich kodu wewnątrz Sony procesu. |

**READ/ASSUMED:** nie znaleziono konfiguracji wyłączającej wszystkie te podsystemy.
`syscore_appmgr_debug_config.ini` (+0x2d44e) jest warunkową konfiguracją debug app managera,
nie wykazanym przełącznikiem usług. Klucz `0x7802c801=1` wyłącza właśnie cel spike'u.
`/SceSysAvControl.elf` pod SysCore+0x9869 jest elementem mapowania PID → ścieżka,
nie wykazanym wywołaniem spawn ani identyfikacją dostawcy `SceAvSettingIpc`.
Próba z brakiem pomocniczego ELF jest testem udokumentowanej gałęzi błędu, nie nową usługą.
Brak uruchomienia procesu od początku różni się od jego późniejszej śmierci: istnieje kontrola
PID-ów demonów (+0x9c60); jej pełnej polityki restartu/awarii nie zamknięto.

## 6. PID 1 i init — werdykt warunkowy

**READ:** w sprawdzonych wejściu, main, spawn i waiter SysCore nie ma testu `getpid()==1`.
Brak importu getppid w obu executable. Własny PID służy do logu (+0x4ee), appinfo (+0x2250)
i `debug.tentativeppid` (+0x9b1), a nie stała 1. `wait4(-1)` (+0x32686) działa dla dzieci
zwykłego procesu. Błąd zapisu tentativeppid jest logowany, lecz jego semantyki adopcji nie ustalono.
To ograniczony przegląd statyczny, nie dowód nieobecności ukrytego wymagania w bibliotekach/kernelu.

**ASSUMED — decyzja robocza:** uruchamiać SysCore z PID ≠ 1 pod jednym opsupervisor.
Wykazane zależności dotyczą kontraktu procesu i stanu bootu, nie samego numeru PID.
Nie udowodniono niezależności od wcześniejszego init: trzeba wskazać producenta flag/budżetu,
gotowości AvSetting oraz sprawdzić adopcję wnuków. Nadzorca zbiera sieroty; SysCore powinien
zachować zwykłe rodzicielstwo i wait swoich dzieci. `PROC_REAP_ACQUIRE` nie daje Sony automatycznie
semantyki tentativeppid. Jail nie ma sam z siebie osobnej numeracji PID ani „własnego PID 1”.
S23 nie zamyka ryzyka S15 z rozdz. 15, szczególnie dla PS5 7.00. Plan B z S15 wymaga osobnej
decyzji po negatywnym pomiarze, nie zmiany architektury na podstawie samej statyki PS4.

## 7. Plan dojścia do działającego SceLncService

Poniższe kroki to **ASSUMED**, przyszła sekwencja eksperymentów; niczego tu nie uruchamiano.

1. Ustalić kontrakt startowy init → SysCore: producent/nazwa/atrybuty/początkowe bity flagi,
   budżet, argv, environment, cwd, fd, authinfo i process type. Kryterium: ślad producentów
   i konsumentów, bez zgadywania bitu `0x400`; wskazany oryginalny dostawca `SceAvSettingIpc`.
2. Zbudować profil drzewa z 07 i wykaz bibliotek obu ELF, włącznie z K_sys i priv oraz 594.
   Kryterium: wszystkie osiągane importy związane z właściwym obrazem, TLS/procparam poprawne;
   brakujące zasoby mają konkretną ścieżkę i reakcję, nie generyczny sukces.
3. Zweryfikować osobno mechanizmy flag/sema/622 oraz rfork+exec+kqueue i budżety/authinfo.
   Kryterium: dwa procesy komunikują się, exec/exit budzą rodzica, timeout/EINTR i błędy działają,
   SetBudget wybiera istniejący budżet; wejściowy profil odpowiada danym z kroku 1.
4. Uruchomić SysCore jako dziecko opsupervisor, PID > 1, z przygotowanymi stanem i mountami.
   Kryterium: osiąga +0x31eca i +0xf3d3, żywe dispatchery SysCoreApp/App2/Mbus, brak asercji;
   `/data` i `/user/data` pokazują te same dane mimo ewentualnego błędu ponownego nmount.
5. Dopuścić oryginalny spawn ShellCore domyślną ścieżką (klucz startu 0, brak override).
   Kryterium: rodzic wychodzi z kevent, dziecko przechodzi exec pod budżetem/tożsamością,
   AppMgr łączy oba SysCoreApp i otwiera EventSemaphore; brak abort +0x608ce8.
6. Śledzić etapy 0–13 i workery ModuleLoader, LoginMgr, LncManager/AvSettingEventHandler.
   Kryterium: sukces +0x32cb50, create +0x33b438 i żywy `SceLncIpcDispatch`;
   przy błędzie zapisać pierwszy niespełniony warunek, uzupełnić mechanizm/zasób, powtórzyć.
7. Z niezależnego klienta o tożsamości tytułu wykonać connect i sync `0x30013` przez 622.
   Kryterium: poprawny wynik/12 B/actual-size dla rzeczywistego PID/appId, suspend semaphore,
   powtarzalność po disconnect/reconnect oraz działający heartbeat obu procesów.
8. Kontynuować tabelę do usług z §4 i sprawdzić UserService Initialize/GetInitialUser,
   AppContent Initialize, SaveData Initialize oraz wybrane operacje pozostałych endpointów.
   Kryterium: brak rozbieżności stanu użytkownika/storage; pierwsze Lnc nie zalicza tego kroku.
9. Dopiero na działającej bazie usuwać po jednym pomocniczym procesie z §5; porównać endpointy,
   czasy flag, błędy, workery i heartbeat. Kryterium: identyczne wyniki testów z kroków 7/8,
   brak pętli retry/watchdog; potem próba awarii/odtworzenia drzewa przez nadzorcę i adopcji sierot.

## 8. Obserwacje konsolowe, które potwierdzą lub obalą model

**ASSUMED — przyszłe obserwacje odczytowe**, zgodnie z metodą S15, dostosowane do narzędzi PS4:

- Lista procesów w kilku punktach bootu: PID/PPID, nazwa, authid/type, budżet, SID/PGID,
  wątki i stan wait. Szukać SysCore → ShellCore, audiod/compositor oraz późniejszych proxy;
  ustalić rzeczywisty init/rodzica SysCore i czy istniał proces AvControl. Sam końcowy snapshot
  nie odtwarza kolejności startu ani procesu, który utworzył flagę i już zakończył działanie.
- Otwarte fd obu procesów (`procstat -f` lub równoważny odczyt): ścieżka, tryb, typ, urządzenie,
  dziedziczenie/CLOEXEC, cwd/root; szczególnie console/deci, mbus, sbl_srv, authmgr,
  kqueue/pipe, dmem, bazy `/system_data` i pliki `/user`. GEOM i sbram mogą być otwarte krótko:
  brak fd po boot nie dowodzi, że urządzenie jest zbędne.
- Powiązać fd z logiem open/ioctl/read/write/kevent i wynikami, moduł+offset; rozróżnić nieudaną
  próbę, stale otwarty fd i warunkową ścieżkę. Obserwować flagi/sema z nazwą, bitami/licznikami,
  PID tworzącego i czasami oczekiwania; IPMI osobno przez 622, bo nie jest listą socketów/fd.
- Udany connect tytułu do każdego endpointu, PID serwera z sesji/diagnostyki 622, dispatch/reply
  i wynik API. Dla Lnc konkretnie `0x30013`, appId, 12 B, actual-size; zachować tylko fakty,
  nazwy i metadane, bez bajtów firmware, danych użytkownika ani dekompilatu w repozytorium.
- Porównać przebieg z PID ≠ 1 w OpenProspero z referencją PS4, w tym śmierć dziecka i wnuka.
  Wyniki referencji nie dowiodą samodzielnie, że SysCore toleruje inny PID; ten warunek sprawdza
  dopiero osobny eksperyment pod nadzorcą. Do tego czasu werdykt §6 pozostaje ASSUMED.
