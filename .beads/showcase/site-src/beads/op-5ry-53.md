---
layout: bead.njk
permalink: "beads/op-5ry-53.html"
id: "op-5ry.53"
title: "S21: Metal compiler (AGX) under high register pressure and host floating-point behavior"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Question: do recompiler modules with many live registers get through pipeline creation on MoltenVK/M5 (Apple AGX), and how do we emulate the GCN floating-point modes the host does not have?

What is known (MEASURED in port 8a, docs/research/port-gcn-spirv-8a.md):
- A compute module that loads 368 values at start and keeps them live to the end (all SGPR and VGPR through Private) ends with VK_ERROR_INITIALIZATION_FAILED: Metal 'Internal compiler error' (AGXMetalG17X code 3); removing a dozen stores or any small change to the data flow gets around it. It depends on pressure, not on the opcode.
- FMul/FAdd on the host flush f32 denormals (inputs and results) and canonicalize NaN (0x7fc00000), also with MVK_CONFIG_FAST_MATH_ENABLED=0; vulkaninfo: shaderDenormPreserveFloat32 = false, shaderSignedZeroInfNanPreserveFloat32 = true.

Hypothesis: (1) real shaders (dozens of VGPRs live) will hit the same error; a workaround on the emission side (shorter value lifetimes, arrays instead of variables, splitting into functions) can be chosen by measurement. (2) GNM sets FLOAT_MODE with f32 flushing (Q-mode-default), so the host flush agrees with the hardware in the typical case; the 'allow denorm' mode and NaN bits need software emulation or a named error (port 8b).

Method: generator of synthetic modules with a growing number of live registers and the shape of the recompiler's output; MSL dump (MVK_CONFIG_DEBUG=1) and compilation via MTLDevice.makeLibrary; threshold and emission variants. For float: a MODE dump from a game (Q-mode-default).

Time box: 1 day. Feeds: chapter 09 (Shaders), port 8b (VALU), risk map.
