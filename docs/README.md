# KaiCad Documentation

This index separates current contributor references from product planning and
historical milestone records. KaiCad is pre-alpha; implementation claims and
known limitations are documented explicitly in each guide.

## Start here

- [Repository README](../README.md) — project status, features, quick-start
  commands, workspace layout and roadmap summary.
- [Development guide](DEVELOPMENT.md) — prerequisites, build/test/lint commands,
  Studio controls, examples, benchmarks, CI and troubleshooting.
- [Contributing guide](CONTRIBUTING.md) — engineering constraints, branch and
  commit conventions, test locations and review requirements.
- [Architecture](ARCHITECTURE.md) — package graph, application layers, module
  ownership, data flow, validation and compatibility boundaries.

## Product and delivery

- [Product requirements](PRD.md) — product vision, users, scope and long-term
  requirements.
- [Implementation plan](PLAN.md) — 16-week foundation roadmap and technical
  approach.
- [Task list](TODO.md) — completed increments, upcoming work and housekeeping.
- [KiCad parity program](KICAD_PARITY.md) — long-range workflow/file
  compatibility milestones, supported interchange subsets and exit criteria.
- [Schematic editor comparison](SCHEMATIC_EDITOR_COMPARISON.md) — current
  schematic editor capabilities, gaps against KiCad 10 and recommended priorities.
- [PCB editor comparison](PCB_EDITOR_COMPARISON.md) — current PCB editor
  capabilities, gaps against KiCad 10 and recommended priorities.
- [Editor parity implementation plan](EDITOR_PARITY_PLAN.md) — proposed
  vertical-slice sequence, dependencies and acceptance gates for closing the
  schematic/PCB editing and project-workflow gaps.
- [Schematic editor porting roadmap](SCHEMATIC_EDITOR_ROADMAP.md) — schematic-only
  porting sequence, milestones, fixture validation targets and acceptance gates.
- [Next agent prompt](NEXT_AGENT_PROMPT.md) — the active Week 16 foundation
  release-readiness brief.

## Historical milestone records

These documents preserve the state and verification evidence for their original
milestones. Paths in their historical task descriptions may refer to the
original flat package layout; current packages live under `crates/`.

- [Phase 1 tasks](PHASE1_TASKS.md) — Weeks 1–4 requirements and status, with
  later milestone notes.
- [Week 1 tasks](WEEK1_TASKS.md) — original scaffolding checklist and retained
  verification evidence.

## Repository organization

```text
KaiCad/
├── Cargo.toml               # virtual workspace; discovers crates/*
├── Cargo.lock               # committed reproducible dependency lockfile
├── crates/                  # all eleven Cargo packages
│   ├── ai/                  # deterministic kAI suggestion handling
│   ├── collab/              # local collaboration primitives
│   ├── core/                # shared engineering data model
│   ├── gui/                 # KaiCad Studio library and desktop binary
│   ├── kai-cad/             # CLI and cross-package integration tests
│   ├── kicad-parser/        # KiCad interchange and compatibility fixtures
│   ├── pcb/                 # board model, DRC and routing
│   ├── plugin/              # plugin metadata, validation and discovery
│   ├── renderer/            # deterministic software renderer
│   ├── schematic/           # netlists, connectivity graphs and ERC
│   └── store/               # SQLite persistence and migrations
├── docs/                    # this index, guides, plans and requirements
├── scripts/                 # repository maintenance and CI checks
├── .github/workflows/       # continuous integration
└── README.md                # public entry point
```

Moving packages into `crates/` does not rename them. Continue to use commands
such as `cargo test -p core` and `cargo run -p kai-cad`; run Cargo commands from
the repository root unless a guide explicitly says otherwise.
