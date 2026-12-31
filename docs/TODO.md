# KaiCad TODO

A living list of completed work, plans and upcoming tasks. Start with the
[documentation index](README.md). This document also contains the foundation
implementation plan, the full-KiCad parity program, the Week 16 release brief
and the historical Phase 1 and Week 1 milestone records that previously lived in
separate files. All workspace packages live under `crates/`; commands continue
to use their unchanged Cargo package names.

- [Completed work](#-done)
- [KiCad porting priorities](#-kicad-porting-priorities)
  - [1. Launcher](#1-launcher-project-manager)
  - [2. Schematic editor](#2-schematic-editor)
  - [3. PCB editor](#3-pcb-editor)
  - [4. Symbol editor](#4-symbol-editor)
  - [5. Footprint editor](#5-footprint-editor)
  - [6. Gerber viewer](#6-gerber-viewer)
  - [7. Calculator tools](#7-calculator-tools)
  - [8. Drawing sheet editor](#8-drawing-sheet-editor)
  - [9. Plugins](#9-plugins)
- [Foundation, release and non-porting work](#-foundation-release-and-non-porting-work)
- [Housekeeping](#-housekeeping)
- [Implementation plan](#implementation-plan)
- [KiCad parity program](#kicad-parity-program)
- [Week 16 — Foundation release readiness (full brief)](#week-16--foundation-release-readiness)
- [Phase 1 — Foundation tasks (Weeks 1–4)](#phase-1--foundation-tasks-weeks-14)
- [Week 1 — Project scaffolding (historical record)](#week-1--project-scaffolding-historical-record)

## ✅ Done

### Week 1 — Project scaffolding
- Cargo workspace with `core`, `schematic`, `pcb`, `renderer`, `ai`, `collab`, `kai-cad`
- Shared data model (`Project`, `Symbol`, `Net`, `Sheet`, `Component`, PCB types)
- JSON serialization and file persistence (`core::serialization`)
- Deterministic netlist generation and three-rule ERC
- CI, formatting, clippy, docs and release build
- 71 tests passing

### Week 2 — Engineering database
- New `store` crate with `rusqlite` (`bundled`)
- Schema v1: `projects`, `sheets`, `symbols`, `components`, `nets`, `footprints`, `schema_migrations`
- Idempotent migration runner
- Synchronous SQLite project CRUD (`create`, `load`, `list`, `update`, `delete`)
- Projection tables rebuilt from the authoritative `projects.document` JSON
- `crates/store/examples/project_crud.rs`
- Wired store into `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 85
- Pushed to GitHub as `af3d0a7`

### Week 3 — Symbol management
- `core::symbol_library::{SymbolLibrary, SymbolLibrarySource}` with JSON round trip
- New `kicad-parser` crate: deterministic S-expression tokenizer/parser
- `.kicad_sym` → `core::SymbolLibrary` mapping with UUIDv5 symbol, pin and library ids
- KiCad pins mapped to name, number, electrical type, position and direction; unknown types become `PinType::Unspecified`
- Schema v3 migration `0003_symbol_libraries.sql` with `(name)` index
- Store symbol-library CRUD (`create`, `load`, `list`, `update`, `delete`)
- `crates/kicad-parser/examples/parse_library.rs`
- Parser wired into the `kai-cad` self-check and cross-crate smoke tests
- Documentation and the next-agent brief updated; total tests: 110

### Week 4 — Schematic engine
- Deterministic KiCad netlist export (`schematic::to_kicad_netlist`)
- Graph traversal: `edges_for`, `neighbours`, `is_connected`, `connected_components`
- ERC rules `unconnected-pin` (warning) and `duplicate-symbol-name` (error)
- Netlist export wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 126

### Week 5 — PCB core
- Deterministic outline geometry: `signed_area`, `area`, `perimeter`, `contains_point`, `bounding_box`
- `LayerStack::validate` with `LayerIssue`/`LayerIssueKind`, sorted and deterministic
- `FootprintLibrary` JSON persistence (`to_json`, `from_json`, `save`, `load`) rejecting duplicate names
- Outline, layer and footprint-library checks wired into the `kai-cad` self-check and smoke tests
- CI: Markdown link checker, `cargo-llvm-cov` coverage job and uploaded `lcov.info`
- Documentation updated; total tests: 144

### Week 6 — PCB geometry and DRC
- Shared `Point::distance_to_segment` and `core::geometry::segment_distance`; non-finite input yields infinity
- `Track::width` (0.25 mm) and `Via::{diameter, drill}` (0.6/0.3 mm) with serde defaults for older documents
- `pcb::drc` with `DrcRules`, `DrcSeverity`, `DrcViolation`, `DrcReport` and eight geometry rules plus `drc-rules` limit validation: `track-width`, `track-layer`, `clearance`, `track-outside-board`, `via-outside-board`, `via-span`, `via-drill`, `track-path`
- DRC limits are persisted on `PcbDesign::rules`, validated before use, and cover a dedicated annular-ring limit, a minimum via drill and a same-net clearance exemption
- DRC wired into the `kai-cad` self-check and cross-crate smoke tests
- Documentation updated; total tests: 171

### Week 7 — Deterministic routing and PCB persistence
- `RouterConfig` (`grid`, `bend_cost`, `max_expansions`), `RouteRequest`, `RouteError` and deterministic A* `route` in `pcb::routing`
- Grid snapping, board containment, track/via/pad obstacle avoidance, collinear simplification and UUIDv5 track ids
- DRC now covers pad copper (`pad-size`, `pad-outside-board`, pad clearance) and via-to-track clearance
- `PcbDesign` stores placed footprints with pad size, net and position, with serde defaults for older documents
- Schema v4 `pcb_designs` table and `Store::{save_pcb_design, load_pcb_design, delete_pcb_design}`
- Routing, pad/via DRC and design persistence wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 188

### Week 8 — Multi-layer routing with vias
- `RouterConfig` fields for `allow_vias`, `via_cost`, `max_vias`, `via_diameter` and `via_drill`, with serde defaults for older JSON
- `RouteResult { tracks, vias }` and `route_multilayer`; `route` stays single-layer and delegates to the same search
- A* state now tracks node, layer, direction and via count; deterministic `(f, g, y, x, direction, layer, vias)` tie-break
- Through-via insertion checked against clearance on every spanned layer, `via-span`, `min_via_drill` and `min_annular_ring`
- Tracks split at layer changes, simplified per layer, with UUIDv5 track and via ids
- `Via::net_id` (serde-defaulted) lets DRC exempt a via from its own same-net tracks and pads
- Two-layer wall crossing and blocked-route checks wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 205

### Week 9 — Transactional kAI suggestion application
- `core::edit` with `EditTransaction`, `AppliedChange`, `EditError`, atomic `apply`, `undo` and `redo`
- Stale-value detection, project/component targets, property creation/removal and rename-safe undo by component id
- Deterministic UUIDv5 transaction ids over the label and ordered changes
- `kAI::apply_suggestion` validates first, applies atomically and returns an undoable transaction; `kAIError::ApplyFailed` preserves edit errors
- Apply/undo/redo and failure atomicity wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 225

### Week 10 — Collaborative edit sessions and version history
- Owner/editor/viewer membership, duplicate rejection and `can_edit` permission checks
- Permission-checked `apply_edit` that bumps the session version only after an atomic edit succeeds
- `VersionEntry::transaction_id` and `project_digest`; `record_transaction` and `find_by_transaction` with UUIDv5 project digests
- `SyncManager::stage`, `drain` and `staged_count` with id deduplication and insertion-order draining
- Session permissions, version history and staging wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 244

### Week 11 — Multi-step edit history and redo branching
- `core::history::EditHistory` with bounded undo/redo stacks and `HistoryError`
- New edits clear redo; capacity eviction drops the oldest undo entry
- Failure-atomic apply, undo and redo with `EmptyUndo`/`EmptyRedo` reporting
- `undo_label`, `redo_label`, `can_undo`, `can_redo` and clear support
- Multi-step history wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 263

### Week 12 — Plugin manifest registry and deterministic discovery
- New `plugin` crate with `PluginManifest`, `PluginCapability` and `PluginError`
- Manifest validation for ids, names, versions, API version, capabilities and relative entry points
- `PluginRegistry` with id sorting, duplicate rejection and failure-atomic registration
- Deterministic `discover_manifests` over direct `.json` files with duplicate detection
- Plugin discovery and validation wired into the `kai-cad` self-check and smoke tests
- Documentation updated; total tests: 282

### Week 13 — SQLite-backed plugin registry (schema v5)
- Schema v5 `plugins` table with canonical manifest JSON and queryable projections
- Validated plugin save/load/list/delete CRUD with deterministic id ordering
- Corrupt rows and invalid manifests reported rather than skipped
- Plugin persistence wired into the `kai-cad` self-check and store tests
- 10 new store tests; total tests: 292

### Week 14 — Plugin activation and capability queries (schema v6)
- Schema v6 `enabled` column with a two-state CHECK constraint
- `set_plugin_enabled`, `plugin_enabled` and `list_plugin_states`
- Exact capability filters for all and enabled-only plugins
- Manifest upserts preserve activation state
- 5 new store tests; total tests: 297

### Week 15 — Plugin management CLI
- `kai-cad plugins list|show|enable|disable|discover` with optional `--db <path>`
- Deterministic tab-separated listing and detailed show output
- Discovery validates all manifests before opening the registry database
- Four end-to-end CLI tests; total tests: 301

### Phase 2 completion — advanced PCB and renderer
- Rotated surface-mount pads with oriented copper rectangles and a `pad-rotation` DRC rule
- Through, blind and buried via classification; `RouterConfig::allow_blind_buried` emits span-limited vias
- Deterministic `route_push_and_shove` with bounded rip-up and rerouting; `PushAndShoveResult::apply_to`
- `InteractiveRouter` preview/commit/cancel sessions over `route_multilayer`
- Deterministic headless software renderer: 2D top view, 3D extrusion, perspective camera, depth buffer, flat shading and PPM output
- Renderer, push-and-shove and interactive routing wired into the `kai-cad` self-check and cross-crate smoke test
- 18 new tests; total tests: 319

### GUI shell — KaiCad Studio
- New `gui` crate with a native eframe/egui window and `kai-cad-gui` binary
- Headless-testable `StudioState`: board, path, view, DRC report, revision and status
- Native `.kicad_pcb` open/save with parent-directory creation, preservation warnings and optional JSON
- Built-in DRC-clean two-layer demo board with five footprints, front/back tracks and two vias
- Software-rendered 2D/3D viewport cached by size, view and revision, capped at 2048 px per side
- Layer-stack, board-summary and footprint inspection; DRC counts and violation details
- `Ctrl+O`/`Ctrl+S`/`F5`, path dialogs and drag-and-drop board opening
- 12 new tests; total tests: 331

### Interactive board editor
- `renderer::BoardTransform` shares the exact 2D board-to-pixel fit between rendering and hit-testing
- `pcb::PcbDesign::{net_ids, copper_layer_ids}` expose assigned nets and stackup order
- `gui::TrackEditor`: pad snapping, grid routing, DRC preflight, bounded undo/redo snapshots
- Studio Route tool: click a pad or free point, then a destination; start marker and undo/redo controls
- 7 new GUI tests, 2 renderer tests and 2 PCB tests; total tests: 342

### GUI viewport navigation
- `renderer::BoardView` adds explicit 2D zoom and centre to `BoardTransform::for_view`; `Renderer::render_pcb_view` renders it
- Studio wheel zoom follows the pointer, middle-drag pans, primary-drag pans in Inspect, and Fit restores the fitted view
- `+`/`-`/`0` shortcuts and status-bar zoom percentage; opening a board or reloading the demo resets the view
- 3 new renderer tests and 2 new GUI tests; total tests: 389

### Schematic workspace
- Studio switches between board and schematic documents; `.kicad_sch` files open and save through `kicad-parser`
- Canvas draws wires, junctions, local/global labels, no-connects, child-sheet symbols and labeled component bodies with pan/zoom
- Wire capture snaps to a 1.27 mm grid, uses deterministic UUIDv5 ids, and supports bounded undo/redo plus save/reload
- 12 new GUI tests; total tests: 401

### Board selection and object editing
- Click selection for footprints, tracks and vias, with on-canvas highlighting and an inspector section
- Arrow-key nudging by 0.5 mm, 90-degree footprint rotation, footprint side flipping and object deletion
- All selection edits share the bounded undo/redo history with track routing and run DRC after each change
- The 2D renderer now applies footprint rotation and back-side orientation to pad copper
- 8 new GUI tests and 1 renderer test; total tests: 410

### KiCad PCB compatibility subset
- `kicad-parser` now reads and writes `.kicad_pcb` boards for the subset represented by `PcbDesign`
- Preserves layers, named nets (`PcbNet`), Edge.Cuts outlines, footprints/pads (including pad numbers and rotated placement), tracks and vias
- Zones, arcs, graphics, 3D models and pad shapes round-trip; standard pad shapes and board objects now have semantic models
- Added `kai-cad pcb import <input.kicad_pcb> <output.json>` and `kai-cad pcb export <input.json> <output.kicad_pcb>`
- Added named-net and pad-number fields with serde defaults for older board documents
- 9 parser tests and 2 PCB-model tests; total tests: 353

### KiCad file-interchange layer
- `.kicad_pcb` constructs without semantic models (custom pad primitives, dimensions, setup, models) are retained in `PcbDesign::source` and re-emitted
- `.kicad_sch` subset read/write for components, wires, labels, junctions, no-connects and sheet symbols; `lib_symbols` and unknown nodes retained
- `.kicad_mod` read/write with pad shapes, graphics, text and models preserved
- `.kicad_pro` JSON preserved through the CLI
- `kai-cad pcb|sch|footprint|project import|export` and `project bundle` commands; CLI self-check round trips
- Five-file compatibility corpus, recursive project-bundle test and structural round trips
- KiCad 10.0.6 plotted the generated schematic, footprint and boards; ERC/DRC, Gerber and drill export accepted the boards, including a KiCad 10 upgrade and KaiCad re-export
- 14 new tests (5 schematic, 1 standalone footprint, 5 corpus, 2 native GUI/parser, 1 KiCad 10 name-only net round trip); total tests: 367
- Native `.kicad_pcb` output omits KaiCad's internal board id because KiCad has no board-level UUID token; re-saving an older affected board removes it

### KiCad P2 interoperability — complete
- Typed zones, fills, keepouts, copper arcs and board graphics with serde defaults for old JSON
- Shape-aware pad copper (rect, roundrect, oval, circle, trapezoid) used by DRC
- DRC for copper arcs, zone-fill clearance and track/via/pad/footprint keepouts; project DRC rules load into `DrcRules`
- `sym-lib-table`/`fp-lib-table` parsing, writing and preservation
- `ProjectBundle` copies `${KIPRJMOD}` libraries and rewrites tables with the hierarchy
- KiCad 10 board fixture, hierarchy edit/save/reopen test and a 19-board / 19-project template corpus validated with KiCad 10.0.6
- 17 new tests; total tests: 384

### KaiCad Studio document launcher
- No-argument `kai-cad-gui` now opens a launcher instead of going straight to the demo board
- New/open/demo board and schematic actions, blank two-layer PCB creation, and a **Launcher** return action in the editor
- Most-recent-first session history with duplicate removal, a bounded eight-entry list, and direct document reopening
- Command-line document paths still open their editor directly; failed launcher opens keep the current document and show an error
- Session recents never write a preferences or history file; unified `.kicad_pro` project management remains deferred
- 5 new tests (navigation/rendering/recents and blank-board behavior); total tests: 415

### Schematic selection and field editing — M1 complete
- Explicit Select/Wire tools, stable-UUID component/wire hit testing and visible selection on the root-sheet canvas
- Atomic existing Value/Footprint editing with parser-backed property/source merging; Reference editing and component deletion remain deferred
- Undoable wire deletion shares bounded history with wire capture and field edits; preview and commit use the same grid snap
- Imported edit/save/reopen tests retain `lib_symbols`, unknown nodes and child-sheet references; non-default-view and failure-atomicity tests included
- 12 new tests across core, parser and GUI; total tests: 427

### KiCad 10 visual shell and object workflows — UI-1 complete
- Project Manager-style launcher, compact dark menus/toolbars, vector icons, left tool palettes and Appearance/Properties docks
- Exact installed KiCad 10 default schematic/PCB canvas palettes, schematic worksheet, configurable grids and PCB copper-layer visibility
- Undoable schematic junction/no-connect/local/global-label placement, selection and deletion on the 1.27 mm root-sheet grid
- Named board-local net creation, declared-plus-used route net selection and clickable DRC location focus
- This is KiCad-style visual alignment, not pixel-identical cloning or feature parity; real symbol graphics and footprint placement remain deferred
- 27 new tests across PCB, renderer and GUI; total tests: 454

### KiCad-source-derived schematic interactions — UI-2 complete
- Ported continuous wire-chain behavior from the local KiCad source: clicks add fixed preview vertices, double-click/Enter commits all segments as one edit, and Backspace removes the last vertex
- Preview-only state does not dirty the document or consume history; Shift bypasses the grid consistently for preview and commit
- Ported no-connect toggle behavior with undoable removal and placement; retained the legacy two-point API for existing consumers
- Added headless command and real egui input tests, including continuous-chain save/reopen coverage
- 6 new GUI tests; total tests: 458

### KiCad 10.99 Project Manager launcher port — UI-3 complete
- Ported the source-defined menus, left New/Open toolbar, empty Project Files pane, eight original-icon launcher rows and three-field status bar without changing the schematic/PCB editors
- Embedded unmodified KiCad launcher PNGs with CC-BY-SA-4.0 license and contributor notices
- Added persistent ten-entry `.kicad_pro` Open Recent/Clear Recent Projects history, separate from session-only document recents
- Ported New Project same-name folder and extension behavior, no-overwrite validation and bounded Open Project JSON validation; loaded project trees and connected schematic/board documents remain deferred
- 7 new GUI tests covering assets, recents, project commands, shortcuts and folder/extension behavior; total tests: 465

### Launcher project tree and dirty-document prompts — UI-4 complete
- Opening or creating a `.kicad_pro` loads a `ProjectBundle` and populates the Project Files pane with project settings, root and child schematics, the board and project library tables; New Project also writes a root `.kicad_sch` stub
- Connected schematic rows open in the schematic editor; board rows report that the PCB editor is unavailable in the schematic-only build, and library-table rows report their loaded library counts
- Dirty schematics prompt Save/Discard/Cancel before switching, creating, opening or closing documents, closing the project, quitting or closing the window; untitled documents defer the pending action until Save As completes
- 5 new GUI tests; total tests: 481

### Native file dialogs — UI-5 complete
- Added a `file_picker` abstraction backed by `rfd`: XDG desktop portal with zenity fallback on Linux, and native OS dialogs on Windows/macOS
- New/Open Project and schematic/board open/save use native dialogs with mode titles, filters, starting directories and suggested file names; cancellation keeps current state
- New Project keeps KiCad folder/extension rules and writes the project plus root `.kicad_sch` stub; cancelling an untitled Save As leaves the dirty document open and clears the pending action
- Headless tests inject a fake picker so no display or native dialog is needed
- 5 new GUI tests; total tests: 486

### Schematic text and sheet pin rendering — UI-6 complete
- Parse and render KiCad component property placements: field position, rotation, font size and justify flags now drive Reference/Value text, with fallback placement around symbol bounds
- Parse child-sheet pins into typed `SheetPin` records (name, electrical type, position, rotation, font size, justification) and render their markers and labels inside the child-sheet border; source pin nodes stay preserved for export
- Convert schematic text sizes and text offsets to KiCad millimetre heights so text grows and shrinks with zoom like KiCad
- Added one headless GUI canvas render test (raising the total from 486 to 487) and extended parser/GUI assertions for property placements, sheet pins and zoom-scaled text

### Symbol graphics, pin decorations and geometry hit testing — UI-7 complete
- Parse and model symbol `arc` (start/mid/end) and `text` (content, position, rotation, font size, justification, hidden flag, style) graphics in `core::symbol` and `kicad-parser`, plus all KiCad pin decoration styles (inverted, clock, inverted clock, input low, clock low, output low, edge clock high, non-logic)
- Derive nested-symbol unit/body-style context, including shared `*_0_1` graphics for every unit; symbol text angles normalize from KiCad tenths of a degree
- Render sampled arcs, symbol text, pin decorations, filled shapes and zoom-scaled pin-name offsets; hit-test resolved components by parsed rectangle/circle/polyline/arc figures and visible pin geometry in schematic space, include filled-shape interiors, and keep placeholder fallback only for unresolved or geometry-less symbols
- Include pins and arcs in component bounds; add parser coverage for symbol graphics, pin styles and unit context, GUI tests for geometry hit testing, arc sampling and bounds, and extend the headless render test
- Smoke-imported `mesh_hand/kicad/mesh_hand.kicad_sch` and `sdr_display/power.kicad_sch` with `kai-cad sch import`; both loaded with arcs, polylines/circles and pin lines parsed. Bezier graphics, exact KiCad pin-decoration shapes, hidden power pins and text variables/hyperlinks remain unconverted

### Component move, rotate, mirror, deletion and Reference editing — UI-8 complete
- Arrow keys nudge selected root-sheet objects (components, wires, junctions, no-connects, labels) by one 1.27 mm grid step; `move_selected` performs the same move atomically and moves property placements with their component (UI-15 later changed arrow keys to a keyboard cursor and added M/G click-to-move)
- Components rotate counterclockwise/clockwise (`R`/`Shift+R`) and mirror horizontally/vertically (`X`/`Y`), updating placement, graphics, pins and property placements/rotations in one undoable edit; toolbar and inspector rotate/mirror actions enable for selected components
- Delete selected components through the same history, removing the component with its preserved KiCad instance records while retaining `lib_symbols`; undo and redo restore the full record
- Edit Reference, Value and Footprint together as one atomic field edit with Reference validation (nonempty, no whitespace, at most 64 characters); the exporter rewrites preserved per-symbol `instances` and legacy top-level `symbol_instances` references and writes mirror/convert and property rotation semantically
- Tests cover core rotate/mirror transforms, parser export/reopen round trip and legacy instance rewrite, GUI move/rotate/mirror/delete across save/reopen, app inspector buffers and shared history. Total workspace tests: 497 (10 new since UI-6). Mouse drag, copy/paste/duplicate, multi-select and general/custom field dialogs remain to do

### Schematic menus and dock panels — UI-9 complete
- The schematic menu bar is rebuilt from the local KiCad source (`eeschema/menubar.cpp`, `common/eda_base_frame.cpp`, `common/tool/actions.cpp` and `eeschema/tools/sch_actions.cpp` at `d38a98fc41`): exact eight-menu order and labels, File → Open Recent (session-local), Save As/Revert/Import/Export/Compare/Setup/Page/Print/Plot/Quit, Edit clipboard/selection/Find/Attributes, View → Panels plus zoom/navigation/display toggles, Place/Inspect/Tools/Preferences/Help structure and submenus (Variants, External Plugins, Set Language). Supported entries are enabled with active shortcuts; the rest stay visible and disabled
- View → Panels lists the seven source entries: Properties, Version Control, Search, Hierarchy Navigator, Net Navigator (upstream default because incremental connectivity is enabled), Design Blocks and Remote Symbols. Properties, Search and Hierarchy Navigator toggle in KaiCad; Version Control, Net Navigator, Design Blocks and Remote Symbols stay disabled. Selection Filter is not a menu entry; it shows automatically while Schematic Hierarchy or Properties is visible, matching `updateSelectionFilterVisbility()`. Simulator lives under Inspect
- Search is a separate bottom pane, hidden by default and toggled by `Ctrl+G`; `Ctrl+H` toggles the Schematic Hierarchy pane (menu label Hierarchy Navigator). Properties stays the default right-dock tab beside Appearance (KiCad docks Properties on the left). The left side holds Schematic Hierarchy and the automatic Selection Filter (UI-15 later moved Properties into one stacked KiCad-style left dock and removed the schematic right Appearance/Properties dock)
- The Schematic Hierarchy pane lists loaded sheets and child-sheet symbols with file names and pin counts; UI-14 later added recursive child-sheet loading, active-sheet editing, sheet switching, creation and pin synchronization
- The Selection Filter controls which object types the Select tool can hit (symbols, wires, junctions, no-connects and labels). The Search bottom pane filters symbols and active-sheet labels by case-insensitive text, including component fields, and selects a clicked result; UI-14 added find/replace, Net Navigator and ERC. Selection filter state stays with the open schematic document
- Action metadata and key handling follow the source tables: Redo `Ctrl+Shift+Z`, Refresh `Ctrl+R`, Zoom to Fit `Ctrl+0`; keyboard handling adds Save As, New, Quit, Unselect All, Refresh, Zoom to All Objects, `End` finish, `V` Edit Value and `Ctrl+L` Global Label; `G` no longer places a global label (upstream `G` is Drag, unimplemented). UI-15 later switched to Linux/non-mac KiCad defaults (`Ctrl+Y` redo, `F5` refresh, `Home` fit, F-key zoom, letter tools, M/G move/drag, keyboard cursor arrows) and added Help → List Hotkeys
- Tests cover source menu structure and View → Panels entries, selection-filter hit testing, deterministic search results and label selection, automatic Selection Filter visibility, Search pane toggles and headless rendering of the panels. Total workspace tests: 503 (UI-9 tests were revised in place). Version Control, Net Navigator, Design Blocks, Remote Symbols, Simulator, Message and ERC-results panels, canvas context menus and most disabled menu commands remained to do at UI-9 (UI-14 later added Net Navigator, the ERC window, Symbol Fields Table, find/replace, context menus and enabled commands)

### Pointer drag-to-move — UI-10 complete
- In Select mode, dragging from the currently selected root-sheet object previews a move with 1.27 mm grid snap; Shift bypasses snapping, and components keep their property placements attached
- Drag preview state stays outside `SchematicData` and history; release commits one undoable edit, Esc cancels without committing, and dragging from empty space or middle-drag still pans the canvas
- Tests cover grid-snapped component and wire drags, preview state and drawing, Shift override, pan fallback, Esc cancellation, undo/redo and read-only selection hit checks. Total workspace tests: 509 (6 new since UI-9). Multi-select, copy/paste/duplicate and general/custom field dialogs were delivered later in UI-11.

### Multi-selection, clipboard and custom fields — UI-11 complete
- Selection holds multiple components, root-sheet wires, junctions, no-connects and labels with Shift/Ctrl add/toggle, Select All (`Ctrl+A`) and Rectangle drag selection; default Cursor drag on empty space still pans
- Multi-object move and delete commit one undo step; dragging any selected object moves the whole selection with grid snap
- Cut/Copy/Paste/Duplicate (`Ctrl+X/C/V/D` and menu actions) use deterministic fresh UUIDs, including preserved S-expression UUID tokens and property nodes, select the copies and commit one undo step
- Properties dock lists and edits general/custom fields, adds fields with derived placements and removes non-core fields; batch validation is atomic and placement rotation/font/justification round-trip
- Parser exporter writes typed object UUIDs, skips duplicate preserved UUID nodes, drops removed preserved properties and writes generated property placements
- Tests cover additive/toggle/rectangle selection, filtered rectangle selection, multi move/delete, clipboard/cut/duplicate save/reopen, custom-field add/edit/remove, parser UUID/property export and headless app shortcuts

### Wire snapping, auto-junctions and line modes — UI-12 complete
- Wire preview and clicks snap to parsed pin connection points, root-sheet wire endpoints and junctions within tolerance before the 1.27 mm grid; Shift bypasses snapping
- Finished chains add automatic junctions at wire-interior T connections and three-or-more-end points; existing junctions and no-connect markers suppress automatic junctions
- Free, 90-degree and 45-degree line modes constrain preview, clicks and legacy wire add from the last fixed vertex; left toolbar exposes the active mode

### Annotation, Find and zoom-to-selection — UI-13 complete
- Tools → Annotate Schematic fills unannotated (`R?`) and duplicate references with the next free number per prefix while preserving unique annotated references and first duplicates, in one undo step
- Edit → Find (`Ctrl+F`) opens and focuses the Search pane; Enter or a result click selects and centers the symbol/label
- Zoom to Selected Objects fits the view to selection geometry bounds and disables with an empty selection
- Tests cover snapping, auto-junction suppression/undo, line constraints, annotation numbering/undo/redo, selection bounds/zoom, Find focus/shortcut and app action history. Total workspace tests: 523 (14 new since UI-10)

### Schematic property text placement follow-up — complete
- Reference/Value fields now use KiCad's effective field rotation and justification under component rotation/mirror, in addition to the parsed absolute position, font size and zoom scaling; fields without placements still fall back to positions around symbol bounds
- Added core transform coverage, parser effects coverage and a headless GUI property text placement/alignment/font test; total workspace tests: 526

### Launcher and schematic editor integration — UI-14 complete
- Symbol library catalog and chooser read project `sym-lib-table` entries, resolve `${KIPRJMOD}` and environment variables, parse `.kicad_sym`, filter power symbols and select unit/body style; placement embeds missing `lib_symbols`, allocates deterministic references and supports power symbols
- Deterministic geometry-derived connectivity covers pins, wires, junctions, labels, power symbols and sheet pins; a netlist adapter feeds the schematic netlist/ERC engine; Net Navigator lists and highlights nets and the Electrical Rules Checker window shows findings with go-to-sheet links and active-sheet markers
- Hierarchy loads and saves recursive child-sheet files; the active sheet is editable, the Hierarchy pane and canvas double-click switch sheets, Back/Up/Forward and breadcrumb path work, child sheets can be created with unique files, hierarchical labels can be placed and sheet pins synchronize atomically
- Editing polish adds field visibility/font/angle/X/Y controls, selected label renaming, Symbol Fields Table Value/Footprint bulk edits, literal Find and Replace, right-click canvas context menus, and enabled toolbar/menu support for the new commands
- Launcher persistence adds deterministic sibling `.bak` backup before overwrite, hidden `.autosave.kicad_sch` snapshots for dirty edits, and per-project schematic display settings under the `.kicad_pro` `kaicad` key
- Tests cover catalog resolution, symbol/power placement, active-sheet hierarchy save/reopen, connectivity/ERC, UI rendering, backups, autosave and display-setting round trips; total workspace tests: 535

### KiCad schematic views, status/message panels and keybinds — UI-15 complete
- Replaced the schematic right Appearance/Properties dock with one resizable stacked KiCad-style left dock in order: Net Navigator (caption; hidden by default), Schematic Hierarchy, Properties and automatic Selection Filter (shown while any left docked pane is visible). Removed Workbench branding/extra chrome, the old top Home button and right filename; the separate left/right tool palettes remain
- Selection Filter now shows KiCad's 11 checkboxes in KiCad order and tooltips: All items/Locked items, Symbols/Pins, Wires/Labels, Graphics/Images, Text/Other items, Rule Areas. All items excludes Locked items. Symbols/Wires/Labels and Other items (junctions plus no-connects) affect the existing `SelectionFilter`; Pins/Graphics/Images/Text/Locked/Rule Areas are app-local view state
- Top toolbar shows Current variant (Default, separator, Add New Design Variant notice), hides IPC/Scripting when no plugins exist and shows an Override locks checkbox. Status bar shows `Z`, `X`/`Y`, `dx`/`dy`/`dist` with Space-reset local origin, fixed `grid 1.27 mm (50 mils)`, units, notice, `Constraints` and `Schematic Editor`; a bottom message panel above it shows selected object details; title uses dirty `*`, file stem, active sheet, `[Unsaved]` and ` — Schematic Editor`
- Linux/non-mac keybinds follow KiCad defaults for supported commands: `Ctrl+Y` Redo (`Ctrl+Shift+Z` unbound), `F5` Refresh, `F1`/`F2` zoom at cursor, `F4` center cursor, `Home` fit, `Ctrl+Home` all objects, `Ctrl+F`, `Ctrl+G`, `Ctrl+H`, `Ctrl+Alt+F`, `F3`/`Shift+F3`, `Ctrl+U`, `Space`, `Shift+Space` line mode, `N`/`Shift+N` fixed-grid notices, `` ` ``/`~` net highlight, `Alt+Backspace`/`Alt+Up`/`Alt+Left`/`Alt+Right`, `PgUp`/`PgDn`, arrow keyboard cursor with 10× modifiers, `E`/`U`/`V`/`F`/`O`/`M`/`G`/`R`/`Shift+R`/`X`/`Y`, `A`/`P`/`W`/`J`/`Q`/`L`/`Ctrl+L`/`H`/`S`, `Ctrl+Shift+C` Copy as Text and `Help → List Hotkeys`; extra tool keys show notices. `Ctrl+H` hierarchy pane and `Ctrl+G` search pane stay
- `M`/`G` arm click-to-move; the next canvas click moves by the snapped delta, while arrow keys drive a snapped keyboard cursor crosshair cleared by pointer movement
- **Still open:** AUI drag/detach/close/panel ordering and saved sizes; variant add/remove; IPC plugin toolbar; selectable schematic grids; full collision-aware autoplace; modal U/V/F dialogs (E opens Symbol Properties in UI-31; U/V/F focus Properties); net-item Tab navigation; Pins/Graphics/Images/Text/Locked/Rule Area selection/lock models; configurable hotkeys/mouse preferences; net-class message details
- Tests cover left-dock labels/order, toolbar controls, hotkey window, Selection Filter mapping, navigation/view/tool/edit keybinds, M/G click-to-move, status/message fields, title format, keyboard-cursor modifiers and autoplace; total workspace tests: 543

### Schematic grid presets and dock pane controls — UI-16 complete
- Schematic grid follows KiCad's `eeschema` default list (100/50/25/10 mils, initial 50 mils); `N`/`Shift+N` cycle in KiCad order, redraw the canvas grid, update all snapping and show a `Grid: <value>` notice in current units; status bar shows `grid <value>` plus `mm`/`mils`; grid pitch persists under `kaicad`
- Stacked left-dock pane headings (Net Navigator, Schematic Hierarchy, Properties) have close buttons; dock width persists as `schematic_dock_width`; Properties and Search visibility now persist with Hierarchy and Net Navigator; `Esc` clears net highlighting after tool/selection cancellation when nothing else is active
- **Still open:** AUI drag/detach and panel ordering; custom/user grid pitches and grid overrides; variant add/remove; IPC plugin toolbar; full collision-aware autoplace; modal U/V/F dialogs (E Symbol Properties landed in UI-31); connected drag and endpoints (landed in UI-28); net-item `Tab`/`Shift+Tab` navigation; Pins/Graphics/Images/Text/Locked/Rule Area selection/lock models; configurable hotkeys/mouse preferences; net-class message details
- Tests cover grid preset cycling/labels, document grid snapping, `N`/`Shift+N`, status grid/unit fields, dock close buttons, project round trips and `Esc` net-highlight clearing; total workspace tests: 545

### KiCad-style Properties grid and Hierarchy tree — UI-17 complete
- Properties now uses KiCad's caption plus two-column Property/Value grid: `No objects selected`, friendly object names (`Symbol`, `Wire`, `Net Label`, `Global Label`, `Hierarchical Label`, `Junction`, `No-Connect Flag`) or `N objects selected`, with collapsible `Basic Properties`, `Fields` and `Custom Properties` categories and `+` buttons for adding fields; core and custom values commit on Enter or focus loss as undoable edits
- Field rows open a right-click menu with `Field Placement and Style...` and `Remove Field` (non-core only); visibility/size/angle/X/Y controls moved into the popup window; label `Text` edits inline; pending-symbol and read-only object details use the same grid; old large headings and property action buttons were removed (shortcuts, menus and canvas context menus still copy/cut/delete)
- Schematic Hierarchy now renders KiCad-style tree rows with expand/collapse arrows, grey/blue circle icons, bold active row, hidden project root, `name (page N)` labels assigned in DFS pre-order, click-to-open sheets and magenta net-highlighted sheets; right-click offers `Add Child Sheet`, `Sync Sheet Pins`, `Expand All` and `Collapse All`; helper text, detail lines, path line and bottom buttons were removed
- **Still open:** KiCad sheet-tree actions (Edit Page Number, Rename, Delete Top-Level Sheet, New Top-Level Sheet), used-once/reused sheets, persisted collapse state; Pin Map and full field dialogs; selection tools for pins/graphics/images/text
- Tests cover property captions/categories/rows for symbol, wire, label, junction, no-connect and multi-selection, field style popup, and hierarchy page rows plus active-ancestor expansion; total workspace tests: 547

### Schematic top-bar actions — UI-18 complete
- File: Revert reloads the saved schematic after confirming unsaved changes; Export Netlist writes derived connectivity as a KiCad S-expression netlist; Generate Bill of Materials writes a CSV with a `Do Not Populate` column and skips components excluded from the BOM; Schematic Setup shares the display controls window
- Edit: Exclude from Simulation, Exclude from Bill of Materials, Exclude from Board, Exclude from Position Files and Do Not Populate toggle selected components in one undoable edit and persist as preserved S-expression nodes; Increment Annotations From asks for a start reference, step and current/all sheets; Interactive Delete removes clicked objects until Escape or another tool
- View and Inspect: Show Hidden Pins, Show ERC Errors, Show ERC Warnings and Show ERC Exclusions display toggles persist; ERC marker Previous/Next navigation and marker Exclude Marker work in-session; Bus Syntax Help opens its window
- Preferences and Help: Preferences edits grid, units, hidden-field/pin, net highlight, override-lock and ERC marker display options; Help links open the KiCad documentation/support pages; unsupported entries stay visible and disabled
- Fixed root components being copied into empty child sheet files during hierarchy export
- Tests cover headless menu actions, attribute and annotation undo, export content, ERC navigation/exclusions, preferences/help/bus help and child-sheet save round trips; total workspace tests: 553

### Schematic library management — UI-19 complete
- Preferences → Manage Symbol Libraries edits the project `sym-lib-table` with Enabled/Nickname/Library Path/Type/Options/Description/Status columns, Add Library, Move Up, Move Down, Remove Library, OK and Cancel; validation rejects empty or duplicate nicknames and empty paths; OK saves through `LibraryTable::save`, updates the loaded bundle and Project Files tree, refreshes the catalog and shows `${KIPRJMOD}` substitution
- KiCad's installed default symbol library table is discovered automatically from standard Linux prefixes and `KICAD10_TEMPLATE_DIR`/`KICAD_TEMPLATE_DIR`/`KICAD_LIBRARY_DATA`/`APPDIR`, resolving `${KICAD10_SYMBOL_DIR}` to the sibling `symbols` directory (with a symbols-directory scan fallback). Default libraries merge as read-only defaults; project libraries shadow same-named defaults. A lightweight scanner indexes names, power flags and unit counts for the chooser, the app caches that index across catalog refreshes, and full definitions parse only when placed, compared or updated. Editing global/system tables and user/third-party global libraries stay out of scope
- Tools → Update Symbols from Library updates all or selected symbols with optional Value/Footprint updates and replaces embedded `lib_symbols` source entries in one undo step; Inspect → Compare Symbol with Library reports field, property, pin, graphic, power-flag and visibility differences with KiCad missing/disabled/removed messages and `No relevant differences detected.`; Tools → Bulk Edit Symbol Library Links groups links, validates against the catalog and applies links/embedded definitions atomically; Rescue Symbols and Remap Legacy Library Symbols remain disabled; Tools → Symbol Editor is enabled (UI-39)
- Tests cover manager validation/row movement/save/catalog/tree refresh, compare messages and update, update/compare/bulk-link GUI flows, preserved embedded source, stock table resolution, metadata scanning, lazy/cached defaults and placing/comparing/updating symbols from a default library without a project table; total workspace tests: 562

### Schematic annotation dialog — UI-20 complete
- Tools → Annotate Schematic opens the Annotate Schematic window with Scope (Entire schematic, Current sheet only, Selection), Order (X/Y), Options (Keep/Reset existing annotations, Regroup symbol units), Numbering (first free after start, sheet × 100, sheet × 1000), message area, Clear Annotation, Annotate and Close
- `annotate_with_options` and `clear_annotation` implement deterministic prefix/sheet-page/coordinate/UUID sorting, start/sheet numbering, keep/reset behavior, outside-scope reference reservation and `<prefix>?` clearing in one undo step; legacy `annotate()` is unchanged; dialog options persist in project `kaicad` settings; reused-sheet annotation instances and front-back annotation stay out of scope and Annotate Automatically remains disabled
- Tests cover sort/reset/keep/sheet numbering/scope/clear/undo and headless dialog labels, apply/clear and persisted option reload; total workspace tests: 558

### Schematic ERC, connectivity and interchange parity — UI-21 complete
- `run_connectivity_erc` builds a physical connectivity graph from wires, pins, labels, child-sheet pins, junctions and no-connect markers and evaluates 25 KiCad-keyed rules with KiCad default severities and messages, including the 12×12 electrical pin conflict matrix, signal/power driver rules, naming/grid/ground issues and annotation/duplicate checks
- `CONNECTIVITY_ERC_RULES` lists rule defaults and `apply_erc_severity_overrides` ignores or rewrites findings deterministically; Schematic Setup and Preferences edit every rule severity (Default, Warning, Error or Ignore), persisted under `kaicad.erc_severities`, and Exclude Marker persists marker keys under `kaicad.erc_exclusions`
- Label Properties offers 0/90/180/270 degree orientation as one undoable edit with save/reopen round-trip; symbol parsing handles `extends` inheritance, alternate pins, `power_global`, `PowerOut`, hide syntax and stock symbol library scanning; File → Export → Netlist writes the KiCad E-format netlist through `export_kicad_netlist`
- Remaining: KiCad embedded-symbol/library mismatch and simulation-model ERC providers, full bus unfolding/bus-net synthesis (closed by UI-26), directive/rule-area class resolution and `undefined_netclass` (closed by UI-27), net-name priority edge cases, excluded-marker comments, a user-editable conflict matrix and reused-sheet instances; total workspace tests: 578 (historical)

### Hierarchy sheet management — UI-22 complete
- Hierarchy child-sheet context menus offer Rename Sheet..., Move Up, Move Down and Delete Sheet; rename uses a Sheet name dialog with validation for empty, control-character, oversized and duplicate sibling names; delete asks for confirmation, removes the child and descendants plus their components, and keeps child files on disk
- `rename_sheet`, `delete_sheet` and `move_sheet` are atomic undoable document edits; sibling order normalizes the parent child list and saved sheet order; active-sheet history falls back to a surviving parent or root after deletion
- Tests cover document rename/delete/move validation, undo/redo, hierarchy save/reopen name and order, and headless rename/delete dialog labels, confirmation state and notices; total workspace tests: 580

### Sheet properties and targeted sheet creation — UI-23 complete
- Hierarchy child rows add Sheet Properties... with name, file, position X/Y and size W/H; `update_sheet_properties` validates names and relative unique file names, snaps position, is one undoable edit and round-trips through save/reopen
- `create_sheet_under` creates a child under an explicit parent; Add Child Sheet in the Hierarchy pane now uses the clicked row as parent instead of always the active sheet
- Tests cover property validation/undo/reopen, explicit-parent creation, headless Sheet Properties dialog labels/apply/error handling and targeted Add Child; total workspace tests: 585

### Buses, sheet graphics and bus-aware ERC — UI-25 complete
- `Sheet` buses, bus entries and sheet polyline/rectangle/circle/arc/text graphics parse, render and round-trip; GUI tools add continuous lines (`I`), two-click rectangles/circles, three-click start/end/midpoint arcs, wire-to-bus entries (`Z`) and text (`T`) with previews and Properties editing (stroke width, fill, text, rotation, font size)
- Buses, bus entries and sheet graphics can be selected, moved, copied/pasted and deleted; buses/entries follow the `wires` filter and app-local Graphics/Text flags gate sheet graphics without changing `SelectionFilter`
- `parse_bus_members` expands vector and group buses; bus labels no longer create signal nets or dangling errors; `net_not_bus_member` warns when wire labels at entries do not match a bus member; conflicting bus labels use `multiple_net_names`; wires ending at bus entries are not dangling while entries stay graphical
- Tests cover shape tools, selection/clipboard/style/text editing, headless keybinds/menus/filter/properties/paint, bus expansion, bus-label exclusion, memberships and conflicting names; total workspace tests: 603 (historical)

### Bus aliases, unfolding and bus-net synthesis — UI-26 complete
- `Sheet` gains `bus_aliases` with top-level `(bus_alias "USB" (members "DP" "DM"))` parse/write round-trip that preserves unknown children; hierarchy loading copies child aliases and reused sheet instances keep them
- Alias expansion resolves vector/group expressions with aliases inside braces (`{USB}`, `USB1{USB}`), nested expressions, quoted names and markup precedence (`MEM{D_{[1..2]} ~{LATCH}}` -> `MEM.D1`, `MEM.D2`, `MEM.LATCH`); cycles, invalid names and invalid/negative bounds are rejected and expansion is bounded at 1024 members; first definition in sheet order wins and disjoint definitions report `bus_definition_conflict`
- Bus ERC now has 29 KiCad-keyed rules with `bus_definition_conflict`, `bus_to_bus_conflict` and `bus_to_net_conflict`; `net_not_bus_member` is alias-aware, marks bus entries, suppresses global/power labels and warns for unlabeled buses
- Bus-net synthesis connects matching non-bus wire labels through bus entries for global/power labels across sheets and local/hierarchical labels per sheet; members without attached wires/pins/labels do not emit nets
- GUI document APIs add `active_bus_aliases`, `set_active_bus_aliases`, `bus_members_for_bus` and `unfold_bus_member`; unfolding places a bus entry, straight or L-shaped wire and local label in one undo step and arms Wire at the label to continue wiring. Studio wires `C` and the bus context menu to a member chooser, next canvas click placement, and Preferences/Schematic Setup has a Bus Alias Definitions editor; Bus Syntax Help and Help -> List Hotkeys document aliases and unfolding
- Tests cover parser alias round-trip, hierarchy/reused-sheet alias loading, alias/markup/nesting/cycle/conflict connectivity, 29-rule ERC, cross-sheet bus-net synthesis, GUI alias validation/history, unfold geometry/continuation/undo,   chooser/help/editor headless rendering and next-click placement; total workspace tests: 618 (historical)

### Directive labels, rule areas and class resolution — UI-27 complete
- `Sheet` gains `directive_labels` and `rule_areas`; `DirectiveLabel` keeps field pairs, rule-area flags and unknown source children, and `RuleArea` stores polygon points, stroke width/type/fill and preserved simulation/BOM/board/DNP flags
- Parser round-trips `directive_label`, legacy `netclass_flag` and `rule_area` (polyline and rectangle) with preserved effects/unknown nodes; `ProjectFile::netclass_names()` returns trimmed, sorted, unique project net classes
- `schematic::derive_class_assignments` resolves net classes from directives and rule-area borders to covered nets/wires/pins, and component classes from directives, rule-area coverage and `Component Class`/`ComponentClass` symbol properties, keyed by derived net/component UUID
- ERC adds `undefined_netclass` (30 total rules) and dangling directive-label checks; `run_connectivity_erc_with_netclasses` accepts project class names, and the GUI reads the loaded project table
- GUI document APIs and headless Studio wiring add Directive Label and Rule Area tools, placement, selection, move, copy/paste, delete, class/rule-area properties, rule-area filter and directive visibility controls, canvas rendering and menu actions
- Tests cover parser round-trip, project netclass listing, class derivation/coverage, 30-rule ERC, document editing/clipboard/visibility and headless app placement/properties/render/ERC; total workspace tests: 636 (historical at UI-27)
- Remaining: explicit precedence/override editing, schematic-to-PCB netclass transfer, class-driven colors/DRC, rule-area circle/arc shapes, rule-area effects on BOM/board/simulation beyond stored flags, tables and remaining graphic tool dialogs (UI-34 added the Net Navigator class-assignment inspector)

### Connectivity-safe drag, wire endpoint editing and junction normalization — UI-28 complete
- `SchematicDocument::drag_selected` moves selected components, wires, labels, junctions, no-connects and bus entries; connected wire points and unselected markers, labels, junctions and bus entries at selected pin or wire points move in the same undo step
- `SchematicDocument::set_selected_wire_endpoints` edits selected wire start/end points atomically, keeps middle points, rejects invalid or uncrossable inputs and adds one history entry
- Automatic junctions are normalized after wire placement, wire endpoint edits, connected drags, wire/no-connect deletion, no-connect placement/removal and wire moves: stale auto junctions are removed, missing auto junctions are added, and manual junctions plus user-deleted junction positions are preserved
- Studio pointer drag and `G` drag keep connected wires attached; `M` move keeps wires in place; wire Properties edits start X/Y and end X/Y; notices report connected drag and endpoint updates
- Tests cover component-pin drag with wire/label attachment, shared wire endpoint drag, auto junction removal/addition/delete protection, endpoint editing errors/undo and headless app drag/property rendering; total workspace tests: 645 (historical at UI-28)
- Remaining: whole wire segment drag, T-interior junction reshaping, drag preview of attached wires before commit, drag-net collision handling, bus/shape connectivity and hierarchy junction maintenance

### Wire vertex drag, split and 45-degree dogleg — UI-29 complete
- `SchematicDocument::move_selected_wire_vertex` moves one selected-wire vertex atomically, moves other wire endpoints and attached labels/directive labels/manual junctions/no-connects/bus entries at that point by the same delta, and normalizes automatic junctions; invalid or zero-length results fail without history
- Studio pointer drag on a selected wire vertex previews the moved vertex with grid snap (Shift bypasses) and commits on release in one undoable edit; attached objects update on commit
- `SchematicDocument::split_selected_wire` splits the selected wire into two same-style wires at a projected point with deterministic IDs and one undo step; Studio context menu adds Split Wire Here
- `SchematicDocument::dogleg_selected_wire` inserts one 45-degree plus orthogonal elbow into the selected wire segment nearest the cursor, keeps endpoints and normalizes junctions; Studio context menu adds 45° Dogleg Here
- Tests cover attached wire/marker/junction vertex moves, split style preservation/deterministic IDs/no-ops, dogleg angles/no-ops/undo, pointer vertex drag preview/commit/undo and headless split/dogleg action notices; total workspace tests: 662 (historical at UI-29)
- Remaining: drag-net collision handling, bus/shape connectivity and hierarchy junction maintenance (whole wire segment drag landed in UI-30; attached-wire/label live preview landed in UI-39; T-interior reshaping and multi-bend dogleg routing landed in UI-40)

### Whole wire segment drag with junction maintenance — UI-30 complete
- `SchematicDocument::move_selected_wire_segment` moves both endpoints of one selected-wire segment as one undoable edit, keeps neighboring wire segments attached, moves other wire endpoints and attached labels/directive labels/manual junctions/no-connects/bus entries at the moved endpoints, and normalizes automatic junctions; invalid, zero-length or no-op edits fail or add no history
- Studio pointer drag on a selected wire segment (not near a vertex) previews both moved segment endpoints with grid snap (Shift bypasses) and commits on release in one undoable edit; attached objects update on commit and manual/automatic junctions are maintained
- Tests cover segment endpoint/attachment/junction moves, zero-delta/no-op/error cases and undo, plus headless pointer segment drag preview/commit/undo with an attached label; total workspace tests: 674
- Remaining: drag-net collision handling, bus/shape connectivity and hierarchy junction maintenance (attached-wire/label live preview landed in UI-39; T-interior reshaping and multi-bend dogleg routing landed in UI-40)

### Field Show checkboxes and Symbol Properties dialog — UI-31 complete
- `SchematicDocument::apply_selected_component_field_dialog` applies field value and visibility edits atomically in one undo step, validates Reference edits, creates a placement for explicit visibility changes, rejects missing fields without changes and treats no-op edits as no history
- Properties field rows show a Show checkbox for Reference, Value, Footprint and custom fields; changing it hides or shows that field immediately with one undo step
- Pressing `E` or choosing Properties... in the symbol context menu opens a Symbol Properties window with Name/Value/Show columns, OK/Cancel, Enter-to-apply and inline validation errors; edits commit in one undo step and selection changes close the dialog
- The canvas renders visible custom fields and keeps hidden Reference, Value, Footprint and custom fields hidden unless View → Show Hidden Fields is on; shown hidden fields use the hidden-field color
- Tests cover atomic value/visibility edits, validation/no-op/undo, dialog rendering/apply/undo, hidden and shown field rendering and Show Hidden Fields; total workspace tests: 676
- Remaining after UI-31 (dialog add/remove, H/V alignment and general/attribute controls landed in UI-32; Show Name/Italic/Bold and custom-field renaming landed in UI-35; direct field dragging landed in UI-39): modal U/V/F dialogs and a full field autoplace dialog

### KiCad-style Symbol Properties dialog — UI-32 complete
- `SchematicDocument::apply_selected_component_properties_dialog` applies field order, values, Show visibility and H/V alignment, custom-field add/remove, unit/body style, angle, mirror, pin-number/name visibility and five exclusion attributes atomically in one undo step, validates Reference and unique field names, rejects mandatory-field removal without changes and treats no-op edits as no history
- Pressing `E` or choosing Properties... opens a resizable KiCad-style Symbol Properties window with General, Pin Functions and Embedded Files tabs, the Name/Value/Show/Show Name/H Align/V Align/Italic/Bold fields grid, add/up/down/delete custom rows, Unit/Body style/Angle/Mirror and pin-visibility controls, five exclusion attributes, a Pin Functions table, read-only Library link, simulation/action buttons and Cancel/OK; errors show inline and selection changes close the dialog
- Tests cover dialog field add/reorder/remove, H/V alignment, unit/body style, validation/no-op/undo, tabs/page labels, pin rows and attributes; total workspace tests: 681
- Remaining (Show Name/Italic/Bold and custom-field renaming landed in UI-35; embedded-file management, Edit Symbol/Edit Library Symbol and direct field dragging landed in UI-39; pin-function assignment editing and the Simulation Model dialog landed in UI-40): modal U/V/F dialogs and a full field autoplace dialog

### Footprint chooser and schematic color themes — UI-33 complete
- `FootprintCatalog` resolves project `fp-lib-table`, user global KiCad and installed stock footprint tables, follows included `Table` entries with a depth limit, expands `${KIPRJMOD}`/environment variables, lets project libraries shadow user/stock libraries, reports missing/disabled tables as warnings and lazily reads `.kicad_mod` metadata, numbered copper-pad pin counts and multi-layer previews
- The Symbol Properties General-tab Footprint row shows a library book button while selected; it opens a modal Footprint Chooser with wildcard/substring search, library list, virtualized footprint list, preview/details, "Filter by pin count (N)" matching KiCad `GetNumberedPadCount`, "Apply footprint filters (patterns)" from `ki_fp_filters`, double-click/Enter/OK accept and Cancel/Escape close
- Choosing a footprint writes only the Footprint field in the still-open Symbol Properties dialog; OK commits atomically with undo and Cancel discards the choice
- Schematic color themes cover 37 KiCad color slots with built-in KiCad Default and KiCad Classic palettes, discovered installed KiCad theme JSON (read-only, CSS `rgb()`/`rgba()`) and editable KaiCad themes saved under `~/.config/kaicad/colors` (or XDG config); Preferences/Schematic Setup list themes, create copies via New Theme..., auto-save color-picker edits, and persist `kaicad.schematic_theme` in `.kicad_pro`; canvas drawing uses the active palette
- Tests cover library table resolution/shadowing/includes/disabled entries, metadata/pin counts/previews, filters/search, chooser rendering, window resizing and applying into the dialog with undo, theme parsing/saving/collision handling, theme rendering, new-theme errors and project persistence; total workspace tests: 702
- Remaining: standalone Assign Footprints/CvPcb-style batch tool, auto-association/equ files, footprint library editor/management, non-schematic theme color editing and theme import/export UI

## 🎯 KiCad porting priorities

KaiCad's active work is porting the KiCad tools in the priority order below.
Finish earlier tools before starting later ones, except for shared plumbing
(project model, library tables, file interchange) needed by the active tool.
Gap inventories: [schematic comparison](SCHEMATIC_EDITOR_COMPARISON.md),
[PCB comparison](PCB_EDITOR_COMPARISON.md),
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md),
[editor parity plan](EDITOR_PARITY_PLAN.md) and
[schematic porting roadmap](SCHEMATIC_EDITOR_ROADMAP.md).

### 1. Launcher (Project Manager)

Current: KiCad 10.99 Project Manager shell with original launcher assets,
New/Open Project validation via native OS file dialogs, persistent recent
projects, a `ProjectBundle`-backed Project Files tree, connected schematic
opening and dirty-document prompts. The launcher window title follows the
loaded project, its status bar shows the project summary and KiCad-style
`Project:` path field, Help → List Hotkeys lists launcher shortcuts, and
Preferences → Manage Symbol Libraries opens the project symbol library table.
All eight KiCad row shortcuts are bound; rows without a tool yet show a notice.
Other launcher rows stay disabled until their tool exists.
This increment adds a KiCad template selector with user/system template discovery
and basename/subdirectory rename rules, a bounded EAGLE XML schematic importer
(parts and first gate instances only; no nets or boards), a `.kicad_jobset`
create/open/edit/save window with `open_jobsets` persistence in `.kicad_prl`
(no job runner), and git-backed `.history` snapshots, save tags and restore
with backup directories (the shell calls the `git` command). The new module
tests and the rest of the workspace pass `cargo test --workspace` (735 tests),
`cargo fmt --check` passes, and `cargo clippy --workspace --all-targets` reports
only one existing `type_complexity` warning in `app.rs`. The GUI flows have not
been clicked through by hand in a window.

- [x] Port launcher shell: six menu families, New/Open toolbar, Project Files pane, eight original-icon rows and status bar
- [x] New Project folder/extension rules, no-overwrite validation and bounded Open Project JSON validation
- [x] Persistent ten-entry `.kicad_pro` Open Recent/Clear Recent Projects history
- [x] Preserve command-line document paths opening an editor directly
- [x] Load the opened project tree: root/child schematics, board, project settings and library tables (`ProjectBundle`, M5)
- [x] Open connected schematic and board documents from the launcher and project tree and prompt on dirty documents before switch, close and exit
- [x] Native file picker for New/Open Project and schematic/board open/save
- [x] Backup/autosave and persistent per-project display settings (sibling `.bak`, hidden autosave snapshot, `kaicad` key in `.kicad_pro`; general project-settings UI remains open)
- [x] Launcher completion slice: project-name window title, status-bar summary and `Project:` path fields, Help → List Hotkeys window, Preferences → Manage Symbol Libraries for the loaded project, and KiCad shortcuts for all eight tool rows
- [x] Project template selector and template copy (discover `KICAD_USER_TEMPLATE_DIR`/installed roots, seed the default template, copy with basename and subdirectory rename rules, skip metadata/git/backups/caches/locks); start-wizard extras and import/downgrade/archive remain open
- [x] EAGLE XML schematic import slice (parts and first gate instances become boxed schematic components in a new sibling `.kicad_pro`; nets, wires, boards and other third-party importers remain open)
- [x] `.kicad_jobset` create/open/edit/save window (static KiCad job type catalog, add/remove/reorder jobs, output folder/archive editing, unknown types preserved, `open_jobsets` stored in `.kicad_prl`); job execution/runner, destinations and CLI jobset commands remain open
- [x] Git-backed local history slice (`.history` snapshots, `Save_<type>_N`/`Last_Save_<type>` tags, restore with `_restore_backup_*` backup folder, snapshot hooks on create/save/close/quit/manual); Git Commit pane, diff/merge and version-control UI remain open
- [ ] Enable the remaining launcher rows as their tools land: symbol editor, footprint editor, Gerber viewer, calculator tools, drawing sheet editor, plugins (schematic and PCB editor rows are enabled)

### 2. Schematic editor

Current: schematic-only Studio shell with KiCad schematic toolbar assets and
an eight-menu KiCad schematic menu bar matching `eeschema/menubar.cpp`;
stacked left dock (Net Navigator hidden by default, Schematic Hierarchy,
Properties, automatic Selection Filter), Search bottom pane, top Current
variant/Override locks controls, bottom selected-object message panel,
KiCad-style status fields, KiCad-formatted title and Help → List Hotkeys;
root-sheet selection by parsed symbol body/pin geometry and by UUID for wires,
junctions, no-connects and labels; Shift/Ctrl additive and rectangle
multi-selection, Select All/Unselect, Cut/Copy/Paste/Duplicate with fresh
UUIDs, annotation and Find select-and-center; parsed symbol arcs/text, pin
decorations, Reference/Value/system fields with KiCad effective
placement/rotation/font-size/justification typography and read-only
child-sheet sheet-pin labels; atomic Reference/Value/Footprint/custom field
editing and add/remove, component pointer drag/rotate/mirror/delete and M/G
click-to-move (dragging a selected root-sheet object previews and commits one
grid-snapped move; Shift bypasses snap) with KiCad instance records preserved;
placement/deletion of wires, junctions, no-connects and local/global labels,
continuous wire chains with free/90°/45° line modes, pin/wire/junction snapping,
automatic T junctions, zoom-scaled millimetre text, Linux/non-mac KiCad
keybinds for supported commands, arrow-key keyboard cursor and shared
undo/redo. Unsupported toolbar and menu actions are visible but disabled; top-bar actions cover Revert, KiCad E-format netlist and CSV BOM export, component attribute toggles, annotation increment, interactive delete, hidden pins, ERC marker visibility/navigation/persistent exclusions, ERC rule severities, child-sheet properties/rename/delete/sibling reorder and row-targeted child creation, Preferences/Schematic Setup display controls and schematic color themes, the Symbol Properties Footprint chooser, Bus Syntax Help and Help links. For
the full source-level inventory beyond the editor, see the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

- [x] Real symbol fidelity and hit testing (roadmap M1): parsed rectangle/polyline/circle/arc graphics, symbol text, pin names/numbers, pin decorations and Reference/Value field placement/font/rotation/justify render; nested unit/body-style context and body/pin-aware hit testing work on parsed geometry, with placeholder fallback for unresolved symbols. Bezier graphics and exact pin-decoration shapes remain unconverted; hidden power pins and alternate pins are parsed for connectivity
- [x] Component transforms, deletion and Reference editing (M2 slice): arrow-key/API move of selected root-sheet objects with property placements, CCW/CW rotate and horizontal/vertical mirror with layout preserved, component deletion removing preserved instance records while keeping `lib_symbols`, and atomic Reference/Value/Footprint edits that rewrite per-symbol and legacy instance references; UI-15 later changed arrow keys to a keyboard cursor and added M/G click-to-move
- [x] Schematic menus and dock panels (UI-9; extended by UI-14): eight source-accurate KiCad schematic menus with Open Recent, Import/Export, Attributes, Variants, External Plugins, Set Language and standard Help entries; supported commands enabled and the rest disabled; View → Panels lists Properties, Version Control, Search, Hierarchy Navigator, Net Navigator, Design Blocks and Remote Symbols; UI-14 added Net Navigator, the ERC window, Symbol Fields Table, find/replace and more enabled commands; Search is a bottom pane toggled by `Ctrl+G`; Schematic Hierarchy uses `Ctrl+H`; Selection Filter shows automatically with Schematic Hierarchy/Net Navigator or Properties; Search filters symbols and active-sheet labels and selects results; Selection Filter limits which object types the Select tool hits; Schematic Hierarchy shows loaded sheets, switches/creates sheets and syncs pins; UI-15 moved Properties into the stacked left dock, expanded Selection Filter to 11 KiCad checkboxes, added status/message panels/title and switched to Linux/non-mac KiCad keybinds
- [x] KiCad-style Properties grid and Hierarchy tree (UI-17): captions and two-column categories for symbol, wire, label, junction, no-connect and multi-selection objects; inline field edit/add, right-click field style popup and label text edit; tree rows with page numbers, expand/collapse, open-sheet click and net highlight
- [x] Schematic top-bar actions (UI-18): Revert, KiCad netlist and CSV BOM export, component attribute toggles, annotation increment, interactive delete, hidden pins, ERC marker display/navigation (persistent exclusions and rule severities added in UI-21), Preferences/Schematic Setup display controls, Bus Syntax Help and Help links
- [x] Schematic library management (UI-19): project `sym-lib-table` editor with validation, status and `${KIPRJMOD}` substitution; update symbols from library; compare symbol with library; bulk edit symbol library links with embedded catalog definitions
- [x] Schematic annotation dialog (UI-20): scope, X/Y order, keep/reset options, start/sheet×100/sheet×1000 numbering, message area and clear annotation with persisted options
- [x] Schematic ERC and connectivity parity (UI-21): KiCad rule IDs/default severities/messages, 12×12 pin-conflict matrix, driver rules, persisted rule severities and marker exclusions, editable label orientation and KiCad E-format netlist export
- [x] Hierarchy sheet management (UI-22): child-sheet rename dialog, confirmed delete with descendants, sibling move up/down, undo/redo and save/reopen name/order round-trip
- [x] Sheet properties and targeted creation (UI-23): Sheet Properties dialog edits name/file/position/size undoably and Add Child Sheet targets the clicked hierarchy row
- [x] Pointer drag-to-move (UI-10): dragging the currently selected root-sheet object previews with 1.27 mm grid snap (Shift bypasses), commits one undoable edit on release and cancels on Esc; dragging elsewhere still pans the canvas
- [x] Multi-selection, clipboard and custom fields (UI-11): Shift/Ctrl additive selection, Rectangle box selection, Select All/Unselect, multi-object move/delete, Cut/Copy/Paste/Duplicate with fresh deterministic UUIDs and custom field add/edit/remove
- [x] Wire snapping, automatic junctions and line modes (UI-12): pin/wire-endpoint/junction snapping, automatic T junctions, free/90°/45° wire modes and Shift bypass
- [x] Annotation, Find and zoom-to-selection (UI-13): prefix-based annotation preserving unique references, Find pane focus with Enter/click select-and-center and Zoom to Selected Objects
- [x] Property text placement follow-up: Reference/Value fields render at parsed positions with effective rotation/justification under symbol transforms, font-size scaling and bounds fallback
- [x] Whole wire segment drag with junction maintenance (UI-30): selected wire segments drag with live preview; both endpoints, attached wires/labels/manual junctions/no-connects/bus entries move on commit and automatic junctions normalize (remaining: drag-net collision handling; attached-wire live preview landed in UI-39; T-interior reshaping and multi-bend dogleg routing landed in UI-40)
- [x] Field Show checkboxes and Symbol Properties dialog (UI-31): Properties has a Show checkbox on every symbol field, and `E` or Properties... opens a dialog that edits values and visibility atomically (remaining: modal U/V/F dialogs; direct field dragging landed in UI-39)
- [x] KiCad-style Symbol Properties dialog (UI-32): `E`/Properties... opens KiCad 10-style General/Pin Functions/Embedded Files tabs with fields grid, add/reorder/delete custom fields, H/V alignment, unit/body style, angle, mirror, pin visibility, attributes and action bar, applied in one undo step (remaining: U/V/F dialogs; Show Name/Italic/Bold, existing-field rename, embedded files, Edit Symbol/Edit Library Symbol and direct field dragging landed in UI-35/UI-39; pin-function editing and the Simulation Model dialog landed in UI-40)
- [x] Lasso selection, design-class inspector and board switching (UI-34): `Lasso` selection mode draws a freehand polygon drag on the schematic canvas and selects fully enclosed objects with the active filter in `SchematicDocument::select_in_polygon`; the Net Navigator adds an expandable class-assignment inspector that lists nets and symbols with derived net/component classes and selects or highlights them on click; Tools → Switch to PCB Editor opens the project board (or a sibling `.kicad_pcb`, else a new blank board) instead of reporting a schematic-only build
- [x] Embedded PNG images: `(image ...)` objects parse, write, render with cached textures at 300 DPI, rotate and scale, export base64 data and round-trip through right-click Copy/Paste too. Place → Place Images opens a PNG picker, embeds the file at the page centre and selects it; Properties edits the scale and orientation, Delete removes it, and the Graphics selection filter controls hit testing. Tests: 744 passing workspace tests.
- [x] Persistent groups, object arrays, unit regrouping, top-level sheets and hierarchy drag reorder: `(group "name" (uuid ...) (members ...))` parses, writes and round-trips as `SheetGroup` on each sheet; Group Items and Ungroup Items toolbar actions group the selection, clicking any member selects the whole group, and deleting members removes them from groups. Edit → Create Array... duplicates the selection in a rows by columns grid with fresh UUIDs in one undo step. Annotate Schematic enables "Regroup symbol units" so distinct units of one multi-unit symbol share a reference. The Hierarchy root context menu has Add Top-Level Sheet, and dragging a hierarchy row onto a sibling reorders child sheets with undo. Tests: 753 passing workspace tests.
- [x] Text tables and sheet page numbers: `(table ...)` objects parse, render, round-trip and edit through `SheetGraphic::Table` with column widths, row heights, cells, spans, rotation, font size and border/separator flags. Draw → Draw Tables places a 2 by 2 table with one click; Properties edits cells as tab-separated rows and supports undo/redo, selection, move, copy/paste and delete. Child sheets save and load explicit page numbers through `(instances ...)`; Edit → Edit Sheet Page Number and the Hierarchy context menu set or clear a page, and hierarchy labels plus sheet-based annotation numbering use the explicit pages. Tests: 748 passing workspace tests.
- [x] Pin selection, text boxes and Bezier curves: selecting the body of a symbol and then clicking one of its pins selects that pin when the Pins filter is on; Properties and the message panel show its component, number, name, type and position, the pin is highlighted on the canvas, and Delete does not remove the symbol. Sheet text boxes parse, render, edit and round-trip through `(text_box ...)` with stroke, fill, font size, size and rotation, placed with a two-click tool. Four-point cubic Bezier curves parse, render, edit, select, move and round-trip through `(bezier ...)` with a four-click tool. Tests: 743 passing workspace tests.
- [x] Search, Symbol Fields Table, Page Settings, align/distribute and junction wire breaks: Search and Find support Match case, Whole words, Wildcards, Regex and All sheets options over symbols and labels on every loaded sheet, with Find Next/Previous cycling and cross-sheet selection; Find and Replace applies literal replace-all to component fields and labels on every sheet. The Symbol Fields Table shows Value, Footprint and every custom field as editable columns, sorts by any column, groups rows by any field, library or sheet, toggles columns with the Columns menu, keeps edits in a persistent buffer, applies them in one undoable edit and exports CSV. Page Settings edits the active sheet file's paper size and title/date/revision/company and Comments 1 through 9 with undo and round-trip. Edit → Align/Distribute aligns two or more selected objects to left/center/right/top/middle/bottom or spaces three or more evenly along either axis in one undo step. New automatic and manual junctions split crossed wires into same-style pieces, like KiCad's `BreakSegments`. Tests: 741 passing workspace tests.
- [x] Footprint chooser and schematic color themes (UI-33): the Symbol Properties General-tab Footprint book button opens a searchable Footprint Chooser backed by project/user/installed KiCad footprint tables with library, pin-count and `ki_fp_filters` filters, metadata/multi-layer preview and atomic dialog OK/undo; Preferences/Schematic Setup select built-in, installed KiCad (read-only) or editable KaiCad schematic color themes persisted as `kaicad.schematic_theme` (remaining: standalone Assign Footprints/CvPcb batch tool, footprint library editor, non-schematic theme editing and theme import/export)
- [x] Field style flags and custom-field renaming (UI-35): Symbol Properties edits Show Name, Italic and Bold with save/reopen round-trip; custom fields can be renamed in the dialog while core fields stay protected; Show Name renders `Name: value` and Italic/Bold style the text
- [x] Schematic SVG/PDF plot (UI-36): File → Plot writes the current sheet to SVG or PDF with frame, title block, child sheets, components, sheet graphics, labels, buses, wires, junctions and no-connects; SVG embeds PNG images and PDF uses a placeholder box
- [x] Schematic compare with file and local history (UI-37): File → Compare Schematic with File and with Local History open a summary window with added/removed symbols, changed fields and object counts; local history compares a Git snapshot file without changing the open schematic
- [x] Sheet pin editing in Sheet Properties (UI-38): Sheet Properties lists child-sheet pins and edits each pin's name, electrical type and X/Y position in the same undo step as other sheet edits, with save/reopen round-trip. Tests: 795 passing workspace tests.

### Symbol editor, embedded files, field dragging and drag preview — UI-39 complete
- `symbol_editor.rs` adds library listing for the project `sym-lib-table` and project-folder `.kicad_sym` files, a `SymbolEditorState` with open/new/rename/delete/pin edits/save, validation for names, fields, pin numbers, positions and lengths, and embedded-file reading with MIME-type guesses
- Tools → Symbol Editor and the Symbol Properties Edit Symbol/Edit Library Symbol buttons open the Symbol Editor window: library picker, symbol search/list, fields grid with add/delete, pins grid with number/name/electrical type/angle/X/Y/length/visibility and add/delete, graphics add/delete for rectangle, circle, line and text with geometry edits, and embedded-file add/delete
- `kicad-parser` gains `write_symbol_library`, `write_symbol_library_with_source` and `save_symbol_library`: unchanged root and symbol source nodes stay verbatim, changed symbols are rewritten from the typed model, removed symbols are dropped and an existing file gets a sibling `.kicad_sym.bak` copy
- `core::Symbol` gains typed `embedded_files`; the `.kicad_sym` parser reads `(embedded_files (file ... (type ...) (data ...)))` and the writer writes it back; the Symbol Properties Embedded Files tab adds files from disk, removes them and commits them with the other dialog edits in one undo step and one undo history entry
- Field text hit testing uses field value, show-name, font size, rotation and justification; clicking a field selects its symbol and dragging a field moves only that field with grid snap (Shift bypasses), live preview and one undo step
- Connected drag renders a live preview from a temporary dragged document, so attached wire ends, labels, junctions, markers and bus entries move on screen before release; the original document and its undo history stay unchanged until commit
- Tests cover library read/write round-trip and source preservation, backup and symbol removal, embedded files parse/write/dialog apply/undo, Symbol Editor state operations and window labels, field hit testing/drag/undo and drag preview; total workspace tests: 806 (historical at UI-39)

### Pin functions, Simulation Model, multi-bend dogleg, T reshaping and Symbol Editor preview/validation — UI-40 complete
- The Symbol Properties Pin Functions tab is editable: Base Name text, Alternate Assignment combo of the symbol pin alternates, Electrical Type and Graphic Style combos; OK writes base name, electrical type and graphic style to the embedded symbol and the chosen alternate to the placed component pin in the same undoable dialog edit. Pin alternates now write back as `(alternate "name" type graphic)` and round-trip.
- Simulation Model... opens a Simulation Model window that edits `Sim.Device`, `Sim.Type`, `Sim.Pins`, `Sim.Params`, `Sim.Library` and `Sim.Name`; its values join the still-open Symbol Properties field rows so OK commits them with the other dialog edits in one undo step and Cancel discards them. No SPICE simulation engine is included and these are legacy Sim.* fields, not KiCad 10's native simulation-model node.
- `SchematicDocument::dogleg_selected_wire_multi` inserts a symmetric two-bend 45-degree route (two equal 45-degree bends and a straight middle leg) into a non-octilinear selected wire segment; the wire context menu adds Multi-Bend Dogleg Here.
- Moving a wire vertex or segment whose endpoint lies on another wire's segment interior breaks that through-wire at the old point and moves the shared point with the drag, so T connections reshape with automatic junctions normalized.
- The Symbol Editor adds a live Preview box that draws rectangles, polylines, circles, arcs, text, pins, pin names and pin numbers, and lists Validation findings: errors (duplicate or missing names, fields, pin numbers, invalid positions or lengths) block save; warnings (no pins, no graphics, empty alternate names) do not.
- Tests cover two-bend geometry/no-op/undo, T-interior reshaping/junction cleanup, pin writer alternates, pin-function dialog editing/alternate/undo, Simulation Model fields/undo, preview bounds/arc sampling, library issue listing and Symbol Editor window labels; total workspace tests: 813

### Remaining small gaps, plotting formats, global libraries and Symbol Editor depth — UI-41 complete
- Sheet Properties adds and removes child-sheet pins in the same undoable sheet edit; modal `U`/`V`/`F` field dialogs edit the selected symbol's Reference/Value/Footprint and commit through the atomic field path (Enter/OK) or discard (Escape/Cancel)
- Generate Bill of Materials uses persisted built-in/custom column choices and optional grouping of identical rows with comma-merged references; column and grouping settings live under project `kaicad` settings
- ERC pin-conflict matrix pair overrides (Warning/Error/Critical/Ignore) edit in Preferences/Schematic Setup and persist under `kaicad.erc_pin_conflicts`; `run_connectivity_erc_with_options` applies them
- Net-class precedence edits in Preferences/Schematic Setup; Update PCB from Schematic transfers schematic net-class membership to the board with that precedence, creates missing classes without limits and keeps board membership for unclassed nets
- File → Plot supports SVG, PDF, PostScript and HPGL and can plot all loaded sheets as a bundle into a folder; duplicate sheet file stems get numeric suffixes
- Manage Symbol Libraries opens a Global Libraries... editor that saves a user global table at `kaicad/global-sym-lib-table`; the catalog resolves project libraries, then user global libraries, then installed read-only defaults
- Symbol Editor edits pin and graphic unit/body style, graphic stroke width and fill, polyline points (add/remove/modify) and arc start/mid/end points
- Tests cover pin conflict overrides, BOM columns/grouping, sheet-pin add/remove, modal U/V/F field dialogs, PostScript/HPGL and bundle plotting, global library loading/project shadowing, net-class precedence transfer and Symbol Editor unit/body-style/geometry round-trip; total workspace tests at UI-41: 819

### Cross-probing, unified open, derived symbols, system table, drag semantics, Print and side-by-side compare — UI-42 complete
- Opening a schematic attaches the sibling `.kicad_pro` and sibling `.kicad_pcb` when clean; opening a board attaches the sibling project and `.kicad_sch` when clean
- Persisted `kaicad.cross_probing` (default on) syncs schematic component reference to board footprint selection and schematic highlighted net to board net selection, and board footprint/track/via/zone selection back to schematic selection/highlighted net
- Symbol Editor derives symbols with `(extends "Base")` properties only and validates self/missing/cyclic bases (pin/graphic edits on derived symbols are not saved); Manage Symbol Libraries edits the user system table at the config `system-sym-lib-table` with project > global > system > defaults precedence
- Selected pin drag moves the parent symbol; connected drags paint non-blocking net-collision/disconnection markers
- File → Print prompts for a printer command (`KAICAD_PRINT_COMMAND` or `lp`), plots the current sheet to PDF and pipes bytes to `sh -c <command>`; Compare Schematic shows Current and Compared canvases side by side
- Tests cover derived-symbol round-trip, system/global precedence, pin drag and collision markers, sibling open, two-way selection cross-probe, Print dialog/PDF piping and side-by-side compare; total workspace tests: 826 (historical)

### Back annotation, footprint links, symbol change/rescue/remap and compare depth — UI-43 complete
- Board footprints model the KiCad `(path ...)` link; forward annotation writes and matches it first and updates renamed footprint references. Tools → Update Schematic from PCB copies board references and values back into the schematic as one undo step; invalid or duplicate references are skipped and reported
- Tools → Change Symbols replaces selected or all symbols from the catalog; Rescue Symbols copies unresolved embedded symbols to `<project>/rescue.kicad_sym`, adds a `Rescue` table entry and remaps the links; Remap Legacy Library Symbols remaps unresolved links that match one catalog symbol by local name; Update Symbols from Library and Bulk Edit Links remain the sync path
- Compare Schematic adds netlist comparison lines (nets and pins) and red/green/amber geometric highlight overlays for added, removed and changed root-sheet objects on the side-by-side canvases
- Tests cover footprint path round-trip, path-linked forward/back annotation, change/rescue/remap helpers and commands, netlist/geometry compare and menu enablement; total workspace tests: 836 at that point

### Annotation fields and forward options — UI-44 complete
- Tools → Update Schematic from PCB also copies a board footprint `Library:Name` link into the schematic `Footprint` field and updates existing symbol fields that match board footprint `(property ...)` fields (missing symbol fields are not created); the report counts footprint and field changes
- Tools → Update PCB from Schematic (`F8`) opens an options dialog with re-link-by-reference and delete-unlinked-footprints checkboxes; both options persist under project `kaicad` settings
- `kicad_parser::footprint_property_fields` reads named preserved footprint properties; tests cover the parser helper, footprint/field back annotation, relink/delete options and the dialog command; total workspace tests: 840
- [ ] Remaining annotation and compare: SDF compare remains open (project net-class patterns and explicit assignments landed in UI-47; geographic re-annotation, KiCad's timestamp link file and pad-net/track back annotation landed in UI-46)

### Geographic re-annotation, CMP link file and net-name back annotation — UI-46 complete
- PCB Editor Tools → Geographical Reannotate... sorts footprints by position within each reference prefix with row/column order, grid and start number, as one undoable edit; `pcb::reannotate_geographically` exposes the rule
- KiCad `.cmp` footprint-association files export from PCB Editor File and schematic File → Export → Footprint Associations and import through schematic File → Import → Footprint Assignments; matching uses the timestamp path link first and reference second, updating the Footprint field in one undo step
- Back annotation renames schematic net labels from agreeing board pad or touching track/via net names; conflicting names, nets without labels and invalid names are skipped and reported
- Tests cover position ordering, CMP export/parse/import, duplicate and missing records, pad-net label renaming, the geographic window and the CMP commands; total workspace tests: 851

### Project net-class patterns and explicit assignments — UI-47 complete
- Schematic Setup/Preferences edits project net-class patterns (`*`/`?` wildcards) and explicit net-to-class assignments as rows; values persist in `.kicad_pro` `net_settings.netclass_patterns` and `net_settings.netclass_assignments` (list form) without discarding other project settings
- `ProjectFile::netclass_patterns`, `netclass_assignments`, `set_netclass_patterns`, `set_netclass_assignments` and `wildcard_match` expose normalized read/write helpers; `net_classes_for` uses the same parsed data
- Update PCB from Schematic applies project patterns and explicit assignments to board nets as part of the same undoable edit; matching nets join every assigned or matching class, missing classes are created without limits and existing memberships stay
- Tests cover parser round-trip/normalization/wildcards, forward-annotation constraint application and idempotence, and project load/persist headlessly; total workspace tests: 854

### Field creation, removal preview, net-class limits and all-sheet compare — UI-45 complete
- Tools → Update Schematic from PCB creates missing symbol fields from board footprint `(property ...)` fields with a derived text placement and reports created fields separately from updated fields
- The Update PCB from Schematic dialog previews `Footprints to delete` and lists unlinked references; the unlinked list uses all schematic components, so a component whose symbol cannot be resolved keeps its board footprint
- Forward annotation copies clearance, track width, via and differential-pair limits from project `net_settings.classes` into matching board net classes without replacing members; `ProjectFile::net_class_limits` exposes the parsed limits
- Compare Schematic geometry covers every sheet plus sheet graphics, directive labels and sheet pins; the compare window has a Sheet selector and draws overlays only for the chosen sheet
- Tests cover footprint property reading, net-class limits, the unlinked preview, field creation, child-sheet/graphic geometry and the dialog preview; total workspace tests: 844
- [ ] Core object editing remaining (roadmap M2 / parity M2–M3): general object property dialogs (lasso and pin selection landed in UI-34; T-interior connection handling landed in UI-40)
- [x] Project-library symbol/power placement (UI-14): `sym-lib-table`/local `.kicad_sym` catalog and chooser with unit/body-style selection, embedded `lib_symbols`, deterministic references and power symbols
- [x] Forward annotation (Update PCB from Schematic): Tools → Update PCB from Schematic... (`F8`) updates the project board from the derived netlist. It matches board footprints by reference designator, creates missing footprints from the `Footprint` field through the project/user/stock footprint catalog and a 10 mm grid near the origin, updates Value and changed footprint geometry while keeping placement, and clears and reassigns pad nets from schematic nets with name-matched board nets. Symbols excluded from the board are skipped; missing library footprints, symbols without a footprint field, unmatched pins and unlinked board footprints are reported but not deleted. Changes are one undoable board edit and stay unsaved until the board is saved. Tests: 762 passing workspace tests at that point (footprint path links and back annotation landed in UI-43; the options dialog landed in UI-44).
- [x] Schematic grid drawing and visibility: the schematic dot grid stays visible at the fit view and when zoomed out a little; dots hide only when they would be under 3 px apart. The grid is drawn as one mesh over the whole viewport, so it no longer appears only when zoomed in or fills from left to right. Show Grid, the Preferences checkbox and the saved `kaicad.show_schematic_grid` setting control the schematic grid separately from the board grid.
- [x] KiCad-style board outline and DRC rules (mesh_hand follow-up): the board importer adds footprint Edge.Cuts shapes to the outline edge graph, so open footprint edges can close gaps and export writes footprint edges once without duplicates. Project Default/named netclass clearances, explicit assignments and wildcard patterns load into board DRC rules on project and direct board opens. DRC uses bounding-box and zone-edge-grid broad phase, KiCad's 0.5 µm tolerance, and through-hole pad `remove_unused_layers` handling. Standard footprint fields/metadata stay source-preserved without conversion warnings. Release DRC on mesh_hand: 4.6 s to 0.08 s, 786 to 0 errors, import warnings 282 to 12. Tests: 769 passing workspace tests.
- [x] KiCad copper-to-edge clearance: `.kicad_pro` `min_copper_edge_clearance` loads into `DrcRules` and is editable in Studio's board-rules window. DRC checks tracks, arcs, vias, pads and zone fills against the board outline with a 1 mm edge-grid broad phase; zone pouring insets fills by the same clearance. Non-plated through-hole pads carry no copper, edge-connector pads are skipped by the edge rule, and board-edge arcs are sampled below 0.25 µm chord error so curved outlines do not cause false edge violations. Tests: 772 passing workspace tests.
- [x] Board ratsnest: `pcb::build_ratsnest` groups same-net pads, tracks, arcs, vias and zone fills into clusters that touch on a shared copper layer, then adds one line per missing connection from a shortest spanning tree over preferred anchors (pads, vias, track ends, zone fills). Zone fill touches use a 1 mm edge grid. Studio draws the ratsnest on the 2D board, shows the unconnected count in Board summary, recomputes it after board edits, and has a Show ratsnest checkbox persisted as `kaicad.show_ratsnest`. On the mesh_hand board (83 nets, 317 pads, 627 tracks, 204 vias, 6 zones) it reports 0 unconnected lines in about 65 ms. Tests: 778 passing workspace tests.
- [x] Reused-sheet annotation instances and per-path reference tables: symbols parse and write `(instances (project ... (path ... (reference ...) (unit ...))))` as `Component::instance_references`, and sheet symbols parse and write per-parent-path `(instances ... (page ...))` tables as `Sheet::instance_pages`. Hierarchy loading picks the reference for each sheet path; annotation, clear, increment, Properties, Symbol Properties and Symbol Fields Table reference edits keep the path entry in sync; shared child files merge every instance's reference and page records on hierarchy and bundle save. Tests: 757 passing workspace tests.
- [ ] Symbol editor/browser refinements (Symbol Editor preview canvas/validation landed in UI-40; unit/body-style editing, polyline/arc/style geometry and user global table editing landed in UI-41; derived symbols and user system table editing landed in UI-42; Change Symbols, Rescue Symbols, Remap Legacy Library Symbols and back annotation landed in UI-43; a full library browser and footprint library sync remain)
- [x] Connectivity-safe drag and wire endpoint editing (UI-28): pointer/G connected drag keeps attached wire ends and markers, M move keeps wires in place, wire start/end editing updates connections, and automatic junctions normalize after edits
- [x] Wire vertex drag, split and 45-degree dogleg (UI-29): selected wire vertices drag with live preview; attachments move on commit; Split Wire Here creates two same-style wires; 45° Dogleg Here inserts a 45-degree plus orthogonal elbow; undo and automatic junction normalization apply (remaining: drag-net collision handling and pin drag semantics; attached-wire live preview landed in UI-39; T-interior reshaping and multi-bend routing landed in UI-40)
- [ ] Complete connectivity-aware wiring (roadmap M3 / parity M4): full KiCad net naming (T-interior reshaping landed in UI-40; drag-net collision markers and pin drag semantics landed in UI-42)
- [x] Geometry-derived connectivity and integrated ERC (UI-14/UI-21/UI-25/UI-26/UI-27): deterministic net identity from pins/wires/junctions/labels/power/sheet pins, netlist adapter, Net Navigator highlight, ERC window/markers/navigation, 30 KiCad-keyed rules, pin-conflict matrix, severity configuration, persistent exclusions, directive/rule-area class resolution and `undefined_netclass` (remaining KiCad ERC providers, complete rule-area semantic checks and net-name priority edge cases remain open)
- [x] Recursive hierarchy editing (UI-14/UI-22/UI-23/UI-24): child-sheet file load/save, active-sheet editing, hierarchy/canvas sheet switching, Back/Up/Forward navigation, breadcrumb path, undoable child creation, hierarchical label placement, synchronized typed sheet pins, child-sheet properties/rename/delete/sibling reorder, row-targeted child creation, repeated child-file instances with deterministic object IDs, and explicit page-number editing that feeds hierarchy labels and annotation numbering, Add Top-Level Sheet on the hierarchy root, drag reorder of sibling sheets, and per-instance reference/page tables that annotation keeps in sync and saves per path (full page/title-block settings remain open)
- [x] Bus capture and connectivity (UI-24/UI-25/UI-26): typed buses/entries, continuous bus/entry tools, bus aliases, alias-aware vector/group members, unfolding from `C`/context menu with next-click entry/wire/label placement, bus-label member ERC and bus-net synthesis
- [x] Directive labels, rule areas and net/component classes (UI-27): directive-label/netclass-flag and rule-area round-trip, placement/editing/clipboard/selection, rule-area filter and directive visibility, class derivation from borders/anchors/properties and project-aware `undefined_netclass` ERC (explicit class precedence/override editing and schematic-to-PCB transfer, complete rule-area semantics and tables remain open)
- [x] Right-click canvas context menus (UI-14/UI-29): select object under pointer, component rotate/mirror/edit/delete/highlight-net, wire split/45-degree dogleg/multi-bend dogleg, object delete/highlight, open child sheet, empty-canvas place/fit/unselect
- [ ] General object property dialogs, custom/unlisted grid pitches and snapping, configurable preferences and keyboard workflow
- [ ] Remaining schematic shell: Version Control, Design Blocks, Remote Symbols and Simulator panels; AUI panel drag/detach and panel ordering; variant add/remove and IPC plugin toolbar; Open Recent persistence, remaining Import/Export and output actions and disabled menu commands
- [ ] Remaining footprint assignment (standalone Assign Footprints/CvPcb-style batch tool, auto-association/equ files) and deeper PCB linkage (parity M5; dynamic board ratsnest landed; two-way cross-probing and reference/value back annotation landed in UI-42/UI-43)
- [ ] Symbol editor and global/system library management (project library manager, compare/update and link editing landed in UI-19)
- [ ] Schematic outputs and advanced work: third-party netlist formats and richer configurable/variant-aware BOM, print/PS/HPGL and bundle plotting, SPICE simulation, legacy schematic importers, design blocks and variants

#### Ranked schematic editor gaps (remaining)

Ranking of KiCad 10 schematic-editor features that KaiCad still lacks, from
highest workflow impact to lowest, based on the current-code audit in
[SCHEMATIC_EDITOR_COMPARISON.md](SCHEMATIC_EDITOR_COMPARISON.md). Symbol
arcs/text/pin decorations with body/pin hit testing, component transforms,
deletion and Reference editing were completed in UI-7/UI-8; the
source-aligned KiCad schematic menu bar and the Properties, Search, Schematic
Hierarchy and automatic Selection Filter panels were completed in UI-9; pointer
drag-to-move was completed in UI-10; multi-selection/clipboard/custom fields in
UI-11; snapping/auto-junctions/line modes in UI-12; annotation/Find/zoom-to-
selection in UI-13; UI-15 added the stacked KiCad-style left dock, Selection
Filter checkboxes, status/message panels, title format and Linux/non-mac
keybinds; UI-16 added KiCad schematic grid presets, dock pane close buttons and
saved dock width/visibility; UI-17 aligned the Properties grid and Hierarchy
tree with KiCad's layout; UI-18 added the working top-bar file/edit/view/inspect/
tools/preferences/help actions for the documented subset; UI-19 added the
project symbol library manager, update/compare and bulk library-link editing;
UI-20 added the Annotate Schematic dialog with scope, order, keep/reset and
sheet numbering options; UI-21 added KiCad-aligned connectivity ERC rules,
pin-conflict matrix/driver checks, persisted rule severities/exclusions,
editable label orientation and KiCad E-format netlist export; UI-22 added
child-sheet rename, confirmed delete and sibling reorder; UI-23 added the Sheet
Properties dialog, row-targeted child creation, UI-27/UI-28 directive labels,
rule areas, class resolution, connected drag, wire endpoint editing and automatic
junction normalization, UI-29 wire vertex drag, split and 45-degree dogleg,
UI-30 whole wire segment drag with junction maintenance, UI-31
per-field Show checkboxes and the Symbol Properties dialog, UI-32 the
KiCad-style tabbed Symbol Properties dialog, UI-33 the Footprint Chooser
and schematic color themes, UI-34 lasso selection, design-class inspector and
board switching, UI-35 field style flags and custom-field renaming, UI-36
SVG/PDF plot, UI-37 compare with file and local history, and UI-38 sheet pin
editing (see Done above).
**Partial**
means a lower-level engine or a narrow subset exists; **Missing** means Studio
exposes no such workflow.

**Core capture and editing**

1. **Pointer drag-to-move** — Partial: dragging the currently selected root-sheet object previews a 1.27 mm grid-snapped move (Shift bypasses snap), commits one undoable edit on release and cancels on Esc; `move_selected`, M move, G connected drag and pointer connected drag work, while arrow keys drive a keyboard cursor crosshair. A selected wire vertex and whole wire segment drag with live preview, connected drag previews attached wires, labels, junctions and markers live, and field text drags directly with grid snap; T-interior reshaping is missing.
2. **Multi-select and clipboard** — Partial: Shift/Ctrl additive selection, Rectangle box selection, freehand Lasso selection, Select All, multi-object move/delete, pin selection on the currently selected symbol when the Pins filter is on, and Cut/Copy/Paste/Duplicate with fresh deterministic UUIDs work. Richer format-preserving clipboard exchange is missing. An automatic Selection Filter panel controls which object types the Select tool can hit.
3. **Symbol chooser and placement** — Partial: project `sym-lib-table`/local `.kicad_sym` catalog and chooser with search, unit/body-style selection, deterministic references, embedded `lib_symbols` and undoable repeat placement work; KiCad's installed default symbol library table is included read-only with lazy indexing, Preferences → Manage Symbol Libraries edits the project table, and Update/Compare/Bulk Edit Symbol Library Links handle the catalog subset (UI-19). Global/system library table editing, user/third-party global libraries, symbol swap and full library management are missing; a basic library Symbol Editor landed in UI-39.
4. **Power symbol placement** — Partial: a filtered power-symbol chooser, hidden references, visible value names, deterministic `#PWR01` references and power-net connectivity work. Hidden power pins and `power_global`/`PowerOut` symbols are parsed for connectivity and ERC; full KiCad power-flag semantics remain incomplete.
5. **Reference annotation** — Partial: Tools → Annotate Schematic opens a dialog with scope, X/Y order, keep/reset, first-free/sheet-numbering and clear options, edits are one undo step and options persist (UI-20); unit regrouping shares one reference and reused-sheet references use KiCad per-path tables. Manual per-symbol annotation is missing; reference/value and footprint/field back annotation from board footprints is implemented (UI-43/UI-44).
6. **General and custom field editing** — Partial: Reference/Value/Footprint and general/custom fields edit atomically, with custom-field add/remove and placement round-trip; per-field Show checkboxes in Properties and the KiCad-style E Symbol Properties dialog edit field values, visibility, H/V alignment, field order, unit/body style, angle, mirror, pin-number/name visibility and exclusion attributes atomically (UI-31/UI-32), while font size and X/Y position edit in Properties; selected labels can be renamed and rotated through 0/90/180/270 degrees. The dialog also edits Show Name/Italic/Bold flags and renames existing custom fields. Datasheet semantics, a SPICE simulation engine, general justification controls outside the dialog and general wire/label/sheet property dialogs are missing; embedded-file editing, Edit Symbol/Edit Library Symbol and direct canvas field dragging landed in UI-39; editable Pin Functions rows and the Simulation Model dialog landed in UI-40; modal U/V/F field dialogs landed in UI-41.
7. **Symbol Fields Table** — Partial: a bottom pane lists all symbols with Reference, Library, Value, Footprint, every custom field and sheet, applies Value/Footprint/custom-field edits in one undoable edit, sorts by clicking any heading, groups rows by any field/library/sheet, toggles columns through the Columns menu, keeps edits in a persistent buffer and exports CSV. Per-symbol field selection and variant-aware tables are missing.
8. **Remaining symbol path and pin fidelity** — Partial: arcs/text/pin decorations and body/pin hit tests exist, and hidden power pins, alternate pins, `extends` inheritance and `power_global`/`PowerOut` types are parsed; Bezier curves, exact KiCad pin-decoration geometry, unconnected-pin markers and text variables/hyperlinks remain.
9. **Pin, wire and junction snapping while wiring** — Partial: wire entry clicks snap to nearby pins, wire endpoints and junctions before the 1.27 mm grid, finished chains add automatic T junctions and Shift bypasses snapping. Grid-free snapping to labels, sheets/buses and configurable snap thresholds are missing.
10. **Automatic junctions and connectivity-preserving drag** — Partial: junction placement, no-connect toggle, automatic T junctions and junction normalization after wire edits, moves, deletions and no-connect changes work; pointer/G drag pulls wire endpoints and attached markers/labels/junctions/no-connects/bus entries with the selection while M move keeps wires in place; wire vertex drag moves attached endpoints, markers and junctions on commit, and whole wire segment drag moves both segment endpoints with attached objects and junction normalization. New automatic and manual junctions break crossed wires into same-style pieces; drag-net collision handling is missing.
11. **Wire geometry and routing modes** — Partial: continuous chain entry with free, 90° and 45° line modes plus selected wire start/end editing in Properties, connected drag, selected wire vertex and whole-segment drag with live preview, Split Wire Here, 45° Dogleg Here and automatic wire breaking at new junctions work; multi-bend dogleg routing and richer routing options remain missing.
12. **Canvas-derived connectivity and net inspection** — Partial: deterministic geometry connectivity derives nets from pins, wires, junctions, labels, power symbols and sheet pins; Net Navigator lists nets, toggles wire/label/pin highlight and feeds the netlist adapter. Bus aliases, unfolding and bus-member net synthesis work; full KiCad net-name priority and connected-pin detail views are missing.
13. **Interactive ERC and pin-conflict rules** — Partial: the Electrical Rules Checker window runs 30 geometry-derived KiCad-keyed rules (including alias-aware bus-label member and bus conflict checks, dangling directive labels and project-aware `undefined_netclass`), lists findings with go-to-sheet links and draws active-sheet markers; the 12×12 pin-conflict matrix and driver rules work, per-rule severity overrides and marker exclusions persist, and Previous/Next Marker navigation works. Remaining KiCad providers (embedded-symbol/library mismatch, simulation model), complete rule-area semantic checks, name-priority edge cases and excluded-marker comments are missing; the conflict matrix became user-editable in UI-41.
14. **Multi-sheet loading and hierarchy navigator** — Partial: recursive child-sheet files load and save; the Hierarchy pane switches active sheets, creates child sheets under the clicked row, syncs pins, edits child-sheet properties, renames/deletes/moves child sheets and shows the active path; Back/Up/Forward navigation and canvas double-click sheet opening work. Explicit sheet page-number editing works through the menu and Hierarchy context menu and feeds annotation numbering; per-parent-path page tables and reused-sheet reference tables round-trip, merge on save and feed annotation. Add Top-Level Sheet and sibling drag reorder work. Used-once/reused-instance trees, a Pin Map and full tree actions are missing.
15. **Hierarchical labels and editable sheet pins** — Partial: hierarchical labels can be placed, renamed and synchronized into typed sheet pins with preserved matching positions and stale-pin removal. Sheet Properties edits each pin's name, type and X/Y position in the same undo step; adding/removing pins, KiCad pin dialogs and cross-sheet label navigation are missing.

**Extended capture and project integration**

16. **Buses and bus entries** — Partial: typed buses and wire-to-bus entries parse/round-trip and render; continuous `B` bus chains, `Z`/`I` entry and line placement, selection/move/copy/paste/delete and Properties geometry work. Bus labels expand vector/group members and aliases (`{USB}`, `USB1{USB}`); `C` or the context menu opens Unfold from Bus and the next click places entry/wire/label and continues wiring; Preferences/Schematic Setup edits Bus Alias Definitions. Bus-net synthesis and 30 bus-aware ERC rules cover definition/bus-to-bus/bus-to-net/member conflicts. Full KiCad net-name priority remains missing.
17. **Net classes and directives** — Partial: directive labels, legacy netclass flags and rule areas parse, render, round-trip and edit in the GUI; class resolution assigns net/component classes to derived nets and components, and ERC reports `undefined_netclass` against project net settings. A class-assignment inspector and class-driven colors/DRC and complete rule-area semantics remain missing; UI-41 added explicit net-class precedence editing and schematic-to-PCB net-class membership transfer.
18. **Graphic drawing objects** — Partial: sheet lines, Bezier curves, rectangles, circles, arcs, text, text boxes, text tables and embedded PNG images parse, render, edit and round-trip with GUI tools for all of them; ellipses and full graphic tool dialogs are missing.
19. **Find and replace** — Partial: Edit → Find (`Ctrl+F`) opens and focuses the Search bottom pane, which filters symbols (all fields, including hidden ones) and labels on every loaded sheet, with Match case, Whole words, Wildcards, Regex and All sheets options; Enter or a click selects the result, switches to its sheet and centers the canvas; Find Next (`F3`) and Find Previous (`Shift+F3`) cycle matches; Find and Replace applies literal replace-all to component fields and all-sheet labels. Replacement regular expressions and metadata-only search are missing.
20. **Groups, align/distribute and arrays** — Partial: Edit → Align/Distribute aligns selected objects (left, horizontal center, right, top, vertical center, bottom) and distributes three or more evenly along either axis, each in one undoable edit. Persistent groups (click selects the whole group, deleting a member cleans the group) and Edit → Create Array... work; group-name editing is missing.
21. **Schematic setup and page/title-block settings** — Partial: Schematic Setup/Preferences expose display controls, per-rule ERC severities (UI-21) and the Bus Alias Definitions editor (UI-26), Tools → Annotate Schematic opens the annotation dialog (UI-20), and Page Settings edits paper size, title/date/revision/company and Comments 1 through 9 for the active sheet file; a user-editable pin-type conflict matrix and formatting setup are missing.
22. **Grid, snapping, units, preferences and hotkeys** — Partial: KiCad's 100/50/25/10 mil schematic grid presets cycle with `N`/`Shift+N`, snap placement/wiring/drag/keyboard cursor and persist per project (initial 1.27 mm); Shift override, mm/mils units, zoom, pan, pin/wire/junction snapping, free/90/45 wire modes and zoom-to-selection exist. Schematic color themes select KiCad Default/Classic, installed KiCad JSON themes (read-only) and editable KaiCad themes saved in the user config `colors` folder, with live canvas colors and `kaicad.schematic_theme` project persistence (UI-33). Custom/unlisted grid pitches, grid overrides, general object snapping, toolbars, mouse options and hotkey editor are missing.
23. **Footprint assignment** — Partial: the Symbol Properties General-tab Footprint book button opens a searchable Footprint Chooser from project/user/installed KiCad `fp-lib-table` libraries with library, pin-count and `ki_fp_filters` filtering, metadata and multi-layer preview, applying the chosen `Library:Name` into the open dialog (UI-33). A standalone Assign Footprints/CvPcb-style batch tool, auto-association/equ files and footprint library management/editor are missing.
24. **Update PCB from schematic and back annotation** — Partial: Tools → Update PCB from Schematic... (`F8`) updates the project board from the derived netlist; see the forward-annotation entry in Done. UI-41 adds net-class membership transfer with configured precedence. UI-42 adds two-way component/footprint and net cross-probing and sibling project/board loading on direct open. UI-43 adds the footprint `(path ...)` link, path-first footprint matching and Tools → Update Schematic from PCB back annotation for references and values. UI-44 adds the forward-annotation options dialog (re-link by reference, delete unlinked footprints), footprint-assignment and matching-field back annotation. UI-45 adds the removal preview, creation of missing symbol fields, project net-class limit transfer and all-sheet/graphic compare overlays. UI-46 adds PCB geographical re-annotation, KiCad CMP footprint-association export/import and pad-net/track back annotation of schematic net labels. UI-47 adds editable project net-class patterns and explicit assignments, applied by forward annotation. SDF compare is missing.
25. **Cross-probing and unified project document** — Partial: the launcher reads `ProjectBundle` rows, direct schematic/board open attaches the sibling project and companion document when clean (UI-42), and persisted cross-probing syncs component/footprint and net selection both ways. Schematic and board documents stay independent in memory with no shared undo, stable symbol/footprint UUID link table or pin/pad highlighting.
26. **Symbol library browser/manager and synchronization** — Partial: project `sym-lib-table` entries and local `.kicad_sym` files load into a searchable chooser with warnings; installed KiCad default symbol libraries are included read-only with lazy indexing, Preferences → Manage Symbol Libraries edits the project table, and Compare/Update/Bulk Edit Symbol Library Links handle the catalog subset (UI-19). UI-41 adds a user global symbol-library table editor at `kaicad/global-sym-lib-table`; UI-42 adds an editable user system table at the config `system-sym-lib-table` (precedence project > global > system > installed defaults). UI-43 adds Change Symbols, Rescue Symbols (`rescue.kicad_sym` plus a `Rescue` table entry) and Remap Legacy Library Symbols. A full library browser and footprint library synchronization are missing; a basic library Symbol Editor landed in UI-39.
27. **Symbol editor** — Partial (UI-39): Tools → Symbol Editor loads project-table and project-folder `.kicad_sym` files, creates, renames and deletes symbols, edits fields, pins, basic graphics and embedded files, and saves with source preservation and a `.kicad_sym.bak` backup. A preview canvas and validation UI landed in UI-40; UI-41 adds pin/graphic unit/body-style editing, polyline/arc geometry, stroke width and fill; UI-42 adds derived symbols saved with `(extends "Base")` (pin/graphic edits on derived symbols are not saved).

**Outputs and advanced workflows**

28. **Netlist export workflow and formats** — Partial: geometry-derived connectivity feeds the netlist adapter, and File → Export → Netlist writes a KiCad E-format S-expression netlist to a chosen `.net` file. Third-party formats and full geometry coverage are missing.
29. **Configurable/variant-aware BOM** — Missing: no BOM configuration or variant-aware output from the editor.
30. **PDF/SVG/PostScript/HPGL plotting and printing** — Partial: File → Plot writes the current sheet to SVG or PDF (frame, title block, child sheets, components, sheet graphics, labels, buses, wires, junctions, no-connects; SVG embeds PNG images, PDF uses a placeholder box). Print, HPGL, PostScript, bundle plotting of all sheets and KiCad re-open visual verification are missing.
31. **SPICE simulation** — Missing: no model assignment, SPICE directives, analyses, probes or result views.
32. **Legacy and third-party schematic import** — Partial: `.kicad_sch`, plus a bounded EAGLE XML `.sch` importer that converts parts and first gate instances into boxed schematic components (no nets, wires or boards); no legacy KiCad, Altium, LTspice, PADS Logic, CADSTAR, gEDA/Lepton or EasyEDA import.
33. **Design blocks** — Missing: no browser, creation, update or placement of reusable design blocks.
34. **Design variants** — Missing: no variant definitions, population overrides, DNP view or variant-aware outputs.
35. **Autosave, backup/recovery and workspace settings** — Partial: native open/save, dirty prompts and project recents exist; saving writes one sibling `.bak` backup, dirty edits write a hidden `.autosave.kicad_sch` snapshot cleared on save, and schematic display settings persist under the `.kicad_pro` `kaicad` key. A crash-recovery prompt and general project-settings UI are missing.
36. **Complete undo/history coverage** — Partial: supported placements, deletions, transforms, field edits, label renaming/orientation, annotation, multi-object move/delete, clipboard edits, sheet creation/properties/rename/delete/reorder, sheet-pin sync, field-table updates and replace-all share a bounded 64-snapshot history; future commands must keep atomic undo/redo coverage.

**Menus, panels and shell**

37. **Context menus and full menu commands** — Partial: the eight KiCad schematic menus mirror `eeschema/menubar.cpp`; implemented commands (Save As/Quit, clipboard/Delete, Select All/Unselect All, Find, Find and Replace, Zoom to Selected Objects, Show Hidden Fields, ERC display, sheet navigation, symbol/power/hierarchical-label placement, child creation, pin sync, netlist summary, net highlight, Switch to Project Manager, About and tool actions) are enabled. Right-click canvas menus select the object under the pointer and offer component transform/edit/delete/highlight-net, object delete/highlight, Open Sheet, and empty-canvas place/fit/unselect actions. Compare with File, Compare with Local History and Plot are enabled. File import/export actions, print, bus/line/arc/text/graphics tools, calculator, variants, plugins, language and most Help entries remain disabled; Page Settings, Setup, Preferences and the listed commands are enabled. Open Recent is session-local and menus cannot be configured.
38. **Remaining dock panels and message panel** — Partial: one stacked left KiCad-style dock holds Net Navigator, Schematic Hierarchy, Properties and automatic Selection Filter; stacked headings have close buttons, dock width and pane visibility persist, Search, Symbol Fields Table, Electrical Rules Checker and a bottom selected-object message panel work, with KiCad status fields and title. Version Control, Design Blocks, Remote Symbols and Simulator panels, AUI panel drag/detach and panel ordering, variant add/remove, IPC plugin toolbar, and metadata-only search are missing.

### 3. PCB editor

Current: standalone board open/save (`.kicad_pcb` and JSON), KiCad-palette 2D/3D
software viewport with pan/zoom/fit, grid and copper-layer visibility, named
board-local nets with inspector pad-net assignment, explicit `.kicad_mod` file
placement with preview/rotate/flip/click-commit/Escape-cancel, numeric
footprint/pad/track/via properties with reference/value editing, additive and
rectangle selection with type filters, drag preview/commit/cancel, clipboard
copy/cut/paste/duplicate, align/distribute, live routing preview/commit/cancel
with `V`/button layer switching and through vias, sharp/mitre/arc corners,
delete-and-reroute, two-click measurement, searchable DRC markers with
previous/next navigation, and `.kicad_pcb` subset interchange with source
preservation. For the source-level gap inventory covering routing, DRC
providers, exporters/importers, footprint editing and companion tools, see the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

- [x] Standalone board editing foundation (PCB-1): stable footprint UUID identity replacing vector indices, validated board-local nets with pad net assignment, explicit `.kicad_mod` file placement with preview/commit/cancel, shared placed-pad transform for rotated/back-side footprints, DRC preflight and undo for every edit — **complete:** KiCad footprint UUIDs and deterministic ids for old JSON, `PcbDesign::create_net`/`assign_pad_net`, `TrackEditor` placement preview/commit/cancel/rotate/flip with unique references and DRC preflight, shared KiCad-axis `PlacedPad` transform used by DRC, routing, renderer and editor snapping; Studio `Board` workspace, inspector pad-net controls, explicit `.kicad_mod` placement workflow, launcher/project-tree board opening and save/reopen source-preserving export (including rewritten references) are wired and covered by the headless PCB-1 gate test
- [x] Core object and route editing (PCB-2): numeric footprint/pad/track/via properties, mouse-centric move/drag, multi-object selection and filters, clipboard/copy/paste/duplicate, align/distribute; expose track width/layer controls; live preview/commit/cancel routing, mitring, arc corners, layer/via switching and delete-and-reroute — **complete:** `pcb::edit` validated property updates, `pcb::geometry` predicates/measurement, semantic footprint `value` parse/export, live routing with `RouteCornerStyle::{Sharp, Mitre, Arc}` and copper arcs rendered in 2D/3D, `delete_and_reroute`, multi-selection with filters and rectangle selection, drag preview separate from panning, clipboard with fresh ids/references, align/distribute, measurement tool, and DRC query/errors-only/previous-next marker navigation are wired in Studio and covered by engine, editor and headless UI tests
- [x] Board shapes and constrained copper (PCB-3, bounded): simple-polygon Edge.Cuts outline editing with arc sampling, board line/rectangle/circle/arc/polygon/text tools and properties, zone/keepout drawing and properties, deterministic copper pouring with DRC clearance/keepout/outline/priority handling, net classes, custom rules and differential pairs with unit-aware validated inputs and a Studio rules window — **complete:** `pcb::constraints` (net classes, custom rules, differential pairs, `parse_length_mm` in mm/mil/in/cm), `pcb::pour` (grid pour replacing stale fills), `pcb::geometry` zone/graphic predicates and outline validation, `pcb::edit` outline/zone/graphic updates, effective limits and `rule-setup`/`diff-pair-gap`/`diff-pair-length` DRC checks, parser Edge.Cuts arc sampling, renderer zone fills/outlines and board graphics, Studio draw tools, zone/keepout/outline appearance controls and `Board rules & classes` window; zone thermal relief and island removal (`pcb::pour` precomputes obstacles and shapes, adds four-axis spokes on same-net vias, removes unanchored islands per `IslandRemoval`, parser/writer round-trip with unknown `fill` child preservation, Studio zone controls), covered by engine, editor, parser and headless UI tests. Dimensions, text boxes/images, pad connection overrides, coupled differential routing, length/skew tuning, teardrops and special copper remain open
- [ ] Physical stackup editor and rich board setup: dielectric/material/thickness/finish data, complete non-copper/user-layer management, mask/paste expansion, zone/text/graphics defaults and custom fields
- [ ] Inspection and DRC workflow (partial): searchable/filterable DRC markers with previous/next navigation and two-click interactive measurement are present; marker suppression and severity editing, comprehensive connectivity/hole/mask/silk/courtyard/custom-rule checks, find/search, net inspector/stats, board statistics, display presets, bottom-board view and keybindings/preferences remain
- [ ] Integrated project linkage (M5): forward/back annotation, footprint placement from a chooser, connection-line controls, cross-probing/net highlighting between schematic, PCB and 3D (forward annotation and dynamic board ratsnest landed)
- [ ] Fabrication and project outputs (M7): validated Gerber, Excellon drill, drill map, BOM/pick-and-place/position files, IPC-2585/ODB++/GenCAD/IPC-D-356, PDF/SVG/PS/DXF plotting, printing, Specctra and mechanical CAD exports (STEP/STL/etc.), validated against independent KiCad CLI/tooling
- [ ] 3D model-aware viewer and mechanical export, design variants, reusable design blocks/multichannel layout, custom-rule/plugin scripting and Vulkan-accelerated large-board rendering

### 4. Symbol editor

- [x] Graphical symbol editor: create/edit bodies, graphics, pins, fields, units/body styles and derived symbols (UI-39 dialog editor; UI-40 preview/validation; UI-41 unit/body-style and polyline/arc/style; UI-42 derived symbols via `(extends)` with inherited pins/graphics)
- [ ] Symbol validation UI, installed system library table editing and library synchronization (a basic Symbol Editor and validation UI landed in UI-39/UI-40; user global table editing landed in UI-41; user system table editing landed in UI-42; full library sync remains)
- [x] Read/write `.kicad_sym` while preserving unsupported source constructs (UI-39: changed symbols are rewritten from the typed model; unchanged nodes stay verbatim)
- [x] Integrate with the schematic symbol chooser and library tables (UI-39: the editor lists project-table and project-folder libraries and refreshes the chooser catalog after save)

### 5. Footprint editor

- [ ] Graphical footprint editor: pads, pad stacks/custom shapes, graphics, text, fields, clearance overrides, 3D models and footprint wizards
- [ ] Footprint library browser/manager, project/global library discovery and library consistency checker
- [ ] Read/write `.kicad_mod` while preserving models, graphics and unsupported source constructs
- [ ] Integrate with the PCB footprint chooser and placement workflow

### 6. Gerber viewer

- [ ] Load Gerber and Excellon drill files and render layers with color/visibility controls
- [ ] Pan/zoom, layer management, object inspection and comparison with the board
- [ ] Connect to the PCB fabrication output workflow

### 7. Calculator tools

- [ ] Port KiCad's PCB calculator suite (track width, via size, electrical spacing, impedance/transmission line, regulator, color code and related tools) onto deterministic shared calculation code
- [ ] Calculator UI reachable from the launcher and relevant editors

### 8. Drawing sheet editor

- [ ] Edit drawing sheets: lines, rectangles, text, images and title-block fields
- [ ] Read/write KiCad `.kicad_wks` while preserving unsupported source constructs
- [ ] Preview and apply edited worksheets to schematic/PCB plotting and printing

### 9. Plugins

- [x] Plugin manifest validation, deterministic discovery, SQLite registry (schema v6), activation state, capability filters and CLI management (Weeks 12–15; no code execution)
- [ ] Dynamic plugin loading, execution, sandboxing, signing and installation
- [ ] Plugin manager UI in the launcher and plugin execution inside Studio
- [ ] Scripting/Python compatibility, footprint wizards and custom design-rule scripting
- [ ] Stabilize tool APIs so plugins can extend the ported editors

## 🧱 Foundation, release and non-porting work

### Week 16 release-readiness tasks (pending)

See the [Week 16 brief](#week-16--foundation-release-readiness) below for the full brief.

- [ ] Harden CLI argument handling and cover edge cases end to end
- [ ] Add a user guide for build, plugin management and limitations
- [ ] Add performance baselines without timing assertions
- [ ] Complete the release checklist and compatibility audit
- [ ] Target: ≥465 tests, clippy/fmt/doc/link/release clean

### Other milestones

- [ ] Circuit optimization suggestion generation (kAI)
- [ ] Project sharing and real-time sync transport
- [x] Multi-step edit history, collaborative sessions and permission-checked transactional edits
- [ ] Vulkan GPU backend for accelerated 2D/3D rendering
- [ ] Performance baselines and large-design budgets
- [ ] User guides, API reference and beta release
- [ ] Accessibility, native dialog platform validation and Linux/Windows/macOS packaging
- [ ] Full KiCad file-format fidelity breadth: custom pad primitives, dimensions, setup fields, schematic library symbols and a broader third-party corpus
- [x] Documented-subset `.kicad_pcb` / `.kicad_pro` / `.kicad_sch` / `.kicad_mod` interchange with unknown-construct preservation, semantic zones/arcs/graphics/DRC rules, library tables and the KiCad 9/10 template corpus

## 🏠 Housekeeping

- [x] Add a Markdown link checker to CI (`scripts/check_markdown_links.py`)
- [x] Add coverage reporting to CI (`cargo-llvm-cov`, `lcov.info` artifact)
- [x] Group all workspace packages under `crates/`, move `PRD.md` and `TODO.md`
  into `docs/`, add a documentation index and update repository paths without
  changing Cargo package names or commands
- [ ] Add SPDX license headers to new files as they are substantially rewritten
- [ ] Keep `Cargo.lock` committed
- [ ] Maintain the Week 16 next-agent brief in this document as the active brief

---

## Implementation plan

### 1. Project Overview

**KaiCad** is a complete, high-performance, open-source EDA application written in Rust, designed as a modern alternative to KiCad. The project targets Linux (primary), with Windows and macOS support, and must maintain native compatibility with KiCad 9 and KiCad 10.

**Key Requirements from PRD:**
- Rust-first architecture
- Vulkan-based rendering engine
- Full schematic and PCB design capabilities
- Integrated design-rule and electrical-rule checking
- Advanced PCB routing and engineering analysis
- Built-in AI assistance via kAI subsystem
- Collaborative workflows and extensible plugin/scripting architecture
- Local-first project model with persistence
- Deterministic engineering operations
- No mandatory cloud dependencies

### 2. Architecture

#### 2.1 Core Subsystems

| Subsystem | Responsibility | Technology |
|-----------|----------------|------------|
| **Engineering Database** | Project metadata, component definitions, design data | Rust + SQLite/PostgreSQL |
| **Geometry Engine** | Schematic and PCB geometry, footprints, layers | Rust + custom geometry libs |
| **Schematic Engine** | Netlist generation, rule checking, cross-probing | Rust |
| **PCB Engine** | Multi-layer board design, stackups, routing | Rust + custom routing algorithm |
| **Renderer** | Deterministic software 3D/2D visualization; Vulkan backend planned | Rust (Vulkan API planned) |
| **GUI** | Native board viewing, DRC and track routing; more editing planned | Rust + eframe/egui |
| **AI Subsystem (kAI)** | Circuit optimization, design suggestions | Rust + LLM integration |
| **Collaboration Layer** | Version control, sharing, real-time sync | Rust + WebSocket |
| **Plugin/Scripting** | Extensible architecture | Rust + Cargo workspace |

#### 2.2 Modular Design
- Each subsystem is a separate Cargo package under `crates/`; the virtual root
  manifest discovers packages with `members = ["crates/*"]`
- Package names, public APIs and `cargo -p <package>` commands are independent
  of these repository directory paths
- Shared types and interfaces via `crates/<package>/src/lib.rs`
- Plugin system using `cargo` entry points and dynamic loading
- Transactional editing for data integrity

### 3. Implementation Roadmap

#### Phase 1: Foundation (Weeks 1-4)
- **Set up project structure** — Cargo workspace, CI/CD, testing infrastructure
- **Engineering Database** — Core schema, project CRUD operations
- **Basic Schematic Engine** — Netlist creation, symbol management
- **Rust toolchain** — Dependency management, linting, formatting

#### Phase 2: PCB Core (Weeks 5-8)
- **PCB Engine** — Board outline, layers, stackup, footprints
- **Routing** — Push-and-shove algorithm, interactive routing
- **Electrical Rule Checking** — Continuous validation during design
- **Renderer** — Basic 2D/3D visualization of PCBs (software rasterizer complete; Vulkan GPU backend deferred)

#### Phase 3: AI & Collaboration (Weeks 9-12)
- **kAI Subsystem** — Circuit optimization, design suggestions
- **Collaboration Layer** — Project sharing, versioning, real-time sync
- **Plugin Architecture** — Extensible module system
- **Testing** — Unit tests, integration tests, performance benchmarks

#### Phase 4: Polish & Release (Weeks 13-16)
- **Performance optimization** — Vulkan rendering, incremental computation
- **Documentation** — User guides, API reference
- **Beta release** — Internal testing with target users
- **Final QA** — Compatibility with KiCad 9/10, bug fixes

#### Implementation status

**Weeks 1–15 and the Phase 2 PCB/renderer scope are complete and verified.**
The Cargo workspace, CI pipeline, toolchain configuration, shared data model,
SQLite engineering database, named symbol libraries, KiCad `.kicad_sym` import,
the basic schematic engine (netlist generation and export, graph traversal,
ERC), the PCB core (outline geometry, layer validation, footprint libraries),
PCB geometry/DRC (distance primitives, track and via dimensions, rotated pad
copper, validated rules), deterministic single-layer and multi-layer grid
routing with through/blind/buried vias, deterministic push-and-shove and
interactive routing, atomic core edit transactions with kAI suggestion
application, permission-checked collaborative edit sessions with version
history, bounded multi-step undo/redo history, and a validated plugin manifest
registry with SQLite persistence, activation state and CLI management are in
place. A deterministic headless software renderer produces framed 2D top views
and depth-tested 3D board views; the Vulkan GPU backend remains deferred. A
post-Phase-2 eframe-based KaiCad Studio shell opens on a Rust port of the KiCad
10.99 Project Manager. The launcher uses the original left toolbar, empty Project
Files pane, eight original-icon entries, New/Open Project actions and persistent
recent projects. New Project defaults to a same-named folder and writes a minimal
`.kicad_pro` plus a root `.kicad_sch` stub; opening loads a `ProjectBundle` and
populates the Project Files pane with project settings, root/child schematics,
the board and library tables. Connected schematic rows open in the schematic
editor, board rows open the board editor, dirty documents prompt
Save/Discard/Cancel before switching, closing or quitting, and command-line
document paths open their editor directly. Both the schematic and PCB editors
are enabled.
Both editors use KiCad 10-style menus, vector toolbars, a left tool palette,
Appearance/Properties docks and a status bar; the schematic editor uses the
source-aligned eight KiCad schematic menus plus Properties, a bottom Search
pane, Schematic Hierarchy and automatic Selection Filter panels. The board
opens and saves
`.kicad_pcb` natively (JSON is optional), presents the software-rendered 2D/3D
viewport with KiCad colours, 2D zoom/pan, grid and copper-layer visibility
controls, runs navigable DRC, inspects the stackup and footprints, creates
named nets, assigns nets to footprint pads, places explicit `.kicad_mod` files
with a preview/commit/cancel workflow and adds undoable click-to-route track
editing with DRC preflight. Board objects can be selected and nudged,
footprints rotated and flipped, and footprints, tracks and vias deleted through
the same undo history. The light
schematic worksheet opens and saves `.kicad_sch`, renders resolved library
symbol bodies/pins with parsed arcs/text and pin decorations, KiCad-placed
Reference/Value fields, read-only child-sheet pin labels and zoom-scaled
millimetre text, selects components by parsed body/pin geometry and active-sheet
objects by UUID, edits Reference/Value/Footprint and general/custom fields
atomically with per-field Show checkboxes, the KiCad-style tabbed E Symbol Properties dialog and field visibility/style/position controls, Shift/Ctrl
multi-selects and rectangle-selects enclosed objects,
cut/copies/pastes/duplicates with fresh IDs, annotates unannotated and duplicate
references, nudges/rotates/mirrors/deletes components while preserving KiCad
instance records, and places and deletes wires, junctions, no-connects,
local/global/hierarchical labels, library symbols and power symbols, all
through a shared bounded undo/redo history. It loads and saves recursive child
sheets, switches the active edit sheet from the hierarchy pane or canvas,
navigates Back/Up/Forward with breadcrumbs, creates child sheets and
synchronizes typed sheet pins; the Symbol Fields Table edits Value/Footprint in
bulk and literal Find and Replace edits fields and active-sheet labels. Its
source-aligned KiCad schematic menus and
Properties/Search/Schematic Hierarchy/Net Navigator/Symbol Fields
Table/Electrical Rules Checker/automatic Selection Filter panes expose the
implemented commands, find focus, select-and-center search, zoom-to-selected-
objects, annotation, net highlight and ERC markers and go-to-sheet links.
Right-click canvas context menus select the object under the pointer and offer
transform, edit, highlight, delete and child-sheet actions. Wire chains follow
KiCad's continuous preview interaction with pin/wire-endpoint/junction snapping,
automatic T junctions and free/90/45 line modes: clicks add vertices,
double-click/Enter commits one edit, Backspace removes a vertex and Shift
bypasses snapping; the No-Connect tool toggles markers. `kicad-parser` also provides `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and
`.kicad_pro` file interchange through `kai-cad pcb|sch|footprint|project`,
retaining unmodelled constructs instead of silently dropping them. The P2 KiCad
interoperability milestone is complete: zones, keepouts, arcs, graphics,
standard pad shapes and project DRC rules are modeled semantically, and
`ProjectBundle` handles library tables and `${KIPRJMOD}` libraries. Footprint
placement, full schematic capture, interactive zone editing and full KiCad
project compatibility are deferred. PCB designs persist with their tracks, vias and DRC
rules in SQLite.
The workspace has **854 passing tests**, clean `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo fmt --all -- --check`, and a successful
release build. See
[Week 1 tasks](#week-1--project-scaffolding-historical-record) for Week 1 evidence,
[Week 16 brief](#week-16--foundation-release-readiness) for the Week 16 release brief,
and [KiCad parity program](#kicad-parity-program) for the full-replacement sequence.

Phase 1 progress:

| Week | Focus | Status |
|------|-------|--------|
| 1 | Project scaffolding: workspace, CI, toolchain, core data model | ✅ Complete |
| 2 | Engineering database: schema, migrations, SQLite-backed project CRUD | ✅ Complete |
| 3 | Symbol management: symbol libraries and KiCad symbol loading | ✅ Complete |
| 4 | Schematic engine: netlist export, graph operations, broader ERC | ✅ Complete |

Foundation progress (Phases 2–4):

| Week | Focus | Status |
|------|-------|--------|
| 5 | PCB core: outline geometry, layer-stack validation, footprint libraries | ✅ Complete |
| 6 | PCB geometry and design-rule checking | ✅ Complete |
| 7 | Deterministic single-layer routing | ✅ Complete |
| 8 | Multi-layer routing, vias and renderer integration | ✅ Complete (software renderer; Vulkan GPU backend deferred) |
| 9 | kAI suggestion application and transactional edits | ✅ Complete |
| 10 | Collaborative edit sessions, permissions and version history | ✅ Complete |
| 11 | Multi-step edit history and redo branching | ✅ Complete |
| 12 | Plugin manifest registry and deterministic discovery | ✅ Complete |
| 13 | SQLite-backed plugin registry (schema v5) | ✅ Complete |
| 14 | Plugin activation state and capability queries (schema v6) | ✅ Complete |
| 15 | Plugin management CLI and end-to-end tests | ✅ Complete |
| 16 | Beta readiness: CLI hardening, docs, performance baselines, release checklist | ⬜ Not started |

The detailed brief for the next release-hardening pass — including API
requirements, acceptance criteria and verification commands — is in
[Week 16 brief](#week-16--foundation-release-readiness). It covers Week 16: release
validation, not full KiCad parity.

The 16-week plan is the foundation program. The long-range full-KiCad target,
capability gaps and delivery sequence are in
[KiCad parity program](#kicad-parity-program); do not mark parity complete from the
16-week milestones alone. The proposed editor implementation increments and
acceptance gates are in [`EDITOR_PARITY_PLAN.md`](EDITOR_PARITY_PLAN.md).

### 4. Key Milestones

| Milestone | Target | Deliverable |
|-----------|--------|-------------|
| **M1** | End of Week 4 | Working engineering database + basic schematic editor |
| **M2** | End of Week 8 | Phase 2 PCB scope + basic renderer — ✅ complete (software renderer) |
| **M3** | End of Week 12 | AI optimization features + collaboration layer |
| **M4** | End of Week 16 | Foundation beta, documentation and release validation; KiCad parity follows separately |

### 5. Technical Approach

#### 5.1 Rust Best Practices
- Use `clippy` for linting, `cargo fmt` for formatting
- Implement transactional editing with undo/redo
- Ensure deterministic operations (no non-deterministic randomness)
- Write comprehensive unit and integration tests

#### 5.2 Performance
- Vulkan-based rendering for GPU acceleration
- Incremental computation for fast design updates
- Transactional editing for data consistency
- Caching of geometry and rule-check results

#### 5.3 Compatibility
- Maintain bidirectional sync with KiCad 9/10 project files — full project
  compatibility remains the target
- Support `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` file
  interchange through `kicad-parser` and the `kai-cad pcb|sch|footprint|project`
  CLI, retaining unknown constructs for export
- Use KiCad's file format as a reference for import/export and keep semantic
  limitations explicit
- Abstract EDA operations behind stable APIs

### 6. Risks & Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| Complexity of full EDA stack | High | Start with core schematic + PCB, add features iteratively |
| Performance bottlenecks | High | Early Vulkan integration, profiling, incremental computation |
| AI reliability | Medium | Deterministic validation of AI outputs, human-in-the-loop review |
| Cross-platform consistency | Medium | Test on Linux, Windows, macOS early; use cross-platform libraries |

### 7. Success Criteria

- 🚧 KaiCad can import/export KiCad board, schematic, footprint and project
  files with semantic board objects, DRC rules and library tables; the single
  integrated project document and full schematic capture are not implemented
- [ ] Full schematic design (nets, symbols, rules) works
- [x] Multi-layer PCB design with routing is functional
- [x] Software renderer produces deterministic 2D/3D board visualizations
- [x] Native GUI shell has a KiCad-style launcher/toolbars/docks, opens/saves boards, renders navigable 2D/3D views, controls grid/layers and reports navigable DRC
- [x] GUI supports basic interactive track routing with undo/redo and DRC preflight
- [x] GUI supports board-object selection, nudging, footprint rotation/flipping and deletion
- [x] Studio schematic workspace opens/saves `.kicad_sch` hierarchies, renders resolved symbol bodies/pins/arcs/text and pin decorations, placed fields, child-sheet boxes/pins and zoom-scaled text, selects components by parsed geometry and active-sheet objects, edits Reference/Value/Footprint/custom fields with style/visibility/position controls, drag-moves/nudges/rotates/mirrors/deletes components with instance records preserved, places/deletes wires, junctions, no-connects, local/global/hierarchical labels, library symbols, power symbols and child sheets, synchronizes sheet pins, shows Net Navigator/ERC markers/Symbol Fields Table, supports find/replace, context menus, autosave/backup and persisted display settings with shared undo/redo
- [ ] GUI supports footprint placement from a library and complete PCB editing
- [ ] GUI supports remaining schematic capture (remaining graphic tools and tables, explicit class precedence/override editing and schematic-to-PCB class transfer, complete rule-area semantics, full library manager/editor, remaining ERC providers/conflict-matrix editing, full import/export), back annotation and schematic/PCB cross-probing
- [ ] Vulkan GPU renderer produces accelerated 2D/3D visualizations
- [ ] kAI provides meaningful circuit optimization suggestions
- [ ] Collaborative features (sharing, versioning) are operational
- [ ] Code quality meets Rust best practices (clippy pass, test coverage)

---

*Plan created based on PRD.md (KaiCad Master PRD)*

---

## KiCad parity program

KaiCad's product target is a **full KiCad replacement**: a native EDA
application that can take a real project from schematic capture through board
layout and manufacturing output without requiring KiCad or a cloud service.
This is the long-range target, not a statement about the current pre-alpha
tree.

Parity means **workflow and file compatibility**, not a pixel-for-pixel clone
of KiCad's interface. A user must be able to open a KiCad project, edit it,
save it without losing data KaiCad does not understand, and produce outputs
that manufacturing tools accept.

### Where the implementation stands

The current tree has real engines and a first interactive editor, but it does
not yet have a complete EDA workflow. Detailed interactive gap audits are in the
[schematic editor comparison](SCHEMATIC_EDITOR_COMPARISON.md) and
[PCB editor comparison](PCB_EDITOR_COMPARISON.md); this document remains the
canonical project-wide interoperability and delivery reference. The
[editor parity implementation plan](EDITOR_PARITY_PLAN.md) breaks the interactive
work into bounded increments with explicit acceptance gates. The M0 baseline,
M1 standalone schematic selection/field/wire-editing slice, UI-1 through UI-15
increments (launcher hardening, schematic shell/menus/panels, symbol graphics
and hit testing, component editing, pointer drag, multi-selection/clipboard,
connectivity-aware wiring, annotation, Find and zoom-to-selection, project
library symbol/power placement, hierarchy editing, geometry-derived
connectivity/ERC, fields table, find/replace, autosave/backup, project
display settings, KiCad schematic views/keybinds/status/message panels, schematic
grid presets and dock pane controls, UI-17 KiCad-style Properties grid and
Hierarchy tree, UI-18 schematic top-bar actions, UI-19 schematic library
management, UI-20 schematic annotation dialog, UI-21 schematic ERC/connectivity
parity, UI-22 hierarchy sheet management, UI-23 sheet properties, UI-24–26 buses, sheet graphics, bus aliases, unfolding and bus-net synthesis, UI-27 directive labels, rule areas and class resolution, UI-28 connectivity-safe
drag and wire endpoint editing, UI-29 wire vertex drag, split and 45-degree
dogleg, UI-30 whole wire segment drag with junction maintenance, UI-31
per-field Show checkboxes and the Symbol Properties dialog, UI-32 the
KiCad-style tabbed Symbol Properties dialog, and UI-33 the footprint chooser
and schematic color themes) and the schematic property-text placement
follow-up are complete and verified. A standalone Assign Footprints/CvPcb
batch tool, theme import/export and non-schematic theme colors, Symbol editor/browser
refinements, global/system library table editing, user/third-party global
libraries, explicit class precedence/override editing and schematic-to-PCB transfer,
complete rule-area semantics, remaining graphic tools and tables,
pin selection, remaining KiCad ERC providers,
output workflows and integrated PCB work remain open. For the source-tree inventory of
unported KiCad applications, formats, automation and shared infrastructure, see
the [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).
This is not full KiCad parity. The current Studio shell additionally adopts
KiCad 10's dark chrome, light schematic worksheet, exact default canvas colours,
tool/dock layout and code-drawn vector icons. That visual alignment is not a
claim of pixel-identical widgets or complete editing workflows.

| Area | Implemented now | Missing for parity |
|------|-----------------|--------------------|
| **Project model** | `core::Project` with schematic and board metadata; `PcbDesign` JSON; SQLite project/board persistence; `.kicad_pro` JSON preserved; recursive project-bundle load/save with `sym-lib-table`/`fp-lib-table` and `${KIPRJMOD}` library copying; ported Project Manager launcher with Project Files tree, connected schematic opening, dirty prompts, persistent recents and native file dialogs; project template selector/copy, parts-only EAGLE schematic import, `.kicad_jobset` editor and git-backed `.history` local history snapshots/restore | One project document that owns schematic and board together; board opening from the launcher; installed-library discovery, general project settings, jobset runner/CLI, other third-party importers and full version-control/diff-merge UI |
| **Schematic** | Symbols, sheets, nets, wires/labels data types; netlist generation; connectivity graph; 30 KiCad-keyed connectivity ERC rules with pin-conflict matrix, drivers, alias-aware bus-label member and bus conflict checks, bus-net synthesis, directive/rule-area class resolution and `undefined_netclass`, severity overrides and persistent exclusions; KiCad netlist export; `.kicad_sch` hierarchy read/write with opaque source preservation; Studio Select/Wire/Junction/No-Connect/Local/Global/Hierarchical Label tools, continuous wire-chain preview/commit with pin/wire-endpoint/junction snapping, automatic T junctions, free/90/45 line modes and Shift override, no-connect toggling, parsed symbol body/pin geometry, shift/ctrl and rectangle multi-select, clipboard cut/copy/paste/duplicate with fresh UUIDs, active-sheet object move/delete, pointer connected drag-to-move, M move and G connected-drag click-to-move, editable wire endpoints, automatic junction normalization, rotate/mirror/delete, atomic Reference/Value/Footprint and custom-field editing with per-field Show checkboxes, the KiCad-style tabbed E Symbol Properties dialog with a Footprint book-button chooser backed by project/user/installed KiCad footprint tables and schematic color themes (KiCad Default/Classic, read-only installed KiCad themes and editable KaiCad themes), field style/position/visibility, label renaming/orientation, dialog-based annotation with scope/order/numbering/clear, Find/select-and-center and zoom-to-selection, parsed arcs/text/pin decorations and field placement, source-aligned eight KiCad schematic menus, Linux/non-mac keybinds and Help → List Hotkeys, project `sym-lib-table` symbol/power chooser and placement, project symbol library manager, read-only KiCad default symbol libraries and update/compare/bulk-link editing, recursive child-sheet editing/navigation/sheet creation/properties/rename/delete/reorder/sheet-pin sync, reused child-file instances with deterministic per-instance ids, typed buses/bus entries and sheet graphics with rendered round-trip, bus aliases with preserved round-trip, interactive bus/line/rectangle/circle/arc/bus-entry tools, bus/graphic selection/editing/clipboard, bus unfolding from the `C` hotkey/context menu into entry/wire/label placements, Bus Alias Definitions editor, geometry-derived connectivity with bus-label expansion and bus-net synthesis, directive labels/rule areas with class resolution and `undefined_netclass` ERC, Net Navigator highlight and ERC window/markers, Symbol Fields Table, find/replace, right-click context menus, stacked left Net Navigator/Schematic Hierarchy/Properties/Selection Filter dock with close buttons and saved width, Search/Symbol Fields Table/ERC/selected-object message panel, KiCad status fields/title, KiCad 100/50/25/10 mil grid presets with N/Shift+N persistence, shared undo/redo and pan/zoom | Symbol editor/browser refinements; global/system library table editing and user/third-party global libraries; remaining graphic tools and text boxes/tables/rule areas; lasso/pin selection; remaining KiCad ERC providers and user-editable conflict matrix; reused sheet instances, sheet page-number editing and reused-sheet annotation instances; AUI panel drag/detach/order, variant add/remove, IPC plugin toolbar, custom grid pitches, full autoplace, modal U/V/F dialogs, remaining object property dialogs, connected-endpoint drag semantics and selection models for pins/images/lock/rule-areas; Version Control, Design Blocks, Remote Symbols and Simulator panels; full export/plotting workflows |
| **PCB** | Outline geometry; layer stack validation; footprint libraries; pads, tracks, vias, copper arcs, zones, keepouts and board graphics; shape-aware DRC; single/multi-layer A* routing; push-and-shove; blind/buried vias; standalone Studio board editor with click-to-route track/through-via editing and undo, selection, nudging, footprint rotation/flipping, deletion, event-driven clickable DRC report, basic software 2D/3D preview and dynamic board ratsnest | Footprint placement from a library; pad/via editing; zone editing and pouring; stackup editor; interactive router modes; net classes and impedance/custom rules; differential pairs; length matching; full DRC providers; measurement; fab/mechanical output; 3D models |
| **Manufacturing** | None | Gerber, Excellon drill, BOM, pick-and-place, 3D models and enclosure/manufacturing packages |
| **Libraries** | KiCad `.kicad_sym` import; `.kicad_mod` import/export; KaiCad JSON footprint libraries; `sym-lib-table`/`fp-lib-table` parsing and rewriting; read-only discovery of KiCad's installed default symbol library table | Symbol and footprint editors; global/system library table editing, user/third-party global libraries, versioned libraries and library management UI |
| **Board compatibility** | `.kicad_pcb` subset import/export; semantic zones, keepouts, arcs, graphics, pad shapes and project DRC rules; unknown constructs retained and re-emitted; footprint rotation and side preserved; explicit warnings; `kai-cad pcb import|export` | Full-fidelity round trip for custom pad primitives, dimensions and every setup field; broader third-party project corpus |
| **User interface** | Native Studio window with a ported KiCad 10.99 Project Manager launcher using original assets, eight editor/utility entries, New/Open Project, persistent recent projects, a `ProjectBundle`-backed Project Files tree, connected schematic opening, dirty-document prompts and native OS file dialogs; compact editor menus, code-drawn vector toolbars, source-aligned KiCad schematic menu bar, left tool palettes, PCB Appearance/Properties right dock, schematic stacked left dock (Net Navigator hidden default, Schematic Hierarchy, Properties, automatic Selection Filter), top variant/override-lock controls, Search bottom pane, Symbol Fields Table, ERC window, selected-object message panel, KiCad status fields/title and Linux/non-mac shortkeys; KiCad default PCB/schematic canvas palettes; board 2D/3D viewport, layer visibility, named-net creation, navigable DRC, track routing and object editing; schematic project-library symbol/power placement, recursive hierarchy editing, selection/multi-select/clipboard/annotation/find/replace/field editing, net highlight, ERC markers and right-click context menus with shared undo/redo, schematic autosave/backup and persisted display settings | Unified project workspace; real schematic symbol editor; footprint placement from a library; Version Control/Design Blocks/Remote Symbols/Simulator/Message panels; preferences; complete editing commands and keyboard workflow; companion tools (CvPcb, GerbView, 3D viewer, calculator, page layout) and automation |
| **Compatibility** | Export-only KiCad netlist; `.kicad_sym` import; `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` read/write; unknown-node preservation; five-fixture corpus; all 19 installed template boards and 19 project hierarchies with schematics validated through KiCad 10.0.6 | Full semantic `.kicad_sch` support, custom pad primitives, dimensions and a broader third-party project corpus |
| **Ecosystem** | kAI suggestion validation; collaboration data structures; local plugin metadata registry | Model-backed kAI generation; network sync transport; plugin execution and sandboxing; Python/scripting compatibility; SPICE/simulation integration |
| **Rendering** | Deterministic CPU 2D/3D rasterizer | Vulkan GPU backend and larger-scene performance work |

### Delivery sequence

The sequence is ordered so each stage produces a usable loop rather than
another isolated subsystem.

#### P0 — Integrated editable project

- Define one project document that owns the schematic and PCB design.
- Open, edit and save that document from Studio.
- Move board edits behind a shared transaction model with complete undo/redo.
- Add footprint placement from a library; selection, nudging and deletion are
  already implemented.
- Transfer net and footprint assignments from schematic data to the board.

Exit criterion: a user can open a project, place footprints, route tracks,
run DRC and save the result.

#### P1 — Schematic capture

- Draw and edit symbols, wires, junctions, labels, power symbols and buses.
- Derive connectivity from schematic geometry, not only explicit net lists.
- Add hierarchical sheets, sheet pins and remaining annotation scope controls.
- Extend ERC to cover pin conflicts and connectivity semantics.
- Add schematic-to-PCB back annotation and cross-probing; the board ratsnest is present from board pad nets.

Exit criterion: a small circuit can be captured, ERC-checked and transferred
to a routed board entirely inside KaiCad.

#### P2 — KiCad interoperability (complete)

- [x] Read and write the `.kicad_pcb` subset KaiCad's board model represents.
- [x] Read and write a `.kicad_sch` subset: components, wires, labels,
  junctions, no-connects and sheet symbols, with `lib_symbols` and unmodelled
  constructs retained for export.
- [x] Preserve `.kicad_pro` JSON, including settings KaiCad does not model.
- [x] Read and write `.kicad_mod` footprints with pad shapes, graphics, text and
  3D models retained.
- [x] Preserve unmodelled `.kicad_pcb` constructs (custom pad primitives,
  dimensions, some setup fields, models) and unknown schematic constructs on
  round trip.
- [x] Build a five-fixture compatibility corpus (KiCad 8 and 10 boards,
  schematic, footprint, project) and validate exported files with KiCad 10.0.6
  command-line tools.
- [x] Give zones, arcs, graphics, non-rectangular pad shapes and DRC setup
  semantic models. Copper arcs participate in clearance and width checks,
  zone fills are checked against foreign copper, keepouts reject tracks, vias,
  pads, footprints and other copper fills, and pad clearance uses the actual rect/roundrect/oval/
  circle/trapezoid outline.
- [x] Load and rewrite a project bundle recursively across hierarchical sheet files.
- [x] Handle `sym-lib-table` and `fp-lib-table`, including entry/order and
  unknown-node preservation plus `${KIPRJMOD}` library copying.
- [x] Map project `board.design_settings.rules` (`min_clearance`,
  `min_track_width`, `min_via_annular_width`) onto `pcb::DrcRules`.
- [x] Broaden the corpus and exercise edit/save/reopen on a complete hierarchy.
  The corpus includes a KiCad 10 board and a hierarchy test that edits a child
  sheet, writes tables and local libraries, reloads, and checks the edit survived.

Exit criterion: representative KiCad projects open, edit, save and reopen
without silent loss of design data. **Met for the documented subset:** the
semantic, library-table, hierarchy-edit and corpus checks above pass, and all
19 installed KiCad template project hierarchies with root schematics round-trip
through KaiCad and plot successfully in KiCad 10.0.6. Custom pad primitives,
dimensions, some setup fields and byte-for-byte formatting remain outside the
claim.

#### Supported `.kicad_pcb` subset today

The exporter and importer are deliberately honest about their boundary:

- **Semantic models:** board layer table and copper stackup order, named nets
  (including KiCad 10's name-only net references), `Edge.Cuts`
  line/rectangle/polygon outlines, footprint placement/rotation/side, pad
  position/size/rotation/net/type/shape (rect, roundrect, oval, circle,
  trapezoid), tracks, vias, copper arcs, zones with fills and keepouts, and
  top-level line/rectangle/circle/arc/polygon/text graphics.
- **DRC integration:** pad clearance uses the modeled pad outline; copper arcs
  are checked as copper; zone fills are checked against foreign tracks, arcs,
  vias and pads; keepouts reject tracks, vias, pads, footprints and copper
  fills. Project
  `min_clearance`, `min_track_width` and `min_via_annular_width` settings load
  into `DrcRules` when a project bundle is opened.
- **Retained opaquely:** `Edge.Cuts` arcs (the outline model is polygonal),
  custom pad primitives, groups, dimensions, images, targets, setup/title
  blocks, footprint graphics/properties/models and unknown root nodes. They are
  stored in `PcbDesign::source` or `Footprint::preserved` and re-emitted.
- **Approximated:** custom pads use their bounding rectangle for DRC and
  routing still uses each pad's rectangle; dimensions and unsupported setup
  fields round-trip as source rather than becoming editable properties.
- **Not claimed:** byte-for-byte preservation, custom-pad primitive semantics,
  zone pouring/editing, or full-fidelity support for every KiCad construct. The
  internal board id has no KiCad file token, so it is not written to
  `.kicad_pcb`; item UUIDs are preserved instead.

Studio opens and saves `.kicad_pcb` directly. The CLI remains available for
conversion and schematic/footprint/project workflows:

```bash
cargo run -p kai-cad -- pcb import board.kicad_pcb board.kaicad.json
cargo run -p kai-cad -- pcb export board.kaicad.json board.kicad_pcb
```

Import warnings are printed to stderr and counted in the summary. The library
API is `kicad_parser::{load_pcb, parse_pcb, save_pcb, write_pcb}`; `parse_pcb`
returns `PcbImport { design, warnings }`.

#### Supported `.kicad_sch`, `.kicad_mod` and `.kicad_pro` subset

- Schematic components map to `core::Component` with placement, unit, library
  id, properties and parsed property placements (position, rotation, font size
  and justification). Junctions, no-connects, wires and the four label types map
  to the sheet model. Child sheet symbols record their file name, placement and
  typed `SheetPin` entries (name, electrical type, position, rotation, font size
  and justification); source pin nodes stay preserved for export.
- Bus lines, bus entries, bus aliases and sheet polyline/rectangle/circle/arc/
  text graphics map to `Sheet`; `lib_symbols`, property effects, pin uuid
  blocks, instance paths, text boxes, tables, images and unknown nodes are
  retained in `SchematicData::source` or on the owning component/sheet.
- Standalone footprints map to `pcb::Footprint`, including layer, pad shape/kind,
  graphics, text and models.
- `.kicad_pro` is preserved as JSON; board `min_clearance`, `min_track_width`
  and `min_via_annular_width` are additionally applied to the project board.

```bash
cargo run -p kai-cad -- sch import main.kicad_sch main.kaicad.json
cargo run -p kai-cad -- sch export main.kaicad.json main.kicad_sch
cargo run -p kai-cad -- footprint import part.kicad_mod part.json
cargo run -p kai-cad -- footprint export part.json part.kicad_mod
cargo run -p kai-cad -- project import project.kicad_pro project.json
cargo run -p kai-cad -- project export project.json project.kicad_pro
cargo run -p kai-cad -- project bundle project.kicad_pro output-dir
```

`ProjectBundle` recursively discovers child sheet files from the root schematic
and rewrites the root, each child, the sibling board, `sym-lib-table`,
`fp-lib-table` and any `${KIPRJMOD}` libraries referenced by those tables. Use
`kai-cad project bundle <project.kicad_pro|root.kicad_sch> <output-dir>`.
Global/user library tables outside the project directory are not merged; a
project template with no root schematic (the base `kicad.kicad_pro`) is not a
bundle.

#### Compatibility corpus and validation

`crates/kicad-parser/tests/fixtures/` contains representative `.kicad_sch`,
`.kicad_pcb`, `.kicad_mod` and `.kicad_pro` files plus a KiCad 10
`compat-v10.kicad_pcb` board with name-only nets.
`crates/kicad-parser/tests/compatibility.rs`
round-trips each file and checks that components, pads, zones, arcs, graphics,
models and unknown nodes survive. It also creates a two-file hierarchy with
project local libraries and library tables, edits a child sheet, loads it
through `ProjectBundle`, writes it to a new directory and reloads it to verify
the edit, tables and copied `${KIPRJMOD}` libraries.

KiCad 10.0.6 validation performed on generated files:

- `kicad-cli sch export svg` plotted the exported schematic.
- `kicad-cli fp export svg` plotted the exported footprint.
- `kicad-cli pcb export svg`, `pcb drc`, `pcb export gerbers` and
  `pcb export drill` accepted the Studio demo board and the compatibility
  board. They reported only connectivity, geometry and library warnings, never
  a syntax error.
- `kicad-cli pcb upgrade` converted the generated boards to the KiCad 10
  `20260206` format; KaiCad then imported and re-exported that board, and
  KiCad plotted the result again.
- A board containing the former top-level KaiCad UUID still imports and is
  repaired by re-saving. The repaired document has item UUIDs only.
- `kicad-cli sch erc` and `kicad-cli pcb drc` parsed the exported files and
  reported the expected fixture connectivity/geometry warnings, not syntax
  errors.
- All **19** installed KiCad template `.kicad_pcb` boards imported, exported
  and plotted with KiCad, including boards with user layers, graphics fills,
  dimensions, zones and arcs. The base `kicad.kicad_pro` template has no
  sibling schematic and is not a project bundle; the other **19** template
  project hierarchies bundled, saved, reopened and plotted all **38** rewritten
  schematics and **38** boards.

The corpus is representative of the installed KiCad 10 template set, not of
arbitrary third-party projects. Custom pad primitives, dimensions and some
setup fields still round-trip as preserved source rather than semantic data.

#### P3 — Manufacturing and advanced PCB

- Interactive zone editing and copper pouring; net classes and impedance rules.
- Differential pairs, length matching and impedance constraints.
- Gerber, drill, BOM and pick-and-place outputs.
- 3D models, board cutouts and mechanical documentation.
- Stackup editing and manufacturing-rule checks.

Exit criterion: a board can be fabricated from outputs generated by KaiCad.

#### P4 — Ecosystem and scale

- Symbol and footprint editors.
- Scripting/plugin execution with a sandbox boundary.
- Network collaboration and version history transport.
- Model-backed kAI suggestions with deterministic validation.
- Simulation integration and advanced analysis.

#### P5 — Release quality

- Full undo coverage and crash recovery.
- Performance budgets for large boards.
- Accessibility, native dialog platform validation and platform packaging.
- Linux, Windows and macOS testing.
- Stable project schema and migration policy.

### P2 increment

This change completes the semantic KiCad interoperability milestone:

- `pcb::board` adds typed zones/fills/keepouts, copper arcs, board graphics and
  arc sampling; `PcbDesign` gains `zones`, `arcs` and `graphics` with serde
  defaults for old JSON documents.
- `pcb::footprint::PadShape` and `PadPosition::local_outline` model rectangle,
  roundrect, oval, circle and trapezoid copper; `PadCopper::outline` places that
  outline on the board and DRC uses it for pad-to-copper checks.
- DRC checks copper arcs, zone-fill clearance and keepouts, and reports
  shape-aware pad violations with deterministic objects and locations.
- `kicad_parser::parse_pcb`/`write_pcb` read and write zones, fills, keepouts,
  arcs and line/rectangle/circle/arc/polygon/text graphics semantically, while
  keeping unknown children and unmodelled root nodes source-preserved.
- `kicad_parser::library_table` reads, writes and preserves `sym-lib-table` and
  `fp-lib-table` entries; `ProjectBundle` loads them, applies project DRC rules
  to the sibling board, copies `${KIPRJMOD}` libraries into saved bundles and
  writes the tables back.
- `ProjectFile::drc_rules` maps `min_clearance`, `min_track_width` and
  `min_via_annular_width`; KiCad's non-positive values keep KaiCad's defaults
  rather than becoming invalid DRC limits.
- The corpus adds a KiCad 10 board and a hierarchy edit/save/reopen test with
  local libraries and tables. All 19 installed template boards and 19 project
  hierarchies with schematics validate through KiCad 10.0.6.
- Test count rises from 367 to **384**, with clippy, fmt, rustdoc, Markdown
  links, the CLI self-check and the release build clean.

Full schematic capture, manufacturing outputs, interactive zone editing and a
third-party project corpus remain future work.

---

## Week 16 — Foundation release readiness

You are continuing **KaiCad**, a pre-alpha EDA application written in Rust at
`/home/sneak/vscode/KaiCad`. Weeks 1–15, the Phase 2 PCB/renderer scope, the
first Studio editing increment and the P2 KiCad interoperability milestone are
finished and verified. Your job is **Week 16: harden the CLI, document the
plugin workflow and release surface, add performance baselines, and complete
the foundation release-readiness audit**. Do not add dynamic plugin execution
or new engineering engines.

This brief is release hardening, not the full-KiCad replacement program. The
current Studio shell starts at a Rust port of the KiCad 10.99 Project Manager with
original assets, New/Open Project and persistent recent projects (no loaded project
tree yet), plus compact dark editor toolbars/docks. Command-line document paths
still open an editor directly; Studio has track routing, and the CLI
can convert supported `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro`
files, including semantic zones/arcs/graphics/keepouts, project DRC rules and
library tables. Footprint placement, full schematic capture, manufacturing
outputs and interactive zone editing remain future work. The long-range gap analysis
and delivery sequence are in [KiCad parity program](#kicad-parity-program). Read this
document fully before writing code.

---

### 1. Current repository state

- **Branch:** `main`
- **Tests:** 854 passing, 0 failing
- **Schema:** version 6 (`plugins` includes persisted activation state)
- **Toolchain:** `stable`; edition 2024; `rust-version` **1.85**
- **License:** GPL-3.0-or-later

#### Workspace crates

All packages live under `crates/`: `core`, `schematic`, `pcb`, `renderer`, `gui`,
`ai`, `collab`, `plugin`, `store`, `kicad-parser` and `kai-cad`. The `kai-cad`
package builds the CLI, while `gui` builds the `kai-cad-gui` desktop binary. The
virtual root manifest uses `members = ["crates/*"]`; package names and
`cargo -p` commands are unchanged. Use the [documentation index](README.md) to
find requirements, plans and historical records under `docs/`.

#### Weeks 13–15 foundation

- Schema v5 persists validated plugin manifests in the global `plugins` table;
  canonical `manifest` JSON plus scalar/capability projections.
- Schema v6 adds a separate `enabled` column. Upserts preserve activation state.
- Store APIs: `save_plugin`, `load_plugin`, `list_plugins`, `list_plugin_states`,
  `list_enabled_plugins`, `list_plugins_with_capability`,
  `list_enabled_plugins_with_capability`, `set_plugin_enabled`,
  `plugin_enabled` and `delete_plugin`.
- CLI: `kai-cad plugins list|show|enable|disable|discover`, with optional
  `--db <path>` (default `kaicad.db`).
- Plugin metadata is validated at the plugin boundary and again on store load.
  No plugin code is loaded or executed.

#### Phase 2 completion

- Rotated pads use oriented copper rectangles in DRC and routing.
- Vias are classified as through, blind or buried; routing can emit
  span-limited vias with `RouterConfig::allow_blind_buried`.
- `route_push_and_shove` performs bounded deterministic rip-up/reroute, and
  `InteractiveRouter` provides preview/commit/cancel sessions.
- `renderer` is a headless software 2D/3D rasterizer with a depth buffer and
  PPM output. It requires no Vulkan loader. The Vulkan GPU backend remains
  deferred.
- A post-Phase-2 `gui` crate adds KaiCad Studio: a native eframe window with
  native `.kicad_pcb` open/save (JSON optional), a software-rendered 2D/3D
  viewport with 2D wheel zoom, drag panning and fit-to-board, layer/footprint
  inspection, configurable grid/copper-layer visibility, named board-local nets,
  DRC location focus and undoable click-to-route track editing with DRC preflight.
  A Select tool highlights footprints, tracks and vias; arrow keys nudge by
  0.5 mm, `Ctrl+R` rotates a footprint, `F` flips it between board sides and
  `Del` deletes it, all through the shared undo history. A second workspace
  opens/saves `.kicad_sch`, draws the supported schematic model on a pan/zoom
  canvas (resolved symbol bodies/pins, parsed Reference/Value field placement,
  child-sheet boxes/pins and zoom-scaled text), selects/deletes supported
  active-sheet objects by UUID, edits Reference/Value/Footprint/custom fields,
  drags selected wire vertices and whole wire segments with live preview and
  junction maintenance, places project-library symbols/power symbols, continuous wire and bus
  chains, junctions, no-connects, text notes and local/global/hierarchical
  labels with shared undo/redo, renders/round-trips bus entries, bus aliases and sheet
  polyline/rectangle/circle/arc/text graphics, and unfolds bus members from `C`
  or the bus context menu into entry/wire/label placements. It loads/saves recursive child
  sheets including repeated references as distinct reusable instances, switches/
  creates sheets, renames/deletes/moves child sheets and synchronizes typed
  sheet pins; it shows Net Navigator, the Symbol
  Fields Table and an ERC window with markers, supports literal find/replace,
  field style/visibility/position controls and right-click context menus, keeps
  schematic `.bak`/autosave files and persists display settings. Lasso
  selection and the Net Navigator class-assignment inspector work; pin
  selection, pin drag, drag-net collision markers, derived symbols, user system
  library table editing, File → Print, side-by-side Compare, sibling
  project/board loading and two-way cross-probing work. Complete rule-area
  semantics, full library manager/editor, remaining ERC providers and a
  user-editable conflict matrix, full import/export workflows, general
  preferences, full library browsing and deeper back annotation are not
  implemented.
- `kicad-parser` imports/exports the documented `.kicad_pcb` subset with
  semantic zones/fills/keepouts, copper arcs, board graphics and standard pad
  shapes, plus `.kicad_sch`, `.kicad_mod` and `.kicad_pro` interchange.
  `sym-lib-table`/`fp-lib-table` and `${KIPRJMOD}` libraries are preserved and
  copied, project DRC rules map onto `DrcRules`, and `ProjectBundle` follows
  the hierarchy. This is not full KiCad project compatibility.

#### P2 KiCad interoperability (complete)

- Semantic board models cover zones, fills, keepouts, copper arcs, board
  graphics and rect/roundrect/oval/circle/trapezoid pads; DRC uses the real
  pad outline and checks zone fills and keepouts.
- Project bundles load and rewrite child schematics, boards,
  `sym-lib-table`/`fp-lib-table` and project-local libraries; project
  `min_clearance`, `min_track_width` and `min_via_annular_width` load into
  `DrcRules`.
- A KiCad 10 fixture plus hierarchy edit/save/reopen coverage complement the
  corpus; all 19 installed template boards and 19 template project hierarchies
  validate with KiCad 10.0.6. Custom pad primitives, dimensions and some setup
  fields remain source-preserved.

---

### 2. Non-negotiable project rules

1. **No dynamic loading or execution.** This milestone is release hardening,
   not a plugin runtime.
2. **Local-first.** No network requirement, telemetry or cloud service.
3. **No silent data loss.** Validation and persistence failures are reported.
4. **Deterministic output.** CLI lists are id-ordered; error text is stable.
5. **No timing assertions.** Performance work records baselines; CI must not
   become flaky because a machine is slow.
6. **Never edit an applied migration.** Schema changes are not expected.
7. **Zero warnings.** Clippy with `-D warnings`, rustfmt and rustdoc must pass.
8. **No dependency without justification.** Prefer the standard library.
9. **No breaking API changes.** Extend the CLI and add docs/tests.
10. **Do not commit.** Leave the working tree ready for the repository owner.

---

### 3. Deliverable

#### 3.1 CLI hardening

Extend `crates/kai-cad/src/main.rs` without changing existing successful output
formats:

- Add an explicit `--self-check` flag as an alias for running with no arguments.
- Reject missing `--db` values, empty values, unknown options and extra
  positional arguments with exit code 1 and a specific message.
- Accept `--db=<path>` and `--db <path>` consistently.
- Keep `plugins help`, `plugins --help` and top-level `--help` accurate.
- Ensure `plugins discover` validates every manifest before opening the
  database; a failed discovery must not add rows.
- Keep list output as `id\tversion\tenabled|disabled\tcapabilities` with
  capabilities separated by `, ` in manifest order.
- Add tests for: missing DB value, empty DB value, unknown option, extra
  argument, unknown command, `--db=` form, explicit `--self-check`, and CLI
  version output.

#### 3.2 User documentation

Add `docs/USER_GUIDE.md` covering:

- Prerequisites and build commands.
- `kai-cad --help`, `--version` and `--self-check`.
- The plugin manifest format with a complete JSON example.
- Discovery, registration, listing, showing, enabling and disabling plugins.
- The default `kaicad.db` location and how `--db` changes it.
- What "enabled" means: registry state only; no code is executed.
- Current limitations: the GUI supports 2D zoom/pan, grid/layer visibility,
  named-net track routing, schematic object placement and selection/nudge/rotate/
  flip/delete of existing board objects
  but not footprint placement from a library, pad/via editing, full schematic symbol fidelity, explicit class precedence/override
  editing and schematic-to-PCB transfer, complete rule-area semantics, remaining
graphic tool dialogs and tables or full library management; no Vulkan GPU backend (a headless
  software renderer is available); `.kicad_pcb`/`.kicad_sch`/`.kicad_mod`/
  `.kicad_pro` file interchange with unknown-node preservation, recursive
  project bundles, semantic zones/arcs/graphics/keepouts, project DRC rules and
  library tables; no manufacturing outputs; no interactive zone editing; no
  dynamic plugin loading and no network collaboration.
- A short troubleshooting table for invalid manifests, duplicate ids, unsafe
  entry points and corrupt registry rows.

Link the guide from `README.md`, `docs/DEVELOPMENT.md` and the Markdown docs
index. Keep the link checker passing.

#### 3.3 Performance baselines

Add compile-checked Criterion benchmarks, or extend existing ones, for:

1. Compact and pretty serialization of a representative `core::Project`.
2. Single-layer and multi-layer routing on a representative board.
3. Plugin registry save, load, list and capability filtering in an in-memory
   store.

Requirements:

- Benchmarks compile with `cargo bench --workspace --no-run`.
- No benchmark asserts a wall-clock threshold.
- Document how to run them and where results are written.
- Do not add timing tests to `cargo test`.
- Reuse existing fixture construction; do not put benchmark-only APIs in
  production crates.

#### 3.4 Release checklist

Add `docs/RELEASE.md` with a beta checklist that records, at minimum:

- Supported platforms and Rust version.
- `cargo fmt`, check, clippy, doc, test, examples, links and release build.
- Manual self-check output and exit code.
- Schema version and migration policy.
- Plugin registry limitations.
- Known deferred features (footprint placement, full PCB and schematic
  editing, manufacturing outputs, Vulkan GPU renderer, dynamic plugins,
  real-time collaboration, full KiCad project/schematic parsing and
  full-fidelity `.kicad_pcb` support).
- Versioning and GPL-3.0-or-later licensing.

The checklist must distinguish verified items from deferred ones; do not mark
future work complete.

#### 3.5 Tests (target: 12–16 new tests, at least 465 total)

Cover at least:

1. Missing `--db` value.
2. Empty `--db` value.
3. Unknown top-level option.
4. Unknown plugin option.
5. Missing plugin subcommand argument.
6. Extra plugin positional argument.
7. Unknown plugin command.
8. `--db=<path>` form.
9. Explicit `--self-check` success.
10. CLI `--version` output.
11. Help output contains every plugin command.
12. Help output is stable and exits 0.
13. Invalid discovery leaves the registry empty.
14. Existing CLI lifecycle still passes.

#### 3.6 Definition of done

- [ ] CLI edge cases return exit code 1 with specific messages.
- [ ] `--self-check` and `--db=<path>` work.
- [ ] `docs/USER_GUIDE.md` and `docs/RELEASE.md` exist and are linked.
- [ ] Benchmarks compile and are documented.
- [ ] Existing 415 tests still pass.
- [ ] Test count rises to at least 465, all passing.
- [ ] No plugin code is loaded or executed.
- [ ] Clippy, fmt, strict rustdoc, links, examples and release build pass.
- [ ] Documentation updated (§5).

---

### 4. Verification commands

```bash
cargo fmt --all
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace
cargo bench --workspace --no-run
python3 scripts/check_markdown_links.py
cargo run -p core --example project_roundtrip
cargo run -p kicad-parser --example parse_library
cargo run -p kai-cad -- pcb import board.kicad_pcb board.json
cargo run -p kai-cad -- pcb export board.json board.kicad_pcb
cargo run -p store --example project_crud
cargo run -p pcb --example board_outline
cargo run -p kai-cad
cargo build --workspace --release
```

---

### 5. Documentation updates (required)

- `README.md` — status, test count, user-guide/release links and roadmap.
- Implementation plan section of this document — mark Week 16 complete and
  close the 16-week foundation plan.
- KiCad parity program section of this document — keep the post-beta parity
  sequence and exit criteria current; do not mark parity complete from Week 16
  work.
- Phase 1 tasks section of this document — update the status note.
- `docs/ARCHITECTURE.md` — CLI behavior, benchmark layout and "Current
  milestone" section.
- `docs/DEVELOPMENT.md` — test table, CLI edge cases, benchmark commands and
  docs links.
- `docs/CONTRIBUTING.md` — release checklist and benchmark expectations.
- Week 16 brief section of this document — replace with a post-1.0 roadmap
  brief or state that the 16-week plan is complete.
- `docs/TODO.md` — mark Week 16 done and list post-beta work.
- `docs/PRD.md` — update the implementation-status paragraph.

---

### 6. Out of scope for this pass

- Dynamic plugin loading, execution, sandboxing, signing or installation UI.
-   Vulkan renderer implementation or new GUI editing features; only fixes to the
  existing Studio inspection/DRC/track-routing/navigation shell are in scope.
- New schematic, PCB or routing features.
- Further semantic zone/arc/graphics/DRC modeling, custom-pad primitives or
  structural file-format rewrites; the completed P2 conversion must not
  regress.
- Network collaboration, telemetry or cloud services.
- Schema changes; migrations 0001–0006 remain immutable.
- Rewriting or reformatting unrelated modules.

---

### 7. Reporting format

Report changed files (do not commit), CLI behavior, benchmark commands, test
counts per crate and total, verification tails, and anything deliberately
deferred.

---

## Phase 1 — Foundation tasks (Weeks 1–4)

> **Status legend:** ✅ complete · 🚧 partial (some acceptance criteria met) ·
> ⬜ not started. Phase 1 (Weeks 1–4) is complete and verified, Phase 2
> (Weeks 5–8) and the P2 KiCad interoperability milestone are complete, and
> Week 16 release hardening is next. See [Week 1 tasks](#week-1--project-scaffolding-historical-record) for
> Week 1 evidence and [Week 16 brief](#week-16--foundation-release-readiness) for the
> Week 16 brief.
>
> **Repository layout note:** this is primarily a historical milestone record.
> Original flat paths such as `core/` and `store/` are retained where they
> describe the initial delivery. Current workspace packages live under
> `crates/`; requirements and task documents live under `docs/`. See the
> [documentation index](README.md) for current navigation.

### Project Setup & Infrastructure

#### Task 1.1: Initialize Cargo Workspace — ✅ complete
- **Owner:** Lead Developer
- **Deliverable:** `Cargo.toml` workspace root with workspace members
- **Dependencies:** None
- **Acceptance Criteria:**
  - The workspace root `Cargo.toml` declares the ten members: `core`,
    `schematic`, `pcb`, `renderer`, `ai`, `collab`, `plugin`, `store`,
    `kicad-parser` and the `kai-cad` binary
  - `cargo check` passes with no warnings
  - `cargo test` runs (initially no tests, but infrastructure in place)

#### Task 1.2: Configure CI/CD Pipeline — ✅ complete
- **Owner:** DevOps Lead
- **Deliverable:** `.github/workflows/ci.yml` (or equivalent)
- **Dependencies:** Task 1.1
- **Acceptance Criteria:**
  - GitHub Actions workflow runs on push and pull requests
  - Workflow runs `cargo check`, `cargo test`, `cargo clippy`
  - Workflow posts clippy lint results as comments
  - Basic badge showing build status
- **Note:** the workflow runs fmt, check, clippy (`-D warnings`), docs, tests and
  a release build; the README carries the status badge. Clippy results appear in
  the job log rather than as a PR comment.

#### Task 1.3: Set Up Rust Toolchain & Formatting — ✅ complete
- **Owner:** Lead Developer
- **Deliverable:** `rust-toolchain.toml`, `.clippy.toml`, `rustfmt.toml`
- **Dependencies:** Task 1.1
- **Acceptance Criteria:**
  - `rust-toolchain.toml` specifies stable Rust version
  - `.clippy.toml` enables recommended lints
  - `cargo fmt` and `cargo clippy` pass without errors

### Core Engineering Database

#### Task 1.4: Design Database Schema — ✅ complete
- **Owner:** Lead Architect
- **Deliverable:** SQL schema or ORM model definition
- **Dependencies:** None
- **Acceptance Criteria:**
  - ✅ Schema defines: projects, components, symbols, nets, sheets, footprints
  - ✅ Migration scripts for schema evolution
  - Full KiCad 9/10 project compatibility remains deferred; the `.kicad_pcb` board subset is converted at the file boundary and does not change the schema
- **Done:** `store/migrations/0001_initial.sql` creates `projects`, `sheets`,
  `symbols`, `components`, `nets`, `footprints` and `schema_migrations` tables;
  `0002` scopes projection keys per project and `0003` adds
  `symbol_libraries`. Foreign-key cascades keep projections in sync with
  project deletion.

#### Task 1.5: Implement Project Model — ✅ complete
- **Owner:** Lead Developer
- **Deliverable:** Rust structs + persistence layer (SQLite recommended)
- **Dependencies:** Task 1.4
- **Acceptance Criteria:**
  - ✅ `Project` struct with: id, name, version, schematic, PCB, metadata
  - ✅ Basic CRUD operations working
  - Full `Project` serialization to/from `.kicad_sch` and `.kicad_pcb` remains deferred; board-level `.kicad_pcb` subset I/O is now provided by `kicad-parser`
- **Done:** the `Project` struct and JSON persistence (`core::serialization`) keep
  working. The new `store` crate provides synchronous SQLite-backed CRUD
  (`Store::open`, `open_in_memory`, `create_project`, `load_project`,
  `list_projects`, `update_project`, `delete_project`) with idempotent
  migrations and projection tables rebuilt in the same transaction.

#### Task 1.6: Basic Symbol Management — ✅ complete
- **Owner:** Schematic Lead
- **Deliverable:** Symbol data structures, library loading
- **Dependencies:** Task 1.5
- **Acceptance Criteria:**
  - ✅ Symbol struct with pins; reference designator and footprint association
    live on `core::Component`
  - ✅ Can load basic KiCad symbol library format
  - ✅ Can create/save symbols in internal format
- **Done:** `core::symbol_library::{SymbolLibrary, SymbolLibrarySource}` define
  internal libraries; the `kicad-parser` crate parses `.kicad_sym` files into
  symbols and pins with deterministic UUIDv5 ids; `store` persists libraries
  through migration `0003` and `create/load/list/update/delete`
  `symbol_library` methods. Pin positions, angles and directions are imported;
  known KiCad types map exactly (including `free` and `no_connect`) and only
  unknown types become `PinType::Unspecified` rather than being dropped.

### Basic Schematic Engine

#### Task 1.7: Netlist Generation — ✅ complete
- **Owner:** Schematic Lead
- **Deliverable:** Netlist data structure + generation from schematic
- **Dependencies:** Tasks 1.5, 1.6
- **Acceptance Criteria:**
  - `Netlist` struct with: nets, components, connections
  - Can generate netlist from a basic schematic graph
  - Can export netlist to/from KiCad format
- **Done:** `schematic::netlist::{Netlist, Connection, PinRef}` and a working
  `generate_netlist` for symbol/net data, plus deterministic KiCad netlist
  export (`to_kicad_netlist`): sorted components and nets, codes from 1,
  escaped strings and a single trailing newline. Studio's File → Export →
  Netlist writes the KiCad E-format netlist through `export_kicad_netlist`
  with component values, footprints and sheet paths from schematic data.
- **Remaining (deferred):** KiCad netlist import.

#### Task 1.8: Schematic Graph Operations — 🚧 partial
- **Owner:** Schematic Lead
- **Deliverable:** Graph data structures for wires, junctions, labels
- **Dependencies:** Task 1.6
- **Acceptance Criteria:**
  - Can add/remove wires and junctions
  - Can create/hierarchical labels
  - Can navigate between schematic sheets
- **Done:** a connectivity `Graph` with `from_netlist`, node/edge counts, and
  deterministic read-only traversal: `edges_for`, `neighbours`, `is_connected`
  (BFS) and `connected_components`.
- **Remaining:** editing operations (add/remove wires and junctions), label
  semantics, hierarchical sheet navigation.

#### Task 1.9: Basic Electrical Rule Checking — 🚧 partial
- **Owner:** ERC Lead
- **Deliverable:** Simple ERC rules implementation
- **Dependencies:** Tasks 1.7, 1.8
- **Acceptance Criteria:**
  - Can detect obvious errors: unconnected pins, power/ground nets
  - Can report ERC results in structured format
  - Can integrate with basic schematic operations
- **Done:** `run_erc` with structured `ERCResult`/`Violation` output and five
  deterministic rules: `net-single-pin`, `unconnected-pin` (warnings) and
  `duplicate-net-name`, `duplicate-symbol-name`, `self-connection` (errors).
- **Remaining:** power/ground-net rules, integration with editing operations.

### Testing & QA Infrastructure

#### Task 1.10: Unit Test Framework — ✅ complete
- **Owner:** QA Lead
- **Deliverable:** Test directory structure, example tests
- **Dependencies:** Task 1.1
- **Acceptance Criteria:**
  - `cargo test` runs successfully
  - At least 3 baseline unit tests written for core data structures
  - Test coverage report generated
- **Note:** 410 tests pass across the workspace. The `Coverage` CI job runs
  `cargo llvm-cov` and uploads `lcov.info` as a build artifact.

#### Task 1.11: Integration Test Harness — ✅ complete
- **Owner:** QA Lead
- **Deliverable:** Test fixtures for project load/save cycles
- **Dependencies:** Task 1.5
- **Acceptance Criteria:**
  - Can load a supported `.kicad_pcb` board and save it back
  - Round-trip preserves the documented board subset
  - Can detect and report unsupported data during import/export
- **Done:** `kai-cad/tests/smoke.rs` exercises cross-crate round trips,
  including JSON project save/load. `kicad-parser` now imports/exports the
  supported `.kicad_pcb` subset, reports skipped constructs as warnings, and
  has fixture coverage for layers, nets, pads, tracks, vias and outlines.
- **Done (P2):** `sym-lib-table`/`fp-lib-table`, semantic zones/arcs/graphics/
  keepouts/DRC rules and a 19-board / 19-project KiCad 10 template corpus. Only
  custom-pad primitives, dimensions and full-fidelity formatting remain outside
  the documented subset.

### Phase 1 Completion Criteria

- [x] `cargo check` passes across all workspace crates
- [x] `cargo clippy` passes with no warnings
- [x] Basic project CRUD operations work (create, load, save) — JSON and SQLite
- [x] Basic schematic symbol management works — libraries parse and persist
- [x] Netlist generation/export works for simple circuits — generation and
      deterministic KiCad export
- [x] ERC catches basic rule violations — five rules incl. unconnected pins and
      duplicate names
- [x] Unit and integration test infrastructure in place
- [x] CI/CD pipeline running on GitHub Actions

### Week-by-Week Breakdown

| Week | Focus | Key Deliverables |
|------|-------|------------------|
| **1** | Project scaffolding | Cargo workspace, CI/CD, toolchain config |
| **2** | Engineering database | Schema design, Project model, basic CRUD |
| **3** | Symbol management | Symbol data structures, library loading |
| **4** | Schematic engine | Netlist generation, graph operations, basic ERC |

### Status note

Weeks 1–4 (Phase 1) are complete and verified. Week 4 added deterministic
KiCad netlist export, graph traversal helpers, two ERC rules and 16 new tests,
bringing the total from 110 to 126. Week 5 began Phase 2 with board-outline
geometry, layer-stack validation and JSON footprint libraries, adding 18 tests.
Week 6 added distance primitives, track/via dimensions and an eight-rule DRC,
adding another 18 tests. A follow-up limit-hardening pass added validated and
persisted rules, dedicated via limits and a same-net clearance exemption, with
9 more tests. Week 7 added deterministic single-layer routing, pad copper,
via-to-track clearance and SQLite PCB-design persistence, with 17 more tests,
for a total of **188 passing tests**. Week 8 added deterministic multi-layer
routing, through-via insertion with per-layer clearance checks, and a
via-network field so generated copper is exempt from its own clearance checks,
with 17 more tests for a total of **205 passing tests**. Week 9 added atomic
project edit transactions, validated kAI suggestion application and undo/redo,
with 20 more tests for a total of **225 passing tests**. Week 10 added
permission-checked collaborative edits, transaction-linked version digests and
deterministic sync staging, with 19 more tests for a total of **244 passing
tests**. Week 11 added bounded multi-step undo/redo history with redo-branch
clearing and capacity eviction, with 19 more tests for a total of **263
passing tests**. Week 12 added validated local plugin manifests, deterministic
registry ordering and duplicate rejection, and deterministic directory
discovery, with 19 more tests for a total of **282 passing tests**. Week 13
added SQLite-backed plugin CRUD in schema v5, with 10 more store tests. Week 14
added persisted activation state, capability filters and schema v6, with 5 more
store tests. Week 15 added the `kai-cad plugins` management CLI and four
end-to-end CLI tests, for a total of **301 passing tests**. `cargo check`,
`cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --
--check`, `cargo doc --workspace --no-deps`,
`python3 scripts/check_markdown_links.py` and `cargo build --workspace
--release` all succeed. See [Week 1 tasks](#week-1--project-scaffolding-historical-record) for Week 1
evidence and [Week 16 brief](#week-16--foundation-release-readiness) for the Week 16
(beta readiness) work order.

#### Phase 2 completion status

Phase 2's functional PCB/renderer scope is also complete: rotated pads,
blind/buried vias, deterministic push-and-shove rip-up/reroute, interactive
route preview/commit/cancel, and a deterministic headless software 2D/3D
renderer. These additions brought the total to **319 passing tests**. A later
post-Phase-2 Studio GUI shell added 12 more, for **331 passing tests**; a
further interactive track-routing increment added 11, for **342 passing
tests**. The KiCad PCB compatibility increment added 9 parser tests and 2 PCB-model
tests, for a total of **353 passing tests**. The subsequent KiCad file-
interchange increment added 5 schematic tests, 1 standalone-footprint test and
5 corpus tests, for **364 passing tests**. Native Studio `.kicad_pcb` open/save
and layer-id mapping added 2 tests, and KiCad 10 name-only net references added
1, for **367 passing tests**. The P2 interoperability increment added 17 tests
for semantic zones/arcs/graphics/keepouts, shape-aware DRC, library tables and
project DRC rules, for **384 passing tests**. A GUI viewport-navigation
increment added wheel zoom, drag panning and fit-to-board, with 3 renderer and
2 GUI tests, for **389 passing tests**. A schematic-workspace increment added
`.kicad_sch` open/save, a pan/zoom canvas and two-point wire capture with
undo/redo, with 12 GUI tests, for **401 passing tests**. A board-selection
increment added click selection for footprints, tracks and vias, 0.5 mm
nudging, footprint rotation/flipping, object deletion and rotated-pad 2D
rendering, with 8 GUI and 1 renderer test, for **410 passing tests**. Studio
provides board viewing, 2D zoom/pan, native open/save, DRC, undoable track
routing, board-object editing and a schematic capture workspace with project
library placement, hierarchy editing, connectivity/ERC and editing polish, but
not yet footprint placement from a library. The CLI imports/exports the documented
`.kicad_pcb` subset with semantic board objects, shape-aware pads, project DRC
rules and library tables; `.kicad_sch`, `.kicad_mod` and `.kicad_pro`
file-level conversion is available. `project bundle` follows the hierarchy and
copies project-local libraries. Custom-pad primitives and dimensions remain
source-preserved. The Vulkan GPU backend is
still deferred; the renderer is CPU software rasterization. Week 16 release
hardening is next; full KiCad parity is tracked separately in
[KiCad parity program](#kicad-parity-program).

---

## Week 1 — Project scaffolding (historical record)

> **Historical record.** The flat package paths below describe the original
> Week 1 structure and are intentionally preserved as evidence. Current
> packages live under `crates/`; use the [documentation index](README.md) and
> [development guide](DEVELOPMENT.md) for the current layout and commands.

### Goal
Set up the foundational project structure, tooling, and initial development environment.

### Tasks

#### Task 1.1: Initialize Cargo Workspace
- Create a Cargo workspace for KaiCad (the binary is `kai-cad`; the root
  manifest is virtual and has no `[package]` section)
- Structure:
  - Root directory with `Cargo.toml` (workspace)
  - `core/` crate (shared types, enums, traits)
  - `schematic/` crate (schematic-specific functionality)
  - `pcb/` crate (PCB-specific functionality)
  - `renderer/` crate (Vulkan rendering)
  - `ai/` crate (AI subsystem)
  - `collab/` crate (collaboration features)
- **Deliverable:** Working `Cargo.toml` workspace with all crates initialized
- **Verification:** `cargo check` runs without errors

#### Task 1.2: Configure CI/CD Pipeline
- Create GitHub Actions workflow at `.github/workflows/ci.yml`
- Configure to run on push and pull requests to main branch
- Include steps for:
  - Checkout code
  - Setup Rust (stable version)
  - `cargo check` - syntax verification
  - `cargo test` - run tests (will be empty initially)
  - `cargo clippy` - linting
- **Deliverable:** Working CI pipeline that runs on every push
- **Verification:** ✅ CI run succeeded on GitHub Actions (see status below)

#### Task 1.3: Set Up Rust Toolchain Configuration
- Create `rust-toolchain.toml` specifying stable Rust version
- Create `.clippy.toml` with recommended lints enabled
- Create `rustfmt.toml` for formatting configuration
- **Deliverable:** All toolchain configuration files in place
- **Verification:** `cargo clippy` and `cargo fmt` run without errors

#### Task 1.4: Initialize Core Crates
- Initialize `core/` crate:
  - Define basic data structures: `Project`, `Component`, `Symbol`, `Net`, `Sheet`
  - Implement basic serialization/deserialization interfaces
- **Deliverable:** `core` crate with basic data model
- **Verification:** `cargo test` in `core/` crate passes

#### Task 1.5: Set Up Project Management
- Create `docs/` directory for project documentation
- Create `examples/` directory with minimal example code
- Create `benches/` directory for performance benchmarks
- **Deliverable:** Standard Rust project structure directories in place
- **Verification:** `tree` command shows proper directory structure

### Week 1 Completion Criteria

- [x] Cargo workspace initialized with proper crate structure
- [x] CI/CD pipeline configured and passing on first run
- [x] Rust toolchain properly configured
- [x] Core crate with basic data structures implemented
- [x] Project structure follows Rust best practices

### Status (verified 2026-11-11)

Verification was run locally on Linux with `rustc 1.99.1` / `cargo 1.99.1`
(the workspace pins the `stable` channel, MSRV 1.85).

| Command | Result |
|---------|--------|
| `cargo build --workspace --all-targets` | **pass** — no warnings |
| `cargo build --workspace --release` | **pass** — release binaries built, no warnings |
| `cargo test --workspace` | **pass** — 71 tests, 0 failed |
| `cargo run -q -p kai-cad` | **pass** — banner + self-check: `self-check: ok` |
| `cargo run -q -p kai-cad -- --help` / `--version` | **pass** — usage and version printed, exit code 0 |
| `cargo run -q -p core --example project_roundtrip` | **pass** — JSON round trip printed, id/name/version asserted equal |
| `cargo run -q -p pcb --example board_outline` | **pass** — rounded-rectangle outline summary printed |
| `cargo bench -p core --no-run` | **pass** — Criterion 0.5.1, bench target `serialization` compiled |
| `cargo bench -p core --bench serialization -- --warm-up-time 0.2 --measurement-time 0.5 --sample-size 10` | **pass** — ≈380 µs serialize, ≈335 µs deserialize (100 symbols, 100 nets) |
| `cargo fmt --all -- --check` | **pass** — clean, no configuration warnings |
| `cargo clippy --workspace --all-targets -- -D warnings` | **pass** — no warnings across libs, bins, tests, examples and benches |
| `cargo doc --workspace --no-deps` | **pass** — documentation builds with no warnings |
| GitHub Actions CI (commit `c864fbb`) | **success** — [run 43965323831](https://github.com/sneakylizard123-4/KaiCad/actions/runs/43965323831), `completed / success`, 1m35s (the earlier `ecfbf17` run 43071969392 also passed) |

Test suite breakdown (71 total): `ai` 8, `collab` 9, `core` 15, `pcb` 13,
`renderer` 5, `schematic` 15, `kai-cad/tests/smoke.rs` 6.

Deliverables for Task 1.5:

- `docs/ARCHITECTURE.md`, `docs/DEVELOPMENT.md`, `docs/CONTRIBUTING.md`
- `core/examples/project_roundtrip.rs`, `pcb/examples/board_outline.rs`
- `core/benches/serialization.rs` (Criterion, `harness = false`)

**Task 1.2:** verified. The workflow `.github/workflows/ci.yml` runs
formatting, compilation, Clippy with `-D warnings`, documentation, tests and a
release build; the run linked above completed successfully.

### Final commit

Week 1 was committed as **`c864fbb` — `feat(workspace): finalize Week 1
deliverables`**. The working tree was clean after the commit and CI passed on
that commit.

### Next step

This document records Week 1 evidence and is intentionally historical. For the
current state, see [`README.md`](../README.md) and
[KiCad parity program](#kicad-parity-program). The tree has since added SQLite
persistence, schematic/PCB engines, Studio, and `.kicad_pcb`/`.kicad_sch`/
`.kicad_mod`/`.kicad_pro` file interchange; Week 1's JSON persistence API still
works.

### Post-review fixes

After the first Week 1 review the following issues were fixed:

- **Consolidated duplicate types** — a single `schematic::netlist::Netlist`,
  `core::ChangeProposal` shared by `ai`/`collab`, and `core` PCB primitives
  (`PcbOutline`, `PcbLayer`, `Stackup`, `Point`) used by `pcb`.
- **Removed unused dependencies** — dropped `petgraph` from `schematic`, and
  `chrono`/`collab` from `pcb`, and `core`/`serde_json`/`uuid` from
  `renderer` (which now has no workspace dependencies).
- **Deleted orphaned code** — removed `pcb/src/versioning.rs` (versioning lives
  in `collab`) and a corrupted tracked file left by a bad write.
- **Fixed `CollabManager::create_session`** — it now uses the passed
  `project_id` and seeds an `Owner` participant.
- **Replaced the copied `collab` module in `renderer`** — `renderer` had no
  workspace dependencies at that point; it later gained a `pcb` dependency for
  board rendering.
- **Added a real serialization API** — `core::serialization` with
  `to_json`/`to_json_pretty`/`from_json`/`save`/`load` and `Project` helpers.
- **Added `--help`, `--version` and a subsystem self-check** to the `kai-cad`
  binary, plus `kai-cad/tests/smoke.rs` for cross-crate integration.
- **Committed `Cargo.lock`** — it was previously ignored.
- **Added workspace package metadata** — shared `version`, `edition`,
  `rust-version = "1.85"`, `license`, `repository` and `publish = false`.
