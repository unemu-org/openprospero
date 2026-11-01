# S27 complete USER template InitVals (op-hdt.10 step 2)

Prepared for the owner; not run on a console by this worker. The original
step-1 probe and its committed measurement stay unchanged.

The source lists all 215 main-body fields requested by ShellCore's 11.00
template loader: 181 int, 26 string, 8 binary, maximum capacity 841 bytes.
IDs/types/capacities were cross-checked against userspace Registry metadata.
One additional parental tail call, `0x07805c07`, makes 216 slot-1 fields.
It also reads control `0x02040000` and five slot-16 spot checks:
`0x078f0100`, `0x078f0800`, `0x078f0f00`, `0x078f0200`, `0x078f6c03`.
The table order in the source is authoritative. Provenance and design:
[`s27-user.md`](../../docs/research/s27-user.md).

Only `sceRegMgrGetIntInitVal`, `sceRegMgrGetStrInitVal` and
`sceRegMgrGetBinInitVal` are resolved through `ps4abi_resolve`, with the
previous probe's one normal module-load fallback. Raw reads use the
READ-sourced syscall 532 forms `(7/8/9, id, result*, value*, size)`.
No current user record, RegMgr setter/reset/init, identity or UserService
operation is used. Name/passcode/account/token entries are read only as
InitVal templates. **No string/binary contents, fragments or hashes are
logged**, including on error. Their full buffers are compared in memory.
Only integer template words and byte-buffer shapes/equality are printed.
Consequently an unclassified byte template cannot be reconstructed from
this capture and cannot be promoted to a policy value.

Build using [host/README.md](host/README.md), with an output directory
outside the repository. This builds the directory stage; console packages
are prepared separately with the kit outside this repository (ADR-016).
The source is discovered automatically by CMake.
For the owner only, choose `EXP=s27_regmgr_user_template` and put that one
line in `/data/opexp.cfg`, install the rebuilt title and follow the host's
run/collection instructions. Collect the log before the next valid start.
Label the caller context and firmware, and retain the runtime stamps and
`run.end`. No console deployment or connection is part of this job.

Local checks: `python3 tests/experiments/host/test_s27_regmgr_user_template.py`
passes nine tests with local doubles and the real formatter. The host
ELF/eboot build (`PS4_BUILD_PKG=OFF`) and freestanding payload build pass;
the payload has entry 0, no relocations or writable data. Artifacts are
under `/private/tmp/s27-user/`. These checks do not establish console results.

## Compact record contract

One `sce.ut` line contains all four calls for a key, in actual order
library pass 1, raw pass 1, library pass 2, raw pass 2. The output bytes
start at `a5` in pass 1, `5a` in pass 2. Every call has 16 `c3` bytes
immediately before and 16 `3c` bytes immediately after its requested
capacity, plus a checked unused tail. Raw result words have separate
16-byte guards and sentinels `13579bdf` / `2468ace0`.

```text
<118>sce.ut seq 1 begin main 215 tail 1 spots 5 control 1 keys 222 calls 888
<118>sce.ut seq 2 ready int <0|1> str <0|1> bin <0|1> errno <0|1>
<118>sce.ut seq <3..224> id <hex8> t <0|1|2> n <capacity> l1 <L> r1 <R> l2 <L> r2 <R> eq <lr1>/<lr2>/<ll>/<rr> full <lr1>/<lr2>/<ll>/<rr>
<118>sce.ut seq 225 end keys 222 records 225 calls <attempted> skipped <skipped> expected 888
```

`L = attempted/rc/errno/guards/changed/shape/word/length`.
`R = rax/carry/errno/result/guards/changed/shape/word/length`.
`rc`, `result`, `word` are hex8; `guards` and `shape` are unpadded hex;
all other numbers are decimal. Raw errno is `rax` when carry is 1,
otherwise 0; this is independent of the RegMgr `result` word. Library
errno is cleared before and saved immediately after the call; -1 means
unavailable. For an unresolved getter, `attempted=0`, `rc=ffffffff` is a
placeholder, and no library call is claimed. Raw calls still run.

`guards` bits: 1 prefix intact, 2 suffix intact, 4 unused tail intact,
8 raw-result prefix intact, 16 raw-result suffix intact. The intact masks
are library `7` and raw `1f`. `changed` counts bytes differing from that
call's sentinel; it is not proof of a successful write.

`word` is the integer value even on error; it is always `00000000` for
strings/binaries. `length` is the bounded string length (capacity means
no NUL), or -1 for nonstrings. `shape` bits for byte outputs are:
1 entire capacity zero; 2 exact recurring marker plus zero padding
(string `01 00...`, binary `01 00 10 01 00...`); 4 string starts NUL;
8 string is logically the one-byte marker; 16 entire capacity unchanged
from its sentinel. No bits means an unclassified answer. Shape is reported
even on failure and is evidence only when the return/guards are usable.

`eq` compares library/raw within each pass, then library/library and
raw/raw across passes. It includes the NUL but excludes string padding;
`full` compares the entire capacity. 1 means equal, 0 unequal, -1
unavailable after an unresolved/failed call or guard damage (`eq` is also
unavailable for an unterminated string). Success requires library rc 0,
or raw rax/carry/result all 0, plus intact guards.

Require **every sequence 1..225 exactly once in order**, the expected
222 unique IDs, final `calls + skipped = 888` and runtime `run.end`.
The final count alone cannot detect a middle klog drop. A complete run
with all getters available has 888 attempted calls and zero skips.
Runtime resolver notes/stamps are separate from numbered `sce.ut` records.
A crash during a key's four calls produces no row for that key and no
final record. This format deliberately has no per-call begin chatter.
Neither this run nor step 1 establishes current records or retail setter,
reset, privilege or fresh-install semantics.
