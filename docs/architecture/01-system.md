# 01 — System i warstwy

## Cel

Jeden kernel FreeBSD, na którym obok siebie działają trzy rodzaje procesów: natywne procesy FreeBSD,
oryginalne procesy Orbis (PS4 11.00) i oryginalne procesy Prospero (PS5 7.00). Każdy proces ma swoje
ABI wybrane przy `exec` i nie wie o pozostałych. Pod kernelem jest QEMU albo fizyczny PC AMD i nic
powyżej kernela nie zależy od tego wyboru.

Docelowy obraz systemu po M8:

```
┌──────────────────────────────────────────────────────────────────────┐
│ Procesy Sony (bez zmian binarium)        │ Procesy FreeBSD            │
│  gry, shell, usługi systemowe            │  sh, narzędzia, opsupervisor│
│  libkernel, libc, biblioteki Sony         │  opgpu (runtime GPU)        │
├──────────────────────────────────────────┼────────────────────────────┤
│ Personality Orbis / Prospero              │ Natywne ABI FreeBSD        │
│  sysentvec, adaptery, dynlib, urządzenia  │                            │
├──────────────────────────────────────────┴────────────────────────────┤
│ Kernel OPENPROSPERO = FreeBSD stable/15 + sys/compat/{orbis,prospero} │
├──────────────────────────────────────────────────────────────────────┤
│ QEMU (TCG na Macu, KVM na Legionie)   albo   PC AMD (bare metal, M8)  │
└──────────────────────────────────────────────────────────────────────┘
```

## Decyzje

- **Procesy Sony są gośćmi w jailu.** Cały userspace Sony startuje w jednym jailu z własnym drzewem
  plików (rozdział 07). Natywne procesy FreeBSD działają poza nim i mogą go diagnozować.
- **Nie ma emulatora CPU.** Kod Sony wykonuje się natywnie na x86-64. W QEMU TCG wykonuje się w TCG,
  ale to wciąż ten sam kernel i te same ścieżki co na KVM i bare metal.
- **Dwa procesy własne w userspace, nie więcej:** nadzorca i runtime GPU. Dynlib, pamięć, urządzenia
  i tracing są w kernelu (rozdziały 04, 05, 07, 10).
- **Usługi Sony są oryginalne**, dopóki M6 nie zastąpi konkretnej usługi otwartą implementacją.

## Elementy

| Element | Gdzie | Odpowiedzialność |
|---|---|---|
| Personality | `kernel/sys/compat/{orbis,prospero}` | Tablice syscalli, adaptery, brand ELF, urządzenia Sony |
| Wspólny kod personality | `kernel/sys/compat/sce` | To, co obie personality mają identyczne (po zmierzeniu) |
| `opsupervisor` | `runtime/supervisor` | Jail, start init Sony, reaper, restart, zrzut stanu |
| `opgpu` | `graphics/` | Runtime GPU (rozdział 09) |
| `contracts/` | repo | Status implementacji kontraktów |

## Interfejsy

- Proces Sony ↔ kernel: wyłącznie syscalle personality i ioctl urządzeń Sony.
- Kernel ↔ `opgpu`: protokół urządzenia GPU (rozdział 09).
- Kernel ↔ `opsupervisor`: zwykłe ABI FreeBSD (jail, procctl, kqueue).
- System ↔ OrbAtlas: eksport śladów (rozdział 10) i import faktów (rozdział 11), oba offline.

## Czego nie robimy

- Nie przejmujemy PID 1 dla init Sony, dopóki sekwencja startowa nie jest stabilna (M4.4).
- Nie dodajemy demona-pośrednika do dynlib, pamięci ani urządzeń.
- Nie wprowadzamy własnej magistrali komunikatów między usługami. Usługi Sony używają swoich
  transportów (rozdział 08).

## Niewiadome

- Czy init Sony da się uruchomić bez PID 1: S15 (`op-5ry.19`).

## Źródła

- Plan techniczny v3, sekcje „Cel architektoniczny”, ADR-002, ADR-003.
