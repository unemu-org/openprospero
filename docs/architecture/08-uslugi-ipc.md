# 08 — Init, usługi i IPC

## Cel

Oryginalny init Sony startuje w jailu pod jednym procesem nadzorczym i uruchamia oryginalne usługi.
Usługi komunikują się swoimi transportami, które kernel obsługuje natywnie. Otwarte implementacje
(M6) zastępują usługi jedna po drugiej bez zmiany reszty systemu.

## Decyzje

- **Jeden nadzorca, `opsupervisor`.** Tworzy jail i drzewo plików, staje się subreaperem
  (`procctl(PROC_REAP_ACQUIRE)`), uruchamia init Sony, zbiera kody wyjścia i umie zatrzymać oraz
  zrestartować całe drzewo. Nie jest PID 1.
- **Wybór implementacji usługi to plik profilu**, czytany przez nadzorcę: dla każdej usługi
  „oryginał” albo „otwarta”. Silnie sprzężone usługi wymieniamy grupą. Nie ma rejestru usług w
  kernelu ani własnej magistrali.
- **IPC Sony na mechanizmach FreeBSD.** Najpierw mierzymy transporty: gniazda Unix, pamięć
  współdzielona, nazwane semafory i event flagi, urządzenia znakowe, mechanizmy własne Sony
  (S15 (`op-5ry.19`)). Każdy transport, który jest mechanizmem FreeBSD, działa bez
  zmian; własne mechanizmy Sony dostają implementację w `sys/compat/sce`.
- **IPMI to własny transport Sony przez syscall 622 (S22 (`op-5ry.57`), `docs/research/s22-ipmi.md`).**
  Jeden syscall `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)` z około 50 operacjami:
  serwery, klienci i sesje jako obiekty kernela z 32-bitowym KID, nazwane endpointy, connect,
  invoke sync i async z kopiowaniem buforów między procesami, kolejki wiadomości, flagi sesji,
  timeouty z `EINTR`. Implementacja w `sys/compat/sce` na kolejkach i blokadach FreeBSD, bez
  rejestru usług poza tym, czego wymaga sam 622. Endpointy wystawiają oryginalne procesy: m.in.
  `SceLncService`, `SceUserService`, `SceAppContent`, `SceSaveData`, `SceShellCoreUtil` —
  SceShellCore; `SceSysCoreApp`, `SceMbusIpc` — SceSysCore.
  Zmierzone na PS4 11.00 w procesie gry (`docs/research/s22-console-results.md`, op-5ry.58):
  `SceLncService` odpowiada na `0x30013` 12 bajtami; własny serwer w tytule przechodzi pełny cykl
  create → connect (rekord 201 `0x1`, sesja 4, odpowiedź 212) → sync invoke (`0x8041`, odpowiedź 232)
  → disconnect (`0x3`, 222); 202 budzi dispatcher (`0xb0`); usunięcie serwera z żywym połączeniem
  daje `EBUSY`, połączenie z nieistniejącą nazwą `EAGAIN` po limicie, nieaktualny KID `ENOENT`.
  Async 241 i nazwane otwieranie flag/semaforów wymagają następnej rundy pomiarów.
  **Stan (krok 1, op-gf6.16, `docs/research/m3-ipmi-step1.md`):** `sce_ipmi.c` obsługuje serwer
  i klienta (tworzenie, usuwanie), connect z odbiorem 201, sesją 4 i odpowiedzią 212, sync invoke 320
  z doręczeniem 201 i odpowiedzią 232, disconnect 310/222 i budzenie 202 (`0xb0`). Przestrzeń nazw
  jest na drzewo jaili (OSD jaila), dane idą copyin → bufor kernela → copyout, jedna blokada domeny
  z CV. Reguły tymczasowe, niezmierzone na konsoli: żądanie większe niż bufor odbiorczy serwera
  odpada przed kolejką; jedno wywołanie sync na połączenie; po `EINTR` w doręczonym 320 ponowienie
  czeka na spóźnioną odpowiedź (serwer wykonuje wywołanie raz); zakończona odpowiedź należy do
  klienta i zamknięcie jej nie zmienia. Pozostałe operacje zwracają `ENOSYS`. Testy: host
  (`tests/orbis/test_ipmi.py`) i dwa procesy Orbis w VM (`tests/orbis/test_ipmi_guest.py`).
- **Najpierw oryginalne usługi (właściciel, 2026-10-20).** Tytuł dostaje usługi od oryginalnego
  SceSysCore i SceShellCore, nie od zamienników, choć start całego łańcucha jest droższy
  (budżety, authinfo, `/user/data`, urządzenia `mbus`, `sbl_srv`, `authmgr`; S22 §6). Otwarte
  implementacje pozostają celem M6, jak w „Cel” wyżej; tymczasowy zamiennik tylko za zgodą
  właściciela.
- **Start SceSysCore → SceShellCore (S23 (`op-5ry.59`), `docs/research/s23-syscore-boot.md`).**
  SysCore 11.00 w statycznie sprawdzonej ścieżce nie wymaga PID 1 (brak testu `getpid()==1`,
  brak `getppid`, `wait4(-1)` działa dla zwykłego procesu), więc roboczo startuje jako dziecko
  `opsupervisor`. Przed nim musi istnieć stan bootu, który na konsoli tworzy wcześniejszy init:
  flaga `SceBootStatusFlags`, budżety, `/user/data`, authinfo i typ procesu; SysCore uruchamia
  ShellCore przez rfork+exec i czeka kqueue. Pomocnicze procesy (audiod, compositor, proxy
  wideo, decid) da się pominąć dopiero na działającej bazie, po jednym. Plan dziewięciu kroków
  i obserwacje do potwierdzenia na konsoli są w notatce; werdykt o PID 1 pozostaje do pomiaru.
- **Secure processor:** usługi zależne od SAMU (klucze, savedata, licencje) dostają warstwę stubów
  „fake SBL” z jawną semantyką każdej operacji. Stub nie udaje sukcesu tam, gdzie oryginał zwróciłby
  błąd, a każde użycie trafia do tracingu.
- **Uprawnienia:** polityki Sony zamiast „wszyscy mają root”. Tożsamość procesu to authinfo:
  0x88 bajtów, authid pod +0, `caps[0..3]` pod +0x08, `attrs[0..3]` pod +0x28 (S16 (`op-5ry.20`)).
  - **Źródło w repozytorium:** deklaratywny plik `runtime/policies/authinfo.toml` z wpisem na binarium
    (authid, caps, attrs, źródło `store:…` albo `assumed:…`). Kernel ustawia authinfo procesu przy
    `exec` wyłącznie z tego pliku; test porównuje plik ze store.
  - **Skąd wartości:** nagłówek SELF na dysku konsoli daje tylko authid i typ programu (jawny tekst,
    bez odszyfrowywania); pełne authinfo daje dopiero kernel konsoli przez syscall 607
    (`get_self_auth_info`, przy dumpie) albo 587 (`get_authinfo`, dla działającej usługi). Obecny store
    nie ma żadnego z nich, więc do zmiany narzędzia do dumpów wpisy są jawnymi założeniami.
  - **Stan (op-gf6.5, `docs/research/m3-authinfo.md`):** kernel nie czyta TOML: `tools/contracts`
    kompiluje plik do `sce_authinfo_policy.h`, a `contracts.py check` pilnuje zgodności, także
    z rekordami konsoli (`fixture:`). Binarium rozpoznaje ścieżka vnode względem katalogu głównego
    jaila (przejście po vnode do `pr_root`), więc polityka jest tak wiarygodna jak `/system` tylko
    do odczytu, którego pilnuje nadzorca (`op-gf6.20`). Nieznane binarium dostaje zmierzony profil
    tytułu (authid 0, `caps[0]` bit 61, typ 0); procesy systemowe mają jawne założenia. 587 i 610
    mają konwencje pid konsoli (587: 0 = ja, −1 = `ESRCH`; 610: −1 = ja, 0 = `ENOSYS`); 607 zostaje
    `ENOSYS` do ustalenia ABI; tytuł czytający `machdep.idps` dostaje SIGSYS jak na konsoli.
  - **Co kernel musi odpowiadać:** 587, 607, 610 (`sceKernelGetProcessType`), sysctl
    `kern.proc.appinfo` (MIB {1,14,35,pid}, 0x48 B) i `machdep.idps`. Biblioteki sprawdzają głównie
    bity 62, 61 i 60 w `caps[0]` oraz zakres authid; np. libkernel przy bicie 62 daje wątkom domyślny
    stos 2 MiB.

## Elementy

| Element | Miejsce |
|---|---|
| `opsupervisor` | `runtime/supervisor` |
| Profil usług | `runtime/supervisor/profiles/*.toml` |
| Mechanizmy IPC własne Sony | `sys/compat/sce/ipc_*` |
| Fake SBL | `sys/compat/prospero/sbl` albo usługa userspace (decyzja po S15) |
| Otwarte usługi (M6) | `services/<nazwa>` |

## Interfejsy

- Nadzorca ↔ system: jail, nullfs, procctl, kqueue.
- Usługa otwarta ↔ klienci: dokładnie ten protokół, którego używa oryginał, potwierdzony testem
  różnicowym względem konsoli.

## Czego nie robimy

- Nie przejmujemy PID 1, dopóki sekwencja startowa nie jest stabilna.
- Nie normalizujemy różnych transportów do jednego protokołu. Warstwa diagnostyczna normalizuje
  tylko zdarzenia w tracingu.
- Nie implementujemy usługi na podstawie samych nazw funkcji.

## Niewiadome

- Transporty IPC i kolejność startu usług: S15 (`op-5ry.19`).
- authinfo: S16 (`op-5ry.20`).
- Harness PS5 do obserwacji usług: S14 (`op-5ry.18`).

## Źródła

- Plan techniczny v3, M4.3–M4.7, M6.
