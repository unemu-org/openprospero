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
- **Step 1 of the sandbox (op-gf6.24, owner decision 2026-10-21, `docs/research/m3-sony-jail.md`).**
  Every Sony process already runs in a jail: `imgact_sce` refuses to exec a Sony image in prison0
  (`EPERM`), and the VM image creates the jail `sony` at boot from `/etc/jail.conf`
  (`tools/build/jail.conf`, `rc.d/jail`); Sony images start with `jexec sony`. The jail is what
  limits the privileges of the root they run as (no hostname, routing, raw sockets, reserved ports,
  mounts, mlock, time, nested jails, vnet or SysV IPC; securelevel 3; only its own processes
  visible). **Step 1b (op-gf6.27)** gives it a distinct root: a read-write nullfs view of `/` at
  `/jails/sony`, with `mount.devfs` and ruleset 100. `mkimage.sh` installs
  `config/devfs.orbis.rules` as `/etc/devfs.rules` and loads the rules at boot. The rules copy
  FreeBSD's `devfsrules_jail` (4) baseline, then add only `dmem[0-2]` for Sony direct memory and
  its existing ioctl/mmap tests. The baseline is flattened because the default devfs include depth of 1 would
  silently skip the nested hide rule if ruleset 100 included ruleset 4 directly. Memory (`mem`,
  `kmem`), I/O ports (`io`), raw disks, partitions and GEOM aliases stay hidden; the host's `/dev` is a separate mount. Read-only open probes require `ENOENT` in
  Sony and successful opens natively, because securelevel 3 alone does not protect memory/disk
  reads. Tests also check every VM disk and the absence of another route through `/jails/sony/dev`.
  Host file contents remain shared and writable. Next steps: op-gf6.20 (the supervisor's full
  tree with `/system` read-only and the `/common`, `/common_temp`, `/priv/home`, `/sqlite`,
  `/system_data` views above, retaining filtered devfs) and op-gf6.25 (a title uid instead of root).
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
| Jail devfs rules (step 1b, op-gf6.27) | `config/devfs.orbis.rules` (installed as `/etc/devfs.rules`) |
| Jail steps 1/1b (op-gf6.24, op-gf6.27): parameters and mounts | `tools/build/jail.conf` (installed as `/etc/jail.conf`) |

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
