# KaiCad

[![CI](https://github.com/sneakylizard123-4/KaiCad/actions/workflows/ci.yml/badge.svg)](https://github.com/sneakylizard123-4/KaiCad/actions/workflows/ci.yml)

**KaiCad** is a complete, high-performance, open-source electronic design automation (EDA) application written in Rust.

## Status
- **Architecture:** Decided
- **Implementation:** Phase 2 (PCB core + software renderer), board inspection, the first track-routing editor, the P2 KiCad interoperability milestone, `.kicad_pcb`/`.kicad_sch`/`.kicad_mod`/`.kicad_pro` file interchange and a first schematic selection/field-editing/wire-editing workspace complete (pre-alpha); full KiCad parity remains a multi-phase program
- **Target:** Rust, Linux (primary), Windows, macOS

This repository currently contains the workspace structure, the shared data
model, a SQLite engineering database, engine skeletons, CI configuration,
documentation, examples and a Criterion benchmark. It is **not yet a complete
EDA tool**.

## Features
- Rust port of the KiCad 10.99 Project Manager launcher with original CC-BY-SA-4.0 icons, eight editor/utility entries, New/Open Project workflows, persistent recent projects, a loaded Project Files tree and native OS file dialogs (only Schematic Editor is currently available; board rows report the schematic-only build)
- Native KiCad 10-style Studio GUI with compact toolbars, vector icons, Appearance/Properties docks, board viewing, 2D zoom/pan, layer visibility, named-net creation, navigable DRC and undoable track routing; the schematic editor has the eight KiCad schematic menus, KiCad-style stacked left dock with pane close buttons and saved width (Net Navigator hidden by default, Schematic Hierarchy, Properties, automatic Selection Filter), top variant/lock controls, bottom message panel, KiCad status fields, selectable KiCad schematic grids, Help → List Hotkeys, enabled top-bar actions for Revert, netlist/BOM export, component attributes, interactive delete, ERC marker visibility/navigation/exclusions, annotation increment, hidden pins, Preferences/Schematic Setup, the Bus Alias Definitions editor, the project symbol library manager, update/compare/bulk-link symbol dialogs, the Annotate Schematic dialog and Help links, and Linux/non-mac shortcut defaults; also Search, Symbol Fields Table and ERC window (footprint chooser and schematic color themes; PCB footprint placement remains separate)
- Deterministic software 2D/3D rendering using KiCad's default PCB palette (Vulkan GPU backend planned)
- KiCad `.kicad_sym` symbol import and `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` file interchange through `kai-cad`, including semantic board objects, library tables and recursive project bundles (integrated schematic/board project document not implemented)
- Light-worksheet schematic workspace for `.kicad_sch` with parsed symbol graphics and body/pin hit testing, Select/Wire/Junction/No-Connect/Local/Global/Hierarchical Label tools, continuous wire chains with pin/wire/junction snapping, automatic T junctions, free/90°/45° line modes, Shift grid override, no-connect toggling, UUID-based selection, Shift/Ctrl and rectangle multi-select, Cut/Copy/Paste/Duplicate, pointer connected drag-to-move with grid snap, editable wire start/end points, direct wire vertex drag and whole-segment drag with live preview, Split Wire Here and 45° Dogleg Here context actions, automatic junction normalization, M move and G connected-drag click-to-move, rotate/mirror/delete, atomic Reference/Value/Footprint/custom-field editing, per-field Show checkboxes in Properties, the KiCad-style E Symbol Properties dialog (General/Pin Functions/Embedded Files tabs, fields grid with Show/H/V align, add/reorder/delete custom fields, attributes) with a Footprint-field library book chooser (search, library/pin-count/footprint-filter filtering and preview), schematic color themes (KiCad Default/Classic, installed KiCad themes read-only and editable KaiCad themes), field visibility/style controls, reference annotation, Find select-and-center, find/replace, Symbol Fields Table, zoom-to-selection, parsed Reference/Value placement typography, project `sym-lib-table` plus automatic read-only KiCad default symbol libraries with a lazy chooser index, symbol and power placement with unit/body-style choice, recursive child-sheet editing/navigation with sheet-pin sync, child-sheet properties/rename/delete/sibling reorder and row-targeted child creation, reused child-sheet instances with deterministic per-instance object IDs saved once per file, typed buses/bus entries and sheet line/rectangle/circle/arc/text graphics with round-trip rendering, continuous bus/line tools, two-click rectangle/circle, three-click arc and wire-to-bus entry (`I`/`Z`) tools, selection/move/copy/paste/delete and style/text editing for buses, bus entries and sheet graphics, geometry-derived nets with bus-label member expansion, alias-aware bus definitions, bus-net synthesis and bus-aware ERC, directive labels and rule-area placement/editing, geometry-derived net/component class assignments with project-netclass ERC, Net Navigator highlight, 30 KiCad-keyed ERC rules with 12×12 pin-conflict matrix, driver checks and interactive ERC markers, label renaming and orientation editing, Edit component attributes (exclude from simulation/BOM/board/position files, DNP), interactive delete, undoable annotation increment, File Revert, KiCad E-format netlist and CSV BOM export, ERC marker visibility/navigation/persistent exclusions and rule severities, bus unfolding from the `C` hotkey or bus context menu with member chooser and next-click entry/wire/label placement, Bus Alias Definitions and Bus Syntax Help, Preferences/Schematic Setup display controls and Help links, canvas context menus, KiCad schematic menus and Properties/Search/Schematic Hierarchy/Net Navigator/automatic Selection Filter panes, autosave/backup and per-project display settings with 64-step history (full library editor, directive labels, remaining graphics dialogs and text boxes/tables/rule areas, lasso/pin selection, remaining ERC providers/conflict-matrix editing, output workflows and cross-probing planned)
- Full schematic and PCB design capabilities target (not complete)
- Integrated design-rule and electrical-rule checking
- Advanced PCB routing and engineering analysis
- Built-in AI engineering assistance (kAI)
- Collaborative project workflows
- Extensible plugin and scripting architecture

## Getting Started

### Prerequisites
- Rust toolchain (stable channel, 1.85+; `rust-toolchain.toml` selects it)
- Git
- Vulkan SDK / loader (optional; only the future GPU backend needs it)
- Dependencies for your OS:
  - Ubuntu/Debian: `sudo apt-get install pkg-config libssl-dev libudev-dev libvulkan-dev vulkan-tools`
  - Fedora: `sudo dnf install pkgconf-pkg-config openssl-devel systemd-devel vulkan-loader-devel vulkan-tools`
  - macOS: `brew install pkg-config openssl`

The Studio GUI needs an X11 or Wayland desktop session, an OpenGL-capable
driver, `libxkbcommon` and an XDG desktop portal (or `zenity`) for native file
dialogs at runtime. Windows and macOS use their system file dialogs. The
headless renderer and all tests need no display or Vulkan loader.

See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for the full setup guide.

### Building
```bash
# Clone the repository
git clone https://github.com/sneakylizard123-4/KaiCad.git
cd KaiCad

# Build the workspace
cargo build --workspace

# Run tests (702 tests across the workspace)
cargo test --workspace

# Run the desktop GUI launcher (choose a new/open/demo board or schematic)
cargo run -p gui

# Open a KiCad board or schematic directly, bypassing the launcher
cargo run -p gui -- path/to/board.kicad_pcb
cargo run -p gui -- path/to/schematic.kicad_sch

# Import a supported KiCad PCB into KaiCad's JSON board format
cargo run -p kai-cad -- pcb import path/to/board.kicad_pcb path/to/board.kaicad.json

# Export a KaiCad board as a KiCad PCB
cargo run -p kai-cad -- pcb export path/to/board.kaicad.json path/to/board.kicad_pcb

# Convert a KiCad schematic, footprint or project JSON
cargo run -p kai-cad -- sch import path/to/main.kicad_sch path/to/main.json
cargo run -p kai-cad -- sch export path/to/main.json path/to/main.kicad_sch
cargo run -p kai-cad -- footprint import path/to/part.kicad_mod path/to/part.json
cargo run -p kai-cad -- footprint export path/to/part.json path/to/part.kicad_mod

# Recursively round-trip a project, its child sheets and its board
cargo run -p kai-cad -- project bundle path/to/project.kicad_pro path/to/output-dir

# Run the CLI application (banner + subsystem self-check)
cargo run -p kai-cad

# Print usage or the version without running the self-check
cargo run -p kai-cad -- --help
cargo run -p kai-cad -- --version
```

### Examples and benchmarks
```bash
# Build a Project, serialize it to JSON and deserialize it again
cargo run -p core --example project_roundtrip

# Construct a PCB outline shape and print a summary
cargo run -p pcb --example board_outline

# Create, list, load, update and delete a project in a SQLite database
cargo run -p store --example project_crud

# Parse a KiCad symbol library and print a summary
cargo run -p kicad-parser --example parse_library

# Compile the serialization benchmark without running it
cargo bench -p core --no-run
```

### Development
- Follow the conventional Rust workflow with `cargo check`, `cargo test`, and `cargo fmt`
- All code must pass `cargo clippy --workspace --all-targets -- -D warnings`
- Unit tests live in `src/tests.rs` or inline `#[cfg(test)] mod tests` blocks
- Cross-crate integration tests live in `crates/kai-cad/tests/smoke.rs`; the
  workspace root is a virtual manifest and has no test target of its own
- Benchmarks live in `crates/<crate>/benches/`, examples in
  `crates/<crate>/examples/`; `-p <package>` commands are unchanged by the
  `crates/` directory grouping

## Project Layout

```text
KaiCad/
├── Cargo.toml                  # virtual workspace manifest; members = ["crates/*"]
├── Cargo.lock                  # committed lockfile (workspace binaries are shipped)
├── rust-toolchain.toml         # stable channel + rustfmt/clippy
├── clippy.toml                 # Clippy behaviour (msrv = 1.85)
├── rustfmt.toml                # formatting rules (edition 2024, width 100)
├── .github/workflows/ci.yml    # "Check" and "Coverage" CI jobs
├── scripts/
│   └── check_markdown_links.py # relative-link checker used by CI
├── crates/                     # all workspace packages; package names are unchanged
│   ├── core/                   # shared data model (Project, Symbol, Net, Sheet)
│   │   ├── src/
│   │   ├── examples/project_roundtrip.rs
│   │   └── benches/serialization.rs
│   ├── schematic/              # netlist, connectivity graph, ERC
│   ├── pcb/                    # PcbDesign, footprints, layers, DRC, routing
│   │   ├── src/
│   │   │   ├── board.rs        # zones, fills, keepouts, arcs, graphics
│   │   │   ├── drc.rs          # deterministic design-rule checking
│   │   │   ├── footprint.rs    # pads, shapes and footprint libraries
│   │   │   ├── layer.rs        # layer-stack validation
│   │   │   ├── routing.rs      # A*, push-and-shove, interactive routing
│   │   │   └── lib.rs          # PcbDesign, tracks and vias
│   │   └── examples/board_outline.rs
│   ├── renderer/               # software 2D/3D renderer + Vulkan config skeleton
│   ├── gui/                    # KaiCad Studio desktop shell (eframe)
│   │   └── src/
│   │       ├── app.rs          # StudioState, launcher screens and eframe panels
│   │       ├── demo.rs         # blank two-layer and DRC-clean demo boards
│   │       ├── document.rs     # board/schematic document I/O
│   │       ├── editor.rs       # click-to-route track editor, named nets and undo/redo
│   │       ├── icons.rs        # self-contained vector toolbar/tool-palette icons
│   │       ├── launcher.rs     # session document history + persistent recent projects
│   │       ├── launcher_ui.rs  # ported KiCad Project Manager assets and metadata
│   │       ├── schematic.rs    # schematic selection, placement, field editing and history
│   │       ├── theme.rs        # KiCad 10 dark chrome and exact canvas palettes
│   │       ├── workspace.rs    # grid, units and layer-visibility presentation state
│   │       ├── lib.rs
│   │       └── main.rs         # kai-cad-gui binary
│   ├── ai/                     # kAI subsystem
│   ├── collab/                 # collaboration layer
│   ├── plugin/                 # plugin manifests, registry and discovery
│   ├── store/                  # SQLite engineering database + project CRUD
│   │   ├── src/lib.rs
│   │   ├── migrations/         # immutable, numbered SQL migrations 0001–0006
│   │   └── examples/project_crud.rs
│   ├── kicad-parser/           # KiCad symbol, PCB, schematic, footprint, project I/O
│   │   ├── src/
│   │   │   ├── lib.rs          # `.kicad_sym` parser and shared exports
│   │   │   ├── pcb.rs          # `.kicad_pcb` and `.kicad_mod` I/O with preservation
│   │   │   ├── schematic.rs    # `.kicad_sch` and `.kicad_pro` preservation
│   │   │   ├── project.rs      # recursive bundles and project DRC rules
│   │   │   └── library_table.rs # `sym-lib-table` and `fp-lib-table`
│   │   ├── tests/
│   │   │   ├── compatibility.rs # corpus and hierarchy round trips
│   │   │   └── fixtures/       # KiCad 8/10 board, schematic, footprint, project
│   │   └── examples/parse_library.rs
│   └── kai-cad/                # application binary (kai-cad)
│       ├── src/main.rs
│       └── tests/smoke.rs      # cross-crate integration smoke tests
└── docs/
    ├── README.md               # documentation index and repository map
    ├── ARCHITECTURE.md         # crate graph, layering, data flow, design rules
    ├── DEVELOPMENT.md          # setup, commands, examples, benchmarks, CI
    ├── CONTRIBUTING.md         # branches, commits, review checklist, license
    ├── PRD.md                  # product requirements
    ├── TODO.md                 # tasks, plans, parity program and historical records
    ├── SCHEMATIC_EDITOR_COMPARISON.md # schematic editor gaps vs KiCad 10
    ├── PCB_EDITOR_COMPARISON.md # PCB editor gaps vs KiCad 10
    ├── KICAD_SOURCE_AUDIT.md   # KiCad source-tree coverage audit and unported subsystems
    ├── EDITOR_PARITY_PLAN.md     # editor-parity vertical slices and gates
    └── SCHEMATIC_EDITOR_ROADMAP.md # schematic-only porting sequence
```

The `crates/` grouping changes paths only. Cargo package names and all `-p`
commands remain the same, and relative dependencies between sibling crates still
resolve normally.

## Documentation

Start with the [documentation index](docs/README.md).

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — crate graph, layering, core data model, validation surfaces and design rules
- [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) — prerequisites, toolchain, commands, examples, benchmarks, CI and troubleshooting
- [`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md) — branch/commit conventions, no-warnings policy, tests, review checklist, license headers
- [`docs/PRD.md`](docs/PRD.md) — master product requirements document
- [`docs/TODO.md`](docs/TODO.md) — completed work, upcoming tasks, housekeeping, implementation plan, KiCad parity program, Week 16 brief and historical Phase 1/Week 1 records
- [`docs/KICAD_PORTING_ROADMAP.md`](docs/KICAD_PORTING_ROADMAP.md) — authoritative plan for full KiCad 10 parity in Rust, Linux first, with extra features deferred
- [`docs/SCHEMATIC_EDITOR_COMPARISON.md`](docs/SCHEMATIC_EDITOR_COMPARISON.md) — schematic editor capabilities and missing features versus KiCad 10
- [`docs/PCB_EDITOR_COMPARISON.md`](docs/PCB_EDITOR_COMPARISON.md) — PCB editor capabilities and missing features versus KiCad 10
- [`docs/KICAD_SOURCE_AUDIT.md`](docs/KICAD_SOURCE_AUDIT.md) — source-level audit of KiCad subsystems, tools and infrastructure not yet ported to KaiCad
- [`docs/EDITOR_PARITY_PLAN.md`](docs/EDITOR_PARITY_PLAN.md) — dependency-ordered editor-parity increments and acceptance gates
- [`docs/SCHEMATIC_EDITOR_ROADMAP.md`](docs/SCHEMATIC_EDITOR_ROADMAP.md) — schematic-only porting sequence, milestones and acceptance gates

## Current State

Weeks 1–15, the Phase 2 PCB/renderer scope, the first Studio editing
increment and the P2 KiCad interoperability milestone are complete and verified:
**702 tests pass**, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo fmt --all -- --check` are clean, and the release build succeeds.
Phase 2 added pad rotation, blind/buried vias, deterministic push-and-shove
routing, interactive route previews, and a headless software 2D/3D renderer
with a depth buffer and PPM output. Weeks 13–15 added SQLite-backed plugin
persistence (schema v6), activation state and deterministic capability
filters, plus `kai-cad plugins list|show|enable|disable|discover`. Manifests
never load or execute plugin code.

The post-Phase-2 `gui` crate adds **KaiCad Studio**, a native eframe/egui
shell. No-argument startup presents **KaiCad 0.1**, a Rust port of the KiCad
10.99 Project Manager: left New/Open toolbar, eight original-icon entries, a
Project Files pane populated from loaded `ProjectBundle` trees and File → Open
Recent with persistent project history. New/Open Project and schematic/board
open/save use native OS file dialogs (`rfd`). New Project creates a minimal
`.kicad_pro` plus a root `.kicad_sch` stub, defaulting to a same-named folder;
Open Project loads the project's settings, root/child schematics, board and
library tables. Connected schematic rows open in the schematic editor, board
rows open in the PCB editor, and dirty documents prompt Save/Discard/Cancel
before switching, closing or quitting. Schematic and PCB editors are enabled;
a command-line document path still opens its editor directly. Both editors
use compact menus, code-drawn vector icon toolbars and a left tool palette;
the PCB editor keeps its right Appearance/Properties dock, while the schematic
editor uses a KiCad-style stacked left dock, top toolbar variant/override-lock
controls, bottom message panel and KiCad status fields, with no right
Appearance dock. The schematic editor uses the eight KiCad schematic menus
matching `eeschema/menubar.cpp`, plus Search, Net Navigator (hidden by
default), Schematic Hierarchy, Properties and automatic Selection Filter.
Preferences and Schematic Setup select built-in, installed KiCad or editable
KaiCad schematic color themes, and the Symbol Properties General-tab Footprint
book button opens a searchable footprint chooser with library, pin-count and
`ki_fp_filters` filtering and a multi-layer preview of copper, mask, paste,
silkscreen, fabrication, courtyard and user layers, drills and texts.
Studio opens `.kicad_pcb` boards, renders them with KiCad's default near-black
PCB palette in 2D or 3D, shows the layer stack and placed footprints, runs DRC,
and saves back to `.kicad_pcb`; `.json` remains an explicit interchange format.
The 2D view supports wheel zoom anchored at the pointer, drag panning, a Fit
reset, configurable grid display/pitch and copper-layer visibility. The
Appearance/Properties dock also supports named board-local net creation,
selected-footprint pad net assignment, explicit `.kicad_mod` path placement
with preview/rotate/flip/click-commit/Escape-cancel, and centring the canvas on
DRC locations. Track routing, selection, nudging,
footprint rotation/flipping and deletion use shared undo/redo history.
A separate schematic workspace opens and saves `.kicad_sch` hierarchies on a
light KiCad worksheet. It draws wires, junctions, labels, no-connects, sheet
symbols and resolved library symbol bodies/pins with arcs, symbol text and pin
decorations, with Select/Wire/Junction/No-Connect/Local/Global/Hierarchical
Label, Symbol, Power and child-sheet tools. Components are selected by parsed
body/pin geometry; dragging a selected active-sheet object moves it with
the active schematic grid snap (default 1.27 mm; Shift bypasses snap) and one undoable commit on release,
while dragging elsewhere or middle-drag pans the canvas and Esc cancels an
active drag. Arrow keys move a keyboard cursor crosshair, `Ctrl+arrows`
step it by 10 grids, `Shift+arrows` pan by 10 grids, `M`/`G` arm a click-to-move
of the selection, `R`/`Shift+R` rotate and `X`/`Y` mirror components, and
Delete/Backspace remove selected components
with their instance records (keeping `lib_symbols`) or active-sheet wires,
junctions, no-connects and labels. Reference, Value, Footprint and
general/custom fields edit atomically with visibility/style/position controls
through the same bounded history. Shift/Ctrl clicks extend selection, the
Rectangle tool selects enclosed objects by drag, and Cut/Copy/Paste/Duplicate
use fresh IDs in one undo step. Wire clicks snap to pins, wire endpoints and
junctions, build a continuous preview chain with free/90°/45° line modes, add
automatic junctions at T connections, and commit all segments in one history
step; double-click or Enter commits, Backspace removes a fixed vertex and Shift
bypasses snapping. Clicking an existing no-connect with the No-Connect tool
removes it. Annotate Schematic opens a dialog with scope, order, keep/reset, first-free or
sheet-based numbering and Clear Annotation; edits stay one undo step and options
persist in the project. Project `sym-lib-table` libraries load into a
searchable symbol/power chooser with unit/body-style selection, deterministic
references, embedded `lib_symbols` and repeatable placement. KiCad's installed
default symbol library table is added automatically as read-only defaults;
project libraries shadow same-named defaults, chooser rows use a lazily built
index, and symbol definitions load on demand. Preferences →
Manage Symbol Libraries edits the project table; Update Symbols from Library,
Compare Symbol with Library and Bulk Edit Symbol Library Links update, inspect
and remap symbols against the catalog. Recursive child
sheets load and save; the hierarchy pane and canvas double-click switch the
active edit sheet, with Back/Up/Forward navigation, breadcrumbs, child-sheet
creation and synchronized typed sheet pins. Field style/position/visibility
controls, label rename, the Symbol Fields Table and literal Find and Replace
cover editing polish. Geometry-derived connectivity drives Net Navigator
highlight and an Electrical Rules Checker window with markers and go-to-sheet
links; right-click canvas menus expose common actions. The eight KiCad
schematic menus follow the source layout and enable implemented commands while
showing the rest disabled; View →
Panels lists Properties, Version Control, Search, Hierarchy Navigator (Ctrl+H),
Net Navigator, Design Blocks and Remote Symbols, with Properties, Search (bottom
pane, Ctrl+G/Ctrl+F; Enter selects and centers the first match), Symbol Fields
Table (bottom pane), ERC window, Schematic Hierarchy and Net Navigator working.
Top-bar actions cover File → Revert, File → Export → Netlist, Tools → Generate
Bill of Materials (CSV with a `Do Not Populate` column, skipping BOM-excluded
components), Edit attribute toggles (Exclude from Simulation/Bill of Materials/
Board/Position Files, Do Not Populate), Tools → Increment Annotations From,
Interactive Delete, Show Hidden Pins, ERC marker error/warning/exclusion display,
Previous/Next Marker and Exclude Marker, Bus Syntax Help, Preferences/Schematic
Setup display controls and Help links; unsupported commands stay visible and
disabled.
The left side is one resizable stacked KiCad-style dock in order Net Navigator
(hidden by default), Schematic Hierarchy, Properties and automatic Selection
Filter; each pane heading has a close button, the dock width is saved, and
pane visibility persists; no schematic right Appearance dock is shown.
Selection Filter uses the 11 KiCad checkboxes in KiCad order and tooltips (All
items, Locked items, Symbols, Pins, Wires, Labels, Graphics, Images, Text,
Other items, Rule Areas); All items excludes Locked items, and Other items maps
to junctions and no-connects. The bottom message panel shows selected-object
fields above a KiCad-style status bar (`Z`, `X`/`Y`, `dx`/`dy`/`dist`, `grid
1.27` plus the `mm`/`mils` unit field, notice, Constraints and Schematic
Editor). The window title uses dirty `*`, file stem, active-sheet name and
`[Unsaved]` with ` — Schematic Editor`. The top toolbar has Current variant
(Default, separator, Add New Design Variant notice), hides IPC/Scripting when
no plugins exist, and shows Override locks. The schematic grid uses KiCad's
100/50/25/10 mil presets: `N`/`Shift+N` cycle the grid in KiCad list order, the
canvas and all snapping use the active pitch, the status field follows the
selected units, and the pitch persists in project settings. Esc clears net
highlighting when nothing else is cancelled. `Select` tool arrow keys move a
keyboard cursor now instead of nudging objects. Linux/non-mac defaults are used:
`Ctrl+Y` Redo (`Ctrl+Shift+Z`
unbound), `F5` Refresh, `F1`/`F2` Zoom In/Out at Cursor, `F4` Center on Cursor,
`Home` Zoom to Fit, `Ctrl+Home` Zoom to All Objects, `Ctrl+Alt+F` Find and
Replace, `F3`/`Shift+F3` Find Next/Previous, `Ctrl+U` Switch Units, `Space`
Reset Local Coordinates, `Shift+Space` line mode, `` ` `` Highlight Net and `~`
Clear Highlight, `Alt+Backspace` Leave Sheet, `Alt+Up` Navigate Up,
`Alt+Left`/`Alt+Right` history, `PgUp`/`PgDn` Previous/Next Sheet, `E` edit
properties, `U`/`V`/`F` focus Reference/Value/Footprint in Properties, `O`
autoplace fields, `M`/`G` Move/Drag click-to-move, `A`/`P` symbol/power chooser,
`W`/`J`/`Q`/`L`/`Ctrl+L`/`H`/`S`/`B`/`I`/`Z`/`T` tools, `C` Unfold from Bus, `R`/`Shift+R` rotate, `X`/`Y` mirror,
`Ctrl+Shift+C` Copy as Text, and `Help → List Hotkeys` lists supported active
shortcuts. Version Control/Design Blocks/Remote Symbols/Simulator panels,
AUI drag/detach and panel ordering, variant add/remove, the IPC plugin
toolbar, custom/unlisted schematic grid pitches, full collision-aware autoplace,
modal U/V/F dialogs (E opens the KiCad-style Symbol Properties dialog), dialog font-style flags, Edit Symbol/Edit Library Symbol/Simulation Model actions and Embedded Files list, T-interior connected-endpoint handling, a
real selection model for Pins/Images/Locked, and
lasso/pin selection, remaining
graphic tool dialogs and text boxes/tables/images, full class-assignment UI
and schematic-to-PCB rule transfer, full library management
and reused-sheet instance tables are not implemented yet.
The CLI can also convert supported `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and
`.kicad_pro` files with explicit warnings for constructs retained opaquely.
Zones, keepouts, copper arcs, graphics, standard pad shapes and project DRC
rules now have semantic board models; `project bundle` recursively rewrites the
hierarchy, library tables and `${KIPRJMOD}` libraries. Custom pad primitives,
dimensions and some setup fields remain source-preserved.
Cross-probing, footprint placement from a library and pad editing remain
unimplemented; schematic connectivity covers the modeled pin/wire/label subset. The launcher uses
unmodified KiCad assets under CC-BY-SA-4.0 with notices in
`crates/gui/assets/launcher/`; editor icons remain code-drawn approximations,
and unresolved symbols use placeholder rectangles, so the editors are not
pixel-identical KiCad frontends.

The Vulkan GPU backend remains deferred. Board rendering is deterministic CPU
rasterization; eframe presents the framebuffer in a native window. Week 16
release hardening is still outlined in the
[Week 16 brief](docs/TODO.md#week-16--foundation-release-readiness); the product path to a
full KiCad replacement is in the [KiCad parity program](docs/TODO.md#kicad-parity-program),
not in the 16-week foundation plan alone.

What each crate provides today:

- ✅ **core** — `Project`/`SchematicData`/`PcbData`/`ProjectMetadata`, symbols,
  nets, sheets, components, PCB outline/layer/stackup types (with outline area,
  perimeter, contains-point and bounding-box queries), `Point`, the shared
  `ChangeProposal`, named symbol libraries, atomic `edit` transactions
  (`apply`, `undo`, `redo`, stale-value checks, UUIDv5 transaction ids) and
  bounded `history` stacks (`EditHistory`, redo-branch clearing, capacity
  limits). Real JSON serialization: `to_json`, `to_json_pretty`, `from_json`,
  `save`, `load` plus `Project::{to_json, from_json, save, load}`.
- ✅ **schematic** — real netlist generation (`generate_netlist` maps pin ids to
  `PinRef`s and emits connections for adjacent pins), deterministic KiCad
  netlist export (`to_kicad_netlist`), a connectivity `Graph` with
  neighbour/connectivity/component queries, deterministic model ERC rules
  (`net-single-pin`, `unconnected-pin`, `duplicate-net-name`,
  `duplicate-symbol-name`, `self-connection`) and deterministic
  geometry-derived connectivity (`derive_connectivity`, `derive_netlist`,
  `run_connectivity_erc`) over pins, wires, junctions, labels, power symbols
  and sheet pins. The geometry ERC rules are `net-single-pin`,
  `no-connect-conflict`, `multiple-output-pins`, `unannotated-reference` and
  `duplicate-reference`.
- ✅ **pcb (Phase 2 scope)** — `PcbDesign` built on `core` types, board-outline
  geometry, `LayerStack` with validation, `FootprintLibrary` JSON persistence,
  track and via dimensions, placed footprints with shape-aware rotated pad
  copper, copper arcs, zones/keepouts and board graphics, and a deterministic
  DRC (`run_drc`) covering tracks, arcs, vias, pads, zone fills and keepouts.
  Routing includes
  deterministic single-layer and multi-layer A* (`route`, `route_multilayer`),
  optional blind/buried vias, bounded push-and-shove rip-up/reroute, and an
  `InteractiveRouter` preview/commit/cancel session. Through vias remain the
  default; blind/buried vias are opt-in via `RouterConfig::allow_blind_buried`.
  `net_ids` and `copper_layer_ids` expose the assigned nets and stackup order
  needed by an editor.
- ✅ **renderer (basic)** — deterministic CPU rasterizer for `PcbDesign` values.
  `ViewMode::TwoD` draws the board, copper, pads and vias; `ViewMode::ThreeD`
  extrudes the board and renders it through a fitted perspective camera with a
  depth buffer and flat shading. It is headless, needs no Vulkan loader and
  writes binary PPM via `Framebuffer::save_ppm`. `BoardTransform` exposes the
  exact 2D board-to-pixel fit for viewport hit-testing. A Vulkan GPU backend is
  not implemented.
- 🚧 **gui (KaiCad Studio)** — native eframe shell with headless-testable
  `StudioState`, `SchematicDocument`, `ProjectTree`/`ProjectBundle` launcher
  project loading, native OS file dialogs for project/schematic/board open and
  save, native `.kicad_pcb`/`.kicad_sch` open/save, dirty-document
  Save/Discard/Cancel prompts, a software-rendered 2D/3D board viewport (capped at 2048 px per
  side), 2D wheel zoom, drag panning and fit-to-board, layer-stack and
  footprint inspection, DRC counts and violation details, status feedback,
  keyboard shortcuts and drag-and-drop document opening. The 2D board viewport
  has an undoable click-to-route track editor with DRC preflight. A schematic
  workspace draws the supported `.kicad_sch` model with parsed symbol arcs,
  text and pin decorations, selects components by parsed body/pin geometry and
  supported active-sheet objects by UUID, drag-moves and M/G click-moves/rotates/mirrors/deletes
  components with instance records preserved, edits
  Reference/Value/Footprint/custom fields with style/visibility/position
  controls through KiCad schematic menus, a stacked left dock (Net Navigator
  hidden by default, Schematic Hierarchy, Properties, automatic Selection
  Filter), top variant/override-lock controls, Search, Symbol Fields Table, ERC
  window with marker filters/navigation/persistent exclusions and rule severities, selected-object message panel,
  top-bar attribute/export/preferences/help actions, KiCad status fields/title and
  Linux/non-mac keybinds with Help → List Hotkeys, uses shift/ctrl multi-select
  and rectangle selection with
  cut/copy/paste/duplicate, places/deletes objects, project-library symbols,
  power symbols, hierarchical labels and child sheets, draws continuous wire
  chains with pin/wire snapping, automatic junctions, free/90°/45° line modes,
  Shift override, no-connect toggling, reference annotation, Find/replace,
  zoom-to-selection, geometry-derived net highlight and ERC markers, keeps
  `.bak`/autosave files and persisted display settings, and supports right-click
  canvas context menus through shared undo/redo. Footprint/pad editing, full
  graphic tool dialogs, lasso/pin selection,
  full library management, reused-sheet instance tables and cross-probing
  remain deferred.
- 🚧 **ai (kAI)** — configuration, deterministic suggestion validation
  (confidence range, empty changes, no-op changes, negative constraints) and
  atomic `apply_suggestion` with undoable `core::edit` transactions. Every
  application is validated first and leaves the project untouched on failure.
  `kAI::suggest_optimization` returns `NotImplemented`.
- 🚧 **collab** — sessions with owner/editor/viewer roles, permission-checked
  atomic edits, transaction-linked version history with UUIDv5 project digests,
  deterministic staged-transaction queues, sharing and windows. No transport,
  merge or real-time sync.
- ✅ **plugin** — validated local manifest metadata (`PluginManifest`,
  `PluginCapability`), a deterministic id-sorted `PluginRegistry`, and
  deterministic discovery of direct `.json` files. Entry points are path-checked
  but never opened; no plugin code is loaded or executed.
- ✅ **store** — SQLite engineering database (schema v6) with versioned
  migrations, project CRUD (`create`, `load`, `list`, `update`, `delete`),
  symbol-library CRUD, PCB-design CRUD (`save`, `load`, `delete`) storing
  tracks, vias, footprints and DRC rules as JSON, and validated plugin CRUD
  with persisted enable/disable state and capability filters.
- ✅ **kicad-parser** — deterministic S-expression reader, `.kicad_sym`
  loader mapping symbols and pins into `core::SymbolLibrary` with UUIDv5 ids,
  plus `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` file
  interchange. `ProjectBundle` follows child sheet files recursively and
  carries `sym-lib-table`, `fp-lib-table` and project-local libraries. Unknown
  board/schematic nodes are retained for export; zones, keepouts, arcs,
  graphics, standard pad shapes and project DRC rules are semantically modeled.
- ✅ **kai-cad** — binary with a banner, `--help`/`--version`, and a
  deterministic self-check that calls every subsystem, exports a KiCad netlist,
  round trips a footprint library, routes a track and verifies it is DRC-clean,
  crosses a full-width top-layer wall using deterministic through vias, rejects
  a blocked route, applies a validated suggestion and undoes/redoes it, drives
  a bounded multi-step undo/redo history, discovers and registers validated
  plugin manifests, manages the persisted plugin registry through `plugins
  list|show|enable|disable|discover`, converts supported KiCad PCBs through
  `pcb import|export`, creates a session and enforces roles,
  records a versioned edit, stages/drains it, stores and reloads a PCB design,
  shoves and interactively routes copper, and renders the board in 2D and 3D.

## Roadmap

| Phase | Weeks | Focus | Status |
|-------|-------|-------|--------|
| 1 | 1–4 | Foundation: workspace, CI, engineering database, symbols, basic schematic engine | ✅ Complete |
| 2 | 5–8 | PCB core: stackups, footprints, routing, DRC, basic renderer | ✅ Complete (basic software renderer; Vulkan GPU backend deferred) |
| GUI | — | KaiCad Studio desktop editor: KiCad-style launcher/toolbars/docks, open/save, 2D/3D, layer/grid controls, DRC, named nets, track routing, schematic menus/panels, placement/selection/field editing | 🚧 Early visual/workflow parity; footprint and real symbol placement next |
| 3 | 9–12 | kAI, collaboration, plugin architecture, performance tests | 🚧 Week 12 complete; kAI generation, real-time sync and plugin execution deferred |
| 4 | 13–16 | Plugin persistence and management, polish, beta and foundation-level KiCad compatibility work | 🚧 Weeks 13–15 and P2 interoperability complete; Week 16 release readiness next |
| Parity | post-beta | Full KiCad workflow and project-file compatibility | 🚧 P2 file interoperability complete; P0/P1/P3–P5 remain |

See [`docs/TODO.md`](docs/TODO.md) for the foundation roadmap, the full
replacement program and the Phase 1 breakdown.

## License
GPL-3.0-or-later. See [`LICENSE`](LICENSE) for the full license text.
