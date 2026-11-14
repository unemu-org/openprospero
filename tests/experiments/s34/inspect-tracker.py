#!/usr/bin/env python3
"""Read S34 metadata only (never guest RAM). Run outside the timed window."""
import json, struct, sys
from pathlib import Path
p = Path(sys.argv[1])
with p.open('rb') as f:
    h = struct.unpack('<11Q', f.read(88))
    if h[0] != 0x533334545241434c or p.stat().st_size != 4096 + 3 * 524288:
        raise SystemExit('S34 ABI/size mismatch')
    f.seek(4096)
    counts = [sum(x.bit_count() for x in f.read(524288)) for _ in range(3)]
print(json.dumps(dict(granule=h[1], capacity=h[2], status=h[3], harvests=h[4],
    harvest_us=h[5], last_dirty_granules=h[6], cumulative_faults=h[7],
    rearmed_granules=h[8], vcpu_barrier=h[9], subscription_words=h[10],
    subscribed_granules=counts[0], result_granules=counts[1], live_dirty_granules=counts[2])))
