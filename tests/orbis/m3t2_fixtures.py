"""Packet F build/selection contract for H; stdout is never a suspend verdict.

Fresh raw objects run first, staged libkernel wrappers second. Reuse each
artifact for native calibration, interpreter, and actually executed block/
chain/region/helper legs. Raw contexts belong exclusively in private captures.
"""
from dataclasses import dataclass
import re

from xi_abi import XI_VERSION

SCHEMA_VERSION = 1
ALL_TIERS = ("native", "interpreter", "block", "chain", "region", "helper", "compile-deferral")
CORE_TIERS = ("native", "interpreter", "block")
REQUIRED_TIERS = CORE_TIERS  # Owner Simplify decision, 2026-11-08.
GPRS = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi",
        "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
FLAGS_MASK = 0xCD5


@dataclass(frozen=True)
class Cell:
    name: str
    image: str
    iterations: int
    boundary: str
    proof: tuple[str, ...]
    driver: bool = False


EXACT_PROOF = (
    "K frozen snapshot equals actual634 all1280 bytes",
    "acknowledged actual CpuState matches snapshot established fields",
    "per-boundary GPR/defined-flags/selector/FP invariant",
    "stopped heartbeat and repeated634 all1280 bytes identical",
    "post633 continuation FP/YMM/latent FNSTENV/selectors and FS/GS loads",
)
CELLS = (
    *(Cell(name, "xlate_suspend_exact", 1000,
           "sf_exact_inc/cmp/branch; heartbeat identifies INC flags", EXACT_PROOF)
      for name in ("exact-es-clear", "exact-es-set")),
    Cell("rep-progress", "xlate_suspend_rep", 30,
         "sf_rep_copy; 0 < RCX < size, RSI/RDI advance by size-RCX",
         EXACT_PROOF[:2] + ("completed prefix and final full copy", "no copy count progress while held")),
    Cell("masked-read", "xlate_suspend_wait", 1, "sf_wait_after; RAX3 and all original args",
         ("confirmed active GUEST entry, no wake/abort/target acknowledgment",
          "real completion while held; frozen634 unchanged; one byte once",
          "all-masked guest signals do not suppress suspend notification")),
    Cell("sigsuspend-mask", "xlate_suspend_wait", 1, "sf_wait_after; RAX341 and mask pointer",
         ("entry original mask frozen before temporary unmask", "real EINTR completion while held",
          "no guest handler until633", "actual successful417 then original mask restored")),
    Cell("active-handler", "xlate_suspend_wait", 1, "sf_handler_loop/cmp/branch",
         ("active handler on guest altstack; correct current mask/onstack",
          "handler heartbeat held; second handler deferred until633",
          "rejected417 EFAULT/EINVAL and both actual successful417 after633")),
    Cell("actual-compile-guard", "xlate_suspend_compile", 1,
         "sf_compile_enter/cold/branch after ready publication, without heartbeat warmup",
         ("owned deferred=yes kind=compile bound to authored request",
          "actual634 repeated full bytes and stopped progress",
          "post633 exactly-once continuation and new peer cold-entry progress")),
    Cell("internal-target", "xlate_suspend_races", 1, "private pipe supplies live owned internal native TID",
         ("native thread exists but unadopted/prepared/revoked", "632/633/634 all ESRCH"), True),
    Cell("lifecycle-driver", "xlate_suspend_races", 1, "private inherited command/identity pipes",
         ("request and registration generations bound by observer", "bounded external cleanup"), True),
)

CELL_IDS = {c.name: i+1 for i, c in enumerate(CELLS)}

# Same shape as m3t1_fixtures.IMAGES; H owns build.py/run.py integration.
IMAGES = {
    "xlate_suspend_exact": ("xlate_suspend_exact", ("xlate_suspend_exact.S",), ()),
    "xlate_suspend_rep": ("xlate_suspend_rep", ("xlate_suspend_rep.S",), ()),
    "xlate_suspend_wait": ("xlate_suspend_wait", (), ()),
    "xlate_suspend_races": ("xlate_suspend_races", (), ()),
    "xlate_suspend_compile": ("xlate_suspend_compile", (), ()),
}
SUPPORT = ("xlate_suspend_support.c",)
ASSEMBLY_UNITS = frozenset(unit for _, extras, _ in IMAGES.values() for unit in extras)
PUBLIC_DEFINE = "-DIPMI_PUBLIC_ENTRY"
BUILD_NAMES = frozenset(IMAGES) | frozenset(n + "_public" for n in IMAGES)
IMAGE_CELLS = {n: tuple(c.name for c in CELLS if c.image == n) for n in IMAGES}
RUN_ORDER = ("raw", "public")

# Original assertions/counts are not retuned for translation. full remains
# blocked by M3t-3 even after core succeeds. The lifecycle selector also runs
# owner/fork-while-parked assertions; no native guest-fork fallback is allowed.
ORIGINAL_SELECTIONS = ("full", "core", "spin-read-signal", "waits", "wait-entry-race",
                       "gc", "owner", "evf-races", "lifecycle")
ORIGINAL_STRESS = {"spin": 300, "nanosleep": 100, "nanosleep-entry-minimum": 50,
                   "cv-gc": 300, "racing-gc": 500, "waits-per-family": 30,
                   "wait-families": 8, "evf-races": 1000, "lifecycle": 12}
# Observation allocation only: a bounded companion precedes unchanged stress.
ORIGINAL_SAMPLE_N = 4
ORIGINAL_CASES = ('spin-read-signal', 'spin', 'read', 'nanosleep', 'signal',
                  'waits', *(f'wait{i}' for i in range(8)), 'gc', 'cv-gc',
                  'racing-gc', 'owner', 'sleeping-owner', 'evf-races')
ORIGINAL_CASE_IDS = {name: i+1 for i, name in enumerate(ORIGINAL_CASES)}
ORIGINAL_COUNTS = {'spin': 300, 'nanosleep': 100, 'cv-gc': 300, 'racing-gc': 500,
                   **{f'wait{i}': 30 for i in range(8)}, 'evf-races': 1000}
FULL_SUITE_DEPENDENCY = "M3t-3 guest fork/exec/debugger lifecycle"

# Compile deferral is now a real capture profile, not a reserved driver scenario.
# These remaining scenarios require K/N/R's controlled scheduler or H/U's actual rendezvous.
# Running the victim alone cannot claim these cells. Bind every stimulus to
# admitted request/epoch/token, not an O response, stage store or time delay.
DRIVER_SCENARIOS = (
    "before-run", "checkpoint-to-run", "exit-consumption",
    "fault-token-then-suspend", "suspend-token-then-fault",
    "signal-token-then-suspend", "suspend-token-then-signal",
    "entry-admission-race", "final-return-race", "early633-ECANCELED",
    "requester-EINTR", "owner-exit", "target-exit", "replacement-generation",
    "registration-revoke-and-TID-reuse", "SIGKILL", "SIGSTOP-SIGKILL",
    "host-helper-normal-PC-return",
)
DRIVER_COMMANDS = {
    "S": "suspend target, return exact rc",
    "R": "resume target, return exact rc",
    "G": "actual634 twice and stopped heartbeat; return rc or -999 assertion failure",
    "B": "arm one read; response is announcement only, observer confirms entry",
    "C": "complete read with one G byte; return0 or -999",
    "N": "read guest completion count; must not advance while held",
    "O": "create requester which exits after632; return its TID, not admission evidence",
    "J": "join requester after exit, return its exact632 rc; allows next generation",
    "X": "exit process while held; no command response or pass marker",
    "T": "stop and join released target; continuation/pass or fail, no command response",
}
REQUIRED_EXTERNAL = (
    "same-artifact native XSAVE/AMD wide-pointer calibration; report non-XSAVE separately",
    "canonical translated ownedfp PCB0x20002; native FPU/PCB tags recorded separately",
    "private three-object proof: K freeze, acknowledged CpuState, actual634 and continuation",
    "actual XI4 registration/request/epoch/owner/target identities and source",
    "actual tier execution; materialization/cache presence insufficient",
    "no handler/wait replay/guest progress while held",
    "independent guest_signals0/count0 and all-masked suspend notification",
    "normal host-PC progress and guard release before checkpoint/ready",
    "successful and rejected417 import discrimination; no checkpoint FP import",
    "1000 accepted warm samples per required tier; keep timeouts and cold runs separate",
    "full original suite remains blocked until M3t-3 lifecycle acceptance",
)

MARKER = re.compile(r"M3T2 1 (suspend|original) ([a-z][a-z0-9-]*) "
                    r"(begin|return417|continuation|pass|fail|avx|sse2|gpr-fail|fp-fail|env-fail|bases-fail|ymm-fail|latent-retained|latent-calibrated|native-calibration|latent-required)\n?\Z")
ORIGINAL_CELLS = {"spin-read-signal", "lifecycle", "waits", "gc", "owner",
                  "sleeping-owner", "evf-races", "selection"}


def parse_marker(line):
    """Validate fixture syntax/identity only. H owns causality and verdicts."""
    match = MARKER.fullmatch(line)
    if match is None:
        raise ValueError("invalid M3t-2 fixture marker")
    fixture, cell, phase = match.groups()
    if fixture == "original":
        valid = cell in ORIGINAL_CELLS and phase in {"begin", "pass", "fail"}
    elif cell == "features":
        valid = phase in {"avx", "sse2", "native-calibration", "latent-required"}
    elif cell == "setup":
        valid = phase == "fail"
    else:
        valid = cell in {c.name for c in CELLS} and phase not in {
            "avx", "sse2", "native-calibration", "latent-required"}
        if phase.endswith('-fail') or phase.startswith('latent-'):
            valid = valid and cell in {"exact-es-clear", "exact-es-set"}
    if not valid:
        raise ValueError("unknown M3t-2 fixture marker")
    return fixture, cell, phase
