---
layout: bead.njk
permalink: "beads/op-gf6-31.html"
id: "op-gf6.31"
title: "Gate check: host app eboot.bin runs hello601 in the VM (op-s98.17 demo as a test)"
status: "In progress"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "1m ago"
---

Run 16 (docs/research/s98-17-eboot-blockers.md section 21) reached the demo with a scratchpad driver outside the repository. Turn it into a runner check: build the host app from tests/experiments/host, stage /app0 (eboot.bin, sce_module from the OpenOrbis toolchain), /system/common/lib and /system/priv/lib from a firmware path given by the environment (never in the repo, ADR-000), boot, run it in the jail, compare /data/opexp.log with tests/experiments/hello601.app.expected (ignoring resolver diagnostics), and report SKIP with a clear reason when the firmware path is absent. Keep the ENOSYS/failure trace as an artifact for the next blockers.
