"""Packet F's fixture/build contract. H owns capture grammar and verdicts.

Markers assert guest semantics only, never engine disposal or translated
entry. Reuse the same authored artifact for native and translated legs.
"""
from dataclasses import dataclass
import re

from xi_abi import XI_VERSION

SCHEMA_VERSION = 1
ALL_TIERS = ("native", "interpreter", "block", "chain", "region", "helper", "background")
CORE_TIERS = ("native", "interpreter", "block")
REQUIRED_TIERS = CORE_TIERS
DEFERRED = "NOT EXERCISED: Simplify (2026-11-08) accepts non-core tiers, external drivers and public/original lifecycle coverage as gaps (M3t-3b)"
# One fixture supplies the extra compiler/host-atfork/632 proof.
DEDICATED_CELL = "held632"
DEDICATED_IMAGE = "xlate_fork_peers"
REPEAT = 12
INVALID_CONTENT = b"Authored M3t-3 invalid executable.\n"
RAW_IMAGES = {
    "xlate_fork_exact": ("xlate_fork_exact.c", ("xlate_fork_regs.S",), ()),
    "xlate_fork_resources": ("xlate_fork_resources.c", (), ()),
    "xlate_fork_peers": ("xlate_fork_peers.c", (), ()),
    "xlate_fork_signals": ("xlate_fork_signals.c", (), ()),
    "xlate_fork_exec": ("xlate_fork_exec.c", (), ()),
    "xlate_fork_translated": ("xlate_fork_exec.c", (), ('-DFF_EXEC_HELPER="exec-translated"',)),
    "xlate_fork_oracle": ("xlate_fork_exec.c", (), ('-DFF_EXEC_HELPER="exec-oracle"',)),
    "xlate_fork_unselected": ("xlate_fork_exec.c", (), ('-DFF_EXEC_HELPER="exec-unselected"',)),
}
NATIVE_IMAGE = "xlate_fork_native"
PUBLIC_IMAGE = "xlate_fork_public"
SUPPORT = ("xlate_fork_support.c",)
PUBLIC_SUPPORT = (*SUPPORT, "xlate_fork_public_stub.S")
ASSEMBLY_UNITS = frozenset(unit for _, extras, _ in RAW_IMAGES.values() for unit in extras) | {"xlate_fork_public_stub.S"}
BUILD_NAMES = frozenset(RAW_IMAGES) | {NATIVE_IMAGE, PUBLIC_IMAGE}
SOURCE_FILES = tuple(sorted({"xlate_fork_common.h", "sce_test.h", "dmem_select.h", "thread_suspend.c", "m3t3_reaper.c",
                             "thread_suspend_debug_native.c", "process_signal_native.c",
                             "sce_crt.S", "native_crt.S", "sce.ld", "xlate_fork_public.c", "xlate_fork_native.c",
                             *SUPPORT, *ASSEMBLY_UNITS,
                             *(source for source, _, _ in RAW_IMAGES.values())}))


@dataclass(frozen=True)
class Cell:
    name: str
    image: str
    proof: tuple[str, ...]
    arguments: tuple[str, ...] = ()
    translated_only: bool = False
    external: bool = False


CELLS = (
    Cell("exact", "xlate_fork_exact", (
        "RAX real PID/0 RDX0/1 CF0; all unrelated GPR/defined flags/selectors",
        "x87 payload/tags/control/status, all XMM/YMM, MXCSR and latent FNSTENV",
        "FS/GS guest loads, caller stack, PID/PPID/TID and one guest child",
        "same-artifact native latent-loss calibration separately recorded")),
    Cell("resources", "xlate_fork_resources", ("private COW and retained shared map", "ordinary FD inheritance and independent close")),
    Cell("rfork-copy-fds", "xlate_fork_resources", ("RFPROC|RFFDG=0x14", "shared open description; independent descriptor table")),
    Cell("rfork-empty-fds", "xlate_fork_resources", ("RFPROC|RFCFDG=0x1010", "EBADF in empty child table; shared mapping still usable")),
    Cell("rfork-invalid", "xlate_fork_resources", ("each invalid shape EINVAL; wait ECHILD; zero child creation",)),
    *(Cell("rfork-invalid-"+flags, "xlate_fork_resources",
           ("flags 0x"+flags+": EINVAL and ECHILD; expected unsupported rfork diagnostic",))
      for flags in ("0", "10", "20", "1014", "4010")),
    Cell("resource-busy", "xlate_fork_resources", ("live dmem and pool each EBUSY; zero child",), ("busy",)),
    Cell("shared-vm-refused", "xlate_fork_resources", ("vfork ENOSYS; zero native child; valid RFMEM moved to M3t-4",), ("refusals",), True),
    Cell("blocked-read", "xlate_fork_peers", ("actual read entry; no fork-induced completion/replay/EINTR", "one real byte imported once; running peer resumes")),
    Cell("held632", "xlate_fork_peers", ("same owner/request/registration and all1280 frozen634 bytes", "completion held until633; same original read once")),
    Cell("secondary", "xlate_fork_peers", ("secondary caller survives with own TLS/stack", "initial/sibling guest TIDs absent from child; one guest child")),
    Cell("pending-mask", "xlate_fork_signals", ("caller mask inherited; parent pending retained, child empty", "child ignore/action mutation independent; parent delivery once")),
    Cell("handler-fork", "xlate_fork_signals", ("caller guest altstack/mask/onstack in child bootstrap", "both active copied frames return through successful guest417")),
    Cell("action-flags", "xlate_fork_signals", ("NODEFER nesting and RESETHAND copied action independence",)),
    Cell("sigchld-ignore", "xlate_fork_signals", ("explicit SIGCHLD IGN auto-reaps; ECHILD, no synthetic zombie",)),
    Cell("sigchld-nocldwait", "xlate_fork_signals", ("explicit NOCLDWAIT auto-reaps; ECHILD",)),
    *(Cell("exec-"+name, "xlate_fork_exec", (proof,)) for name, proof in (
        ("enoent", "ENOENT before replacement; old PID/TID/memory usable"),
        ("efault", "EFAULT argv before replacement; old image resumes"),
        ("enoexec", "invalid authored file ENOEXEC before replacement"),
        ("native", "native entry; old XI revoked; no old-context publication"),
        ("translated", "explicit selected same-Sony-sysvec fresh translated entry and image identity"),
        ("oracle", "explicit native Sony oracle entry, old translated state removed"))),
    Cell("exec-unselected", "xlate_fork_exec", ("unselected Sony ENOEXEC before replacement",), ("unselected",), True),
    Cell("exec-missing-translator", "xlate_fork_exec", ("selected missing translator ENOEXEC, old image remains usable",), ("missing-translator",), True),
    Cell("exec-postcommit", "xlate_fork_exec", ("actual post-replacement mapping failure: native SIGABRT, no old completion",), ("postcommit",), True),
    Cell("signal-death", "xlate_fork_exec", ("real child PID; SIGKILL native wait status9 and reap",)),
    Cell("repeat", "xlate_fork_exec", ("12 fork/failed exec rounds, new guest thread and mapping each side", "bounded runtime/worker/slot/resource counts and renewed compilation")),
    Cell("child-rebuild-failure", "xlate_fork_exec", ("real R CHILD_REBUILD injection/report; ordinary exit70/default SIGCHLD wait", "parent real PID/result independent of child FINISH"), ("child-rebuild-failure",), True, True),
    Cell("guest-atfork", PUBLIC_IMAGE, ("original staged libraries; public atfork registration, raw libkernel fork stub", "12 rounds; fresh pthread/TLS/allocator activity each side; callback dispatch NOT EXERCISED")),
)


def requirements(cell, tier):
    """Owner decision 2026-11-08. Empty means deferred, never a pass."""
    if (tier not in CORE_TIERS or cell.external or cell.image == PUBLIC_IMAGE):
        return frozenset()
    if tier == "native" and cell.translated_only:
        return frozenset()
    required = {"semantics"}
    if tier != "native":
        required.add("execution")
    if cell.name == DEDICATED_CELL and tier == "block":
        required.update(("products", "host-atfork", "632-continuity"))
    return frozenset(required)


def leg_required(image, tier, arguments=()):
    return any(c.image == image and c.arguments == arguments and requirements(c, tier)
               for c in CELLS)


# Staged core identities exclude the public/original-suite artifacts entirely.
CORE_ARTIFACTS = frozenset(c.image for c in CELLS if any(requirements(c,t) for t in CORE_TIERS)) | {
    NATIVE_IMAGE, "xlate_fork_translated", "xlate_fork_oracle", "xlate_fork_unselected",
}


# Fail closed destination plan for E/H to install and bind to exact artifacts.
# This JSON metadata is not itself kernel policy. No basename mismatch may
# silently turn a requested translated destination into a native oracle.
DESTINATIONS = {
    **{name: "TRANSLATED" for name in RAW_IMAGES if name not in {
        "xlate_fork_oracle", "xlate_fork_unselected"}},
    PUBLIC_IMAGE: "TRANSLATED",
    "thread_suspend": "TRANSLATED",
    "xlate_fork_oracle": "NATIVE_ORACLE",
    "process_signal_native": "NATIVE_FREEBSD",
    "thread_suspend_debug_native": "NATIVE_FREEBSD",
    NATIVE_IMAGE: "NATIVE_FREEBSD",
    "xlate_fork_unselected": "UNSELECTED_DENY",
}
ORIGINAL_SELECTIONS = ("full", "lifecycle")
ORIGINAL_OBLIGATIONS = {
    "fork-while-held": "same request and all634 bytes, hold until633",
    "native-helper": "fork/exec process_signal_native and native kill status",
    "external-kill": "5 kinds x 3 repetitions, including parked main and STOP+KILL",
    "wait-families": "4 actions x 8 families, active/completed-but-held alternation",
    "debugger-pending632": "exit/exec/kill, PT_SUSPEND LWP and genuine pending632",
    "lifecycle-stress": "12 exit/exec/SIGKILL children",
    "foreign-TID": "632/633/634 exact ESRCH",
    "full": "all prior core/EVF/GC/FP/entry/race coverage and original repetition counts",
}
EXTERNAL_PROOF = (
    "actual initialized HOST libthr/jemalloc prepare/parent/child path, separate from GUEST callbacks",
    "actual compiled/chain/region/helper/REP execution; actual compiler guard held at request then normal return",
    "queued/inflight/completed compiler products disposed, Vm::shutdown join report before ARM",
    "fresh logical CPU identities via reserved allocator/new_vcpu_with_source_id; create threads after repeated rebuild",
    "zero old-engine owners, tokens/builds, approvals and copied sibling allocation owners before copy",
    "SIGKILL/STOP+KILL each lifecycle phase, coordinator death, stale descriptor and PID/TID reuse",
    "real child cardinality, child death before FINISH, real one-use native consume and no parent wait for child FINISH",
    "all eight original wait families and debugger-held terminal cases, unchanged original errors/repetitions",
    "two-stage ABORT_REQUEST then parent rebuild/rebind then FINISH_ROLLBACK; no early gate release",
    "independent native reaper and bounded cleanup; no translated-fork/signal dependency",
    "K/N pending/mask/RESETHAND/ru_nsignals/KNOTE counts; active frame not pending event",
)
# Required at e0be30d; absence of live proof still fails the matrix.
PIN_UNAVAILABLE = ()

MARKER = re.compile(r"M3T3 1 fixture ([a-z][a-z0-9-]*) "
                    r"(begin|pass|fail|entry|parent-continuation|child-continuation|old-continuation|return417|latent-retained|latent-lost|avx|sse2)\n?\Z")


def parse_marker(line):
    """Fixture syntax only; never return an execution or lifecycle verdict."""
    match = MARKER.fullmatch(line)
    if match is None:
        raise ValueError("invalid M3t-3 fixture marker")
    cell, phase = match.groups()
    if cell == "setup":
        valid = phase == "fail"
    elif cell == "features":
        valid = phase in {"avx", "sse2"}
    elif cell == "original-exec":
        valid = phase == "entry"
    else:
        valid = cell in {c.name for c in CELLS}
        if phase == "entry":
            valid &= cell in {"exec-native", "exec-translated", "exec-oracle", "exec-unselected"}
        if phase.startswith("latent-"):
            valid &= cell == "exact"
        if phase == "return417":
            valid &= cell == "handler-fork"
        if phase in {"avx", "sse2"}:
            valid = False
    if not valid:
        raise ValueError("unknown M3t-3 fixture marker")
    return cell, phase
