"""Owned x86jit Interrupted evidence; no timing or profile-derived proof."""


def valid(deferred, kinds, count):
    return (deferred in (0, 1) and 0 <= kinds <= 31 and 0 <= count < 2**48
            and ((kinds == count == 0) if deferred == 0 else (kinds != 0 and count >= bin(kinds).count('1'))))


def compile_deferred(deferred, kinds, count):
    return valid(deferred, kinds, count) and deferred == 1 and bool(kinds & 2)
