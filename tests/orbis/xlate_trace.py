"""S32 XI: fixed guest command and pure authored-evidence oracle.

READ: slice-2 sections 5 and 6. No guest execution occurs on import or in verdict.
"""
from collections import defaultdict
from dataclasses import dataclass, field, replace
from functools import lru_cache
from pathlib import Path
import re
import hashlib
import shlex
import struct

import m3t1_fixtures as m3
from xi_abi import XI_VERSION
from memory_xlate import REPORT_MEM
from time_xlate import REPORT_TIME

NORMAL_REPORTS = (5, 7, REPORT_MEM, REPORT_TIME)  # CONFIG, STATS, allocation/time diagnostics

SMOKE = "cd /root/orbis; ./orbis-xlate smoke; echo xl-smoke-rc=$?"
XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI = 0x70000000, 0x80000000
XI_AMD64_BAND_LO, XI_AMD64_BAND_HI = 0x7e0000000000, 0x7f0000000000
GUEST, CTL = 0x58490001, 0x58490002
STACK_LO, STACK_HI = 0x7fffffdf8000, 0x7fffffffc000
# READ: images/xlate_rdtsc.S exits without emitting predicates on exhaustion.
RDRAND_EXHAUSTED = 71

M2T1_IMAGES = ('xlate_lk_empty', 'xlate_lk_thr')
# Explicit firmware-dependent registry. Lazy modes are separate processes/checks,
# sharing one executable, not three separately linked images.
SONY_COMMANDS = {
    **{name: (name,) for name in (*M2T1_IMAGES, 'xlate_lk_time',
                                 'xlate_lk_mxcsr', 'xlate_lk_cpuid')},
    **{f'xlate_lk_lazy_{mode}': ('xlate_lk_lazy', mode)
       for mode in ('observe', 'forged', 'real')},
}
SONY_IMAGES = tuple(SONY_COMMANDS)
SONY_BINARIES = tuple(dict.fromkeys(argv[0] for argv in SONY_COMMANDS.values()))
# All registered images require translated evidence in V.

SONY_TRANSLATED = frozenset(SONY_IMAGES)
SONY_ACCEPTED = {}
# V6d: translated T0 waits for the created child's exit word; both native
# legs observe completion without a wait. See docs/research/s32-m2t1-d6-harness.md.
SONY_JOIN_NORMALIZATION = {
    'xlate_lk_thr': 'join-exit-word-wait-v6d (created child, completed exit word, pre-marker only)',
    'xlate_lk_time': 'join-exit-word-wait-v6d (created child, completed exit word, pre-final-phase only)',
    'xlate_lk_mxcsr': 'join-exit-word-wait-v6d (created child, completed exit word, pre-libc-lookup only)',
    'xlate_lk_cpuid': 'join-exit-word-wait-v6d (created child, completed exit word, pre-record only)',
}
# Orbis provider names whose handlers write td_retval[1]. Compare that slot
# across runs for these calls, including errors (which may follow a write).
# READ: sce_fork.c:297, FreeBSD sys/kern/sys_pipe.c:543,
# uipc_mqueue.c:1905. Full audit, conditional FreeBSD writers and trace limits:
# docs/research/s32-m2t1-d2-retval.md. OPENPROSPERO does not enable COMPAT_43.
SONY_RETVAL1_WRITERS = frozenset((
    'orbis_fork', 'orbis_vfork', 'orbis_rfork', 'compat10.pipe', 'kmq_timedreceive'))
SONY_RDX_RULE = ('preserved-caller-rdx: compare retval[1] across runs only for '
                 'second-result writers; otherwise require same-run entry RDX')
# READ: jail-tree counters, not per-image numbers: sce_evf.c:137-181,424-429
# and sce_sema.c:96-137,384-388. Open allocates a fresh handle too. Never
# substitute matching integers in unrelated arguments, flags or results.
SONY_HANDLE_CREATORS = {
    'orbis_evf_create': 'evf', 'orbis_evf_open': 'evf',
    'orbis_osem_create': 'osem', 'orbis_osem_open': 'osem',
    'orbis_budget_create': 'budget',
}
SONY_HANDLE_USES = {
    **{f'orbis_evf_{op}': 'evf' for op in
       ('delete', 'close', 'wait', 'trywait', 'set', 'clear', 'cancel')},
    **{f'orbis_osem_{op}': 'osem' for op in
       ('delete', 'close', 'wait', 'trywait', 'post', 'cancel')},
    **{f'orbis_budget_{op}': 'budget' for op in
       ('delete', 'get', 'set', 'get_ptype_of_budget')},
}
SONY_HANDLE_RULE = 'bijective object handles: first successful creation per run and namespace'
# READ: sce_hid.h:7-14,23-26,65; sce_hid.c:827-842. Only registration
# returns its ID in a register; the consumers hide theirs behind a pointer.
SONY_HID_REGISTER = 0x800c4802
SONY_HID_HANDLE_INPUTS = frozenset((
    0x80084803, 0x800c480a, 0x800c480b, 0x800c480d, 0x8030482e,
    0x8010480e))
# READ: sce_ipmi.c:2215-2223. Only an idout creation record establishes a KID;
# never infer a successful create's KID from its first use.
SONY_IPMI_KID_INPUTS = frozenset((
    1, 3, 5, 0x201, 0x202, 0x212, 0x222, 0x400, 0x310, 0x320,
    0x232, 0x520, 0x241, 0x242, 0x243, 0x444, 0x490, 0x491, 0x493,
    0x251, 0x252, 0x253, 0x254, 0x302, 0x464, 0x465, 0x466, 0x467, 0x468))
# sce_ipmi.c:1646-1669: 444 takes a uint32_t directly through arg3;
# reply/get structures place context at +4 (sce_ipmi.h:34-46).
SONY_IPMI_CONTEXT_INPUTS = {0x242: 4, 0x243: 4, 0x444: 0}
# One-based field indices (field zero is the syscall name). Names, kill and
# wake use arg0; rtprio and kill2 use arg1. Other numeric arguments stay exact.
SONY_TID_INPUTS = {
    **dict.fromkeys(('orbis_thr_kill', 'thr_kill', 'thr_wake', 'orbis_thr_set_name',
                     'thr_set_name', 'orbis_thr_suspend_ucontext',
                     'orbis_thr_resume_ucontext', 'orbis_thr_get_ucontext'), 1),
    **dict.fromkeys(('orbis_rtprio_thread', 'rtprio_thread', 'thr_kill2'), 2),
}
# Fixed selectors are syscall-specific, never a general exemption for -1.
# orbis_misc.c:120-141: Orbis kill(-1,0) and set_name(-1,...) adapters;
# FreeBSD kern_thr.c:430-499: kill/kill2 broadcast; kern_resource.c:328
# and sce_thread.c:418: rtprio's zero selects the calling thread.
SONY_TID_SELECTORS = {
    **dict.fromkeys(('orbis_thr_kill', 'thr_kill', 'thr_kill2',
                     'orbis_thr_set_name'), (-1, (1 << 64)-1)),
    **dict.fromkeys(('orbis_rtprio_thread', 'rtprio_thread'), (0,)),
}
# sce_cpuset.c uses the native selector from pinned FreeBSD sys/sys/cpuset.h.
SONY_CPU_WHICH_TIDPID = 9
# Per-image allocator results stay numeric and exact. Tagging prevents the
# existing PID/TID normalizer from changing an accidental integer collision.
SONY_EXACT_HANDLE_RESULTS = frozenset((
    'orbis_namedobj_create', 'orbis_dmem_container', 'open', 'openat', 'accept',
    'dup', 'dup2', 'compat10.pipe', 'socket', 'orbis_socketex', 'kqueue',
    'orbis_kqueueex', 'orbis_shm_open', 'orbis_rdup', 'orbis_blockpool_open', 'kmq_open'))
SONY_EXACT_HANDLE_INPUTS = frozenset((
    'orbis_namedobj_delete', 'dynlib_dlsym', 'dynlib_get_info', 'dynlib_get_info_ex',
    'dynlib_get_info2', 'dynlib_unload_prx', 'dynlib_get_obj_member'))


@dataclass(frozen=True)
class IdOutput:
    name: str
    field: str
    arg: int
    width: int = 4
    offset: int = 0
    indirect: int | None = None  # pointer-sized member of the argument block
    selector: int | None = None
    nullable: bool = False
    policy: str = 'exact'

    def matches(self, entry):
        selector_arg = 1 if self.name == 'orbis_ioctl' else 0
        return (entry[0] == self.name and (self.selector is None or
                entry[selector_arg+1] & 0xffffffff == self.selector))


# READ sources/offsets: docs/research/s32-m2t1-d2-retval.md, fourth pass.
# Only these syscall probes perform pointer reads. Values are private run data.
SONY_ID_OUTPUTS = (
    *(IdOutput('orbis_ipmimgr_call', 'kid', 2, selector=op, policy='ipmi')
      for op in (0, 2, 4)),  # sce_ipmi.c:765,834,840,2248-2250: result + 0
    IdOutput('orbis_ipmimgr_call', 'context', 3, indirect=32, selector=0x241,
             policy='ipmi-context'),  # sce_ipmi.h:27-50; sce_ipmi.c:1586,1617
    IdOutput('orbis_ipmimgr_call', 'control-kid', 3, indirect=16, offset=12,
             selector=0x201, policy='ipmi-use'),  # sce_ipmi.c:1141-1158
    IdOutput('dynlib_load_prx', 'handle', 2),  # sce_dynlib_sys.c:615
    IdOutput('dynlib_get_info_ex', 'handle', 2, offset=0x108),
    IdOutput('dynlib_get_info_ex', 'tls-index', 2, offset=0x10c),
    # sce_dynlib.h:97-98; sce_dynlib_sys.c:803-804,822
    *(IdOutput('socketpair', 'fd', 3, offset=i*4) for i in range(2)),
    *(IdOutput(name, 'semid', 0, width=8) for name in ('ksem_init', 'ksem_open')),
    IdOutput('cpuset', 'cpuset', 0, policy='cpuset'),
    IdOutput('cpuset_getid', 'cpuset', 3, policy='cpuset-use'),
    IdOutput('thr_self', 'tid', 0, width=8, policy='tid'),
    *(IdOutput('orbis_thr_new', field, 0, width=8, indirect=offset,
               nullable=True, policy='tid')
      for field, offset in (('child-tid', 48), ('parent-tid', 56))),
    IdOutput('orbis_ioctl', 'lvd-unit', 2, offset=4, selector=0xc0286d00,
             policy='lvd'),  # sce_lvd.h:7-22; sce_lvd.c:696-713
    *(IdOutput('orbis_ioctl', 'dmem-token', 2, width=8, selector=cmd)
      for cmd in (0xc0288001, 0xc0288010, 0xc0288011)),
    # sce_dmem.h:9-12; sce_dmem.c:432-434. Offset token, never renamed.
)
SONY_ID_ARRAY_LIMIT = 64
SONY_ID_PROBES = frozenset(o.name for o in SONY_ID_OUTPUTS) | {
    'dynlib_get_list', 'dynlib_get_list2', 'recvmsg'}


def _sony_output_specs(entry, thread_origin=False):
    specs = [o for o in SONY_ID_OUTPUTS if o.matches(entry)]
    if entry[0] == 'orbis_thr_new' and thread_origin:
        specs += [IdOutput(entry[0], field, 0, width=8, policy=policy)
                  for field, policy in (('created-tid', 'tid-create'),
                      ('creation-stamp', 'creation-stamp'),
                      ('child-tid-destination', 'destination'),
                      ('parent-tid-destination', 'destination'))]
    return specs


def _sony_impossible_osem_delete(entry):
    # READ: sce_sema.c:116,367,384,429,481: IDs start at 1 and never
    # exceed INT_MAX. syscalls.master:1546-1548 supplies a uint32_t.
    # This is an invalid argument, not an unobserved allocated identity.
    return (entry[0] == 'orbis_osem_delete' and
            (entry[1] == 0 or 1 << 31 <= entry[1] < 1 << 32))


@dataclass(frozen=True)
class Fixture:
    kind: str = "equal"
    signal: int = 0
    trap: tuple = ()                 # XI form, detail (when translator-detected)


FIXTURES = {name: Fixture() for name in (
    "xlate_min", "xlate_regs", "xlate_sig", "xlate_fd", "xlate_stack",
    "xlate_auxv", "xlate_cpuid", "xlate_sreg", "xlate_flags", "xlate_rdtsc", "xlate_mxcsr")}
# ASSUMED until V1: M2t-1 rungs expect A's guest view / host CPU seeding
# and K's PGFLT rule. They deliberately fail with the old span and CPU defaults.
FIXTURES.update({name: Fixture("equal", 11, (5, 4)) for name in
                 ("xlate_band_exec", "xlate_hole_exec")})
FIXTURES.update({name: Fixture("thread") for name in
                 ("xlate_thr", "xlate_thr_churn", "xlate_thr_last")})
FIXTURES.update(xlate_va=Fixture("refused"),
                xlate_sigcatch=Fixture("delivered", 31),
                xlate_trapcatch=Fixture("delivered", 4, (1, 6)))
for _case, _signal, _form, _detail in (
        ("ud2", 4, 1, 6), ("int3", 5, 1, 3), ("int3cd", 5, 2, 3),
        ("int4", 8, 2, 4), ("int41", 10, 2, 0x41), ("int44", 10, 2, 0x44),
        ("de", 8, 1, 0), ("hlt", 10, 3, 0), ("icebp", 5, 1, 1),
        ("int1cd", 10, 2, 1), ("noncanon", 10, 1, 13), ("ss", 10, 1, 12)):
    FIXTURES["xlate_trap_" + _case] = Fixture("equal", _signal, (_form, _detail))
# With A's M2t-1 view, "high" lies in R2: its compiled load faults on the
# host, like rd/wr, and must not produce an XI PGFLT record.
for _case in ("rd", "wr", "ro", "none", "xu", "null", "jnull", "kern", "high"):
    _trap = (5, 4 if _case in {"jnull", "xu"} else 1) if _case in {
        "null", "jnull", "kern", "xu"} else ()
    FIXTURES["xlate_fault_" + _case] = Fixture("equal", 10 if _case in {"ro", "none"} else 11, _trap)
FIXTURES.update(xlate_fault_nx=Fixture("equal", 10, (5, 4)),
                xlate_fetch_read=Fixture("equal", 10, (5, 4)),
                xlate_fetch_unmapped=Fixture("equal", 11, (5, 4)))

# READ: the slice design explicitly needs these native memory/signal operations.
# ASSUMED provisional seed, NOT a measured V1 census. V1 must review additional
# libc/libthr/JIT names and record each addition and reason in op-xe1.26.4.
# MEASURED 2026-11-05 (slice2-v1d census): the translator's own native calls at start-up
# and exit come from FreeBSD libc/libthr, jemalloc and Rust std: __sysctl (libc init),
# _umtx_op/thr_wake/thr_self (locks), clock_gettime, cpuset_getaffinity (CPU count),
# exterrctl (FreeBSD 15 libc), getcontext, getpid, getrandom/minherit (arc4random),
# issetugid, readlink (jemalloc's /etc/malloc.conf), rtprio_thread, sysarch (the
# translator's own TLS base), _exit. None creates descriptors or processes.
# READ: since x86jit pin 979ba53 the code-source publication barrier issues FreeBSD
# membarrier(2) (syscall 584: REGISTER_PRIVATE_EXPEDITED once, then PRIVATE_EXPEDITED;
# x86jit-core/src/process_barrier.rs at the pin; docs/research/s32-m3t4-child.md,
# "Source publication and reports"). It orders the translator's own threads only.
ALLOWED_NATIVE = frozenset({"mmap", "munmap", "mprotect", "madvise",
                            "sigaction", "sigprocmask", "sigaltstack",
                            "__sysctl", "_umtx_op", "thr_wake", "thr_self",
                            "clock_gettime", "cpuset_getaffinity", "exterrctl",
                            "getcontext", "getpid", "getrandom", "minherit",
                            "issetugid", "readlink", "rtprio_thread", "sysarch",
                            "_exit", "thr_new", "thr_exit", "membarrier"})
# READ: since x86jit pin 00400e9 (b6770328) the first code region probes a dual-mapped
# shm_open(SHM_ANON) object (x86jit-cranelift/src/code_memory.rs); XI refuses every
# translator descriptor (sce_xi_decode.c: SYS_shm_open2 571, EPERM, XI_REFUSE_NATIVE_FD 9,
# tag 0) and x86jit falls back to anonymous W^X code memory. c1_embed.rs keeps that
# automatic selection on purpose. MEASURED 2026-11-16 (check 20261116-163405): exactly one
# such refusal per JIT process, none in interpreter-only legs. Exactly this record, at most
# once per process, is the probe; every other refusal still counts as one. A Run is one
# process: _parse requires exactly one XL-PID per run and attributes trace rows by pid
# (rows of any other pid are orphan errors), so the guard in _parse_trace_line, one
# probe per Run, is one probe per pid.
CODE_MEMORY_PROBE = (0, 571, 1, 9)
# READ: stage B uses libthr pthread_create/detach/join and return through its
# trampoline. These additions are provisional until the V4 per-run census.
VIRTUAL = {416: "sigaction", 340: "sigprocmask", 53: "sigaltstack"}

# READ: images/sce.ld and the integer instructions in xlate_*.S. These are
# fixed-layout fixture addresses, not measurements of a native run. The fixture
# build/lint test checks the linked symbols/instructions against these values.
REGS_TLS = 0x404018
# READ: jnull jumps to zero; the instruction-fetch fault RIP is the target,
# not the preceding indirect jump. MEASURED: slice2-v1e-results.log:5811.
PGFLT_RIPS = {'xlate_fault_null': 0x4000ea, 'xlate_fault_jnull': 0,
              'xlate_fault_kern': 0x4000f2,
              'xlate_fault_xu': 0x10000000, 'xlate_fault_nx': 0x404008,
              'xlate_fetch_read': 0x10000000, 'xlate_fetch_unmapped': 0x10000000,
              'xlate_band_exec': XI_AMD64_BAND_LO, 'xlate_hole_exec': XI_AMD64_HOLE_LO}
# ASSUMED native tuples until a VM capture includes trapsignal records.
# READ: FreeBSD sys/amd64/amd64/trap.c:409-492,719-727; sys/vm/vm_fault.c:765-805.
# Sony p_osrel=0 takes SIGBUS/UCODE_PAGEFLT (12) for protection failures,
# while unmapped addresses take SIGSEGV/SEGV_MAPERR. kern_sig.c:2133-2189
# delivers the supplied ksi without rewriting its trap code/address.
NATIVE_SIGNALS = {
    'xlate_trap_ud2': (4, 5, 1, 0x40011c),
    'xlate_trap_int3': (5, 1, 3, 0x40011d),
    'xlate_trap_int3cd': (5, 1, 3, 0x40011e),
    'xlate_trap_int4': (8, 1, 20, 0x40011e),
    'xlate_trap_int41': (10, 3, 9, 0x40011c),
    'xlate_trap_int44': (10, 3, 9, 0x40011c),
    'xlate_trap_de': (8, 2, 18, 0x400120),
    'xlate_trap_hlt': (10, 3, 9, 0x40011c),
    'xlate_trap_icebp': (5, 2, 10, 0x40011d),
    'xlate_trap_int1cd': (10, 3, 9, 0x40011c),
    'xlate_trap_noncanon': (10, 3, 9, 0x400126),
    # READ: FreeBSD sys/amd64/amd64/trap.c:409,450-454: #SS uses RIP.
    'xlate_trap_ss': (10, 2, 27, 0x400126),
    'xlate_trapcatch': (4, 5, 1, 0x40011c),
    'xlate_fault_rd': (11, 1, 12, 0x10000000),
    'xlate_fault_wr': (11, 1, 12, 0x10000000),
    'xlate_fault_xu': (11, 1, 12, 0x10000000),
    'xlate_fault_ro': (10, 12, 12, 0x400124),
    'xlate_fault_nx': (10, 12, 12, 0x404008),
    'xlate_fetch_read': (10, 12, 12, 0x10000000),
    'xlate_fetch_unmapped': (11, 1, 12, 0x10000000),
    'xlate_fault_null': (11, 1, 12, 0),
    'xlate_fault_jnull': (11, 1, 12, 0),
    'xlate_fault_kern': (11, 1, 12, 0xffff800000000000),
    'xlate_fault_high': (11, 1, 12, 0x200000000000),
    'xlate_band_exec': (11, 1, 12, XI_AMD64_BAND_LO),
    'xlate_hole_exec': (11, 1, 12, XI_AMD64_HOLE_LO),
}
# MEASURED: 20261105-141006/orbis/results.log:38448-38474, both native runs.
# READ: QEMU 11.1.2 target/i386/tcg/system/excp_helper.c:588-597 raises
# EXCP0D_GPF for noncanonical addresses without distinguishing SS references.
TCG_SS_SIGNAL = (10, 3, 9, 0x400126)

# Real CTF members, not the ksi_signo/si_trapno preprocessor macros.
_PRED = 'strstr(execname, "xlate_") == execname && execname != "xlate_bench"'
_ALL = 'strstr(execname, "xlate_") == execname'
_HEAD = 'printf("%d %d %d '
_TAIL = ', pid, tid, timestamp'


def _clause(probe, event, fmt, args, predicate=_PRED):
    return (f'{probe} /{predicate}/ {{ ' + _HEAD + event + ' ' + fmt + r'\n"'
            + _TAIL + (', ' + args if args else '') + '); }')


DTRACE = '\n'.join([
    'BEGIN { printf("XL-READY\\n"); }',
    # Fetch initializes this slot from raw RDX before the entry probe, even
    # for zero-argument calls and XI. Decoded arg2 may be absent or narrowed.
    _clause('syscall:orbis::entry', 'entry', '%s 0x%x 0x%x 0x%x 0x%x 0x%x 0x%x 0x%x',
            'probefunc, arg0, arg1, arg2, arg3, arg4, arg5, '
            'curthread->td_uretoff.tdu_retval[1]'),
    _clause('syscall:orbis::return', 'return', '%s 0x%x 0x%x %d',
            'probefunc, curthread->td_uretoff.tdu_retval[0], '
            'curthread->td_uretoff.tdu_retval[1], errno'),
    _clause('orbis:::nosys', 'nosys', '%d 0x%x', 'arg0, arg1'),
    _clause('fbt:kernel:trapsignal:entry', 'signal', '%d %d %d 0x%x',
            '((struct ksiginfo *)arg1)->ksi_info.si_signo, ((struct ksiginfo *)arg1)->ksi_info.si_code, '
            '((struct ksiginfo *)arg1)->ksi_info._reason._fault._trapno, (uint64_t)((struct ksiginfo *)arg1)->ksi_info.si_addr'),
    f'syscall:freebsd::entry /{_ALL}/ {{ @nat[pid, probefunc] = count(); }}',
    _clause('syscall:freebsd:mmap:return', 'mmap', '0x%x %d',
            'curthread->td_uretoff.tdu_retval[0], errno', _ALL),
    _clause('sce:xi::register-process', 'xi register-process', '%d', 'arg0', _ALL),
    _clause('sce:xi::report', 'xi report', '%d 0x%x 0x%x 0x%x',
            'arg0, arg1, arg2, arg3', _ALL),
    _clause('sce:xi::refused', 'xi refused', '0x%x %d %d %d',
            'arg0, arg1, arg2, arg3', _ALL),
    _clause('sce:xi::contained', 'xi contained', '%d %d 0x%x', 'arg0, arg1, arg2', _ALL),
    _clause('sce:xi::trap', 'xi trap', '%d %d 0x%x %d', 'arg0, arg1, arg2, arg3', _ALL),
    _clause('sce:xi::virtual', 'xi virtual', '%d', 'arg0', _ALL),
    _clause('proc:::exit', 'exit', '%d', 'args[0]', _ALL),
    'syscall:orbis:getpid:entry /execname == "xlate_bench"/ '
    '{ @b_first[pid] = min(timestamp); @b_last[pid] = max(timestamp); @b_n[pid] = count(); }',
    'END { printa("%d native %s %@d\\n", @nat); '
    'printa("%d bench %@d %@d %@d\\n", @b_first, @b_last, @b_n); }',
])

def _sony_id_dtrace(sony='strstr(execname, "xlate_lk_") == execname'):
    """Generate bounded, syscall-specific reads; never dump an output buffer.

    D has no loop on our FreeBSD baseline. Unroll variable arrays/control
    walking with a hard limit and an explicit overflow record, never truncate
    silently. Nested pointers/counts/ancillary headers are routing metadata;
    payload reads are exactly one 4/8-byte ID, not a structure or user data.
    """
    clauses = [_clause('proc:::exec-success', 'idout', '- version 0 2', '', sony)]

    def action(probe, pred, body):
        clauses.append(f'{probe} /{sony} && ({pred})/ {{ {body} }}')

    def emit(field, slot, value):
        return ('printf("%d %d %d idout %s ' + field + ' %d 0x%x\\n", '
                'pid, tid, timestamp, probefunc, ' + str(slot) + ', ' + value + ');')

    def read(pointer, width):
        return f'*(uint{width*8}_t *)copyin({pointer}, {width})'

    for name in sorted(SONY_ID_PROBES):
        specs = [o for o in SONY_ID_OUTPUTS if o.name == name]
        selectors = sorted({o.selector for o in specs if o.selector is not None})
        selector_arg = 1 if name == 'orbis_ioctl' else 0
        selected = (' || '.join(f'(arg{selector_arg} & 0xffffffff) == {s}'
                               for s in selectors) if selectors else '1')
        entry, ret = f'syscall:orbis:{name}:entry', f'syscall:orbis:{name}:return'
        action(entry, '1', 'self->xo_active = 0;')
        action(entry, selected, 'self->xo_active = 1; ' + ' '.join(
            f'self->xo_a{i} = arg{i};' for i in range(6)))
        if name == 'orbis_thr_new':
            action(entry, '1', 'self->xo_birth = 0; self->xo_birth_stamp = 0; '
                   'self->xo_child = 0; self->xo_parent = 0;')
        ok = 'self->xo_active && errno == 0'
        action(ret, ok, emit('begin', 0, '0'))
        if name == 'orbis_thr_new':
            # Kernel-owned initializer arguments, before the child is runnable.
            # A missing FBT probe (-Z) must produce an explicit evidence failure.
            action(ret, ok + ' && self->xo_birth == 0', emit('overflow', 0, '0'))
            for field, var in (('created-tid', 'birth'), ('creation-stamp', 'birth_stamp'),
                               ('child-tid-destination', 'child'),
                               ('parent-tid-destination', 'parent')):
                action(ret, ok, emit(field, 0, f'self->xo_{var}'))
        for output in specs:
            pred = ok
            if output.selector is not None:
                pred += f' && (self->xo_a{selector_arg} & 0xffffffff) == {output.selector}'
            pointer = f'self->xo_a{output.arg}'
            if output.indirect is not None:
                pointer = read(f'{pointer} + {output.indirect}', 8)
            if name == 'orbis_thr_new':
                # kern_thr_new zero-fills members absent from short param_size.
                # Never read beyond that input extent. A partially supplied
                # pointer needs more evidence than this full-member decoder.
                action(ret, pred, 'self->xo_ptr = 0;')
                action(ret, pred + f' && self->xo_a1 > {output.indirect} && '
                       f'self->xo_a1 < {output.indirect+8}', emit('overflow', 0, '0'))
                # Use the kernel's original destination, not a mutable reread
                # of the userspace param block after the child starts running.
                var = 'child' if output.field == 'child-tid' else 'parent'
                action(ret, pred + f' && self->xo_a1 >= {output.indirect+8}',
                       f'self->xo_ptr = self->xo_{var};')
            else:
                action(ret, pred, f'self->xo_ptr = {pointer};')
            slot = output.offset // 4 if output.field == 'fd' else 0
            if output.nullable:
                action(ret, pred + ' && self->xo_ptr == 0', emit(output.field, -1, '0'))
                pred += ' && self->xo_ptr != 0'
            action(ret, pred, emit(output.field, slot,
                                  read(f'self->xo_ptr + {output.offset}', output.width)))

        if name in ('dynlib_get_list', 'dynlib_get_list2'):
            # sce_dynlib_sys.c:701-709: size_t count, int handles[count].
            action(ret, ok, f'self->xo_count = {read("self->xo_a2", 8)}; '
                   + emit('count', 0, 'self->xo_count'))
            for i in range(SONY_ID_ARRAY_LIMIT):
                action(ret, ok + f' && self->xo_count > {i} && self->xo_a1 > {i}',
                       emit('handle', i, read(f'self->xo_a0 + {i*4}', 4)))
            action(ret, ok + f' && (self->xo_count > {SONY_ID_ARRAY_LIMIT} || '
                   'self->xo_count > self->xo_a1)', emit('overflow', 0, '0'))

        if name == 'recvmsg':
            # FreeBSD sys/sys/socket.h:442-450,494-498,561-587 (amd64).
            # msg_control/+32 is an input pointer; msg_controllen/+40 is output.
            # Walk at most 64 headers/FDs, skipping all non-SCM_RIGHTS data.
            action(ret, ok, f'self->xo_ptr = {read("self->xo_a1 + 32", 8)}; '
                   f'self->xo_left = {read("self->xo_a1 + 40", 4)}; '
                   'self->xo_fds = 0; self->xo_index = 0; self->xo_skip = 0;')
            for _ in range(SONY_ID_ARRAY_LIMIT):
                # Each step consumes either one header or one ID. Snapshot
                # the branch so a newly read header cannot consume a second step.
                action(ret, ok, 'self->xo_header = self->xo_fds == 0; self->xo_valid = 0;')
                header = ok + ' && self->xo_header && self->xo_left >= 12'
                action(ret, header,
                       f'self->xo_len = {read("self->xo_ptr", 4)}; '
                       f'self->xo_level = {read("self->xo_ptr + 4", 4)}; '
                       f'self->xo_type = {read("self->xo_ptr + 8", 4)}; '
                       'self->xo_valid = self->xo_len >= 16 && self->xo_len <= self->xo_left;')
                valid = ok + ' && self->xo_header && self->xo_valid'
                rights = 'self->xo_level == 65535 && self->xo_type == 1'
                action(ret, valid + f' && ({rights})',
                       'self->xo_fds = (self->xo_len - 16) / 4; '
                       'self->xo_skip = ((self->xo_len + 7) & ~7) - 16 - self->xo_fds * 4; '
                       'self->xo_ptr += 16; self->xo_left -= 16;')
                action(ret, valid + f' && !({rights})',
                       'self->xo_ptr += (self->xo_len + 7) & ~7; '
                       'self->xo_left = self->xo_left > ((self->xo_len + 7) & ~7) ? '
                       'self->xo_left - ((self->xo_len + 7) & ~7) : 0;')
                action(ret, header + ' && !self->xo_valid',
                       emit('overflow', 0, '0') + ' self->xo_left = 0;')
                fd = ok + ' && !self->xo_header && self->xo_fds > 0'
                action(ret, fd, emit('fd', 'self->xo_index', read('self->xo_ptr', 4))
                       + ' self->xo_index++; self->xo_fds--; self->xo_ptr += 4; self->xo_left -= 4;')
                action(ret, ok + ' && self->xo_fds == 0 && self->xo_skip > 0',
                       'self->xo_ptr += self->xo_skip; '
                       'self->xo_left = self->xo_left > self->xo_skip ? '
                       'self->xo_left - self->xo_skip : 0; self->xo_skip = 0;')
            action(ret, ok + ' && (self->xo_fds > 0 || self->xo_left >= 12)',
                   emit('overflow', 0, '0'))
            action(ret, ok, emit('count', 0, 'self->xo_index'))

        action(ret, ok, emit('end', 0, '0'))
        # Clear all thread-local state on *every* return, including failures.
        action(ret, '1', ' '.join(f'self->xo_{var} = 0;' for var in
               ('active', *(f'a{i}' for i in range(6)), 'ptr', 'count', 'left',
                'fds', 'index', 'skip', 'header', 'len', 'level', 'type', 'valid',
                'birth', 'birth_stamp', 'child', 'parent')))

    # sce_thread.c:263-299, sce_xi.c:813: both callbacks run on the
    # creator, with the child's thread and kernel-owned sce_thr_init argument.
    for callback in ('sce_thr_init', 'sce_thr_adopt_init'):
        probe = f'fbt::{callback}'
        action(probe + ':entry', 'self->xo_active',
               'self->xo_init = arg1; self->xo_newtd = arg0;')
        success = 'arg1 == 0' if callback == 'sce_thr_init' else '1'
        action(probe + ':return', f'self->xo_active && self->xo_init && ({success})',
               'self->xo_birth = ((struct thread *)self->xo_newtd)->td_tid; '
               'self->xo_birth_stamp = timestamp; '
               'self->xo_child = (uintptr_t)((struct sce_thr_init *)self->xo_init)->param.child_tid; '
               'self->xo_parent = (uintptr_t)((struct sce_thr_init *)self->xo_init)->param.parent_tid;')
        action(probe + ':return', '1', 'self->xo_init = 0; self->xo_newtd = 0;')

    for op, offset in SONY_IPMI_CONTEXT_INPUTS.items():
        clauses.append(_clause('syscall:orbis:orbis_ipmimgr_call:entry', 'idin',
                       'orbis_ipmimgr_call context 0 0x%x',
                       read(f'arg3 + {offset}', 4), sony + f' && (arg0 & 0xffffffff) == {op}'))

    # Native thr_exit does not return. Both exit paths attempt suword(state,1)
    # immediately before kern_umtx_wake(td,state,INT_MAX,0). Observe only that
    # wake's successful return, with the original exit destination and exact
    # post-write word; this is memory evidence, not proof suword succeeded.
    action('syscall:orbis:thr_exit:entry', '1', 'self->xo_exit = arg0; self->xo_exit_wake = 0;')
    action('fbt::kern_umtx_wake:entry',
           'self->xo_exit && arg1 == self->xo_exit && arg2 == 2147483647 && arg3 == 0',
           'self->xo_exit_wake = 1;')
    action('fbt::kern_umtx_wake:return', 'self->xo_exit_wake && arg1 == 0',
           'printf("%d %d %d idwrite thr_exit state 0x%x 0x%x\\n", '
           'pid, tid, timestamp, self->xo_exit, '
           + read('self->xo_exit', 8) + ');')
    action('fbt::kern_umtx_wake:return', 'self->xo_exit_wake',
           'self->xo_exit_wake = 0; self->xo_exit = 0;')
    action('syscall:orbis:thr_exit:return', '1', 'self->xo_exit = 0;')
    return '\n'.join(clauses)


def _sony_lazy_dtrace():
    sony = 'execname == "xlate_lk_lazy"'
    return '\n'.join([
        f'fbt::sce_dynlib_lazy_miss:entry /{sony}/ '
        '{ self->xl_lazy = 1; self->xl_handle = arg1; self->xl_ordinal = arg2; }',
        _clause('fbt::sce_xi_guest_rip:return', 'lazy-rip', '0x%x 0x%x',
                'arg1, curthread->td_frame->tf_rip', sony + ' && self->xl_lazy'),
        _clause('fbt::sce_dynlib_lazy_miss:return', 'lazy-result', '0x%x 0x%x %d',
                'self->xl_handle, self->xl_ordinal, arg1', sony + ' && self->xl_lazy'),
        f'fbt::sce_dynlib_lazy_miss:return /{sony}/ '
        '{ self->xl_lazy = 0; self->xl_handle = 0; self->xl_ordinal = 0; }',
    ])


DTRACE_SONY = DTRACE + '\n' + _clause(
    'proc:::exec-success', 'exec', '', '',
    'strstr(execname, "xlate_lk_") == execname') + '\n' + _sony_id_dtrace() + '\n' + _sony_lazy_dtrace()

# One command constant, shared by planning and execution. A single DTrace session
# covers the group. Bench XI/census records are included, but its syscall stream
# is aggregated to avoid 100,000 per-call records.
XLATE = r'''
cd /root/orbis
# READ: setup loads systrace_orbis/sdt, creating /dev/dtrace without fbt.
# -Z accepts absent probes, so explicitly load the required trap provider.
if kldload -n fbt; then :; else
    echo 'XL-ERROR: cannot load fbt; trapsignal evidence unavailable' >&2
    exit 1
fi
xl_core=$(sysctl -n kern.coredump) || exit 1
# Preserve trailing manifest newlines; sysctl itself appends one newline.
xl_manifest=$(sysctl -n debug.sce_xlate.exec_manifest && printf '.') || exit 1
xl_manifest=${xl_manifest%.}; xl_manifest=${xl_manifest%?}
xl_match=$(sysctl -n debug.sce_xlate.match) || exit 1
xl_translator=$(sysctl -n debug.sce_xlate.translator) || exit 1
xl_v3=1
xl_flags=$(sysctl -n debug.sce_xlate.start_flags 2>/dev/null) || xl_v3=0
xl_delivery=$(sysctl -n debug.sce_xlate.guest_signals) || exit 1
xl_dt=
xl_bounded_stop() {
    xl_target=$1
    kill -TERM "$xl_target" 2>/dev/null
    ( sleep 5; kill -KILL "$xl_target" 2>/dev/null ) & xl_watchdog=$!
    if wait "$xl_target"; then xl_stop_status=0; else xl_stop_status=$?; fi
    kill -TERM "$xl_watchdog" 2>/dev/null
    wait "$xl_watchdog" 2>/dev/null
    return "$xl_stop_status"
}
xl_cleanup() {
    xl_cleanup_status=0
    if [ -n "$xl_runner" ]; then
        pkill -TERM -P "$xl_runner" 2>/dev/null
        xl_bounded_stop "$xl_runner" || xl_cleanup_status=1
        xl_runner=
    fi
    if [ -n "$xl_sampler" ]; then
        xl_bounded_stop "$xl_sampler" || xl_cleanup_status=1
        xl_sampler=
    fi
    if [ -n "$xl_dt" ]; then
        xl_bounded_stop "$xl_dt" || xl_cleanup_status=1
        xl_dt=
    fi
    sysctl "debug.sce_xlate.exec_manifest=$xl_manifest" >/dev/null || xl_cleanup_status=1
    sysctl "debug.sce_xlate.match=$xl_match" >/dev/null || xl_cleanup_status=1
    sysctl "debug.sce_xlate.translator=$xl_translator" >/dev/null || xl_cleanup_status=1
    if [ "$xl_v3" = 1 ]; then
        sysctl "debug.sce_xlate.start_flags=$xl_flags" >/dev/null || xl_cleanup_status=1
    fi
    sysctl "debug.sce_xlate.guest_signals=$xl_delivery" >/dev/null || xl_cleanup_status=1
    sysctl "kern.coredump=$xl_core" >/dev/null || xl_cleanup_status=1
    return "$xl_cleanup_status"
}
trap 'xl_cleanup' EXIT
trap 'exit 1' HUP INT TERM
sysctl debug.sce_xlate.guest_signals=0 kern.coredump=0 debug.sce_xlate.match= >/dev/null || exit 1
if [ "$xl_v3" = 1 ]; then
    sysctl debug.sce_xlate.start_flags=0 debug.sce_xlate.translator=/root/orbis/orbis-xlate >/dev/null || exit 1
fi
rm -f /tmp/xl.dt /tmp/xl.err /tmp/xl-run
''' + 'printf "%s\\n" ' + shlex.quote(DTRACE) + ''' > /tmp/xl.d || exit 1
''' + r'''dtrace -Z -q -o /tmp/xl.dt -s /tmp/xl.d 2>/tmp/xl.err & xl_dt=$!
xl_i=0
until grep -q XL-READY /tmp/xl.dt 2>/dev/null || [ "$xl_i" -ge 120 ]; do sleep 1; xl_i=$((xl_i+1)); done
echo xl-waited=$xl_i
echo xl-v3=$xl_v3
xl_run() {
    xl_fixture=$1; xl_mode=$2
    xl_destination=translated
    case "$xl_mode" in native1|native2) xl_destination=native-oracle ;; esac
    xl_row=$(printf '%s\t/jails/sony/root/orbis/%s' "$xl_destination" "$xl_fixture") || exit 1
    sysctl "debug.sce_xlate.exec_manifest=$xl_row" >/dev/null || exit 1
    # MEASURED: a signalled timeout can abandon a FreeBSD sh function/loop.
    # Wait on an asynchronous subshell so the driver sees a builtin's status.
    # The exec shell writes its PID before entering jexec, even on fatal delivery.
    : > /tmp/xl-run
    xl_timeout=20
    if [ "$xl_fixture" = xlate_thr_churn ]; then xl_timeout=180; fi
    # MEASURED: XI v5 lifecycle polling reaches only ~70k/100k bench calls
    # in 20s on TCG. Allow the full loop and 1000-block compile proxy to finish.
    case "$xl_fixture:$xl_mode" in xlate_bench:xlate|xlate_bench:fp) xl_timeout=60 ;; esac
    ( timeout -k 2 "$xl_timeout" sh -c 'printf "XL-PID %s %s %s\n" "$1" "$2" "$$"; exec proccontrol -m aslr -s disable jexec -d "$PWD" sony "./$1"' sh "$xl_fixture" "$xl_mode" ) <&0 > /tmp/xl-run &
    xl_runner=$!
    xl_sampler=
    if [ "$xl_fixture" = xlate_thr_churn ]; then
        # Authored stdout checkpoints precede one-second sleeps. Attribute all
        # three ps samples to this PID/mode, never to another fixture run.
        (
            xl_point=1
            while kill -0 "$xl_runner" 2>/dev/null && [ "$xl_point" -le 3 ]; do
                xl_marks=$(grep -c '^RSS$' /tmp/xl-run 2>/dev/null) || xl_marks=0
                if [ "$xl_marks" = "$xl_point" ]; then
                    xl_pid=$(awk 'NR == 1 {print $4}' /tmp/xl-run)
                    xl_rss=$(ps -o rss= -p "$xl_pid" | tr -d ' ')
                    echo XL-RSS "$xl_fixture" "$xl_mode" "$xl_pid" "$xl_point" "$xl_rss"
                    xl_point=$((xl_point+1))
                fi
                sleep 0.05
            done
        ) > /tmp/xl-rss & xl_sampler=$!
    fi
    if wait "$xl_runner"; then xl_status=0; else xl_status=$?; fi
    xl_runner=
    if [ -n "$xl_sampler" ]; then
        wait "$xl_sampler"
        cat /tmp/xl-rss
        xl_sampler=
    fi
    head -n 1 /tmp/xl-run
    echo XL-OUT-BEGIN "$xl_fixture" "$xl_mode"
    tail -n +2 /tmp/xl-run | od -An -tx1 -v
    echo XL-OUT-END "$xl_fixture" "$xl_mode"
    echo XL-STATUS "$xl_fixture" "$xl_mode" "$xl_status"
    sysctl "debug.sce_xlate.exec_manifest=$xl_manifest" >/dev/null || exit 1
}
for xl_fixture in ''' + ' '.join(FIXTURES) + r'''; do
    sysctl debug.sce_xlate.match= >/dev/null || exit 1
    xl_run "$xl_fixture" native1
    xl_run "$xl_fixture" native2
    if [ "$xl_v3" = 1 ]; then
        sysctl "debug.sce_xlate.match=$xl_fixture" >/dev/null || exit 1
        case "$xl_fixture" in
            xlate_sigcatch|xlate_trapcatch) sysctl debug.sce_xlate.guest_signals=1 >/dev/null || exit 1 ;;
        esac
        xl_run "$xl_fixture" xlate
        sysctl debug.sce_xlate.guest_signals=0 >/dev/null || exit 1
    fi
done
if [ "$xl_v3" = 1 ]; then
    sysctl debug.sce_xlate.match=xlate_min debug.sce_xlate.start_flags=2 >/dev/null || exit 1
    xl_run xlate_min selftest
    sysctl debug.sce_xlate.match= debug.sce_xlate.start_flags=0 >/dev/null || exit 1
    xl_run xlate_bench native1
    sysctl debug.sce_xlate.match=xlate_bench >/dev/null || exit 1
    xl_run xlate_bench xlate
    sysctl debug.sce_xlate.start_flags=4 >/dev/null || exit 1
    xl_run xlate_bench fp
fi
sleep 1
xl_bounded_stop "$xl_dt"
echo xl-dtrace-rc=$?
xl_dt=
echo XL-TRACE-BEGIN
cat /tmp/xl.dt
echo XL-TRACE-END
cat /tmp/xl.err
xl_cleanup
echo xl-cleanup-rc=$?
trap - EXIT
'''.rstrip()


def xlate_sony(image):
    """One independently captured, 300-second-per-leg firmware trace."""
    _need(image in SONY_IMAGES, 'unknown Sony test image')
    # Share the proven cleanup and xl_run without changing the fixture script.
    setup = XLATE.split('for xl_fixture in ', 1)[0]
    setup = setup.replace(shlex.quote(DTRACE), shlex.quote(DTRACE_SONY), 1)
    setup = setup.replace('xl_timeout=20\n', 'xl_timeout=300\n', 1)
    executable, *arguments = SONY_COMMANDS[image]
    setup = setup.replace('sony "./$1"', 'sony "./$3"' + ''.join(' ' + shlex.quote(a) for a in arguments), 1)
    setup = setup.replace('sh "$xl_fixture" "$xl_mode"',
                          'sh "$xl_fixture" "$xl_mode" ' + shlex.quote(executable), 1)
    # Lazy modes share one vnode; the mode label is never a destination path.
    setup = setup.replace('"$xl_destination" "$xl_fixture"',
                          '"$xl_destination" ' + shlex.quote(executable), 1)
    if executable == 'xlate_lk_lazy':
        # Generated from this build's own static translator PT_LOAD headers.
        setup += 'cat /root/orbis/orbis-xlate.text || exit 1\n'
        # A provider left over from an earlier staging run invalidates admission.
        setup += ('for p in /root/orbis/dynlib/m2t3absent* /system/common/lib/m2t3absent* '
                  '/system/priv/lib/m2t3absent*; do test ! -e "$p" || exit 1; done\n')
    finish = XLATE.rsplit('\nsleep 1\n', 1)[1]
    body = r'''
xl_la57=$(sysctl -n vm.pmap.la57) || exit 1
xl_lower=$(sysctl -n hw.lower_amd64_sharedpage) || exit 1
echo xl-layout "$xl_la57" "$xl_lower"
sysctl debug.sce_xlate.match= >/dev/null || exit 1
''' + f'xl_run {image} native1\nxl_run {image} native2\n'
    if image in SONY_TRANSLATED:
        body += f'''if [ "$xl_v3" = 1 ]; then
    sysctl debug.sce_xlate.match={executable} >/dev/null || exit 1
    xl_run {image} xlate
fi
'''
    # Snapshot before printing the (potentially large) trace. The msgbuf is only
    # supplemental: xi_report's kernel logging is rate limited, whereas SDT
    # records every report. Keep the tail bounded and in this image's raw output.
    capture_kernel = r'''
dmesg -a > /tmp/xl.klog 2>&1
echo xl-kernel-rc=$?
echo XL-KERNEL-BEGIN
tail -n 80 /tmp/xl.klog
echo XL-KERNEL-END
'''
    script = setup + body + capture_kernel + '\nsleep 1\n' + finish
    # Shared bounded TERM shutdown flushes DTrace even when the noninteractive
    # shell's asynchronous commands inherit SIGINT ignored.
    return script


@dataclass
class Run:
    fixture: str
    mode: str
    pid: int
    stdout: bytes = b''
    status: int = -1
    events: list = field(default_factory=list)
    native: dict = field(default_factory=dict)
    bench: tuple = ()
    rss: dict = field(default_factory=dict)
    host_text: tuple = ()
    lazy_diagnostics: tuple = ()
    host_arch: str = "amd64"

    def rows(self, kind):
        return [(tid, stamp, fields) for tid, stamp, event, fields in
                _record_order(self) if event == kind]


def _record_order(run, events=None):
    rows = run.events if events is None else events
    # Sony captures retain each thread's recorded order. Interleaving between
    # threads proves no ordering: DTrace timestamp reads a per-CPU TSC.
    return rows if run.fixture in (*SONY_IMAGES, *M3_IMAGES) else sorted(rows, key=lambda r: r[1])


def _need(condition, why):
    if not condition:
        raise ValueError(why)


def _number(word):
    return int(word, 16 if word.lower().startswith(('0x', '-0x')) else 10)


def _parse(out, *, integrity_errors=None, arch="amd64"):
    _need(arch in ("amd64", "arm64"), "unknown capture host architecture")
    failure = re.search(r'^XL-ERROR: (.+)$', out, re.M)
    if failure:
        raise ValueError(f'XLATE setup failed: {failure[1]}')
    def single(pattern, why):
        matches = re.findall(pattern, out, re.M)
        _need(len(matches) == 1, why)
        return matches[0]
    v2 = int(single(r'^xl-v3=([01])$', 'expected one xl-v3 marker'))
    _need(int(single(r'^xl-waited=(\d+)$', 'missing ready wait')) < 120, 'DTrace ready timeout')
    for key in ('dtrace', 'cleanup'):
        valid = single(rf'^xl-{key}-rc=(\d+)$', f'missing {key} status') == '0'
        if not valid and integrity_errors is not None:
            integrity_errors.append(f'M3 {key} failed')
        else:
            _need(valid, f'{key} failed')
    valid = not re.search(r'^dtrace:.*\b(?:drops?|error|fault|invalid|aborted|failed)\b', out,
                          re.M | re.I)
    if not valid and integrity_errors is not None:
        integrity_errors.append('M3 DTrace error or dropped records')
    else:
        _need(valid, 'DTrace error or dropped records')
    trace = single(r'^XL-TRACE-BEGIN\n([\s\S]*?)^XL-TRACE-END$', 'expected one trace marker pair')
    _need(out.splitlines().count('XL-TRACE-BEGIN') == 1
          and out.splitlines().count('XL-TRACE-END') == 1, 'duplicate trace markers')
    _need(trace.splitlines().count('XL-READY') == 1, 'trace missing ready line')
    # Keep per-run marker parsing independent of the large churn trace. This
    # also avoids scanning/splitting every syscall line for each stdout marker.
    before, _, tail = out.partition('XL-TRACE-BEGIN\n')
    _, _, after = tail.partition('XL-TRACE-END')
    out = before + after
    runs, by_pid, errors = {}, {}, {}
    identities = defaultdict(list)
    for name, mode, pid in re.findall(r'^XL-PID (\w+) (\w+) (\d+)$', out, re.M):
        identities[name, mode].append(int(pid))
    # An output/status marker still names the run when XL-PID was lost.
    for name, mode in re.findall(r'^XL-(?:OUT-BEGIN|OUT-END|STATUS) (\w+) (\w+)\b', out, re.M):
        identities[name, mode]
    for (name, mode), pids in identities.items():
        _need(name in FIXTURES or name in SONY_IMAGES or name in M3_IMAGES or name == 'xlate_bench', f'unknown fixture {name}')
        modes = {'native1', 'xlate', 'fp'} if name == 'xlate_bench' else {'native1', 'native2', 'xlate'}
        if name in M3_IMAGES:
            modes = set(m3_modes(name))
        if name == 'xlate_min':
            modes.add('selftest')
        _need(mode in modes, f'{name}: unknown run mode {mode}')
        try:
            _need(bool(pids), 'missing XL-PID')
            _need(len(pids) == 1, 'duplicate run identity')
            run = Run(name, mode, pids[0], host_arch=arch)
            runs[name, mode] = run
            if run.pid in by_pid:
                other = by_pid[run.pid]
                errors[other.fixture, other.mode] = 'duplicate run identity'
                raise ValueError('duplicate run identity')
            by_pid[run.pid] = run
            blob = single(rf'^XL-OUT-BEGIN {name} {mode}\n([\s\S]*?)^XL-OUT-END {name} {mode}$',
                          'missing/duplicate stdout markers')
            _need(out.splitlines().count(f'XL-OUT-BEGIN {name} {mode}') == 1
                  and out.splitlines().count(f'XL-OUT-END {name} {mode}') == 1,
                  'missing/duplicate stdout markers')
            _need(re.fullmatch(r'(?:\s*[0-9a-fA-F]{2})*\s*', blob) is not None, 'invalid stdout hex')
            run.stdout = bytes.fromhex(blob)
            run.status = int(single(rf'^XL-STATUS {name} {mode} (\d+)$', 'missing/duplicate status'))
        except ValueError as error:
            errors[name, mode] = str(error)
    for name, mode, pid, point, value in re.findall(
            r'^XL-RSS (\w+) (\w+) (\d+) ([123]) (\d+)$', out, re.M):
        key = name, mode
        if key not in runs:
            errors[key] = 'RSS without run identity'
            continue
        point, value = int(point), int(value)
        if (int(pid) != runs[key].pid or point in runs[key].rss or value <= 0
                or name != 'xlate_thr_churn'):
            errors[key] = 'malformed/duplicate RSS evidence'
        runs[key].rss[point] = value
    trace_rows = defaultdict(list)
    for line in trace.splitlines():
        if not line.strip() or line == 'XL-READY':
            continue
        words = line.split()
        _need(words[0].isdigit(), f'malformed trace: {line}')
        trace_rows[int(words[0])].append(line)
    for pid, lines in trace_rows.items():
        if pid not in by_pid:
            # Never attach orphan evidence as a successful run. Only name its
            # failure when the missing identity is unambiguous. In the abandoned
            # loop case, later fixtures never started; the last native pair did.
            translated = any(' xi ' in line or ' native ' in line for line in lines)
            candidates = {key for key, pids in identities.items()
                          if (not pids or all(p not in trace_rows for p in pids))
                          and (not translated or key[1] not in ('native1', 'native2'))}
            if not candidates:
                modes = ('native1', 'native2', 'xlate') if v2 else ('native1', 'native2')
                candidates = {(name, mode) for name in (*FIXTURES, *SONY_IMAGES) for mode in modes
                              if (not translated or mode == 'xlate') and (name, mode) not in identities
                              and any(n == name for n, _ in identities)}
            reason = f'orphan trace pid {pid}'
            if len(candidates) == 1:
                key = next(iter(candidates))
                missing = 'XL-PID does not match trace' if identities.get(key) else 'missing XL-PID'
                errors[key] = f'{errors.get(key, missing)}; {reason}'
            else:
                errors[None, None] = f'{reason}: cannot attribute to one fixture/mode'
            continue
        run = by_pid[pid]
        try:
            for line in lines:
                _parse_trace_line(run, line)
        except (ValueError, IndexError) as error:
            errors[run.fixture, run.mode] = str(error)
    _need(bool(identities), 'no fixture runs')
    return bool(v2), runs, errors


def _parse_trace_line(run, line):
    words = line.split()
    _need(len(words) >= 2, f'malformed trace: {line}')
    if words[1] == 'native':
        _need(len(words) == 4 and int(words[3]) > 0 and words[2] not in run.native,
              f'malformed/duplicate census: {line}')
        run.native[words[2]] = int(words[3])
        return
    if words[1] == 'bench':
        _need(run.fixture == 'xlate_bench' and len(words) == 5 and not run.bench,
              'malformed/duplicate bench aggregate')
        run.bench = tuple(map(int, words[2:]))
        return
    _need(len(words) >= 4, f'malformed trace: {line}')
    tid, stamp = map(int, words[1:3])
    event, fields = words[3], words[4:]
    if event == 'm3-unit':
        _need(len(fields) == 3, 'M3 malformed forced region unit')
        unit = tuple(map(_number, fields))
        entry, host, size = unit
        _need(0 < entry < 2**64 and 0 < host < 2**64 and
              0 < size < 2**32 and host + size <= 2**64, 'M3 invalid compiled unit')
        run.events.append((tid, stamp, event, unit))
        return
    if event == 'm3':
        run.events.append((tid, stamp, event, _m3_parse_record(fields)))
        return
    if event == 'xi':
        _need(bool(fields), 'missing XI event')
        event, fields = 'xi ' + fields[0], fields[1:]
    sizes = {'entry': 7, 'return': 4, 'idout': 4, 'idin': 4, 'idwrite': 4,
             'nosys': 2, 'signal': 4, 'mmap': 2, 'fatal-site': 1,
             'exit': 1, 'exec': 0, 'lazy-rip': 2, 'lazy-result': 3,
             'xi register-process': 1, 'xi report': 4,
             'xi refused': 4, 'xi contained': 3, 'xi trap': 4, 'xi virtual': 1}
    # Seven-field entries are legacy captures without raw RDX. Retain that
    # distinction so their evidence gaps are named in the Sony verdict.
    _need(event in sizes and (len(fields) == sizes[event]
          or event == 'entry' and len(fields) == 8), f'malformed trace: {line}')
    _need(event != 'fatal-site' or (run.fixture in M3_IMAGES
          and _m3_cells(run.fixture)[0].fatal_signal == 11), 'M3 unexpected fatal trap site')
    if event in ('idout', 'idin', 'idwrite'):
        _need(re.fullmatch(r'[a-z][a-z0-9-]*', fields[1]) is not None,
              f'malformed trace: {line}')
        fields = (*fields[:2], *map(_number, fields[2:]))
    elif event in ('entry', 'return'):
        fields = (fields[0], *map(_number, fields[1:]))
    else:
        fields = tuple(map(_number, fields))
    if event == 'xi refused' and fields == CODE_MEMORY_PROBE:
        _need(not run.rows('xi code-memory-probe'),
              f'{run.fixture}: repeated code-memory provider probe refusal')
        event = 'xi code-memory-probe'
    run.events.append((tid, stamp, event, fields))


def _normalizer(run):
    if run.fixture in (*SONY_IMAGES, *M3_IMAGES):
        # exec identifies T0 even if a child's CPU buffer is printed first.
        tids = dict.fromkeys(t for t, _, e, _ in run.events if e == 'exec')
        streams, children = set(), defaultdict(list)
        for tid, _, event, fields in run.events:
            streams.add(tid)
            if (event == 'idout' and fields[0] == 'orbis_thr_new'
                    and fields[1] in ('created-tid', 'child-tid', 'parent-tid')):
                children[tid].append(fields[3])
        # A creator's packet order names its children, independently of the
        # order in which their CPU buffers happen to be serialized.
        parents = list(tids)
        for parent in parents:
            for child in children[parent]:
                if child in streams and child not in tids:
                    tids[child] = None
                    parents.append(child)
        for tid, _, _, _ in run.events:
            tids.setdefault(tid, None)
        tids = {tid: f'T{i}' for i, tid in enumerate(tids)}
        return lambda value: 'P' if value == run.pid else tids.get(value, value)
    if FIXTURES.get(run.fixture, Fixture()).kind == 'thread':
        entries = run.rows('entry')
        parents = [tid for tid, _, f in entries if f[0] == 'orbis_thr_new']
        main = parents[0] if parents else None
        if run.fixture == 'xlate_thr' and len(run.stdout) == 1344:
            children = struct.unpack_from('<8Q', run.stdout, 1280)
        else:
            children = list(dict.fromkeys(tid for tid, _, f in entries
                        if f[0] == 'thr_exit' and tid != main))
        tids = {main: 'T0', **{tid: f'T{i+1}' for i, tid in enumerate(children)}}
        return lambda value: 'P' if value == run.pid else tids.get(value, value)
    tids = {}
    for tid, _, _, _ in sorted(run.events, key=lambda row: row[1]):
        if tid not in tids:
            tids[tid] = f'T{len(tids)}'
    return lambda value: 'P' if value == run.pid else tids.get(value, value)


def _signature(run, events=None):
    norm = _normalizer(run)
    streams = defaultdict(list)
    for tid, _, event, fields in _record_order(run, events):
        if event in ('entry', 'return', 'idout', 'idin', 'idwrite', 'nosys', 'signal'):
            if event == 'entry':
                fields = fields[:7]  # raw RDX is same-run evidence, not an ABI argument
            streams[norm(tid)].append((event, tuple(map(norm, fields))))
    # Stdout records can contain tids, too. The register stream has a 20-byte
    # write message before its 18-qword records; all other binary outputs start at 0.
    offset = 20 if run.fixture == 'xlate_regs' else 0
    data = [run.stdout[:offset]]
    for i in range(offset, len(run.stdout), 8):
        chunk = run.stdout[i:i+8]
        value = norm(int.from_bytes(chunk, 'little')) if len(chunk) == 8 else None
        data.append(value if isinstance(value, str) else chunk)
    return tuple(data), run.status, dict(streams)


def _fixture_evidence(run):
    """Require a complete native fixture, independently of differential equality.

    READ: images/xlate_*.S, orbis_syscalls.c (provider names), FreeBSD
    amd64/trap.c:1179-1180 (retval initialization), vm_machdep.c:563-602
    (CF and error RDX), kern_sig.c:791-960 and vm_fault.c:765-805.
    """
    name = run.fixture
    if FIXTURES[name].kind == 'thread':
        _thread_evidence(run)
        return
    # Each tuple describes one invocation: provider name, retval[0], errno.
    # None is a variable result, or the nonreturning _exit.
    end = [('_exit', None, 0)]
    write = lambda size: ('write', size, 0)
    if name == 'xlate_min':
        spec = [write(20), ('write', 0, 9), *end]
        _need(run.stdout == b'xlate_min: write ok\n', f'{name}: incomplete native stdout')
    elif name == 'xlate_regs':
        spec = [write(20), ('write', 0, 9), ('sched_yield', 0, 0), ('#635', 0, 78),
                *[('orbis_sysarch', 0, 0)] * 3, ('orbis_mmap', None, 0),
                ('orbis_munmap', 0, 0), write(1600), *end]
        _need(len(run.stdout) == 20 + 11 * 144 + 16,
              f'{name}: expected eleven 18-qword records and two FSBASE results')
        _need(run.stdout[:20] == b'xlate_regs: call ok\n', f'{name}: write message mismatch')
        _need(struct.unpack_from('<2Q', run.stdout, 20 + 11 * 144) == (0, REGS_TLS),
              f'{name}: GET_FSBASE results must be zero and the installed TLS address')
    elif name == 'xlate_sig':
        spec = ([('sigaction', 0, 0)] * 128 + [('sigprocmask', 0, 0), ('sigaltstack', 0, 0)]
                + [('sigaction', 0, 0)] * 4 + [('sigprocmask', 0, 0)] * 2 + [write(4216), *end])
        _need(len(run.stdout) == 4216, f'{name}: expected 4216-byte result buffer')
    elif name == 'xlate_fd':
        spec = [('fcntl', None, 0), ('close', 0, 0)] + [
            ('fcntl', None, None) for fd in range(64)] + end
        _need(run.stdout == b'', f'{name}: unexpected stdout')
    elif name == 'xlate_va':
        spec = [('orbis_mmap', XI_AMD64_HOLE_LO, 0), ('orbis_mmap', XI_AMD64_BAND_LO, 0),
                ('orbis_mprotect', 0, 0), ('madvise', 0, 0), ('orbis_munmap', 0, 0),
                ('orbis_mmap', XI_AMD64_BAND_LO + 0x10000, 0), write(8), *end]
        _need(run.stdout == struct.pack('<Q', XI_AMD64_BAND_LO + 0x10000),
              f'{name}: native hint result mismatch')
    elif name in ('xlate_sigcatch', 'xlate_trapcatch'):
        spec = [('sigaction', 0, 0)]
        if name == 'xlate_sigcatch':
            spec += [('thr_self', 0, 0), ('orbis_thr_kill', 0, 0)]
        spec += [write(6), *end]
        _need(run.stdout == b'caught', f'{name}: native handler did not complete')
    elif name in ('xlate_fetch_read', 'xlate_fetch_unmapped'):
        change = 'orbis_mprotect' if name == 'xlate_fetch_read' else 'orbis_munmap'
        spec = [('orbis_mmap', 0x10000000, 0), (change, 0, 0)]
        _need(run.stdout == b'', f'{name}: unexpected stdout')
    elif name.startswith('xlate_trap_'):
        output = (name + '\n').encode()
        spec = [write(len(output))]
        _need(run.stdout == output, f'{name}: incomplete native stdout')
    elif name == 'xlate_stack':
        spec = end
        _need(run.stdout == b'', f'{name}: unexpected stdout')
    elif name == 'xlate_auxv':
        # Five writes: argc, argv[0] including NUL, all auxv pairs including
        # AT_NULL, entry RSP alignment, then push/pop, call/ret and RSP results.
        writes = [f for _, _, f in run.rows('entry') if f[0] == 'write']
        _need(len(writes) == 5, f'{name}: missing write evidence')
        sizes = [f[3] for f in writes]
        _need(sizes[0] == sizes[3] == 8 and sizes[4] == 24
              and 1 < sizes[1] < 4096 and sizes[2] >= 16 and sizes[2] % 16 == 0,
              f'{name}: result-buffer sizes mismatch')
        _need(len(run.stdout) == sum(sizes), f'{name}: incomplete native stdout')
        argc, = struct.unpack_from('<Q', run.stdout)
        argv = run.stdout[8:8+sizes[1]]
        aux_end = 8 + sizes[1] + sizes[2]
        aux = list(struct.iter_unpack('<2Q', run.stdout[8+sizes[1]:aux_end]))
        alignment, pushed, called, restored = struct.unpack_from('<4Q', run.stdout, aux_end)
        _need(argc == 1 and argv == b'./xlate_auxv\0', f'{name}: argc/argv result mismatch')
        _need(aux[-1] == (0, 0) and all(k != 0 for k, _ in aux[:-1])
              and len({k for k, _ in aux}) == len(aux)
              and dict(aux).get(6) == 0x4000 and dict(aux).get(9) == 0x4000e8
              and dict(aux).get(7) == 0, f'{name}: auxv result mismatch')
        _need(alignment < 16 and (pushed, called, restored) ==
              (0x123456789abcdef0, 0x4f50, 1), f'{name}: stack result mismatch')
        _need(all(STACK_LO <= writes[i][2] < STACK_HI
                  and writes[i][2] + sizes[i] <= STACK_HI for i in (1, 2)),
              f'{name}: argv/auxv outside the entry stack')
        spec = [write(size) for size in sizes] + end
    elif name == 'xlate_mxcsr':
        spec = [write(4), write(32), *end]
        _need(len(run.stdout) == 36, f'{name}: incomplete native stdout')
        # Authored numerical witnesses, with all sticky flags pre-set. The pin
        # does not generate arithmetic flags; no bits are masked in comparison.
        _need(struct.unpack('<9I', run.stdout) ==
              (0x9fc0, 0x3f800001, 0x00800000, 0x00400000, 0x5fbf,
               0x3f800001, 0, 0, 0xdfff), f'{name}: MXCSR/result mismatch')
    elif name in ('xlate_cpuid', 'xlate_sreg', 'xlate_flags', 'xlate_rdtsc'):
        size = {'xlate_cpuid': 136, 'xlate_sreg': 12,
                'xlate_flags': 88, 'xlate_rdtsc': 64}[name]
        spec = [write(size), *end]
        _need(len(run.stdout) == size, f'{name}: incomplete native stdout')
        if name == 'xlate_cpuid':
            _need(struct.unpack_from('<I', run.stdout, 20)[0] & 0xff000000 == 0,
                  f'{name}: APIC ID must be masked')
        elif name == 'xlate_sreg':
            cs, ss, *_ = struct.unpack('<6H', run.stdout)
            _need(cs & 3 == ss & 3 == 3, f'{name}: expected user CS/SS selectors')
        elif name == 'xlate_flags':
            flags = struct.unpack('<11Q', run.stdout)
            _need(flags[:6] == (0x246, 0x200246, 0x246, 0x40246, 0x246, 0x246)
                  and flags[6] & 3 == flags[7] & 3 == 3
                  and flags[8:] == (0x4f50, 1, 0x200ed7),
                  f'{name}: flags/IRET result mismatch')
        else:
            ordered, advanced, success1, success2, *progress = struct.unpack('<8Q', run.stdout)
            _need(ordered == advanced == 1 and progress == [1]*4 and
                  ((success1 == 2 and success2 == 0)
                   or success1 in (0, 1) and success2 in (0, 1)),
                  f'{name}: clock/random predicate mismatch')
    else:
        spec = [('orbis_mmap', None, 0)] if name == 'xlate_fault_none' else []
        _need(run.stdout == b'', f'{name}: unexpected stdout')

    entries = [(t, s, f[:7]) for t, s, f in run.rows('entry')]
    _need([f[0] for _, _, f in entries] == [s[0] for s in spec],
          f'{name}: missing or reordered syscall evidence')
    # Require adjacent entry/return pairs on the same thread. _exit is the
    # only nonreturning call; extra, omitted and mispaired returns all fail.
    rows = [r for r in sorted(run.events, key=lambda r: r[1]) if r[2] in ('entry', 'return')]
    cursor, pairs = 0, []
    for func, result, error in spec:
        _need(cursor < len(rows), f'{name}: missing syscall evidence for {func}')
        entry = rows[cursor]
        cursor += 1
        _need(entry[2] == 'entry' and entry[3][0] == func,
              f'{name}: mispaired syscall evidence for {func}')
        if func == '_exit':
            _need(entry[3][1] == 0, f'{name}: unexpected exit argument')
            continue
        _need(cursor < len(rows), f'{name}: missing paired return for {func}')
        ret = rows[cursor]
        cursor += 1
        _need(ret[2] == 'return' and ret[0] == entry[0] and ret[3][0] == func,
              f'{name}: missing paired return for {func}')
        _need((error is None or ret[3][-1] == error) and (result is None or ret[3][1] == result),
              f'{name}: unexpected success/error result for {func}')
        pairs.append((entry[3], ret[3]))
    _need(cursor == len(rows), f'{name}: unexpected syscall return evidence')
    args = [f[1:] for _, _, f in entries]
    if name in ('xlate_auxv', 'xlate_cpuid', 'xlate_sreg', 'xlate_flags', 'xlate_rdtsc', 'xlate_mxcsr'):
        _need(all(a[0] == 1 and a[1] != 0 and a[3:] == (0, 0, 0) for a in args[:-1]),
              f'{name}: write arguments mismatch')
        if name == 'xlate_mxcsr':
            _need(args[0][2] == 4 and args[1][2] == 32 and args[1][1] == args[0][1] + 4,
                  f'{name}: write size/address mismatch')
        elif name != 'xlate_auxv':
            _need(args[0][2] == len(run.stdout), f'{name}: write size mismatch')
    if name in ('xlate_min', 'xlate_regs'):
        _need([a[0] for a in args[:2]] == [1, (1 << 64) - 1]
              and all(a[2] == 20 for a in args[:2]), f'{name}: write arguments mismatch')
    if name == 'xlate_regs':
        _need([args[i][0] for i in (4, 5, 6)] == [0x80, 0x81, 0x80]
              and args[3] == (0,) * 6 and args[4][1] != args[6][1] and args[9][2] == 1600,
              f'{name}: sysarch/result-buffer arguments mismatch')
        _need([fields for _, _, fields in run.rows('nosys')] == [(635, 0x40041b)],
              f'{name}: missing nosys 635 evidence')
        _register_evidence(run, pairs)
    else:
        _need(not run.rows('nosys'), f'{name}: unexpected nosys evidence')
    if name == 'xlate_sig':
        _need([a[0] for a in args[:128]] == list(range(1, 129))
              and all(a[1] == 0 and a[2] == args[0][2] + i * 32 for i, a in enumerate(args[:128]))
              and [a[0] for a in args[130:134]] == [30, 31, 30, 31]
              and all(args[i][0] == 1 for i in (128, 134, 135))
              and args[128][1] == args[135][1] == 0 and args[129][0] == 0
              and args[136][0] == 1 and args[136][2] == 4216,
              f'{name}: signal query/set arguments mismatch')
        _need(struct.unpack_from('<QI4I', run.stdout, 4136) == (1, 0, 0, 0, 0, 0)
              and struct.unpack_from('<QI4I', run.stdout, 4168) ==
              (0x400334, 0x40, 0x20000000, 0, 0, 0)
              and int.from_bytes(run.stdout[4200:4204], 'little') & 0x20000000,
              f'{name}: queried signal action/mask result mismatch')
    if name == 'xlate_fd':
        duplicate = pairs[0][1][1]
        _need(duplicate > 0 and args[0][:3] == (0, 0, 0) and args[1][0] == duplicate
              and [a[:2] for a in args[2:66]] == [(fd, 1) for fd in range(64)],
              f'{name}: descriptor query/close arguments mismatch')
        for fd, (_, ret) in enumerate(pairs[2:]):
            # READ: kern_descrip.c, F_DUPFD chooses the lowest free slot;
            # close makes it EBADF again. Higher inherited fds are calibrated.
            result, error = ret[1], ret[-1]
            _need((error == 0 and 0 <= result <= 3 or error == 9 and result == 0)
                  and (fd >= duplicate or error == 0) and (fd != duplicate or error == 9),
                  f'{name}: unexpected success/error result for fd {fd}')
    if name in ('xlate_sigcatch', 'xlate_trapcatch'):
        _need(args[0][0] == FIXTURES[name].signal and args[0][1] != 0,
              f'{name}: handler installation arguments mismatch')
        if name == 'xlate_sigcatch':
            _need(args[2][:2] == (entries[0][0], 31), f'{name}: self-signal arguments mismatch')
    if name == 'xlate_fault_none':
        _need(args[0] == (0, 0x4000, 0, 0x1002, (1 << 64) - 1, 0)
              and 0 < pairs[0][1][1] < 1 << 47 and pairs[0][1][1] % 0x4000 == 0,
              f'{name}: PROT_NONE mmap arguments/result mismatch')
    if name in ('xlate_fetch_read', 'xlate_fetch_unmapped'):
        _need(args == [(0x10000000, 0x4000, 7, 0x1012, (1 << 64) - 1, 0),
                       (0x10000000, 0x4000, 1 if name == 'xlate_fetch_read' else 0, 0, 0, 0)],
              f'{name}: mapping/revocation arguments mismatch')
    signals = [f for _, _, f in run.rows('signal')]
    expected = NATIVE_SIGNALS.get(name)
    if name == 'xlate_fault_none':
        expected = (10, 12, 12, pairs[0][1][1])
    if run.host_arch == 'arm64' and name in (
            'xlate_fault_rd', 'xlate_fault_wr', 'xlate_fault_ro', 'xlate_fault_none', 'xlate_fault_high'):
        # These raw fatal loads/stores retain the native host data-abort
        # exception class (lower EL, EC=0x24), not an emulated x86 page fault.
        expected = (*expected[:2], 0x24, expected[3])
    _need(signals == ([expected] if expected else [])
          or name == 'xlate_trap_ss' and signals == [TCG_SS_SIGNAL],
          f'{name}: native trap signum mismatch or code/trapno/fault address evidence mismatch')


# READ: linked xlate_thr symbols, checked by XlateBuild. Each child record
# has SNAP's 18 qwords, FS:0, then the kernel-written stack sentinel.
THR_RECORDS, THR_PARAM, THR_STACK = 0x404008, 0x404558, 0x404910
THR_STATE = 0x404548


def _rss_evidence(run):
    _need(set(run.rss) == {1, 2, 3}, f'{run.fixture}: missing RSS evidence')
    _need(run.rss[3] - run.rss[1] < 1024,
          f'{run.fixture}: RSS grew {run.rss[3] - run.rss[1]} KiB (limit <1024)')


def _thread_evidence(run):
    name = run.fixture
    count = 8 if name == 'xlate_thr' else 2000 if name == 'xlate_thr_churn' else 1
    entries = [(t, s, f[:7]) for t, s, f in run.rows('entry')]
    creates = [(t, s, f) for t, s, f in entries if f[0] == 'orbis_thr_new']
    _need(len(creates) == count, f'{name}: missing thr_new evidence')
    main = creates[0][0]
    _need(all(t == main and f[2:] == (104, 0, 0, 0, 0) for t, _, f in creates),
          f'{name}: thr_new arguments evidence mismatch')
    exits = [(t, s, f) for t, s, f in entries if f[0] == 'thr_exit']
    expected_exits = count + (name == 'xlate_thr_last')
    _need(len(exits) == expected_exits and len({t for t, _, _ in exits}) == expected_exits,
          f'{name}: missing or duplicate thr_exit evidence')
    _need(not run.rows('signal') and not run.rows('nosys'), f'{name}: unexpected trap/nosys evidence')
    streams = defaultdict(list)
    for row in sorted(run.events, key=lambda r: r[1]):
        if row[2] in ('entry', 'return'):
            if row[2] == 'entry':
                row = (*row[:3], row[3][:7])
            streams[row[0]].append(row)
    drop = set()
    for tid, rows in streams.items():
        i = 0
        while i < len(rows):
            row = rows[i]
            _need(row[2] == 'entry', f'{name}: unpaired return evidence')
            func, *args = row[3]
            i += 1
            if func == '_exit':
                _need(args == [0]*6 and i == len(rows), f'{name}: exit arguments/evidence mismatch')
                continue
            if func == 'thr_exit':
                # Native non-last exits have no return; XI must have exactly one
                # successful return, terminal on that thread. Keep the last
                # guest's return, which is followed by Orbis _exit.
                terminal = i == len(rows) or (i+1 == len(rows) and rows[i][2] == 'return')
                if terminal:
                    _need(run.mode != 'xlate' or i < len(rows),
                          f'{name}: missing translated thr_exit return evidence')
                    if i < len(rows):
                        ret = rows[i]
                        _need(run.mode == 'xlate' and ret[2:] == ('return', ('thr_exit', 0, args[2], 0)),
                              f'{name}: invalid terminal thr_exit return evidence')
                        drop.add((ret[0], ret[1]))
                        i += 1
                    continue
            _need(i < len(rows), f'{name}: missing paired return evidence for {func}')
            ret = rows[i]
            i += 1
            _need(ret[2] == 'return' and ret[3] == (func, args[2] if func == 'write' else 0, args[2], 0),
                  f'{name}: unexpected success/error return evidence for {func}')
    events = [r for r in run.events if (r[0], r[1]) not in drop]
    # Verify complete per-thread call sequences, independent of scheduler order.
    parent = [f[0] for t, _, f in entries if t == main]
    children = {t: [f[0] for _, _, e, f in rows if e == 'entry']
                for t, rows in streams.items() if t != main}
    if name == 'xlate_thr':
        _need(parent == ['orbis_thr_new']*8 + ['orbis_umtx_op']*8 + ['write', '_exit']
              and len(children) == 8 and all(c == ['thr_exit'] for c in children.values()),
              f'{name}: missing or reordered syscall evidence')
        _need(len(run.stdout) == 1344, f'{name}: incomplete child SNAP evidence')
        tids = struct.unpack_from('<8Q', run.stdout, 1280)
        _need(set(tids) == set(children) and all(
              next(f[1] for tid, _, f in exits if tid == tids[i]) == THR_STATE+i*120
              for i in range(8)), f'{name}: child TID evidence mismatch')
        for i in range(8):
            record = struct.unpack_from('<20Q', run.stdout, i*160)
            _need(record == (455, 0, 0, 0x3333, THR_STACK+(i+1)*16384-8, 0,
                            104, 0x1230+i, 0, 0, 0, 0x246, 0xcccc, 0xdddd,
                            0xeeee, 0xffff, 0x4600, 1, 0x12340000+i, 0),
                  f'{name}: child {i} register/TLS/sentinel evidence mismatch')
            _need(creates[i][2][1] == THR_PARAM + i*120,
                  f'{name}: parameter pointer evidence mismatch')
        _need([f[1:] for t, _, f in entries if f[0] == 'orbis_umtx_op'] ==
              [(THR_STATE+i*120, 2, 0, 0, 0, 0) for i in range(8)],
              f'{name}: umtx wait arguments evidence mismatch')
        _need(next(f[1:] for _, _, f in entries if f[0] == 'write') ==
              (1, THR_RECORDS, 1344, 0, 0, 0), f'{name}: SNAP write evidence mismatch')
        _need({f[1:] for _, _, f in exits} ==
              {(THR_STATE+i*120, 0, 0, 0, 0, 0) for i in range(8)},
              f'{name}: exit state arguments evidence mismatch')
    elif name == 'xlate_thr_churn':
        expected = []
        for i in range(1, 2001):
            expected += ['orbis_thr_new', 'orbis_umtx_op']
            if i in (100, 1000, 2000):
                expected += ['write', 'nanosleep']
        _need(parent == expected + ['_exit'] and len(children) == count
              and all(c == ['thr_exit'] for c in children.values()),
              f'{name}: missing or reordered churn syscall evidence')
        expected_args = {'orbis_thr_new': (0x404030, 104, 0, 0, 0, 0),
                         'orbis_umtx_op': (0x404010, 2, 0, 0, 0, 0),
                         'thr_exit': (0x404010, 0, 0, 0, 0, 0),
                         'write': (1, 0x404008, 4, 0, 0, 0),
                         'nanosleep': (0x404020, 0, 0, 0, 0, 0), '_exit': (0,)*6}
        _need(all(f[1:] == expected_args[f[0]] for _, _, f in entries),
              f'{name}: churn arguments evidence mismatch')
        _need(run.stdout == b'RSS\n'*3, f'{name}: incomplete checkpoint evidence')
        _rss_evidence(run)
    else:
        _need(parent == ['orbis_thr_new', 'thr_exit']
              and list(children.values()) == [['orbis_umtx_op', 'nanosleep', 'thr_exit', '_exit']],
              f'{name}: missing or reordered last-thread syscall evidence')
        _need(creates[0][2][1] == 0x404030 and
              {(tid == main, f[1:]) for tid, _, f in exits} == {
                  (True, (0x404018, 0, 0, 0, 0, 0)),
                  (False, (0x404020, 0, 0, 0, 0, 0))} and
              [f[1:] for _, _, f in entries if f[0] == 'orbis_umtx_op'] ==
              [(0x404018, 2, 0, 0, 0, 0)] and
              [f[1:] for _, _, f in entries if f[0] == 'nanosleep'] ==
              [(0x404008, 0, 0, 0, 0, 0)], f'{name}: last-thread arguments evidence mismatch')
        _need(run.stdout == b'', f'{name}: unexpected stdout evidence')
    _need(run.status == 0, f'{name}: unexpected exit status')
    return events


def _register_evidence(run, pairs):
    # READ: orbis_sysvec.c:105-106 and FreeBSD vm_machdep.c:563-602.
    # R11 is the entry flags (with IF), before retval changes CF. SNAP stores
    # LAHF << 8 | OF and a separate signed DF stride.
    records = [struct.unpack_from('<18Q', run.stdout, 20 + i * 144) for i in range(11)]
    _need(records[0][16:] == (0x200, 1), 'xlate_regs: initial FLAGS/DF mismatch')
    for slot, pair, flags in zip((1, 2, 3, 4, 5, 6, 8, 9, 10), pairs,
                                (0xe97, 0xe96, 0x646, 0x646, 0x647, 0x646, 0x646, 0x646, 0x646)):
        entry, ret = pair
        record = records[slot]
        error = ret[-1]
        final_flags = (flags & ~1) | bool(error)
        packed = ((final_flags & 0xd5 | 2) << 8) | ((final_flags >> 11) & 1)
        _need(record[1] == record[10] and record[11] == flags,
              f'xlate_regs: record {slot} F1 RCX/R11 entry flags (including IF) mismatch')
        _need(record[0] == (error or ret[1]) and record[2] == (entry[3] if error else ret[2])
              and record[16:] == (packed, (1 << 64) - 1),
              f'xlate_regs: record {slot} RAX/RDX/CF/DF return mismatch')
    _need(records[1][2] == records[2][2] == 20 and records[4][2] == 0,
          'xlate_regs: error RDX preservation mismatch')
    _need(records[7][0] == 0x123456789abcdef0 and records[7][3] == 0x76543210fedcba98,
          'xlate_regs: TLS loads mismatch')


def _check_rdrand(run):
    _need(not (run.fixture == 'xlate_rdtsc' and run.status == RDRAND_EXHAUSTED),
          f'{run.fixture} {run.mode}: inconclusive: RDRAND exhausted 10 retries')


def _calibrate(name, runs):
    _need((name, 'native1') in runs and (name, 'native2') in runs,
          f'{name}: missing native calibration run')
    n, n2 = runs[name, 'native1'], runs[name, 'native2']
    for r in (n, n2):
        _check_rdrand(r)
        _need(not any(event.startswith('xi ') or event == 'mmap'
                      for _, _, event, _ in r.events) and not r.native,
              f'{name}: native run has XI/native census records')
        if name in NATIVE_SIGNALS or name == 'xlate_fault_none':
            _need(bool(r.rows('signal')),
                  f'{name} {r.mode}: missing trapsignal evidence (native status {r.status}; check fbt provider)')
    if FIXTURES[name].kind == 'thread':
        for r in (n, n2):
            _thread_evidence(r)
    _need(_signature(n) == _signature(n2), f'{name}: calibration: fixture not deterministic')
    for r in (n, n2):
        _fixture_evidence(r)
    fixture = FIXTURES[name]
    if fixture.kind == 'delivered':
        _need(n.status == 0 and n.stdout == b'caught', f'{name}: native handler did not complete')
    else:
        signo = fixture.signal
        _need(n.status == (128 + signo if signo else 0), f'{name}: unexpected native status')
    return n


def _pin():
    return int((Path(__file__).resolve().parents[2] /
                "runtime/orbis-xlate/X86JIT_COMMIT").read_text().strip()[:16], 16)


def _reports(run, kind):
    return [fields[1:] for _, _, fields in run.rows('xi report') if fields[0] == kind]


def _proof(run, *, fatal=False):
    if any(fields[0] == 5 for fields in _reports(run, 2)):
        raise ValueError(f'{run.fixture}: ASLR precondition (F12): report INIT 5')
    _need([fields for _, _, fields in run.rows('xi register-process')] == [(XI_VERSION,)],
          f'{run.fixture}: expected exactly one register-process {XI_VERSION}')
    config, stats = _reports(run, 5), _reports(run, 7)
    # MEASURED: sigexit containment never returns to emit translator STATS.
    # READ: runtime/orbis-xlate/XI.md:224-235; default fatal traps also die in-kernel.
    _need(len(config) == 1 and (len(stats) <= 1 if fatal else len(stats) == 1),
          f'{run.fixture}: expected exactly one CONFIG and ' + ('at most one STATS' if fatal else 'one STATS'))
    span, pin, flags = config[0]
    _need(0 < span <= 1 << 47 and pin == _pin() and flags == 3, 'invalid CONFIG span/pin/FP flags')
    _need(not stats or stats[0][2] == 0, 'STATS reserved field is not zero')
    return span


def _census(run):
    calls = set(run.native)
    for _, _, fields in run.rows('xi virtual'):
        _need(fields[0] in VIRTUAL, f'unknown virtual native call {fields[0]}')
        calls.add(VIRTUAL[fields[0]])
    _need(bool(run.native), f'{run.fixture}: missing translator native census')
    if run.fixture in M3_IMAGES and 'kill' in calls:
        _need(run.native['kill'] == 1, 'M3 unexpected native kill count (startup SIGSTOP only)')
    allowed = ALLOWED_NATIVE | ({'kill'} if run.fixture in M3_IMAGES else set())
    # The async test profiles install a real 100ms compile hold. M3t-3 also
    # warms a named internal compiler worker under these same hold flags.
    # Neither operation is guest execution; admit only the affected profiles.
    if run.fixture in ('xlate_sig_async', 'xlate_sig_async_public'):
        if run.mode in ('interpreter', 'block', 'region'):
            allowed |= {'clock_nanosleep'}
        if run.mode in ('block', 'region'):
            allowed |= {'thr_set_name'}
    _need(calls <= allowed, f'{run.fixture}: unlisted native call: {sorted(calls - allowed)}')
    # The native return probe precedes the post-check. Match the immediately
    # preceding mmap on the same tid; never hide a different allocation.
    mmaps = {}
    for position, (tid, _, event, fields) in enumerate(_record_order(run)):
        if event == 'mmap':
            mmaps[tid, position] = list(fields)
            continue
        if event != 'xi refused' or fields[-1] != 12:
            continue
        _need(fields == (0, 477, 12, 12), 'malformed BAND_FULL refusal')
        preceding = [key for key in mmaps if key[0] == tid]
        _need(bool(preceding), 'BAND_FULL without preceding native mmap')
        key = max(preceding, key=lambda key: key[1])
        _need(mmaps[key][1] == 0, 'duplicate BAND_FULL or mmap already failed')
        mmaps[key][1] = 12
    # The entry aggregate and mmap:return are independent probes. V6d's Sony
    # sessions have return evidence but no mmap entry aggregate (not a count
    # of zero). Census these calls from their returns too; never infer absence
    # from a missing aggregate, or skip their placement checks. When an entry
    # count is available it must still agree exactly with the returns.
    _need(bool(mmaps), f'{run.fixture}: missing native mmap return evidence')
    _need('mmap' not in run.native or len(mmaps) == run.native['mmap'],
          f'{run.fixture}: native mmap return evidence does not match census')
    calls.add('mmap')
    for address, error in mmaps.values():
        _need(error != 0 or host_band(run)[0] <= address < host_band(run)[1],
              'native mmap success outside translator band')
    return len(calls)


def host_hole(run):
    if run.host_arch == 'arm64':
        return (0x800000000000, 0x800010000000)
    return XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI


def host_band(run):
    if run.host_arch == 'arm64':
        return (0x810000000000, 0x820000000000)
    return XI_AMD64_BAND_LO, XI_AMD64_BAND_HI


def replay_native(runs, errors, oracle):
    """Keep native and live process namespaces separate; never rewrite payloads."""
    if oracle is None:
        return
    _need(not any(mode in ('native1', 'native2') for _, mode in runs),
          'live arm64 capture contains native execution')
    _, baseline, failures = _parse(oracle)
    _need(baseline and all(mode in ('native1', 'native2') for _, mode in baseline),
          'oracle must contain only recorded native legs')
    _need(not failures, 'malformed native oracle capture')
    _need(all(rc == '0' for rc in re.findall(r'^xl-m3-observer-rc=(\d+)$', oracle, re.M)),
          'native oracle observer failed')
    images = {name for name, _ in runs}
    runs.update({key: value for key, value in baseline.items() if key[0] in images})
    errors.update(failures)


def _placement(run):
    for _, _, fields in run.rows('return'):
        func, address, _, error = fields
        if error == 0 and func in {'orbis_mmap', 'orbis_mmap_dmem'}:
            _need(not (host_hole(run)[0] <= address < host_hole(run)[1]
                       or host_band(run)[0] <= address < host_band(run)[1]),
                  "Sony placement in the translator's range")


def _xi_expect(run, *, reports=(), refused=(), contained=(), traps=()):
    extras = [fields for _, _, fields in run.rows('xi report') if fields[0] not in NORMAL_REPORTS]
    _need(extras == list(reports), f'{run.fixture}: unexpected report: {extras}')
    actual = [fields for _, _, fields in run.rows('xi refused')]
    _need(actual == list(refused), f'{run.fixture}: refused exact match: {actual} != {list(refused)}')
    actual = [fields for _, _, fields in run.rows('xi contained')]
    _need(actual == list(contained), f'{run.fixture}: contained exact match: {actual}')
    actual = [fields for _, _, fields in run.rows('xi trap')]
    _need(actual == list(traps), f'{run.fixture}: trap exact match: {actual}')


def _register_difference(native, translated):
    names = ('RAX RCX RDX RBX RSP RBP RSI RDI R8 R9 R10 R11 R12 R13 R14 R15 FLAGS DF').split()
    labels = ('entry', 'after write ok', 'after write EBADF', 'after sched_yield', 'after nosys',
              'after GET_FSBASE', 'after SET_FSBASE', 'after TLS read', 'after GET_FSBASE again',
              'after mmap', 'after munmap')
    for i, label in enumerate(labels):
        offset = 20 + i * 144
        if min(len(native.stdout), len(translated.stdout)) < offset + 144:
            break
        n = struct.unpack_from('<18Q', native.stdout, offset)
        t = struct.unpack_from('<18Q', translated.stdout, offset)
        norm_n, norm_t = _normalizer(native), _normalizer(translated)
        for register, a, b in zip(names, n, t):
            if norm_n(a) != norm_t(b):
                return f'{label}: {register} native {a:#x} translated {b:#x}'
    return 'stdout differs'


ARM64_CONTAINMENT_FAULTS = frozenset(
    "xlate_fault_" + name for name in ("rd", "wr", "ro", "none", "high"))


def _equal(native, translated, translated_events=None):
    # ARM64_CONTAINMENT_HOST_TRAP: these five authored raw fixtures run with
    # guest delivery closed. fbt:trapsignal observes the *host* data abort,
    # which never becomes an Orbis siginfo/ucontext. Validate the complete
    # original record first; compare its architectural fault class only.
    # No signal number, code, address, status, syscall or frame is exempted.
    if (translated.host_arch == 'arm64' and translated.mode == 'xlate'
            and translated.fixture in ARM64_CONTAINMENT_FAULTS):
        _fixture_evidence(translated)
        _need(not translated.rows('xi trap'), 'raw containment unexpectedly raised a guest trap')
        events = translated.events if translated_events is None else translated_events
        translated_events = [(tid, stamp, event,
                              (*fields[:2], 12, fields[3]) if event == 'signal' else fields)
                             for tid, stamp, event, fields in events]
    if native.stdout != translated.stdout and native.fixture == 'xlate_regs':
        _need(_signature(native)[0] == _signature(translated)[0], _register_difference(native, translated))
    _need(_signature(native) == _signature(translated, translated_events),
          f'{native.fixture}: stdout/status/Orbis/trap records differ')


def _expected_traps(fixture, native, translated):
    if not fixture.trap:
        return []
    actual = [fields for _, _, fields in translated.rows('xi trap')]
    _need(len(actual) == 1, f'{translated.fixture}: expected one XI trap')
    form, detail, rip, signo = actual[0]
    # CD 03 and CC have identical kernel semantics; the translator may choose EXC.
    allowed = {(2, 3), (1, 3)} if translated.fixture == 'xlate_trap_int3cd' else {fixture.trap}
    _need((form, detail) in allowed and signo == fixture.signal,
          f'{translated.fixture}: XI trap form/detail/signal mismatch')
    signal = ([fields for _, _, fields in native.rows('signal')] if native is not None
              else [NATIVE_SIGNALS[translated.fixture]])
    _need(len(signal) == 1, f'{translated.fixture}: expected one native trapsignal record')
    if form != 5:
        # XI v3 publishes native fault RIP for rejected INT gates. INT 3/4
        # retain their native post-instruction RIP, also carried by si_addr.
        expected_rip = signal[0][3]
        _need(rip == expected_rip, f'{translated.fixture}: XI trap RIP mismatch')
    else:
        _need(rip == PGFLT_RIPS[translated.fixture], f'{translated.fixture}: XI trap RIP mismatch')
    return actual


def _refused(native, translated):
    codes = (477, 477, 74, 75, 73)
    _xi_expect(translated, refused=[(GUEST, code, 12, 7) for code in codes])
    _need(native.status == 0 and translated.status == 31, 'xlate_va: expected status 0 / 0x1f')
    _need(len(native.stdout) == len(translated.stdout) == 8, 'xlate_va: expected one result qword')
    _need(int.from_bytes(native.stdout, 'little') == XI_AMD64_BAND_LO + 0x10000
          and XI_AMD64_BAND_HI <= int.from_bytes(translated.stdout, 'little') < 1 << 47,
          'xlate_va: band hint placement deviation mismatch')
    # Check the complete stream, removing only madvise (gate refusal), replacing
    # only the five errors, the hint result and the bitmap passed to exit.
    n = [row for row in sorted(native.events, key=lambda r: r[1]) if row[2] in ('entry', 'return', 'nosys', 'signal')]
    t = [row for row in sorted(translated.events, key=lambda r: r[1]) if row[2] in ('entry', 'return', 'nosys', 'signal')]
    n = [row for row in n if row[3][0] != 'madvise']
    _need(len(n) == len(t), 'xlate_va: unexpected Orbis record count')
    _need([row[3][0] for row in n if row[2] == 'entry'] ==
          ['orbis_mmap', 'orbis_mmap', 'orbis_mprotect', 'orbis_munmap', 'orbis_mmap', 'write', '_exit'],
          'xlate_va: missing or reordered Orbis calls')
    changed = 0
    for nr, tr in zip(n, t):
        nf, tf = nr[3], tr[3]
        _need(nr[2] == tr[2] and nf[0] == tf[0], 'xlate_va: Orbis order mismatch')
        if nr[2] == 'return' and nf[0] in ('orbis_mmap', 'orbis_mprotect', 'orbis_munmap') and changed < 4:
            _need(nf[-1] == 0 and tf[-1] == 12 and nf[2] == tf[2], 'xlate_va: expected ENOMEM deviation')
            changed += 1
        elif nr[2] == 'return' and nf[0] == 'orbis_mmap':
            _need(nf[1] == XI_AMD64_BAND_LO + 0x10000
                  and tf[1] == int.from_bytes(translated.stdout, 'little')
                  and nf[2:] == tf[2:], 'xlate_va: hint return mismatch')
        elif nr[2] == 'entry' and nf[0] in ('_exit', 'exit'):
            _need(nf[1] == 0 and tf[1] == 31 and nf[2:] == tf[2:], 'xlate_va: exit bitmap mismatch')
        else:
            _need(nf == tf, 'xlate_va: unlisted trace deviation')
    _need(changed == 4, 'xlate_va: missing four traced ENOMEM returns')


def _compare(name, native, translated):
    _check_rdrand(translated)
    fixture = FIXTURES[name]
    lifts = _reports(translated, 4)
    if translated.status == 70 and lifts:
        rip, first, last = lifts[0]
        raise ValueError(f'{name}: translator LIFT/UNKNOWN_INSN at {rip:#x}, '
                         f'bytes {first:#x}/{last:#x}; status 70')
    _proof(translated, fatal=bool(fixture.signal) and fixture.kind != "delivered")
    _placement(translated)
    _census(translated)
    if fixture.kind == 'thread':
        _xi_expect(translated)
        events = _thread_evidence(translated)
        if name == 'xlate_thr_churn':
            _rss_evidence(translated)
        _equal(native, translated, events)
        return 'thread state and lifecycle equal; only non-last thr_exit returns removed'
    if fixture.kind == 'refused':
        _refused(native, translated)
        return 'five exact GUEST_VA refusals and band-hint placement'
    traps = _expected_traps(fixture, native, translated)
    if fixture.kind == 'delivered':
        _xi_expect(translated, traps=traps)
        _fixture_evidence(translated)
        _need(native.stdout == translated.stdout == b'caught'
              and native.status == translated.status == 0,
              'delivered handler stdout/status mismatch')
        _equal(native, translated)
        # These two old fixtures exit inside their catcher. The returning
        # trampoline/417 proof belongs to signal_frame and packet F's cells.
        return 'guest handler delivered; complete native stream equal'
    _xi_expect(translated, traps=traps)
    if fixture.signal:
        _need(native.status == translated.status == 128 + fixture.signal, 'trap/fault death signal mismatch')
        _need(len(native.rows('signal')) == len(translated.rows('signal')) == 1,
              'expected exactly one native and translated trapsignal record')
    else:
        _need(native.status == translated.status == 0, 'expected successful fixture exit')
    if name == 'xlate_trap_ss' and [f for _, _, f in native.rows('signal')] == [TCG_SS_SIGNAL]:
        _need([f for _, _, f in translated.rows('signal')] == [NATIVE_SIGNALS[name]],
              'xlate_trap_ss: exact translated #SS signal mismatch')
        # Compare the complete stream, changing only the validated signal tuple.
        events = [(tid, stamp, event, TCG_SS_SIGNAL if event == 'signal' else fields)
                  for tid, stamp, event, fields in translated.events]
        _equal(native, translated, events)
        return ('QEMU TCG noncanonical SS divergence: native #GP, translated #SS '
                '(QEMU 11.1.2 target/i386/tcg/system/excp_helper.c:588-597)')
    _equal(native, translated)
    return ('calibrated stdout, status, Orbis and trap records equal'
            + ('; ARM64_CONTAINMENT_HOST_TRAP (validated raw host EC)'
               if translated.host_arch == 'arm64' and name in ARM64_CONTAINMENT_FAULTS else ''))


def _selftest(run):
    _proof(run)
    _placement(run)
    _census(run)
    _xi_expect(run, reports=[(6, 8, 0xff, 0)], refused=[
        (0, 73, 12, 8), (0, 477, 12, 8), (0, 74, 12, 8),
        (0, 499, 1, 9), (0, 573, 78, 10), (0, 518, 78, 11)])
    virtuals = [fields[0] for _, _, fields in run.rows('xi virtual')]
    # libthr may virtualise signals during startup. The self-test's own 416
    # occurs after CONFIG and before SELFTEST; require exactly one in that interval.
    config_stamp = next(s for _, s, f in run.rows('xi report') if f[0] == 5)
    self_stamp = next(s for _, s, f in run.rows('xi report') if f[0] == 6)
    _need([f for _, s, f in run.rows('xi virtual') if config_stamp < s < self_stamp] == [(416,)],
          f'self-test virtual 416 mismatch: {virtuals}')
    _need(run.status == 0 and run.stdout == b'xlate_min: write ok\n', 'self-test fixture output/status mismatch')
    return 'SELFTEST 8 / 0xff; six ordered refusals and one virtual 416'


def _selftest_guest_events(run):
    # READ: XI.md:171-187, bit 7 queries the guest disposition via Orbis 416.
    # MEASURED: slice2-v1e-results.log:5920-5922. Only this exact paired
    # query between CONFIG and SELFTEST is startup evidence, not xlate_min.
    config_stamp = next(s for _, s, f in run.rows('xi report') if f[0] == 5)
    self_stamp = next(s for _, s, f in run.rows('xi report') if f[0] == 6)
    startup = [row for row in sorted(run.events, key=lambda r: r[1])
               if config_stamp < row[1] < self_stamp
               and row[2] in ('entry', 'return', 'nosys', 'signal')]
    _need(len(startup) == 2, 'self-test: expected one startup Orbis sigaction query pair')
    entry, ret = startup
    args = entry[3][:7]
    _need(entry[2] == 'entry' and args[:3] == ('sigaction', 30, 0)
          and len(args) == 7 and host_hole(run)[0] <= args[3] < host_hole(run)[1]
          and args[4:] == (0, 0, 0) and ret[2] == 'return' and ret[0] == entry[0]
          and ret[3] == ('sigaction', 0, args[3], 0),
          'self-test: startup Orbis sigaction query mismatch')
    return [row for row in run.events if row not in startup]


def _translated_evidence(run):
    """Authored fixture invariants and XI proof, without a native calibration."""
    fixture = FIXTURES[run.fixture]
    _check_rdrand(run)
    _translated_proof(run)
    _need(fixture.kind != 'refused', 'reservation refusal differential requires native evidence')
    _fixture_evidence(run)
    _xi_expect(run, traps=_expected_traps(fixture, None, run))
    status = 128 + fixture.signal if fixture.signal and fixture.kind != 'delivered' else 0
    _need(run.status == status, f'{run.fixture}: unexpected translated status')
    return 'translated fixture stdout, status, syscall/trap invariants and CONFIG/STATS/placement/census checked'


def _translated_proof(run):
    fixture = FIXTURES[run.fixture]
    _proof(run, fatal=bool(fixture.signal) and fixture.kind != 'delivered')
    _placement(run)
    _census(run)
    return 'translated CONFIG/STATS, registration, placement and syscall census checked'


def _bench(runs):
    selected = [runs['xlate_bench', mode] for mode in ('native1', 'xlate', 'fp')]
    for run in selected:
        _need(run.status == 0 and run.stdout == b'', 'bench failed or unexpected stdout')
        if run.mode != 'native1':
            _proof(run)
            _placement(run)
            _census(run)
            _xi_expect(run)
        else:
            _need(not run.native and not any(event.startswith('xi ') or event == 'mmap'
                                            for _, _, event, _ in run.events),
                  'native bench has XI/native census records')
    def per_call(run):
        _need(len(run.bench) == 3, 'bench aggregate missing')
        first, last, n = run.bench
        _need(n == 100000 and 0 <= first <= last, 'invalid bench aggregate')
        return (last - first) / (n - 1)
    n, t, fp = map(per_call, selected)
    compile_ns = [_reports(run, 7)[0][0] / 1000 for run in selected[1:]]
    return (f'bench recorded: native={n:.3f} ns/call; overhead={t-n:.3f} ns/call; '
            f'FP repeat delta={fp-t:.3f} ns/call; mean compile={compile_ns[0]:.3f}/'
            f'{compile_ns[1]:.3f} ns/block (1000-block proxy)')


def raw_command(fixtures=None, *, selftest=True, bench=True, native=True):
    """Keep the normal observer/setup/cleanup, restricting only the payload legs."""
    fixtures = tuple(FIXTURES if fixtures is None else fixtures)
    if any(name not in FIXTURES for name in fixtures):
        raise ValueError('unknown raw xlate fixture')
    script = XLATE.replace('for xl_fixture in ' + ' '.join(FIXTURES) + '; do',
                           'for xl_fixture in ' + ' '.join(fixtures) + '; do', 1)
    start = script.index('if [ "$xl_v3" = 1 ]; then\n    sysctl debug.sce_xlate.match=xlate_min')
    end = script.index('\nsleep 1\n', start)
    extra = script[start:end]
    if not selftest:
        lo = extra.index('    sysctl debug.sce_xlate.match=xlate_min')
        hi = extra.index('    xl_run xlate_bench native1')
        extra = extra[:lo] + extra[hi:]
        # Bench still needs normal flags after a preceding payload.
        extra = extra.replace('    xl_run xlate_bench native1',
                              '    sysctl debug.sce_xlate.match= debug.sce_xlate.start_flags=0 >/dev/null || exit 1\n'
                              '    xl_run xlate_bench native1', 1)
    if not bench:
        lo = extra.index('    xl_run xlate_bench native1')
        extra = extra[:lo] + 'fi'
    if not selftest and not bench:
        extra = ''
    script = script[:start] + extra + script[end:]
    if not native:
        script = script.replace('    xl_run "$xl_fixture" native1\n', '')
        script = script.replace('    xl_run "$xl_fixture" native2\n', '')
        script = script.replace('    xl_run xlate_bench native1\n', '')
    return script


def verdict(out, *, check='all', fixtures=None, arch='amd64', oracle=None):
    """Return (ok, explanation); selectors share the same parser and expectations."""
    _need(check in {'all', 'calibration', 'selftest', 'census', 'bench',
                    'translated', 'selftest-local', 'proof'} | set(FIXTURES),
          f'unknown xlate check: {check}')
    try:
        v2, runs, errors = _parse(out, arch=arch)
        replay_native(runs, errors, oracle)
        def complete(keys):
            for key in keys:
                label = 'trace' if key == (None, None) else f'{key[0]} {key[1]}'
                _need(key not in errors, f'{label}: {errors.get(key)}')
        if check == 'all':
            complete(errors)
        selected = tuple(FIXTURES if fixtures is None else fixtures)
        if check in ('translated', 'selftest-local', 'proof'):
            _need(v2, f'missing XI v{XI_VERSION} translated evidence')
            complete(errors)
            _need(not any(mode in ('native1', 'native2') for _, mode in runs),
                  'translated-only check contains native execution')
            if check == 'selftest-local':
                _need(('xlate_min', 'selftest') in runs, 'missing translated self-test run')
                run = runs['xlate_min', 'selftest']
                detail = _selftest(run)
                # Validate the guest stream after removing only the checked
                # startup sigaction pair, without inventing a native run.
                _fixture_evidence(replace(run, events=_selftest_guest_events(run)))
                return True, detail + '; translated guest fixture checked'
            validate = _translated_proof if check == 'proof' else _translated_evidence
            _need(all((name, 'xlate') in runs for name in selected), 'missing translated fixture run')
            details = [validate(runs[name, 'xlate']) for name in selected]
            return True, '; '.join(details)
        names = list(selected) if check in {'all', 'calibration'} else [check] if check in FIXTURES else []
        explanations = []
        for name in names:
            complete((name, mode) for mode in ('native1', 'native2'))
            native = _calibrate(name, runs)
            if v2 and check != 'calibration':
                complete([(name, 'xlate')])
                _need((name, 'xlate') in runs, f'{name}: missing translated run')
                explanations.append(_compare(name, native, runs[name, 'xlate']))
        if not v2:
            _need(all(mode in ('native1', 'native2') and not run.native
                      and not any(event.startswith('xi ') for _, _, event, _ in run.events)
                      for (_, mode), run in runs.items()), 'xl-v3=0 has translated evidence')
            # Even a standalone census/bench selector must calibrate the native
            # evidence before reporting a v1-compatible skip.
            for name in selected:
                complete((name, mode) for mode in ('native1', 'native2'))
                _calibrate(name, runs)
            return False, f'xl-v3=0: missing XI v{XI_VERSION} translated evidence'
        if check in {'all', 'selftest'}:
            complete(('xlate_min', mode) for mode in ('native1', 'native2', 'selftest'))
            _need(('xlate_min', 'selftest') in runs, 'missing self-test run')
            explanations.append(_selftest(runs['xlate_min', 'selftest']))
            selftest = runs['xlate_min', 'selftest']
            _equal(_calibrate('xlate_min', runs), selftest, _selftest_guest_events(selftest))
        if check in {'all', 'census'}:
            # Incomplete runs fail their own selectors. Census covers the runs
            # with intact identities/records; it cannot certify an orphan.
            count = sum(_census(run) for key, run in runs.items()
                        if key not in errors and run.mode in ('xlate', 'selftest', 'fp'))
            _need(count > 0, 'missing translator census')
            excluded = ', '.join(f'{name} {mode}' for name, mode in errors if name is not None)
            explanations.append(f'census: {count} reviewed call names across complete runs'
                                + (f'; incomplete runs excluded: {excluded}' if excluded else ''))
        if check in {'all', 'bench'}:
            complete(('xlate_bench', mode) for mode in ('native1', 'xlate', 'fp'))
            _need(all(('xlate_bench', mode) in runs for mode in ('native1', 'xlate', 'fp')), 'missing bench run')
            explanations.append(_bench(runs))
        return True, '; '.join(explanations) or 'all native calibration pairs deterministic'
    except (ValueError, IndexError, KeyError) as error:
        return False, str(error)


@dataclass(frozen=True)
class SonyAccepted:
    """An owner-accepted measured stop; populated by a subsequent D task."""
    bead: str
    stop_class: str
    exit_kind: int
    first_divergent_index: int
    status: int = 70


def sony_check_name(image):
    _need(image in SONY_IMAGES, 'unknown Sony test image')
    if image not in M2T1_IMAGES:
        return f'S32 M2t-3: {image} differential'
    if image == 'xlate_lk_empty':
        return 'S32 M2t-1: xlate_lk_empty (original libkernel to main) differential'
    if image in SONY_ACCEPTED:
        return ('S32 M2t-1: xlate_lk_thr expected divergence '
                f'(bead {SONY_ACCEPTED[image].bead})')
    if image not in SONY_TRANSLATED:
        return ('S32 M2t-1: xlate_lk_thr native calibration only '
                '(translated leg withheld: O2b)')
    return 'S32 M2t-1: xlate_lk_thr (original libkernel scePthreadCreate) differential'


def _sony_marker(run):
    norm = _normalizer(run)
    return [(tid, stamp, f) for tid, stamp, f in run.rows('entry')
            if norm(tid) == 'T0' and f[0] == 'write'
            and f[1] == (1 << 64) - 1 and f[3] == 0x4f50]


def _sony_events(run):
    """Remove only the documented successful non-last XI thr_exit returns."""
    events = list(run.events)
    if not (run.fixture in ('xlate_lk_thr', 'xlate_lk_time', 'xlate_lk_mxcsr',
                            'xlate_lk_cpuid') and run.mode == 'xlate'
            or run.fixture in M3_IMAGES and run.mode not in ('native1', 'native2')):
        return events
    norm = _normalizer(run)
    streams = defaultdict(list)
    for row in _record_order(run, events):
        if row[2] in ('entry', 'return', 'nosys', 'signal'):
            streams[row[0]].append(row)
    drop = set()
    for tid, rows in streams.items():
        last = rows[-1]
        if norm(tid) != 'T0' and last[2] == 'return' and last[3][0] == 'thr_exit':
            _need(len(rows) >= 2 and rows[-2][2] == 'entry'
                  and rows[-2][3][0] == 'thr_exit'
                  and last[3][1] == last[3][3] == 0,
                  'invalid terminal translated thr_exit return')
            drop.add((tid, last[1]))
    return [r for r in events if (r[0], r[1]) not in drop]


@lru_cache(maxsize=1)
def _sony_legacy_rdx_calls():
    """Derive lossless arg2 coverage from the actual generated provider.

    Narrow typed arguments lose RDX's upper bits. Unknown types/names fail
    closed to an explicit evidence exclusion, never an assumed raw register.
    """
    source = (Path(__file__).resolve().parents[2]
              / 'kernel/sys/compat/orbis/orbis_systrace_args.c').read_text()
    calls = set()
    for name, body in re.findall(r'/\* (\w+) \*/\s*case \d+: \{(.*?)\n\t\}', source, re.S):
        args = re.findall(r'[ui]arg\[a\+\+\] = .*?; /\* (.*?) \*/', body)
        if len(args) >= 3 and ('*' in args[2] or args[2] in (
                'size_t', 'ssize_t', 'intptr_t', 'uintptr_t', 'int64_t', 'uint64_t',
                'long', 'unsigned long', 'off_t')):
            calls.add(name)
    return frozenset(calls)


def _sony_rdx_events(run, private_details=None):
    """Replace caller RDX in signatures only after checking its own invocation.

    The trailing raw entry field is never compared across runs. Legacy captures
    can use a lossless typed arg2; every other gap prevents PASS and is counted
    by syscall name.
    Errors and nonzero primary returns obey the same rule as successes.
    """
    pending, indices = {}, defaultdict(int)
    events, failures, excluded = [], [], defaultdict(int)
    norm = _normalizer(run)
    checked = 0
    for tid, stamp, event, fields in _record_order(run):
        index = indices[tid]
        if event in ('entry', 'return', 'idout', 'idin', 'idwrite', 'nosys', 'signal'):
            indices[tid] += 1
        if event == 'entry':
            pending[tid] = fields
        elif event == 'return':
            entry = pending.pop(tid, None)
            name = fields[0]
            if name not in SONY_RETVAL1_WRITERS:
                paired = entry is not None and entry[0] == name
                rdx = (entry[7] if paired and len(entry) == 8 else
                       entry[3] if paired and name in _sony_legacy_rdx_calls() else None)
                if paired and rdx is None:
                    excluded[name] += 1
                    failures.append(f'{run.mode} {norm(tid)} record {index}: '
                                    f'legacy-entry-rdx-unavailable for {name}: '
                                    'raw entry RDX absent; no lossless arg2; PASS forbidden')
                    secondary = 'unverified caller RDX'
                elif not paired or fields[2] != rdx:
                    failures.append(f'{run.mode} {norm(tid)} record {index}: '
                                    f'preserved-caller-rdx violation for {name}: '
                                    + ('retval[1] differs from same-run entry RDX' if paired
                                       else 'missing matching syscall entry'))
                    if private_details is not None:
                        private_details.append(f'{run.mode} {norm(tid)} record {index}: '
                                               f'return {fields!r}; entry RDX {rdx!r}')
                    secondary = 'invalid preserved caller RDX'
                else:
                    checked += 1
                    secondary = 'preserved caller RDX'
                fields = (name, fields[1], secondary, fields[3])
        events.append((tid, stamp, event, fields))
    return events, failures, dict(excluded), checked


def _sony_rdx_detail(runs, image):
    detail = '; rule: ' + SONY_RDX_RULE
    for mode in ('native1', 'native2', 'xlate'):
        run = runs.get((image, mode))
        if run is None:
            continue
        _, _, excluded, checked = _sony_rdx_events(run)
        detail += f'; {mode}: RDX preservation checked {checked}'
        if excluded:
            names = ', '.join(f'{name} ({count})' for name, count in sorted(excluded.items()))
            detail += ('; legacy-entry-rdx-unavailable: PASS forbidden for '
                       + names + ' [raw entry RDX absent; no lossless arg2]')
    return detail


def _sony_idout_evidence(run, private_details=None):
    """Validate success/entry association and complete output packets per tid.

    A version marker makes missing packets an error for *all* selected calls.
    Legacy traces still require IPMI creation evidence; first use is never a
    substitute. begin/end and array counts detect missing/duplicate ID fields.
    Return policy metadata only for validated fields, leaving raw events intact.
    """
    events = _record_order(run)
    versions = [r for r in events if r[2] == 'idout' and r[3][:2] == ('-', 'version')]
    failures, policies, pending, returned = [], {}, {}, {}
    norm = _normalizer(run)

    def fail(tid, name, reason):
        failures.append(f'{run.mode} {norm(tid)}: object output violation for {name}: {reason}')

    if versions and (len(versions) != 1 or versions[0][3] not in (
            ('-', 'version', 0, 1), ('-', 'version', 0, 2))):
        fail(versions[0][0], '-', 'invalid/duplicate idout version')

    def finish(tid):
        packet = returned.pop(tid, None)
        if packet is None:
            return
        entry, specs, seen, started, ended, count = packet
        name = entry[0]
        required = bool(versions) or any(o.policy in (
            'ipmi', 'ipmi-context', 'cpuset', 'lvd') for o in specs)
        if not started:
            if required:
                fail(tid, name, 'IPMI creation output not recorded' if any(
                    o.policy == 'ipmi' for o in specs) else 'missing idout packet')
            return
        expected = {(o.field, o.offset//4 if o.field == 'fd' else 0) for o in specs}
        # A nullable pointer uses slot -1 (absent), never an invented ID zero.
        for o in specs:
            if o.nullable and (o.field, -1) in seen:
                expected.discard((o.field, 0))
                expected.add((o.field, -1))
        if name in ('dynlib_get_list', 'dynlib_get_list2', 'recvmsg'):
            if count is None or not 0 <= count <= SONY_ID_ARRAY_LIMIT:
                fail(tid, name, 'missing/invalid output count')
            else:
                expected.add(('count', 0))
                expected.update(('fd' if name == 'recvmsg' else 'handle', i) for i in range(count))
                if name != 'recvmsg' and count > entry[2]:
                    fail(tid, name, 'output count exceeds supplied capacity')
        if not ended or seen != expected:
            fail(tid, name, 'missing/unexpected idout fields or end')

    for tid, stamp, event, fields in events:
        if event == 'entry':
            finish(tid)
            pending[tid] = fields
        elif event == 'return':
            finish(tid)
            entry = pending.pop(tid, None)
            if entry is not None and entry[0] == fields[0] and fields[-1] == 0:
                specs = _sony_output_specs(entry, any(r[3][3] == 2 for r in versions))
                if specs or entry[0] in ('dynlib_get_list', 'dynlib_get_list2', 'recvmsg'):
                    returned[tid] = [entry, specs, set(), False, False, None]
        elif event == 'idout':
            name, field, slot, value = fields
            if name == '-' and field == 'version':
                continue
            packet = returned.get(tid)
            if packet is None or packet[0][0] != name:
                fail(tid, name, 'idout without matching successful return')
                continue
            entry, specs, seen, started, ended, count = packet
            if field == 'begin':
                if started or slot != 0 or value != 0:
                    fail(tid, name, 'invalid/duplicate idout begin')
                packet[3] = True
                continue
            if not started or ended:
                fail(tid, name, 'idout outside begin/end')
                continue
            if field == 'end':
                if slot != 0 or value != 0:
                    fail(tid, name, 'invalid idout end')
                packet[4] = True
                continue
            if (field, slot) in seen:
                fail(tid, name, 'duplicate idout field')
            seen.add((field, slot))
            spec = next((o for o in specs if o.field == field and
                         (slot == (o.offset//4 if field == 'fd' else 0) or
                          o.nullable and slot == -1)), None)
            if field == 'count' and slot == 0 and name in (
                    'dynlib_get_list', 'dynlib_get_list2', 'recvmsg'):
                packet[5] = value
                continue
            if spec is None and name in ('dynlib_get_list', 'dynlib_get_list2', 'recvmsg'):
                if field == ('fd' if name == 'recvmsg' else 'handle') and 0 <= slot < SONY_ID_ARRAY_LIMIT:
                    spec = IdOutput(name, field, 0)
            if spec is None or not 0 <= value < 1 << (spec.width*8) or slot == -1 and value != 0:
                fail(tid, name, 'invalid/unsupported idout field (or capture limit exceeded)')
            else:
                policies[tid, stamp, fields] = 'absent' if slot == -1 else spec.policy
    for tid in list(returned):
        finish(tid)
    if private_details is not None and failures:
        private_details.extend(failures)
    return policies, failures


def _sony_input_evidence(run):
    """Associate pointed-to inputs and exit observations with their own call.

    Inputs are observed at entry, including failed calls. Exit observations
    come after the source's attempted write, not from a fabricated return.
    """
    pending, seen, contexts, writes, failures = {}, set(), {}, {}, []
    norm = _normalizer(run)

    def fail(tid, reason):
        failures.append(f'{run.mode} {norm(tid)}: {reason}')

    def finish(tid):
        entry = pending.get(tid)
        if entry is None:
            return
        if (entry[0] == 'orbis_ipmimgr_call' and
                entry[1] & 0xffffffff in SONY_IPMI_CONTEXT_INPUTS and tid not in seen):
            fail(tid, 'IPMI context input behind pointer not recorded')
        if entry[0] == 'thr_exit' and entry[1] != 0 and tid not in seen:
            fail(tid, 'thr-exit-state-evidence-missing: exit destination write not recorded')
        pending.pop(tid, None)
        seen.discard(tid)

    for tid, stamp, event, fields in _record_order(run):
        if event == 'entry':
            finish(tid)
            pending[tid] = fields
        elif event in ('idin', 'idwrite'):
            entry = pending.get(tid)
            if tid in seen:
                fail(tid, 'duplicate identity input/write record')
                continue
            if event == 'idin':
                if (entry is not None and entry[0] in ('_umtx_op', 'orbis_umtx_op') and
                        fields[0] == entry[0] and fields[1] in ('owner32', 'owner64') and
                        fields[2] == 0 and 0 <= fields[3] < 1 << int(fields[1][5:])):
                    contexts[tid, stamp, fields] = fields[3]
                    seen.add(tid)
                    continue
                if (entry is None or entry[0] != 'orbis_ipmimgr_call' or
                        entry[1] & 0xffffffff not in SONY_IPMI_CONTEXT_INPUTS or
                        fields[:3] != ('orbis_ipmimgr_call', 'context', 0) or
                        not 0 <= fields[3] < 1 << 32):
                    fail(tid, 'invalid/unpaired IPMI context input')
                    continue
                contexts[tid, stamp, fields] = fields[3]
            else:
                if (entry is None or entry[0] != 'thr_exit' or entry[1] == 0 or
                        fields[:2] != ('thr_exit', 'state') or
                        fields[2] != entry[1] or fields[3] != 1):
                    fail(tid, 'invalid/unpaired thr_exit state observation')
                    continue
                writes[tid, stamp, fields] = (fields[2], tid)
            seen.add(tid)
        elif event == 'return':
            finish(tid)
    for tid in list(pending):
        finish(tid)
    return contexts, writes, failures


def _sony_handle_events(run, private_details=None):
    """Rename observed handles bijectively, after the raw RDX invariant check.

    Maps span all threads of one run, with separate allocator namespaces. EVF,
    OSEM and HID never reuse a number, even after close/delete. Budget slots can
    be reused after deletion (sce_budget.c:80-102,519), retaining their first
    canonical name: cross-run alias/reuse patterns must still match exactly.
    Failed creates introduce no identity. Unknown uses in the allocated range
    (including failing calls) and inconsistent reuse fail independently of
    cross-run equality. Impossible OSEM delete IDs stay exact and require ESRCH.
    """
    policies, failures = _sony_idout_evidence(run, private_details)
    contexts, writes, input_failures = _sony_input_evidence(run)
    failures += input_failures
    handles, pending, indices = defaultdict(dict), {}, defaultdict(int)
    events = []
    retired_budgets = set()
    norm = _normalizer(run)
    # TIDs are global, not per-process allocation indices (kern_thread.c:234).
    # Seed known streams, then extend only from successful identity outputs.
    tids = {t: norm(t) for t, _, _, _ in run.events}
    births, destinations, legacy_births = {}, {}, {}
    creation_entries, creation_returns = {}, {}
    creation_order = []
    tid_uses, origins, self_observations = defaultdict(list), defaultdict(list), {}
    parent_observations = {}
    transitioned = set()
    # Index exit observations independently of buffer interleaving. A parent's
    # read of 1 from this exact destination supplies the read-from edge; the
    # child's post-write observation need not precede that read's probe.
    completed = {(destination, writer) for destination, writer in writes.values()}
    # An identity is not knowledge: seed all validated outputs so serialization
    # cannot decide whether a use is known. Check each use's causal path below.
    for t, s, e, f in run.events:
        if (e == 'idout' and policies.get((t, s, f)) in ('tid-create', 'tid')
                and f[0] == 'orbis_thr_new' and 100001 <= f[3] <= 0x7fffffff):
            tids.setdefault(f[3], f'tid#{len(tids)}')
    allocated_tids = set()

    def tid_use(value, fail):
        tid_uses[value].append((tid, index, fields[0]))
        if value not in tids:
            fail('TID used before observed identity')
            return ('uncreated-tid', value)
        return tids[value]

    def tid_output(value, fail):
        if value not in tids:
            # FreeBSD sys/sys/proc.h:975-977, umtx.h:50-57. Low words
            # include completion/robust-mutex sentinels, never allocated TIDs.
            if not 100001 <= value <= 0x7fffffff:
                fail('TID output is not a global thread id; thread-output-transition-evidence-missing')
                return ('invalid-tid', value)
            tids[value] = f'tid#{len(tids)}'
        return tids[value]
    for tid, stamp, event, original in _sony_rdx_events(run)[0]:
        fields = list(original)
        index = indices[tid]
        if event in ('entry', 'return', 'idout', 'idin', 'idwrite', 'nosys', 'signal'):
            indices[tid] += 1

        def fail(reason):
            failures.append(f'{run.mode} {norm(tid)} record {index}: '
                            f'object handle violation for {fields[0]}: {reason}')
            if private_details is not None:
                private_details.append(f'{run.mode} {norm(tid)} record {index}: '
                                       f'{event} {original!r}; {reason}')

        if event == 'entry':
            name = fields[0]
            pending[tid] = original
            if name == 'orbis_thr_new':
                births.pop(tid, None)
                destinations.pop(tid, None)
                legacy_births.pop(tid, None)
                creation_entries[tid] = index
                creation_returns.pop(tid, None)
            # Direct TID consumers. Sentinel selectors remain exact.
            tid_index = SONY_TID_INPUTS.get(name)
            # sce_proc_info.c:43-55 accepts a PID in the low range too.
            if name == 'orbis_thr_get_name' and fields[1] >= 100000:
                tid_index = 1
            if tid_index is not None:
                value = fields[tid_index]
                sentinels = SONY_TID_SELECTORS.get(name, ())
                fields[tid_index] = (('fixed-tid-selector', value) if value in sentinels
                                     else tid_use(value, fail))
            # CPU_WHICH_TIDPID uses the global TID range, or a low PID.
            which_index = 1 if name == 'cpuset_setid' else 2
            if name in ('cpuset_setid', 'cpuset_getid', 'cpuset_getaffinity',
                        'orbis_cpuset_setaffinity'):
                if original[which_index] == 1 or (original[which_index] == SONY_CPU_WHICH_TIDPID and
                        original[which_index+1] >= 100000):
                    pos = which_index + 1
                    value = original[pos]
                    fields[pos] = (('fixed-tid-selector', value) if value in (-1, (1 << 64)-1)
                                   else tid_use(value, fail))
                if name == 'cpuset_setid':
                    value = original[3]
                    if value not in handles['cpuset']:
                        fail('cpuset_setid id used before observed creation')
                    else:
                        fields[3] = handles['cpuset'][value]
            family = SONY_HANDLE_USES.get(name)
            if family is not None:
                value = fields[1]
                # Default budgets and budget_get's negative policy/error
                # selectors are ABI constants, not allocated identities.
                if _sony_impossible_osem_delete(original):
                    fields[1] = ('invalid-osem-delete-id', value)
                elif family == 'budget' and (0 <= value < 4 or
                        name == 'orbis_budget_get' and (
                            -5 <= value <= -1 or (1 << 64)-5 <= value < 1 << 64)):
                    fields[1] = ('budget-id', value)
                elif value not in handles[family]:
                    fail('id used before creation')
                else:
                    fields[1] = handles[family][value]
            elif name == 'orbis_ipmimgr_call' and fields[1] in SONY_IPMI_KID_INPUTS:
                if fields[2] not in handles['ipmi']:
                    fail('id used before observed creation: IPMI creation output not recorded')
                else:
                    fields[2] = handles['ipmi'][fields[2]]
            elif name == 'orbis_ioctl' and fields[2] & 0xffffffff in SONY_HID_HANDLE_INPUTS:
                fail('HID handle input behind pointer not recorded')
            # Per-image IDs must remain exact, even on an accidental numeric
            # collision with this run's PID/TID in the generic normalizer.
            elif name in SONY_EXACT_HANDLE_INPUTS:
                fields[1] = ('exact-object-id', fields[1])
        elif event == 'return':
            name = fields[0]
            entry = pending.pop(tid, None)
            if name == 'orbis_thr_new' and entry is not None and entry[0] == name and fields[3] == 0:
                creation_returns[tid] = index
            if entry is not None and entry[0] == name and _sony_impossible_osem_delete(entry):
                # READ: sce_sema.c:221-230,515-518,550-552: no matching
                # handle is possible; delete has no earlier argument checks.
                if fields[3] != 3:  # FreeBSD ESRCH
                    fail('impossible OSEM delete id must return ESRCH')
            family = SONY_HANDLE_CREATORS.get(name)
            if (name == 'orbis_ioctl' and entry is not None and entry[0] == name
                    and entry[2] & 0xffffffff == SONY_HID_REGISTER):
                family = 'hid'
            if family is not None:
                if entry is None or entry[0] != name:
                    fail('missing matching creation entry')
                elif fields[3] == 0:
                    value = fields[1]
                    minimum = 4 if family == 'budget' else 0x10001 if family == 'hid' else 1
                    maximum = 19 if family == 'budget' else 0x7fffffff
                    if not minimum <= value <= maximum:
                        fail('invalid allocated id')
                    elif value in handles[family] and not (
                            family == 'budget' and value in retired_budgets):
                        fail('id reused by another creation')
                    else:
                        if value not in handles[family]:
                            handles[family][value] = f'{family}#{len(handles[family])}'
                        if family == 'budget':
                            retired_budgets.discard(value)
                        fields[1] = handles[family][value]
                else:
                    fields[1] = ('failed-creation-result', fields[1])
            elif name == 'orbis_budget_getid' and fields[3] == 0:
                value = fields[1]
                if 0 <= value < 4:
                    fields[1] = ('budget-id', value)
                elif value not in handles['budget']:
                    fail('id used before creation')
                else:
                    fields[1] = handles['budget'][value]
            elif name in SONY_EXACT_HANDLE_RESULTS:
                fields[1] = ('exact-object-id', fields[1])
                if name == 'compat10.pipe':
                    fields[2] = ('exact-object-id', fields[2])
            elif (name == 'fcntl' and entry is not None and entry[0] == name
                  and entry[2] in (0, 10, 17, 18, 23)):
                # READ FreeBSD sys/sys/fcntl.h:273-308: fd dup commands.
                fields[1] = ('exact-object-id', fields[1])
            if name == 'orbis_budget_delete' and fields[3] == 0 and entry is not None:
                retired_budgets.add(entry[1])
        elif event == 'idin':
            if (tid, stamp, original) in contexts:
                value = fields[3]
                if fields[0] in ('_umtx_op', 'orbis_umtx_op'):
                    flag = 1 << (int(fields[1][5:]) - 1)
                    owner = value & (flag - 1)
                    if owner == 0 or fields[1] == 'owner32' and value in (0x80000010, 0x80000011):
                        fields[3] = ('fixed-umtx-owner', value)
                    else:
                        fields[3] = ('umtx-owner', value & flag, tid_use(owner, fail))
                elif value not in handles['ipmi-context']:
                    fail('IPMI context used before observed creation')
                else:
                    fields[3] = handles['ipmi-context'][value]
            fields[2] = ('input-slot', fields[2])
        elif event == 'idwrite':
            fields[2] = ('state-destination', fields[2])
            fields[3] = ('exact-exit-state', fields[3])
        elif event == 'idout':
            policy = policies.get((tid, stamp, original))
            value = fields[3]
            if policy in ('ipmi', 'ipmi-context', 'cpuset', 'lvd'):
                maximum = 0xfffffffe if policy == 'ipmi-context' else 0x7fffffff
                minimum = 0 if policy == 'lvd' else 1
                if not minimum <= value <= maximum:
                    fail('invalid allocated id')
                elif value in handles[policy]:
                    fail('id reused by another creation')
                else:
                    handles[policy][value] = f'{policy}#{len(handles[policy])}'
                    fields[3] = handles[policy][value]
            elif policy in ('ipmi-use', 'cpuset-use'):
                family = policy.removesuffix('-use')
                if policy == 'ipmi-use' and value == 0xffffffff:
                    fields[3] = ('fixed-object-id', value)  # wake/no connection
                elif value not in handles[family]:
                    fail('output id used before observed creation')
                else:
                    fields[3] = handles[family][value]
            elif policy == 'tid-create':
                if not 100001 <= value <= 0x7fffffff:
                    fail('TID output is not a global thread id')
                if value in allocated_tids:
                    fail('TID reused by another creation')
                allocated_tids.add(value)
                births[tid] = value
                origins[value].append((tid, creation_returns.get(tid)))
                fields[3] = tid_output(value, fail)
            elif policy == 'destination':
                destinations.setdefault(tid, {})[fields[1]] = value
                fields[3] = ('tid-destination', value)
            elif policy == 'creation-stamp':
                # kern_thr.c:258,298-301; sce_thread.c:270-273,365:
                # entry -> initialization -> child publication and parent
                # return. The callback's packet proves these edges, regardless
                # of the timestamp value (including creator CPU migration).
                creation_order.append((tid, index, fields[0], value,
                                       creation_entries.get(tid),
                                       creation_returns.get(tid), births.get(tid)))
                fields[3] = 'creation observed through causal syscall path'
            elif policy == 'tid':
                if fields[0] == 'thr_self':
                    if value != tid:
                        fail('thr_self output differs from its own thread identity')
                    else:
                        self_observations.setdefault(tid, index)
                    fields[3] = tid_output(value, fail)
                elif tid in births:
                    birth = births[tid]
                    dest = destinations.get(tid, {}).get(fields[1] + '-destination')
                    if not dest:
                        fail('non-null TID output has no original destination')
                    completion = bool(dest and (dest, birth) in completed)
                    transition = (tid, dest, birth)
                    if (value == 1 and completion):
                        transitioned.add(transition)
                    elif value != birth or transition in transitioned:
                        fail('thread-output-transition-evidence-missing: output differs from creation TID '
                             'without matching destination and exit observation')
                    elif dest:
                        parent_observations.setdefault((birth, tid), index)
                    # An output observation is evidence, not a consuming use.
                    # A completion word proves the transition but reveals no TID.
                    fields[3] = tid_output(birth, fail)
                else:
                    if value not in tids and not 100001 <= value <= 0x7fffffff:
                        fail(f'output {fields[1]} TID has no observed thread identity; '
                             'thread-output-transition-evidence-missing')
                    if tid in legacy_births and legacy_births[tid] != value:
                        fail('child/parent TID outputs disagree without transition evidence')
                    if tid not in legacy_births:
                        if value in allocated_tids:
                            fail('TID reused by another creation')
                        allocated_tids.add(value)
                        origins[value].append((tid, creation_returns.get(tid)))
                    legacy_births[tid] = value
                    parent_observations.setdefault((value, tid), index)
                    fields[3] = tid_output(value, fail)
            else:
                if policy == 'absent' and fields[0] == 'orbis_thr_new' and tid in births:
                    if destinations.get(tid, {}).get(fields[1] + '-destination') != 0:
                        fail('absent TID output has a non-null original destination')
                fields[3] = ('exact-output', value)
            fields[2] = ('output-slot', fields[2])
        events.append((tid, stamp, event, tuple(fields)))
    for tid, index, name, value, entry, successful_return, birth in creation_order:
        reason = None
        if entry is None or successful_return is None or birth is None:
            reason = 'creation timestamp lacks matching successful syscall and TID'
        elif not 0 < value < 1 << 64:
            reason = 'invalid creation timestamp observation'
        elif entry >= successful_return or tid == birth:
            reason = 'invalid causal thread creation path'
        if reason:
            failures.append(f'{run.mode} {norm(tid)} record {index}: '
                            f'object handle violation for {name}: {reason}')
    for value, uses in tid_uses.items():
        if value not in origins:
            continue  # Pre-existing stream identity; no creation claimed here.
        for user, index, name in uses:
            learned = (user == value and index > self_observations.get(user, float('inf'))
                       or any(user == parent and ret is not None and index > ret
                              and index > parent_observations.get((value, parent), float('inf'))
                              for parent, ret in origins[value]))
            if not learned:
                failures.append(f'{run.mode} {norm(user)} record {index}: '
                                f'object handle violation for {name}: '
                                'TID use lacks recorded happens-before path')
    return events, failures


def _sony_signature(run):
    kept = {(tid, stamp) for tid, stamp, _, _ in _sony_events(run)}
    events = [row for row in _sony_handle_events(run)[0] if row[:2] in kept]
    signature = _signature(run, events)
    if run.fixture in SONY_VALIDATORS:
        # Only named, independently validated record fields vary across runs.
        # All syscall arguments/returns and signals still use the full signature.
        # M3 also shares this comparator; its observer validates its own payload.
        try:
            payload = _sony_fixture_payload(run)
        except ValueError:
            # Keep first-divergence diagnostics available for invalid evidence.
            # The independent validator below still rejects this run.
            payload = ('invalid fixture evidence', run.stdout)
        signature = (payload, *signature[1:])
    if run.fixture not in SONY_JOIN_NORMALIZATION:
        return signature
    return _sony_join_signature(signature, run.fixture)


def _sony_join_signature(signature, fixture='xlate_lk_thr'):
    """Remove only the measured optional join wait, keeping all raw evidence.

    The registered sources have one create/join and a defined post-join call.
    V6d identifies the wait by the created child and that child's validated
    thr_exit state observation, not by an address or a timestamp window.
    Only a contiguous suffix immediately before that call may vary. The
    surrounding streams (including creation and completion) still compare
    exactly, and the independent identity/RDX validators still check every call.
    No mutex operation, timeout, error, or unmeasured wake form is folded.
    """
    streams = {tid: list(rows) for tid, rows in signature[2].items()}
    rows = streams.get('T0', [])
    creations = [i for i, (e, f) in enumerate(rows) if e == 'return'
                 and f[0] == 'orbis_thr_new' and f[1] == f[3] == 0]
    if len(creations) != 1:
        return signature
    # These boundaries follow join in the authored sources. Time's first
    # post-create sysctl begins phase(2); MXCSR's proc-param call begins its
    # module lookup; CPU's stdout write publishes the completed record.
    def boundary(e, f):
        if e != 'entry':
            return False
        if fixture == 'xlate_lk_thr':
            return f[0] == 'write' and f[1] == (1 << 64)-1 and f[3] == 0x4f50
        if fixture == 'xlate_lk_time':
            return f[0] in ('orbis_sysctl', '__sysctl')
        if fixture == 'xlate_lk_mxcsr':
            return f[0] == 'dynlib_get_proc_param'
        if fixture == 'xlate_lk_cpuid':
            # Module diagnostics also write stdout. Only the unique authored
            # XCP3 record closes join; an earlier write cannot delimit a wait.
            return f[0] == 'write' and f[1] == 1 and f[3] == 816
        return False
    markers = [i for i, (e, f) in enumerate(rows) if i > creations[0] and boundary(e, f)]
    if fixture in ('xlate_lk_time', 'xlate_lk_mxcsr'):
        markers = markers[:1]
    if len(creations) != 1 or len(markers) != 1 or creations[0] >= markers[0]:
        return signature
    start, marker = creations[0], markers[0]
    children = [f[3] for e, f in rows[start+1:marker] if e == 'idout'
                and f[:2] == ('orbis_thr_new', 'created-tid')]
    ends = [i for i in range(start+1, marker) if rows[i][0] == 'idout'
            and rows[i][1][:2] == ('orbis_thr_new', 'end')]
    if len(children) != 1 or len(ends) != 1 or children[0] == 'T0':
        return signature
    child = children[0]
    exits = [f[1] for e, f in streams.get(child, []) if e == 'entry' and f[0] == 'thr_exit']
    if len(exits) != 1 or exits[0] == 0:
        return signature
    word = exits[0]
    completion = ('idwrite', ('thr_exit', 'state', ('state-destination', word),
                              ('exact-exit-state', 1)))
    if streams[child].count(completion) != 1:
        return signature
    i = marker
    while i-2 > ends[0]:
        entry, ret = rows[i-2:i]
        name = entry[1][0]
        # FreeBSD umtx.h: WAIT=2; thr_umtx.c:_thr_umtx_wait uses the
        # child's TID and a null timeout. V6d observed only successful WAIT.
        if (name not in ('_umtx_op', 'orbis_umtx_op')
                or entry != ('entry', (name, word, 2, child, 0, 0, 0))
                or ret != ('return', (name, 0, 'preserved caller RDX', 0))):
            break
        i -= 2
    streams['T0'] = rows[:i] + rows[marker:]
    return signature[0], signature[1], streams


def _sony_differences(native, other, private_details=None):
    n, t = _sony_signature(native), _sony_signature(other)
    # Validate both runs even if they contain the same wrong secondary result.
    failures = (_sony_rdx_events(native, private_details)[1]
                + _sony_rdx_events(other, private_details)[1]
                + _sony_handle_events(native, private_details)[1]
                + _sony_handle_events(other, private_details)[1])
    differences = []
    for thread in sorted(n[2].keys() | t[2].keys()):
        a, b = n[2].get(thread, []), t[2].get(thread, [])
        index = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        if index < max(len(a), len(b)):
            if private_details is not None:
                private_details.append(f'{thread} record {index}: {native.mode} '
                                       f'{a[index:index+1]!r}; {other.mode} {b[index:index+1]!r}')
            changed = ([i for i, (x, y) in enumerate(zip(a[index][1][1:], b[index][1][1:]))
                        if x != y] if index < min(len(a), len(b))
                       and a[index][0] == b[index][0] == 'entry' else [])
            def record(rows):
                if index >= len(rows):
                    return '<end>'
                event, fields = rows[index]
                if event == 'entry':
                    return f'entry {fields[0]}'
                if event == 'return':
                    return f'return {fields[0]} ' + (f'errno {fields[-1]}' if fields[-1] else 'ok')
                if event == 'idout':
                    return f'idout {fields[0]} field {fields[1]}'
                return event
            differences.append(f'{thread} record {index}: {native.mode} {record(a)}; '
                               f'{other.mode} {record(b)}')
            if changed:
                differences[-1] += f'; argument indices differ: {changed}'
            if index < min(len(a), len(b)) and a[index][0] == b[index][0] == 'return':
                fields = [name for name, x, y in zip(('syscall', 'retval[0]', 'retval[1]', 'errno'),
                                                    a[index][1], b[index][1]) if x != y]
                differences[-1] += '; return fields differ: ' + ', '.join(fields)
            if index < min(len(a), len(b)) and a[index][0] == b[index][0] == 'idout':
                fields = [name for name, x, y in zip(('syscall', 'field', 'slot', 'value'),
                                                    a[index][1], b[index][1]) if x != y]
                differences[-1] += '; output fields differ: ' + ', '.join(fields)
            differences[-1] += f'; records {len(a)}/{len(b)}'
            if native.fixture in ('xlate_lk_thr', 'xlate_lk_mxcsr') and any(
                    row and row[0] == 'entry' and row[1][0] == 'orbis_umtx_op'
                    and row[1][2] in (17, 23) for row in (a[index:index+1] + b[index:index+1])):
                # A diagnostic name, never an accepted stop or normalization.
                # The trace alone does not establish why contention differed.
                differences.append('named divergence M2T_JOIN_MUTEX_PATH_UNRESOLVED '
                                   '(17 wait / 23 wake2; comparison remains strict)')
    if n[0] != t[0]:
        differences.append('stdout bytes differ (see private raw logs)')
    if n[1] != t[1]:
        differences.append(f'status native {n[1]}; other {t[1]}')
    return differences + failures


def _sony_progress(native, other):
    n = _sony_signature(native)[2].get('T0', [])
    t = _sony_signature(other)[2].get('T0', [])
    prefix = next((i for i, (a, b) in enumerate(zip(n, t)) if a != b), min(len(n), len(t)))
    return prefix, len(n), bool(_sony_marker(other)) if other.fixture in M2T1_IMAGES else bool(other.stdout)


def _sony_record_write(run, size):
    return _sony_stdout_writes(run, [size])


def _sony_stdout_writes(run, sizes):
    """Split the final authored writes from calibrated module stdout.

    Use traced write boundaries, never a magic-byte search: module output can
    precede the fixture, but no output may follow its declared record. Account
    for every byte and successful write, including the prefix. Callers retain
    that prefix verbatim in the differential signature.
    """
    writes = [(t, s, f) for t, s, f in run.rows('entry') if f[0] == 'write' and f[1] == 1]
    _need(len(writes) >= len(sizes) and [f[3] for _, _, f in writes[-len(sizes):]] == sizes,
          'fixture record: missing/duplicate/wrong-sized stdout write')
    _need(sum(f[3] for _, _, f in writes) == len(run.stdout),
          'fixture record: stdout length differs from traced writes')
    for tid, stamp, entry in writes:
        size = entry[3]
        stream = [row for row in _record_order(run) if row[0] == tid]
        pos = stream.index((tid, stamp, 'entry', entry))
        _need(pos + 1 < len(stream) and stream[pos+1][2] == 'return'
              and stream[pos+1][3][0:2] == ('write', size) and stream[pos+1][3][3] == 0,
              'fixture record: missing successful stdout write return')
    size = sum(sizes)
    return run.stdout[:-size], run.stdout[-size:]


def _sony_time_payload(run):
    prefix, record = _sony_record_write(run, 42 * 8)
    words = list(struct.unpack('<42Q', record))
    _need(words[:3] == [0x54494d453354, 1, 1000000], 'time: schema or error cap differs')
    _need(words[3:24] == [1] * 21,
          'time: lookup/errors/fixed base/frequency/ordered progress or clock relation failed')
    _need(all(value <= words[2] for value in words[24:]),
          'time: conversion distance or sampling bracket exceeds 1 ms')
    # These are the nine bounded (width,distance) observations, never raw
    # timestamps or sysctl results. Retain the original record in private logs.
    words[24:] = [0] * 18
    return prefix + struct.pack('<42Q', *words)


def _sony_mxcsr_payload(run):
    prefix, record = _sony_record_write(run, 39 * 8)
    words = list(struct.unpack('<39Q', record))
    _need(words[:10] == [0x3152584d, 0x9fc0, 0x37f, 0x9fc0, 0x37f,
                        1, 1, 0x9fc0, 0x37f, 0],
          'MXCSR: main/child defaults, completion, original-libc binding, restoration or failures differ')
    bitmap = 0
    for i, mode in enumerate((0x9fc0, 0x1f80, 0x9fc0, 0x1f80)):
        start = 11 + 7*i
        requested, a, b, controls, sticky, cw, consumed = words[start:start+7]
        _need((requested, a, b, controls, cw, consumed) ==
              (mode, 0xfffffffffffff if i % 2 else 0, i % 2, mode, 0x37f, 1),
              'MXCSR: same-site numeric result, controls, FPUCW or parse completion differs')
        _need(sticky <= 0x3f, 'MXCSR: invalid sticky observation')
        if i < 3 and sticky == 0x30:
            bitmap |= 1 << i
        words[start+4] = 0  # N1 only; no other MXCSR bits are exempt.
    _need(words[10] == bitmap, 'MXCSR: N1 PS4 match bitmap contradicts raw observations')
    words[10] = 0
    return prefix + struct.pack('<39Q', *words)


CPU_QUERIES = ((0, 0), (1, 0), (0xb, 0), (0xb, 1), (0xb, 2),
               (0xb, 3), (0xb, 255), (0x1f, 0), (0x1f, 255),
               (0x80000001, 0), (0x8000001e, 0))
SONY_CPU_RULE = 'reference-slot-topology-v1'


@lru_cache(maxsize=1)
def _sony_cpu_profile():
    """Read P's exact embedded data, not an independently maintained feature list."""
    root = Path(__file__).resolve().parents[2] / 'runtime/orbis-xlate/profiles'
    data = (root / 'reference.cpuid').read_bytes()
    _need(hashlib.sha256(data).hexdigest() == (root / 'reference.sha256').read_text().split()[0],
          'CPU: embedded reference hash differs')
    constants, indexed, invalid, fields = {}, {}, {}, {}
    for line in data.decode('ascii').splitlines():
        if not line or line.startswith('#'):
            continue
        key, value = line.split('=', 1)
        if key in ('constant', 'indexed', 'invalid', 'topology'):
            row = tuple(int(n, 0) for n in value.split(','))
            if key == 'constant':
                constants[row[0]] = row[1:]
            elif key == 'indexed':
                indexed[row[:2]] = row[2:]
            elif key == 'topology':
                leaf, first, a, b, c, d = row
                for sub in range(first, 256):
                    indexed[leaf, sub] = (a, b, c & ~255 | sub, d)
                invalid[leaf] = row[2:]
            else:
                invalid[row[0]] = row[1:]
        else:
            fields[key] = value
    _need(fields['out_of_range'] == 'highest-basic', 'CPU: unsupported reference range policy')
    def query(leaf, sub):
        # The witness has no hypervisor/Centaur queries. O6 has no Centaur
        # range; QEMU redirects overflow to highest basic, preserving ECX.
        if (leaf < 0x40000000 and leaf > constants[0][0] or
                leaf >= 0x80000000 and leaf > constants[0x80000000][0]):
            leaf = constants[0][0]
        return constants.get(leaf, indexed.get((leaf, sub), invalid.get(leaf, (0,)*4)))
    topology = {leaf for leaf in (0xb, 0x1f)
                if any(l == leaf and row[2] & 0xff00 for (l, _), row in indexed.items())}
    return (int(fields['xcr0'], 0), tuple(query(*q) for q in CPU_QUERIES), topology,
            constants[0x80000000][0] >= 0x8000001e)


def _sony_cpu_reference():
    return _sony_cpu_profile()[:2]


def _sony_cpu_payload(run):
    prefix, record = _sony_record_write(run, 816)
    words = list(struct.unpack('<204I', record))
    _need(words[:4] == [0x33504358, 1, 4, 200], 'CPU: schema differs')
    xcr0, reference, topology, amd_in_range = _sony_cpu_profile()
    for i, (role, phase) in enumerate(((0, 0), (1, 0), (0, 1), (1, 1))):
        start = 4 + 50*i
        r, p, before, after, lo, hi = words[start:start+6]
        _need((r, p) == (role, phase) and before == after and before < 8,
              'CPU: role/phase or migration/AUX bracket differs')
        _need(lo | hi << 32 == xcr0, 'CPU: runtime XCR0 differs from reference')
        if run.mode == 'xlate':
            _need(before == role, 'CPU: modeled parent/child ID must be stable slots 0/1')
        for j, ((leaf, sub), expected) in enumerate(zip(CPU_QUERIES, reference)):
            pos = start + 6 + j*4
            actual = words[pos:pos+4]
            wanted = list(expected)
            # Only materialized topology gets overrides, including its tails.
            if leaf == 1:
                wanted[1] = wanted[1] & 0xffffff | before << 24
            elif leaf in topology:
                wanted[3] = before
            elif leaf == 0x8000001e and amd_in_range and (
                    run.mode != 'xlate' or reference[9][2] & (1 << 22)):
                # reference-slot-topology-v1: native QEMU dispatches this
                # in-range leaf even with -topoext (as validated at startup
                # in cpu.rs). Translation retains the immutable reference
                # reply unless TopoExt is advertised. Validate each leg's
                # IDs against AUX before replacing them for comparison.
                # One package, eight cores, one thread/core: node stays zero.
                wanted[0] = before
                wanted[1] = wanted[1] & ~255 | before
            _need(actual == wanted, 'CPU: identity/topology or reference feature bits differ')
            words[pos:pos+4] = expected
        words[start+2:start+4] = [0, 0]
    _need(len(_sony_marker(run)) == 1, 'CPU: missing/duplicate T0 main marker')
    return prefix + struct.pack('<204I', *words)


def _sony_lazy_supplement(out, image, runs):
    if not image.startswith('xlate_lk_lazy_'):
        return
    _need(re.findall(r'^xl-kernel-rc=(\d+)$', out, re.M) == ['0'],
          'lazy: missing/failed kernel diagnostic capture')
    blocks = re.findall(r'^XL-KERNEL-BEGIN\n([\s\S]*?)^XL-KERNEL-END$', out, re.M)
    _need(len(blocks) == 1 and out.splitlines().count('XL-KERNEL-BEGIN') == 1
          and out.splitlines().count('XL-KERNEL-END') == 1,
          'lazy: missing/duplicate kernel diagnostic framing')
    text = re.findall(r'^xl-host-text (0x[0-9a-f]+) (0x[0-9a-f]+)$', out, re.M)
    _need(bool(text), 'lazy: missing translator executable text ranges')
    ranges = tuple((int(a, 16), int(b, 16)) for a, b in text)
    _need(len(set(ranges)) == len(ranges) and all(XI_AMD64_HOLE_LO <= a < b <= XI_AMD64_HOLE_HI
                                               for a, b in ranges),
          'lazy: invalid translator executable text ranges')
    for (name, mode), run in runs.items():
        if name != image:
            continue
        run.host_text = ranges
        # Kernel msgbuf may contain previous fixtures. Attribute by exact PID;
        # retain every line of this PID, including a wrong import/context.
        diagnostics, mirrors = [], []
        for line in blocks[0].splitlines():
            if not (re.search(rf'\bpid {run.pid}(?:\s|$)', line) and 'dynlib lazy-' in line):
                continue
            # dmesg -a includes syslogd's timestamped copies of kernel lines.
            # Accept one exact mirrored set only; duplicate original messages,
            # unmatched mirrors and conflicting context must still fail.
            mirror = re.fullmatch(r'[A-Z][a-z]{2} [ \d]\d \d{2}:\d{2}:\d{2} '
                                  r'\S+ kernel: (dynlib lazy-.*)', line)
            (mirrors if mirror else diagnostics).append(mirror[1] if mirror else line)
        _need(not mirrors or sorted(mirrors) == sorted(diagnostics),
              'lazy: kernel/syslog diagnostic copies differ')
        run.lazy_diagnostics = tuple(diagnostics)


def _sony_lazy_payload(run):
    mode = SONY_COMMANDS[run.fixture][1]
    endings = {'observe': 'observe done', 'forged': 'forged EINVAL unchanged', 'real': 'real calling'}
    verified = 'xlate-lazy: pending verified\n'
    ending = 'xlate-lazy: ' + endings[mode] + '\n'
    # state_line() writes 206 bytes: seven fixed-width hexadecimal fields.
    _, record = _sony_stdout_writes(run, [206, len(verified), len(ending)])
    try:
        text = record.decode('ascii')
    except UnicodeDecodeError:
        raise ValueError('lazy: non-ASCII fixture output') from None
    pattern = (r'xlate-lazy: state slot=(0x[0-9a-f]{16}) pending=(0x[0-9a-f]{16}) '
               r'continuation=(0x[0-9a-f]{16}) plt0=(0x[0-9a-f]{16}) '
               r'resolver=(0x[0-9a-f]{16}) ordinal=(0x[0-9a-f]{16}) handle=(0x[0-9a-f]{16})\n')
    state = re.match(pattern, text)
    _need(state is not None, 'lazy: missing/truncated own live state')
    slot, pending, continuation, plt0, resolver, ordinal, handle = (int(v, 16) for v in state.groups())
    _need(slot > 0 and slot % 8 == 0 and pending == continuation and continuation > 6
          and plt0 > 0 and resolver > 0 and ordinal == 0 and 0 < handle <= 0x7fffffff,
          'lazy: invalid pending slot, continuation, resolver or import context')
    _need(text[state.end():] == verified + ending,
          'lazy: missing mode evidence or unexpected return')
    _need(not run.rows('nosys'), 'lazy: unexpected nosys')
    # Original-module initialization also loads PRXs. Identify our own load by
    # its live handle and require the matching successful call/output packet;
    # every other load remains in the full calibrated signature.
    handles = [(t, s, f) for t, s, f in run.rows('idout')
               if f[:2] == ('dynlib_load_prx', 'handle') and f[3] == handle]
    _need(len(handles) == 1,
          'lazy: missing own PRX load/handle evidence')
    tid, stamp, fields = handles[0]
    stream = [row for row in _record_order(run) if row[0] == tid]
    pos = stream.index((tid, stamp, 'idout', fields))
    _need(pos >= 3 and pos + 1 < len(stream)
          and stream[pos-3][2] == 'entry' and stream[pos-3][3][0] == 'dynlib_load_prx'
          and stream[pos-2][2] == 'return' and stream[pos-2][3][0] == 'dynlib_load_prx'
          and stream[pos-2][3][1] == stream[pos-2][3][3] == 0
          and stream[pos-1][2:] == ('idout', ('dynlib_load_prx', 'begin', 0, 0))
          and stream[pos+1][2:] == ('idout', ('dynlib_load_prx', 'end', 0, 0)),
          'lazy: missing own PRX load/handle evidence')
    _need(len(run.rows('exit')) == 1, 'lazy: missing terminal process exit')
    _need(run.status == (138 if mode == 'real' else 0), 'lazy: wrong terminal status (exit 70 is failure)')
    calls = [(t, s, f) for t, s, f in run.rows('entry')
             if f[0] == 'orbis_mdbg_service' and f[1] == 0x4f504c54]
    _need(len(calls) == (mode != 'observe'), 'lazy: missing/duplicate/unexpected OPLT/601')
    rip, result = run.rows('lazy-rip'), run.rows('lazy-result')
    _need(len(rip) == len(result) == len(calls), 'lazy: missing/duplicate admission RIP/result evidence')
    signals = run.rows('signal')
    if mode != 'real':
        _need(any(f[0] == '_exit' and f[1] == 0 for _, _, f in run.rows('entry')),
              'lazy: missing normal process exit')
    if mode == 'observe':
        _need(not signals and not run.lazy_diagnostics, 'lazy observe: unexpected signal or admission')
    else:
        tid, stamp, entry = calls[0]
        _need(entry[2:4] == (handle, ordinal), 'lazy: OPLT handle/ordinal differs from live state')
        _need(rip[0][0] == result[0][0] == tid, 'lazy: admission evidence is on the wrong thread')
        stream = [row for row in _record_order(run) if row[0] == tid]
        entry_pos = stream.index((tid, stamp, 'entry', entry))
        rip_pos = stream.index((*rip[0][:2], 'lazy-rip', rip[0][2]))
        result_pos = stream.index((*result[0][:2], 'lazy-result', result[0][2]))
        _need(entry_pos < rip_pos < result_pos
              and result[0][2] == (handle, ordinal, 0 if mode == 'real' else 22),
              'lazy: admission arguments, order or result differs')
        guest, host = rip[0][2]
        if run.mode == 'xlate':
            _need(any(a <= host < b for a, b in run.host_text) and host != guest,
                  'lazy: host tf_rip is not in translator executable text')
        else:
            _need(host == guest, 'lazy: native tf_rip differs from guest RIP')
        if mode == 'forged':
            _need(guest != resolver+21 and not signals and not run.lazy_diagnostics,
                  'lazy forged: admission accepted or signal/diagnostic observed')
            # Initialization can also call 601. Check the return immediately
            # following this OPLT admission, not unrelated earlier operations.
            returned = stream[result_pos+1:result_pos+2]
            _need(bool(returned) and returned[0][2] == 'return'
                  and returned[0][3][0:2] == (entry[0], 0) and returned[0][3][3] == 22,
                  'lazy forged: missing EINVAL syscall return')
        else:
            _need(guest == resolver+21, 'lazy real: accepted guest RIP is not resolver continuation')
            _need(len(signals) == 1 and signals[0][0] == tid
                  and signals[0][2] == (10, 3, 9, resolver+19),
                  'lazy real: missing exact terminal SIGBUS/BUS_OBJERR at owned stub')
            signal_pos = stream.index((*signals[0][:2], 'signal', signals[0][2]))
            _need(rip_pos < signal_pos < result_pos, 'lazy real: signal outside admitted call')
            # Own symbol's NID is derived by the independent fixture reader.
            from dynlib_oracle import nid
            miss = (f'dynlib lazy-miss m2t3absent m2t3absent {nid("xlate_lazy_missing")} '
                    f'pid {run.pid} comm xlate_lk_lazy')
            context = (f'dynlib lazy-context importer xlate_lazy handle {handle} ordinal {hex(ordinal) if ordinal else "0"} '
                       f'provider-state absent pid {run.pid}')
            _need(len(run.lazy_diagnostics) == 2 and
                  any(line.endswith(miss) for line in run.lazy_diagnostics) and
                  any(line.endswith(context) for line in run.lazy_diagnostics),
                  'lazy real: missing/duplicate/wrong own-import diagnostic or provider present')
            # Nothing may execute after the terminal signal (metadata is not
            # guest execution). A resumed stub/_exit is not an accepted miss.
            _need(not any(e in ('entry', 'signal', 'nosys', 'lazy-rip')
                          for t, s, e, f in stream[signal_pos+1:]), 'lazy real: guest resumed after terminal signal')
            returns = [f for t, s, e, f in stream[signal_pos+1:] if e == 'return']
            _need(len(returns) == 1 and all(f[0] == entry[0] and f[1] == f[3] == 0 for f in returns),
                  'lazy real: unexpected syscall return after terminal signal')
    return run.stdout  # No address, syscall argument, or signal masking.


SONY_VALIDATORS = {'xlate_lk_time': _sony_time_payload, 'xlate_lk_mxcsr': _sony_mxcsr_payload,
                   'xlate_lk_cpuid': _sony_cpu_payload,
                   **{f'xlate_lk_lazy_{m}': _sony_lazy_payload for m in ('observe', 'forged', 'real')}}


def _sony_fixture_payload(run):
    if run.fixture in M2T1_IMAGES:
        return run.stdout
    if run.fixture.startswith('xlate_lk_lazy_'):
        return SONY_VALIDATORS[run.fixture](run)
    _need(run.status == 0, 'fixture: nonzero exit (including translator exit 70)')
    _need(not run.rows('signal') and not run.rows('nosys'), 'fixture: unexpected signal/nosys')
    payload = SONY_VALIDATORS[run.fixture](run)
    creates = [(t, s, f) for t, s, f in run.rows('entry') if f[0] == 'orbis_thr_new']
    _need(len(creates) == 1 and any(f[0] == 'orbis_thr_new' and f[3] == 0
                                   for _, _, f in run.rows('return')),
          'fixture: missing/failed original-libkernel child creation')
    _need(any(t != creates[0][0] and f[0] == 'thr_exit' for t, _, f in run.rows('entry')),
          'fixture: missing child completion')
    _need(len(run.rows('exit')) == 1 and any(f[0] == '_exit' and f[1] == 0
                                            for _, _, f in run.rows('entry')),
          'fixture: missing normal process exit')
    return payload


def _sony_calibrate(image, runs, private_details=None):
    _need(all((image, m) in runs for m in ('native1', 'native2')), 'missing native calibration run')
    n, n2 = (runs[image, m] for m in ('native1', 'native2'))
    for r in (n, n2):
        _sony_fixture_payload(r)
        _need(not r.native and not any(e.startswith('xi ') or e == 'mmap' for _, _, e, _ in r.events),
              f'{r.mode}: native run has XI/native census records')
    differences = _sony_differences(n, n2, private_details)
    _need(not differences, 'calibration: ' + '; '.join(differences)
          + '; native1 vs native2 failed; translated differential not evaluated')
    for r in (n, n2):
        if image in M2T1_IMAGES:
            _need(r.status == (7 if image == 'xlate_lk_empty' else 0), f'{r.mode}: unexpected native status')
            _need(len(_sony_marker(r)) == 1, f'{r.mode}: missing or duplicate T0 main marker')
    return n


def _sony_proof(run, out, *, fatal=False):
    span = _proof(run, fatal=fatal)
    layout = re.findall(r'^xl-layout (\d+) (\d+)$', out, re.M)
    _need(len(layout) == 1, 'expected one xl-layout line')
    la57, lower = map(int, layout[0])
    _need(la57 == 0 and lower in (0, 1), 'unsupported xl-layout la57/lower')
    _need(span == (1 << 47) - 0x1000 * lower and span >= STACK_HI + 0x1000,
          'CONFIG span does not match xl-layout or cover the Sony shared page')
    pin = int((Path(__file__).resolve().parents[2] / 'runtime/orbis-xlate/X86JIT_COMMIT').read_text().strip()[:16], 16)
    _need(_reports(run, 5)[0][1] == pin, 'CONFIG pin does not match X86JIT_COMMIT')


_SONY_EXIT_NAMES = dict(enumerate(('NONE', 'HLT', 'UNMAPPED', 'UNKNOWN_INSN', 'EXCEPTION',
                                  'PORTIO', 'INT80', 'OTHER', 'TRAP_RETURNED')))
_SONY_INIT_NAMES = dict(enumerate(('', 'REGISTER', 'START', 'MAP', 'BAND', 'SPAN')))
_SONY_REFUSAL_NAMES = dict(enumerate(('', 'UNREGISTERED', 'INDIRECT', 'ESCAPE', 'NARG',
    'CTL', 'TAG', 'GUEST_VA', 'NATIVE_VA', 'NATIVE_FD', 'NATIVE_SIG', 'NATIVE_PROC',
    'BAND_FULL', 'NO_CTX', 'ACCESSIBLE')))


def _sony_stop(run):
    exits = _reports(run, 1)
    kind = exits[0][0] if len(exits) == 1 else 0
    inits = _reports(run, 2)
    panics = _reports(run, 3)
    lifts = run.rows('xi report')
    lifts = [i for i, (_, _, f) in enumerate(lifts) if f[0] == 4]
    refused, contained, traps = (run.rows(e) for e in ('xi refused', 'xi contained', 'xi trap'))
    stop_class = ('INIT' if inits else 'PANIC' if panics else 'LIFT' if lifts
                  else 'REFUSED' if refused else 'CONTAINED' if contained
                  else 'TRAP' if traps else 'EXIT' if exits else 'NONE')
    details = [f'stop class {stop_class}', f'status {run.status}', f'EXIT {_SONY_EXIT_NAMES.get(kind, "NONE/UNKNOWN")}',
               f'LIFT count {len(lifts)}' + (f' (report record {lifts[0]})' if lifts else '')]
    # INIT's second field is an address for BAND/SPAN, not always errno.
    # Only print the fixed kind name and count; payload stays private.
    details.extend(f'INIT {_SONY_INIT_NAMES.get(f[0], "UNKNOWN")}' for f in inits)
    if inits:
        details.append(f'INIT count {len(inits)}')
    if panics:
        details.append(f'PANIC count {len(panics)}')
    details.append(f'CONFIG count {len(_reports(run, 5))}')
    details.extend(f'REFUSED {_SONY_REFUSAL_NAMES.get(f[3], "UNKNOWN")} '
                   f'reason {f[3]} code {f[1]} errno {f[2]}' for _, _, f in refused)
    details.extend(f'CONTAINED signal {f[0]} code {f[1]}' for _, _, f in contained)
    details.extend(f'TRAP form {f[0]} detail {f[1]} signal {f[3]}' for _, _, f in traps)
    return stop_class, kind, '; '.join(details)


def _sony_timings(run):
    stamps = {name: rows[0][1] for name in ('exec', 'xi register-process', 'exit')
              if (rows := run.rows(name))}
    markers = _sony_marker(run)
    if markers:
        stamps['marker'] = markers[0][1]
    intervals = [('exec', 'xi register-process'), ('xi register-process', 'marker'),
                 ('exec', 'marker'), ('marker', 'exit'), ('exec', 'exit')]
    return ', '.join(f'{a}→{b}={stamps[b]-stamps[a]} ns' for a, b in intervals
                     if a in stamps and b in stamps and stamps[b] >= stamps[a])


def _sony_measurements(runs, image):
    details = []
    for mode in ('native1', 'native2', 'xlate'):
        run = runs.get((image, mode))
        if run is None:
            continue
        timing = _sony_timings(run)
        stats = _reports(run, 7)
        if len(stats) == 1:
            timing += (', ' if timing else '') + f'compile={stats[0][0]} ns, guest calls={stats[0][1]}'
        if timing:
            details.append(f'{mode}: {timing}')
    return '; not C1: ' + '; '.join(details) if details else ''


def _sony_accepted_signature(native, translated, accepted):
    """Allow only an exact native prefix ending at the single accepted stop."""
    _need(not _sony_rdx_events(translated)[1] and not _sony_handle_events(translated)[1],
          'accepted stop has invalid or missing same-run identity/RDX evidence')
    n, t = _sony_signature(native), _sony_signature(translated)
    _need(n[0] == t[0], 'accepted stop stdout differs')
    expected = dict(n[2])
    expected['T0'] = expected.get('T0', [])[:accepted.first_divergent_index]
    if not expected['T0']:
        del expected['T0']
    # The acceptance describes a T0 stop only; no differences on child streams
    # are authorized by that index (including omitted streams or suffixes).
    _need(t[2] == expected, 'accepted stop per-thread signature differs from native prefix')

    # LIFT has one diagnostic followed by its EXIT; other classes have one
    # primary stop and an EXIT only when the accepted kind requires one.
    primary = {'LIFT': ('xi report', 4), 'REFUSED': ('xi refused', None),
               'CONTAINED': ('xi contained', None), 'TRAP': ('xi trap', None),
               'EXIT': ('xi report', 1)}
    _need(accepted.stop_class in primary, 'unknown accepted stop class')
    event, report = primary[accepted.stop_class]
    stops = [r for r in translated.events if r[2] == event
             and (report is None or r[3][0] == report)]
    _need(len(stops) == 1, 'expected exactly one accepted stop record')
    stop = stops[0]
    _need(_normalizer(translated)(stop[0]) == 'T0', 'accepted stop is not on T0')
    stop_stream = [r for r in translated.events if r[0] == stop[0]]
    stop_position = stop_stream.index(stop)
    exits = [r for r in translated.events if r[2] == 'xi report' and r[3][0] == 1]
    _need(len(exits) == int(accepted.exit_kind != 0 or accepted.stop_class == 'EXIT'),
          'accepted stop EXIT count differs')
    if exits:
        _need(exits[0][3][1] == accepted.exit_kind and exits[0][0] == stop[0]
              and stop_stream.index(exits[0]) >= stop_position,
              'accepted stop EXIT kind or order differs')
    allowed = set(NORMAL_REPORTS) | ({report} if report is not None else set()) | ({1} if exits else set())
    _need(all(f[0] in allowed for _, _, f in translated.rows('xi report'))
          and all(not translated.rows(e) for e in ('xi refused', 'xi contained', 'xi trap') if e != event),
          'unexpected XI stop records')
    # Only the companion EXIT, optional final MEM/STATS and process exit may
    # follow a stop. Guest records, another stop or new setup evidence fail.
    tail = stop_stream[stop_position+1:]
    _need(all((r in exits) or (r[2] == 'xi report' and r[3][0] in (7, REPORT_MEM, REPORT_TIME))
              or (r[2] == 'exit' and r[3] == (accepted.status,)) for r in tail),
          'unexpected records after accepted stop')
    _need(len(translated.rows('exit')) <= 1, 'duplicate process exit after accepted stop')


def sony_verdict(out, image, *, empty_green=False, private_details=None):
    """Return a public summary; collect full diagnostics only for a private file."""
    result = _sony_verdict(out, image, empty_green=empty_green, private_details=private_details)
    if private_details is not None:
        private_details.append(result[1])
    return result


def _sony_parse_failure(error, private_details):
    """Explain framing failures without exposing parser payloads or orphan PIDs."""
    reason = str(error)
    if private_details is not None:
        private_details.append('harness parse: ' + reason)
    # Exact literals only: other parser errors embed raw lines, names or PIDs.
    safe = {'expected one xl-v3 marker', 'missing ready wait', 'DTrace ready timeout',
            'missing dtrace status', 'dtrace failed', 'missing cleanup status', 'cleanup failed',
            'DTrace error or dropped records', 'expected one trace marker pair',
            'duplicate trace markers', 'trace missing ready line', 'no fixture runs',
            'missing XL-PID', 'duplicate run identity', 'missing/duplicate stdout markers',
            'invalid stdout hex', 'missing/duplicate status'}
    return ('stop class HARNESS_PARSE: ' + (reason if reason in safe else 'malformed trace/run evidence')
            + '; inspect the private raw log')


def _sony_verdict(out, image, *, empty_green=False, private_details=None):
    _need(image in SONY_IMAGES, 'unknown Sony test image')
    # Parser failures can include raw trace lines. Never echo those for Sony.
    try:
        v2, runs, errors = _parse(out)
    except (ValueError, IndexError, KeyError) as error:
        return False, _sony_parse_failure(error, private_details)
    for key in errors:
        if key == (None, None) or key[0] == image:
            # Run-scoped parser errors may also contain raw LIFT payloads.
            return False, (f'{image}: {key[1] or "orphan"} evidence; '
                           + _sony_parse_failure(errors[key], private_details))
    try:
        _sony_lazy_supplement(out, image, runs)
    except ValueError as error:
        return False, str(error)
    normalization = _sony_rdx_detail(runs, image) + '; rule: ' + SONY_HANDLE_RULE
    if image == 'xlate_lk_cpuid':
        normalization += '; CPU rule: ' + SONY_CPU_RULE
    if image in SONY_JOIN_NORMALIZATION:
        normalization += '; join normalization: ' + SONY_JOIN_NORMALIZATION[image]
    try:
        native = _sony_calibrate(image, runs, private_details)
    except ValueError as error:
        # Native nondeterminism must not hide an independently recorded
        # translated stop from discovery. Its full differential is uncalibrated.
        translated = runs.get((image, 'xlate'))
        stop = _sony_stop(translated)[2] if translated is not None else 'stop class HARNESS_PARSE'
        return False, stop + '; ' + str(error) + normalization
    measurements = _sony_measurements(runs, image)
    if image not in SONY_TRANSLATED:
        if (image, 'xlate') in runs:
            return False, 'translated leg present while withheld'
        return True, ('native calibration only; translated leg withheld: O2b; no translated claim'
                      + normalization + measurements)
    if not v2 or (image, 'xlate') not in runs:
        return False, f'missing translated run (XI v{XI_VERSION} required)'
    translated = runs[image, 'xlate']
    stop_class, exit_kind, stop = _sony_stop(translated)
    try:
        prefix, total, marker = _sony_progress(native, translated)
        differences = _sony_differences(native, translated, private_details)
    except ValueError as error:
        return False, stop + '; ' + str(error) + normalization
    diagnostic = (stop + '; ' + ('; '.join(differences) or 'no stream divergence')
                  + f'; T0 common prefix {prefix}/{total}; marker reached: {"yes" if marker else "no"}')
    diagnostic += measurements
    try:
        _sony_fixture_payload(translated)
        _sony_proof(translated, out, fatal=image == 'xlate_lk_lazy_real')
        _census(translated)
        _placement(translated)
        _need(not any(f[0] not in NORMAL_REPORTS for _, _, f in translated.rows('xi report'))
              and not any(translated.rows(e) for e in ('xi refused', 'xi contained', 'xi trap')),
              'unexpected XI stop records')
        _need(not differences and (image not in M2T1_IMAGES or len(_sony_marker(translated)) == 1),
              'full differential signature or main marker differs')
        green, failure = True, ''
    except ValueError as error:
        green, failure = False, str(error)
    accepted = SONY_ACCEPTED.get(image)
    if accepted:
        if green:
            return False, f'accepted stop {accepted.bead} turned green; restore differential state; ' + diagnostic
        try:
            _sony_proof(translated, out, fatal=True)
            _census(translated)
            _placement(translated)
            _need(image == 'xlate_lk_thr' and translated.status == accepted.status and stop_class != 'NONE'
                  and (stop_class, exit_kind, prefix) == (accepted.stop_class, accepted.exit_kind,
                                                         accepted.first_divergent_index),
                  'outcome differs from accepted stop')
            _sony_accepted_signature(native, translated, accepted)
        except ValueError as error:
            return False, str(error) + '; ' + diagnostic
        return True, f'accepted stop (bead {accepted.bead}); ' + diagnostic + normalization
    if not green:
        return False, diagnostic + '; ' + failure + normalization
    detail = ('full stdout/status/per-thread Orbis/trap signature equal; main reached; '
              'neither FP- nor x87-equivalence claimed')
    if image not in M2T1_IMAGES:
        detail = ('full validated stdout/status/per-thread Orbis/trap signature equal; fixture completed; '
                  'neither FP- nor x87-equivalence claimed')
    if image == 'xlate_lk_mxcsr':
        detail += '; N1: fresh sticky flags retained privately; PS4 match bitmaps ' + '/'.join(
            str(struct.unpack('<39Q', _sony_record_write(runs[image, m], 39 * 8)[1])[10])
            for m in ('native1', 'native2', 'xlate'))
    if image == 'xlate_lk_thr' and not empty_green:
        detail += '; provisional: counts only after xlate_lk_empty is green'
    return True, (detail + f'; T0 common prefix {prefix}/{total}; marker reached: yes'
                  + normalization + measurements)

# Packet H observer grammar, independent of guest stdout and ordinary REPORT diagnostics.
# Observer ordinals order each thread; CPU clocks never order threads.
# Wire: pid tid timestamp m3 1 ordinal fixture cell kind payload...
# All state bytes/PCs are private evidence. Only field names leave the oracle.
# Payloads (integers accept decimal or 0x; names are literal):
# observe: no payload, once at the cell's observed begin boundary.
# profile: tier materialized_units witnessed_execution_entries own_site_pc.
#          Entries include a faulting instruction; never claim it retired.
#          Interpreter materialized_units is 0; compiled profiles require >0.
# path: descriptor host_pc entry_or_fetch_byte instruction_rip exact_site_rip width next_event.
#       Copied FaultMetadata path; absent exact transfer fields are zero.
# admit: event_sequence signo; build: event_sequence predecessor_sequence_or_0.
# state: handler|context|resume event_sequence fp_current then M3_STATE_FIELDS
#        in order, then 512-byte FXSAVE and 256-byte YMM-high lowercase hex.
#        handler is the guest saved image; context is the validated 417 output;
#        resume is the actual imported/restored image BEFORE guest instructions.
# deliver: event_sequence; actual runtime handler-entry import, once per translated build.
# return417: event_sequence errno XI_RET_flags (must be 0 and CONTEXT=4).
# host: token HOST_FAULT=1|ASYNC=2; host-return: token errno (must be 0).
# host-abort: owning HOST_FAULT token, raw arm64 ESR_EL1, FAR_EL1.
# recover: event_sequence landing|fixup|fixup-drop|fixup-fetch.
# fetch-refuse: next_event is_fetch denied_byte verdict(1 protection/2 absent) instruction_rip pf_error.
#              Validated REPORT13 policy provenance, with K's owned trap snapshot.
# deferred: historical event-only marker, retained for decoding; supplies no proof.
# interruption: admission, successful async host token, deferred(0/1), kinds, count.
# Kinds lift1/compile2/publish4/tier-up wait8/region build16; count is sections.
# Event sequences start at 1 per thread and span all cells. Host tokens are unique
# across cells/threads. Every profile names actual materialization AND execution;
# counts, wall times, CONFIG requests and REPORT diagnostics alone do not suffice.
# An observer must capture actual state at these boundaries, not emit assertions
# from the fixture's pass markers. Missing runtime observers remain a red cell.
# Async sessions also carry XL-M3-SYMBOL image name pc metadata from the staged
# artifact's six m3_spin_* symbols. Fatal SEGV sessions capture fatal-site pc
# alongside each base trapsignal row, calibrating the guest PC from native legs
# even though no guest handler/frame exists. Neither extends the m3 wire payload.
M3_IMAGES = tuple(sorted(m3.BUILD_NAMES)) + ('signal_frame', 'signal_frame_public')
M3_STATE_FIELDS = (*m3.GPRS, 'rip', 'rflags', 'fsbase', 'gsbase',
                   'cs', 'ss', 'ds', 'es', 'fs', 'gs', 'trapno', 'err', 'addr',
                   'signo', 'si-code', 'si-trapno', 'si-addr', 'xstate-bv',
                   'mask0', 'mask1', 'mask2', 'mask3',
                   'altstack-sp', 'altstack-size', 'altstack-flags')
M3_S28 = m3.Cell('s28', 'frame', 2, m3.GPRS, m3.DEFINED_FLAGS,
                 'signal_fault_pc -> signal_recovery_pc; self30', tiers=('block',))
M3_KINDS = {'observe': 0, 'profile': 4, 'admit': 2, 'build': 2, 'return417': 3,
            'host': 2, 'host-abort': 3, 'host-return': 2, 'recover': 2, 'deferred': 1, 'interruption': 5, 'interrupted-path': 10, 'deliver': 1,
            'fetch-refuse': 6, 'path': 7, 'state': 3 + len(M3_STATE_FIELDS) + 2}


def _m3_cells(image):
    if image in ('signal_frame', 'signal_frame_public'):
        return (M3_S28,)
    base = image.removesuffix('_public')
    keys = m3.IMAGE_CELLS[base]
    return tuple(c for c in m3.CELLS if (c.fixture, c.name) in keys)


def m3_modes(image):
    tiers = dict.fromkeys(t for c in _m3_cells(image) for t in c.tiers)
    return ('native1', 'native2', *(t.replace('-', '_') for t in tiers))


def m3_skip_reason(image, mode):
    """Select public gate omissions; exercised-leg verdict requirements stay intact."""
    if image == 'xlate_sig_async_public' and mode in ('interpreter', 'block', 'region'):
        return 'public startup under the compile hold exceeds the leg budget; the raw image covers this cell'
    if image.endswith('_public') and mode not in ('native1', 'native2', 'interpreter'):
        return 'public variant runs native and interpreter only; compiled tiers are covered by the raw image'
    return None


def _m3_parse_record(fields):
    _need(len(fields) >= 5, 'M3 malformed observer record')
    version, ordinal, fixture, cell, kind, *payload = fields
    _need(version == '1' and ordinal.isdecimal() and int(ordinal) > 0,
          'M3 observer version/ordinal')
    _need((fixture, cell) in m3.KNOWN or (fixture, cell) == ('s28', 'frame'),
          'M3 unknown observer cell')
    _need(kind in M3_KINDS and len(payload) == M3_KINDS[kind],
          'M3 unknown/malformed observer kind')
    if kind in ('host', 'host-abort', 'host-return'):
        # Wire v1 originally used D's signed %d for uint64_t opaque tokens.
        # Reinterpret the same 64 bits; do not truncate, discard or renumber.
        token = _number(payload[0])
        _need(-(1 << 63) <= token < 1 << 64, 'M3 invalid host token width')
        payload[0] = str(token % (1 << 64))
    return (int(ordinal), fixture, cell, kind, *payload)


def _m3_records(run):
    streams = defaultdict(list)
    for tid, _, fields in run.rows('m3'):
        streams[tid].append(fields)
    # DTrace's default temporal=yes merges per-CPU buffers by timestamp. CPU
    # migration with skewed clocks can reorder even one thread's records.
    # Reconstruct before checking sequences or pairing causal host tokens.
    # Thread streams have no relative order; global token checks reject reuse.
    token_owner, consumed = {}, set()
    for tid, rows in streams.items():
        rows.sort(key=lambda fields: fields[0])
        admissions = 0
        for ordinal, fields in enumerate(rows, 1):
            _need(fields[0] == ordinal, 'M3 lost/duplicate observer ordinal')
            if fields[3] == 'admit':
                admissions += 1
                _need(_number(fields[4]) == admissions, 'M3 lost/replayed per-thread admission sequence')
            if fields[3] == 'host':
                token = _number(fields[4])
                _need(token not in token_owner and token not in consumed, 'M3 replayed/cross-thread host token')
                token_owner[token] = tid
            elif fields[3] == 'host-return':
                token = _number(fields[4])
                _need(token_owner.pop(token, None) == tid, 'M3 replayed/cross-thread host return')
                consumed.add(token)
    _need(not token_owner, 'M3 missing host return')
    _need(bool(streams), 'M3 NOT EXERCISED: missing exact-state observer')
    return streams


def _m3_marker_output(run):
    if not run.fixture.endswith('_public'):
        return run.stdout
    # The public module's startup output is not part of our marker grammar.
    # Keep it in stdout/write evidence and the complete cross-leg differential.
    first = (b'ok   Sony signal handlers installed\n' if run.fixture.startswith('signal_frame')
             else b'M3T1 1 ' + _m3_cells(run.fixture)[0].fixture.encode() + b' ')
    offset = 0
    for line in run.stdout.splitlines(keepends=True):
        if line.startswith(first):
            return run.stdout[offset:]
        offset += len(line)
    return run.stdout


def _m3_markers(run, cells):
    if run.fixture.startswith('signal_frame'):
        names = ('Sony signal handlers installed', 'Sony signal mask setup',
                 'Sony signal saved FS base setup',
                 '417 Sony signal context returns to edited RIP with preserved state',
                 'Sony alternate stack setup', 'Sony self signal uses alternate stack',
                 '433 self signal handler returns normally through 417',
                 'Sony self signal restores original mask', 'Sony signal frame complete')
        lines = _m3_marker_output(run).decode('ascii').splitlines()
        lines = [line for line in lines if line !=
                 '# AVX unavailable: checked XMM15, YMM upper half skipped']
        expected = ['ok   ' + name for name in names]
        missing = [name for name, line in zip(names, expected) if line not in lines]
        _need(lines == expected, 'M3 S28 exact marker set'
              + (': missing ' + '; '.join(missing) if missing else ': order/extra/duplicate'))
        return
    markers = [m3.parse_marker(line) for line in _m3_marker_output(run).decode('ascii').splitlines()]
    expected = [(c.fixture, c.name, phase) for c in cells for phase in c.phases]
    features = [row for row in markers if row[2] in ('avx', 'sse2')]
    wants_features = cells[0].fixture in ('exact', 'edit')
    _need(len(features) == int(wants_features), 'M3 missing/duplicate FP feature marker')
    if features:
        _need(markers[0] == features[0] and features[0][:2] == (cells[0].fixture, 'features'),
              'M3 misplaced FP feature marker')
    _need([row for row in markers if row not in features] == expected,
          'M3 missing/reordered handler/417/continuation or failed cell')


def _m3_state(payload, flags_mask):
    stage, event, current, *words = payload
    _need(stage in ('handler', 'context', 'resume') and _number(event) > 0,
          'M3 malformed state boundary')
    _need(current == '1', 'M3 stale FP publication')
    registers, fp, ymm = words[:-2], words[-2], words[-1]
    values = [_number(word) for word in registers]
    _need(all(0 <= word < 1 << 64 for word in values), 'M3 invalid state word')
    _need(re.fullmatch('[0-9a-f]{1024}', fp) is not None
          and re.fullmatch('[0-9a-f]{512}', ymm) is not None, 'M3 incomplete FP/vector state')
    # The defined mask comes from F's instruction contract, never the sample.
    values[M3_STATE_FIELDS.index('rflags')] &= flags_mask
    # FXSAVE padding and empty x87 payloads are undefined. FOP and full-width
    # FIP/FDP compare exactly under the configured AMD model (xj-562.10).
    raw = bytes.fromhex(fp)
    canonical = bytearray(512)
    canonical[:5], canonical[24:28], canonical[160:416] = raw[:5], raw[24:28], raw[160:416]
    canonical[6:8] = (int.from_bytes(raw[6:8], 'little') & 0x7ff).to_bytes(2, 'little')
    canonical[8:24] = raw[8:24]
    top = (int.from_bytes(raw[2:4], 'little') >> 11) & 7
    for i in range(8):
        if raw[4] & (1 << ((top + i) & 7)):
            canonical[32+i*16:42+i*16] = raw[32+i*16:42+i*16]
    return stage, _number(event), (*values, canonical.hex(), ymm)


def _m3_cell(run, cell, tier=None, *, proof_errors=None, boundaries=(), entries=None,
             exact_flags=False):
    key = cell.fixture, cell.name
    streams = _m3_records(run)
    selected = [(tid, rows) for tid, rows in streams.items()
                if any(row[1:3] == key for row in rows)]
    _need(len(selected) == 1, 'M3 missing/ambiguous cell owner')
    tid, rows = selected[0]
    rows = [row for row in rows if row[1:3] == key]
    states, admitted, built, returned, stack, tokens, used = {}, [], [], [], [], {}, set()
    profiles, recoveries, deferred, delivered, observed = [], [], [], [], 0
    signals, recovered_hosts, async_hosts = {}, set(), set()
    host_aborts = {}
    fetch_refusals = []
    paths = []
    execution_paths, execution_tokens = [], set()
    interrupted_tokens, async_admissions, last_async_return = set(), {}, None
    for _, _, _, kind, *payload in rows:
        if kind == 'observe':
            observed += 1
        elif kind == 'profile':
            profiles.append(payload)
        elif kind == 'path':
            path = tuple(map(_number, payload))
            _need(path[-1] not in admitted and path[-1] not in {p[-1] for p in paths},
                  'M3 duplicate/late fault path')
            paths.append(path)
        elif kind == 'state':
            # A2 compares the saved guest frame, including RF and the system
            # flag bits visible through that frame. The historical amd64 gate
            # keeps its authored instruction-condition flag contract.
            stage, event, state = _m3_state(
                payload, (1 << 64) - 1 if exact_flags else cell.flags_mask)
            _need((stage, event) not in states, 'M3 duplicate state boundary')
            if stage == 'handler':
                _need(stack and stack[-1] == event, 'M3 handler queue order')
            elif stage == 'context':
                _need(stack and stack[-1] == event, 'M3 context queue order')
            else:
                _need(event in returned and ('context', event) in states,
                      'M3 resume before successful 417/CONTEXT')
                _need(state == states['context', event], 'M3 ordinary retval overwrote CONTEXT')
            if stage == 'handler':
                _need(state[M3_STATE_FIELDS.index('signo')] == signals[event],
                      'M3 handler signal metadata differs from admission')
            states[stage, event] = state
        elif kind == 'admit':
            event, signo = map(_number, payload)
            _need(event > 0 and 1 <= signo <= 128 and event not in admitted
                  and (not admitted or event == admitted[-1] + 1), 'M3 duplicated/lost admission')
            allowed = ((10, 11) if cell.fixture == 'exact' else (4,) if cell.fixture == 'edit'
                       else (11, 30, 31) if cell.fixture in ('nested', 's28') else (30,))
            _need(signo in allowed, 'M3 unexpected guest signal')
            signals[event] = signo
            admitted.append(event)
        elif kind == 'build':
            event, parent = map(_number, payload)
            _need(tier is None or delivered == built, 'M3 build before prior delivery import')
            _need(len(built) < len(admitted) and event == admitted[len(built)]
                  and parent == (stack[-1] if stack else 0), 'M3 build queue/predecessor order')
            built.append(event)
            stack.append(event)
        elif kind == 'deliver':
            event = _number(payload[0])
            _need(tier is not None and len(delivered) < len(built)
                  and event == built[len(delivered)] and stack and stack[-1] == event,
                  'M3 delivery import queue order')
            delivered.append(event)
        elif kind == 'return417':
            event, error, flags = map(_number, payload)
            _need(tier is None or event in delivered,
                  'M3 missing runtime delivery import before 417')
            _need(stack and stack[-1] == event and error == 0 and flags == 4
                  and ('handler', event) in states and ('context', event) in states,
                  'M3 missing successful 417/CONTEXT or wrong queue order')
            stack.pop()
            returned.append(event)
        elif kind == 'host':
            token, reason = map(_number, payload)
            _need(token > 0 and token not in used and token not in tokens
                  and reason in (1, 2) and not tokens, 'M3 replayed/recursive host token')
            tokens[token] = reason
            if reason == 2 and admitted and admitted[-1] not in built:
                async_admissions[token] = admitted[-1]
        elif kind == 'host-return':
            token, error = map(_number, payload)
            _need(token in tokens and error == 0, 'M3 replayed/invalid host return')
            if tokens[token] == 1:
                recovered_hosts.add(token)
            else:
                async_hosts.add(token)
                last_async_return = token
            del tokens[token]
            used.add(token)
        elif kind == 'host-abort':
            token, esr, far = map(_number, payload)
            _need(run.host_arch == 'arm64' and tokens.get(token) == 1
                  and token not in host_aborts and 0 <= esr < 1 << 64
                  and 0 <= far < 1 << 64, 'M3 invalid/replayed host abort evidence')
            host_aborts[token] = (esr, far)
        elif kind == 'recover':
            event, path = payload
            _need(_number(event) > 0 and _number(event) not in built and recovered_hosts,
                  'M3 recovery lacks prior successful host fault return')
            recoveries.append((_number(event), path))
        elif kind == 'fetch-refuse':
            event, is_fetch, addr, verdict, rip, pf_error = map(_number, payload)
            _need(tier is not None and key == ('exact', 'fetch-straddle')
                  and event > 0 and event not in admitted and event not in built,
                  'M3 unexpected/late fetch-policy refusal')
            _need(is_fetch == 1 and verdict in (1, 2) and rip > 1 << 32
                  and rip & 4095 == 4095 and addr == (rip & ~4095) + 4096
                  and (pf_error == 20 or (verdict == 1 and pf_error == 21)),
                  'M3 invalid fetch-policy refusal evidence')
            fetch_refusals.append((event, addr, verdict, rip, pf_error))
        elif kind == 'interrupted-path':
            path = tuple(map(_number, payload))
            event, token = path[:2]
            _need(tier is not None and key == ('async', 'spin') and event in admitted and
                  event not in built and token == last_async_return and
                  async_admissions.get(token) == event and token not in interrupted_tokens,
                  'M3 interruption path owner/admission/return')
            execution_paths.append(path)
        elif kind == 'interruption':
            from interruption import valid, compile_deferred
            event, token, yes, kinds, count = map(_number, payload)
            _need(valid(yes, kinds, count), 'M3 malformed interruption evidence')
            _need(tier is not None and key == ('async', 'spin') and event in admitted
                  and event not in built and token == last_async_return and token in async_hosts
                  and async_admissions.get(token) == event and token not in interrupted_tokens,
                  'M3 interruption owner/admission/token/replay')
            _need(execution_paths and execution_paths[-1][:2] == (event, token) and
                  token not in execution_tokens, 'M3 missing/replayed owned interruption path')
            execution_tokens.add(token)
            interrupted_tokens.add(token)
            if compile_deferred(yes, kinds, count):
                deferred.append(event)
        elif kind == 'deferred':
            _need(_number(payload[0]) not in built and async_hosts,
                  'M3 deferral lacks prior successful async host return')
            # Historical v1 marker has no section/count/token; never supplies proof.
    _need(observed == 1, 'M3 missing/duplicate cell boundary')
    _need(len(admitted) == len(built) == len(returned) == cell.handlers
          and not stack and not tokens, 'M3 missing/duplicated signal or 417')
    _need(set(states) == {(stage, event) for event in admitted
                          for stage in ('handler', 'context', 'resume')},
          'M3 missing exact handler/CONTEXT/continuation state')
    if tier is None:
        _need(not profiles and not paths and not recoveries and not used and not deferred and not execution_paths,
              'M3 native run has translator observer records')
    else:
        _need(delivered == built, 'M3 missing runtime delivery import')
        def need(condition, message):
            if proof_errors is None:
                _need(condition, message)
            elif not condition:
                proof_errors.append(message)
        # Historical A2 captures contain EC and si_addr, but no ESR. They can
        # diagnose the old architecture mismatch, never prove DFSC/WnR/FAR.
        if run.host_arch == 'arm64':
            need(set(host_aborts) == recovered_hosts,
                 'M3 NOT EXERCISED: missing raw host ESR/FAR evidence')
        need(len(profiles) == 1 and profiles[0][0] == tier
              and (_number(profiles[0][1]) == 0 if tier in ('interpreter', 'lifter-fetch') or (paths and paths[0][0] == 5)
                   else _number(profiles[0][1]) > 0)
              and all(_number(value) > 0 for value in profiles[0][2:]),
              'M3 NOT EXERCISED: missing execution witness for this nonfaulting cell'
              if not profiles and cell.fixture not in ('exact', 'edit', 's28')
              else 'M3 missing required fault path witness' if cell.fixture in ('exact', 'edit', 's28')
              else 'M3 invalid tier execution witness')
        from execution_paths import region_entry, validate_execution
        units = [fields for _, _, fields in run.rows('m3-unit')]
        for descriptor, host, entry, instruction, site, width, event in paths:
            from fault_paths import validate_path
            need(event in admitted or (cell.fatal_signal and event == (admitted[-1] + 1 if admitted else 1)),
                 'M3 fault path has no owning admission/fatal boundary')
            need(validate_path(descriptor, host, entry, instruction, site, width,
                 tier,
                 cell.name if cell.fixture == 'exact' else
                 'checked-null' if key in (('nested', 'altstack'), ('s28', 'frame')) and signals.get(event) == 11 else
                 'checked-null' if cell.fixture == 'shadow' and cell.name in ('trap-dfl', 'trap-ign', 'trap-masked') else
                 'load' if signals.get(event) in (10, 11) or (event not in admitted and cell.fatal_signal == 11)
                 else None, expected_entry=region_entry(units, host)), 'M3 fault path differs from required execution')
            if key in (('nested', 'altstack'), ('s28', 'frame')) and signals.get(event) == 11:
                handler = states['handler', event]
                need(all(handler[M3_STATE_FIELDS.index(field)] == value for field, value in
                         (('addr', 0), ('si-addr', 0), ('trapno', 12),
                          ('si-trapno', 12), ('err', 4), ('si-code', 1))),
                     f'M3 {cell.fixture} checked-null fault differs from authored load')
            if event not in admitted and cell.fatal_signal == 11:
                need(any(fields[2] == instruction for _, _, fields in run.rows('xi trap')),
                     'M3 fatal fault path differs from trap boundary')
            if event in admitted:
                saved = states['handler', event][M3_STATE_FIELDS.index('rip')]
                need(saved == instruction, 'M3 fault path does not cover delivered RIP')
        fault_events = {event for event in admitted if signals[event] in (4, 10, 11)}
        if cell.fatal_signal == 11:
            fault_events.add(admitted[-1] + 1 if admitted else 1)
        need({p[-1] for p in paths} == fault_events,
             'M3 missing/duplicate required FaultMetadata path')
        if cell.fixture == 'exact':
            rip = states['handler', admitted[0]][M3_STATE_FIELDS.index('rip')]
            need(len(profiles) == 1 and rip > 1 << 32 and _number(profiles[0][3]) == rip,
                  'M3 tier witness does not cover the tested own fault site')
            path = ('fixup-fetch' if fetch_refusals or tier == 'lifter-fetch' else
                    'fixup' if tier == 'interpreter' else
                    'fixup' if cell.name in ('x87-helper', 'rep-progress') else 'landing')
            # A decode window may fault speculatively before the actual data
            # access (x87/fetch), and a crossing transfer may probe then retry.
            # Account for EVERY successful host recovery, retaining the path
            # and next admission identity; one guest frame need not mean one
            # host fault. _m3_signals separately enforces unique token pairing.
            if fetch_refusals:
                # This authored crossing instruction is refused before any
                # host access. A verdict never substitutes for a host recovery
                # or compiled execution-site proof on any other path/cell.
                need(len(fetch_refusals) == cell.handlers and not used and not recoveries
                      and [event for event, *_ in fetch_refusals] == admitted,
                      'M3 mixed/duplicate fetch-policy refusal path')
                for event, addr, verdict, fetch_rip, pf_error in fetch_refusals:
                    handler = states.get(('handler', event))
                    # vm_fault_trap can deliver SIGBUS/T_PAGEFLT for denied
                    # execute permission. Preserve that native signal policy;
                    # REPORT13's map verdict does not determine si_code alone.
                    signal_code = (handler[M3_STATE_FIELDS.index('signo')],
                                   handler[M3_STATE_FIELDS.index('si-code')]) if handler else None
                    need(signal_code in ((10, 12), (11, 2 if verdict == 1 else 1))
                         and (signal_code != (10, 12) or verdict == 1),
                         'M3 fetch-policy refusal signal differs from delivered fault')
                    need(handler is not None and all(
                        handler[M3_STATE_FIELDS.index(field)] == value
                        for field, value in (('rip', fetch_rip), ('addr', addr),
                                             ('si-addr', addr), ('trapno', 12),
                                             ('si-trapno', 12),
                                             ('err', pf_error))),
                        'M3 fetch-policy refusal differs from delivered fault')
            else:
                need(len(recoveries) == len(recovered_hosts) >= cell.handlers
                      and all(p == path for _, p in recoveries)
                      and {event for event, _ in recoveries} == set(admitted),
                      'M3 missing classifier/landing/fixup proof')
        if cell.fixture == 'async':
            need(len(execution_paths) == len(interrupted_tokens), 'M3 missing owned interruption path')
            valid_executions = []
            for event, token, *path in execution_paths:
                need(event in admitted and token in interrupted_tokens and
                     states['handler', event][M3_STATE_FIELDS.index('rip')] == path[3],
                     'M3 interruption path differs from owned delivered state')
                if path[0] == 0:
                    need(all(path[i] == 0 for i in (1,2,4,5,6,7)), 'M3 malformed unknown interruption path')
                else:
                    good = validate_execution(*path, tier, entries=boundaries if entries is None else entries,
                                              boundaries=boundaries, units=units)
                    need(good, 'M3 interruption outside authored execution unit')
                    valid_executions.append(event)
            need(bool(valid_executions), 'M3 NOT EXERCISED: no owned authored interruption boundary')
            need(bool(deferred) and all(event in admitted for event in deferred),
                  'M3 NOT EXERCISED: missing compilation critical-section deferral proof')
    if cell.fixture != 'exact':
        expected_signals = ((11, 30) if cell.fixture == 's28' else
                            (30, 31, 11) if cell.name == 'altstack' else
                            (30, 31) if cell.name == 'same-ast' else
                            (4,) * cell.handlers if cell.fixture == 'edit' else
                            (30,) * cell.handlers)
        _need(tuple(signals[event] for event in admitted) == expected_signals,
              'M3 admission signal/order differs from authored contract')
    expected_returns = ([1, 2, 0] if cell.name == 'altstack' else
                        [1, 0] if cell.name in ('same-ast', 'nodefer') else
                        list(range(cell.handlers)))
    _need([admitted.index(event) for event in returned] == expected_returns,
          'M3 queue return order differs from authored contract')
    # Normalize event identities by admission order, retaining per-frame states.
    # M3_SELF_TID: 433 retains its target in RDI. Compare this field by
    # owning-thread identity only in fixtures whose authored self-signal call
    # leaves it live. A handler edit or wrong target remains an exact mismatch.
    self_signal = cell.fixture in ('coherence', 'nested', 'shadow', 's28')
    rdi = M3_STATE_FIELDS.index('rdi')
    targets, pending_target = set(), None
    for owner, _, kind, fields in _record_order(run):
        if owner != tid:
            continue
        if kind == 'entry' and fields[0] == 'orbis_thr_kill':
            pending_target = fields[1:3]
        elif kind == 'return' and fields[0] == 'orbis_thr_kill':
            if fields[-1] == 0 and pending_target is not None:
                targets.add(pending_target)
            pending_target = None
    def related(stage, event, state):
        handler = states['handler', event]
        target = tid, handler[M3_STATE_FIELDS.index('signo')]
        if self_signal and target in targets and handler[rdi] == tid and state[rdi] == tid:
            state = (*state[:rdi], ('M3_SELF_TID', _normalizer(run)(tid)), *state[rdi+1:])
        return stage, admitted.index(event), state
    signature = tuple(related(stage, event, state)
                      for (stage, event), state in states.items())
    return signature, tuple(admitted.index(event) for event in returned)


def _m3_arm64_recovery(fields, key, state, raw=None):
    """FreeBSD arm64 trap.c:data_abort -> vm_fault.c:vm_fault_trap.

    PROT_NONE has no valid PTE (translation fault, x86 P=0) but still has
    a protected VMA: its signal is BUS/PAGEFLT under this personality. An
    unmapped VMA instead gives SEGV/MAPERR. Permission faults project P=1.
    Access-flag faults have no supported runtime page-error projection. The
    VM policy chooses BUS/PAGEFLT or SEGV/ACCERR, not EC.
    Native instruction aborts are possible only for the fetch cell; fetching
    guest instruction bytes through the lifter is a *host data read*.
    """
    signo, code, ec, address = fields
    guest_signal = state['signo'], state['si-code']
    _need(key[0] == 'exact' and guest_signal in ((10, 12), (11, 1), (11, 2))
          and (signo, code) == guest_signal
          and ec in ((0x20, 0x24) if key[1] == 'fetch-straddle' else (0x24,))
          and address == state['addr'] == state['si-addr'],
          'M3 unexpected recovery host signal')
    write = key[1] in ('store', 'split-store')
    error = state['err']
    _need(state['trapno'] == state['si-trapno'] == 12
          and error in ((20, 21) if key[1] == 'fetch-straddle' else
                        (6, 7) if write else (4, 5))
          and (guest_signal != (11, 1) or not error & 1),
          'M3 guest page error/trap differs from cell fault')
    if raw is None:
        return  # _m3_cell reports the historical capture's missing proof.
    esr, far = raw
    host_write = bool(esr & (1 << 6))
    # Precise crossing stores preflight each page through usercopy::probe_write.
    # On arm64 its LDAXRB/STLXRB pair can abort on the read of PROT_NONE before
    # attempting a write. This is still a guest store (err=6). Keep the exception
    # confined to this authored crossing store and a missing PTE; a permission
    # fault on a readable, read-only page must still be a host write.
    access_matches = host_write == write or (
        key == ('exact', 'split-store') and ec == 0x24
        and not host_write and not error & 1)
    # Reject same-EL aborts, invalid FAR, cache maintenance, table walks,
    # external/alignment/address-size faults and inconsistent access types.
    _need(0 <= esr < 1 << 32 and far == address and esr >> 26 == ec
          and esr & (1 << 25)  # A64 instruction length
          and not esr & ((1 << 10) | (1 << 9) | (1 << 8) | (1 << 7))
          and not esr & (7 << 11)
          and (ec != 0x20 or not esr & (0x7ff << 14))
          and access_matches
          and (esr & 63) in (range(4, 8) if not error & 1 else (13, 14, 15)),
          'M3 host abort ESR/FAR differs from cell fault')


def _m3_signals(run, cells, records, fatal_pc=None):
    """Account for both streams without ordering one tracer against the other.

    Each recovered HOST_FAULT occupies one signal slot on its owning thread.
    Only a successful return followed by its recovery boundary authorizes that
    slot; all remaining slots must match actual guest frames (or fatal policy).
    """
    host_rows = set()
    expected_traps = defaultdict(list)
    native = run.mode in ('native1', 'native2')
    signals = defaultdict(list)
    for index, (tid, _, kind, fields) in enumerate(_record_order(run)):
        if kind == 'signal':
            signals[tid].append((index, fields))
    for tid in records.keys() | signals.keys():
        expected, hosts, returned = [], {}, None
        states, aborts = {}, {}
        rows = records.get(tid, [])
        for row in rows:
            kind, payload = row[3], row[4:]
            if kind == 'host':
                token, reason = map(_number, payload)
                hosts[token] = (reason, len(expected), row[1:3], token)
                if reason == 1:
                    expected.append(None)
            elif kind == 'host-return':
                token, error = map(_number, payload)
                _need(token in hosts and error == 0, 'M3 invalid recovery host return')
                returned = hosts.pop(token)
            elif kind == 'recover':
                _need(returned is not None and returned[0] == 1
                      and returned[2] == row[1:3], 'M3 recovery lacks unique host fault boundary')
                expected[returned[1]] = ('host', row[1:3], _number(payload[0]), returned[3])
                returned = None
            elif kind == 'host-abort':
                token, esr, far = map(_number, payload)
                _need(run.host_arch == 'arm64' and token in hosts
                      and hosts[token][0] == 1 and token not in aborts,
                      'M3 invalid/replayed host abort evidence')
                aborts[token] = esr, far
            elif kind == 'state' and payload[0] == 'handler':
                state = dict(zip(M3_STATE_FIELDS, _m3_state(payload, (1 << 64) - 1)[2]))
                states[row[1:3], _number(payload[1])] = state
                signo = state['signo']
                if signo in (4, 5, 8, 10, 11):
                    expected.append(tuple(state[f] for f in ('signo', 'si-code', 'si-trapno', 'si-addr')))
                    if not native:
                        # F's only non-memory synchronous trap is edit's UD2.
                        form, detail = (1, 6) if row[1] == 'edit' else (5,
                            4 if row[2] == 'fetch-straddle' else
                            2 if row[2] in ('store', 'split-store') else 1)
                        expected_traps[tid].append((form, detail, state['rip'], signo))
        if cells[0].fatal_signal == 11 and rows:
            expected.append((11, 1, 12, 0))
            if not native:
                expected_traps[tid].append((5, 1, fatal_pc, 11))
        actual = signals[tid]
        _need(len(actual) == len(expected) and None not in expected,
              'M3 unexpected/missing guest signal or recovery boundary')
        for (index, fields), boundary in zip(actual, expected):
            if boundary[0] == 'host':
                _need(not native, 'M3 native run has host recovery')
                _, key, event, token = boundary
                if run.host_arch == 'arm64':
                    _need((key, event) in states, 'M3 host abort lacks owning guest state')
                    _m3_arm64_recovery(fields, key, states[key, event], aborts.get(token))
                else:
                    _need(fields[:3] in ((11, 1, 12), (11, 2, 12),
                                        (10, 12, 12), (10, 1, 14)),
                          'M3 unexpected recovery host signal')
                host_rows.add(index)
            else:
                _need(fields == boundary, 'M3 unexpected/missing guest signal')
    traps = defaultdict(list)
    for tid, _, fields in run.rows('xi trap'):
        traps[tid].append(fields)
    _need(dict(traps) == dict(expected_traps), 'M3 unexpected/missing XI trap record')
    return host_rows


def _m3_async_boundaries(out, image):
    # Read from the same staged artifact that all legs execute, never learned
    # from handler output or from the translated samples being calibrated.
    rows = re.findall(r'^XL-M3-SYMBOL (\S+) (\S+) (\S+)$', out, re.M)
    _need(len(rows) == len(re.findall(r'^XL-M3-SYMBOL\b', out, re.M)),
          'M3 malformed authored async boundaries')
    if not image.startswith('xlate_sig_async'):
        _need(not rows, 'M3 unexpected boundary symbols')
        return set()
    names = {f'm3_spin_{c}' for c in 'abcdef'}
    _need(len(rows) in (6, 7) and len({name for _, name, _ in rows}) == len(rows)
          and {name for _, name, _ in rows} in (names, names | {'m3_async_spin'})
          and all(artifact == image for artifact, _, _ in rows),
          'M3 missing/duplicate authored async boundaries')
    # nm reports link-time symbols. The SCE ET_SCE_DYNEXEC loader uses
    # SCE_EXEC_BASE for public PIEs (sce_dynlib.c); raw ET_EXEC is absolute.
    bias = 0x400000 if image.endswith('_public') else 0
    symbols = {name: _number(pc) + bias for _, name, pc in rows}
    _need(len(set(symbols.values())) == len(rows)
          and all(0 < pc < XI_AMD64_HOLE_LO for pc in symbols.values())
          and ('m3_async_spin' not in symbols or symbols['m3_async_spin'] < symbols['m3_spin_a']),
          'M3 invalid authored async boundaries')
    return {pc for name, pc in symbols.items() if name in names}


def _m3_async_entries(out, image, boundaries):
    # A region may start at the function preheader and later resume at a loop
    # instruction. Bind that entry to nm's staged-artifact symbol, independently
    # of handler state and runtime reports. It is never an allowed resume RIP.
    rows = re.findall(r'^XL-M3-SYMBOL (\S+) m3_async_spin (\S+)$', out, re.M)
    bias = 0x400000 if image.endswith('_public') else 0
    return set(boundaries) | {_number(pc) + bias for _, pc in rows}


def _m3_async_frames(signature, boundaries):
    frames = defaultdict(list)
    for stage, event, state in signature[0]:
        frames[event].append((stage, state))
    result = {}
    for event, rows in frames.items():
        handler = next(state for stage, state in rows if stage == 'handler')
        pc = handler[M3_STATE_FIELDS.index('rip')]
        _need(pc in boundaries, 'M3 async state outside authored boundaries')
        result[event, pc] = tuple(rows)
    return result


def _m3_safe_error(error, private_details):
    reason = str(error)
    if private_details is not None:
        private_details.append(reason)
    return reason if reason.startswith('M3 ') else 'M3 malformed evidence; inspect private log'


def _m3_compare(baseline, other, cell, boundaries, label='M3 exact-state divergence'):
    if cell.fixture == 'async':
        # _m3_async_frames already fails any frame outside the authored boundary
        # set (_m3_async_boundaries: nm of the staged artifact). Under TCG the
        # asynchronous signal can land on an authored boundary that neither native
        # leg hit (MEASURED 20261109-105830, 20261116-170929). That frame's state
        # has nothing to be compared with: NOT EXERCISED, never a pass. Every frame
        # that has a native baseline is still compared, and a mismatch still fails.
        uncalibrated = False
        for key, value in _m3_async_frames(other, boundaries).items():
            if key not in baseline:
                uncalibrated = True
                continue
            if value != baseline[key]:
                field = next((name for (stage, a), (other_stage, b)
                              in zip(baseline[key], value) if stage == other_stage
                              for name, x, y in zip((*M3_STATE_FIELDS, 'fpstate', 'ymm'), a, b)
                              if x != y), 'state/order')
                raise ValueError(label + ' at async boundary: ' + field)
        _need(not uncalibrated, 'M3 NOT EXERCISED: async boundary lacks native calibration; '
              'state not compared')
    elif other != baseline:
        for a, b in zip(baseline[0], other[0]):
            if a != b and a[:2] == b[:2]:
                fields = [name for name, x, y in
                          zip((*M3_STATE_FIELDS, 'fpstate', 'ymm'), a[2], b[2]) if x != y]
                raise ValueError(label + ': ' + ', '.join(fields))
        raise ValueError('M3 event/queue order divergence')


def _m3_result(results, summary, cell_results):
    if cell_results is not None:
        cell_results.extend(results)
    details = ['{fixture}/{cell} {tier} {status}'.format(**row)
               + (': ' + '; '.join(row['reasons']) if row['reasons'] else '') for row in results]
    return all(row['status'] == 'PASS' for row in results), '\n'.join([summary, *details])


def m3_verdict(out, image, *, private_details=None, cell_results=None,
               arch="amd64", oracle=None, translated_only=False):
    """Evaluate all available legs/cells; missing required tiers keep the matrix red.

    cell_results receives controlled names, status and reasons only. Public text
    has the same detail; raw helper/parser exceptions stay in private_details.
    A run-wide failure applies to each of its cells, without skipping cell checks.
    translated_only evaluates local proofs/state transitions without calibration
    or cross-host comparisons; its PASS cannot certify a differential.
    """
    errors = (ValueError, IndexError, KeyError, UnicodeError)
    modes, cells, missing = (), (), set()
    try:
        _need(image in M3_IMAGES, 'M3 unknown image')
        modes, cells = m3_modes(image), _m3_cells(image)
        missing_rows = re.findall(r'^XL-M3-NOT-EXERCISED (\w+) (\w+)$', out, re.M)
        _need(len(missing_rows) == len(re.findall(r'^XL-M3-NOT-EXERCISED\b', out, re.M))
              and len(set(missing_rows)) == len(missing_rows)
              and all(name == image and mode in modes[2:] for name, mode in missing_rows),
              'M3 malformed unsupported-profile record')
        missing = {mode for _, mode in missing_rows}
        _need('XL-ERROR: M3 observer attach failed' not in out,
              'M3 observer attach failed; inspect private DTrace diagnostic')
        observer_status = re.findall(r'^xl-m3-observer-rc=(\d+)$', out, re.M)
        observer_legs = re.findall(
            r'^xl-m3-observer-rc=(\d+)\nXL-PID (\w+) (\w+) \d+$', out, re.M)
        _need(len({(name, mode) for _, name, mode in observer_legs}) == len(observer_legs),
              'M3 duplicate observer leg status')
        failed_observers = {(name, mode) for status, name, mode in observer_legs if status != '0'}
        # Historical unscoped failures remain global; a translated tracer's
        # failure must not be attributed to the two completed native tracers.
        unscoped = list(observer_status)
        for status, _, _ in observer_legs:
            unscoped.remove(status)
        global_reasons = [] if all(status == '0' for status in unscoped) else ['M3 observer failed']
        enabled, runs, parse_errors = _parse(out, integrity_errors=global_reasons, arch=arch)
        replay_native(runs, parse_errors, oracle)
        _need(not translated_only or not any(mode in ('native1', 'native2') for _, mode in runs),
              'M3 translated-only check contains native execution')
        _need(enabled, f'M3 missing XI v{XI_VERSION} transport')
        _need(not (set(runs) - {(image, mode) for mode in modes if mode not in missing}),
              'M3 unexpected run or unsupported-profile run')
        _need((None, None) not in parse_errors,
              'M3 malformed/truncated trace; inspect private evidence')
        boundaries = _m3_async_boundaries(out, image)
        entries = _m3_async_entries(out, image, boundaries)
    except errors as error:
        reason = _m3_safe_error(error, private_details)
        results = [dict(fixture=c.fixture, cell=c.name, tier=mode.replace('_', '-'),
                        status='NOT EXERCISED' if mode in missing else 'FAIL',
                        reasons=[m3_skip_reason(image, mode) or reason]
                        if mode in missing else [reason])
                   for mode in (modes[2:] if translated_only else modes) for c in cells]
        summary = reason + ('; M3 NOT EXERCISED: ' + ', '.join(
            mode.replace('_', '-') for mode in modes if mode in missing) if missing else '')
        _, detail = _m3_result(results, summary, cell_results)
        return False, detail

    def check(reasons, action, category=None):
        try:
            return action()
        except errors as error:
            reason = _m3_safe_error(error, private_details)
            if category is not None and not str(error).startswith('M3 '):
                reason = category
            if reason not in reasons:
                reasons.append(reason)
            return None

    run_reasons, guest_runs, signatures, local_checks = {}, {}, {}, []
    native_modes = modes[:2]
    evaluation_modes = modes[2:] if translated_only else modes
    fatal_pc, fatal_reasons = None, []
    if cells[0].fatal_signal == 11:
        def fatal_site():
            sites = [[fields[0] for _, _, fields in runs[image, mode].rows('fatal-site')]
                     for mode in native_modes]
            _need(len(sites[0]) == len(sites[1]) == 1 and sites[0] == sites[1]
                  and 0 < sites[0][0] < XI_AMD64_HOLE_LO,
                  'M3 missing/different native fatal trap site')
            return sites[0][0]
        if translated_only:
            fatal_reasons.append('M3 NOT EXERCISED: native fatal-site calibration required')
        else:
            fatal_pc = check(fatal_reasons, fatal_site)
    expected_cells = {(c.fixture, c.name) for c in cells}
    for mode in evaluation_modes:
        if mode in missing:
            continue
        reasons = run_reasons[mode] = global_reasons + fatal_reasons
        integrity_reasons = list(global_reasons)
        if (image, mode) in failed_observers:
            reasons.append('M3 observer failed')
            integrity_reasons.append('M3 observer failed')
        run = runs.get((image, mode))
        if run is None:
            reasons.append('M3 missing native calibration/tier run')
            continue
        if (image, mode) in parse_errors:
            reasons.append('M3 malformed/truncated trace; inspect private evidence')
            integrity_reasons.append('M3 malformed/truncated trace; inspect private evidence')
        start = len(reasons)
        check(reasons, lambda: _m3_markers(run, cells))
        check(reasons, lambda: _m3_stdout_evidence(run))
        check(reasons, lambda: _need(
            run.status == (128 + cells[0].fatal_signal if cells[0].fatal_signal else 0),
            'M3 unexpected status/fatal signal'))
        if translated_only:
            why = integrity_reasons + reasons[start:]
            local_checks.append(dict(fixture=cells[0].fixture, cell='fixture-selfcheck', tier=mode.replace('_', '-'),
                                     status='FAIL' if why else 'PASS', reasons=why))
        records = check(reasons, lambda: _m3_records(run))
        recovered = None
        if records is not None:
            check(reasons, lambda: _need(
                [tid for tid, _, _ in run.rows('fatal-site')] ==
                ([tid for tid, _, _ in run.rows('signal')] if fatal_pc is not None else []),
                'M3 unexpected/missing fatal trap site boundary'))
            recovered = check(reasons, lambda: _m3_signals(run, cells, records, fatal_pc))
            check(reasons, lambda: _need(
                {row[1:3] for rows in records.values() for row in rows} == expected_cells,
                'M3 missing/unexpected exact-state cell'))
        if mode in native_modes:
            check(reasons, lambda: _need(
                not run.native and not run.rows('m3-unit') and not any(e.startswith('xi ') or e == 'mmap'
                                           for _, _, e, _ in run.events),
                'M3 native calibration has XI/census records'))
        else:
            start = len(reasons)
            check(reasons, lambda: _proof(run, fatal=bool(cells[0].fatal_signal)),
                  'M3 invalid XI registration/span/pin/flags/stats proof')
            check(reasons, lambda: _census(run), 'M3 invalid native syscall census')
            check(reasons, lambda: _placement(run), 'M3 invalid translator mapping placement')
            check(reasons, lambda: _need(
                not any(run.rows(e) for e in ('xi refused', 'xi contained', 'nosys'))
                and all(f[0] in NORMAL_REPORTS for _, _, f in run.rows('xi report')),
                'M3 unexpected signal/refusal/diagnostic stop'))
            stops = {0x52300001: 'XI_BAD_RETURN', 0x52300002: 'XI_BAD_CONTEXT',
                     0x52300003: 'XI_BAD_EVENT_ORDER', 0x52300004: 'XI_DELIVERY_FAILED',
                     0x52300006: 'XI_PAGE_ERROR_UNAVAILABLE',
                     0x52300007: 'XI_BAD_GUEST_MAP',
                     0x52300008: 'XI_GUEST_MAP_N2'}
            for _, _, fields in run.rows('xi report'):
                if fields[0] == 1 and fields[-1] in stops:
                    reasons.append('M3 runtime stop: ' + stops[fields[-1]])
            if translated_only:
                why = integrity_reasons + reasons[start:]
                local_checks.append(dict(fixture=cells[0].fixture, cell='runtime-proof', tier=mode.replace('_', '-'),
                                         status='FAIL' if why else 'PASS', reasons=why))
        if recovered is not None:
            guest_runs[mode] = check(reasons, lambda: _m3_guest_run(
                run, sum(c.handlers for c in cells), recovered))
        for cell in cells:
            tier = mode.replace('_', '-')
            actual_tier = None if mode in native_modes else tier if tier in cell.tiers else 'block'
            cell_reasons = []
            signature = check(cell_reasons, lambda: _m3_cell(
                run, cell, actual_tier, proof_errors=cell_reasons, boundaries=boundaries, entries=entries,
                exact_flags=arch == 'arm64'))
            if cell.fixture == 'async' and actual_tier == 'block' and records is not None:
                check(cell_reasons, lambda: _need(all(
                    _number(row[7]) in boundaries
                    for rows in records.values() for row in rows
                    if row[1:4] == (cell.fixture, cell.name, 'profile')),
                    'M3 compiled async site outside authored boundaries'))
            signatures[mode, cell.fixture, cell.name] = signature, cell_reasons

    if translated_only:
        results = local_checks
        for mode in evaluation_modes:
            for cell in cells:
                if mode in missing:
                    reasons = [m3_skip_reason(image, mode) or 'M3 unsupported required tier']
                    status = 'NOT EXERCISED'
                else:
                    reasons = (run_reasons.get(mode, []) +
                               signatures.get((mode, cell.fixture, cell.name), (None, []))[1])
                    status = ('NOT EXERCISED' if reasons and all(r.startswith('M3 NOT EXERCISED:') for r in reasons)
                              else 'FAIL' if reasons else 'PASS')
                results.append(dict(fixture=cell.fixture, cell=cell.name, tier=mode.replace('_', '-'),
                                    status=status, reasons=list(dict.fromkeys(reasons))))
        return _m3_result(results, 'M3 translated-only local delivery, state and tier proofs', cell_results)

    calibration_reasons = []
    if all(guest_runs.get(mode) is not None for mode in native_modes):
        check(calibration_reasons, lambda: _need(
            not _sony_differences(guest_runs['native1'], guest_runs['native2'], private_details),
            'M3 native calibration stream differs'))
    else:
        calibration_reasons.append('M3 incomplete native calibration stream')
    baselines, calibration = {}, {}
    for cell in cells:
        key = cell.fixture, cell.name
        reasons = calibration[key] = list(calibration_reasons)
        for mode in native_modes:
            reasons.extend(run_reasons.get(mode, []))
            reasons.extend(signatures.get((mode, *key), (None, []))[1])
        baseline, second = [signatures.get((mode, *key), (None, []))[0] for mode in native_modes]
        if baseline is not None and second is not None:
            if cell.fixture == 'async':
                frames = check(reasons, lambda: _m3_async_frames(baseline, boundaries))
                other = check(reasons, lambda: _m3_async_frames(second, boundaries))
                if frames is not None and other is not None:
                    for frame, value in other.items():
                        check(reasons, lambda: _need(frame not in frames or frames[frame] == value,
                              'M3 native exact-state calibration differs at async boundary'))
                        frames[frame] = value
                    baselines[key] = frames
            else:
                check(reasons, lambda: _m3_compare(baseline, second, cell, boundaries,
                      label='M3 native exact-state calibration differs'))
                baselines[key] = baseline
        else:
            reasons.append('M3 incomplete native exact-state calibration')

    results = []
    for mode in modes:
        stream_reasons = []
        if mode not in native_modes and mode not in missing:
            if any(calibration.values()):
                stream_reasons.append('M3 native calibration failed')
            elif guest_runs.get('native1') is not None and guest_runs.get(mode) is not None:
                check(stream_reasons, lambda: _need(
                    not _sony_differences(guest_runs['native1'], guest_runs[mode], private_details),
                    'M3 Orbis/status/stdout/trap stream differs'))
            else:
                stream_reasons.append('M3 incomplete Orbis/status/stdout/trap stream')
        for cell in cells:
            key = cell.fixture, cell.name
            if mode in missing:
                status, reasons = 'NOT EXERCISED', [m3_skip_reason(image, mode) or 'M3 unsupported required tier']
            else:
                signature, local = signatures.get((mode, *key), (None, []))
                reasons = list(run_reasons.get(mode, [])) + local + stream_reasons
                if mode not in native_modes:
                    if calibration[key]:
                        reasons.append('M3 native calibration failed')
                    if not calibration[key] and signature is not None and key in baselines:
                        check(reasons, lambda: _m3_compare(baselines[key], signature, cell, boundaries))
                elif calibration[key]:
                    reasons.extend(calibration[key])
                status = ('NOT EXERCISED' if reasons and all(r.startswith('M3 NOT EXERCISED:') for r in reasons)
                          else 'FAIL' if reasons else 'PASS')
            results.append(dict(fixture=cell.fixture, cell=cell.name, tier=mode.replace('_', '-'),
                                status=status, reasons=list(dict.fromkeys(reasons))))
    ok = all(row['status'] == 'PASS' for row in results)
    summary = ('M3 cell failures' if any(row['status'] == 'FAIL' for row in results) else
               'M3 NOT EXERCISED: ' + ', '.join(mode.replace('_', '-') for mode in modes if mode in missing)
               if missing else 'M3 complete calibrated cells, delivery, state and tier proof equal' if ok
               else 'M3 cell failures')
    return _m3_result(results, summary, cell_results)


def m3_command(image, *, native=True):
    """Bounded isolated legs. The observer is a supervisor-supplied DTrace file.

    /root/orbis/m3t1-observer.d must emit the grammar above from real kernel/
    runtime boundaries and configure/verify test-only tiers. The per-leg tracer
    attaches pid probes after our runtime's test-only startup rendezvous.
    Never manufacture observer rows from M3T1 stdout or diagnostic REPORTs.
    """
    _need(image in M3_IMAGES, 'M3 unknown image')
    setup = XLATE.split('for xl_fixture in ', 1)[0]
    predicate = '(strstr(execname, "xlate_") == execname || strstr(execname, "signal_frame") == execname)'
    trace = DTRACE.replace(_PRED, '@@M3@@').replace(_ALL, predicate).replace('@@M3@@', predicate)
    trace += '\n' + _clause('proc:::exec-success', 'exec', '', '', predicate)
    if _m3_cells(image)[0].fatal_signal == 11:
        trace += '\n' + _clause('fbt:kernel:trapsignal:entry', 'fatal-site', '0x%x',
                               '((struct thread *)arg0)->td_frame->tf_rip', predicate)
    trace += '\n' + _sony_id_dtrace(predicate)
    setup = setup.replace(shlex.quote(DTRACE), shlex.quote(trace), 1)
    setup = setup.replace('xl_timeout=20\n', f'xl_timeout={300 if image.endswith("_public") else 60}\n', 1)
    # Fail closed without independent observation; no hidden -Z witness skip.
    setup = setup.replace('dtrace -Z -q', 'test -s /root/orbis/m3t1-observer.d || exit 1\n'
                          'cat /root/orbis/m3t1-observer.d >> /tmp/xl.d || exit 1\n'
                          'dtrace -C -Z -q')
    # H's base trace and W's per-leg stream stay distinct until collection.
    # All m3 rows for one thread come from ONE tracer; reconstruct by ordinal.
    setup = setup.split('xl_run() {', 1)[0]
    setup = setup.replace('xl_dt=\n', 'xl_dt=\nxl_runner=\nxl_sampler=\nxl_observer=\nxl_pid=\n')
    setup = setup.replace('    if [ -n "$xl_runner" ]; then',
                          '    if [ -n "$xl_runner" ]; then\n'
                          '        if [ -n "$xl_pid" ]; then kill -CONT "$xl_pid" 2>/dev/null; fi')
    setup = setup.replace('    if [ -n "$xl_dt" ]; then',
                          '    if [ -n "$xl_observer" ]; then\n'
                          '        xl_bounded_stop "$xl_observer" || xl_cleanup_status=1\n'
                          '        xl_observer=\n    fi\n    if [ -n "$xl_dt" ]; then')
    setup += ('\n: > /tmp/m3-all.dt\n: > /tmp/m3-all.err\n'
              '. /root/orbis/m3t1-run.sh || exit 1\n'
              'timeout -k 2 20 /root/orbis/m3t1-profile ordinary || exit 1\n')
    body = f'\nsysctl debug.sce_xlate.match= >/dev/null || exit 1\nxl_run {image} native1\nxl_run {image} native2\n'
    if image.startswith('xlate_sig_async'):
        body = (f'\nnm -n /root/orbis/{image} > /tmp/m3-symbols || exit 1\n'
                f"awk '$3 ~ /^(m3_spin_[a-f]|m3_async_spin)$/ {{print \"XL-M3-SYMBOL {image} \" $3 \" 0x\" $1}}' /tmp/m3-symbols\n"
                + body)
    for mode in m3_modes(image)[2:]:
        if m3_skip_reason(image, mode):
            body += f'echo "XL-M3-NOT-EXERCISED {image} {mode}"\n'
            continue
        profile = mode + ('_deferral' if image.startswith('xlate_sig_async') else '')
        body += (f'if timeout -k 2 20 /root/orbis/m3t1-profile {profile}; then\n'
                 f'    sysctl debug.sce_xlate.match={image} debug.sce_xlate.guest_signals=1 >/dev/null || exit 1\n'
                 f'    xl_run {image} {mode}\n'
                 '    sysctl debug.sce_xlate.guest_signals=0 debug.sce_xlate.match= >/dev/null || exit 1\n'
                 'else\n    xl_profile_rc=$?\n'
                 f'    if [ "$xl_profile_rc" = 78 ]; then echo "XL-M3-NOT-EXERCISED {image} {mode}"; else exit 1; fi\n'
                 'fi\n')
    finish = XLATE.rsplit('\nsleep 1\n', 1)[1]
    finish = finish.replace('cat /tmp/xl.dt', 'cat /tmp/xl.dt /tmp/m3-all.dt')
    finish = finish.replace('cat /tmp/xl.err', 'cat /tmp/xl.err /tmp/m3-all.err')
    if not native:
        body = body.replace(f'xl_run {image} native1\n', '')
        body = body.replace(f'xl_run {image} native2\n', '')
    return setup + body + '\nsleep 1\n' + finish


def m3_budget(image):
    modes = [mode for mode in m3_modes(image) if not m3_skip_reason(image, mode)]
    return sum(m3_leg_timeout(image, mode) for mode in modes) + (len(modes) - 2) * 20 + 180


def m3_leg_timeout(image, mode):
    # Match m3t1/run.sh; skipped profiles never need a larger timeout.
    return 300 if image.endswith('_public') else 60


def m3_matrix_verdict(outputs, *, staged):
    if not staged:
        return False, 'M3 missing staged public fixture; no slice completion'
    if set(outputs) != set(M3_IMAGES):
        return False, 'M3 missing raw/public exact-state image; no slice completion'
    results, details = [], []
    for image in M3_IMAGES:
        ok, detail = m3_verdict(outputs[image], image, cell_results=results)
        if not ok:
            details.append(image + ': ' + detail)
    if details:
        summary = ('M3 cell failures' if any(row['status'] == 'FAIL' for row in results)
                   else 'M3 NOT EXERCISED: incomplete raw/public exact-state matrix')
        return False, '\n'.join([summary, *details])
    return True, 'M3 every required raw/public cell and tier has calibrated evidence'


def _m3_guest_run(run, handlers, recovered=()):
    """Remove witnessed host recovery and normalize successful guest417.

    Native return registers are restored context, not a normal syscall result;
    complete observer context/resume samples independently compare those bytes.
    Every failed 417 retains the ordinary same-run RDX/error rules (S28 tests it).
    """
    pending, successes, events = {}, 0, []
    native = run.mode in ('native1', 'native2')
    for index, (tid, stamp, event, fields) in enumerate(_record_order(run)):
        if index in recovered:
            continue
        if event == 'entry' and fields[0] == 'orbis_sigreturn':
            _need(tid not in pending and len(fields) == 8, 'M3 incomplete 417 entry')
            pending[tid] = fields
        elif event == 'return' and fields[0] == 'orbis_sigreturn':
            entry = pending.pop(tid, None)
            _need(entry is not None, 'M3 unpaired 417 return')
            if fields[-1] == (-2 if native else 0):
                successes += 1
                fields = ('orbis_sigreturn', 0, entry[7], 0)
        events.append((tid, stamp, event, fields))
    _need(not pending and successes == handlers, 'M3 missing/duplicate successful guest417 syscall')
    return replace(run, events=events)


def _m3_stdout_evidence(run):
    """Bind the complete marker output to independently traced successful writes."""
    pending, sizes = {}, []
    for tid, _, event, fields in _record_order(run):
        if event == 'entry' and fields[0] == 'write':
            _need(tid not in pending and (fields[1] != 1 or fields[2] != 0),
                  'M3 unexpected/unpaired output write')
            pending[tid] = fields[1], fields[3]
            if fields[1] == 1:
                sizes.append(fields[3])
        elif event == 'return' and fields[0] == 'write':
            entry = pending.pop(tid, None)
            _need(entry is not None and (entry[0] != 1 or
                  (fields[1] == entry[1] and fields[-1] == 0)),
                  'M3 output write did not complete')
    marker_output = _m3_marker_output(run)
    prefix_size = len(run.stdout) - len(marker_output)
    prefix_writes = 0
    while prefix_size > 0 and prefix_writes < len(sizes):
        prefix_size -= sizes[prefix_writes]
        prefix_writes += 1
    _need(prefix_size == 0, 'M3 incomplete public startup write evidence')
    sizes = sizes[prefix_writes:]
    expected = []
    for line in marker_output.splitlines(keepends=True):
        if run.fixture.startswith('signal_frame') and line.startswith(b'ok   '):
            expected.extend((5, len(line) - 6, 1))
        else:
            expected.append(len(line))
    _need(not pending and sizes == expected, 'M3 truncated/missing marker write evidence')
    exits = [fields for _, _, fields in run.rows('entry') if fields[0] == '_exit']
    _need((len(exits) == 1 and exits[0][1] == run.status) if run.status < 128 else not exits,
          'M3 missing/unexpected terminal guest exit')
