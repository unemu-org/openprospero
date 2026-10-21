# 13 — Środowiska, build i repozytorium

## Cel

Jeden build kernela i jeden obraz VM, uruchamiany tak samo na Macu (TCG), na Legionie (KVM) i w CI.
Bare metal (M8) używa tego samego kernela z innym zestawem sterowników, bez osobnej gałęzi.

## Decyzje

- **Build:** `tools/build/build.sh`, czyli upstreamowy `tools/build/make.py` z
  `KERNCONF=OPENPROSPERO` i `KERNCONFDIR` wskazującym na `kernel/conf` w tym repozytorium. Działa
  na macOS i Linuksie, z toolchainem LLVM w tej samej wersji co kompilator bazy (`stable/15`:
  LLVM 21). Bez własnego systemu budowania. Na hostach innych niż FreeBSD buildworld potrzebuje
  `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP` (makefs, mkimg). macOS wymaga jednej łatki hosta
  (`tools/build/patches/macos-libsysdecode-mktables.patch`), trzymanej do czasu przyjęcia w
  upstreamie. Pełny build na Macu M5 Pro: około 20 minut (S08).
- **Przypięte źródła i odtwarzalność (op-bmr.40, `docs/research/m0-pin-sources.md`).** `tools/pins`
  przypina commit FreeBSD `stable/15`, wersję i commit QEMU oraz nazwane listy łatek. `build.sh`,
  `mkimage.sh` i `build-qemu-macos.sh` odmawiają innego commitu, drzewa z innymi zmianami niż łatki
  (porównanie treści, także plików nieśledzonych i ignorowanych) oraz modułu spoza
  `kernel/sys/modules/<nazwa>`; `OP_PIN_OVERRIDE=1` daje ostrzeżenie, a `check.sh` raportuje wtedy
  UNPINNED. Build idzie z `WITH_REPRODUCIBLE_BUILD` i `SOURCE_DATE_EPOCH` z czasu commitu przypięcia;
  nasze moduły mapują ścieżkę `kernel/sys` tą samą flagą co `kmod.mk`. Wynik (MEASURED): dwa czyste
  buildy kernela dają 2 592 identyczne pliki, także z innej ścieżki checkoutu i innego
  `MAKEOBJDIRPREFIX`. Obraz różni się tylko GUID-ami GPT, bo `mkimg` na macOS ignoruje `-t` dla
  UUID; system plików jest identyczny. Buildworld dwa razy nie był porównany (miejsce na dysku).
- **Obraz VM ładuje `orbis.ko` przy starcie** (`orbis_load="YES"` w `loader.conf`, op-s98.13), więc
  po `tools/qemu/run.sh` binarki Sony z `/root/orbis` działają bez `kldload`. Moduły DTrace
  (`systrace_orbis`, `sdt`) zostają ręczne (`kldload systrace_orbis sdt`), jak domyślnie w FreeBSD.
- **Jedna komenda:** `tools/check.sh [all|kernel]` robi kontrolę przypięcia, build, obraz,
  `smoke.py` i `tests/orbis/run.py`, podsumowanie na jeden ekran i kod wyjścia 0 tylko przy pełnym
  sukcesie. Testy i lista komend są pakowane przed jedynym buildem obrazu; smoke i Orbis bootują
  ten sam obraz. Pełna bramka jest obowiązkowa przed każdym merge; `check.sh orbis --only …`
  daje tylko wynik `PARTIAL` do pracy nad zmianą (rozdział 12). Czasy etapów: `timings.tsv`,
  profil kroków i checków: `profile.json`; pomiary w `docs/research/gate-speed.md`. Wyniki testów w gościu idą drugim portem szeregowym
  (COM2), do którego pisze tylko sesja `script(1)` z testami; konsola służy do wpisywania poleceń
  i wykrywania paniki. Każdy krok ma ramki z losowym znacznikiem sesji, a komunikaty kernela testy
  wycinają z `dmesg -a` między własnymi znacznikami (op-57b, `docs/research/console-results.md`). Blokada `obj/image.lock` chroni `check.sh` przed drugim
  `check.sh` (osobno uruchomione `run.sh`, `smoke.py`, `run.py` sprawdza tylko test procesu QEMU);
  krok, który zostawia procesy, to błąd. Ograniczenie: `SIGKILL` samego `check.sh` zostawia
  blokadę jako nieaktualną, a komunikat wskazuje grupę procesów do sprawdzenia.
- **Obraz:** QCOW2 z czystego buildu bez uprawnień roota (`installworld -DNO_ROOT`, makefs,
  mkimg; tak jak `release/tools/vmimage.subr`), tworzony w CI ze smoke testem `tools/qemu/smoke.py`
  po każdym buildzie. Boot do powłoki w TCG na Macu: około 15 s.
- **CPU:** przypięty model Zen 2 i przypięta wersja maszyny, ten sam ciąg na Macu i Legionie:
  `-cpu EPYC-Rome-v1` z jawnie wyłączonymi cechami, których TCG nie obsługuje, oraz
  `-machine pc-q35-<wersja>`. Sam alias `EPYC-Rome` nie gwarantuje tego samego CPUID: rozwiązuje się
  zależnie od wersji QEMU i typu maszyny, a TCG po cichu usuwa 11 cech (`fxsr-opt`, `misalignsse`,
  `osvw`, `topoext`, `perfctr-core`, `clzero`, `ibpb`, `amd-stibp`, `nrip-save`, `xsavec`,
  `xsaves`; S08, QEMU 11.1.2). Lista wyłączonych cech to metryka „luki instrukcji CPU”. Dokładny
  ciąg ustalamy po uruchomieniu na KVM (S08b (`op-5ry.23`)). Wyłączenie `misalignsse` w CPUID nie
  wyłącza trybu MM na KVM, bo procesor hosta nadal go honoruje; TCG nigdy go nie honoruje. `xsavec`,
  `xsaves` i `clzero` nie występują w modułach PS4 11.00 ani PS5 7.00, a kernel zapisuje kontekst
  przez `xsaveopt`, więc ich brak w TCG nie ma wpływu (S19).
- **QEMU:** na Linuksie stockowe; na macOS własny build (`--target-list=x86_64-softmmu
  --enable-vhost-user --disable-vhost-net --enable-slirp`) z łatką `tools/qemu/patches/`, potrzebny
  dopiero dla transportu GPU (M5). Boot i testy ABI działają na QEMU z Homebrew. Przepis buildu:
  `tools/qemu/build-qemu-macos.sh` (przypięta wersja, łatka z `tools/qemu/patches/`), a `run.sh` wybiera
  ten build przy `QEMU_VHOST=1`. Poprawka do upstreamu czeka gotowa w `tools/qemu/patches/upstream/`.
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

- Nie budujemy kernela w VM-ce TCG; build idzie natywnie na hoście (macOS albo Linux).
- Nie utrzymujemy osobnych obrazów dla Maca i Legiona.

## Niewiadome

- Build z Linuksa i boot w KVM, przypięcie modelu CPU: S08b (`op-5ry.23`). Build z macOS i boot w TCG: S08 (`op-5ry.12`), zamknięty.
- vhost-user na macOS: S09 (`op-5ry.13`), zamknięty; działa z własnym buildem QEMU i jedną łatką
  (rozdział 09, ADR-011).

## Źródła

- Plan techniczny v3, sekcja „Środowiska i sprzęt”.
