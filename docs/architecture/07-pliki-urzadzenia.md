# 07 — Pliki i urządzenia

## Cel

Proces Sony widzi drzewo plików konsoli (`/system`, `/system_ex`, `/app0`, `/data`, `/dev`, …) z
moduli dumpu i katalogów danych, a urządzenia Sony jako znakowe urządzenia devfs. Nie ma warstwy
tłumaczenia ścieżek w kernelu: drzewo buduje się z mechanizmów FreeBSD.

## Decyzje

- **Drzewo plików = jail + nullfs.** Nadzorca tworzy katalog root jaila i montuje w nim przez nullfs
  katalogi z dumpu (tylko do odczytu) i katalogi danych (zapis). Zero kodu kernela.
  Alternatywa `kern_alternate_path` (jak `/compat/linux`) zostaje odrzucona, jeśli nullfs wystarczy
  (S18 (`op-5ry.22`)).
- **Sandbox tytułu = ten jail, bez losowego słowa (decyzja właściciela 2026-10-20).** Izolację
  i własny widok plików tytułu (`/app0`, `/savedata0`, `/download0`, `/temp0`) daje jail z nullfs.
  Mechanizmu PS4 z losową ścieżką bibliotek `/<słowo>/common/lib` (602) nie odtwarzamy: służy tylko
  zaciemnieniu położenia bibliotek. Procesy Sony widzą 585 `is_in_sandbox` = 0, więc libkernel
  ładuje moduły z `/system/common/lib` (rozdział 04). Gdy jakaś biblioteka zmienia od 585 coś
  więcej niż ścieżkę, obsługujemy to wprost. Przegląd 29 modułów (`docs/research/m3-sandbox-consumers.md`):
  nic nie potrzebuje losowości; 585 = 0 jest bezpieczne. Moduły, które składają ścieżki z pustego
  słowa 602, oczekują w jailu `/common` (certyfikaty, czcionki, słowniki, pomocnicze SELF-y),
  zapisywalnego `/common_temp`, `/priv/home`, `/sqlite` i widoków `/system_data`; gniazdo DiscMap
  i ścieżki zwracane przez usługi muszą być z tym spójne. ContentSearch przy pustym słowie
  przechodzi w lokalny tryb odzyskiwania — decyzja przy usługach (rozdział 08).
- **Brak katalogu roboczego procesu** to semantyka konsoli (orbis-compat). Personality nie musi go
  usuwać; to zachowanie wynika z tego, jak init Sony uruchamia procesy. Mierzymy, zanim cokolwiek
  wymusimy.
- **Znane różnice `stat`:** na `/data` konsola zwraca `st_dev`, `st_ino` i `st_nlink` równe 0
  (orbsdk doc-5). Odtwarzamy to tylko, jeśli zależy od tego zachowanie kodu Sony.
- **Urządzenia Sony to `cdev` w `sys/compat/*`.** Każde urządzenie ma osobny plik, zmierzony zestaw
  ioctl i semantykę błędów. Pomiary ATL-88: 31 komend ioctl na PS4 11.00 i 34 na PS5 7.00, w grupach
  `'E'`, `'f'`, `'t'`, 0x80, 0x81, 0x8e, 0xa5 (wspólne) oraz `'H'`, 0xac, 0xae, 0xaf (tylko PS5).
  Mapowanie grup na urządzenia ustalają spiki S01 i S02. Znane z S01: `/dev/gc` (GPU, grupa 0x81,
  strona doorbell), `/dev/dce` (VideoOut, grupa 0x82), `/dev/dmem%d` (direct memory, ioctl 0xc0288001),
  `/dev/dipsw` (konfiguracja). Etap 1 ATL-88 nie przypisuje ioctl wołanych przez PLT, więc część
  komend znamy z odczytu bibliotek (READ).
- **Nieznane urządzenie lub ioctl** daje `ENODEV`/`ENOTTY` oraz wpis diagnostyczny z nazwą ścieżki,
  komendą i rozmiarem argumentu (rozdział 10). Nie ma generycznego stuba zwracającego 0.

## Elementy

| Element | Miejsce |
|---|---|
| Układ jaila i punkty montowania | `runtime/supervisor/layout.toml` |
| `cdev` urządzeń Sony (dmem, gc, VideoOut, …) | `sys/compat/orbis/dev/*` |
| Reguły devfs dla jaila | `runtime/supervisor/devfs.rules` |

## Interfejsy

- Procesy Sony: zwykłe `open`/`read`/`ioctl` na ścieżkach konsoli.
- Nadzorca: plik układu (ścieżka konsoli → katalog źródłowy, tryb).

## Czego nie robimy

- Nie piszemy systemu plików PFS ani nie montujemy obrazów PKG. Dane wchodzą jako rozpakowane katalogi.
- Nie tłumaczymy ścieżek w kernelu, dopóki nullfs wystarcza.
- Nie dodajemy urządzenia „na zapas”. Urządzenie powstaje, gdy proces Sony je otwiera i mamy pomiar.

## Niewiadome

- Drzewo plików konsoli i co wymaga zapisu: S18 (`op-5ry.22`).
- Urządzenia GPU i VideoOut: S01 (`op-5ry.5`).
- Urządzenie direct memory: S02 (`op-5ry.6`).

## Źródła

- `.research/kernel-interfaces-survey.md`, orbatlas ATL-88.
- orbis-compat README §2; orbsdk `.backlog/docs` doc-5.
