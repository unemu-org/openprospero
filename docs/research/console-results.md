# Wyniki testów Orbis poza konsolą (op-57b)

Aktualizacja op-zt3: polecenia wraz z ramkami są teraz pakowane do obrazu i wykonywane przez
krótkie `f3 <nr>` w tej samej powłoce. Nonce jest podstawiany raz przy starcie sesji; ramki,
wycinki dmesg i wykrywanie paniki pozostają takie jak opisano poniżej.
[Pomiary i wybór testów](gate-speed.md).

## Problem

`tests/orbis/run.py` uruchamia programy testowe w maszynie QEMU i do tej pory czytał ich wyniki
z konsoli szeregowej (COM1). Na tę samą konsolę piszą jądro (`printf`, `log()` bez czytnika
`/dev/klog`) i syslogd (kopie `kern.warning` przez `/dev/console`). Te zapisy wchodzą w środek
linii programów, więc całe linie `ok   …` przestają pasować i bramki padają losowo. Dowody:
`obj/check/20261020-031924/orbis/console.log` linie 4432–4442,
`obj/check/20261020-075351/orbis/console.log` linia 4455, `obj/check/20261020-081153/orbis.log`.

## Dlaczego odrzucono wyłączność konsoli

Trzy poprzednie rundy na tej gałęzi (ce52ef8, d6b59af, e98c287) próbowały uciszyć wszystkich
innych piszących na konsolę: `kern.consmute=1`, zabicie grupy procesów syslogd, skrypty DDB
odciszające konsolę, odzyskiwanie po awarii i odczyt diagnostyki z dmesg. Każda niezależna recenzja
znajdowała kolejną dziurę, bo konsola z założenia ma wielu piszących:

- po zatrzymaniu syslogd `syslog(3)` z `LOG_CONS` pisze wprost na `/dev/console`
  (`lib/libc/gen/syslog.c:317`), więc każdy program, który loguje, wraca na konsolę;
- SIGKILL nie dowodzi, że procesy piszące na tty skończyły (zapisy w locie, rozwidlone dzieci);
- uciszona konsola ukrywa też to, co ma być widać: komunikaty startu, DDB, część paniki;
- mechanizm (DDB, wyciszanie, odtwarzanie) był większy niż sam test (ADR-010).

Wniosek: nie walczyć z konsolą, tylko przenieść wyniki na kanał, na który pisze jeden proces.

## Projekt

1. **Drugi port szeregowy.** `tools/qemu/run.sh` z `RESULTS=<plik>` dodaje
   `-serial mon:stdio -chardev file,id=results,path=<plik> -serial chardev:results`: COM2,
   w gościu `uart1`, `/dev/cuau1`. Konsola jądra zostaje na COM1: `boot/loader.conf` ma tylko
   `console="comconsole"` (port 0x3F8), hint `uart.0` ma flagę konsoli, a `/etc/ttys` uruchamia
   getty na `ttyu1` tylko `onifconsole`. Na początku sesji test to sprawdza osobnym checkiem:
   `kern.console` nie zawiera `ttyu1`, a `fstat` pokazuje, że port trzyma wyłącznie `script`.
2. **Sesja testowa na pty.** Po zalogowaniu na konsoli runner wpisuje
   `script -q /dev/null -sh > /dev/cuau1`. `script(1)` daje powłoce logowania pty jako terminal
   sterujący i kopiuje wszystko z pty na COM2; jest jedynym piszącym na ten port. Programy nadal
   mają terminal na stdout (buforowanie liniowe jak dotąd, bez dublowania bufora stdio po `fork`),
   a `uprintf` z `imgact_sce` trafia na pty, czyli też na kanał wyników. Powłoka jest uruchomiona
   jako `-sh` (dowiązanie w `/tmp/f3-session` na `PATH`), jak powłoka z getty, bo jeden check
   dopasowuje jej komunikat `-sh: ./syscalls: Exec format error`. Pierwsze polecenie sesji to
   `set +o emacs +o vi; stty -echo` (w tej kolejności: wyłączenie libedit przywraca zapamiętany stan
   terminala razem z echo), więc wpisywane polecenia nie wracają na kanał.
3. **Konsola tylko do pisania.** Runner dalej wpisuje polecenia na konsolę (script przekazuje je
   do pty; tty konsoli jest w tym czasie w trybie raw). Na wynik i znaczniki kroku czeka na
   kanale, nie na konsoli; konsolę w tym czasie tylko opróżnia do `console.log`. Przed przyjęciem
   każdego wyniku (także gotowego w buforze) opróżnia konsolę do końca i odrzuca wynik, gdy jest
   na niej `panic: ` albo `Fatal trap ` w dowolnym miejscu linii: `vpanic()` w stable/15 nie
   zaczyna od nowej linii, a zapisy na `/dev/console` omijają `cnputs_mtx`, więc tekst paniki
   może dokleić się do niedokończonej linii. Po `poweroff` runner patrzy na konsolę, aż QEMU się
   zakończy (`-no-reboot`; najwyżej 120 s, potem błąd i `kill`), bo FreeBSD wypisuje uptime przed
   handlerami `shutdown_post_sync`/`shutdown_final` (`kern_shutdown.c`), i dopiero wtedy szuka
   paniki. Konsola zostaje w pełni żywa.
   *Odstępstwo od projektu supervisora* („konsola do znaczników kroku”): znacznik końca kroku
   na konsoli wymagałby drugiego piszącego na konsolę po stronie testu, a na kanale znaczniki
   i wynik przychodzą od jednego procesu we właściwej kolejności, więc host nie musi czekać, aż
   port COM2 dogoni konsolę.
4. **Ramki.** Host losuje na sesję 16-znakowy nonce (`secrets.token_hex(8)`). Każdy krok to
   `printf '\n%s\n' F3-<nonce>-STEP-n-BEGIN; <polecenie>; printf '\n%s\n' F3-<nonce>-STEP-n-END`.
   Host bierze wynik tylko spomiędzy tych dwóch linii; brak końca to timeout i porażka sesji.
   Nonce chroni przed przypadkową kolizją: wyjście programu testowego (np. linia `…-END` stałego
   formatu) nie zakończy ramki przed czasem i nie ukryje dalszych linii `FAIL` czy statusu. Nie
   jest tajemnicą (linia startowa sesji jest odbita przed `stty -echo`, granice jądra widać
   w dmesg) i nie ma bronić przed złośliwym gościem: programy testowe to nasz kod. Każda linia
   ze znacznikiem tej sesji wewnątrz ramki to błąd; wyjątkiem są tylko separator dmesg i granice
   jądra własnego kroku `kernel=True`, których układ sprawdza `kernel_slice`.
5. **Komunikaty jądra kroku.** Kroki, których checki czytają linie jądra (klog z 601, `sce:`
   z `log()`), mają `kernel=True`: przed i po poleceniu piszą na `/dev/console` granice
   `F3-<nonce>-KERNEL-n-BEGIN`/`-END`, które `kern.log_console_output` (domyślnie 1) wpisuje do
   msgbuf. W tej samej ramce `dmesg -a` zapisuje jedną migawkę msgbuf (`dmesg-rc` musi być 0);
   w całej migawce każda granica musi wystąpić dokładnie raz (`dmesg-begins`, `dmesg-ends`;
   liczone przed wycięciem, bo `sed` kończy zakres na pierwszym END i ukryłby drugi), potem `sed`
   wycina zakres, a drugi odczyt liczy granicę początkową (`dmesg-recheck` musi być 1). msgbuf nadpisuje
   od najstarszych bajtów, więc gdy początek jest nadal obecny po pierwszym odczycie, nic po nim
   nie zginęło także w trakcie odczytu (`subr_msgbuf.c` pomija nadpisane bajty po cichu). Brak,
   dubel lub zgubienie granicy kończy sesję błędem, zanim jakikolwiek check zobaczy pusty wycinek,
   więc sprawdzenie nieobecności (bad magic) nie może przejść z pustego odczytu. Linie
   `[pid comm] …` z wycinka zasilają `run.klog` i wyrocznię S04 (znacznik czasu to chwila odbioru
   ramki na hoście, nie emisji).
6. **Całe rekordy jądra.** FreeBSD buforuje `printf`/`log()` w `PRINTF_BUFR_SIZE` bajtach na stosie
   i oddaje bufor do msgbuf po `PRINTF_BUFR_SIZE - 2` znakach (`putbuf` w `subr_prf.c`); każdy
   kawałek to osobny zapis pod blokadą, a między kawałki może wejść inny zapis (kopia syslogd
   przez `/dev/console`, inny procesor). `GENERIC` ma 128, a sprawdzana odmowa „wrong module
   identity” ma 131 znaków (PID 1234). `kernel/conf/OPENPROSPERO` ustawia więc
   `PRINTF_BUFR_SIZE=256` (`nooptions` + `options`; zmiana konfiguracji, nie kodu): rekord do 253
   znaków trafia do msgbuf jednym zapisem. Host odrzuca krok, w którego wycinku linia
   niebędąca kopią syslogd ma 254 znaki lub więcej, bo tylko taka mogła zostać rozcięta (pierwszy
   kawałek ma dokładnie 254 znaki albo skleja się z obcym zapisem w dłuższą linię). Tak żaden
   sprawdzany rekord nie może zostać rozcięty po cichu: jest cały albo krok pada. Kopie syslogd
   (`KERNEL_PREFIX`) są pomijane w tej regule: ich rozcięcie może tylko zepsuć dopasowanie kopii,
   a rekord jądra, który kopiują, jest w wycinku osobno i cały. Koszt: 128 bajtów więcej stosu
   w ścieżkach `printf` jądra. Test hosta pilnuje, żeby stała w `run.py` była równa wartości
   w konfiguracji.

Wszystkie checki mają te same wzorce i oczekiwane znaczniki co przed zmianą. `dmesg | tail -n 80`
w krokach odmów zastąpił wycinek kroku, który jest węższy (tylko linie z czasu kroku). Testy hosta
(`tests/orbis/test_run.py`) sprawdzają ramki, szum konsoli (także linię rozciętą jak w op-57b),
brak końca ramki, panikę, wycinek jądra i każdy sposób, w jaki może się nie udać.

## Co usunięto

`kern.consmute`, zatrzymywanie/zabijanie syslogd, skrypty DDB `kdb.enter.*` z odciszaniem,
`failure_diagnostics` (odzyskiwanie i zrzut dmesg po awarii), odtwarzanie dmesg na koniec i
odciszanie przed `poweroff`. Zostało ograniczone w czasie zamykanie QEMU (zapis na stdin bez
blokowania, `C-a x`, potem `kill`), bo przydaje się niezależnie od op-57b.

## Ryzyka

- **Długie linie jądra.** Linia 601 lub diagnostyka dłuższa niż 253 znaki kończy krok błędem
  (punkt 6), nawet gdy nic jej nie rozcięło. Dziś najdłuższe linie mają około 131 znaków.
- **`docs/architecture/02-kernel.md`** wymienia jawne opcje `OPENPROSPERO`; nowej opcji
  `PRINTF_BUFR_SIZE` tam jeszcze nie ma (rozdział należy do supervisora).
- **Zapisy w tle.** Proces uruchomiony w tle w jednym kroku pisze na pty sesji, więc późny zapis
  wejdzie w ramkę innego kroku. stderr dtrace idzie dlatego do `/tmp/dt.err`; pozostałe procesy
  w tle (`spin`) nic nie piszą. Nowy test z procesem w tle musi przekierować jego wyjście.
- **Granice w msgbuf przez konsolę.** Zależą od `kern.log_console_output=1` (domyślne). Gdy ktoś
  to wyłączy, kroki `kernel=True` padają (brak granic), a nie przechodzą.
- **Kolejność względem jądra.** Linie jądra i stdout kroku leżą w ramce w osobnych częściach;
  żaden check nie porównuje ich wzajemnej kolejności.
- **Panika.** Wykrywana po `panic: ` lub `Fatal trap ` gdziekolwiek na konsoli (żaden test nie
  wypisuje tych słów na konsolę). Panika, której tekst dotrze na
  konsolę dopiero po przyjęciu wyniku kroku, zostanie zauważona przy następnym kroku albo po
  `poweroff`; inna awaria (zawieszenie) kończy się timeoutem kroku jak dotąd.
