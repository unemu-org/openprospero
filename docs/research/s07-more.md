# S07: kolejne sondy konsoli (op-5ry.56)

Źródła są w `tests/experiments/m2_s07_*.c`, obok pustych `.expected`.
To przygotowanie pomiarów, **bez wyników z konsoli**. Payloady nie mają libc
ani zapisywalnych statyk; każda linia podaje surowe `rc`, `failed` (CF)
i w nawiasie zachowanie obecnego OpenProspero. Linie odczytu bufora powtarzają
`rc` i CF operacji, która go wypełniła. Wartości syntetyczne przy `SKIP` są
oznaczone wprost i nie są wynikiem syscalla.

## Kolejność dla osoby wykonującej pomiary

1. `m2_s07_file_offset`: tworzy własny plik przez `open(O_RDWR|O_CREAT|O_EXCL)`
   w `/data` (miejsce na dane), a gdy otwarcie zawiedzie, w `/user/temp`
   (alternatywny katalog tymczasowy). Nie nadpisuje istniejącego pliku.
   Zapisuje 32 KiB: blok 4 KiB o numerze `p` ma bajty `(17*p+i)&255`.
   Próbuje offsetów `0x1000` i kontrolnego `0x4000`, a potem `MAP_FIXED`
   z offsetem `0x1000` pod adresem wyrównanym do 16 KiB oraz pod adresem
   przesuniętym o `0x1000`, we własnej rezerwacji. Na końcu zamyka i usuwa
   utworzony plik; błędy zapisu też prowadzą do sprzątania. Przerwany proces
   może zostawić plik — `O_EXCL` celowo nie pozwala go nadpisać przy powtórce.
2. `m2_s07_mincore`: świeże anonimowe 32 KiB, dotknięte wyłącznie pierwsze
   4 KiB. Dla długości `0x8000`, `0x1000`, `0x4000` wypełnia od nowa
   64-bajtowy wektor przez `0xa5`, podaje długość zmienionego prefiksu,
   liczbę zmienionych bajtów oraz wszystkie 64 wartości, także sentinele.
3. `m2_s07_mprotect_part`: zapisuje i odczytuje znaczniki pod `+0` i `+0x3000`,
   następnie sprawdza możliwość zapisu przez `sysctl(hw.pagesize)` z buforem
   wyniku w badanym miejscu. Po `mprotect(+0x1000,0x1000,PROT_READ)` ponawia
   obie sondy, przywraca RW i powtarza kontrole.
4. `m2_s07_mprotect_top`: **ostatnia**, choć również nie planuje błędu procesu.
   `kern.proc.vmmap` wskazuje najwyższy koniec mapowania. Payload prosi
   `mmap` o własne 16 KiB powyżej niego, wyłącznie przez wskazówkę adresu.
   Drugi pełny odczyt mapy musi potwierdzić, że to ostatnie mapowanie,
   oraz zawierać stos, kod payloadu i bufor obrazu mapy. Dopiero wtedy
   `mprotect` zmienia R od `a+0x1000` do `0x800000004000`, czyli ponad
   górną granicę użytkownika nawet dla pełnego LA48. Adres nie zawija się;
   poszerzony początek trafia w początek własnej strony. Kontrole zapisu
   przez kernel wykonuje przed zmianą, po niej i po przywróceniu RW.

Wszystkie cztery sondy unikają celowego błędu w trybie użytkownika. `mincore`
i `msync` nie podają prawa zapisu, a `mprotect` nie ma trybu zapytania.
`sysctl` wykonuje sprawdzany przez kernel `copyout`: oczekiwane `EFAULT` nie
zabija gospodarza. Sonda zapisuje cztery bajty zamiast jednego, w całości
wewnątrz badanego fragmentu. Sukces kontroli RW przed i po zmianie jest
konieczny, aby wiązać `EFAULT` z ochroną. Nie instalujemy `sigaction(416)`:
nie potrzebujemy `si_addr`, a obsługa sygnału wymagałaby dodatkowo sprawdzonej
trampoliny i powrotu z sygnału w tym runtime.

Sonda górnej granicy wymaga niezmiennej mapy podczas krótkiego pomiaru;
pozostałe wątki gospodarza muszą być w spoczynku. Rozpoznaje wyłącznie wspólny
prefiks `kinfo_vmentry` FreeBSD 9/15 (`size`, `type`, `start`, `end`), sprawdza
rozmiary, kolejność i granice wpisów. Nieznany format, ucięty wynik, odmowa
`sysctl`, brak wolnej strony nad ostatnim wpisem lub relokacja w dół oznaczają
`SKIP`, bez niebezpiecznej zmiany ochrony stosu ani strony współdzielonej.
`SKIP` nie odpowiada na pytanie o przycinanie. Jeśli nad ostatnim wpisem nie
ma wolnego miejsca, potrzebny będzie gospodarz z innym układem mapowań.

## Jak odczytać odpowiedzi dla `sce_vm.c`

| Sonda | Odpowiedź i znaczenie |
|---|---|
| Plik, offset `0x1000` | `EINVAL` oznacza potrzebę odrzucania takich offsetów. Sukces, `low14=0`, bajty `00 01 02 03` wskazują zaokrąglenie pliku w dół. `low14=0x1000`, bajty `11 12 13 14` potwierdzają obecne `pageoff = pos & 0x3fff` i dodanie go do wyniku. `low14=0` z bajtami `11 12 13 14` wskazuje inną regułę, np. obsługę offsetu w ziarnie 4 KiB. Kontrola `0x4000` powinna dać `low14=0`, `44 45 46 47`. |
| `MAP_FIXED`, offset `0x1000` | Obecny adapter: wyrównany adres daje `EINVAL`, adres `base+0x1000` daje sukces i wzorzec bloku 1. Inny wynik wymaga zmiany reguły zgodności przesunięć adresu i pliku. |
| `mincore` | Prefiksy 2/1/1 dla 32/4/16 KiB wskazują wektor na strony 16 KiB; 8/1/4 — na strony 4 KiB. Pozostałe wartości i bity należy zachować, bez redukowania ich do samego „resident”. Jedno dotknięcie 4 KiB nie rozstrzyga samo OR/AND, jeśli sprzęt od razu uaktywnia całą stronę 16 KiB. Adaptera `mincore` jeszcze nie ma: numer 78 jest obecnie `UNIMPL`, więc OpenProspero zwróci `ENOSYS`, pozostawiając sentinel. |
| Fragment `mprotect` | Dwa `EFAULT` po zmianie, przy udanych kontrolach RW, potwierdzają poszerzenie ochrony do całej strony 16 KiB. Dwa sukcesy wskazują ochronę mniejszego fragmentu; wyniki mieszane wymagają osobnej reguły dla podstron. Błąd samego `mprotect` także jest wynikiem, nie dowodem zmiany ochrony. |
| Górna granica | `rc=0, CF=0` oraz utrata zapisu potwierdzają przycięcie zakresu przez `vm_map_protect`, jak obecnie w OpenProspero. `EINVAL, CF=1` i zachowane RW oznaczają potrzebę odrzucania zakresu przed wywołaniem FreeBSD. Sukces bez zmiany ochrony ani błąd ze zmianą ochrony nie potwierdzają żadnej z tych dwóch prostych reguł. |

Numer 78 sprawdzono w lokalnym `sys/kern/syscalls.master` z commita
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` wskazanego przez `tools/pins`.
Prefiks `vmmap` porównano także z lokalnym FreeBSD 9
`4e26149e5c0c0cd171a9ea428eafec0c80946c30`. To uzasadnia konstrukcję sondy,
ale nie zakłada zgodności konsoli. W tej gałęzi `open(5)`, `unlink(10)`
i `getpid(20)` też są `UNIMPL`; przewidywania dla pliku i górnej granicy
dotyczą adaptera VM po spełnieniu warunków przygotowania.

## Sprawdzenie budowy bez wysyłki

Wszystkie cztery źródła skopiowano do osobnego katalogu tymczasowego
`hardware/experiments`, z dowiązaniami `abi-core/runtime` i `pins.toml`
do `~/src/orbis-ports/ps4-abi-console-run`. `PS4ABI_RUNS` wskazuje podkatalog
scratch; każde wywołanie `ps4-abi run <nazwa> --no-send --root <scratch>`
zakończyło się sukcesem, z kontrolą braku relokacji i zapisywalnych sekcji.
Nie było żadnej wysyłki ani połączeń sieciowych; nie uruchamiano VM ani
`tools/check.sh`. Katalog scratch nie jest repozytorium, więc stamp to
`commit unknown`; do odtworzenia bajtów potrzebne są te same źródła,
runtime, LLVM 22.1.8 i ten stamp. Runtime pochodzi z czystego katalogu
`abi-core/runtime` przy HEAD `e53bd78fc2b3da158ce8f0f10ce78dc014a50c9b`
checkoutu ps4-abi-console-run. Binariów nie dodano do repozytorium.

| Eksperyment | Bajty ELF | SHA-256 |
|---|---:|---|
| `m2_s07_file_offset` | 12720 | `201b766d781b7efcff4133b9c947749a7f4a7fea6dbd6c1c662b9dafa156e39d` |
| `m2_s07_mincore` | 11592 | `c7c81daecdae02f505617d464f28a0f5bd10cfad007bc562c7314f9b8851767c` |
| `m2_s07_mprotect_part` | 11488 | `54b2a7e7ee234f26bd1b171bdc8a2c36977472204cad79bc035acd73438d4203` |
| `m2_s07_mprotect_top` | 12912 | `7967f6269514aaebd142cd75ef751f235d06fc55d42b60e53da6f18ca4daac48` |

Notatki beada zawierają też dalsze tematy (e–g: `munmap` ponad granicą,
`MAP_STACK`, `RLIMIT_STACK`); ten zestaw realizuje wskazany zakres a–d.

## Wynik na PS4 11.00 (2026-10-19, gospodarz SceSpZeroConf, MEASURED)

- **(a) offset pliku 0x1000 bez `MAP_FIXED`:** mapowanie się udaje, adres ma `low14 0x1000`, a pod nim
  leżą bajty pliku z offsetu 0x1000. Konsola przesuwa adres o `pos & 0x3fff`, tak jak `sce_vm.c`.
  Offset 0x4000: adres wyrównany, bajty z 0x4000. `MAP_FIXED` z offsetem 0x1000: adres z innym
  `low14` daje `EINVAL`, adres z `low14 0x1000` się udaje. Zgodne z OpenProspero.
- **(b) `mincore`:** jeden bajt wektora na stronę 16 KiB (len 0x8000: 2 bajty, 0x1000 i 0x4000: 1
  bajt). Strona z dotkniętą pierwszą podstroną 4 KiB: `0x1f`, niedotknięta: `0x00`. Ten pomiar nie
  rozstrzyga OR kontra „pierwsza podstrona” (dotknięta była pierwsza); do rozstrzygnięcia wariant z
  dotkniętą tylko podstroną +0x3000. OpenProspero: `mincore` dziś `missing` (ENOSYS).
- **(c) `mprotect(+0x1000, 0x1000, R)`:** zwraca 0 i odbiera zapis całej stronie 16 KiB (`+0x0` i
  `+0x3000` dają `EFAULT` w `copyout`). Zgodne z OpenProspero.
- **(d) `mprotect` poza końcem przestrzeni użytkownika** (koniec zakresu 0x800000004000): zwraca 0 i
  zmienia tylko własną stronę, czyli konsola **przycina** zakres, jak FreeBSD i OpenProspero po
  op-s98.14. Przy okazji: najwyższe mapowanie procesu na konsoli kończy się pod 0x880308000, dużo
  niżej niż u nas (stos pod 0x7fffffffc000); układ przestrzeni adresowej procesu Sony to osobne
  pytanie.
