# M3 — projekt transportu Sony IPMI 622

`op-gf6.16`, `m3/ipmi`, 2026-10-20. **DESIGN ONLY**; bez implementacji i pomiarów konsoli.
**READ** = odczyt lokalnych źródeł/obrazów 11.00; **MEASURED** = istniejący pomiar;
**DESIGN** = proponowana decyzja, nie fakt o Sony; **UNKNOWN** = warunek do rozstrzygnięcia.
Numery syscalli są dziesiętne; wszystkie `op` i typy rekordów poniżej są szesnastkowe.

## 1. Zakres i dowody

- Podstawa ABI: [S22 §2–4, §8](s22-ipmi.md), w tym rozmiary bloków i config,
  `DataInfo` 16 B, `BufferInfo` 24 B; nie powielać całej tabeli operacji.
- Decyzja właściciela w [08](../architecture/08-uslugi-ipc.md) zastępuje rekomendację
  zamiennika z S22 §7: serwerami są oryginalne SceSysCore/SceShellCore.
  Kernel nie interpretuje metod Lnc/UserService ani nie produkuje appId/statusu gry.
- [03](../architecture/03-personality.md), [11](../architecture/11-kontrakty.md):
  kontrakty z dowodami, asercje rozmiarów/offsetów, status `partial` do potwierdzenia ABI;
  sam stub 622 w orbdata nie dowodzi sześciu argumentów kernela. `cookie` nie jest stałym magic.
- [ADR-010](../adr/ADR-010-minimum-ruchomych-czesci.md)/[011](../adr/ADR-011-haki-i-latki.md):
  adapter i obiekty w `sys/compat/sce`, bez demona transportu i łatek FreeBSD.
  Nowe użycia wewnętrznych API trzeba przy implementacji dopisać do rejestru ADR-011.
- **READ, lifetime:** `sce_namedobj.c` rozdziela copyin/alokację od `sp->lock`;
  `sce_dmem.c` rozlicza zasoby obrazu i zwalnia referencje VM; `sce_dynlib.c` ma
  `sce_proc_hold()` pod `PROC_LOCK`, detach w `sce_proc_free()`, finalny release później.
  `orbis_sysvec.c` wywołuje detach przez `sv_onexec_old` i `sv_onexit`.
- Dodatkowy **READ**: lokalny `libSceIpmi.sprx`; `Ipmi+offset` oznacza VA względem bazy,
  jak w S22. Poniżej tylko fakty zachowania, bez bajtów i implementacji Sony.

## 2. Namespace, KID, obiekty i lifetime — DESIGN

**Namespace:** jeden `sce_ipmi_domain` na konsolę, zakotwiczony w nadrzędnym jailu
`opsupervisor`; jail usług i podległe jaile tytułów z [07](../architecture/07-pliki-urzadzenia.md)
dzielą domenę. Konkretnie: najwyższy jail poniżej `prison0` jest korzeniem domeny,
potomkowie ją dziedziczą; dwa takie korzenie są izolowane. `prison0` ma osobną domenę.
To zakres per drzewo jaili, nie globalny hosta ani per dokładny `cr_prison`.
Nadzorca musi tworzyć tytuły pod wspólnym korzeniem; niezależne jaile najwyższego poziomu
nie zobaczą tych samych usług. OSD jaila i referencje domeny, bez nowego syscalla zarządczego.
Przeniesienie procesu do innej domeny odrzucić przez `PR_METHOD_ATTACH`, dopóki ma obiekty.
To polityka OpenProspero; PS4 nie dostarcza pomiaru topologii jaili FreeBSD.

Tabela nazw zawiera wyłącznie opublikowane `server`; nazwa klienta wskazuje cel connect,
wielu klientów może wskazać tę samą nazwę. Nazwy porównywać dokładnie po `copyinstr`;
duplikat serwera rozstrzygać atomowo. Limit długości i uprawnienia create są niezmierzone.
Wspólna domena daje widoczność endpointu, nie prawo do jego obsługi: create/connect/metadata
sprawdzają owner, typ, relację i authinfo (08), bez automatycznego dostępu za UID 0.
Nie wymyślać bitów caps; brak dowodu polityki oznacza jawny zakres `partial`.

| Obiekt | Właściciel i stan | Referencje / dostęp |
|---|---|---|
| `server` | obraz procesu rejestrującego; `LIVE/CLOSING/DEAD` | publikacja nazwy/KID, operacje w toku; lista połączeń nie posiada referencji |
| `client` | obraz procesu tworzącego; `NEW/CONNECTING/CONNECTED/DISCONNECTED/CLOSING/DEAD` | KID, operacje; config i docelowa nazwa jako kopie |
| `session` | obraz serwera; najpierw niepowiązana, potem związana z connect | KID, operacje; owner nie przechodzi na klienta |
| `connection` | związek server/client/session | posiada referencje do końców; usuwana jawnie przy zamknięciu, bez cyklu zwrotnego |
| `request` | connect/disconnect/sync; `QUEUED/DELIVERING/DELIVERED/DONE/CANCELLED` | publikacja, rezerwacja odbiorcy, waiter; pojedyncze zakończenie |
| `async_context` | klient i konkretna generacja połączenia | publikacja, serwer w toku; wynik aż do odbioru/anulowania |

KID: `uint32_t` w ABI, `0xffffffff` = −1/none, każdy sukces spełnia signed ≥0 (**READ**, S22).
Alokator domeny wydaje nieprzezroczyste wartości `1..INT32_MAX`; 0 pozostaje niewydawane.
Bez pakowania typu jak w namedobj 557 i bez ujawniania PID/adresu. Monotoniczny licznik,
bez ponownego użycia w żyjącej domenie; wyczerpanie daje błąd, nigdy wrap.
Wewnętrzna generacja owner/connection chroni także pending request i context przed ABA.
Nie jest to twierdzenie o przydziale Sony; numery między przebiegami nie są kontraktem.

Indeks KID jest wspólny domenie, ale lookup wymaga ownera albo wyraźnej relacji peer
dozwolonej dla danej operacji. Odgadnięty KID nie daje prawa do destroy/reply.
Connect wyszukuje obcy server po nazwie i bierze referencję; nie szuka przez cudze `p_emuldata`.
PID peera pochodzi z tożsamości uchwyconej przez kernel, nie z argumentu klienta;
PID nie służy jako trwała referencja. Metadata nie może wskazać nowego procesu po reuse PID.
`object`, `userData`, `event-handler` z config są opaque wartościami userspace:
kernel ich nie wywołuje; zwraca tylko do właściwej przestrzeni adresowej.
`getServer` sesji musi odtworzyć obiekt biblioteki serwera, nie arbitralnie zwrócić KID.

Publikacja KID posiada jedną referencję; indeks nazwy i lista ownera są nieposiadające.
Lista aktywnych connection w domenie posiada referencję, usuwaną przy zamknięciu;
request/context posiada referencję connection, jej listy żądań są nieposiadające.
Rejestr pending domeny posiada request/context aż do terminalnego stanu/odbioru wyniku;
owner i OSD posiadają domain, a detach usuwa publikacje przed oddaniem ich referencji.
Lookup pod blokadą bierze referencję przed jej puszczeniem. Destroy usuwa publikację,
zamyka połączenia i budzi wszystkich, a pamięć znika dopiero po ostatnim `release`.
Owner to osobny refcountowany kontekst obrazu w `sce_proc`; request nie trzyma go przy życiu
przez cykl `owner → request → sce_proc`. Nie trzymać surowych `proc/thread` po syscallu.

Exit i udany exec (także przejście na natywne ABI) unieważniają wszystkie KID tego obrazu,
zdejmują nazwy, anulują konteksty/kolejki, odłączają sesje i budzą peerów.
**Detach ma uruchamiać zamknięcie natychmiast**, przed finalnym `sce_proc_release()`:
odłożenie go do ostatniej referencji zakleszczyłoby waitera czekającego na peer death.
Po exit klienta żywy server zachowuje własną nazwę; po exit serwera klient może zachować
swój obiekt `DISCONNECTED`, ale stare session/context nie łączą się z nowym serverem tej nazwy.
Przeżywają tylko referencje potrzebne do dokończenia sprzątania, bez dostępu do starego VM.
Fork/inheritance to **UNKNOWN**, osobny `op-s98.9`; nie kopiować KID z tabeli namedobj.
Pierwszy test uruchamia dwa obrazy z nadzorcy, bez polegania na niezaimplementowanym fork Orbis.

## 3. Przenoszenie danych, limity i czekanie — DESIGN

622 tylko dla sysvec Orbis: `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)`.
Ma trzy kanały: errno syscalla, `result32`, wynik metody/handshake (**READ**, S22).
Adapter kopiuje blok o rozmiarze właściwym dla op, następnie config i tablice deskryptorów;
sprawdza overflow mnożeń/sum, zakres liczników, capacity i indeksy przed alokacją.
Config server/client/session `0x38/0x150/0x10` i offsety bierzemy z S22, nie z hostowego C++.
Nie traktować oszacowań scratch biblioteki jako limitów kernela.

Client `copyin` wejść → bufory kernela → `copyout` w wywołaniu 201 serwera;
server `copyin` odpowiedzi → bufory kernela → `copyout` w wywołaniu klienta.
Deskryptory klienta snapshotować raz; do dispatch kodować dane, długości i capacity,
nie obce adresy. Format serializacji ma odpowiadać bibliotece (§4).
Adres wyjścia sync przechowuje tylko aktywny syscall klienta; po powrocie/EINTR nie wolno
go użyć. Async 243 i odbiory wiadomości dostarczają nowe lokalne bufory przy każdym wywołaniu.
Nie mapować ani nie pinować obcego VM; `object/userData` nie są buforami danych.

Przed enqueue rezerwować kredyt na metadata, wejścia, maksymalną odpowiedź i scratch kopii,
żeby pełna kolejka nie uniemożliwiła reply. Limity count/bytes obowiązują równocześnie
per client/queue, owner i domain; także `DELIVERED`, nieodebrane wyniki i kopie tymczasowe
są rozliczane. Pamięć wyniku obciąża klienta; sender płaci za wiadomość aż do odbioru.
Rezerwacja pod blokadą, alokacja poza nią, ponowna walidacja stanu, rollback przy błędzie.
Po rozłączeniu/exit każdy kredyt musi wrócić, nawet przy niedostarczonym `result32`.
Proponowane sufity ochronne (**nie Sony**): 255 B nazwy, 64 deskryptory, 1 MiB payload
na request/message, 1024 outstanding na client, 4096 obiektów na owner,
1024 rekordy na queue, 65536 obiektów na domain, 16 MiB na owner i 64 MiB na domain.
Config może żądać mniej, nigdy ominąć sufitu; async rezerwuje wynik według config klienta,
bo 241 nie zawiera output capacity. Nadmiar odpowiedzi odrzucić, nie powiększać rezerwacji.
Tablica config klienta mieści 32 pojemności kolejek; ich jednostki i flags wymagają pomiaru.
Sufity poddać testom śladów oryginalnych usług; nie oznaczać ich jako `MEASURED`.

Sync 320: enqueue → czekanie na reply 232 albo stan terminalny; tylko server właściciel
sesji może odpowiedzieć, odpowiedź kończy dokładnie jeden request, actual-size ≤ capacity.
Nieznany parametr reply/cookie może identyfikować slot; nie zastępować go „ostatnim request”.
W pokazanym bloku 320 **nie ma timeout ptr**: nie dopisywać argumentu ani ukrytego limitu.
Jeśli timeout invoke wynika z flags/config, wdrożyć dopiero po dowodzie; pozostałe wait/connect
mają jawny timeout. Wewnętrzne wait obsługują deadline, sygnał, cancel i peer death.
Deadline liczyć raz zegarem monotonicznym; kolejne pobudzenia nie odnawiają czasu.
Znaczenie NULL/0, jednostki i zapis czasu pozostałego do ptr są **UNKNOWN**.

Pętla predicate + `cv_wait_sig`/`cv_timedwait_sig_sbt`; sygnał nie oznacza odpowiedzi.
Na timeout/EINTR usunąć niedostarczone żądanie; dla dostarczonego zachować tombstone
i odrzucać spóźniony reply bez dotykania wyjść klienta. Peer death zamyka stan i robi broadcast.
**UNKNOWN krytyczne:** 201/400/320 bywają ponawiane przez bibliotekę po EINTR (S22 §2);
trzeba zmierzyć, czy Sony zachowuje transakcję, czy anuluje ją przed zwrotem.
Nie wolno wypuścić EINTR po dostarczeniu i potem bezwarunkowo wykonać metody drugi raz.
Przed włączeniem retry wymagany zmierzony sposób wznowienia/cancel; fingerprint wskaźników
nie jest bezpiecznym identyfikatorem. `ERESTART` z CV wymaga jawnej decyzji adaptera.

Async 241 rezerwuje slot i opaque 32-bit context klienta, enqueue nie czeka na metodę.
242 zapisuje wynik i bufory w kernelu, dopiero potem podnosi wskazane event bits;
243 pobiera gotowy wynik, a dopiero udane dostarczenie zwalnia slot (DESIGN do pomiaru).
Uwzględnić 444 po callbacku dispatchera: oddzielić potwierdzenie dostarczenia od finalnego
wyniku; dokładna rola 444 i parametry 242/243 pozostają **UNKNOWN**.

Wiadomości: odrębne FIFO per connection, kierunek i queue index; 251/252 odbiera client,
456/457 session, 253/254 wysyła session, 255 opróżnia wskazaną kolejkę.
Nie zakładać symetrycznego send klienta, którego S22 nie dowodzi.
Blokujące send/get czekają na miejsce/dane; try od razu zwraca zmierzony błąd pełnej/pustej.
Za mały bufor i EFAULT nie mogą bezwarunkowo zgubić wiadomości; rezerwacja head na czas
copyout, commit dequeue po sukcesie, rollback przy błędzie (polityka **DESIGN**).
Analogicznie 201 rezerwuje rekord i zatwierdza odbiór po kompletnym copyout; częściowy
zapis userspace jest możliwy, lecz nie wolno publikować sukcesu ani niezwracalnego zasobu.

Flagi sesji 490–493: indeksowana tablica 64-bit bits w connection, wspólny predicate wait/poll
i set; stan level-triggered, bez utraty set przed wait. Tryby AND/OR, clear, op 492,
reset po disconnect i atomowość consume wobec EFAULT wymagają pomiaru, nie kqueue atrapy.

## 4. Dispatcher biblioteki — READ i wymagany model

**READ** (`Ipmi+0x1d50–0x2004`, `+0x41b0–0x42ec`): wątek userspace stale woła 201,
po EINTR ponawia, po obsłużonym rekordzie wraca do odbioru. `0x80020023` kończy pętlę;
`0xb0` jest obsłużonym rekordem bez callbacku. Nieznany kind może skończyć się pułapką.
Rekord sterujący ma co najmniej 24 B: odczyty kind u32 pod +8, `dispatchKid` u32 pod +12,
lokalny wskaźnik obiektu pod +16; pełny layout, znaczenie +0 i trybu 201 są **UNKNOWN**.
Nie mylić 32 B zewnętrznego bloku 201 z rozmiarem tego rekordu.

| Odbiór 201 | Zachowanie userspace i następne wywołanie |
|---|---|
| kind 1 | callback connect, tworzenie session przez 4, potem 212 z wynikiem handshake (`+0x2200`, `+0x2487–0x24d1`, `+0x35d0–0x36ad`) |
| kind 3 | callback disconnect, potem 222 (`+0x1ebf–0x1eef`) |
| kind `0x41/0x8041` | sync z wieloma deskryptorami, callback sesji; reply 232 przez API session (`+0x25e0`, `+0x3a60`) |
| kind `0x43` | async, callback sesji i 444; wynik oddzielnie przez 242 (`+0x2b10`, `+0x3ac0`) |
| kind `0x51/0x8051`, `0x53` | warianty pakowania pojedynczego bufora sync/async (`+0x2de0`, `+0x3220`); nie odrzucać jako obcych |
| kind `0xa0` | callback na lokalnym obiekcie (`+0x1e44–0x1e58`); znaczenie zdarzenia UNKNOWN |

**READ** (`+0x2606–0x2677`, `+0x2b3d–0x2ba6`): dispatcher parsuje payload z nagłówkiem,
liczbami wejść/wyjść i inline długościami/danymi, nie tablicę obcych ptr;
ta ścieżka biblioteki sprawdza do 10 deskryptorów. To ograniczenie biblioteki, nie dowód kernela.
202 ma blok 24 B: u32 pod +0 i dwa u64 pod +8/+16 (`+0x4299–0x42a0`).
Stop/wake używa wartości 1,0,0 (`+0x34a3–0x34b1`, `+0x3576–0x3582`),
a decyzja wyjścia obejmuje lokalną flagę biblioteki. Nie utożsamiać 202 z destroy server.

**DESIGN:** FIFO servera przenosi connect, disconnect, invoke i kontrolę; 201 śpi,
gdy nie ma rekordu, i rezerwuje tylko jeden dla jednego odbiorcy. Kernel nie uruchamia
callbacków ani własnego dispatch thread. Odpowiedzi 212/222 budzą właściwy connect/disconnect;
232/242 korelują sesję i request/context, nie sam TID odbierającego. Obsłużyć wielu dispatcherów.
Wake 202 wymaga trwałego control record/generacji, żeby nie zginąć przed wejściem w wait;
zarezerwowany kredyt kontroli pozwala zatrzymać dispatcher przy pełnej kolejce danych.
Związek `4 → pending_connect → 212` musi wynikać ze zmierzonego ABI: blok 4 nie niesie
jawnego server/client KID. Nie dopisywać argumentów i nie zakładać bez dowodu powiązania
z „ostatnim connect tego wątku”. Dokładne pakowanie i wiązanie blokują pierwszy slice.

## 5. Event flags 538–546 i semaphores 549–556 — osobne zadanie

Potrzebne oryginałom obok flag IPMI (**READ**, S22 §3/5/6 i [06](../architecture/06-procesy-watki.md)).
Zalecane osobne beady implementacyjne; tutaj tylko granica projektu, bez nadawania nowych ID.
538 create, 539 delete, 540 open, 541 close, 542 wait, 543 trywait, 544 set,
545 clear, 546 cancel; 549 create, 550 delete, 551 open, 552 close, 553 wait,
554 trywait, 555 post, 556 cancel (**READ**, `contracts/orbis/syscalls.toml`, stan `missing`).
Najmniej kodu: nazwane obiekty compat w tej samej domenie konsoli, uchwyty per owner,
`mtx` + CV + kolejka waiterów FreeBSD; bez nowego planisty, demona i zmian `_umtx_op`.
Nie udawać, że 557 jest rejestrem synchronizacji, ani że POSIX sem jest identyczny z Sony.
Event flag przechowuje bits i wait predicate; sema count/max, wait pobiera żądaną liczbę
atomowo, post sprawdza overflow. Delete usuwa nazwę i budzi waiterów; close zwalnia uchwyt,
cancel budzi aktualnych waiterów bez automatycznego usunięcia nazwy (**DESIGN do pomiaru**).
Zmierz: attributes/FIFO/priority, AND/OR, clear mask vs clear bits, clear-on-wait,
single/multi-waiter, count/cancel outputs, timeout i lifetime po exit twórcy.
Nazwany obiekt może przeżyć twórcę dzięki innym open handles (propozycja), nie stary uchwyt
obrazu po exec. S22 §8 mierzy tylko flagi IPMI; zwykłe evf/sema wymagają rozszerzenia eksperymentu.

## 6. Blokady i spanie — DESIGN

Jedna `domain.mtx` chroni indeksy, stany, kolejki, rezerwacje i liczniki; na początek
bez osobnych blokad session/request. Wszystkie CV danej domeny używają tej samej mutex.
Krótkie sekcje; kopiowanie i alokacje nie mogą serializować całej konsoli.
Porządek faz: jail/OSD lub `PROC_LOCK` → pobranie referencji → puszczenie blokady →
`domain.mtx`. Nie zagnieżdżać `domain.mtx` w `PROC_LOCK`, prison lock ani `sp->lock`.
Nie trzymać dwóch domain mutex; nie dodawać ścieżki odwrotnej do `sp sx → VM → object` dmem.
Pod mutex tylko przejścia stanów i broadcast; `copyin/out/instr`, `malloc(M_WAITOK)`,
authinfo/VM/OSD lookup i finalne destruktory poza nią. CV zwalnia ją atomowo przy spaniu;
przed snem ponowny predicate, po powrocie ponowna walidacja dead/generation/deadline.
Referencje utrzymują obiekt podczas copyout i wait; zamknięcie nie czeka na callback userspace.
Po detach żadnych oczekiwań na reply; unload modułu dopiero po opróżnieniu domen i referencji.

## 7. Błędy: dowód a propozycja

**READ:** errno kernela tłumaczy libkernel, nie personality (03); `result32` jest oddzielny,
ujemny wynik metody, np. −7, nie jest errno. S22 dowodzi retry `0x80020004` = EINTR
i obsługi `0x80020025` = errno 37 przez connect; to nie dowód przyczyny każdego zwrotu.
`0x8002004e` odpowiada errno 78/ENOSYS, nie klientowi 78.
Dodatkowy READ pętli: `0x80020023` (errno 35/EAGAIN) kończy dispatcher;
212/222 tolerują `0x80020002` (ENOENT). To gałęzie biblioteki, nie pomiar warunków kernela.
**DESIGN/ASSUMED:** EFAULT dla złego lokalnego bufora; EINVAL dla layout/count/type;
ENOENT dla braku nazwy/stale KID, EEXIST dla duplikatu, EPERM/EACCES dla polityki;
EAGAIN dla full/empty, ETIMEDOUT dla deadline, ECONNRESET dla peer death,
ECANCELED dla cancel, ENOMEM/ENOSPC dla limitu. Kanał `errno/result32` każdego z nich
wymaga pomiaru; nie zamrozić tej listy jako ABI. Nieznany op: jawne ENOSYS i tracing,
bez sukcesu; niewdrożone operacje diagnostyczne 10/12d/12e/271/372/473 też nie są no-op.

## 8. Małe kroki implementacji i plan testów (żadnego tu nie uruchomiono)

Zależności `E1…E5` oznaczają punkty [S22 §8](s22-ipmi.md), bead eksperymentu `op-5ry.58`.
`E+` to potrzebne rozszerzenie, którego obecny plan nie pokrywa. Host sprawdza kontrakty,
fixtures zachowania i budowę; działanie kernela dowodzą testy gościa ATF/Kyua z obrazami Orbis.

1. **Pion create server/client → connect → sync invoke między dwoma procesami Orbis.**
   Minimalny zestaw 0/2/4/201/212/320/232 oraz destroy; kontrakty i lifetime w tym samym slice.
   Guest: własny echo endpoint, dwie metody, connect 0 i osobny odrzucony handshake −7,
   wynik metody oddzielnie,
   canary i 0/1/15/16/17 B, dwa deskryptory; żadnego specjalnego traktowania `0x30013`.
   Host: asercje ABI, round-trip fixture serializacji, build personality i testów.
   Zależność E1/E3/E5: sześć argumentów/cookie, rekord 201, pakowanie i wiązanie session,
   PID, izolacja ptr; dwa wątki z E3 nie zastępują E5. Bez tych wyników slice zostaje `partial`.
2. **Wait/cancel/cleanup i ograniczenia zasobów.** Guest: sygnał podczas 201/connect/invoke,
   peer exit/exec, destroy w trakcie reply, spóźniona odpowiedź, EFAULT na każdym copyout,
   full/timeout i powrót liczników do zera. Host: fixtures błędów/czasów, build z INVARIANTS/WITNESS.
   E4/E5 + E+: EINTR przed/po delivery, restart, exec, kolejność race, partial copyout,
   limity config; E4 samo nie ustala exactly-once dla invoke ani jego timeoutu.
3. **Namespace, metadata i równoległość sync.** Guest: usługi w jailu rodzica, klient w dziecku,
   izolowana druga konsola, obcy/stale KID, PID/authinfo, wielu klientów i dispatcherów.
   Host: fixtures lookup/metadata i kontrakty 302/463–46b. E5 + E+: KID ownership,
   uprawnienia/duplikaty, równoległe reply; izolację domen FreeBSD testuje wyłącznie guest.
4. **Wake/stop oraz async.** Guest: 202 przed/w trakcie wait, pełna kolejka, ponowny odbiór,
   241/242/243/444, wiele context i wyników odebranych w innej kolejności, utrata peera.
   Host: fixtures kind i kontekstów. E3/E4 + E+: wszystkie kind, rola 444, flagi 242/243,
   retry wyniku, wielowątkowość i brak utraty wake. Nie używać TID jako context ID.
5. **Message queues.** Guest: wszystkie send/get/try/empty, granice capacity, FIFO,
   EFAULT/za mały bufor, full + peer death. Host: fixtures rozmiarów i indeksów.
   E4 + E+: kierunki, jednostki config, truncate/consume i empty wobec zarezerwowanego head.
6. **Session event flags.** Guest: set przed wait, AND/OR/clear, wielu waiterów,
   async result przed notyfikacją, disconnect. Host: fixtures trybów/timeout outputs.
   E4 + E+: semantyka 491/492/493, reset, consume przy EFAULT, indeksy i initial bits.
7. **Osobne evf/sema i integracja usług.** Guest: 538–546/549–556 między procesami,
   named open/close/delete/cancel, exit/exec i wyścigi. Host: ABI fixtures/build.
   E+ poza S22: układy i semantyka zwykłych flag/sema; zależność startu oryginałów, nie 622.
8. **Oryginalne SceSysCore/SceShellCore jako odbiorcy transportu.** Guest: dispatcher loops,
   wiele endpointów, Lnc status/12 B, UserService notifications, reconnect/restart usług;
   Host: porównanie z zachowaniami E2/E3–E5, raport pokrycia op i trace SDT bez payloadów.
   E2 ustala status i trzy wyniki, E+ ślad użytych prywatnych op/config/flag.
   Boot zależy także od budżetów/authinfo/urządzeń z S22 §6; samo 622 nie zamyka tych zależności.

## 9. Pytania blokujące zamrożenie kontraktu

Pełny layout/control i payload 201, binding 4/212, korelacja 232/242 i rola cookie/444;
kind `0xa0`, tryby 201 i dokładne wake/stop 202; FIFO między typami, thread affinity reply;
KID globalność na Sony, uprawnienia/peer metadata, nazwy i limity config;
retry po dostarczeniu, timeout invoke i czas pozostały; async consume/cancel i błędy kanałów;
message truncate/empty, event consume/clear; przeżycie nazw po exit i dziedziczenie po fork.
E3 może zakończyć się EPERM: taki wynik zachować; nie dowodzi ABI dispatch i nie upoważnia
do podniesienia uprawnień. Bez E5 i rozszerzeń E+ nie deklarować zgodności z oryginalnymi usługami.
