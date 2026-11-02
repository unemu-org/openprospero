"""S8 retail title oracle. Compare every row, including error buffers and guards.

Known divergences are bounded alternate replies, never optional rows. They are
returned separately for the gate console and artifacts. Record line numbers
below refer to the immutable tests/experiments/t4_*.expected files.
"""
from dataclasses import dataclass, field
import re

EXPERIMENTS = ("t4_dmem_ctx", "t4_dmem_alloc", "t4_dmem_alias", "t4_vq_bytes",
               "t4_flex_charge", "t4_flex_refund")
POISON = "a5a5a5a5a5a5a5a5"
MIB = 1 << 20
STEP = 16 * MIB
TOTAL = 448 * MIB
ENTRY = 0x1b578000


# Known divergences reached through an alternate answer, by bead.
ALTERNATE_BEADS = {"TITLE_MUNLOCK": "op-gf6.7.17"}


@dataclass
class Result:
    problems: list = field(default_factory=list)
    divergences: list = field(default_factory=list)
    masks: set = field(default_factory=set)
    commit: str | None = None


def number(line, key, base=16):
    m = re.search(rf"(?:^| ){re.escape(key)} (-?[0-9a-f]+)(?= |$)", line)
    if not m:
        raise ValueError(f"missing {key}: {line}")
    return int(m[1], base)


def put(line, key, value, base=16):
    value = str(value) if base == 10 else format(value, "x")
    return re.sub(rf"(?<!\S)({re.escape(key)} )-?[0-9a-f]+(?= |$)",
                  lambda m: m[1] + value, line, count=1)


def wrapped(raw):
    # READ userspace libkernel +0x190c2..+0x190d8: clamp to at least
    # 1 MiB before subtracting and flooring (including exact exhaustion).
    return (max(raw, MIB) - MIB) & -MIB


def entry_rows(rows, experiment, entry):
    """Apply only deviation (b), preserving the entire measured operation trace.

    flex_charge 16-205 / 212-535: at exactly 448 MiB entry, one extra
    16 MiB success/refund precedes exhaustion. Clone measured blocks, retaining
    their original line locators; never consume arbitrary guest repetitions.
    """
    rows = list(rows)
    if experiment == "t4_flex_charge" and entry == TOTAL:
        success = [(n, line.replace("222400000", "223400000")
                    .replace("total-MiB 432", "total-MiB 448"))
                   for n, line in rows if 198 <= n <= 204]
        pos = next(i for i, (n, _) in enumerate(rows) if n == 205)
        rows[pos:pos] = success
        cleanup = [(n, line.replace("208400000", "223400000"))
                   for n, line in rows if 212 <= n <= 223]
        pos = next(i for i, (n, _) in enumerate(rows) if n == 536)
        rows[pos:pos] = cleanup
    charged, release_len, system_va = 0, 0, None
    out = []
    for n, line in rows:
        if experiment in ("t4_flex_charge", "t4_flex_refund"):
            if " map " in line and " rc 0 va " in line and " system 1 " not in line:
                charged += number(line, "len")
            if " map system system 1 " in line:
                system_va = number(line, "va")
            if "ReleaseFlexibleMemory " in line:
                release_len = 0 if system_va == number(line, "va") else number(line, "len")
            if " munmap rc 0 " in line:
                charged -= release_len
            if " munmap-16MiB rc 0 " in line:
                charged -= STEP
        raw = entry - charged
        if "sysctl vm.budgets.mlock_avail read " in line:
            line = put(put(put(line, "value", raw, 10), "hex", raw), "bytes", raw)
        if " available " in line and " MiB " in line:
            line = put(put(line, "bytes", wrapped(raw), 10), "MiB", wrapped(raw) >> 20, 10)
        if "stop before-write-step " in line:
            line = put(line, "last-available", wrapped(raw), 10)
        out.append((n, line))
    return out


class Comparison:
    def __init__(self, result):
        self.result = result
        self.tokens, self.gaps, self.vas = [], [], []
        self.live = {}
        self.armed = None
        self.query_error = None
        self.pending_release = None
        self.munlock_success = False
        self.binding_gap = None

    def known(self, name, bead, n, got, want):
        self.result.divergences.append(
            f"known divergence {name} [{bead}] record line {n}: got {got!r}; retail {want!r}")

    def mask(self, name):
        self.result.masks.add(name)

    def token(self, value):
        for ranges in (self.tokens, self.gaps):
            for start, end, target in reversed(ranges):
                if start <= value <= end:
                    return target + value - start
        return value

    def va(self, value):
        for start, end, target in reversed(self.vas):
            if start <= value <= end:
                return target + value - start
        return value

    def bound(self, value):
        # observed_bounds derives its tiny search intervals from the latest
        # Available answer, which may differ from an earlier allocation at the
        # same retail coordinate (e.g. align-2MiB versus binding-observed-gap).
        if self.binding_gap:
            old, new = self.binding_gap
            if old <= value <= old + 0x10000:
                return new + value - old
        return self.token(value)

    def row(self, got, want, n):
        retail = want
        # BUILD_STAMP: every record line 2, S8 normalization; no (a)-(g)
        # waiver: build provenance is not the memory ABI.
        if "{commit}" in want:
            import title_guest
            m = re.fullmatch(re.escape(want).replace(re.escape("{commit}"),
                                                   f"({title_guest.COMMIT})"), got)
            if m:
                self.result.commit = m[1]
                self.mask("BUILD_STAMP")
                return
        # DESCRIPTOR: ctx 12/15/18; alloc/alias/vq 5. No (a)-(g)
        # waiver: descriptor allocation belongs to the host's open-file state.
        if " open " in want and " cf 0" in want:
            fd = number(got, "rc", 10)
            if fd < 0:
                raise ValueError("negative successful descriptor")
            want = put(want, "rc", fd, 10)
            self.mask("DESCRIPTOR")

        # TOKEN_PLACEMENT: alloc 7/9/25/77/231-282, alias 8/151,
        # vq 12. No (a)-(g) waiver: occupancy-dependent coordinates only;
        # lengths, alignment, bounds and token references remain assertions.
        if " armed alloc " in want:
            stage = want.split(" armed alloc ")[1].split()[0]
            dynamic = stage.startswith("binding-") or stage in ("exact-hole", "reuse-type0")
            if dynamic:
                for key in ("start", "end"):
                    translate = self.bound if stage.startswith("binding-") else self.token
                    want = put(want, key, translate(number(want, key)))
            self.armed = (number(want, "start"), number(want, "end"),
                          number(want, "len"), max(0x4000, number(want, "align")),
                          number(want, "type", 10))
        if " alloc " in want and " phys " in want:
            if " cf 0 " in want:
                old, new = number(want, "phys"), number(got, "phys")
                start, end, length, align, kind = self.armed
                if not (start <= new <= end - length and new % align == 0):
                    raise ValueError("allocation outside bounds or misaligned")
                if any(s < new + length and new < e for s, (e, _) in self.live.items()):
                    raise ValueError("allocation overlaps live owned memory")
                self.tokens.append((old, old + length, new))
                self.live[new] = (new + length, kind)
                want = put(want, "phys", new)
            else:
                want = put(want, "phys", self.armed[0])  # untouched input on error
            self.mask("TOKEN_PLACEMENT")
        if " token " in want or (" phys " in want and " alloc " not in want):
            for key in ("token", "phys"):
                if f" {key} " in want:
                    want = put(want, key, self.token(number(want, key)))
            self.mask("TOKEN_PLACEMENT")
        if " armed release " in want:
            self.pending_release = (number(want, "token"), number(want, "len"))
        elif self.pending_release and " rc 0 errno 0 raw 0 cf 0" in got:
            start, length = self.pending_release
            end = start + length
            remaining = {}
            for s, (e, kind) in self.live.items():
                if e <= start or s >= end:
                    remaining[s] = (e, kind)
                else:
                    if s < start:
                        remaining[s] = (start, kind)
                    if e > end:
                        remaining[end] = (e, kind)
            self.live = remaining
            self.pending_release = None
        elif " rc " in got:
            self.pending_release = None
        if " binding " in want and " S " in want:
            want = put(want, "S", self.bound(number(want, "S")))
        if " reuse requested " in want:
            for key in ("requested", "returned"):
                want = put(want, key, self.token(number(want, key)))

        if " available " in want and " bounds " in want:
            fields = want.split()
            i = fields.index("bounds")
            lo, hi = (int(v, 16) for v in fields[i+1:i+3])
            # Fixed search bounds (0, page/unaligned, half/full capacity) are ABI
            # inputs. Only observed-gap / owned-hole bounds follow placement.
            if lo not in (0, 0x4000, 0x5000) or hi not in (0x120000000, 0x90000000):
                translate = self.bound if " available binding-" in want else self.token
                fields[i+1:i+3] = [f"{translate(lo):x}", f"{translate(hi):x}"]
                want = " ".join(fields)
            if " rc 0 cf 0 " in retail:
                new, size = number(got, "start"), number(got, "size")
                low, high = (int(v, 16) for v in want.split()[i+1:i+3])
                align = max(0x4000, number(want, "align"))
                if not (low <= new <= high and new % align == 0 and
                        size % 0x4000 == 0 and 0 < size <= high - new):
                    raise ValueError("invalid available gap")
                if number(retail, "start") + number(retail, "size") == hi and new + size != high:
                    raise ValueError("available tail gap does not reach search end")
                if any(s < new + size and new < e for s, (e, _) in self.live.items()):
                    raise ValueError("available gap overlaps live owned memory")
                if " available binding-observed-gap " in want:
                    self.binding_gap = (number(retail, "start"), new)
                self.gaps.append((number(retail, "start"),
                                  number(retail, "start") + number(retail, "size"), new))
                want = put(put(want, "start", new), "size", size)
                self.mask("TOKEN_PLACEMENT")
            else:
                want = put(want, "start", self.token(number(retail, "start")))

        if " type " in want or " query " in want:
            if " token " in want and " rc 0 cf 0 " in want:
                for key in ("start", "end"):
                    want = put(want, key, self.token(number(retail, key)))
                if got != want:
                    token = number(want, "token")
                    matches = [(s, e, t) for s, (e, t) in self.live.items()
                               if s <= token < e or (" flags 1 " in want and s > token)]
                    if matches:
                        start, end, _ = min(matches)
                        alternate = put(put(want, "start", start), "end", end)
                        if got == alternate:
                            self.known("DIRECT_RUN_OR_NEXT", "op-gf6.7.14", n, got, retail)
                            return

        # VA_PLACEMENT: alias 9-22, vq 13-74, charge 16/21,
        # refund 16/58/78-85. No (a)-(g) waiver: addresses move; offsets,
        # mapped lengths, fixed-address identity and wire fields do not.
        raw_map = " map " in want and " phys " in want and " cf 0" in want
        if raw_map:
            old, new = number(retail, "rc", 10), number(got, "rc", 10)
            if new <= 0 or new % 0x4000:
                raise ValueError("invalid mapped address")
            self.vas.append((old, old + number(want, "len"), new))
            want = put(want, "rc", new, 10)
            self.mask("VA_PLACEMENT")
        if " va " in want:
            old = number(retail, "va")
            creates = ("map " in want or " reserve " in want) and " rc 0 va " in want
            if creates:
                new = number(got, "va")
                if new <= 0 or new % 0x4000:
                    raise ValueError("invalid mapped address")
                length = number(want, "len") if " len " in want else (0xc000 if " reserve " in want else 0x4000)
                self.vas.append((old, old + length, new))
            if "572 stack " in want and self.va(old) == old:
                # The measured main stack is 2 MiB; retain its size and the
                # sample's relative position when relocating the wire bounds.
                self.vas.append((old - 0x200000, old + 0x200000,
                                 number(got, "va") - 0x200000))
            want = put(want, "va", self.va(old))
            self.mask("VA_PLACEMENT")
        if " fixed-replacement rc " in want:
            for key in ("requested", "returned"):
                want = put(want, key, self.va(number(retail, key)))

        # S7 width is ABI, never a mask (ctx 5/7, charge 12, refund 9).
        if " name2oid rc 0 cf 0 width 12 " in want:
            if got == want.replace("width 12", "width 8"):
                self.known("S7_OID_WIDTH", "op-gf6.7.11", n, got, retail)
                return

        # LAZY_RESIDENCY: (c), charge 21/222; refund 58/60/84/86.
        # Only the count on successful queries varies; errors/canaries stay exact.
        if " mincore " in want and " rc 0 cf 0 " in want:
            count = number(got, "nonzero", 10)
            if not 0 <= count <= number(want, "entries", 10):
                raise ValueError("invalid residency count")
            want = put(want, "nonzero", count, 10)
            self.mask("LAZY_RESIDENCY")
        # MADV_FREE_CONTENT: (d), refund 59 only; FIXED fresh zeros (85)
        # are deliberately asserted. Pattern pages must be a subset of nonzero.
        if "read-pages MADV_FREE-before-retouch " in want:
            pattern, nonzero = number(got, "pattern-5a", 10), number(got, "nonzero", 10)
            if not 0 <= pattern <= nonzero <= 1024:
                raise ValueError("invalid MADV_FREE sample counts")
            want = put(put(want, "pattern-5a", pattern, 10), "nonzero", nonzero, 10)
            self.mask("MADV_FREE_CONTENT")
        # UNSETTLED_REUSE: alias 159; not established by (a)-(g): evidence
        # register explicitly conflicts with D6. Keep token identity (same),
        # seeded and offsets exact; same describes the token, not the content.
        if " reuse samples " in want:
            want = re.sub(r"bytes [0-9a-f]+ [0-9a-f]+", "bytes {reuse}", want)
            got = re.sub(r"bytes [0-9a-f]{1,2} [0-9a-f]{1,2}(?= )", "bytes {reuse}", got)
            self.mask("UNSETTLED_REUSE")

        if " 572 " in want:
            want = self.query(got, want, retail, n)

        alternates = []
        if " munlock rc -1 errno 22 raw 16 cf 1" in want:
            alternates.append(("TITLE_MUNLOCK", want.replace("rc -1 errno 22 raw 16 cf 1", "rc 0 errno 0 raw 0 cf 0")))
            self.munlock_success = got == alternates[-1][1]
        if "t4_flex_charge done cleanup-ok 0 " in want and self.munlock_success:
            alternate = want.replace("cleanup-ok 0", "cleanup-ok 1")
            if got == alternate:
                self.known("MUNLOCK_CLEANUP", "op-gf6.7.17", n, got, retail)
                return
            want = alternate
        if got != want:
            for name, alternate in alternates:
                if got == alternate:
                    self.known(name, ALTERNATE_BEADS[name], n, got, retail)
                    return
            self.result.problems.append(f"record line {n}: got {got!r}; want {want!r}")

    def query(self, got, want, retail, n):
        header = re.search(r" 572 ([\w-]+) va \w+ flags (\d+) size (\d+)", want)
        if header:
            stage, size = header[1], int(header[3])
            error = None
            if size != 72:
                error = 22
            elif stage in ("flexible", "flexible-written", "system-flexible",
                           "system-flexible-written", "stack"):
                error = 45
            self.query_error = None
            if error is not None:
                alternate = re.sub(r"rc \d+ errno \d+ cf [01]", f"rc {error} errno {error} cf 1", want)
                if got == alternate:
                    self.query_error = error
                    self.known("VQ_SIZE_OR_KIND", "op-gf6.7.15", n, got, retail)
                    return got
        if " 572 bytes " in want:
            head, words = want.split(" words ")
            values = words.split()
            offset = number(want, "offset", 10)
            if self.query_error:
                alternate = head + " words " + " ".join([POISON] * len(values))
                if got == alternate:
                    self.known("VQ_UNWRITTEN_REPLY", "op-gf6.7.15", n, got, retail)
                    return got
                return alternate
            if offset == 0 and values[0] != POISON:
                values[:2] = [f"{self.va(int(v, 16)):x}" for v in values[:2]]
                if int(values[2], 16):
                    values[2] = f"{self.token(int(values[2], 16)):x}"
                want = head + " words " + " ".join(values)
            # ANON_DEFAULT_NAME: vq 16/57, alias 13. S8 permits this
            # build-dependent default; no (a)-(g) letter covers names.
            # Clear ONLY bytes 33..63; byte 32 flags and byte 64 stay exact.
            if offset == 32 and bytes.fromhex(f"{int(values[0], 16):016x}")[::-1][1:].startswith(b"anon:"):
                _, actual = got.split(" words ")
                data = b"".join(int(v, 16).to_bytes(8, "little") for v in actual.split())
                if len(data) != 32:
                    raise ValueError("wrong anonymous name wire width")
                name = data[1:]
                if not (name == bytes(len(name)) or
                        re.fullmatch(rb"anon:[0-9a-f]{12}\x00+", name)):
                    raise ValueError("invalid anonymous default name")
                def clear(line):
                    h, w = line.split(" words ")
                    b = b"".join(int(v, 16).to_bytes(8, "little") for v in w.split())
                    b = b[:1] + bytes(31)
                    return h + " words " + " ".join(f"{int.from_bytes(b[i:i+8], 'little'):x}" for i in range(0, 32, 8))
                want, normalized = clear(want), clear(got)
                self.mask("ANON_DEFAULT_NAME")
                if normalized == want:
                    return got
                if (" bytes reserved " in want or " bytes hole flags 1 " in want):
                    if normalized == put(want, "words", 1):
                        self.known("VQ_RESERVATION_FLAGS", "op-gf6.7.15", n, got, retail)
                        return got
            if " reserved " in want or " bytes hole flags 1 " in want:
                if offset == 32:
                    alternate = put(want, "words", 1)
                    if got == alternate:
                        self.known("VQ_RESERVATION_FLAGS", "op-gf6.7.15", n, got, retail)
                        return got
        return want


def compare(log, expected, experiment):
    import title_guest
    if experiment not in EXPERIMENTS:
        raise ValueError(experiment)
    result = Result()
    if (log.count(title_guest.DONE) != 1 or title_guest.DONE not in log[-2:] or
            not log or log[-1] not in (title_guest.DONE, title_guest.end_line(experiment))):
        result.problems.append("missing, duplicate or misplaced host completion")
    body = [line for line in log if line != title_guest.DONE and not title_guest.DIAGNOSTIC.fullmatch(line)]
    rows = list(enumerate(expected.splitlines(), 1))
    # ENTRY_CHARGE: (b), ctx 8, charge 11-13, refund 8-10. One
    # page-aligned baseline shift, bounded by the missing retail 0xa88000;
    # never mask individual balances, wrappers, deltas, or exhaustion errno.
    entry_line = next((line for line in body if "sysctl vm.budgets.mlock_avail read " in line), None)
    if entry_line:
        try:
            entry = number(entry_line, "value", 10)
            if not ENTRY <= entry <= TOTAL or entry % 0x4000:
                raise ValueError("entry balance outside deviation (b)")
            if entry != ENTRY:
                result.masks.add("ENTRY_CHARGE")
                rows = entry_rows(rows, experiment, entry)
        except ValueError as exc:
            result.problems.append(str(exc))
    if len(body) != len(rows):
        result.problems.append(f"row count {len(body)}, want {len(rows)} (no rows are optional)")
    comparison = Comparison(result)
    for got, (n, want) in zip(body, rows):
        try:
            comparison.row(got, want, n)
        except (ValueError, OverflowError, TypeError) as exc:
            result.problems.append(f"record line {n}: {exc}")
    return result
