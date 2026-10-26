---
layout: bead.njk
permalink: "beads/op-57b.html"
id: "op-57b"
title: "tests/orbis: kernel messages on the console interleave with guest output"
status: "Closed"
type: "Bug"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

In gate 20261020-031924 (branch m3/sysctl-sony) four dynlib hardening tests and the M2 fake SELF got FAIL, although the guest printed all 'ok' lines: kernel messages (syslog on the serial console, e.g. 'sce: pid … refused ELF') landed in the middle of a guest line, and the runner in tests/orbis/run.py did not match the pattern. Earlier runs of the same tests passed. To do: a robust read (e.g. guest output to a file and reading the file, or silencing kern.* on the console during the tests, or matching with the interjected text removed). Evidence: obj/check/20261020-031924/orbis/console.log lines 4432-4442.
