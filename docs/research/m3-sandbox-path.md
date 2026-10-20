# M3: unsandboxed system-library paths (op-gf6.11)

Scope: Orbis PS4 11.00 processes only. The current filesystem provides
`/system/common/lib`; no randomized sandbox alias exists. Syscall 585 now
returns zero, so unmodified libkernel selects that directory. Syscall 602
implements a provisional empty-word policy with validated user pointers.
Both contracts remain `partial`. Native FreeBSD sysent is unchanged (585 is
`timerfd_create`, 602 is `renameat2` at the pinned stable/15 revision).

## Sources and exact ABI

READ locally from the decrypted **libkernel.sprx**, firmware 11.00, SHA-256
`b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f`.
Addresses below are image virtual addresses. No Sony binary, disassembly or
decompiled source is included here; these are behavioural facts.

The machine-checkable number facts in `contracts/orbis/syscalls.toml` are:

- `orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1c30]`
  identifies syscall 585.
- `orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1df0]`
  identifies syscall 602.

The same pinned orbdata's `measured/ps4/libkernel/core.json`, selectors
`functions.xeu-pV8wkKs` and `functions.JGfTMBOdUJo`, associates the public
wrappers below with those numbers. The facts establish number identity;
the argument and return details come from the following local reads.

| Interface | READ evidence | ABI consequence |
|---|---|---|
| `sceKernelIsInSandbox`, NID `xeu-pV8wkKs`, at `0x16be0` | Goes directly to the 585 stub at `0x1c30`; caller at `0x29a89` tests its integer result | No output pointer; flag in `eax`/`rax`. Kernel sets `td_retval[0]`, returns errno 0. |
| Raw 602, stub at `0x1df0` | `sceKernelGetFsSandboxRandomWord` at `0x1a7e0` calls it at `0x1a816` with selector 0 in `edi`, static buffer in `rsi`, address of an eight-byte local initialized to 255 in `rdx` | **Three arguments**: `(int selector, char *buf, size_t *len)`, not `(buf, len)` or `(buf, size)`. Only selector 0 is established. |
| `sceKernelGetFsSandboxRandomWord`, NID `JGfTMBOdUJo` | After the raw call, checks the eight-byte length. Returns the static buffer if nonzero, an empty literal (`0x37698`) if zero, NULL if the libc-style stub returned -1 | Public API takes no arguments and returns `const char *`. The raw length pointer is used as output as well as input. Exact output count conventions are not settled. The nonzero case requires a terminated string for subsequent formatting. |
| Sysmodule path choice at `0x29a89`–`0x29b48` | 585 == 0 selects literal at `0x3a807`; otherwise calls the random-word wrapper and formats the template at `0x3a7e3` | Zero selects `/system/common/lib/libSceSysmodule.sprx`; nonzero selects `/<word>/common/lib/libSceSysmodule.sprx`. |
| Conditional sanitizer path at `0x2a031`–`0x2a071` | Same flag test; unsandboxed root literal `system` at `0x3ae23`, template `/%s/common/lib/%s` at `0x3ae11` | Same directory choice for later system modules. |

The syscall stubs use FreeBSD's carry/errno convention; userspace handles
errno conversion. 585 is the flag itself, whereas 602 returns status 0 on
success. No pointer returned by the public random-word wrapper crosses the
kernel ABI.

## Existing console evidence and its limitation

MEASURED: `tests/experiments/s05_init_values.expected`, PS4 11.00, GoldHEN
host process: 585 returned `rax=0`, carry clear. This is not a real game
process measurement; real game processes are sandboxed on PS4.

The same record reports 602 success, length 64 and empty text, but the
experiment in `tests/experiments/s05_init_values.c` V6 actually passes
`(q, &len, 0)`, where `q` is already zeroed and `len` is already 64.
With the wrapper-established ABI this means a pointer in the selector
slot, `&len` in the buffer slot, and NULL in the length-pointer slot.
It does **not** measure the valid selector-0 call, a length writeback, a
NUL write, or which buffer bytes the kernel touches. Success could be an
early no-op in the unsandboxed host context; this explanation is unproven.
The original measurement is preserved unchanged.

The VM blocker record in `docs/research/s98-17-eboot-blockers.md`, section
17 (probe), records ENOSYS from both calls followed by 594 requesting
`/(null)/common/lib/libSceSysmodule.sprx`. Together with S05 steps 10 and
21 in `docs/research/s05-init-libkernel.md`, this explains why a successful
zero return from 585 is sufficient to fix this path choice; libkernel
does not need 602 on that branch.

## Implemented policy and assumptions

585: no arguments, success with flag zero in `td_retval[0]`. This matches
the measured host flag and the current OpenProspero filesystem layout.

602: selector 0, output buffer, pointer to an eight-byte capacity. Success
sets `td_retval[0]=0`, writes exactly one NUL byte, and writes back the
original capacity. Buffer bytes after the first remain untouched. Lengths
1, 64, 255 and SIZE_MAX all work, because the actual output needs one byte.
Preserving capacity is **ASSUMED provisional policy**, consistent with the
old record's displayed length but not established by it. Explicit NUL
output and untouched tail are likewise local policy, not console facts.

Errors are **ASSUMED**: unsupported selector returns EINVAL before pointer
access; copyin of capacity faults with EFAULT; zero capacity returns EINVAL
without output; invalid or unwritable buffer/length pointers return
EFAULT via copyout. Copyout writes the NUL before the length: an unwritable
length can therefore fault after the buffer changes. No atomic rollback
is promised. There is no input-sized allocation, buffer clear, or direct
user-pointer dereference. The old malformed console call is deliberately
not treated as a valid ABI form.

## Tests and local validation

- `tests/orbis/images/sandbox_path.c`: raw return/carry reporting; 585
  ignores poisoned argument registers; valid three-argument 602; capacity,
  exact NUL/tail/length guards, unknown selectors and zero length; NULL,
  invalid, read-only, inaccessible and page-boundary pointers. Assumed
  behaviour is labelled in the check names. Registered in build.py/run.py;
  both syscall contracts have guest check anchors.
- `tests/orbis/dynlib/sandbox_path.c`: independently written API in our
  libkernel **test double** chooses a root using 585 and passes the full
  path to 594. The existing dynamic exec fixture calls that exported API
  and verifies `/system/common/lib/bootdep.sprx` reuses handle 2, increments
  its reference, and can drop that reference without changing the graph.
  All runtime variants export the API. This is not execution of Sony's
  libkernel and does not claim to prove its full initialization.
- `tests/orbis/test_sandbox_path.py`: executes complete production handlers
  with only kernel copy boundaries replaced, plus the test-double API with
  a syscall boundary double. Verifies unsandboxed selection skips 602,
  sandbox selection supplies all three arguments, and errors propagate.

Local commands: `python3 tests/orbis/test_sandbox_path.py`,
`python3 tools/contracts/contracts.py check`,
`python3 tools/contracts/test_contracts.py`. Tables are regenerated with
`contracts.py gen` and `tools/build/sysent.sh`. Guest image compilation is
local validation; guest runtime checks require a later authorized VM run.

Validation in this worktree: the host suite ran 126 tests, OK with two
skips; the contract tool's 82 tests passed and `contracts.py check` passed.
The raw sandbox image and complete dynamic exec fixture (including runtime
variants) cross-compiled successfully in temporary directories. The host
suite also syntax-checks the production handlers against actual FreeBSD
headers and asserts the generated 602 register-slot offsets and eight-byte
size_t. `git diff --check` passed. No VM, tools/check.sh, console, network,
commit or push was used. Beads status could not be read or updated because
the shared Dolt database lock is outside this worktree's writable area
(`bd show op-gf6.11`: `openat LOCK: operation not permitted`).

## Open questions and future sandbox variant

A corrected PS4 probe must call `(0, patterned_buffer, &length)` and record
before/after buffer bytes and the entire size_t, using several capacities
and fault cases. Establish whether the unsandboxed syscall is a no-op,
sets output length zero, returns a count including/excluding NUL, or keeps
capacity; also establish selector meanings. Do not infer these from V6.
No console access or new measurement was performed for this change.

A later sandbox implementation needs per-process sandbox state and a stable
random word, lifecycle rules across exec/fork, measured selector/length/error
semantics, and a jail/nullfs filesystem mapping providing
`/<word>/common/lib` consistently with the other game paths. Only after
that alias exists should 585 return a nonzero flag. An empty word paired
with a nonzero flag would select the wrong filesystem path. The current
zero flag is an explicit compatibility policy, not a claim that Sony game
processes run outside their sandbox.
