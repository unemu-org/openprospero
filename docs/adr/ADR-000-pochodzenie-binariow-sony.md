# ADR-000 — Pochodzenie binariów Sony

Status: przyjęte 2026-10-18 (decyzja właściciela przy przeniesieniu do docs/adr)

## Kontekst

To te same dumpy, z których mierzy orbdata (grupy `ps4/firmware/11.00` i `ps5/firmware/7.00` w
store). Dump to odszyfrowany ELF. Obecne dumpy nie zachowują metadanych SELF (authinfo).

## Decyzja

Oryginalne moduły pochodzą wyłącznie z dumpów z własnych konsol: PS4 na 11.00 i PS5 na 7.00.
Odszyfrowywanie SELF nie jest częścią projektu, a binaria Sony nigdy nie trafiają do repozytorium.

## Konsekwencje

Jeśli M4.6 potrzebuje metadanych SELF (authinfo), proces dumpowania trzeba rozszerzyć.

## Ponowna ocena

Gdy pojawi się potrzeba innego firmware niż zamrożone.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- Rozdziały, które powołują się na ten ADR: [README](../architecture/README.md) (firmware
  referencyjny), [04 Loader i dynlib](../architecture/04-loader-dynlib.md).

## Poprawka 2026-10-19 (decyzja właściciela, op-s98.1)

Loader przyjmuje też wąski profil **fake SELF** z OpenOrbis: niezaszyfrowany kontener homebrew,
który tylko opakowuje ELF. Kernel czyta jego segmenty z walidacją zakresów; nic nie jest
odszyfrowywane, a zaszyfrowany (retail) SELF jest odrzucany z `ENOEXEC`. Zasada „odszyfrowywanie
SELF nie jest częścią projektu” i zakaz binariów Sony w repozytorium pozostają bez zmian; pliki
testowe fake SELF są generowane przy buildzie z naszych własnych ELF-ów.
