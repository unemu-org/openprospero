# ADR-004 — Kontrakt dynlib (przyjęte: w kernelu)

Status: przyjęte (dynlib w kernelu; potwierdzone w S04)

## Kontekst

Na Orbisie moduły ładuje kernel: libkernel woła rodzinę `dynlib_*` (np. `dynlib_load_prx`,
`dynlib_dlsym`). Ten kontrakt odtwarzamy dokładnie. Implementacja może być w kernelu (jak u Sony)
albo jako cienki syscall delegujący do zaufanego helpera w userspace.

Fakty zmierzone na 11.00: `sceKernelDlsym` woła syscall 591 i przekazuje nazwę symbolu, nie NID.
`__sys_dynlib_load_prx` to 594, `sceKernelGetProcParam` 598, `get_list2` 659, a `get_info2` 660.
Loader woła `DT_INIT`/`DT_FINI` pliku wykonywalnego, a `module_start` nie (orbsdk, doc-15 i
doc-19). Podział pracy między kernel a libkernel u Sony trzeba więc ustalić przed prototypem.

## Decyzja

Dynlib działa w kernelu, tak jak u Sony. Wariant z helperem w userspace dodaje proces, protokół i
granicę zaufania dla tego samego kontraktu.

## Konsekwencje

Spike S04 potwierdza koszt relokacji w kernelu; jeśli hipoteza upadnie, planem B jest helper za tym
samym kontraktem syscalli.

Potwierdzone w S04: libkernel 11.00 nie zawiera kodu relokacji ani wiązania symboli, a jego pierwszym
syscallem jest 599 (dynlib_process_needed_and_relocate). Prototyp tej roli w kernelu ma około
1 220 linii, pełny kontrakt szacujemy na 2,8–3,2 tys.

## Ponowna ocena

Jeśli eksperymenty na konsoli zaprzeczą odczytowi.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [04 Loader i dynlib](../architecture/04-loader-dynlib.md).
- Spike S04 (`op-5ry.8`): [s04-dynlib.md](../research/s04-dynlib.md).
