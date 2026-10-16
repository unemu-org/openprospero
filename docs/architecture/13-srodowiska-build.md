# 13 — Środowiska, build i repozytorium

## Cel

Jeden build kernela i jeden obraz VM, uruchamiany tak samo na Macu (TCG), na Legionie (KVM) i w CI.
Bare metal (M8) używa tego samego kernela z innym zestawem sterowników, bez osobnej gałęzi.

## Decyzje

- **Build:** `make buildkernel KERNCONF=OPENPROSPERO` przez `tools/build/make.py` na Linuksie
  (Legion). Bez własnego systemu budowania.
- **Obraz:** QCOW2 tworzony w CI z czystego buildu, ze smoke testem po każdym buildzie.
- **CPU:** `-cpu EPYC-Rome` (Zen 2) na Macu i Legionie, żeby oba środowiska widziały ten sam CPUID.
  QEMU wypisze cechy, których TCG nie obsługuje; ta lista to metryka „luki instrukcji CPU”.
- **Role maszyn:**

  | Maszyna | Rola |
  |---|---|
  | MacBook Pro M5 Pro, QEMU TCG | Rozwój kernela, testy ABI i loadera (M0–M2), runtime GPU z oknem (M5) |
  | Legion (Ryzen 7 7840HS), Proxmox, KVM | Build, CI, integracja M3+, testy GPU bez ekranu |
  | PS4 11.00 | Referencja Orbis |
  | PS5 7.00 | Referencja Prospero |
  | PC AMD (M8) | Bare metal; CPU i GPU AMD obsługiwane przez drm-kmod |

- **Jedno repozytorium** z katalogiem `kernel/` (fork FreeBSD jako submoduł albo osobne repo, gdy
  rozmiar zacznie przeszkadzać).
- **Bare metal:** boot UEFI, ten sam kernel; runtime GPU z transportem lokalnym (rozdział 09).
  Instrukcje SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) są na AMD; na Intelu wymagałyby
  emulacji w handlerze `#UD`, poza zakresem referencyjnej konfiguracji.

## Układ repozytorium

```
openprospero/
├── kernel/                 fork FreeBSD stable/15 (sys/compat/{sce,orbis,prospero})
├── runtime/supervisor/     opsupervisor, profile usług, układ jaila
├── graphics/               opgpu, protocol/, transport/{vhost,local}/, agc/ (M7)
├── services/               otwarte usługi (M6)
├── contracts/              status kontraktów, orbdata.lock
├── tests/                  ATF/Kyua, programy testowe orbsdk, wyrocznie
├── tools/                  build, qemu, contracts, diagnostics
└── docs/                   architecture/, adr/
```

## Czego nie robimy

- Nie budujemy kernela w VM-ce TCG.
- Nie utrzymujemy osobnych obrazów dla Maca i Legiona.

## Niewiadome

- Build z Linuksa i boot w TCG: S08 (`op-5ry.12`).
- vhost-user na macOS: S09 (`op-5ry.13`).

## Źródła

- Plan techniczny v3, sekcja „Środowiska i sprzęt”.
