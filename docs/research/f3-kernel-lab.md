# F3: laboratorium kernela (pierwsza wersja, Mac)

Fundament `op-5ry.3`. Data: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD `stable/15` @
`03d26200a599`, gałąź `spike/f3` od `558a6b9`. Wszystko w sekcji „Wynik” jest zmierzone na Macu.
Części na Legionie (KVM, CI) nie były uruchamiane.

## Wynik w skrócie

- `tests/orbis/run.py` buduje pliki testowe i obraz, bootuje VM i sprawdza personality, eksperyment
  „hello” oraz DTrace. Wynik: **20/20 sprawdzeń**, kod wyjścia 0, **98 s** od zera do poweroff
  (TCG, build plików testowych i obrazu wliczony; kernel i world zbudowane wcześniej).
- **„hello” daje na konsoli VM linie w formacie klogu konsoli.** Klog wycięty z przechwytu VM,
  porównany po zdjęciu czasu odbioru, jest identyczny z oczekiwanym:

  ```
  22:18:03.885 <118>run.begin hello601
  22:18:03.887 <118>stamp    commit e53bd78   package none   title none
  22:18:03.887 <118>sce.hello mdbg_service op 7 reached the log
  22:18:03.887 <118>sce.hello nid sceKernelDebugOutText 9JYNqN6jAKI
  22:18:03.888 <118>run.end hello601
  ```
- **Payload jest bajt w bajt tym, co idzie na konsolę.** `tests/orbis/build.py` buduje go tak samo
  jak `ps4-abi run` w ps4-abi-console-run: te same CFLAGS, runtime, `payload.ld`, argumenty lld,
  sprawdzenia i przypięty LLVM 22.1.8. Dla `hello` przy `e53bd78-dirty` daje
  `sha256 2e3c316b2da3b4702c8277130f7f429f69ecf4ea5e7e03b9554950878b3f2da2`. Dokładnie tyle samo
  wypisał `./target/release/ps4-abi run hello --no-send`.
- **Zmiany w drzewie FreeBSD poza ADR-011: żadne.** `git -C freebsd-src status` pokazuje tylko
  dwie zarejestrowane łatki (`mktables`, `systrace.c`).

## Co powstało

### Kernel (`kernel/sys/compat`)

| Plik | Zawartość |
|---|---|
| `sce/sce.h` | `ET_SCE_*`, `PT_SCE_*`, stałe mdbg, `sce_exec_sysvec`, `sce_unsupported()` |
| `sce/imgact_sce.c` | **zaślepka** aktywatora (`EXEC_SET(sce)`), opisana niżej |
| `sce/sce_mdbg.c` | 601 `mdbg_service`, op 7; `sce_unsupported()` (log z limitem 10/s); SDT `sce:::mdbg-out-text` |
| `orbis/syscalls.master` | 1 `_exit`, 4 `write`, 73 `munmap`, 74 `mprotect` (NOPROTO), 477 `orbis_mmap`, 601 `orbis_mdbg_service` (STD), reszta 0–1023 UNIMPL |
| `orbis/orbis_sysvec.c` | `sysentvec` (kopia natywnego ELF64), `orbis_nosys`, `orbis_fetch_syscall_args`, SDT `orbis:::nosys`, ustawia `sce_exec_sysvec` |
| `orbis/orbis_misc.c` | adapter `mmap`, przejście 601 do `sce_mdbg_service()` |
| `orbis/orbis_*.{c,h}` | generowane (`tools/build/sysent.sh`) |
| `modules/orbis/Makefile` | jeden moduł `orbis.ko` z `compat/orbis` i `compat/sce` |

`orbis_test` (700) z S17 został usunięty. Jego rolę (argumenty, wynik, errno w DTrace) przejęły
prawdziwe syscalle: `munmap(len 0)` daje `EINVAL`, `mmap` z nieznanym bitem `prot` też `EINVAL`.

### Kontrakty (`contracts/`)

`contracts/orbdata.lock` (orbdata `e00305260c5f`) i `contracts/orbis/syscalls.toml`. Sześć rekordów
z `class`, `fact` i `status`. Fakty pochodzą z `orbdata/measured/libkernel.json`. W każdym przypadku
eksport libkernel wykonuje dokładnie ten jeden syscall, a orbdata podaje `corroborated_by`
i `freebsd_name`:

| nr | eksport (NID, adres) | kernel_arity | class | status |
|---|---|---|---|---|
| 1 | `_exit` (`6Z83sYWFlA8`, 0x28b0), `freebsd_name sys_exit` | 1 | freebsd | implemented |
| 4 | `_write` (`FxVZqBAA7ks`, 0x2910), potwierdzone przez `write` (`FN4gaPmuFV8`) | 3 | freebsd | implemented |
| 73 | `munmap` (`UqDGjXA5yUM`, 0x9f0) | 2 | freebsd | implemented |
| 74 | `mprotect` (`YQOfxL4QfeU`, 0xa10) | 3 | freebsd | implemented |
| 477 | `mmap` (`BPE9s9vQQXo`, 0x125a0); `sceKernelMmap` (`PGhQHd-dzv8`) też trafia w 477 | 6 | adapter | partial |
| 601 | `mdbg_service` (`LYbbZxXNAns`, 0x1dd0); `sceKernelDebugOutText` (`9JYNqN6jAKI`) woła go z `rdi = 7` | brak | sony | partial |

NID-y przeliczyłem algorytmem z rozdziału 04 i zgadzają się z orbdata. Rekordy wskazują fakt jako
`measured/libkernel.json#functions.<NID>`. Rozdział 11 w przykładzie używa
`#sceKernelDlsym`, ale NID jest kluczem w pliku.

### `imgact_sce` (zaślepka w miejscu z rozdziału 04)

- Rozpoznaje ELF64 x86-64 z `e_type` 0xFE00 albo 0xFE10 i nagłówkiem `PT_SCE_PROCPARAM`.
- Mapuje segmenty `PT_LOAD` pod ich `p_vaddr` i startuje w `e_entry` z `sce_exec_sysvec`.
- Odrzuca z `ENOEXEC` i jedną linią przez `uprintf` obraz wymagający relokacji (`p_vaddr == 0`,
  czyli PIE, jak prawdziwe eboot) oraz obraz z `e_entry` poza wszystkimi `PT_LOAD`. Te sprawdzenia
  dodałem po tym, jak exp-loader z wejściem 0 dostał SIGSEGV.
- **`sv_coredump` jest obsłużony.** `elf64_puthdr` czyta z brandinfo tylko `machine`. Aktywator
  ustawia więc `p_elf_brandinfo` na statyczny `Elf64_Brandinfo` (`EM_X86_64`), niewpisany do
  `elf_brand_list`. Natywny `elf64_coredump` działa: test `crash` (ud2) daje `crash.core`, a
  `readelf -h` pokazuje `Type: CORE`, `Machine: Advanced Micro Devices X86-64`.

### 601 `mdbg_service`

- Op 7: `copyinstr(rsi)` do 1024 bajtów; dłuższy tekst jest obcinany. Końcowy `\n` jest zdejmowany.
  Potem `printf("[%d %s] %s\n", pid, comm, text)`, czyli msgbuf i konsola, bez syslogd.
- Każdy inny op: `sce_unsupported` (`sce: pid N (comm): unsupported mdbg_service: op 3`) i `ENOSYS`.
- Że tekst jest w `rsi`, wiadomo z konsoli (ps4-abi-console-run `docs/console-experiments.md`,
  2026-09-26). Co konsola zwraca dla innych opów, nie jest zmierzone.

### `exp-loader` (F1, strona OpenProspero)

`tests/orbis/images/exp_loader.c` i `exp_payload.S` (payload osadzony przez `.incbin`). To ELF Sony
(0xFE10 + `PT_SCE_PROCPARAM`), statyczny, bez libkernel, używający tylko 477, 74, 73, 601 i 1:

1. Jeżeli payload jest ELF-em (ps4-abi wysyła na konsolę zlinkowany ELF, nie płaski obraz; jak pisze
   ps4-abi, „a flat image has never been shown to run”), segmenty `PT_LOAD` trafiają pod
   `base + p_vaddr`. Płaski obraz trafia pod `base`.
2. `mmap` RW, kopiowanie, potem jedno `mprotect` z sumą flag segmentów. Osobne `mprotect` na
   segment nie działało: tekst (R+X) i rodata (R) dzielą stronę 4 KiB, drugie wywołanie zabierało X
   i payload dostawał SIGBUS (FreeBSD zgłasza błąd ochrony jako SIGBUS).
3. Wywołanie wejścia jak funkcji C, potem `exit(0)`.

**Konwencja rejestrów BinLoadera: ZAŁOŻENIE.** Ani źródła, ani dokumentacja ps4-abi-console-run jej
nie opisują. Ich payloady nie czytają żadnego rejestru: `_start` wyrównuje stos, woła runtime
i robi `ret`. exp-loader woła wejście z `rdi = rsi = 0` i stosem wyrównanym do 16 w momencie
`call`. Payload, który czyta argument, zobaczy tu 0.

Własne linie exp-loadera idą przez 601 **bez** `<118>`, tak jak linie GoldHEN na konsoli, więc
wycięcie klogu je pomija.

### Format klogu i jak to sprawdziłem

Źródło: `ps4-abi-console-run/docs/hardware-schema.md` i `hardware/2026-09-25-hello-9/run.klog`.

- Linia klogu ma postać `HH:MM:SS.mmm ` (czas UTC odbioru po stronie hosta) + tekst payloadu bajt w
  bajt. Tekst zaczyna się od `<118>`, które **wpisuje sam payload**. Konsola nie dodaje żadnego
  prefiksu procesu: linie w `run.klog` zaczynają się od `<118>`.
- Wycięcie: linie od `run.begin <name>` do `run.end <name>`, które zawierają `<118>run.`,
  `<118>sce.` albo `<118>stamp `.

`tests/orbis/klog.py` robi to samo z przechwytu VM. Bierze linię od pierwszego `<118>`, czyli
zdejmuje prefiks `[pid comm] `, a `smoke.Console` stempluje linie czasem UTC odbioru. Sprawdzenie
polega na porównaniu wyniku z `tests/experiments/hello601.expected` (równe) i z prawdziwym zapisem
konsoli `hardware/2026-09-25-hello-9/run.klog` dla `hello`:

```
only on the console:
  <118>stamp    commit d7a7667-dirty   package none   title none
  <118>stamp    firmware 11.008.001 (0x11008001), rc 0
  <118>run.call swversion sceKernelGetSystemSwVersion
  <118>sce.swversion sceKernelGetSystemSwVersion rc 0x00000000, string 11.008.001
only in the VM:
  <118>stamp    commit e53bd78-dirty   package none   title none
```

Linie `run.begin hello` i `run.end hello` są identyczne. Różnice to commit (inna wersja runtime;
normalizacja z F1 ma maskować identyfikatory) i wszystko, co wymaga `dynlib_dlsym` (591), czyli
M2/M3. W VM 591 i 592 dają `ENOSYS` z linią w logu, a runtime ps4-abi pisze o tym notatki
(`<118>ps4-abi: … resolved in no module, last error 0x4e`), które wycięcie pomija, tak jak na
konsoli. `hello601` nie robi niczego, co wymaga dlsym. Jego jedyną spodziewaną różnicą względem
konsoli jest linia `stamp    firmware …`, której VM nie wypisze przed M3. Na konsoli tego nie
uruchamiałem (poza zakresem).

### DTrace (z runnera)

Działają `syscall:orbis::entry|return` z argumentami, wynikiem i errno
(`DT return orbis_mdbg_service = -1 errno 78`, `DT return orbis_mmap = -1 errno 22`,
`DT return munmap = -1 errno 22`, `DT return write = 16 errno 0`), `orbis:::nosys` (650 w tabeli,
5000 poza nią) oraz `sce:::mdbg-out-text` z tekstem każdej linii klogu. `tools/diagnostics/orbis-syscalls.d`
zna też tę ostatnią sondę.

### Testy (`tests/orbis`)

- `build.py`: obrazy testowe (`syscalls`, `crash`, `exp-loader-<payload>`) i payloady
  (`hello601` z `tests/experiments`, `hello` z ps4-abi-console-run); `payloads.json` z sha256
  i commitem.
- `run.py`: `build.py` + `mkimage.sh IMAGE_EXTRA=…` + boot + 20 sprawdzeń. Kod wyjścia ≠ 0 przy
  dowolnym FAIL. Zapisuje `console.log`, `checks.txt` i `runs/<data>-<nazwa>/run.klog`
  (+ `diff-vs-console.txt`). Opcje `--no-build` i `--no-image`; `ACCEL=kvm` na Legionie.
- `klog.py`: wycięcie klogu (też jako CLI: `klog.py <przechwyt> <nazwa>`).
- `tests/orbis/s17/` został usunięty, bo `run.py` pokrywa wszystkie jego sprawdzenia.

Błędy złapane po drodze: exp-loader bez `sce_crt.S` miał wejście 0 (SIGSEGV), a przy osobnym
`mprotect` na segment dostawał SIGBUS. Po obu poprawkach przebieg daje 20/20.

## Zależności od zewnętrznych repozytoriów

`tests/orbis/build.py` czyta ps4-abi-console-run (`PS4ABI_CONSOLE_RUN`, domyślnie
`~/src/orbis-ports/ps4-abi-console-run`): runtime payloadu, `payload.ld` i `hardware/experiments/hello.c`.
Używa też jego przypiętego LLVM z `~/.cache/ps4-abi-llvm/22.1.8/<host>` (`LLVM_BIN` nadpisuje).
`hello601.c` leży w tym repozytorium. Commit ps4-abi trafia do stempla payloadu, więc w oczekiwanym
wyniku jest `{commit}`.

## Konflikty z architekturą i zadaniem

1. **Rozdział 10, Decyzje („Klog Sony (syscall 601) trafia do `msgbuf` z prefiksem procesu, tak jak
   na konsoli”).** Zapisy konsoli tego nie potwierdzają: linie z portu 3232 nie mają prefiksu
   procesu, tylko tekst payloadu z jego własnym `<118>`. W OpenProspero prefiks `[pid comm] ` jest
   (przydatny, gdy pisze kilka procesów), a wycięcie klogu go zdejmuje. Proponowane zdanie: „601
   op 7 pisze do msgbuf i konsoli jako `[pid comm] <tekst>`; tekst jest bajt w bajt tekstem procesu.
   Na konsoli linia nie ma prefiksu, więc porównanie bierze linię od pierwszego `<118>`
   (`tests/orbis/klog.py`).”
2. **Rozdział 10, nazwy sond.** Generator nadaje handlerom STD nazwy z prefiksem `sys_`, a natywne
   `sys_mmap` już istnieje, więc wpisy personality nazywają się `orbis_mmap` i
   `orbis_mdbg_service`. Takie są też nazwy sond (`syscall:orbis:orbis_mmap:entry`) i nazwy
   w `ktrace`. Wpisy NOPROTO mają nazwy FreeBSD (`syscall:orbis:write:entry`). Ładniejsze nazwy
   wymagałyby zmiany generatora (`init_sysent.lua` ma na sztywno `^linux` i `^freebsd`), czyli haka
   z ADR-011. Na razie przyjąłem prefiks `orbis_`.
3. **F1 (`op-5ry.1`), „exp-loader (budowany orbsdk przez orbis-elf.py)”.** Na razie nie da się tego
   zrobić. `orbis-elf.py build` wymaga zlinkowanego obrazu orbsdk: dla PIE bez interpretera
   `expected exactly one PT_INTERP, found 0`, z interpreterem `no DT_PLTGOT`. Jego wynik ma importy
   i relokacje, czyli potrzebuje dynlib (M2, op-s98.1). exp-loader jest więc budowany metodą z S17
   (skrypt linkera z `PHDRS` + `e_type` ustawiony w Pythonie). Po M2 można przejść na `orbis-elf.py`.
4. **F1 i zadanie mówią o „płaskim payloadzie”.** ps4-abi wysyła na konsolę zlinkowany ELF, bo płaski
   obraz nigdy nie został pokazany jako działający. exp-loader obsługuje oba warianty, a test używa
   ELF-a, tego samego pliku, który idzie na konsolę.
5. **F3 (`op-5ry.3`), „Koniec, gdy … `dtrace -n 'systrace_orbis:::entry'`”.** Po S17 poprawna forma
   to `syscall:orbis::entry` (rozdział 10 już to ma, opis beada jeszcze nie).
6. **Rozdział 06, Elementy.** `sce_mdbg.c` jest tam, gdzie chce rozdział (`sys/compat/sce`). Zgodnie
   z rozdziałem 04 jest tam też `imgact_sce`. Oba są na razie wkompilowane w `orbis.ko`; osobny
   moduł `sce.ko` ma sens dopiero z drugą personality. To nowa decyzja do zapisania w rozdziale 02.
7. **Rozdział 03 („Typy jako kod generowany… `_Static_assert`”).** F3 nie dodaje typów; 477 i 601
   nie mają struktur. Bez konfliktu.
8. **Rozdział 11.** `contracts/` korzysta z kotwicy `#functions.<NID>`, a nie `#<nazwa>` z
   przykładu. `tools/contracts` (generator i raport pokrycia) jeszcze nie istnieje.
9. **ADR-011.** Brak nowych zmian w drzewie FreeBSD.

## Kroki na Legionie

```sh
# po S08b (op-5ry.23): drzewo, build.sh all, LLVM 22.1.8 dla payloadów
git clone <ps4-abi-console-run> ~/src/orbis-ports/ps4-abi-console-run   # runtime payloadu
(cd ~/src/orbis-ports/ps4-abi-console-run && scripts/fetch-llvm.sh)    # LLVM 22.1.8 linux-x64
./tools/build/build.sh kernel
ACCEL=kvm python3 tests/orbis/run.py          # 20 sprawdzeń, kod wyjścia 0
```

## Co jest zmierzone, a co założone

- Zmierzone (Mac, TCG): wszystkie 20 sprawdzeń, wyniki klogu, sha256 payloadu, czasy.
- Założone: konwencja rejestrów i ochrona pamięci BinLoadera; wartości zwracane przez konsolę dla
  nieznanych bitów `mmap` i opów 601; że `hello601` na konsoli da te same linie plus
  `stamp firmware` (nieuruchamiane na PS4).

## Czas

Około 2 godzin.
