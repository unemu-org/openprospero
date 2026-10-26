---
layout: bead.njk
permalink: "beads/op-5ry-16.html"
id: "op-5ry.16"
title: "S12: PS5 7.00 module format"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

What does the full format of PS5 7.00 modules and executables look like (segments, dynamic tables,
relocations, TLS, procparam), and what must the Prospero loader handle from it?

## Why it blocks

The Prospero loader is a separate path in `imgact_sce` (chapter 14). Without the full format there is no input for M4.0.

## Foundations

F2

## What we know

- No `PT_SCE_DYNLIBDATA`; DT tags 0x61000041–0x61000049 (orbatlas `atlas-shared/src/sce.rs`).
- `e_shoff` past the end of the file and tightly packed `PT_LOAD` (unemups4 TASK-233).
- Import by NID in PS5 titles is blocked in unemups4 (TASK-237).
- orbatlas loads PS5 through `LoadSpec::default()` (`atlas-image/src/sce.rs`).
- ps4-abi decision-29 §6b lists the PS5 unknowns: NID hash, procparam layout.

## Hypothesis

PS5 dynamic tables sit in a regular `PT_DYNAMIC`, and the NID hash is the same as on PS4.

## Method

1. Go through 521 `.sprx` from the 7.00 dump with the orbatlas tool and compile segments, tags and relocations.
2. Compute the NIDs of names from `data/ps5_names.txt` (unemups4) and compare with the imports.
3. Decode the procparam of `eboot.bin` from one title in the store.

## Time box

4 days.

## Result

PS5 format specification in `docs/research/` and differences from PS4.

## Done when

The orbatlas loader and the format description explain every segment and tag in the 7.00 dump.

## If the hypothesis fails

Scope: medium. The PS5 format needs a separate loader. Then `imgact_prospero` is built next to `imgact_sce`. Chapter 14 changes.

## Feeds

Chapter 04, chapter 14, M4.0.
