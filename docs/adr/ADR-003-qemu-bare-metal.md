# ADR-003 — QEMU jako platforma developerska, bare metal jako ograniczenie

Status: proponowane (propozycja gotowa do przyjęcia); doprecyzowanie po S09 przyjęte 2026-10-17

Data: 2026-10-17 (doprecyzowanie)

## Decyzja

QEMU służy do rozwoju i CI. Żaden komponent nie może zależeć od QEMU: własne urządzenia są
specyfikacjami virtio z backendem w osobnym procesie hosta (vhost-user). Bare metal realizujemy w M8
na jednej referencyjnej konfiguracji AMD.

## Doprecyzowanie po S09 (przyjęte 2026-10-17)

Na Linuksie używamy stockowego QEMU. Na macOS Homebrew nie ma vhost-user, więc transport GPU wymaga
własnego buildu QEMU z `--enable-vhost-user` i jedną 3-liniową łatką z rejestru ADR-011, dopóki nie
przyjmie jej upstream. To nie jest utrzymywany fork: żadna zmiana poza tą łatką, urządzenie to
stockowe `vhost-user-test-device-pci`.

## Poprawki

- 2026-10-18: bare metal to M8 (roadmapa v3; tekst planu miał M7 z wersji 2).

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [01 System i warstwy](../architecture/01-system.md), [13 Środowiska, build i repozytorium](../architecture/13-srodowiska-build.md) (bare metal w M8).
- Spike S09 (`op-5ry.13`): [s09-vhost-user-macos.md](../research/s09-vhost-user-macos.md).
- [ADR-011](ADR-011-haki-i-latki.md) (rejestr łatek).
