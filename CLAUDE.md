# Project Instructions for AI Agents

This file provides instructions and context for AI coding agents working on this project.

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:1105d646 -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/core-concepts/sync-concepts.md for details and anti-patterns.

## Agent Context Profiles

The managed Beads block is task-tracking guidance, not permission to override repository, user, or orchestrator instructions.

- **Conservative (default)**: Use `bd` for task tracking. Do not run git commits, git pushes, or Dolt remote sync unless explicitly asked. At handoff, report changed files, validation, and suggested next commands.
- **Minimal**: Keep tool instruction files as pointers to `bd prime`; use the same conservative git policy unless active instructions say otherwise.
- **Team-maintainer**: Only when the repository explicitly opts in, agents may close beads, run quality gates, commit, and push as part of session close. A current "do not commit" or "do not push" instruction still wins.

## Session Completion

This protocol applies when ending a Beads implementation workflow. It is subordinate to explicit user, repository, and orchestrator instructions.

1. **File issues for remaining work** - Create beads for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **Handle git/sync by active profile**:
   ```bash
   # Conservative/minimal/default: report status and proposed commands; wait for approval.
   git status

   # Team-maintainer opt-in only, unless current instructions forbid it:
   git pull --rebase
   git push
   git status
   ```
5. **Hand off** - Summarize changes, validation, issue status, and any blocked sync/commit/push step

**Critical rules:**
- Explicit user or orchestrator instructions override this Beads block.
- Do not commit or push without clear authority from the active profile or the current user request.
- If a required sync or push is blocked, stop and report the exact command and error.
<!-- END BEADS INTEGRATION -->


## Build & Test

`tools/check.sh all` builds the kernel and the VM image and runs the gate (chapters 12 and 13).

## Architecture Overview

OpenProspero is a FreeBSD stable/15 kernel fork with Orbis (PS4 11.00) and Prospero (PS5 7.00)
syscall personalities that run original, unmodified Sony userspace. Read
`docs/architecture/README.md` first. Architecture decisions are ADR-000 to ADR-015 in `docs/adr/`;
a change needs a new ADR or a dated amendment there. The milestones and roadmap are in the
maintainer's private planning document "OpenProspero — technical plan v3"; the work itself is
tracked by the target epics in beads (below).

Guiding rule (ADR-010): as few moving parts as possible. Use a mechanism FreeBSD already has before
writing a new one. Any new process, protocol, format or build needs a justification in a chapter or
an ADR.

## Conventions & Patterns

### What lives where

- **Work** (spikes, foundations, milestone tasks, open questions) lives in beads.
- **Knowledge** (how the system is built, decisions, risk map) lives in `docs/architecture/` and in
  ADRs. Never copy chapter or ADR content into a bead; link to it instead.
- Facts about Sony's ABI come from orbdata (OrbAtlas) and are referenced, never retyped
  (chapter 11).

### Beads memories

`bd remember` is only for facts that concern every contributor and are not already in
`docs/architecture/`, an ADR or this file: tooling gotchas, repository conventions, traps found
during work. Personal setup (local paths, machines, consoles, credentials) and personal preferences
never go there. Before adding one, check `bd memories <keyword>` and update instead of duplicating.

### Beads layout

- Spikes have type `spike` and label `spike`; titles start with the spike key, e.g. `S04: …`.
  They live under the target epic they serve. The old spike epic `op-5ry` (`S01`–`S23`, foundations
  `F1`–`F4`) is closed.
- Work is organised by **target epics** that end in a demo (owner decision 2026-10-21): `op-4h1` T1
  host app starts like a title (no services), `op-mol` T2 original Sony services boot, `op-hdt` T3
  title talks to the services, `op-gjz` T4 game loop without graphics, `op-xe1` T5 graphics (M5;
  the GPU runtime port sub-epic `op-3yj` was dissolved into it on 2026-11-04), `op-q8o` T6 commercial game to the title
  screen, `op-3p0` T7 Prospero, `op-1y2` T8 Celeste playable (host input, interactive frame rate,
  audio; owner decision 2026-11-04, starts with spike S33). Each target is blocked by the previous one (T7 by T1), except that T5 runs in parallel
  with T3/T4 (owner decision 2026-10-26); its description says when it is done. T2 closed
  2026-10-26, T3 on 2026-11-02 (its open children moved to T4, T5, T6 and `op-c1b`), T4 on 2026-11-02 (its open
  children moved to T6 and `op-c1b`), T6 on 2026-11-04 when Celeste rendered its title screen (its open
  children moved to T5 and `op-c1b`). A new task goes under the target it brings closer.
- Hardware track: `op-49p` H1 OpenProspero on the BC-250 board (bare metal, CI; until then the Legion with
  Proxmox/KVM is a bridge test host), `op-8ii` H2 the BC-250's GPU role. Cross-cutting: `op-ddb` upstream submissions,
  `op-c1b` quality, hardening and accepted gaps (jail escapes are P4 there). None of these gate a
  target.
- The old milestone epics `op-bmr` (M0), `op-5xv` (M1), `op-s98` (M2) and `op-gf6` (M3) are closed;
  task ids keep their old prefixes.
- A spike's or foundation's description holds the full content: question, foundations, what is
  known, hypothesis, method, time box, result, done-when, what happens if the hypothesis fails,
  what it feeds.

### Spike code stays on its branch

Since S02, spike code is not merged into `main`. A spike merges only its research note
(`docs/research/`), the architecture/ADR change and its console experiments (`tests/experiments/`).
The prototype stays on `spike/<key>` as reference material; the implementation is a separate
milestone task written as target code with review. Prototypes merged before S02 stay and are hardened
(see the code-quality table in `docs/architecture/README.md`). One exception: the S32 arm64
prototype (XI, `runtime/orbis-xlate`) was merged into `main` on 2026-11-16 by owner decision and is
hardened in place under M4 (ADR-018 amendment 2026-11-16).

### Spike workflow

1. Pick work with `bd ready`; claim it with `bd update <id> --claim`.
2. Record findings as notes: `bd update <id> --append-notes "…"`.
3. **Closing a spike requires a document change first.** Update the architecture chapter or the
   ADR the spike feeds, then close with a reason that names the change:
   `bd close <id> --reason "Hypothesis held; updated docs/architecture/04-loader-dynlib.md"`.
4. **Hypothesis failed:** create the plan B work as a new bead with
   `--deps discovered-from:<spike id>`, update the risk map in
   `docs/architecture/15-risks.md`, then close the spike with a reason that says the hypothesis
   failed and names the plan B bead.
5. A new unknown found during work becomes a new spike under the target epic it serves, with
   `--deps discovered-from:<id>` and a row in the risk map.
6. When a spike runs past its time box, write down what is known and ask the owner whether to
   extend it, take plan B, or accept the risk in an ADR.

### Code quality states

Every directory is either target code, a spike prototype, or slated for removal; the table is in
`docs/architecture/README.md` ("Code quality in the repository"). Spike prototypes that stay are hardened
in place, not rewritten: a line-by-line review with a findings log in `docs/research/`, the same
procedure as for code ported from unemups4. Prototype code never counts towards a milestone's
Definition of Done until it has passed that review. When you change a directory's state, update the
table in the same commit.

### Code ported from unemups4

unemups4 was written with an older model and is not treated as reviewed code (ADR-008). Port it
into `graphics/` piece by piece under BSD. Every ported piece gets a code review before it merges:
correctness, the S11 refactor rules in chapter 09 (MAP-table address translation, faithful fence
labels, no per-game policies, headless rendering) and tests that come with it. Never depend on the
unemups4 checkout from a merged build; `graphics/third_party/` links are for spikes only.

### Git

- Work happens on task branches (`spike/<key>`, `port/<piece>`) in their own worktrees; commit
  there freely. Only the supervisor moves `main`, by a squash merge after review (`git merge
  --squash`, one commit per task with a message that describes the whole change). The upstream is
  the owner's private Forgejo (remote `origin`, owner decision 2026-10-26); the supervisor pushes
  `main` there after merges and the beads data with `bd dolt push` (`refs/dolt/data` on the same
  remote). The public mirror is GitHub (remote `github`, `unemu-org/openprospero`, published
  2026-11-23): after pushing `main` to `origin`, the supervisor pushes `main` there too, and only
  `main`: no task branches and no `refs/dolt/data`. `.git/embargo-check` blocks material under a
  security embargo everywhere except the allowed `origin`. Never push or merge from a task branch
  yourself.
- Merge threshold and review debt (owner decision 2026-11-12). Review findings have one of two
  severities:
  - **P1**: wrong results, a hang, a crash, data loss, a leak of memory or device authority, or a
    regression on a common path. Every P1 blocks the merge, and so does a measured frame-rate
    regression.
  - **P2**: a rare race or an edge case with bounded impact. A change may merge with open P2s
    when the full gate passes.

  An open P2 is review debt and is handled as follows:
  - At the merge, the supervisor files each open P2 as a bead with label `review-debt`, priority
    P1, and a `discovered-from` link to the merged task.
  - The debt round starts right after the merge, in its own worktree and in parallel with other
    work.
  - At most one debt batch per area may be open, for example the guest GC/DCE kernel or the
    backend draw path. A merge that touches an area with open debt waits until that debt is
    closed.
  - Debt that only waits for a reproduction does not block merges (owner decision 2026-11-12).
    This is an intermittent failure with no known fix to write, kept open with diagnostics
    armed for the next occurrence. Its bead notes say so.
- Everything in the repository is English: code, comments, identifiers, commit messages,
  documentation, file names and beads text (owner decision 2026-10-21), whatever language the user
  speaks to the agent.
