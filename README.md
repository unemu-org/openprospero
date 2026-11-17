# OpenProspero

> **LLM-powered project.** Most of the code, tests and documentation in OpenProspero are written
> by LLM coding agents (Anthropic's Claude, OpenAI's Codex), working under the maintainer's
> direction and review. Every change goes through the same architecture rules and test gate, but
> read the code as you would any third-party code before you rely on it.

OpenProspero is an experimental PlayStation 4 emulator built as an operating system. It is a fork
of the FreeBSD stable/15 kernel with an extra syscall personality, Orbis (PS4 firmware 11.00). The
kernel runs original, unmodified Sony userspace in a virtual machine, from the system services and
the shell to games. The PS4 kernel is itself derived from FreeBSD, so we answer Sony's
syscalls in the kernel instead of reimplementing libraries in an emulator. A GPU runtime outside
the kernel translates the guest's PM4 command streams and GCN shaders to Vulkan.

A second personality for the PS5 (Prospero, firmware 7.00) gives the project its name. It is
planned and not started.

## Status

This is a research project and is not usable for playing games. Be aware of the following:

- **What runs.** The original SysCore, ShellCore, system services and ShellUI boot in the VM. Celeste
  (our first reference title) reaches and renders its title screen.
- **It is slow.** On the Mac the main path runs an arm64 kernel under Hypervisor.framework and
  translates x86-64 Sony userspace in-process with x86jit
  ([ADR-018](docs/adr/ADR-018-arm64-translated-userspace.md)). It renders Celeste's title screen
  at about 18–20 fps. The goal is 60 fps. This code is still a prototype that is being reviewed and
  hardened. The older amd64 path under QEMU TCG works too, but the emulated guest CPU makes it
  much slower.
- **Many things are missing.** Missing pieces are tracked as open questions and known gaps in
  [docs/architecture/15-risks.md](docs/architecture/15-risks.md) and in the research notes.

## What is not in this repository

- **No Sony code or data.** The repository has no Sony binaries, keys, firmware or games, and it
  decrypts nothing. Firmware modules and games come only from dumps of your own console
  ([ADR-000](docs/adr/ADR-000-sony-binary-provenance.md)). A retail (encrypted) SELF is rejected.
- **Companion repositories that are not public yet:**
  - orbdata, the measured facts about Sony's ABI; the contract check (`tools/contracts`) reads it;
  - orbsdk, whose ABI header the contract check also reads.

  The x86-64 translator that the arm64 path embeds is
  [x86jit](https://github.com/unemu-org/x86jit), a separate public repository.
- **The FreeBSD and QEMU source trees.** They are fetched at the commits pinned in `tools/pins`.
  Our changes to them are the patches in `tools/build/patches` and `tools/qemu`, with their reasons
  in [ADR-011](docs/adr/ADR-011-hooks-and-patches.md) and
  [ADR-020](docs/adr/ADR-020-guest-write-tracking-qemu.md).

So for now the code is published to be read, not built. Running the system also needs PS4 11.00
firmware modules dumped from your own console. The build and test setup is described in
[docs/architecture/13-environments-build.md](docs/architecture/13-environments-build.md), and
`tools/check.sh all` is the full gate.

## Clean room

Kernel behaviour is reproduced only by observing it from outside: read-only syscall probes on a
console we own, and the userspace modules that call the kernel. The project never dumps, reads or
disassembles a retail Sony kernel ([ADR-000](docs/adr/ADR-000-sony-binary-provenance.md),
amendment 2026-10-23). Console experiments are in `tests/experiments/`, and what each one
established is in `docs/research/`.

## Repository layout

| Path | Contents |
|---|---|
| `kernel/` | The Orbis personality (`sys/compat/orbis`, `sys/compat/sce`) and the kernel configurations |
| `graphics/` | The GPU runtime: PM4, tiling, draw state, GCN to SPIR-V, the Vulkan backend |
| `contracts/` | Implementation status of each Sony ABI contract, checked against orbdata |
| `runtime/` | The translator embedder for the arm64 path (`orbis-xlate`), policies (for example registry initial values) and our own replacement libraries (libSceNpTrophy) |
| `config/` | devfs rules and the layout of the Sony file tree in the image |
| `tests/` | The guest test images, host tests and console experiments |
| `tools/` | Build, image, QEMU and check scripts; source pins and patches |
| `docs/` | Architecture chapters, ADRs and research notes |

## Documentation

- [docs/architecture/README.md](docs/architecture/README.md) gives the system's target shape and
  links every chapter, from the kernel and the personality to graphics, tests and risks.
- [docs/adr/](docs/adr/README.md) holds the architecture decisions. A change in direction needs a
  new ADR or a dated amendment.
- [docs/research/](docs/research/) holds the research notes. Their claims are labelled MEASURED, READ
  or ASSUMED.

## Contributing

OpenProspero is developed by the maintainer working with LLM coding agents; their working rules
are in [CLAUDE.md](CLAUDE.md) and [AGENTS.md](AGENTS.md). Pull requests are disabled while the
project matures. Issues are welcome: bug reports, questions and corrections to a cited source.
Planned work is tracked with [beads](https://github.com/gastownhall/beads); its database is not
published.

## Legal

OpenProspero is not affiliated with, endorsed by or sponsored by Sony Interactive Entertainment.
"PlayStation", "PS4" and "PS5" are trademarks of Sony Interactive Entertainment Inc. Use the
emulator only with firmware and games you have dumped from hardware you own.

## License

The project's own code is under the [BSD 2-Clause License](LICENSE). Some files keep the licence
of the work they derive from, stated in their `SPDX-License-Identifier` header:

- code adapted from FreeBSD is under BSD-2-Clause, BSD-3-Clause or BSD-4-Clause;
- tables and tests derived from Mesa are under MIT.

`graphics/tools/link-unemups4.sh` can link a local checkout of the GPL-3.0 unemups4 for one
replay tool. That checkout is not part of the repository or of any build that ships.
