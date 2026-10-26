---
layout: bead.njk
permalink: "beads/op-5ry-54.html"
id: "op-5ry.54"
title: "Experiment host application on PS4 (PKG with GPU access) with orbis-porting-kit"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Session 2026-10-19 (docs/research/console-2026-10-19.md): GoldHEN runs payloads in a system process (ScePartyDaemon/SceSpZeroConf) with raised privileges and without access to /dev/gc, so S01 (gc_probe, gc_submit) and part of S03 (equeue_gpu) give no result, and answers about privileges do not concern an ordinary game. Build the application (PKG) with the owner's orbis-porting-kit tools (~/src/orbis-ports/orbis-porting-kit: scripts/orbis-new.sh, scripts/ps4/make-pkg.sh, deploy.sh via FTP 2121 to /data/pkg, logs.sh). It runs the experiments from tests/experiments as an ordinary game process and writes the result to klog in the same format (run.begin/sce.*/run.end), so that the ps4-abi record or the klog capture works unchanged. Project questions: how to compile the experiments in (ps4abi runtime vs the OpenOrbis SDK); choosing an experiment without rebuilding (configuration file via --also); where the application source lives (OpenProspero repository tests/experiments/host? justification per ADR-010); PKG installation by the owner. Rules: never probe console ports (nc, telnet, curl); transfer only with the kit's tools.
