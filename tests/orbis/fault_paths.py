"""Validate private scalar evidence copied from x86jit FaultMetadata::path()."""

def validate_path(descriptor, host, entry, rip, site, width, tier, cell=None, *, expected_entry=None):
    if any(not isinstance(v, int) or not 0 <= v < 2**64
           for v in (descriptor, host, entry, rip, site, width)) or width > 64:
        return False
    kind, family, caller = descriptor & 255, (descriptor >> 8) & 255, descriptor >> 16
    if kind not in (1, 2, 3, 4, 5) or not rip:
        return False
    if kind != 4 and (family or caller):
        return False
    if kind == 4 and (family not in range(1, 6) or caller not in (1, 2, 3)):
        return False
    compiled = kind in (2, 3) or (kind == 4 and caller in (2, 3))
    region = kind == 3 or (kind == 4 and caller == 3)
    if bool(host) != compiled or (region and (not entry or entry != expected_entry)) or (not region and kind != 5 and entry):
        return False
    if bool(site) != bool(width) or (site and (site != rip or not compiled or kind == 4)):
        return False
    if cell == 'checked-null' and (kind not in (1, 2, 3) or site or width):
        return False
    if cell in ('x87-helper', 'rep-progress'):
        if kind != 4 or family != (1 if cell == 'x87-helper' else 3):
            return False
    elif cell == 'fetch-straddle':
        # Approval/lifting precedes backend selection in every profile.
        # This cell proves precise fetch refusal, not compiled execution.
        return (kind == 5 and not host and not site and rip & 4095 == 4095 and
                entry == (rip & ~4095) + 4096 and
                tier in ('interpreter', 'block', 'region', 'helper', 'compiled-helper', 'lifter-fetch'))
    elif cell is not None and cell != 'checked-null' and compiled and not site:
        return False  # exact authored memory fault requires a transfer site
    if cell is not None and cell not in ('x87-helper', 'rep-progress') and kind == 4:
        return False
    if tier == 'interpreter':
        return kind == 1 or (kind == 4 and caller == 1 and cell in ('x87-helper', 'rep-progress'))
    if tier == 'block':
        return kind == 2 or (kind == 4 and caller == 2)
    if tier == 'region':
        return region
    if tier in ('compiled-helper', 'helper'):
        return kind == 4 and caller == 2
    if tier == 'lifter-fetch':
        return kind == 5
    return False  # a fault does not prove direct-link traversal (chain)
