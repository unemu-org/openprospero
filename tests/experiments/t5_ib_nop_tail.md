# Terminal ordinary NOP console probe — OPEN

2026-10-27, op-xe1.12. [Payload](t5_ib_nop_tail.c), authored PM4 only.
**NOT RUN.** This tests the ASSUMED execution rule recorded in
[the protocol](../../graphics/protocol/SPEC.md#pm4-submitted-extents).

Use the [experiment host](host/README.md), whose eight-second process watchdog
covers a blocked submit syscall as well as the two bounded two-second waits.
The flat payload runner alone does not supply that host watchdog. Build one
`T5_NOP_CASE` per image and launch a fresh process for each case. Start with
controls 0, 1 and 2; run negative control 8 last. Record console model, firmware,
host stamp, case number, exact input records, syscall results, raw events,
progress/sentinel/completion labels and any fault/reset diagnostics. A missing
log or watchdog exit is an incomplete observation, never success.

| Case | First-root tail | Advertised dwords |
| ---: | --- | ---: |
| 0 | Type-2 padding | 6 |
| 1 | Special header-only `PKT3_NOP_PAD` | 6 |
| 2 | Complete ordinary count-zero NOP | 7 |
| 3 (default) | Count-zero NOP header, body outside extent | 6 |
| 4 | Count-seven NOP header, body outside extent | 6 |
| 5 | Case 3 with declared length +1 (same complete-NOP control as 2) | 7 |
| 6 | Case 3 with declared length −1 (NOP header also outside extent) | 5 |
| 7 | Count-seven NOP with three of eight body dwords inside extent | 9 |
| 8 | Truncated `WRITE_DATA`, all four body dwords outside extent | 6 |

Every first root begins with a progress write. Mapped guard storage holds the
rest of the NOP body and a sentinel `WRITE_DATA` immediately after its logical
end. Case 8's out-of-extent WRITE_DATA body also writes that sentinel. A second
root at a separate address writes an EOP completion label with interrupt
selector 2; the probe registers GRAPHICS `0x40` and GPU-exception events on its
own new kqueue. A subsequent independent valid submission checks completion
again, using separate command storage. The payload never reads another
process's memory or inspects the retail kernel. On failed recovery it leaves
its mappings alive until process teardown; it never reuses in-flight commands.

Under the candidate rule, cases 0–7 deliver next-root completion, leave the
sentinel zero and permit the recovery submit. Check the raw GRAPHICS event
separately from the label: observing the label alone does not prove interrupt
delivery. Case 8 distinguishes permissive handling of all truncated packets
from the narrow NOP rule; record actual hardware results without presuming its
fault policy. An unchanged sentinel does not itself prove the CP made no
out-of-range reads. The experiment host has no VideoOut; subsequent valid-submit
recovery is covered here, while valid-flip/reset recovery remains **OPEN** for
a separate probe with its own VideoOut/buffers. No console result is claimed.

Configure the existing host build outside the repository with
`-DCMAKE_C_FLAGS=-DT5_NOP_CASE=3` (replace 3 per case), then select
`t5_ib_nop_tail` in `opexp.cfg`. Follow the host README's owner-only installation
and capture procedure. Rebuild/reinstall for each macro value and retain the
image hash with its case number. No expected-results fixture exists yet.

Local compile only, from the repository root (no console connection):

```bash
for probe_case in 0 1 2 3 4 5 6 7 8; do
  clang -target x86_64-unknown-freebsd -ffreestanding -fno-stack-protector \
    -fPIC -O2 -Wall -Wextra -Werror -DT5_NOP_CASE="$probe_case" \
    -I "$HOME/src/orbis-ports/ps4-abi-console-run/abi-core/runtime" \
    -c tests/experiments/t5_ib_nop_tail.c \
    -o "/private/tmp/t5-ib-nop-tail-case-$probe_case.o" || break
  /opt/homebrew/opt/llvm/bin/llvm-readelf -SW \
    "/private/tmp/t5-ib-nop-tail-case-$probe_case.o"
done
```

All nine variants compile with these warnings enabled and have no `.data`,
`.bss`, `.data.rel.ro` or `.got` section. All helpers are static; the only
externally visible definition is `ps4abi_main`. This is build validation only.
