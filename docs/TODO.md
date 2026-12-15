# KaiCad TODO

A living list of completed work and upcoming tasks. Start with the
[documentation index](README.md). For the foundation roadmap see
[`PLAN.md`](PLAN.md); for the full-KiCad parity program see
[`KICAD_PARITY.md`](KICAD_PARITY.md); for the immediate release pass see
[`NEXT_AGENT_PROMPT.md`](NEXT_AGENT_PROMPT.md). All workspace packages live
under `crates/`; commands continue to use their unchanged Cargo package names.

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

## 🚧 Editor KiCad-parity implementation

The proposed vertical-slice sequence is in
[`EDITOR_PARITY_PLAN.md`](EDITOR_PARITY_PLAN.md). This is separate from the
Week 16 foundation release-readiness brief; neither implies feature parity.

- [x] Audit schematic and PCB editor gaps against KiCad 10
- [x] Record the editor-parity sequence, dependencies and acceptance gates
- [x] M1: schematic component/wire selection, Value/Footprint editing and wire deletion with undo/redo and round-trip tests
- [x] UI-1: KiCad 10 visual shell, schematic junction/no-connect/label placement, PCB grid/layers/named nets and DRC focus
- [x] UI-2: KiCad-source-derived continuous wire chains, preview controls, Shift grid override and no-connect toggling
- [x] UI-3: KiCad 10.99 Project Manager launcher, original assets, recent projects and New/Open Project validation
- [ ] M2: real library-symbol graphics and pin geometry
- [ ] M3: component placement, drawing and annotation basics
- [ ] M4: geometry-derived connectivity and integrated ERC
- [ ] PCB-1: standalone explicit-file footprint placement, board-local nets and stable footprint identity
- [ ] M5: integrated projects, forward annotation, footprint placement and ratsnest
- [ ] PCB-2: core PCB object and route editing
- [ ] PCB-3: board shapes, zones and constrained copper
- [ ] M7: manufacturing and project outputs

## 🚧 Next — Week 16: Foundation release readiness

See [`NEXT_AGENT_PROMPT.md`](NEXT_AGENT_PROMPT.md) for the full brief.

- [ ] Harden CLI argument handling and cover edge cases end to end
- [ ] Add a user guide for build, plugin management and limitations
- [ ] Add performance baselines without timing assertions
- [ ] Complete the release checklist and compatibility audit
- [ ] Target: ≥465 tests, clippy/fmt/doc/link/release clean

## 🚧 Full KiCad parity — post-beta program

See [`KICAD_PARITY.md`](KICAD_PARITY.md) for the gap matrix, exit
criteria and sequence. The 16-week plan is a foundation, not a claim of parity.

- [ ] Integrated project document owning schematic and PCB
- [ ] Full schematic capture: real symbol placement, annotation, hierarchy and geometry-based connectivity
- [x] `.kicad_pcb` supported-subset read/write, CLI conversion and unknown-construct preservation
- [x] `.kicad_pro` / `.kicad_sch` / `.kicad_mod` file-level read/write and unknown-node preservation
- [x] Semantic zones/arcs/graphics/DRC rules, library tables and a broad KiCad 9/10 corpus
- [ ] Custom pad primitive semantics, dimensions and full-fidelity setup fields
- [ ] Footprint placement/editing, zones, net classes, differential pairs and length matching
- [ ] Gerber, drill, BOM and pick-and-place outputs
- [ ] Symbol/footprint editors, scripting, collaboration transport and complete kAI

## ⬜ Later milestones

### Phase 1
- ✅ Complete (Weeks 1–4, basic schematic engine)

### Phase 2 — PCB core (Weeks 5–8)
- ✅ Board outline, layers and stackup (Week 5)
- ✅ Footprint library loading (Week 5)
- ✅ Push-and-shove routing (Phase 2 completion)
- ✅ Interactive routing (Phase 2 completion)
- ✅ Deterministic DRC (Week 6)
- ✅ Deterministic single-layer grid routing (Week 7)
- ✅ Multi-layer routing with vias (Week 8)
- ✅ Pad rotation, blind/buried vias (Phase 2 completion)
- ✅ Push-and-shove and interactive routing (Phase 2 completion)
- ✅ Basic 2D/3D software renderer (Phase 2 completion; Vulkan GPU backend deferred)

### Custom GUI (post-Phase-2 increment)
- ✅ Native `gui` crate and `kai-cad-gui` binary using eframe/egui
- ✅ Document launcher with new/open/demo actions and session-only recent documents
- ✅ Native `.kicad_pcb` open/save (JSON optional), demo board, 2D/3D software viewport, DRC and stackup/footprint inspection
- ✅ Keyboard shortcuts, drag-and-drop opening and headless state tests
- ✅ Click-to-route track editing with DRC preflight and undo/redo
- ✅ 2D wheel zoom, drag panning and fit-to-board (`+`/`-`/`0`)
- ✅ Schematic workspace with `.kicad_sch` open/save, pan/zoom, Select/Wire tools, component/wire selection, existing Value/Footprint editing, wire deletion and shared undo/redo
- ✅ Board-object selection, nudging, footprint rotation/flipping and deletion
- ⬜ Footprint placement from a library, pad/via editing and full transactional board editing
- ⬜ Native file picker, selection/measurement tools and continuous DRC
- ⬜ Schematic symbol graphics, symbol/label placement, annotation and cross-probing
- [x] Decide GUI scope and slot it into the roadmap (editable PCB shell after Phase 2; full parity later)

### Phase 3 — kAI & collaboration (Weeks 9–12)
- ✅ Transactional kAI suggestion application (Week 9)
- ✅ Permission-checked collaborative edits and version history (Week 10)
- ✅ Multi-step edit history and redo branching (Week 11)
- ✅ Plugin manifest registry and discovery (Week 12; execution deferred)
- ⬜ Circuit optimization suggestion generation
- ⬜ Project sharing and real-time sync transport
- ✅ Plugin persistence, activation and CLI management (Weeks 13–15)
- ⬜ Dynamic plugin loading and sandboxing

### Phase 4 — Polish & release (Weeks 13–16)
- ✅ SQLite plugin registry, activation state and CLI (Weeks 13–15; schema v6)
- ⬜ Performance baselines
- ⬜ User guides and API reference
- ✅ KiCad 9/10 P2 file-interchange QA for the documented subset; P0/P1 semantic project compatibility remains deferred
- ⬜ Beta release

## 🏠 Housekeeping

- [x] Add a Markdown link checker to CI (`scripts/check_markdown_links.py`)
- [x] Add coverage reporting to CI (`cargo-llvm-cov`, `lcov.info` artifact)
- [x] Group all workspace packages under `crates/`, move `PRD.md` and `TODO.md`
  into `docs/`, add a documentation index and update repository paths without
  changing Cargo package names or commands
- [ ] Add SPDX license headers to new files as they are substantially rewritten
- [ ] Keep `Cargo.lock` committed
- [ ] Maintain `docs/NEXT_AGENT_PROMPT.md` as the active brief
