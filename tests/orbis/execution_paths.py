"""Private owned interruption paths; selection/materialization is not execution."""
from fault_paths import validate_path


def region_entry(units, host):
    entries = {entry for entry, start, size in units if start <= host < start + size}
    return next(iter(entries)) if len(entries) == 1 else None


def validate_execution(descriptor, hostpc, entrypc, rip, site, width, chain, unit,
                       tier, *, entries, boundaries, rep=False, rcx=0, count=0,
                       units=()):
    if any(not isinstance(v, int) or not 0 <= v < 2**64 for v in
           (descriptor, hostpc, entrypc, rip, site, width, chain, unit)):
        return False
    if chain not in (0, 1) or not rip or rip not in boundaries:
        return False
    kind, family, caller = descriptor & 255, (descriptor >> 8) & 255, descriptor >> 16
    if kind == 0:  # dispatcher/compile boundary supplies no execution identity
        return False
    expected = region_entry(units, hostpc)
    if hostpc and expected not in entries:
        return False
    if not hostpc and unit:
        return False
    if unit and unit not in entries:
        return False
    if kind == 3 and entrypc != expected:
        return False
    # Interruption sites describe the executed function entry, not necessarily
    # the architectural resume RIP. Validate the descriptor separately.
    if not validate_path(descriptor, hostpc, entrypc, rip, 0, 0,
                         'block' if tier == 'chain' or (tier == 'helper' and not rep) else tier,
                         'rep-progress' if rep else None, expected_entry=expected):
        return False
    if bool(site) != bool(width) or width > 64 or (site and (site not in entries or kind == 4)):
        return False
    if kind == 4 and (not rep or family != 3 or not 0 < rcx < count or chain):
        return False
    if rep and kind != 4:
        return False  # a completed REP or surrounding block does not prove a partial copy
    if not rep and kind == 4:
        return False  # x87 has returned; only its following compiled boundary counts
    return tier != 'chain' or chain == 1
