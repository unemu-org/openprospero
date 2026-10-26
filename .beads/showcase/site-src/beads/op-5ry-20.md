---
layout: bead.njk
permalink: "beads/op-5ry-20.html"
id: "op-5ry.20"
title: "S16: authinfo in dumps"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Can the SELF metadata (authinfo: authid, capabilities, attributes) be preserved in the dumps of PS4 11.00 and PS5 7.00 modules, and which Sony processes behave differently depending on it?

## Why it blocks

Permission policies (chapter 08, M4.6) are supposed to come from authinfo. The current store keeps only decrypted ELFs; the word "authinfo" does not appear in any repository.

## Foundations

none

## What we already know

- Store: `~/ps4-abi-store/ps4/firmware/11.00` (413 `.sprx`), `ps5/firmware/7.00` (521 `.sprx`, 12 `.self`). The 12 `.self` files in the PS5 dump may contain SELF headers.
- Decrypting SELF is not part of the project (ADR-000).

## Hypothesis

SELF headers with authinfo can be read from the original files on the console without decrypting the content, and saved next to the ELFs in the store.

## Method

1. Check the 12 `.self` files from the 7.00 dump for headers.
2. Establish whether the dumping tool can save a SELF header next to the ELF.
3. Statically: where libkernel and services query their own authid or capabilities.

## Time box

2 days.

## Result

A storage format for authinfo in the store, or a decision that policies rely on explicit assumptions.

## Done when

It is known whether authinfo will be available.

## If the hypothesis fails

Scope: small. authinfo is unavailable. Permission policies rely on explicitly recorded assumptions. Architecture unchanged.

## Feeds

Chapter 08, ADR-000, M4.6.
