# 12 — Testy

## Cel

Każdy kontrakt ma test, który da się uruchomić w obrazie VM jednym poleceniem, a każde zachowanie Sony
ma test referencyjny na konsoli. Testy sprawdzają zgodność zachowania, nie podobieństwo kodu.

## Decyzje

- **Dwa poziomy uruchamiania.** Na hoście jeden runner, `tests/orbis/run.py` (tylko stdlib, jak
  `tools/qemu/smoke.py`): buduje dodatki obrazu, bootuje VM, steruje nią przez konsolę szeregową i
  zbiera wynik; to on idzie do CI. W gościu testy mają docelowo postać ATF/Kyua z bazy FreeBSD;
  checki z F3 żyją na razie w runnerze i przechodzą do ATF, gdy będzie ich więcej (bead w M1).
- **Programy testowe Orbis przed M2** buduje `tests/orbis/build.py`: własny crt, `sce.ld`, `e_type`
  Sony i `PT_SCE_PROCPARAM`, bez importów. `orbis-elf.py` z orbsdk potrzebuje pełnego linku orbsdk
  (PT_INTERP, PLT, importy), czyli działającego dynlib, więc wchodzi od M2 (F3).
- **Eksperymenty F1 to ten sam plik ELF payloadu na konsoli i w VM.** Payload budujemy dokładnie
  regułami ps4-abi (`tests/orbis/build.py` daje bajtowo ten sam plik co `ps4-abi run --no-send`).
  W VM uruchamia go `exp-loader`; konwencja rejestrów BinLoadera na wejściu payloadu jest dziś
  założeniem i czeka na pomiar na PS4.
- **Testy różnicowe względem konsoli** przez `ps4-abi-console-run`: payload wysłany do GoldHEN
  BinLoader (port 9090), wynik z klogu (port 3232), zapisany ze znacznikami commitu i firmware.
  Ten sam plik C daje wynik na konsoli i w OpenProspero; porównujemy teksty.
- **Wyrocznia loadera:** unemups4 ładuje ten sam moduł; porównujemy relokacje, symbole, TLS i
  kolejność inicjalizacji.
- **Wyrocznie GPU:** zrzuty PM4 z konsoli i interpreter GCN z unemups4; korpus mesa-ps4 i VK-GL-CTS.

| Poziom | Co | Gdzie |
|---|---|---|
| Unit | Konwersje, dekodery, generator kontraktów | Host |
| ABI | Syscalle, TLS, sygnały, loader, dynlib | Obraz VM: TCG na Macu, KVM w CI |
| Integracja | Procesy, IPC, usługi, GPU | KVM na Legionie; GPU także Mac |
| Referencja | Zgodność z konsolą | PS4 11.00 (harness istnieje), PS5 7.00 (S14) |

## Prawda o semantyce shaderów

Źródłem prawdy o semantyce instrukcji GCN jest PS4, nie żaden emulator ani interpreter. Harness
konsolowy (F1) uruchamia na PS4 małe compute shadery GCN przez GNM: przypadek testowy to kod programu,
początkowe rejestry i pamięć oraz wynik zapisany z konsoli. Ten sam plik przypadku odtwarza interpreter
GCN (`graphics/gcn`) i rekompilator GCN → SPIR-V na hoście; oba muszą dać wynik z konsoli. Do czasu
pomiaru na konsoli oczekiwane wyniki pochodzą z przewodnika ISA Sea Islands i są oznaczone jako
niepotwierdzone; niejasności przewodnika trafiają na listę pytań do konsoli. Interpreter unemups4 służy
tylko jako materiał do review.

## Wiarygodność TCG

Testy ABI w TCG są miarodajne dla SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) w przypadkach
zdefiniowanych przez AMD; kod Sony 11.00 i 7.00 używa tylko takich (S19). Testy, które zależą od
trybu misaligned SSE (MXCSR.MM, bit 17), od niezdefiniowanych wyników SSE4a albo od #GP przy zapisie
zarezerwowanych bitów MXCSR, idą tylko na KVM: TCG przyjmuje MM bez błędu i go ignoruje. Kod Sony sam
nie włącza MM; początkowa wartość MXCSR na konsoli czeka na pomiar.

## Czego nie robimy

- Nie mierzymy postępu liczbą syscalli. Metryki: pokrycie kontraktów testami, etap startu procesu,
  pokrycie zależności usług, luki instrukcji CPU.
- Nie uzależniamy testów od działającego GUI.

## Niewiadome

- Harness PS5: S14 (`op-5ry.18`).

## Źródła

- ps4-abi-console-run `docs/console-experiments.md`; orbsdk `tools/orbis-elf.py`.
- ps4-mesa-docs `cts.md`; unemups4 `tools/ps4-gnm-scrape`.
