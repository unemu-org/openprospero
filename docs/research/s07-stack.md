# S07: eksperyment m2_s07_stack (układ stosu procesu na PS4)

Źródło: `tests/experiments/m2_s07_stack.c`. Notatka dotyczy pomiaru i sondy;
nie zmienia projektu stosu OpenProspero. `.expected` pozostaje pusty dla rev2.

## Pierwsze uruchomienie: PS4 11.00, SceSpZeroConf

Surowy zapis: `/tmp/m2_s07_stack.run1.txt` (lokalny materiał wejściowy).

- `getrlimit(194, RLIMIT_STACK=3)`: `rc=0`, CF=0, `cur=max=0x200000`,
  czyli **2 MiB**. Oba 64-bitowe pola zastąpiły wzorzec `a5`.
  To działający odczyt limitu w SceSpZeroConf, nie pomiar rozmiaru mapowania
  stosu ani dowód jego wzrostu. Sonda nie zmienia limitów.
- `getpid(20)`: `71`, CF=0.
- `sysctl(202, {CTL_KERN=1, KERN_PROC=14, KERN_PROC_VMMAP=32, 71})`:
  `rc=0`, CF=0, **11376 B**. Trzy zrzucone rekordy mają `kve_structsize=144`
  (`0x90`); `11376 / 144 = 79` oczekiwanych wpisów. Pierwszy zapis nie
  zawiera pozostałych 76 rekordów, więc nie potwierdza osobno ich rozmiarów.
- Wejściowy `rsp=0x7ed567f38` dotyczy **wątku payloadu, nie wątku głównego**.
  Zrzut wykonano już po utworzeniu ramki roboczej 64 KiB i wywołaniach runtime;
  sam `rsp` przechwycono przed prologiem C.

Poprzedni dekoder błędnie wiązał typ 9 ze współczesnym
`KVME_TYPE_GUARD` i odrzucał wpis z ochroną 7. Surowe dane pokazują, że PS4
używa typu 9 również dla dostępnej pamięci. Nie wolno przenosić tej semantyki
z FreeBSD 15. Poprzedni odczyt nie dowodzi rozmiaru stosu, guardu ani wzrostu.

## Wyprowadzenie układu FreeBSD 9

Dostępny lokalnie nagłówek:
`~/.cache/ps4-abi-freebsd-4e26149e5c0c/sys/sys/user.h`, przypięty do
FreeBSD `release/9.0.0`, commit `4e26149e5c0c0cd171a9ea428eafec0c80946c30`.
Nie pobierano źródeł z sieci. Porównano też lokalny `sys/sys/user.h` drzewa
`freebsd-src`, przypiętego przez `tools/pins` do stable/15
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`.

Z deklaracji FreeBSD 9, przy `int`/`uint32_t` = 4 B, `uint16_t` = 2 B,
`uint64_t` = 8 B i wyrównaniu 8 B, wynikają następujące offsety:

| Pole | Offset (dziesiętnie) | Bajty |
|---|---:|---:|
| `kve_structsize`, `kve_type` | 0, 4 | po 4 |
| `kve_start`, `kve_end` | 8, 16 | po 8 |
| `kve_offset`, `kve_vn_fileid` | 24, 32 | po 8 |
| `kve_vn_fsid` | 40 | 4 |
| `kve_flags` | 44 | 4 |
| `kve_resident`, `kve_private_resident` | 48, 52 | po 4 |
| `kve_protection`, `kve_ref_count`, `kve_shadow_count` | 56, 60, 64 | po 4 |
| `kve_vn_type` | 68 | 4 |
| `kve_vn_size` | 72 | 8 |
| `kve_vn_rdev` | 80 | 4 |
| `kve_vn_mode`, `kve_status` | 84, 86 | po 2 |
| `_kve_ispare[12]` | 88 | 48 |
| `kve_path[PATH_MAX]` (`PATH_MAX=1024`) | 136 | 1024 w pełnej strukturze |

Pełna struktura ma 1160 B. Komentarz nagłówka przy ścieżce mówi o skróceniu
przed copyout w sysctl: przechodzimy po **`kve_structsize`**, nie po `sizeof`.
Rekord 144 B zostawia tylko bajty 136–143 na ścieżkę i wyrównanie. We wszystkich
trzech zrzutach te osiem bajtów jest zerowe; to pasuje do pustej ścieżki z
wyrównaniem, ale nie dowodzi sposobu pakowania wszystkich rekordów PS4.
Rev2 nie czyta ani nie wymaga ścieżki. Stable/15 zachowuje te offsety pól
początkowych, ale część dawnego zapasu zajmują nowe 64-bitowe pola; nie
przenosimy ich interpretacji na PS4.

Kontrola wszystkich trzech rekordów z run1 (adresy, rozmiar mapowania,
ochrona i flagi w hex; typ i liczniki dziesiętnie):

| # | Start–end | Rozmiar | Typ | Ochrona | Flagi | Resident / private | Ref / shadow |
|---|---|---|---:|---:|---:|---|---|
| 0 | `4000–38000` | `34000` | 1 | 7 | 0 | 13 / 0 | 1 / 0 |
| 1 | `400000–474000` | `74000` | 9 | 7 | 7 | 28 / 32 | 2 / 1 |
| 2 | `474000–478000` | `4000` | 9 | 1 | 1 | 1 / 0 | 1 / 0 |

Przykładowo słowo `0000000700000000` z offsetu 40 we wpisie 1 rozdziela się
na `vn_fsid=0` i `flags=7`, a `0000000200000007` z offsetu 56 na
`protection=7` i `ref_count=2`. To nie są przesunięte pola ochrony.
Offsety drukowanych pól są zgodne z nagłówkiem i trzema surowymi rekordami;
`p=7` oznacza według FreeBSD RWX, `p=1` R. Interpretacja pól vnode, zapasu,
liczników i znaczenia PS4 typu 9 pozostaje niepotwierdzona na konsoli;
zera nie stanowią niezależnego dowodu ich semantyki.

FreeBSD 9 eksportuje tylko `COW=1`, `NEEDS_COPY=2`, `NOCOREDUMP=4`.
**Nie definiuje `GROWS_DOWN` ani `GROWS_UP`.** Stable/15 ma odpowiednio
`0x20` i `0x10`, ale brak potwierdzenia zgodności na PS4. Rev2 zachowuje pełne
flagi hex bez nadawania tym bitom nazw wzrostu. Brak bitu nie dowodzi braku
wzrostu; typ 9 ani `MAP_GUARD` nie identyfikują tu guardu.

## Rev2 i walidacja lokalna

Rev2 drukuje po jednej krótkiej linii dla **każdego** wpisu: indeks, start,
end, `size=end-start`, ochronę, typ i flagi. `RSP` oznacza wpis zawierający
zapisany wskaźnik stosu, `CODE` — adres `ps4abi_main`. Walidacja sprawdza całą
ramkę rekordów, zakresy, uporządkowanie i wyrównanie adresów; nie odrzuca
nieznanych typów, flag ani braku ścieżki. Brak RSP/CODE jest jawnie raportowany,
nie blokuje wydruku poprawnie obramowanej mapy.

Dodatkowy odczyt `sysctl(202, {CTL_KERN=1, KERN_USRSTACK=33})` pobiera 64-bitowy
szczyt stosu; numer OID pochodzi z lokalnego `sys/sys/sysctl.h` FreeBSD 9,
a jego obsługa na PS4 wymaga wyniku rev2. Najwyższy wpis RW kończący się nie
wyżej niż ten szczyt dostaje `MAIN?`, jeśli różni się od wpisu payloadu.
To **kandydat**, bez dowodu własności wątku. Błąd odczytu szczytu, niepoprawna
długość albo brak odrębnego wpisu są raportowane bez zgadywania adresu
USRSTACK. Nie rozpoznajemy wzrostu na podstawie niepotwierdzonych bitów.

Dla 79 wpisów sonda i markery runtime dają 90 linii. Limit to 96 wpisów
(107 linii z markerami); większa mapa daje jawne `SKIP`, bez filtrowania ani
wydruku niepełnej mapy. Bufor nadal ma 64 KiB. Nie ma celowego błędu,
zmiany mapowań ani dostępu do adresów odczytanych z mapy. Guard i wzrost
pozostają niezmierzone. Wartości OpenProspero (szczyt `0x7fffffffc000`,
rezerwacja 512 MiB, guard 4 KiB) nie są pomiarami PS4.

Lokalny skrypt odtworzył układ pól i `sizeof=1160`, porównał stałe dekodera
z wyprowadzonymi offsetami oraz odkodował wszystkie trzy surowe rekordy
z asercjami wartości powyżej. Budowa wyłącznie
`ps4-abi run m2_s07_stack --no-send`, w scratch poza repozytorium, LLVM 22.1.8,
runtime `ps4-abi-console-run` przy HEAD `e53bd78fc2b3da158ce8f0f10ce78dc014a50c9b`.
Bez sieci, kontaktu z konsolą, commitów, Sony binaries ani zmian architektury.
Rev2 nie uruchamiano na konsoli.

Wynik rev2: ELF **12992 B**, SHA-256
`96492727ae909a5b2f61e43d93ffa803db1461745279f3c91a9f868d23a8fc3e`.
Kontrola ELF potwierdziła brak relokacji i zapisywalnych sekcji; deasemblacja
potwierdziła `mov rsp,rdi; jmp stack_main` przed prologiem C.
Stamp `commit unknown` (scratch nie jest repozytorium). Artefakt:
`/var/folders/ld/sqcsw3vx3vq0b773c9nvvhvr0000gn/T/m2-s07-stack-rev2-ysyejjoz/runs/m2_s07_stack/m2_s07_stack.elf`.

## Wynik rev2 na PS4 11.00 (2026-10-19, SceSpZeroConf, MEASURED)

- `kern.usrstack` = 0x7eeffc000. Wpis #44 0x7eedfc000–0x7eeffc000: **2 MiB RW, jeden wpis, flagi 0**
  (bez oznaczenia wzrostu), dokładnie pod `usrstack` — najpewniej stos głównego wątku. Pod nim
  #43: **16 KiB bez praw** (strefa ochronna). Nad nim #45 0x7eeffc000–0x7ef000000: 16 KiB r-x
  (typ 5; shared page/sigcode).
- Stosy wątków (#7–#42): po 2 MiB RW (kilka 128 KiB i 64 KiB) i pod każdym 16 KiB bez praw.
- `RLIMIT_STACK` cur = max = 2 MiB.
- Wszystkie 81 granic są wielokrotnością 16 KiB.
- Wniosek: główny stos procesu na PS4 ma stały rozmiar 2 MiB, jest zmapowany w całości i ma 16 KiB
  strefę ochronną; nic nie wskazuje na wzrost na żądanie. To potwierdza projekt stałego stosu z
  `op-s98.14` (S = 2 MiB, strefa 16 KiB). Zastrzeżenie: proces systemowy, nie gra.
