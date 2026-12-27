# AGENTS.md — KaiCad Agent Guide

This file tells coding agents how to work in this repository. Read it before
changing code or plans.

## Start here

1. Read [KICAD_PORTING_ROADMAP.md](KICAD_PORTING_ROADMAP.md). It is the
   authoritative product and porting plan.
2. Read [KICAD_SOURCE_AUDIT.md](KICAD_SOURCE_AUDIT.md) for the gap inventory.
3. Use [ARCHITECTURE.md](ARCHITECTURE.md), [DEVELOPMENT.md](DEVELOPMENT.md) and
   [CONTRIBUTING.md](CONTRIBUTING.md) for engineering rules and commands.
4. Check the actual code before trusting old status prose. Some guides are
   stale. For example, some say the build is schematic-only while the code has
   a board editor.

## Project direction

- **Goal:** full KiCad 10 workflow and file parity in Rust. Extra KaiCad
  features come only after the KiCad port is complete.
- **Platform:** Linux only for now.
- **Compatibility:** reviewers use KiCad 10. A project saved by KaiCad must
  open in KiCad 10 without repair or silent data loss. Validate with KiCad 10
  tools where possible.
- **No wrapping:** KaiCad must implement its own engines. Do not call, embed or
  wrap KiCad as the editing engine. KiCad source and files are references and
  test inputs only.
- **Target version:** KiCad 10 stable. Do not chase 10.99 development-only
  behavior unless it is needed for file compatibility.

## Out of scope for now

Do not start work on these unless the user explicitly changes scope:

- kAI model calls and AI suggestion generation.
- Collaboration transport, accounts and cloud sync.
- Dynamic plugin loading, plugin execution and PCM downloads.
- Vulkan or other GPU rendering.
- Fabrication and manufacturing outputs.
- Extra features that KiCad does not have.

These are deferred, not deleted. The roadmap keeps them for later parity work.

## Read-only references

These paths are reference inputs only. Never write, rename or delete anything
under them:

- `/home/sneak/KicadProjects/mesh_hand`
- `/home/sneak/KicadProjects/sdr_display`
- `/home/sneak/vscode/kicad`

`mesh_hand` is the user's active project. Read it only when the path exists and
the task needs it. If a path is missing, say so. Do not invent fixture content.

## Engineering rules

- Follow the phase order in [KICAD_PORTING_ROADMAP.md](KICAD_PORTING_ROADMAP.md).
  Do not start a later phase before its prerequisites pass.
- Keep one project document as the source of truth. The schematic, board,
  libraries and settings must stay linked.
- Put engineering logic in headless crates. Keep the GUI as a thin adapter.
- Make edits atomic and undoable. A failed edit must not change the document.
- Keep operations deterministic. Do not add unseeded randomness or unordered
  iteration to geometry, netlisting, routing, DRC or export.
- Do not lose KiCad data. Model what you edit, preserve what you do not model,
  and report warnings.
- Never edit an applied database migration. Add a new numbered migration.
- Use the existing crate boundaries and conventions before adding new
  libraries or modules.
- Keep source changes small and focused. Do not mix unrelated cleanup with a
  behavior change.
- Do not change code for a docs-only or review-only request.

## License and notices

KaiCad is licensed under GPL-3.0-or-later. See `LICENSE`.

KiCad launcher and schematic assets under `crates/gui/assets/` are
CC-BY-SA-4.0. Keep their notices and license files with the assets.

## Checks

Run the smallest checks that cover the change. Use the full workspace checks
when the change touches shared crates or at phase gates:

```bash
python3 scripts/check_markdown_links.py
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs on Ubuntu only. The GUI tests are headless. A real window, display and
native file dialog are not checked by CI.

If `cargo` is not installed, report that. Do not claim a build or test passed
when you could not run it.

## Repository map

- `crates/core` — shared project, schematic, board, symbol and edit types.
- `crates/schematic` — connectivity, netlist, graph and ERC.
- `crates/pcb` — board model, footprints, DRC, routing, zones and constraints.
- `crates/kicad-parser` — KiCad file interchange and preserved source data.
- `crates/gui` — KaiCad Studio launcher and editors. Large files: `app.rs`,
  `schematic.rs`, `editor.rs`.
- `crates/renderer` — software 2D/3D renderer. Vulkan modules are scaffolding.
- `crates/store` — SQLite store. It is not wired into the GUI.
- `crates/kai-cad` — CLI and cross-crate integration tests.
- `crates/ai`, `crates/collab`, `crates/plugin` — deferred areas. Do not
  extend them without explicit scope.

## Status traps

- Old docs may say only the schematic editor is available. The code opens board
  rows in the PCB editor. Verify the current behavior before repeating claims.
- The documented test count is stale. Count or run tests before quoting it.
- External fixture paths in docs may not exist in every environment. Check
  before relying on them.
- The roadmap starts with Phase 0: fix the baseline and stale status claims
  before adding new editor features.
