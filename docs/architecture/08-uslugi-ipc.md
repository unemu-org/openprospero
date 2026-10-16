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
- **Secure processor:** usługi zależne od SAMU (klucze, savedata, licencje) dostają warstwę stubów
  „fake SBL” z jawną semantyką każdej operacji. Stub nie udaje sukcesu tam, gdzie oryginał zwróciłby
  błąd, a każde użycie trafia do tracingu.
- **Uprawnienia:** polityki Prospero zamiast „wszyscy mają root”. Identyfikatory procesu (authid,
  capabilities) mają pochodzić z authinfo, którego obecne dumpy nie zawierają
  (S16 (`op-5ry.20`)). Do tego czasu polityki to jawnie zapisane założenia.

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
