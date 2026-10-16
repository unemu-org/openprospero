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
  | `orbdata/measured/*.json` | `orbatlas/1` | Arności, szerokości, układy, syscalle osiągane przez eksporty |
  | `orbdata/names/*.yaml` | `orbatlas-names/1` | Nazwy i typy, z odnośnikiem do źródła każdego pola |
  | `orbabi/include/orbis` | C z `_Static_assert` | Nagłówki bibliotek |
  | `orbabi/include/orbis/availability.json` | JSON | Dostępność NID per firmware |
  | ATL-88 (w toku) | `orbatlas-kernel/1` | Numery syscalli, ioctl, ścieżki urządzeń, sysctl per platforma |

- **Rekord kontraktu** (`contracts/orbis/<obszar>.toml`):

  ```toml
  [[syscall]]
  nr = 591
  name = "dynlib_dlsym"            # konwencja, nie fakt
  fact = "orbdata@<commit>:measured/libkernel.json#functions.<NID>"
  class = "sony"                   # freebsd | adapter | sony
  status = "implemented"           # missing | partial | implemented
  test = "tests/abi/dynlib_dlsym"
  ```

  Fakt wskazuje eksport po NID, a nie po nazwie, bo NID jest kluczem w orbdata. Gdy żaden eksport
  nie osiąga wywołania (np. 596, 599 wołane z kodu startowego libkernel), fakt ma postać
  `read:<obraz>@<firmware>#<adres>`. To odpowiednik rodzaju źródła `reading` w orbatlas; docelowo
  takie fakty trafiają do orbdata przez ATL-88 (F2), a do tego czasu wymagają opisu w
  `docs/research/` i potwierdzenia eksperymentem na konsoli. Do repozytorium trafiają tylko opisy
  zachowania i układy struktur własnymi słowami z adresem jako odnośnikiem, nigdy bajty ani kod Sony
  (ADR-005). Pierwsze rekordy są
  w `contracts/orbis/syscalls.toml`, a commit orbdata w `contracts/orbdata.lock` (F3).

  `observed` i `verified` nie są polami: wynikają z rodzaju dowodu w orbdata (measured, hardware,
  names). `status` jest jedynym polem, które utrzymuje OpenProspero.
- **Generowane jest tylko to, co wynika z faktów:** tablica numerów w `syscalls.master`, nagłówki
  typów z asercjami, raport pokrycia. Implementacje pisze człowiek.
- **Jeden generator po stronie OpenProspero**, `tools/contracts`, który czyta orbdata przy podanym
  commicie i pliki `contracts/`. Nie dokładamy generatora `sys/compat` do OrbAtlas, dopóki nie
  potrzebuje go drugi konsument.
- **Ślady z OpenProspero do OrbAtlas** wymagają decyzji po stronie OrbAtlas o nowym rodzaju dowodu;
  dziś przyjmuje tylko klog z konsoli (`ingest-klog`).

## Interfejsy

- Wejście: orbdata przy commicie zapisanym w `contracts/orbdata.lock`.
- Wyjście: `sys/compat/*/syscalls.master` (fragmenty generowane), `*_types.h`, raport pokrycia.

## Czego nie robimy

- Nie przepisujemy definicji z orbdata ręcznie.
- Nie trzymamy statusu implementacji w OrbAtlas.
- Nie publikujemy własnego „schematu ABI” obok orbdata.

## Niewiadome

- Brak spika. Format `orbatlas-kernel/1` zależy od ATL-88 i jest pracą po stronie OrbAtlas.

## Źródła

- orbatlas `docs/architecture.md`, `.research/kernel-interfaces-plan.md`, decision-20.
- ps4-abi `docs/names-schema.md`, `docs/measured-schema.md`, decision-17.
