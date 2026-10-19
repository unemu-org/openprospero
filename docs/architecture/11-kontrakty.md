# 11 — Kontrakty i źródła danych

## Cel

Każdy kontrakt, który implementujemy (syscall, ioctl, struktura, zachowanie), ma jeden rekord w
`contracts/`. Rekord wskazuje fakt w orbdata i mówi, w jakim stanie jest implementacja. Fakty
mierzy i przechowuje OrbAtlas; OpenProspero ich nie kopiuje, tylko się do nich odwołuje.

## Decyzje

- **OrbAtlas podaje fakty, OpenProspero robi wybory** (ps4-abi decision-17, ADR-009).
- **Źródła faktów, które już istnieją:**

  | Źródło | Format | Co daje |
  |---|---|---|
  | `orbdata/measured/<platforma>/<biblioteka>/{core,structures,…}.json` | `orbatlas/2` | Arności, szerokości, układy (`structures`), syscalle osiągane przez eksporty (`core`) |
  | `orbdata/names/*.yaml` | `orbatlas-names/1` | Nazwy i typy, z odnośnikiem do źródła każdego pola |
  | `orbabi/include/orbis` | C z `_Static_assert` | Nagłówki bibliotek |
  | `orbabi/include/orbis/availability.json` | JSON | Dostępność NID per firmware |
  | `orbsdk/abi/orbis_abi.h`, tylko sekcje `[KERNEL]` (decyzja właściciela 2026-10-19) | C, stałe `enum` | Układy struktur kernela zmierzone na konsoli wzorem w buforze (kevent, timespec, stat); commit w `contracts/orbsdk.lock` |
  | `orbdata/measured/<platforma>/<biblioteka>/kernel.json` (ATL-88) | `orbatlas/2`, `kind=kernel` | Stuby syscalli (także nieeksportowane), ioctl, ścieżki urządzeń, sysctl per platforma |

- **Rekord kontraktu** (`contracts/orbis/<obszar>.toml`):

  ```toml
  [[syscall]]
  nr = 591
  name = "dynlib_dlsym"            # konwencja, nie fakt
  fact = "orbdata@<commit>:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1cb0]"
  class = "sony"                   # freebsd | adapter | sony
  status = "implemented"           # missing | partial | implemented
  test = "tests/abi/dynlib_dlsym"
  ```

  Fakt syscalla to stub z `kernel.json` wybrany po adresie albo eksport z `core.json` wybrany po NID
  (eksport musi osiągać dokładnie ten jeden numer). Od ATL-88 stuby nieeksportowane (np. 596, 599)
  też mają fakty w orbdata. Postać `read:<obraz>@<firmware>#<adres>` zostaje dla tego, czego orbdata
  nie mierzy (dziś: offsety pól `sce_module_info_ex`); taki fakt wymaga opisu w `docs/research/` i
  potwierdzenia eksperymentem na konsoli, a raport pokrycia liczy go osobno. Do repozytorium trafiają tylko opisy
  zachowania i układy struktur własnymi słowami z adresem jako odnośnikiem, nigdy bajty ani kod Sony
  (ADR-005). Pierwsze rekordy są
  w `contracts/orbis/syscalls.toml`, a commit orbdata w `contracts/orbdata.lock` (F3).

  `observed` i `verified` nie są polami: wynikają z rodzaju dowodu w orbdata (measured, hardware,
  names). `status` jest jedynym polem, które utrzymuje OpenProspero.
- **Generowane jest tylko to, co wynika z faktów i kontraktów:** cały `syscalls.master` personality
  (wpisy `freebsd` biorą prototyp i zdarzenie audytu z FreeBSD przy commicie z `tools/pins`; `adapter`
  i `sony` mają prototyp `proto` w kontrakcie; wpis na żywym numerze FreeBSD wymaga
  `overrides_freebsd` z powodem; reszta to `UNIMPL`), nagłówki `<nagłówek>_layout.h` z asercjami
  rozmiaru, wyrównania i offsetów (`contracts/orbis/types.toml`; definicje C pisze człowiek) i raport
  pokrycia. Implementacje pisze człowiek. `tools/contracts/contracts.py check` (krok `contracts` w
  `tools/check.sh`) odrzuca każdy dryf: fakt niezgodny z orbdata przy blokadzie, ręczną zmianę
  wygenerowanego pliku, wynik `sysent.sh` inny niż w repozytorium. orbdata jest czytane tylko przez
  git przy commicie z blokady, nigdy z kopii roboczej (`docs/research/m1-contracts.md`).
- **Fakty układów struktur (op-5xv.3, `docs/research/m1-struct-layouts.md`):** `contracts/orbis/types.toml`
  generuje asercje rozmiaru, wyrównania i offsetów dla typów personality i dla typów FreeBSD, które
  personality kopiuje do procesu Sony (`orbis_freebsd_layout.h`); każda asercja nazywa swój fakt.
  Fakt jest związany ze znaczeniem, nie tylko z wartością: stała orbsdk musi mieć prefiks struktury
  i nazwę pola, rekord dostępu z orbdata musi należeć do zadeklarowanej funkcji (nazwa z orbdata przy
  blokadzie) i mieć dostęp dokładnie pod offsetem pola i jego szerokości, a rekord zerujący (memset)
  dowodzi tylko dolnej granicy rozmiaru. orbsdk jest czytane, jak orbdata, tylko przez git przy
  commicie z blokady; sekcja dirent orbsdk nie jest pomiarem i jest odrzucana. Zły rozmiar kopii do
  procesu, którego asercje nie widzą, łapią sprawdzenia w gościu (363, 608).
- **Fakt o strukturze z `structures.json` jest dolnym ograniczeniem:** dowodzi zasięgu dostępów
  (rozmiar co najmniej tyle), a nie offsetów pól. Zapisy wołającego za końcem bufora nie są polem
  (metoda orbdata: „never a size”).
- **Jeden generator po stronie OpenProspero**, `tools/contracts`, który czyta orbdata przy podanym
  commicie i pliki `contracts/`. Nie dokładamy generatora `sys/compat` do OrbAtlas, dopóki nie
  potrzebuje go drugi konsument.
- **Ślady z OpenProspero do OrbAtlas** wymagają decyzji po stronie OrbAtlas o nowym rodzaju dowodu;
  dziś przyjmuje tylko klog z konsoli (`ingest-klog`).

## Interfejsy

- Wejście: orbdata przy commicie zapisanym w `contracts/orbdata.lock`.
- Wyjście: `sys/compat/*/syscalls.master` (generowany w całości), `*_layout.h`, raport pokrycia (bez commitu).

## Czego nie robimy

- Nie przepisujemy definicji z orbdata ręcznie.
- Nie trzymamy statusu implementacji w OrbAtlas.
- Nie publikujemy własnego „schematu ABI” obok orbdata.

## Niewiadome

- Dokładny rozmiar `sce_module_info_ex` (0x1a8 ASSUMED, dolne ograniczenie MEASURED): eksperyment na konsoli w `op-5xv.3`.
- Postać wpisu `COMPATn` w tablicy personality: `op-5xv.2` (generator dziś go odmawia).

## Źródła

- orbatlas `docs/architecture.md`, `.research/kernel-interfaces-plan.md`, decision-20.
- ps4-abi `docs/names-schema.md`, `docs/measured-schema.md`, decision-17.
