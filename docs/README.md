# KaiCad Documentation

This index separates current contributor references from product planning and
historical milestone records. KaiCad is pre-alpha; implementation claims and
known limitations are documented explicitly in each guide.

## Start here

- [Agent guide](AGENTS.md) — scope, rules, read-only reference paths and checks
  for coding agents.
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
- [KiCad 10 porting roadmap](KICAD_PORTING_ROADMAP.md) — authoritative plan
  for full KiCad 10 parity in Rust, Linux first, with extra features deferred.
- [Task list and plans](TODO.md) — completed increments, upcoming work,
  housekeeping, the 16-week foundation implementation plan, the long-range
  KiCad parity program, the Week 16 release brief and the historical Phase 1
  and Week 1 milestone records (paths in those historical records may refer to
  the original flat package layout; current packages live under `crates/`).
- [Schematic editor comparison](SCHEMATIC_EDITOR_COMPARISON.md) — current
  schematic editor capabilities, gaps against KiCad 10 and recommended priorities.
- [PCB editor comparison](PCB_EDITOR_COMPARISON.md) — current PCB editor
  capabilities, gaps against KiCad 10 and recommended priorities.
- [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md) — source-level inventory
  of unported KiCad applications, editors, engines, formats, automation and
  shared infrastructure against the local KiCad checkout.
- [Editor parity implementation plan](EDITOR_PARITY_PLAN.md) — proposed
  vertical-slice sequence, dependencies and acceptance gates for closing the
  schematic/PCB editing and project-workflow gaps.
- [Schematic editor porting roadmap](SCHEMATIC_EDITOR_ROADMAP.md) — schematic-only
  porting sequence, milestones, fixture validation targets and acceptance gates.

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
