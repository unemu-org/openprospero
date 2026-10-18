# S16: authinfo w dumpach

Spike `op-5ry.20`. Data: 2026-10-17. Mac (M5 Pro). Gałąź `spike/s16` od `cc1d5ec`.
Store: `~/ps4-abi-store` (PS4 11.00, PS5 7.00, katalogi `callers`).

Oznaczenia:

- **MEASURED**: odczytane z plików w store tutaj (tylko liczby, przesunięcia i pola nagłówków);
- **READ**: przeczytane w deasemblacji `libkernel.sprx` 11.00 i kilku bibliotek systemowych, w
  `orbsdk/tools/orbis-elf.py` albo w opisach publicznych;
- **ASSUMED**: wniosek.

Adresy to adresy wirtualne modułów PS4 11.00. Nie ma tu bajtów Sony, tylko opis zachowania, numery
syscalli, przesunięcia pól i wartości authid. Deasemblację zrobiłem lokalnie (capstone 5.0.7) na
plikach w store.

## Sprzeczności z architekturą

Brak sprzeczności. Dwa uzupełnienia:

- Rozdział 08 mówi, że authid i capabilities „mają pochodzić z authinfo”. Nagłówek SELF daje
  jednak tylko authid (i typ programu). Capabilities i atrybuty nie leżą w żadnym jawnym polu
  pliku. Dostarcza je kernel Sony przez syscalle 587/607.
- ADR-000 (nie odszyfrowujemy SELF) wystarcza. Nagłówek SELF jest jawny, a authinfo można
  odczytać na konsoli syscallem. Żadna z dróg nie wymaga odszyfrowania.

## Wynik w skrócie

**authinfo jest dostępne tylko po zmianie narzędzia dumpującego.**

1. **Store nie ma dziś authinfo** (MEASURED):
   - wszystkie moduły firmware'u to zwykłe, odszyfrowane ELF-y: PS4 11.00 413/413, PS5 7.00
     537/537 (w tym 12 plików `.self`);
   - żaden nie ma nagłówka SELF ani bajtów za ostatnią strukturą ELF.
   - Nagłówki SELF są tylko w `callers` (3 gry), ale to fałszywe SELF-y ze zrzutu gier. Mają
     domyślny authid `0x3100000000000001`/`…02`, typ programu 1 („fake”) i pusty blok authinfo.
   - Jedyny oryginalny, zaszyfrowany SELF to `sce_sys/about/right.sprx` (authid
     `0x350000000001869f`). Jego nagłówek czyta się bez odszyfrowania.
2. **Nagłówek SELF daje authid, typ programu i wersje, ale nie capabilities** (READ, publiczne
   opisy i `orbis-elf.py`). Pełne authinfo (0x88 bajtów: authid, 4×caps, 4×attrs i reszta) kernel
   Sony zwraca syscallami **587 `get_authinfo(pid, buf)`** i **607 `get_self_auth_info`**.
   Narzędzie dumpujące na konsoli może je wołać dla każdego pliku albo procesu.
3. **Kod Sony odpytuje authinfo w 23 modułach PS4 i 36 PS5** (MEASURED: import NID).
   - Każda biblioteka ma wkompilowany ten sam zestaw około 36 małych predykatów.
   - W użyciu są głównie trzy: bity 62, 61 i 60 słowa `caps[0]`.
   - Drugi rodzaj predykatu porównuje authid z listą stałych authid procesów systemowych.
   - Libkernel przy starcie ustala na podstawie bitu 62 domyślny rozmiar stosu wątku.
4. **Rekomendacja: (c) oba.**
   - W store: obok ELF-a plik `.authinfo.json` z polami nagłówka SELF i z authinfo z syscalla 607.
   - W repo: deklaratywny plik polityki per binarka, sprawdzany testem względem store.

## 1. Co jest w store (MEASURED)

Narzędzie: `tools/diagnostics/self_probe.py` (nasz kod). Klasyfikuje plik jako ELF albo SELF.
Wypisuje `e_type`, typy nagłówków programu SCE, obecność magii SELF gdziekolwiek w pliku, bajty za
ostatnią strukturą ELF i, dla SELF, pola przed zaszyfrowaną treścią.

```
python3 -I tools/diagnostics/self_probe.py ~/ps4-abi-store > ~/src/orbkit-dev/obj/s16/store.tsv
```

| Zbiór | Pliki | Kontener | Nagłówek SELF | Bajty za ELF |
|---|---|---|---|---|
| PS4 11.00 firmware | 413 `.sprx` | ELF `0xfe18` | brak | 0 we wszystkich |
| PS5 7.00 firmware | 521 `.sprx`, 12 `.self`, 3 `.elf`, 1 `.prx` | ELF (`0xfe10` ×15, `0xfe18` ×522) | brak | 0 we wszystkich |
| PS4 `callers/npxs` | 63 | ELF | brak | 0 |
| PS4 `callers/cusa-03173`, `cusa-05952` | 9 + 9 | SELF PS4 (magia `4F 15 3D 1D`) | jest | — |
| PS5 `callers/ppsa-01341` | 4 | SELF w formacie PS4 (ta sama magia) | jest | — |

- 12 plików `.self` z PS5 7.00 to zwykłe ELF-y (`e_type` 0xFE10 dla procesów, np. `NKWebProcess`,
  `ScePlayReady2`). Rozszerzenie zostało, kontener zniknął przy dumpie.
- Magia SELF wewnątrz ELF-a (nie na początku) pojawia się w 4 programach PS4 `npxs` i w PS5
  `libSceSysBridge`. To stałe w kodzie, które sprawdzają magię cudzych plików, a nie osadzony
  nagłówek. Każdy z tych plików ma 0 bajtów poza strukturami ELF.
- Typy nagłówków programu w ELF-ach firmware'u:
  - PS4: `SCE_DYNLIBDATA`, `SCE_MODULE_PARAM` albo `SCE_PROCPARAM`, `SCE_RELRO`, `SCE_VERSION`;
  - PS5: `SCE_COMMENT`, `SCE_MODULE_PARAM` albo `SCE_PROCPARAM`, `SCE_VERSION`, `GNU_RELRO`.
  - Żaden nie niesie authid.

SELF-y w `callers` (pola nagłówka, MEASURED):

| Plik | key type | authid | typ programu | wersje app/fw | segmenty zaszyfrowane | blok authinfo w podpisie |
|---|---|---|---|---|---|---|
| `eboot.bin`, `sce_module/*.prx` (3 gry) | 0x101 | `0x3100000000000001` (eboot CUSA) albo `…0002` | 1 (fake) | 0 / 0 | nie | pusty (0x100 bajtów zer) |
| `sce_sys/about/right.sprx` (PS4) | 0x501 | `0x350000000001869f` | 5 (NPDRM dynlib) | 0x10000000000 / 0x10000000000 | tak | podpis (255 niezerowych bajtów) |

Wniosek (ASSUMED, z pól): SELF-y gier w `callers` wyprodukował dumper w stylu `make_fself`:
- domyślny authid i typ 1 to wartości domyślne OpenOrbis `make_fself.py`;
- wersje są zerowe;
- blok sterujący NPDRM ma typ 3;
- pole authinfo w podpisie jest puste.

Ich authid nie jest więc authid oryginału. `right.sprx` to oryginał, którego dumper nie ruszył. Na
nim widać, że nagłówek SELF z authid jest jawny, choć treść jest zaszyfrowana.

## 2. Gdzie leży authinfo i skąd je wziąć

### Kontener SELF, własnymi słowami (READ)

Źródła: psdevwiki „SELF File Format” i „Authentication ID”; orbsdk `tools/orbis-elf.py`
(`make_self`, BSD, nasz), który pisze fałszywe SELF-y przyjmowane przez konsolę; OpenOrbis
`scripts/make_fself.py` (GPL-3, tylko jako odnośnik, kodu nie kopiowałem).

- Nagłówek wspólny (0x20 bajtów):
  - magia;
  - wersja, tryb, endian, atrybuty;
  - typ klucza;
  - rozmiar nagłówka i metadanych;
  - rozmiar pliku;
  - liczba wpisów i flagi.
- Tablica wpisów, po 32 bajty. Każdy wpis opisuje jeden blok treści: segment albo jego tablicę
  bloków, z bitami „zaszyfrowany”, „skompresowany”, „podpisany”.
- Kopia nagłówka ELF i nagłówków programu, jawna.
- **Rozszerzone info SCE**, wyrównane do 16 (0x40 bajtów, jawne):
  - authid (program authority id, u64);
  - typ programu (u64): 1 fake, 4/5 NPDRM exec/dynlib, 8/9 system exec/dynlib, …;
  - wersja aplikacji;
  - wersja firmware'u;
  - 32-bajtowy skrót.
- Opcjonalny blok sterujący NPDRM: typ 3, z content id. Mają go programy NPDRM.
- Metadane z kluczami i podpisem, zaszyfrowane w oryginałach. W fałszywym SELF ostatnie 0x100
  bajtów metadanych może nieść authinfo (0x88 bajtów). Robi to `make_fself.py --auth-info`, a
  HEN korzysta z tego przy fałszywym podpisie.

### Pola authinfo, które mają znaczenie (READ)

Bufor 0x88 bajtów, który wypełnia syscall 587. Układ potwierdza deasemblacja predykatów w
libkernel (sekcja 3): każdy zeruje dokładnie 0x88 bajtów i czyta pola pod tymi przesunięciami.

| Przesunięcie | Pole | Kto czyta (READ) |
|---|---|---|
| 0x00 | authid (u64) | predykaty „czy proces to X”: porównanie z 21 stałymi `0x38000000xxxxxxxx` i dwa zakresy |
| 0x08 | caps[0] | bity 62, 61, 60 (`shr 0x3e/0x3d/0x3c`), bajty 0x16 bit 7 i 0x17 bity 5/6 |
| 0x10 | caps[1] | bit 57 (jeden predykat) |
| 0x18–0x27 | caps[2], caps[3] | brak odczytów w predykatach |
| 0x28 | attrs[0] | bajt 0x2a bity 6/7; w buforze z 607 bit 26 (`bextr 0x11a`) |
| 0x38 | attrs[2] | bajt 0x38 z 607 (jeden predykat) |
| 0x48–0x87 | reszta | brak odczytów |

Nazwy bitów (np. który bit to „system”, a który „debug”) podają opisy publiczne. Nie
weryfikowałem ich i nie są nam potrzebne do decyzji: kernel ma zwrócić te same bity co konsola.

### Skąd narzędzie dumpujące może je wziąć (READ, ASSUMED)

- **Nagłówek SELF na dysku konsoli** jest jawny (MEASURED na `right.sprx`). Daje authid, typ
  programu i wersje bez odszyfrowania. Capabilities i atrybutów w nim nie ma.
- **Syscall 607 `get_self_auth_info`**:
  - na podstawie publicznej listy syscalli przyjmuje ścieżkę SELF-a i bufor 0x88 (ASSUMED; w
    deasemblacji widać tylko, że drugi argument to bufor 0x88);
  - dumper, który i tak otwiera każdy plik, może go zawołać i zapisać wynik;
  - działa to w każdym procesie: libkernel eksportuje wrapper (`p2xgfB-30g8`).
- **Syscall 587 `get_authinfo(pid, buf)`** daje authinfo działającego procesu. Harness (S14)
  może go zawołać dla usług po starcie.
- Odczyt struktury `ucred` z kernela konsoli też by zadziałał, ale wymaga eksploita kernela. Nie
  proponuję tego.

## 3. Gdzie kod Sony pyta o swoją tożsamość (READ, MEASURED)

### Syscalle i sysctl w libkernel 11.00

| Eksport (NID) | Adres | Mechanizm | Co zwraca / sprawdza |
|---|---|---|---|
| `get_authinfo` (`igMefp4SAv0`) | 0x1c70 | syscall **587** `(rdi, rsi)` | authinfo procesu do bufora 0x88 |
| `get_self_auth_info` (`p2xgfB-30g8`) | 0x1e90 | syscall **607** `(rdi, rsi)` | authinfo pliku SELF (ASSUMED: ścieżka) |
| `sceKernelGetAppInfo` (`G-MYv5erXaU`) | 0x1e060 | `__sysctl` (202), MIB `{1, 14, 35, pid}`, 0x48 bajtów | appinfo procesu (`kern.proc.appinfo`) |
| `sceKernelGetProcessType` (`+g+UP8Pyfmo`) | 0x233e0 | syscall **610** `budget_get_ptype` | typ procesu w budżecie |
| `sceKernelIsDevKit` (`QNjGUdj1HPM`) | 0x1ba10 | `sysctlbyname("machdep.idps")`, 16 bajtów | kod produktu pod +4 == 0x8101 |
| `sceKernelIsDebuggerAttached` (`K0ZTCJ-wFrM`) | 0x22ce0 | syscall **601** `mdbg_service` | — |

Nazwy eksportów pochodzą z bazy NID orbsdk (`nids/libkernel.yaml`, ps4libdoc ∩ eksporty 11.00).
Numery i argumenty pochodzą z deasemblacji i z `ps4-abi-console-run/measured/libkernel.json`.

### Predykaty authinfo

- Libkernel 11.00 ma pod 0x1e400–0x1f800 blok 36 małych funkcji. Każda zeruje bufor 0x88, woła
  587 albo 607 z argumentem wywołującego i sprawdza jedno pole.
- Ten sam blok jest wkompilowany w biblioteki, które importują 587/607. Ma te same stałe w tej
  samej kolejności, np. w `libSceUserService`, `libSceSysmodule` i `libSceIpmi`.
- Rodzaje predykatów:
  - 21 porównań authid ze stałą, np. `0x3800000000000006`, `0x3800000000000010`,
    `0x380000000000003c`, `0x3800000010000009`;
  - dwa testy zakresu:
    - authid − `0x3800000010000004` ∈ {0, 13, 14};
    - klasa authid `& 0xff0f000000000000` ∈ {`0x3801…`, `0x3802…`};
  - 9 testów bitów `caps[0]`/`caps[1]`/`attrs[0]`;
  - 4 testy na buforze z 607.
- Faktycznie wywoływane (zliczone bezpośrednie wywołania, PS4 11.00):

| Moduł | Predykaty z wywołaniami (liczba miejsc) |
|---|---|
| `libkernel` | caps[0] bit 62 (2: start wątków ok. 0x33484 i 0x22b18), bit 61 (1) i bit 60 (1) w jednej funkcji wewnętrznej ok. 0x2a367 (cel nieustalony) |
| `libSceSysmodule` | bit 62 (11), bit 61 (1), bit 60 (1) |
| `libSceSystemService` | bit 62 (5), zakres authid `0x3800000010000004+{0,13,14}` (2) |
| `libSceVideoOut` | bit 62 (4), bit 60 (1) |
| `libSceHttp`, `libSceSsl` | bity 62, 61, 60 (po 2–3) |
| `libSceUserService`, `libSceSaveData` | bit 62 (2, 1) |
| `libSceIpmi` | zakres authid (2) |
| `libSceAudioIn`, `libSceCamera` | bity 62/61, 61/60 |

Najważniejsze zachowanie w libkernel: przy inicjalizacji wątków libkernel woła `getpid` (20),
potem predykat bitu 62. Gdy bit jest ustawiony, domyślny rozmiar stosu to 0x200000 (2 MiB), w
przeciwnym razie wartość z innej zmiennej (READ 0x3347d–0x334a1). Bez 587 (dziś `UNIMPL` w naszym
`syscalls.master`) predykat zwraca −1 i libkernel wybiera drugą gałąź.

Zasięg importów (MEASURED, NID w tablicy symboli):

| | PS4 11.00 | PS5 7.00 |
|---|---|---|
| 587 `get_authinfo` | 23 moduły | 36 modułów |
| 607 `get_self_auth_info` | 24 | 36 |
| `sceKernelGetAppInfo` | 29 | 63 |
| `sceKernelGetProcessType` | 5 | 5 |

PS5 nie ma `PT_SCE_DYNLIBDATA`, więc jego predykatów nie rozkładałem. Obecność tych samych NID
wskazuje ten sam mechanizm (ASSUMED).

### Co musi odpowiadać nasz kernel

1. Syscall 587 `get_authinfo(pid, struct authinfo *)`:
   - wypełnia 0x88 bajtów;
   - zwraca 0 albo błąd;
   - predykaty traktują błąd jako „nie wiem” (−1), nie jako fałsz.
2. Syscall 607 `get_self_auth_info(…, struct authinfo *)`: authinfo pliku.
3. Syscall 610 `budget_get_ptype(pid)`.
4. Sysctl `kern.proc.appinfo` (MIB 1.14.35.pid, 0x48 bajtów) i `machdep.idps` (16 bajtów).
5. Źródło wartości: authinfo przypięte do procesu przy exec, z polityki per binarka (sekcja 4).

## 4. Rekomendacja: (c) oba

**(a) W store, obok ELF-a: plik `<moduł>.authinfo.json`.** Store jest poza repo, więc bajty Sony
mogą tam leżeć. Proponowany format:

```json
{
  "schema": "ps4-abi-authinfo/1",
  "source_path": "/system/common/lib/libSceSysmodule.sprx",
  "firmware": "11.00",
  "elf_sha256": "…",
  "self_header": {
    "magic": "4f153d1d", "key_type": "0x…", "flags": "0x…",
    "header_size": 0, "meta_size": 0, "file_size": 0, "entries": 0,
    "authid": "0x38000000000000xx", "program_type": "0x9",
    "app_version": "0x…", "fw_version": "0x…", "digest": "…"
  },
  "authinfo": {
    "method": "syscall 607 on the console, path above",
    "authid": "0x…", "caps": ["0x…", "0x…", "0x…", "0x…"],
    "attrs": ["0x…", "0x…", "0x…", "0x…"], "rest_hex": "…"
  },
  "dumper": {"name": "…", "version": "…"}
}
```

- Opcjonalnie surowy nagłówek SELF (do końca bloku NPDRM) jako `<moduł>.selfhdr`, żeby wszystkie
  pola dało się kiedyś zinterpretować ponownie.
- `MANIFEST.tsv`: każdy nowy plik dostaje swój wiersz (path, sha256, bytes, from), jak dziś.
- Proponuję też kolumnę `kind` (`elf`, `authinfo`, `selfhdr`), żeby narzędzia nie zgadywały po
  rozszerzeniu.
- Dla procesów usług: drugi plik `<proces>.authinfo.runtime.json` z syscalla 587 (pid po starcie,
  harness S14). Authinfo procesu może się różnić od authinfo pliku.

**(b) W repo: deklaratywna polityka per binarka**, np. `runtime/policies/authinfo.toml`:

```toml
[[binary]]
path = "/system/common/lib/libSceSysmodule.sprx"   # albo proces: /system/vsh/SceShellCore.elf
authid = "0x38000000000000xx"
caps = ["0x…", "0x…", "0x…", "0x…"]
attrs = ["0x…", "0x…", "0x…", "0x…"]
source = "store:ps4/firmware/11.00/…/libSceSysmodule.authinfo.json"   # albo "assumed: <powód>"
```

- Liczby to fakty o konsoli, nie kod ani bajty Sony. Mogą wejść do repo tak jak numery syscalli.
- Wpis bez źródła w store ma `source = "assumed: …"`. To dokładnie „jawne założenie” z rozdziału 08.

**Dlaczego oba:** store trzyma pomiar, a repo trzyma decyzję. Test w repo sprawdza, że każdy wpis
`source = "store:…"` zgadza się z plikiem w store. Kernel czyta tylko politykę. Gdy dumpera nie
da się zmienić (np. dla PS5), (b) działa sam, z jawnymi założeniami.

**Wpływ na rozdział 08:** zdanie „Identyfikatory procesu (authid, capabilities) mają pochodzić z
authinfo, którego obecne dumpy nie zawierają” zamienić na:

> authinfo procesu pochodzi z pliku polityki w repo (authid, caps[4], attrs[4] per binarka).
> Wartości mierzymy na konsoli syscallem 607 przy dumpie (store: `<moduł>.authinfo.json`) albo 587
> dla działających usług. Bez pomiaru wpis jest jawnym założeniem. Kernel implementuje 587, 607,
> 610, `kern.proc.appinfo` i `machdep.idps` (S16).

**Wpływ na ADR-000:** decyzja się nie zmienia. Proponuję dopisać jedno zdanie:

> Nagłówki SELF (jawne) i wynik syscalli authinfo mogą być zapisywane w store obok ELF-ów. Do repo
> trafiają tylko wartości liczbowe w pliku polityki.

## Kroki na konsoli (nie Legion)

Do wykonania przez właściciela dumpera; tego spike'u nie dotyczą zmiany w store.

1. W dumperze PS4 dla każdego pliku: przeczytać nagłówek SELF do końca rozszerzonego info i
   zawołać 607 na ścieżce. Zapisać `.authinfo.json`.
2. Na PS4 sprawdzić, co dokładnie przyjmuje 607 (ścieżka czy deskryptor). Sprawdzić to na jednym
   pliku przed masowym dumpem.
3. Harness S14: dla każdej usługi po starcie zawołać 587 z jej pid.
4. To samo dla PS5 7.00, jeśli dumper PS5 pozwala na wywołanie syscalla.

## Pliki

- `tools/diagnostics/self_probe.py`: klasyfikacja ELF/SELF i pola nagłówka (tylko liczby).
- Wyniki: `~/src/orbkit-dev/obj/s16/store.tsv` (poza repo).
