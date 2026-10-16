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
- **Kolejki zdarzeń (equeue) to kqueue.** Hipoteza robocza: `sceKernelCreateEqueue` i
  `sceKernelWaitEqueue` stoją na `kqueue`/`kevent` z dodatkowymi filtrami Sony (zdarzenia GPU, flip,
  zdarzenia użytkownika). `kevent` (363) jest jednym z najczęściej wołanych syscalli w pomiarach
  ATL-88. Filtry Sony implementujemy jako `EVFILT_*` personality na mechanizmie `knote` FreeBSD
  (S03 (`op-5ry.7`)).
- **Sygnały:** numeracja i układ `ucontext` jak FreeBSD amd64, dopóki pomiar nie pokaże różnicy.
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
