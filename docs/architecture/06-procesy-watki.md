# 06 — Procesy, wątki, sygnały, zdarzenia

## Cel

Procesy i wątki Sony to zwykłe `proc` i `thread` FreeBSD. Personality dokłada tylko to, czym
semantyka Sony się różni: numerację wywołań, atrybuty procesu, kolejki zdarzeń z filtrami Sony i
rozszerzenia pthreads, których oczekuje libkernel.

## Decyzje

- **Wątki to wątki jądra FreeBSD** (`thr_new`), bez własnego planisty. Priorytety i afinicja Sony
  mapują się na `rtprio`/`cpuset`, gdy semantyka się zgadza.
- **umtx:** surowy syscall 454 zwraca na konsoli `ENOSYS`, a libkernel używa innej ścieżki
  (orbsdk). Personality udostępnia to, czego używa libkernel, i nic więcej
  (S06 (`op-5ry.10`)).
- **Kolejki zdarzeń (equeue) to kqueue** (S03 (`op-5ry.7`), potwierdzone odczytem libkernel 11.00).
  `sceKernelCreateEqueue` = `kqueue` (362) + `namedobj_create` (557); uchwyt equeue to u64: fd kqueue
  w dolnych 32 bitach, id obiektu nazwanego w górnych. `DeleteEqueue` = 558 + `close`. Każde Add/Delete/
  Trigger to jedna zmiana przez `kevent` (363) z 32-bajtowym `kevent` FreeBSD 11 i wartościami `EV_*`
  FreeBSD; `WaitEqueue` liczy limit w mikrosekundach. **Bez 557/558 equeue nie działa**: libkernel
  zamyka kqueue, gdy `namedobj_create` zawiedzie.
- **Obiekty nazwane 557/558 (op-gf6.6, `docs/research/m3-namedobj.md`):** tylko dla procesów Sony,
  tabela na proces w `sce_namedobj.c`, zwalniana przy `exec` i `exit`. Id są w zakresie 1–0xffff
  i wracają do użytku od najmniejszego wolnego, bo libkernel pakuje id jako `id | 0x1010000` i przy
  usuwaniu odczytuje 16 bitów. Limit 1024 obiektów, nazwy do 255 bajtów i kody błędów to założenia;
  notatka opisuje eksperyment na konsoli, który je zmierzy.
- **Filtry Sony:** −11 user (FreeBSD), −7 timer (FreeBSD), −13 display (VideoOut; typ w bitach 63:48
  identu: 6 flip, 7 vblank), −14 graphics (`sceGnmAddEqEvent`; ident = id zdarzenia), −15 timer
  wysokiej rozdzielczości, −20 wyjątek GPU, −23 cpumode. Rejestracja idzie wyłącznie przez `kevent`
  z (filtr, ident), bez ioctl i bez fd urządzenia; sterowniki `gc` i `dce` zgłaszają zdarzenia przez
  `sce_event_post()`. −13, −14 i −15 kolidują z `EVFILT_EMPTY`, `EVFILT_JAIL` i `EVFILT_JAILDESC`
  FreeBSD 15, a −20 i −23 leżą poza tabelą filtrów.
- **Implementacja (bez zmian w drzewie FreeBSD; decyzja ADR-011 po utwardzeniu `op-5xv.6`):** adapter
  363 tłumaczy filtry Sony na jeden wolny slot (−12, `EVFILT_SENDFILE`, nieużywany w `stable/15`) i
  składa filtr w górny bajt identu: `ident ^ (t << 56)`, t = 12, 13, 14, 19, 22 dla −13, −14, −15,
  −20, −23. Filtr i ident wracają z `ext[]` przy odczycie. Złożenie jest różnowartościowe, bo adapter
  odrzuca `EINVAL` identy spoza dowodu (`docs/research/harden-personality.md`):
  - filtry podnoszone przez kernel wymagają górnego bajtu 0;
  - −15 (timer HR) wymaga identu będącego rozszerzonym ze znakiem int32.
  Wszystkie znane identy Sony mieszczą się w tych warunkach (id GNM, display `type << 48 | port << 40`,
  wyjątek GPU 0, timery int). Haka w `kern_event.c` nie robimy. Wracamy do niego tylko wtedy, gdy
  Prospero potrzebuje więcej filtrów albo FreeBSD zacznie używać `EVFILT_SENDFILE`.
- **Sygnały:** numeracja i układ `ucontext` jak FreeBSD amd64, dopóki pomiar nie pokaże różnicy.
  `mcontext_t` ma 800 B w 9, 11 i 15, ale wolne pola zmieniły znaczenie (11: `mc_flags`,
  `mc_xfpustate`; 15: `mc_tlsbase`); który układ wypełnia Sony, rozstrzyga eksperyment `s06_umtx_ctx`
  (S06).
  `sigprocmask` (340) jest w pierwszej dziesiątce wywołań.
- **TLS i `fsbase`:** `amd64_set_fsbase` przez `sysarch` (165), jak w FreeBSD. Potrzebny od
  pierwszego procesu Sony z TLS, bo TLS ustawia libkernel (rozdział 04, S04).
- **Logowanie z userspace:** syscall 601 (`mdbg_service`, `rdi = 7`) to kanał, którym procesy
  piszą do klogu; trafia do tracingu (rozdział 10).

## Elementy

| Element | Miejsce |
|---|---|
| `sce_event.c`: filtry kqueue Sony | `sys/compat/sce` |
| `sce_thread.c`: rozszerzenia wątków | `sys/compat/sce` |
| `sce_mdbg.c`: syscall 601 | `sys/compat/sce` |

## Interfejsy

- Do runtime GPU i VideoOut: wyzwalanie zdarzeń kqueue (EOP, flip) z kernela po komunikacie
  zakończenia (rozdział 09).
- Do nadzorcy: zwykłe `procctl`, `wait6`, kqueue `EVFILT_PROC`.

## Czego nie robimy

- Nie piszemy własnego planisty ani własnych prymitywów synchronizacji w kernelu.
- Nie emulujemy rdzeni zarezerwowanych dla systemu na konsoli; ewentualne ograniczenia CPU to
  `cpuset`.

## Niewiadome

- Equeue i filtry Sony: S03 (`op-5ry.7`).
- Syscalle wątków i umtx: S06 (`op-5ry.10`).

## Źródła

- orbsdk `abi/orbis_abi.h`; orbis-compat README §2 (pthreads Sony: atrybuty jako 8-bajtowe wskaźniki).
- ps4-abi-console-run `abi-core/runtime/ps4abi.c` (syscall 601).
- `.research/kernel-interfaces-survey.md` (częstość numerów).
