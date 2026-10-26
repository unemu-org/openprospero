---
layout: bead.njk
permalink: "beads/op-5ry-58.html"
id: "op-5ry.58"
title: "Console experiment s22_ipmi: ABI 622 and SceLncService response 0x30013"
status: "Closed"
type: "Task"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Plan in docs/research/s22-ipmi.md §8: host TMPS10054, /data/opexp.cfg=s22_ipmi; a SceLncService client, connect, read of GetAppStatus 0x30013 (12 B), and our own echo endpoint with controlled buffers and errors. Read only, with no methods that change the state of the services. Requires the owner to switch on the PS4; ports only through deploy.sh/ps4-abi record.
