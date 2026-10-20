# S22 — IPMI 622 i SceLncService na PS4 11.00

Spike `op-5ry.57`, gałąź `spike/s22`, 2026-10-20. Tylko analiza lokalna.

## 1. Dowody i wynik

- **READ** oznacza odczyt odszyfrowanego obrazu 11.00; `Ipmi+0x…` to VA względem
  bazy `system/common/lib/libSceIpmi.sprx`. Analogicznie skróty innych bibliotek;
  `ShellCore` = `system/vsh/SceShellCore.elf`, `SysCore` = `system/sys/SceSysCore.elf`.
  Offset instrukcji jest odnośnikiem, nie fragmentem implementacji Sony.
- **MEASURED** oznacza istniejący zapis pomiaru albo lokalne porównanie plików;
  ten spike nie uruchamiał VM, konsoli ani połączeń sieciowych.
- **ASSUMED** oznacza wniosek, projekt, przewidywany koszt lub rzecz wymagającą pomiaru.
- **READ, źródła projektu:** rozdziały [08](../architecture/08-uslugi-ipc.md),
  [11](../architecture/11-kontrakty.md), [README](../architecture/README.md),
  [ADR-010](../adr/ADR-010-minimum-ruchomych-czesci.md), [S05](s05-init-libkernel.md).
  Orbdata czytano przez `git show` przy `contracts/orbdata.lock`:
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, bez korzystania z roboczych zmian.
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2010]` podaje 622,
  `core.json#functions.Hk7iHmGxB18.syscalls` podaje instrukcję `0x201a`;
  **nie ustala arności kernela** (`kernel_arity=null`). Nazwy C++ z lokalnego
  `external/ps4libdoc` są pomocą do identyfikacji NID, nie pomiarem zachowania 11.00.

**READ (Ipmi+0x3ee0–0x5a98): IPMI jest własnym transportem kernela Sony przez 622.**
Nie jest tu protokołem IPMI zarządzania serwerami ani RPC po gnieździe Unix.
**READ (ShellCore+0x33b359, +0x33b438): `SceLncService` rejestruje ShellCore.**
**ASSUMED: dla pierwszego wyniku hosta wybrać małą usługę zastępczą z prawdziwym
transportem 622; uruchamianie całego ShellCore rozszerza problem na boot systemu.**

## 2. Granica syscalla i operacje

**READ (libkernel+0x2010–0x2026; Ipmi+0x3f17–0x3f46, +0x4700–0x4766):**
wywołania biblioteki mają postać `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)`.
Rejestry ABI C: `rdi,rsi,rdx,rcx,r8,r9`; stub przenosi `rcx` do `r10` przed 622.
`cookie` zwykle wynosi `0xdeadbadecafebeaf`, ale przy invoke/result bywa numerem metody/kontekstu.
Nie wolno uznać go za stałą wymaganą dla każdej operacji (**ASSUMED: rola walidacji nieznana**).
Są trzy wyniki: status syscalla/`errno`, 32-bitowy wynik operacji pod `result32`,
oraz osobny wynik metody serwera. Po błędzie syscalla biblioteka zamienia `errno`
na `sceKernelError`; po sukcesie czyta `*result32`, początkowo ustawione na −1.

W tabeli wszystkie numery, rozmiary zewnętrznego bloku i offsety są **READ w Ipmi**.
Nazwy opisują użycie przez bibliotekę, nie odczytaną tablicę dispatch kernela.
`—` oznacza brak bloku; wielkości nie są limitami danych wiadomości.

| Op (hex) | Blok B | Znaczenie widoczne u klienta/serwera | Wrapper +offset |
|---|---:|---|---|
| 0 | 24 | create server | 3ee0 |
| 1 | — | destroy server | 3f60 |
| 2 | 24 | create client | 3fd0 |
| 3 | — | destroy client | 4050 |
| 4 | 16 | create session | 40c0 |
| 5 | — | destroy session | 4140 |
| 10 | 0/64 | diagnostyka: identyfikator zdarzenia w `kid`, opcjonalny rekord | 5070 |
| 201 | 32 | odbiór żądania przez dispatcher serwera | 41b0 |
| 202 | 24 | obudzenie/zatrzymanie dispatchera | 4270 |
| 400 | 32 | connect klienta, dane handshake i wynik serwera | 42f0 |
| 212 | 4 | odpowiedź na connect w dispatcherze | 43f0 |
| 302 | 8 | getClientPid sesji | 4470 |
| 303 | — | operacja sesji; wrapper bez znalezionego wywołania | 44f0 |
| 310 | 8 | disconnect klienta | 4560 |
| 222 | 4 | odpowiedź na disconnect w dispatcherze | 4610 |
| 320 | 48 | invoke sync, tablice wejść/wyjść, wynik metody | 46c0 |
| 232 | 24 | odpowiedź sync serwera | 4790 |
| 241 | 48 | invoke async, kontekst i notyfikacja | 4850 |
| 242 | 32 | odpowiedź async serwera | 4920 |
| 444 | 4 | obsługa kontekstu async w dispatcherze; szczegół nieustalony | 49f0 |
| 243 | 40 | tryGetResult async | 4a60 |
| 251 / 252 | 40 / 32 | getMsg / tryGetMsg klienta | 4b30 / 4c00 |
| 253 / 254 | 32 / 24 | sendMsg / trySendMsg sesji | 4cc0 / 4d80 |
| 456 / 457 | 40 / 32 | getMsg / tryGetMsg sesji | 4e30 / 4f00 |
| 255 | 4 | emptyMsgQueue sesji | 4fc0 |
| 463 / 464 | 8 / 8 | metadane peera / isPeerPrivileged | 50f0 / 5170 |
| 465 | 8 | getServer sesji | 51f0 |
| 466 / 467 / 468 | 8 / 8 / 8 | getUserData serwera / klienta / sesji | 5270 / 52f0 / 5370 |
| 469 / 46a / 46b | 8 / 8 / 8 | informacje diagnostyczne obiektów | 53f0 / 5470 / 54f0 |
| 490 / 491 | 40 / 32 | waitEventFlag / pollEventFlag klienta | 5570 / 5640 |
| 492 / 493 | 24 / 16 | dodatkowa operacja flagi / setEventFlag sesji | 56d0 / 5750 |
| 520 | — | terminateConnection klienta | 57d0 |
| 271 / 372 | 8 / 8 | GetIpcBlockerPid / ByAppId | 5840 / 58c0 |
| 473 | 16 | RaiseExceptionToPid | 5940 |
| 12d / 12e | 4 / — | StartDump / PauseDump | 59c0 / 5a40 |

**READ (Ipmi+0x421f–0x423c, +0x4390–0x43be, +0x4742–0x475f):** wybrane operacje
ponawiają wywołanie po `EINTR` (`0x80020004`); connect obsługuje też `0x80020025`
w zależności od wskaźnika czasu. Zwracanie natychmiastowego sukcesu zamiast oczekiwania
nie odtwarza tego kontraktu. **ASSUMED:** tabela obejmuje operacje znalezione w tej
bibliotece, nie dowodzi braku prywatnych operacji w innych komponentach firmware’u.

## 3. Bloki argumentów, bufory i obiekty

Poniższe pola są **READ**; `ptr/u64` zajmują 8 B, `u32/i32` 4 B, wyrównanie wskaźnika 8 B.
Puste przestrzenie między zapisami nie mają ustalonej semantyki.

| Op | Pola bloku `args` (offset → zawartość) | Źródło Ipmi |
|---|---|---|
| 0 / 2 | +0 adres obiektu C++ w procesie; +8 name ptr; +16 config ptr | 3ee0 / 3fd0 |
| 4 | +0 adres obiektu sesji; +8 config ptr; `kid=−1` | 40c0 |
| 400 | +0 connect data ptr; +8 data size; +16 server-result ptr; +24 timeout ptr | 42f0 |
| 201 | +0 bufor odbioru ptr; +8 pojemność; +16 rekord sterujący ptr; +24 opcjonalny wskaźnik | 41b0, 1d90–1de1 |
| 320 | +0 method u32; +4 input count; +8 output count; +16 DataInfo ptr; +24 BufferInfo ptr; +32 method-result ptr; +40 flaga u32 | 46c0 |
| 232 | +0 wynik metody i32; +4 parametr u32; +8 BufferInfo ptr; +16 liczba buforów u32 | 4790, 3a60 |
| 241 | +0 method u32; +4 event index u32; +8 event bits u64; +16 input count u32; +24 DataInfo ptr; +32 context-out ptr; +40 flaga u32 | 4850, cd0 |
| 243 | +0 context u32; +4 parametr u32; +8 method-result ptr; +16 output count u32; +24 BufferInfo ptr; +32 flaga u32 | 4a60, db0 |
| 251 / 252 / 456 / 457 | +0 queue index u32; +8 buffer ptr; +16 size-out ptr; +24 capacity u64; tylko wariant blokujący: +32 timeout ptr | 4b30–4c80, 4e30–4f80 |
| 253 / 254 | +0 queue index u32; +8 data ptr; +16 size u64; tylko send: +24 timeout ptr | 4cc0–4df0 |
| 490 | +0 index u32; +8 bits u64; +16 mode u32; +24 result-bits ptr; +32 timeout ptr | 5570 |
| 493 | +0 index u32; +8 bits u64 | 5750 |

**READ (Ipmi+0x44c–0x5c4, +0x1913–0x1962, +0x385e–0x386e):** config przekazywany
do kernela zawiera własny rozmiar: server `0x38`, client `0x150`, session `0x10`.
Client: +0 size u64, +8 liczba sync u32, +0x10/+0x18 pojemności sync u64,
+0x20 liczba async u32, +0x28/+0x30 pojemności async u64, +0x38 liczba kolejek u32,
+0x40…0x13f tablica pojemności, +0x140 parametr u32 z publicznego config+0x1c,
+0x144 flaga u32 z config+0x19, +0x148 userData ptr.
Server: +0 size, +8/+16 pojemności, +24/+28/+32 flagi u32,
+40 userData ptr, +48 event-handler ptr. Session: +0 size, +8 userData ptr.
**ASSUMED:** znaczenie wszystkich flag i narzucone przez kernel maksima pozostają otwarte.

**READ (Ipmi+0x926–0x965, +0x97a–0x987):** `DataInfo` to para ptr/size (16 B),
`BufferInfo` ma ptr/capacity/actual-size (24 B). Wariant prosty invoke buduje po jednym
deskryptorze; po odpowiedzi przepisuje actual-size do argumentu wywołującego.
**READ (Ipmi+0x1230, +0x12c0, +0x1410):** pamięć obiektu klienta szacowana jest na
`0x1000`, kolejki na `(payloadSize+16)*count`, scratch serwera na
`max(config[0],config[8])+0x100`. To reguły biblioteki, nie dowód limitów kernela.

**READ (Ipmi+0x278, +0x5cc–0x5d5, +0x386e–0x387d):** KID to pole 32-bitowe,
wartość −1 oznacza brak obiektu, wynik ujemny jest błędem; sukces przechodzi test signed ≥0.
**ASSUMED:** przydział bitów KID (typ, indeks, generacja), współdzielenie między procesami
i polityka duplikacji nie wynikają z tych wrapperów; uchwyt musi pozostać nieprzezroczysty.
Nie ma podstaw do dekodowania `0x8002004e` jako numeru klienta: to błąd SCE z errno 78.

**READ (Ipmi+0x1300–0x1359, +0x710–0x750, +0x1d50–0x1e8e, +0x35d0–0x3875):**
create zakłada obiekt kernela, connect oddzielnie wiąże klienta z nazwanym serwerem;
dispatcher odbiera żądanie, obsługuje sesję i wywołuje callback w userspace.
Invoke przenosi deskryptory i dane do serwera, blokuje klienta sync do odpowiedzi albo
zwraca kontekst async do późniejszego odebrania. Sesja daje PID peera i powiązanie z serwerem.
**ASSUMED:** kernel musi przenieść dane między przestrzeniami adresowymi; nie wolno
dereferencjonować ptr klienta w procesie serwera. Nie ustalono pełnego rekordu dispatch,
zasad anulowania, limitów ani kodu błędu braku serwera — to nie jest jeszcze kompletny kontrakt.

**READ (Ipmi+0x5570–0x5796; SystemService+0x643c,+0x6479; UserService+0x1b5d):**
flagi sesji IPMI są operacjami 622, obok nich biblioteki używają zwykłych flag i semaforów Sony.
**READ (libkernel+0x1890–0x1990,+0x19f0–0x1ad0):** powiązane numery to 538–546
(event flag), 549–556 (sema); +0x1690: 454 (`_umtx_op`), +0x1590: 432 (wątki),
+0x1390/+0x13b0: 362/363 (kqueue/kevent), zgodnie z pinem orbdata i S06.
Nie znaleziono drugiego syscalla transportu w ścieżce Ipmi; 532/RegMgr i `/dev/mbus`
są osobnymi interfejsami (**READ: SysCore+0x6f3d9; S06**).

## 4. Kto wystawia usługi

Poniżej **READ** oznacza przepływ konfiguracji do `IPMI::Server::create`, nie samo wystąpienie tekstu.

| Endpoint | Proces, nazwa/config → create |
|---|---|
| `SceLncService` | ShellCore+0x33b359 → +0x33b438; dispatcher thread +0x33b481 |
| `SceAppMessaging` | ShellCore+0x16cc1e → +0x16cca0 |
| `SceShellCoreUtil` | ShellCore+0x446548 → +0x4465a5 |
| `SceSystemStateMgr` | ShellCore+0x586ed3 → +0x586f09 |
| `SceUserService` | ShellCore+0x5f2591 → +0x5f25ca |
| `SceAppContent` | ShellCore+0x3851 → +0x38c6 |
| `SceSaveData` | ShellCore+0xa3db7 → +0xa3e0a |
| `SceNpMgrIpc` | ShellCore+0x6a0622 → +0x6a06c2 |
| `SceNetCtl` | ShellCore+0x2d548b → +0x2d552d |
| `SceSysCoreApp` / `SceSysCoreApp2` | SysCore+0xd2be/+0xd378, wspólne create +0xc04b |
| `SceMbusIpc` | SysCore+0x7f059; klient Mbus+0x3307,+0x33a1 |

**READ (Ipmi+0x1460,+0x1610,+0x1962):** publiczne create buduje obiekt biblioteki,
a operacja 0 rejestruje nazwę i konfigurację w kernelu. **ASSUMED:** nazwy obiektów
muszą mieć zakres zgodny z jail/authinfo; nie tworzyć dodatkowej magistrali ani rejestru
polityki usług. Wymagane wyszukiwanie endpointu przez 622 to część mechanizmu Sony.

## 5. Ścieżka hosta i zwykłej gry

**MEASURED (S98-17 §18, istniejący przebieg):** 24 próby preload, następnie create
`SceLncService` daje ENOSYS i SIGILL `0x80026c318`. Sam preload nie dowodzi połączenia
ze wszystkimi usługami; błąd ładowania NpCommon/Dipsw dodatkowo ogranicza tamtą ścieżkę.
**READ (Ipmi+0x5cc,+0x134d,+0x2da–0x318):** create zapisuje błąd jako KID, sprzątanie
wchodzi w destruktor oczekujący −1, loguje niedozniszczony obiekt, woła DebugRaiseException
`0xa002031e` i wykonuje `ud2` pod +0x318. **ASSUMED, bardzo mocne dopasowanie:** baza Ipmi
to `0x80026c000`; RIP i dwa logi identyfikują tę ścieżkę. Brak mapy VM nie pozwala
niezależnie odtworzyć bazy z samych 24 nazw modułów i ich zależności.

**READ (SystemService+0xa2,+0x40af,+0x5890,+0x6210,+0x622e,+0xcaa0):** module_start
inicjalizuje Lnc, tworzy klienta, connect bez danych i odpytuje `0x30013` (`GetAppStatus`):
brak wejść, jeden bufor wyjściowy 12 B, osobny wynik i32. Pierwsze i32 odpowiedzi jest
zapamiętywane jako appId (+0x63df); wartość −1 omija część obsługi suspend.
**READ (+0x63f6–0x64ac):** inne wartości wymagają lokalnego mutex/sema, otwarcia
`SceLncSuspendBlock%08x` przez 551 i kolejnego lokalnego semafora.
**READ (ShellCore+0x333ef0 → +0x12cc0, tabela +0xe2591c):** serwer kieruje `0x30013`
do +0x12d80 → +0x337830, ustawia actual-size 12 (+0x12fa6). Używa PID sesji i appinfo
(+0x33788b–0x3378a3; libSceSysCore+0xf25), a odpowiedź kopiuje z pól wewnętrznego stanu
+0/+4/+0x88 (ShellCore+0x30595a–0x305973). To nie jest stała odpowiedź na każde połączenie.
**ASSUMED:** minimalna poprawna odpowiedź to rzeczywisty appId procesu i dwa dalsze pola
zmierzone na konsoli, status metody 0 i actual-size 12; nie wpisywać trzech zer „na próbę”.

| Biblioteka / warunek | Endpoint i żądanie; dane; reakcja na błąd (**READ**, offsety) |
|---|---|
| Sysmodule | Brak bezpośredniego importu IPMI; ładuje biblioteki przez libkernel (Sysmodule+0x108 PLT). Ich start uruchamia IPC; brak podstaw do przypisania Sysmodule metody Lnc. |
| SystemService, dalszy module_start | Po udanym get_authinfo (+0x2b31c) i odpowiedniej klasyfikacji: `SceShellCoreUtil` create/connect (+0xe55f,+0xe5be,+0xe5fb), następnie `SceAppMessaging` (+0x521a,+0x528c,+0x52ba); connect bez danych. Wyniki helperów nie zatrzymują module_start (+0x40af–0x40e3), ale błąd create w Ipmi może wywołać opisany fatalny destruktor. |
| SystemService, stan systemu | module_start otwiera flagi, bez natychmiastowego klienta `SceSystemStateMgr` (+0x18d50); klient tworzony później (+0x18c97,+0x18cde). Brak flag zwracany z helpera, module_start nadal zwraca 0. |
| UserService, jawne Initialize | `SceUserService`, create/connect bez danych (+0x1ba3,+0x1bee,+0x1c1d); potem opróżnianie kolejki 0: zdarzenia po 8 B (+0x1da0). GetInitialUser: cache lub sync `0x30011`, bez wejścia, wyjście userId 4 B (+0x3e00,+0xd00). Initialization zwraca błędy (+0x1d21…); create może zginąć wcześniej w Ipmi. GetLoginUserIdList czyta cache (+0x2c00). |
| AppContent, załadowanie i Initialize | Konstruktor +0x15f0 → +0x1a00: `SceAppContent` create/connect bez danych (+0x1a70,+0x1aae,+0x1ad8). Initialize: `0x20000`, wejścia 4 B SDK i 32 B parametru, wyjście 40 B (+0x1e0–0x249). Helper create loguje błąd i kontynuuje (+0x1ab3); to nie dowód bezpiecznego tolerowania braku usługi. |
| SaveData, jawne Initialize | `SceSaveData` (+0x10e3f,+0x10e97), connect 20 B: pierwsze i32 z parametru init, reszta wyzerowana (+0x10d84,+0x10daa,+0x10eb6). Błąd uruchamia sprzątanie i wraca jako błąd API (+0x10f70). Nie ustalono pełnego zestawu metod mount/initialize. |
| Pad / VideoOut | Bez bezpośrednich importów IPMI w tych obrazach. Pad otwiera `/dev/hid` (+0x286), VideoOut `/dev/dce` (+0x2906), tworzy equeue/thread (+0x9b0,+0xf38). Dalsze IPC przez zależności, np. Mbus/AvSetting; „VideoOutServiceThread” jest nazwą wątku. |
| NpManager, module_start | +0x27060 → +0x1b4d0; inicjalizacja pamięci może zakończyć ścieżkę przed IPC (+0x1b5c1,+0x1b5d2). `SceNpMgrIpc` create/connect bez danych (+0xd44d,+0xd4d3,+0xd4f1); osobno `SceNpService` przez helper +0x24f30. Błędy wracają; brak dowodu, że log S98 dotarł tu. Nie ustalono pełnego protokołu NP. |
| Mbus / AvSetting / NetCtl, przy użyciu | `SceMbusIpc` (+0x3307,+0x33a1), `SceAvSettingIpc` (+0x422,+0x90f), `SceNetCtl` (+0x1a61,+0x1a9d). AvSetting przed create otwiera `SceBootStatusFlags` (+0x494); brak flag może zapobiec IPC. NetCtl connect bez danych (+0x1ac2). Metody i warunki nie są pełnym śladem gry. |
| libSceSysCore, jawne Initialize | `SceSysCoreApp` (relokacja danych +0xc038 → +0x4140), create/connect (+0x2b4,+0x2d4). Błąd create prowadzi do abort (+0x38e); sam import tej biblioteki nie dowodzi wykonania Initialize. |

**MEASURED (lokalne porównanie SELF):** obecny `~/src/orbkit-dev/obj/exp-host/eboot.bin`
ma SHA256 `07924ba6bb4bdce493216cf1b4757a31ae9673bce20b8a5543faa5a08084e758`;
cztery segmenty danych SELF odpowiadają bajt w bajt `exp_host.oelf` z tego katalogu.
**READ (host+0x10eb0–0x10f12):** main wybiera eksperyment, otwiera log, wykonuje go i śpi;
bez własnego otwierania Pad/VideoOut/SaveData. DT_NEEDED hosta wskazuje tylko libkernel.
**ASSUMED:** minimum definiować dla `hello601` → `run.end`; eksperyment GPU lub test IPC
może wymagać więcej. Zwykła gra wywołująca API użytkowników, zapisów lub NP ma szerszy graf;
nie ma jednego uniwersalnego zestawu metod startowych wynikającego z listy preload.

## 6. Koszt oryginałów

**READ (SysCore+0x945,+0x989,+0xa83,+0xc64,+0xcb7):** SysCore oczekuje już
`SceBootStatusFlags`, semaforów, budżetu i montowania `/user/data`, następnie uruchamia
`/system/vsh/SceShellCore.elf`. **READ (+0x980f–0x9acb):** uruchamia również
orbis_audiod, GnmCompositor, SceVdecProxy, SceVencProxy i decid.
**READ (+0x77f,+0x32859,+0x6f3d9,+0x8bdff,+0x90406):** dalsze ścieżki dotykają
`/dev/geom.ctl`, `kratos_sbram`, `mbus`, `sbl_srv`, `authmgr`.
**READ (SysCore+0x925,+0x1d1e,+0x16ab9,+0xbf23; importy):** dochodzą budżety,
spawn/exec, nadzorowanie procesów i własne serwery. Powiązania z numerami syscalli:
568/569/571/609 (budżety), 587/607/610 (authinfo/typ), 614 (prepare suspend)
według wrapperów libkernel opisanych w S06; to nie zmierzony zestaw wykonany podczas bootu.
**MEASURED (liczenie ELF):** SysCore ma 21 DT_NEEDED i 387 relokacji PLT,
ShellCore 47 DT_NEEDED i 2019 relokacji PLT. Nie są to liczby wymaganych syscalli.
**READ (ShellCore+0x33b438,+0xa3e0a,+0x6a06c2,+0x4465a5):** Lnc współdzieli proces
z usługami zapisów, NP i ShellCoreUtil. **ASSUMED:** oryginał daje najszerszą zgodność
protokołu, lecz kosztem odtworzenia boot chain, urządzeń, stanu użytkownika i danych systemu;
nie wykazano zamknięcia zależności ani możliwości wyłączenia wszystkich zbędnych podsystemów.

## 7. Mechanizmy kernela, minimum i rekomendacja

**ASSUMED — zakres implementacji mechanizmu:** 622 w `sys/compat/sce`: obiekty z typem,
właścicielem i referencjami; create/destroy, wyszukanie endpointu, connect/accept/disconnect,
sesje/PID/authinfo, kopiowanie deskryptorów i danych, kolejki z limitami, sync request/reply,
async context/result, flagi sesji, timeout/EINTR, zamknięcie i obudzenie po śmierci peera.
Użyć blokad/kolejek oczekujących FreeBSD; dodatkowo uruchomić flagi 538–546 i sema 549–556.
Rekord dispatcher, kody błędów i limity potwierdzić przed uznaniem kontraktu za implemented.

**ASSUMED — minimum do pierwszego wyniku hosta:** dla ścieżki S98 `SceLncService`
z connect i sync `0x30013`, odpowiedzią app status oraz semaforem suspend dla appId.
Dla poprawnego authinfo zwykłego tytułu dodać co najmniej connect `SceShellCoreUtil`
i `SceAppMessaging`; flagi `SceShellCoreUtilAppFocus`, `SceShellCoreUtilCtrlFocus`,
`SceShellCoreUtilPowerControl` i SHM `/SceShellCoreUtil` (READ: SystemService+0xe666–0xe74a).
`SceSystemStateMgr` wymaga początkowo flag `SceSystemStateMgrInfo`/`SceSystemStateMgrStatus`
(READ: SystemService+0x18d71–0x18d98), nie dowiedziono konieczności jego RPC dla hello601.
NpManager po naprawie brakujących modułów/pamięci może dołożyć `SceNpMgrIpc`/`SceNpService`;
nie uznawać obecnej pominiętej inicjalizacji za dowód zbędności tych usług.
To dolne ograniczenie i kandydat do pomiaru, nie obietnica `run.end` bez następnego śladu.

**ASSUMED — rekomendacja (b):** jeden proces otwartych usług zastępujący potrzebny wycinek
ShellCore, wiele oryginalnych endpointów 622, bez dodatkowego protokołu ani odpowiedzi
zakodowanych w kernelu. Na start: connect/status i wymagane obiekty synchronizacji;
pozostałe metody z jawnym, potwierdzonym błędem zamiast pustego sukcesu.
Koszt: transport o średniej/dużej złożoności w obu wariantach; mały wycinek Lnc to
mniejszy koszt usług, lecz ryzyko źle rozpoznanych pól/stanu i ciągłego rozszerzania dla gier.
Wariant (a) ma duży koszt integracji bootu i znacznie większą powierzchnię zależności;
zachować jako profil referencyjny po implementacji mechanizmów. To propozycja do decyzji
architektonicznej względem domyślnego „oryginał najpierw” w rozdziale 08, zgodna z celem ADR-010.

## 8. Eksperyment konsolowy do potwierdzenia ABI (projekt, ASSUMED)

Nie wykonano go ani nie dodano kodu. Przyszły `tests/experiments/s22_ipmi.c`, wybierany
przez `/data/opexp.cfg` jako `s22_ipmi`, zwykły host TMPS10054, wynik `/data/opexp.log`
w stylu istniejących eksperymentów: `run.begin`, stempel/firmware, `run.call`, `run.end`.

1. Zanotować mapę modułów i rozwiązać `Hk7iHmGxB18`/publiczne eksporty Ipmi przez dlsym;
   porównać bazę i offset stubu. Nie podmieniać globalnej tablicy syscalli konsoli.
2. Z użyciem publicznego `IPMI::Client` skonstruować poprawny klient `SceLncService`,
   connect bez danych, wykonać tylko odczyt `0x30013`. Zapisać transport result,
   server result, rzeczywiste 12 B odpowiedzi, actual-size, KID i czasy; rozłączyć/zniszczyć.
   Odczyt potwierdza trzy kanały wyniku i usuwa niewiadomą dwóch pól statusu.
3. Oddzielny przebieg: własny endpoint `OpS22Echo` i dwa wątki z publicznym Server/Client;
   wrapper harnessu zapisuje sześć argumentów przed delegowaniem do prawdziwego 622.
   Server odpowiada na sync echo/async echo i handshake znanym statusem −7.
   Bufory z canary, długości 0/1/15/16/17, jeden i dwa deskryptory; zapisać również
   rekord odbioru dispatchera. Rejestracja może dać EPERM w procesie gry — zachować wynik,
   nie zastępować go domniemanym sukcesem ani wymogiem podniesienia uprawnień hosta.
4. Dla własnych uchwytów sprawdzić kolejkę pełną/pustą, poll/wait/set, skończony timeout,
   disconnect i ponowny create. Jeden kontrolowany błąd na uruchomienie: zły rozmiar bloku,
   nieistniejąca własna nazwa, nieaktualny KID; wynik raw syscalla, errno i wzór wyjścia.
   Przy błędzie raw create nie uruchamiać destruktora C++ z błędnym KID.
5. W kolejnym etapie dwa procesy echo potwierdzą izolację wskaźników, PID peera i exit cleanup;
   dwa wątki w hoście tego nie dowodzą. Porównać raw 622 z publicznym wrapperem,
   także cookie/argument 6, zanim zamrozi się prototyp i układy w kontraktach/orbdata.
   Nie wywoływać dump/raise, launch/kill ani metod zmieniających stan usług Sony.
