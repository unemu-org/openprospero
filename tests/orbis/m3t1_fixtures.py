"""Packet F's authored build/output contract for packet H (not a verdict).

Marker grammar: M3T1 1 <fixture> <cell> <phase>\n, ASCII, single spaces.
The return417 marker records handler intent immediately before returning to
the guest trampoline. Only H's syscall/control-flow evidence proves actual
417 success. A pass marker is a guest self-check, never independent tier,
publication, registration, host-recovery or native-calibration evidence.
"""
from __future__ import annotations

from dataclasses import dataclass
import re

from xi_abi import XI_VERSION

SCHEMA_VERSION = 1
GPRS = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi",
        "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
DEFINED_FLAGS = 0xCD5
TIERS = ("interpreter", "block", "region")


@dataclass(frozen=True)
class Cell:
    fixture: str
    name: str
    handlers: int
    initialized: tuple[str, ...]
    flags_mask: int
    boundary: str
    tiers: tuple[str, ...] = TIERS
    fatal_signal: int | None = None

    @property
    def phases(self):
        """Ordered guest stdout events; runtime events interleave separately."""
        if self.name == "altstack":
            return ("begin", "handler", "handler", "return417", "handler",
                    "return417", "return417", "continuation", "pass")
        if self.name == "nodefer":
            return ("begin", "handler", "handler", "return417", "return417",
                    "continuation", "pass")
        delivery = ("handler", "return417") * self.handlers
        if self.fatal_signal:
            return ("begin",) + delivery + (("continuation",) if self.handlers else ())
        if not self.handlers:
            return ("begin", "pass")
        return ("begin",) + delivery + ("continuation", "pass")


EXACT = ("load", "store", "rmw", "vector", "x87-helper", "split-store",
         "rep-progress", "retry", "fetch-straddle", "deadflags-load", "deadflags-rmw")
CELLS = tuple(
    Cell("exact", name, 1, GPRS, DEFINED_FLAGS,
         ("own-high-mapping:after ADD32 flag writer" if name.startswith("deadflags-")
          else "own-high-mapping:first-instruction; fetch-straddle:last-page-byte"),
         TIERS + (("compiled-helper",) if name in {"x87-helper", "rep-progress"}
                  else ("lifter-fetch",) if name == "fetch-straddle" else ()))
    for name in EXACT
) + (
    Cell("edit", "state", 2, ("r12", "rsp", "fsbase", "gsbase", "st0", "xmm15", "ymm15"),
         DEFINED_FLAGS, "m3_edit_fault -> m3_edit_resume -> m3_edit_restore"),
    Cell("async", "spin", 3, ("r12", "r13"), DEFINED_FLAGS,
         "one of m3_spin_a/b/c/d/e/f; completed instruction"),
    *(Cell("wait", name, 1, ("rax", "rdi", "rsi", "rdx"), 1,
           "m3_wait_after" if name == "eintr" else "m3_wait_syscall")
      for name in ("eintr", "restart", "restart-edit")),
    Cell("nested", "altstack", 3, ("rsp", "xmm15"), 0,
         "outer 30 -> nested 31 -> genuine handler load fault 11"),
    Cell("nested", "same-ast", 2, (), 0,
         "pending30+31 at unblock: admit30/31, execute31/30, restore each predecessor"),
    Cell("shadow", "query", 0, (), 0, "sigaction guest readback"),
    Cell("shadow", "ignored-blocked", 0, (), 0, "no delivery; sigpending excludes 11"),
    Cell("shadow", "nodefer", 2, (), 0, "recursive self-targeted 30"),
    Cell("shadow", "action-mask", 1, (), 0, "NODEFER with explicit same-number mask"),
    *(Cell("coherence", name, 1, ("rax",), 0, "same own VA: return17 -> signal -> return29")
      for name in ("rewrite", "remap", "reprotect")),
    *(Cell("shadow", name, int(index == 4), (), 0, "native fatal policy",
           fatal_signal=30 if index == 4 else 11)
      for index, name in enumerate(("trap-dfl", "trap-ign", "trap-masked", "reset-dfl"), 1)),
)

# Map output executable to (C source stem, extra assembly, preprocessor flags).
# The public variant changes only sigaction entry; all faults/code are ours.
IMAGES = {
    "xlate_exact_fault": ("xlate_exact_fault", ("xlate_exact_fault.S",), ()),
    "xlate_sig_edit": ("xlate_sig_edit", ("xlate_sig_edit.S",), ()),
    **{name: (name, (), ()) for name in (
        "xlate_sig_async", "xlate_sig_wait", "xlate_sig_nested", "xlate_sig_shadow",
        "xlate_code_signal")},
    **{f"xlate_sig_shadow_{name}": ("xlate_sig_shadow", (), (f"-DM3_FATAL_CASE={n}",))
       for n, name in enumerate(("dfl", "ign", "masked", "reset"), 1)},
}
ASSEMBLY_UNITS = frozenset(extra for _, extras, _ in IMAGES.values() for extra in extras)
BUILD_NAMES = frozenset(IMAGES) | frozenset(name + "_public" for name in IMAGES)
IMAGE_CELLS = {
    "xlate_exact_fault": tuple(("exact", name) for name in EXACT),
    "xlate_sig_edit": (("edit", "state"),),
    "xlate_sig_async": (("async", "spin"),),
    "xlate_sig_wait": tuple(("wait", name) for name in ("eintr", "restart", "restart-edit")),
    "xlate_sig_nested": (("nested", "altstack"), ("nested", "same-ast")),
    "xlate_sig_shadow": tuple(("shadow", name) for name in
                              ("query", "ignored-blocked", "nodefer", "action-mask")),
    "xlate_code_signal": tuple(("coherence", name) for name in ("rewrite", "remap", "reprotect")),
    **{f"xlate_sig_shadow_{suffix}": (("shadow", name),) for suffix, name in
       zip(("dfl", "ign", "masked", "reset"), ("trap-dfl", "trap-ign", "trap-masked", "reset-dfl"))},
}

# Required external observations: these are deliberately NOT forgeable stdout
# phases. Packet H must fail/not-exercise a missing witness, even after pass.
REQUIRED_EXTERNAL = (
    "native1/native2 calibration of same artifact", "normal status or exact fatal signal",
    "exact XI3 registration/pin/profile", "current complete FP publication",
    "actual successful guest417 per returning handler", "CONTEXT precedence",
    "guest event admission/build/return sequences without loss or duplication",
    "required tier materialization AND execution at tested own site",
    "host fault classifier/landing or routed-fixup witness for exact faults",
    "native trapno/error/selectors and siginfo equality", "raw AND staged public leg",
)
HOST_CASES = (
    "registration-version", "registration-version-wide", "registration-start-size",
    "registration-descriptor-version", "registration-size", "registration-alignment",
    "registration-overlap", "registration-reserved", "registration-stack-size",
    "registration-slot-size", "registration-positive", "registration-guards", "registration-frame-fit",
    "token-zero", "token-wrong", "token-cross-thread", "token-replayed",
    "token-stale-generation", "context-not-current", "context-outside-stack", "host-pc-outside-image",
    "host-unrelated-register-edit", "async-context-edit", "host-not-ours",
    "host-recursion", "teardown-race", "admission-overflow-33",
)
# K/R must provide host-side drivers: guest417 is never HOST_SIGRETURN.
# Overflow expects SIGILL + XI_ADMISSION_OVERFLOW + counter delta1, never
# native equality. These cells have no stdout-only correctness acceptance.
MARKER = re.compile(r"M3T1 1 ([a-z][a-z0-9-]*) ([a-z][a-z0-9-]*) "
                    r"(begin|handler|return417|continuation|pass|fail|avx|sse2)\n?\Z")
KNOWN = {(c.fixture, c.name) for c in CELLS}


def parse_marker(line):
    """Strict syntax/identity check only; H owns counting and final verdicts."""
    match = MARKER.fullmatch(line)
    if match is None:
        raise ValueError("invalid M3t-1 fixture marker")
    fixture, cell, phase = match.groups()
    if phase in {"avx", "sse2"}:
        if (fixture, cell) not in {("exact", "features"), ("edit", "features")}:
            raise ValueError("feature marker outside FP fixture")
    elif (fixture, cell) not in KNOWN and (fixture, cell, phase) != ("setup", "setup", "fail"):
        raise ValueError("unknown M3t-1 fixture cell")
    return fixture, cell, phase
