"""Current XI version for host build contracts and trace validators."""
from pathlib import Path
import re

# Read the production ABI rather than keeping another host-side version literal.
_HEADER = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce/sce_xi.h"
XI_VERSION = int(re.search(r"^#define\s+XI_VERSION\s+(\d+)\s*$",
                           _HEADER.read_text(), re.M)[1])
