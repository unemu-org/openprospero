"""SPDX-License-Identifier: BSD-2-Clause

Own C1 fixture v1 contract/reference arithmetic. No measurement data.
R/H consume the generated c1-fixtures.json, never infer work from filenames.
"""
MAGIC = 0x31463143
VERSION = 1
SEED = 0x12345678
ARRAY_WORDS = 256
WORKLOADS = {
    "integer": (1, 1048576),
    "memory": (2, 1048576),
    "sse2": (3, 1048576),
    "chain_tiny": (4, 1048576),
    "chain_large": (5, 4096),
    "empty": (6, 1048576),
}
# Opt-in diagnostic workload; ordinary six primary workloads remain unchanged.
CONTENTION = "contention"
CONTENTION_ID = 9
SOURCE_FILES = (
    "xlate_c1_static.S", "xlate_c1_cpu.c", "xlate_c1_kernels.S",
    "xlate_c1_protocol.h", "xlate_common.inc", "sce.ld",
    "xlate_lk_empty.c", "xlate_lk_thr.c",
)
MARKERS = {
    "syscall": 39,
    "raw_args": ["magic", "sequence", "workload_id", "iterations", "warmup", "version"],
    "sequence": {"ready": 1, "start": 2, "end": 3},
    "registers": ["rdi", "rsi", "rdx", "r10", "r8", "r9"],
    "capture": "raw registers at syscall entry; getppid has no decoded arguments",
}
RECORD_FIELDS = [
    "magic", "version", "workload_id", "iterations", "warmup", "checksum",
    "expected_checksum", "status", "work_items", "reserved_zero",
]


def fixture_spec(workload, iterations=None, warmup=1):
    ident, default = (CONTENTION_ID, 4096) if workload == CONTENTION else WORKLOADS[workload]
    n = default if iterations is None else iterations
    if type(n) is not int or not 1 <= n <= 2147483647:
        raise ValueError("iterations must be an integer in [1, 2147483647]")
    if type(warmup) is not int or warmup not in (0, 1):
        raise ValueError("warmup must be 0 or 1")
    if workload == "integer":
        expected = SEED + 8 * (n // 2) + 5 * (n % 2)
        instructions = 3 + 5 * n + (n + 1) // 2
        items = n
    elif workload == "memory":
        # Each slot k is visited c times and yields k+3, k+6, ..., k+3c.
        visits = [n // ARRAY_WORDS + int(k < n % ARRAY_WORDS)
                  for k in range(ARRAY_WORDS)]
        expected = sum(c * k + 3 * c * (c + 1) // 2 for k, c in enumerate(visits))
        instructions = 1031 + 8 * n
        items = n
    elif workload == "sse2":
        # Each pair contributes 24k+29; an odd tail contributes 12k+10.
        pairs, odd = divmod(n, 2)
        expected = 12 * pairs * pairs + 17 * pairs + odd * (12 * pairs + 10)
        instructions = 6 + 11 * n
        items = 2 * n  # binary64 lane additions; shuffle is separately counted
    elif workload.startswith("chain_") or workload == CONTENTION:
        blocks = 16 if workload == "chain_tiny" else 1024
        expected = SEED + blocks * n
        instructions = 3 + (2 * blocks + 2) * n
        items = blocks * n  # add+jump pairs, not actual JIT compile events
    else:
        expected, instructions, items = SEED, 2, 0
    spec = {
        "workload": workload, "workload_id": ident, "iterations": n,
        "warmup": warmup, "mode": "warm" if warmup else "cold",
        "expected_checksum": expected, "work_items": items,
        "payload_guest_instructions": instructions,
        "payload_invocations": 1 + warmup,
        "instruction_scope": "xlate_c1_payload entry through ret, one invocation",
    }

    if workload == CONTENTION:
        spec.update(threads=2, protocol="c1-f2", marker_version=2,
                    thread_ids=[0, 1], chain_blocks_per_thread=1024,
                    per_thread_work=True, shared_vm=True,
                    barrier="after-ready-and-optional-warmup-before-start",
                    marker_thread="r9=2|(thread_id<<32)", record_thread="reserved_zero=thread_id")
    return spec


def compile_defines(spec):
    return [f"-DC1_{key.upper()}={spec[value]}" for key, value in (
        ("workload", "workload_id"), ("iterations", "iterations"),
        ("warmup", "warmup"), ("expected", "expected_checksum"),
        ("work_items", "work_items"))]


def source_contract():
    return {
        "schema": "openprospero.c1-fixtures.v1", "magic": MAGIC, "version": VERSION,
        "markers": MARKERS,
        "record": {"syscall": 4, "fd": 1, "size": 80, "encoding": "10 little-endian u64",
                   "fields": RECORD_FIELDS},
        "exit_status": {"pass": 0, "checksum_failure": 1, "record_write_failure": 2},
        "payload_symbol": "xlate_c1_payload", "entry_symbol": "_start",
        "timing": "START entry to END entry; subtract a paired empty bracket; retain signed raw/corrected ns",
        "instruction_warning": "Payload counts are source arithmetic, not measured engine counts; bracket and startup instructions are additional.",
    }
