---
layout: bead.njk
permalink: "beads/op-5ry-55.html"
id: "op-5ry.55"
title: "Host application for experiments: implementation (tests/experiments/host)"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

According to docs/research/s54-experiment-host.md. Decisions: TITLE_ID TMPS10054, CONTENT_LABEL OPEXPHOST0000000 (owner, 2026-10-19); every line also goes to /data/opexp.log (logs.sh); results as <name>.app.expected next to the GoldHEN results; code in tests/experiments/host/ goes to main after review (test infrastructure), with a row in the code-quality table in docs/architecture/README.md at merge. Send nothing to the console; installation commands are prepared and run by the coordinator together with the owner. Never probe the console ports.
