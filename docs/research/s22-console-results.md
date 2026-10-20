# S22 — wyniki konsolowe PS4 11.00

**MEASURED, 2026-10-20, proces gry TMPS10054, `exp/s22-ipmi`, `op-5ry.58`.**
Dziewięć przebiegów potwierdza raw create/getter, połączenie z `SceLncService`,
własny connect/sync i wybudzenie odbiornika. Async zatrzymał serię na EINVAL;
zwykłe EVF/sema zatrzymały się na named open. Pięć capture zawiera `run.end`,
cztery są częściowe. Brak `run.end` nie unieważnia poprzedzających go pomiarów,
ale nie pozwala przypisać wyników niewykonanym podpróbom.

## Źródła i zakres pomiaru

Źródła to zewnętrzne pliki tylko do odczytu
`~/src/orbkit-dev/logs/console-2026-10-20/2026-10-20-s22_*.log`.
Wszystkie dziewięć stempli podaje firmware
`11.008.001 (0x11008001), rc 0` i commit `e53bd78+opd01681a`.
Poniższe odwołania `L…` oznaczają numery w odpowiednim surowym capture;
nazwa przebiegu wraz z cytowaną treścią identyfikuje dowód także po normalizacji.
Linki prowadzą do wyciągów `.app.expected`, a nie do pełnych logów systemu.

Wyciągi zachowują kolejność wszystkich dostępnych własnych linii `run.begin`,
`stamp`, `sce.s22`, `run.call` i istniejących `run.end`, bez prefiksów czasu klog.
`{commit}` zastępuje stempel; adresy, TID, PID i zmienne czasy mają symbole
opisane w [README](../../tests/experiments/s22_ipmi.README.md#owner-buildruncapture-and-placeholders).
KID, statusy, rozmiary, zera timeoutów i bajty poza polami adresów/PID pozostają
literalne. Komentarze `#` o niepełnym zakończeniu są adnotacją, nie logiem konsoli.
Nie przeniesiono binariów, identyfikatorów konsoli ani niezwiązanych linii Sony.

Każdy wynik niżej ma status **MEASURED w podanym przebiegu**. Opisy układów
nie oznaczają pełnej walidacji ABI. Próby IPMI używały własnego raw syscall 622;
nie ładowały `libSceIpmi` ani jej publicznych obiektów. Tylko E1 porównuje raw
getter z rozwiązanym stubem `ipmimgr_call` w libkernel. Dwa wątki jednego obrazu
nie dowodzą kopiowania między przestrzeniami adresowymi.

## Wyniki dziewięciu przebiegów

### 1. `s22_sync_all` — named EVF open odrzuca obiekt

[Wyciąg](../../tests/experiments/s22_sync_all.app.expected).
Uruchomiła się tylko pierwsza podpróba `s22_evf_sema`, `E+ mode 0`.
L1027–1036: `run.call create.00000001 sceKernelCreateEventFlag`,
`create name OpS22Evf attr 0x21 ... evf initial 0`, `create result 0x0`,
a następnie `run.call open.00000002 sceKernelOpenEventFlag` i
`open result 0x80020003 errno_snapshot 3 sce_errno 3`. Obiekt właśnie utworzony
w tym samym procesie miał uchwyt `0x7d`; named open zwrócił **ESRCH**.
Obie kontrole wyjścia dały `output guards 1`.

L1037: `INCOMPLETE unexpected EVF/sema status; abort remaining subcases`.
Delete zwrócił 0 (L1041), oba bounded join zwróciły 0, a podpróba kończy się
`subcase.end s22_evf_sema complete 0; worker joined` (L1047).
Nie ma `run.end`. Poll/wait/clear/cancel w tej podpróbie oraz pozostałe siedem
podprób composite nie mają wyniku. Pomiar nie określa przyczyny ESRCH ani
poprawnych atrybutów publikujących nazwę. Odpowiada części E+ z M3 §8/§9.

### 2. `s22_ipmi` — raw client i getter zgodny ze stubem

[Wyciąg](../../tests/experiments/s22_ipmi.app.expected).
L252–255: raw `op 0x2 ... size 24 cookie 0xdeadbadecafebeaf` zwrócił
`rax 0 carry 0 errno 0 result 0xa566 guards 1`: client KID **42342**.
L257–268: getter `op 0x467` zwrócił transport 0 i result 0,
`raw getter userData 0x22552255`; po
`run.call ipmi.getter.00000003 ipmimgr_call` stub zwrócił
`stub getter rc 0 errno 0 result 0x0 userData 0x22552255`.
Raw destroy `op 0x3` zwrócił 0, a L279 zawiera `run.end s22_ipmi`.

Potwierdza to wąski fragment E1 z S22 §8: sześć przekazanych argumentów,
zaakceptowany cookie i zgodność getterów dla poprawnego własnego KID.
Nie ustala wymagalności cookie, wszystkich prototypów ani zachowania publicznej
klasy `IPMI::Client`; nie wykonano planowanej w starszym §8 mapy `libSceIpmi`.

### 3. `s22_ipmi_lnc` — GetAppStatus: 12 B i trzy kanały wyniku

[Wyciąg](../../tests/experiments/s22_ipmi_lnc.app.expected).
Raw create zwrócił client KID **9574** (L210–214).
L215–220: connect `0x400` ma `rax 0 carry 0 errno 0 result 0x0`,
`connect handshake 0 timeout_remaining 999623`.
L223–232: invoke `op 0x320 ... size 48 cookie 0x30013` zwrócił
`rax 0 carry 0 errno 0 result 0x0 guards 1`, następnie:

```text
sce.s22 reply descriptor 0 actual 12 capacity 12
sce.s22 GetAppStatus.12bytes +0x0 0e2c00600125006005000000
sce.s22 reply transport result 0x0 server_result 0x0 guards 1 match 1
```

To wynik metody **`SceLncService 0x30013`**: 12 rzeczywistych bajtów,
transport syscalla 0, operation/transport result 0 oraz osobny server result 0.
Bajty odpowiadają trzem słowom little-endian `0x60002c0e`, `0x60002501`, `0x5`;
ten pomiar nie nadaje im nazw semantycznych. `match 1` w gałęzi LNC nie jest
porównaniem zawartości ze znanym wzorcem usługi — sprawdzany jest rozmiar,
a zawartość została odczytana z usługi.

Disconnect `0x310` i destroy client `0x3` zwróciły 0; `disconnect remaining 0`
(L239), `run.end s22_ipmi_lnc` (L251). Linia
`raw lifecycle connects 0 ... receives 0 ... session -1 server -1` (L241)
dotyczy lokalnego dispatchera, którego tu nie uruchomiono; nie zaprzecza
udanemu connect do zewnętrznej usługi. To pomiar E2 i części pytania M3 o LNC,
bez walidacji publicznego wrappera i bez identyfikacji KID serwera usługi.

### 4. `s22_ipmi_all` — connect/sync działają, async przerywa serię

[Wyciąg](../../tests/experiments/s22_ipmi_all.app.expected).
Composite osiągnął `s22_ipmi_connect`, `s22_ipmi_sync`, `s22_ipmi_async`.
Pierwsze dwie podpróby mają `complete 1; worker joined` (L506, L1091).
Wykonane raw create-server nie zwróciły EPERM; własny `OpS22Echo` był dostępny
w tym procesie gry. Nie uogólnia to uprawnień do innych endpointów/procesów.

| Podpróba | Client KID | Session KID | Server KID | Dowód |
|---|---:|---:|---:|---|
| `s22_ipmi_connect` | 9598 | 17762 | 42342 | L492: `raw lifecycle connects 1 disconnects 1 sync 0 async 0 receives 3 KIDs client 9598 session 17762 server 42342` |
| `s22_ipmi_sync` | 17791 | 17789 | 50534 | L1077: `raw lifecycle connects 1 disconnects 1 sync 10 async 0 receives 13 KIDs client 17791 session 17789 server 50534` |
| `s22_ipmi_async` | 25982 | 34146 | 58726 | L1274: `raw lifecycle connects 1 disconnects 0 sync 0 async 0 receives 2 KIDs client 25982 session 34146 server 58726` |

Connect: create session `op 0x4` zwrócił `result 0x4562` (17762, L352),
odpowiedź `op 0x212` na client KID 9598 zwróciła 0 (L356–358),
a client otrzymał `connect handshake 0 timeout_remaining 520374` (L366).
Gettery `0x302` i `0x465` na session zwróciły 0; L379 podaje
`peer pid 143 server identity 0x59fe80 local server object 0x000000000059fe80; same-image only`.
Zmierzono równość zwróconej tożsamości z adresem własnego server object
i PID tego przebiegu, nie globalność KID ani izolację wskaźników.
Normalny disconnect `0x310` został obsłużony przez `201 kind 0x3` i reply `0x222`;
po wake/join destroy session/client/server (`5/3/1`) zwróciły 0.

Sync: dostępny fragment potwierdza `201 kind 0x8041 dispatchKid 17789 object 0x0`
(np. L681) oraz reply `op 0x232` na session KID 17789.
Dla **dwóch deskryptorów**, długości **0/1/15/16/17**, zachowały się wszystkie
`matrix count 2 length ...`, pary invoke/reply, `actual == capacity` dla obu
wyjść oraz `reply transport result 0x0 server_result 0x2255 guards 1 match 1`
(L633–964). Przykład 17 B: `fixture.reply ... c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4`
i `... cbcccdcecfd0d1d2d3d4d5d6d7d8d9dadb` (L959, L962).
To niezależna odpowiedź fixture, nie dowód dekodera echo.

**Capture ma lukę:** po `before raw622 seq 24 ... op 0x302` (L611) pojawia się
końcówka dumpu i reply `seq 39`, wynik invoke `seq 38` (L617–620).
Nie ma pełnych śladów sekwencji 25–37 ani początku invoke 38.
Dla jednego deskryptora zachowała się końcówka próby 17 B:
`reply descriptor 0 actual 17 capacity 17` i wynik `0x2255 ... match 1`
(L627–630). Licznik `sync 10` i `complete 1` są zmierzonym podsumowaniem harnessu;
nie odtwarzają brakujących szczegółów prób 0/1/15/16 B z jednym deskryptorem.
Wyciąg zachowuje lukę bez dopisywania przewidywanych linii.

Async: L1208 zapowiada `matrix count 1 length 0`. Pierwszy invoke
`seq 72 ... op 0x241 ... size 48 cookie 0x22550002` zwrócił
`rax 22 carry 1 errno 22 result 0xffffffff guards 1 us 5` (L1209–1212),
czyli **EINVAL z naszym blokiem**, nie ogólny brak async.
Dump bloku ma słowa: method `0x22550002` przy +0, zera przy +4/+8/+12,
count 1 przy +16, wskaźnik deskryptora przy +24, wskaźnik context przy +32
i mode 1 przy +40 (L1210–1211). Nie ustalono, które pole lub warunek odrzucono.
Nie doszło do async reply/result `242/243/444` ani reszty macierzy.

Po `INCOMPLETE unexpected raw622 failure` (L1217),
`terminateConnection 0x520` na client KID 25982 zwrócił 0 (L1218–1219).
Oczekujący `201 seq 69` wrócił z transportem 0; dump i linia interpretacji
pokazują **`kind 0xa0 dispatchKid 34146 object 0x0`** (L1226, L1271).
Jest to obserwacja po terminateConnection; nie dowodzi wszystkich znaczeń
`0xa0` ani jego obsługi przez publiczny dispatcher. Harness zapisał
`INCOMPLETE unexpected 201 kind; no callback or pointer guessed` (L1272).

Po join destroy session i client zwróciły 0, ale destroy-server
`seq 77 op 0x1` zwrócił `rax 16 carry 1 errno 16 result 0xffffffff guards 1`
(L1275–1282): **EBUSY podczas sprzątania bez ukończonego disconnect**, w stanie
pozostawionym przez tę sekwencję połączenia. To dowód, że nawet po
terminateConnection i lokalnym destroy session/client server może pozostać busy;
nie ustala wewnętrznej przyczyny ani momentu zwolnienia połączenia.
L1284: `teardown: s22_ipmi_async stuck in raw622 1 destroy-server; dispatcher finished;
raw object destroy failed; process exit owns teardown; process exit after 100000us grace; no run.end`.
To zaplanowane `_exit` ścieżki watchdog/teardown po błędzie, nie wygaśnięcie
15-sekundowego budżetu; capture potwierdza SIGSYS (L1288).

Nie ma `run.end s22_ipmi_all`. `s22_ipmi_queue`, `s22_ipmi_flags`,
`s22_ipmi_recreate` i `s22_ipmi_handshake` nie rozpoczęły się.
Są to wyniki części E3/E4 i pytań M3 §9 o binding, kinds i lifetime;
nie ma wyniku dla odrzucenia handshake −7, kolejek ani session flags.

### 5. `s22_ipmi_wake` — 202 wybudza aktywny 201

[Wyciąg](../../tests/experiments/s22_ipmi_wake.app.expected).
L281–286: `seq 10 ... op 0x202 kid 9684 ... size 24` z blokiem
`010000000000000000000000000000000000000000000000` (`{1,0,0}`)
zwrócił `rax 0 carry 0 errno 0 result 0x0`.
Oczekujący dispatcher `seq 7 op 0x201` również wrócił z wynikiem 0.
L290 zawiera control
`0000000000000000b0000000ffffffff0000000000000000a5a5a5a5a5a5a5a5`,
a L332: `201 kind 0xb0 dispatchKid -1 object 0x0`.
Całe zalogowane okno payload tej odpowiedzi pozostało A5.

Odbiornik kontynuował: następny `201` odebrał disconnect `kind 0x3` (L379),
na który `0x222` odpowiedział 0. Drugi `202` w normalnym cleanup ponownie
dał `kind 0xb0` (L392–442), po czym join i destroy `5/3/1` zakończyły się 0.
L444: `raw lifecycle connects 1 disconnects 1 sync 0 async 0 receives 4 KIDs
client 42365 session 1393 server 9684`; L460: `run.end s22_ipmi_wake`.
Gettery zwróciły peer PID 149 i server identity równą własnemu server object
(L279). **202 wybudza dispatcher i dostarcza B0 w tej sekwencji**; nie ustala to
trwałego stopu, destrukcji dispatchera, kolejności wielu wake ani zachowania
202 przed rozpoczęciem wait. Odpowiada części pytania M3 §9 o wake/stop.

### 6. `s22_sema_max` — overflow nie został osiągnięty

[Wyciąg](../../tests/experiments/s22_sema_max.app.expected).
L243–252: create `OpS22Sema` z **`attr 0x1`**, initial 2, max 3 zwrócił 0,
a `sceKernelOpenSema` tego obiektu w tym samym procesie zwrócił
`open result 0x80020003 errno_snapshot 3 sce_errno 3`: **ESRCH**, guards 1.
W capture sema nie ma `attr 0x21`; ten atrybut dotyczy EVF z `s22_sync_all`.

L253: `INCOMPLETE unexpected EVF/sema status; abort remaining subcases`.
Delete zwrócił 0, joins 0, L263: `subcase.end s22_sema_max complete 0; worker joined`.
Nie ma `run.end`. Nie wykonano drain initial 2 ani signal 4 przy max 3,
więc brak pomiaru błędu overflow. To drugi wynik named open w E+.

### 7. `s22_ipmi_err_name` — brak endpointu: finite timeout i EAGAIN

[Wyciąg](../../tests/experiments/s22_ipmi_err_name.app.expected).
Client dla `OpS22Missing` otrzymał KID **1492**.
L225: `controlled-error 1/1 missing own endpoint finite connect 100000us`.
L226–231: connect `op 0x400` zwrócił
`rax 35 carry 1 errno 35 result 0xffffffff guards 1 us 99814` oraz
`missing-name handshake 0xa5a5a5a5 timeout_remaining 0`.
To **EAGAIN po około 100 ms**, wyczerpany timeout i niezmieniony sentinel handshake;
nie ma tu operation result `0x80020023` — błąd jest w raw carry/errno.
Destroy client zwrócił 0; L242: `run.end s22_ipmi_err_name`.
Odpowiada próbie błędu nazwy E4 i części pytania M3 §9 o timeout/pozostały czas.

### 8. `s22_ipmi_err_kid` — stale getter: ENOENT, bez natychmiastowego reuse

[Wyciąg](../../tests/experiments/s22_ipmi_err_kid.app.expected).
Create dał KID **34260**, destroy `0x3` zwrócił 0 (L251–255).
L257–264: `controlled-error 1/1 stale owned KID 34260 (opaque)`, getter `0x467`
zwrócił `rax 2 carry 1 errno 2 result 0xffffffff guards 1`, czyli **ENOENT**,
a `stale getter userData 0xffffffffffffffff` pozostało sentinelem.
L282: `recreated client old 34260 new 42368; no inferred bit layout`.
Nowy client został poprawnie zniszczony; L292: `run.end s22_ipmi_err_kid`.
Zmierzono brak natychmiastowego ponownego użycia jednego KID po jednej alokacji;
nie wynika z tego algorytm generacji, układ bitów ani globalny zasięg KID.
To próba stale KID E4 i częściowa odpowiedź na lifetime z M3 §9.

### 9. `s22_ipmi_err_size` — outer size 23 zaakceptowany

[Wyciąg](../../tests/experiments/s22_ipmi_err_size.app.expected).
L211: `controlled-error 1/1 raw client create outer size 23, expected 24`.
L224–228: `op 0x2 ... size 23` zwrócił
`rax 0 carry 0 errno 0 result 0x2580 guards 1 us 35`: client KID **9600**.
L229: `INCOMPLETE wrong size unexpectedly accepted; abort remaining subcases`.
Destroy tego KID zwrócił 0 (L230–232), joins 0, podpróba `complete 0` (L237).
Nie ma `run.end`.

Zatem warunek ścisłej równości outer size do 24 **nie obowiązywał w tym przypadku**.
Nie dowodzi to ignorowania size dla wszystkich op/rozmiarów ani bezpiecznego
odczytu z realnie 23-bajtowej alokacji: pod spodem harness nadal miał cały blok
trzech wskaźników. Wynik aktualizuje hipotezę błędu rozmiaru E4; nie jest EINVAL.

## Rekordy 201 i granice obserwacji

| Kind widziany w capture | Sekwencja i zachowana treść | Co ustalono |
|---|---|---|
| `0x1` | `s22_ipmi_all`, L349: `201 kind 0x1 dispatchKid 9598 object 0x0` | connect do własnego server; następnie `4 → 212` z sukcesem |
| `0x8041` | `s22_ipmi_all`, L681: `201 kind 0x8041 dispatchKid 17789 object 0x0` | sync invoke kierowany do session; reply `232` działa |
| `0x3` | `s22_ipmi_all`, L427: `201 kind 0x3 dispatchKid 9598 object 0x0` | normalny disconnect; `222` odpowiada na client KID |
| `0xb0` | `s22_ipmi_wake`, L332: `201 kind 0xb0 dispatchKid -1 object 0x0` | po raw `202 {1,0,0}`; odbiornik może kontynuować |
| `0xa0` | `s22_ipmi_all`, L1271: `201 kind 0xa0 dispatchKid 34146 object 0x0` | po `520`; harness przerwał obsługę, semantyka pozostaje otwarta |

Nie zaobserwowano udanego async kind `0x43`. W zachowanych rekordach kind jest
czytany przy control+8, dispatchKid przy +12, a pole nazwane przez harness
`object` przy +16 wynosi 0. W payload disconnect/sync/`0xa0` pierwsze 8 B
odpowiada adresowi własnego session object przekazanemu wcześniej do op 4
(np. `s22_ipmi_all`, L351 i L395: `800e5a0000000000`). To ograniczony dowód
wiązania session, nie uprawnienie do dereferencji odebranego wskaźnika.

Loguje się **pojemności** okien control 256 B i payload 1024 B.
Zachowane końcówki A5 oraz `guards 1` pokazują stan buforów i canaries;
nie wyznaczają same w sobie rzeczywistej długości rekordu ani granicy zapisu.
Przeplot linii dwóch wątków nie ustanawia globalnej kolejności delivery.

## Odpowiedzi na S22 §8 i M3 §9

| Otwarte pytanie planu | Wynik tej rundy i pozostała niewiadoma |
|---|---|
| S22 §8 E1: eksporty, raw 622 i publiczny wrapper | Getter `467` raw/stub zgodny; `libSceIpmi`, publiczne konstruktory/destruktory, wymagalność cookie i reszta wrapperów niezmierzone. |
| S22 §8 E2: LNC, transport/server result, 12 B | Zmierzone: transport 0, operation result 0, server result 0, actual 12 i bajty. Znaczenie trzech słów odpowiedzi nadal otwarte. |
| S22 §8 E3: własny endpoint, pakowanie, session, async, handshake −7 | Create/connect/sync potwierdzone w jednym procesie. Dwa deskryptory 0/1/15/16/17 B mają pełny zachowany ślad; jeden deskryptor ma lukę capture. Async 241 EINVAL, handshake −7 nieuruchomiony. |
| S22 §8 E4: błędy, kolejki, flags, disconnect/recreate | Missing-name EAGAIN, stale ENOENT, outer size 23 przyjęty; normalny disconnect działa. Kolejki, session flags i pełny recreate endpointu nieuruchomione. |
| S22 §8 E5: dwa procesy, peer i izolacja | Nie wykonano. Peer PID/adres zmierzony tylko we własnym obrazie; obce KID, izolacja pointerów, exit/exec/fork pozostają otwarte. |
| M3 §9: pełny layout 201, binding 4/212, korelacja 232/242 i cookie/444 | Wąski binding connect/session i sync 232 potwierdzony; pełny layout, równoległe żądania, korelacja async i rola 444 nieustalone. |
| M3 §9: 0xa0, tryby 201, wake/stop 202 | 0xa0 wystąpił po 520; 202 wybudził aktywny 201 rekordem B0. Inne tryby, wake przed wait, wielokrotne wake, trwały stop nieustalone. |
| M3 §9: FIFO między typami i thread affinity reply | Jeden dispatcher/single-flight; nie zmierzono konkurujących żądań ani reply z innego wątku. |
| M3 §9: globalność KID, uprawnienia/peer metadata, nazwy/limity config | Własna rejestracja działa, KID nie powtórzył się w jednej próbie, metadata jest lokalne. Globalność, ownership, granice nazw/config nadal nieustalone. |
| M3 §9: retry po delivery, timeout invoke, czas pozostały | Finite missing connect wyczerpał timeout; normalne connect zostawiły czas, disconnect raportował 0. Brak prób retry/EINTR, deadline invoke i wyścigu delivery/timeout. |
| M3 §9: async consume/cancel i błędy kanałów | Tylko EINVAL pierwszego 241; consume/cancel oraz 242/243/444 niezmierzone. Błędy raw mają carry/errno i sentinel result32, nie domniemany operation error. |
| M3 §9: message truncate/empty, event consume/clear | Podpróby queue/flags nie ruszyły; EVF/sema zatrzymały się przed operacjami synchronizacji. Brak rozstrzygnięcia. |
| M3 §9: nazwy po exit i dziedziczenie fork | Nie wykonano etapu dwóch procesów ani kontrolowanego creator exit/fork. SIGSYS przy `_exit` nie zastępuje tych pomiarów. |

## Co musi zmienić kolejna runda

1. **Blok async 241:** skorygować hipotezę jego pól/warunków wywołania na podstawie
   zachowanego bloku 48 B i EINVAL. Najpierw uzyskać jeden poprawny invoke,
   z kontrolami context/result i canaries, dopiero potem 242/243/444 oraz macierz
   długości. Sam mode 1 i cookie `0x22550002` nie zapewniły sukcesu; ta runda
   nie wskazuje poprawnej wartości pozostałych pól.
2. **Named EVF/sema:** ustalić atrybuty/warunki publikacji dla open po nazwie;
   osobno EVF `0x21` i sema `0x1`. Nie wpisywać sema `0x21` jako faktu.
   Oddzielić test named open od pracy na zwróconym create handle, aby błąd open
   nie blokował poll/wait/clear/cancel/delete i właściwej próby sema overflow.
3. **Przerwane podpróby:** ponowić pozostałe siedem z `s22_sync_all`, samą
   niezrealizowaną część `s22_evf_sema`, overflow z `s22_sema_max` oraz
   `s22_ipmi_queue`, `s22_ipmi_flags`, `s22_ipmi_recreate`, `s22_ipmi_handshake`.
   Zachować osobne wyniki, aby pierwsza awaria nie ukrywała reszty.
   Próbę size 23 traktować jako accepted + skuteczny raw destroy, bez
   zakładania EINVAL ani destruktora C++ na błędzie create.
4. **Teardown i 0xa0:** przed kolejną próbą async ustalić obsługę rekordu po 520
   i warunek zwolnienia server przy niedomkniętym połączeniu. Zachować EBUSY,
   nie utożsamiać sukcesu terminateConnection z pełnym disconnect i nie
   zastępować procesu watchdog nieograniczonym join/retry.
5. **Kompletność dowodu i E5:** zebrać brakujący szczegółowy ślad sync dla jednego
   deskryptora 0/1/15/16 B i początek próby 17 B, zachowując klog oraz log hosta.
   Dopiero osobny etap dwóch procesów może rozstrzygnąć izolację wskaźników,
   peer ownership, nazwy po exit i cleanup; obecne wyniki nie zamrażają kontraktu.

## Podsumowanie

Pomiar potwierdził raw client/getter, LNC `0x30013` z 12 B i wynikami 0,
własne KID server/client/session, connect/sync i wybudzenie przez 202.
Zarejestrowano kinds `1/8041/3/b0/a0`, EINVAL dla naszego async 241,
EBUSY przy destroy-server bez ukończonego disconnect, EAGAIN po timeout
nieistniejącej nazwy, ENOENT dla stale KID oraz zaakceptowane outer size 23.
Named open zwrócił ESRCH dla EVF `attr 0x21` i sema `attr 0x1`;
nie ma wyniku sema overflow. Pięć `run.end` i cztery częściowe przebiegi
dostarczają ograniczonych faktów ABI; async, named open, przerwane podpróby,
luka sync i etap dwóch procesów pozostają do rozstrzygnięcia.
