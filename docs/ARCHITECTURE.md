# KaiCad Architecture

> **Status: pre-alpha.** This document describes the intended architecture
> and the code that exists today. The data model, schematic and PCB engines,
> DRC, routing, software renderer, persistence, collaboration primitives and a
> desktop GUI editor/inspection shell are implemented and tested; full board and
> schematic editing, semantic KiCad project compatibility, the Vulkan GPU backend,
> AI generation and real-time transport remain incomplete. Do not read this as
> a description of a finished EDA application.
>
> Weeks 1 (workspace, core data model, CI), 2 (SQLite engineering database),
> 3 (symbol libraries and KiCad file interchange), 4 (schematic engine),
> 5 (PCB core), 6 (PCB geometry and DRC), 7 (deterministic single-layer
> routing), 8 (multi-layer routing with vias), 9 (transactional kAI
> application), 10 (collaborative edit sessions), 11 (multi-step edit
> history), 12 (plugin manifests and discovery), 13 (SQLite plugin registry),
> 14 (plugin activation and capability queries), 15 (plugin CLI) and the
> Phase 2 completion pass (rotated pads, blind/buried vias, push-and-shove,
> interactive routing and the software renderer) are complete. A post-Phase-2
> Studio shell adds native `.kicad_pcb` open/save, board viewing, inspection, DRC,
> click-to-route track editing and board-object selection/move/rotate/flip/delete,
> plus `.kicad_sch`/`.kicad_mod`/`.kicad_pro`
> file interchange, semantic zones/arcs/graphics/keepouts, library tables and
> shape-aware DRC, and a KiCad-style schematic workspace with parsed symbol
> arcs/text and pin decorations, body/pin-aware selection, component pointer
> drag-to-move, nudge/rotate/mirror/delete, Reference/Value/Footprint/custom-field editing
> with per-field Show checkboxes and the KiCad-style E Symbol Properties dialog
> (General, Pin Functions and Embedded Files tabs), editable Pin Functions and
> Simulation Model dialogs, the library Symbol Editor with preview and
> validation, embedded-file management, direct field-text dragging and live
> connected-drag preview, multi-bend dogleg and T-interior wire reshaping,
> source-aligned
> KiCad schematic menus with Properties/Search/Schematic Hierarchy/Net Navigator/
> automatic Selection Filter panes, connected drag with automatic junction
> normalization, editable wire endpoints, wire vertex and whole-segment drag with live preview,
> split and 45-degree dogleg context actions, wire/junction/no-connect/label placement,
> project-library symbol and power placement, child-sheet hierarchy editing and
> sheet-pin sync, geometry-derived nets and KiCad-keyed ERC rules/markers with
> persisted severities and exclusions, label orientation editing, find/replace,
> Symbol Fields Table, autosave/backup and per-project display settings. The
> P2 KiCad interoperability milestone is complete. The workspace has 854 passing
> tests.

KaiCad is a Rust workspace containing a shared data model, per-domain engines,
a deterministic software renderer, an AI subsystem (`kAI`), a collaboration
layer, a native desktop editor/inspection shell and a thin CLI binary. All
eleven packages live under `crates/`; the root `Cargo.toml` is a virtual manifest
with `members = ["crates/*"]`. This directory grouping does not change Cargo
package names, module boundaries or dependency directions. Product requirements,
plans and contributor guides live under `docs/`; see the
[documentation index](README.md). The long-term goal is a complete EDA
application that is **not** a wrapper around KiCad (see [`PRD.md`](PRD.md)).

## Crate graph

```mermaid
graph TD
    app["kai-cad<br/>(CLI binary)"]
    gui["gui<br/>KaiCad Studio"]
    core["core<br/>shared data model"]
    schematic["schematic<br/>netlist · graph · ERC"]
    pcb["pcb<br/>footprint · layer · drc · routing"]
    renderer["renderer<br/>software 2D/3D"]
    ai["ai (kAI)<br/>suggest · validate"]
    collab["collab<br/>sessions · versioning · sharing"]
    plugin["plugin<br/>manifests · registry"]
    store["store<br/>SQLite persistence"]
    kicad_parser["kicad-parser<br/>KiCad file interchange"]

    app --> core
    app --> schematic
    app --> pcb
    app --> renderer
    app --> ai
    app --> collab
    app --> plugin
    app --> store
    app --> kicad_parser

    gui --> core
    gui --> pcb
    gui --> renderer
    gui --> kicad_parser

    kicad_parser --> core
    kicad_parser --> pcb
    schematic --> core
    pcb --> core
    renderer --> pcb
    ai --> core
    ai --> schematic
    collab --> core
    store --> core
    store --> plugin
```

Arrows mean "depends on". `core` sits at the bottom of the graph and must not
depend on any other workspace crate. There are no cross-engine edges between
`schematic` and `pcb`: both depend only on `core`. `renderer` depends on `pcb`
to rasterize a `PcbDesign`; it also keeps `ash` and `serde` for the Vulkan
configuration skeleton and uses `core` only in dev-dependencies. `gui` is a
leaf application crate that depends on `core`, `pcb`, `renderer` and
`kicad-parser`, plus the external `eframe`/`egui` window stack. It is not part
of the data model or the CLI binary.

## Application layering

```mermaid
flowchart BT
    data["Data model<br/>core"]
    schematic["Schematic engine<br/>schematic"]
    pcb["PCB engine<br/>pcb"]
    render["Renderer<br/>renderer (software 2D/3D)"]
    ai["AI subsystem<br/>ai (kAI)"]
    collab["Collaboration<br/>collab"]
    plugin["Plugin metadata<br/>plugin"]
    store["Engineering database<br/>store"]
    cli["CLI / self-check<br/>kai-cad"]
    studio["Studio GUI<br/>gui"]

    schematic --> data
    pcb --> data
    ai --> data
    ai --> schematic
    collab --> data
    store --> data
    store --> plugin
    cli --> data
    cli --> schematic
    cli --> pcb
    cli --> render
    cli --> ai
    cli --> collab
    cli --> plugin
    cli --> store
    studio --> data
    studio --> pcb
    studio --> render
```

The UI layer has two front ends. `kai-cad` is the CLI (`crates/kai-cad/src/main.rs`):
it prints a banner, supports `--help`/`--version`, manages plugins, and runs a
deterministic self-check that calls every subsystem. `kai-cad-gui` is KaiCad
Studio (`crates/gui/`): a KiCad 10-style native eframe window for board viewing,
inspection, layer/grid controls, DRC, 2D track routing and a light-worksheet
schematic editor with parsed symbol graphics and hit testing, project-library
symbol/power placement, recursive child-sheet editing, component transforms and
deletion, field editing with Show checkboxes, the KiCad-style E Symbol Properties
dialog (General, Pin Functions and Embedded Files tabs) with Show Name/Italic/Bold style flags, custom-field renaming and embedded files, the library Symbol Editor window with preview canvas and validation list, editable Pin Functions rows and the Simulation Model dialog for `Sim.*` SPICE fields, direct field-text dragging and live connected-drag preview, editable label text and
orientation, child-sheet properties and sheet pin editing/rename/delete/add/remove/sibling reorder, Symbol Fields Table, modal U/V/F field dialogs, BOM column selection and grouping, SVG/PDF/PostScript/HPGL File → Plot with all-sheet bundle plotting, File → Print, user global and system symbol-library table editing, derived symbols (`extends`), Compare Schematic with File and Local History with side-by-side views,
find/replace, right-click context menus,
geometry-derived connectivity with Net Navigator and ERC markers with
persisted rule severities and exclusions, the eight KiCad schematic menus and
Properties/Search/Schematic Hierarchy/Net Navigator/automatic Selection Filter
panes, plus typed bus/bus-entry/sheet-graphic rendering, continuous bus/line
tools, text/rectangle/circle/arc and bus-entry tools, selection/move/copy/paste/
delete and style/text editing for buses, entries and graphics, bus-label member
expansion with aliases, bus unfolding into entry/wire/label placements,
bus-net synthesis with bus-aware ERC, directive labels and rule areas with
net/component class resolution and `undefined_netclass` ERC, and reused
child-sheet instances with deterministic cloned object ids, plus Tools → Update
PCB from Schematic... (`F8`), which transfers footprints, values, nets and pad
nets from the derived netlist to the project board by reference designator.
Pin selection and dragging, pin drag semantics, non-blocking drag-net
collision markers, two-way schematic/board cross-probing and sibling
project/board loading on direct open are implemented. Footprint/pad editing,
schematic-to-PCB track/clearance rule transfer, class-driven colors/DRC,
complete rule-area semantics, remaining graphic tool dialogs and
text boxes/tables/images remain unimplemented. Project net-class patterns and
explicit assignments edit in Schematic Setup and apply during forward
annotation (UI-47).
Reference/value back annotation from board footprints, symbol
change/rescue/remap and geometric and netlist compare are implemented (UI-43);
UI-44 adds footprint-assignment and matching-field back annotation plus the
forward-annotation options dialog (re-link by reference, delete unlinked
footprints); UI-45 adds missing-field creation, the removal preview, project
net-class limit transfer and all-sheet/graphic compare overlays; UI-46 adds
geographic board re-annotation, CMP footprint-association export/import and
net-name back annotation from pad and track nets.
The AI and collaboration layers are optional: KaiCad must remain usable without
AI, network access or external services (`PRD.md` §1.2, §1.3).

## Core data model

`core` is the single source of truth for design data. Dependencies: `serde`,
`serde_json`, `uuid`, `chrono`. No workspace dependencies.

| Module | Public types / functions | Purpose |
|--------|--------------------------|---------|
| `component` | `Component`, `ComponentProperty` | Instance linking a symbol to a footprint |
| `edit` | `EditTransaction`, `AppliedChange`, `EditError`, `apply`, `undo`, `redo` | Atomic field edits with stale-value checks and reversible transactions |
| `history` | `EditHistory`, `HistoryError` | Bounded undo/redo stacks with redo-branch clearing and capacity eviction |
| `geometry` | `Point`, `segment_distance` | 2D point in millimetres with `distance_to` and `distance_to_segment`; segment-to-segment distance |
| `net` | `Net`, `NetClass` | Named connectivity and design-rule class |
| `pcb` | `PcbOutline`, `BoundingBox`, `PcbLayer`, `LayerKind`, `Stackup` | Board outline with area/perimeter/contains-point/bounds, layers and layer order |
| `project` | `Project`, `SchematicData`, `PcbData`, `ProjectMetadata` | Root document and its sections |
| `proposal` | `ChangeProposal` | Field-level change shared by `ai` and `collab` |
| `serialization` | `Error`, `Result`, `to_json`, `to_json_pretty`, `from_json`, `save`, `load` | JSON encoding and file persistence |
| `sheet` | `Sheet`, `Wire`, `Label` and position/type enums | Hierarchical sheets, wires, labels |
| `symbol` | `Symbol`, `Pin` and direction/position/type enums | Schematic symbol and pins |
| `symbol_library` | `SymbolLibrary`, `SymbolLibrarySource` | Named, project-independent symbol collection and provenance |

All public types derive `serde::Serialize`/`Deserialize`.

### Serialization API

`core::serialization` provides generic helpers plus inherent methods on
`Project`:

```rust
use core::Project;
use core::serialization::{from_json, load, save, to_json, to_json_pretty};

let project = Project::new("demo");
let compact = to_json(&project)?;          // String
let pretty = to_json_pretty(&project)?;    // indented String
let decoded: Project = from_json(&pretty)?;
save(&project, "out/demo.json")?;          // creates parent directories
let loaded: Project = load("out/demo.json")?;

// Equivalent convenience methods:
let compact = project.to_json()?;
let decoded = Project::from_json(&compact)?;
project.save("out/demo.json")?;
let loaded = Project::load("out/demo.json")?;
```

`save` creates missing parent directories and writes pretty JSON. `Error`
distinguishes `Json` and `Io` failures and implements `std::error::Error`.

### Consolidation

The Week 1 cleanup removed the duplicated types that used to blur crate
boundaries:

- **One `Netlist`.** `schematic::netlist::Netlist` is the only definition;
  `schematic::lib.rs` re-exports it. `generate_netlist` and `Graph` both use it.
- **One `ChangeProposal`.** `core::ChangeProposal` is shared by `ai` and
  `collab` (`ai` re-exports it; `collab::sync` re-exports it) instead of each
  crate defining its own.
- **One set of PCB primitives.** `core::pcb::{PcbOutline, PcbLayer, Stackup}`
  and `core::Point` are used by `pcb::PcbDesign`, so the project document and
  the PCB engine speak the same types.
- **Versioning lives in `collab`.** The orphaned `crates/pcb/src/versioning.rs` was
  deleted; `collab::VersioningManager` owns version history.
- **No copied modules.** `renderer` no longer contains a copy of the `collab`
  module; it depends only on `pcb` (and dev-only `core`) for board rendering.

## What each crate owns

### `schematic` — schematic engine

Dependencies: `core`, `serde`, `uuid`. Modules:

- `netlist` — `Netlist`, `Connection`, `PinRef`, `generate_netlist` and
  `to_kicad_netlist`. `generate_netlist` indexes every symbol pin by `Pin::id`,
  walks each net's pins in order, and emits a `Connection` for every adjacent
  pair that resolves to a known pin; unknown pin ids are skipped.
  `to_kicad_netlist` renders a deterministic, pretty-printed S-expression
  document: components and nets sorted, net codes from 1, nodes sorted by
  `(reference, pin, id)`, escaped strings and one trailing newline. It is
  export-only; no KiCad netlist is parsed back into the internal model.
- `graph` — hand-rolled connectivity `Graph` of symbol/net `Node`s and `Edge`s.
  `Graph::from_netlist` builds one node per symbol and per net, and one edge per
  connection whose endpoints are known symbols; `node_count`/`edge_count`
  report the sizes. `edges_for`, `neighbours`, `is_connected` (BFS) and
  `connected_components` add deterministic read-only traversal; unknown ids
  yield empty or `false` results rather than panics, and net nodes are isolated
  because edges only join symbol pins.
- `erc` — `run_erc`, `ERCResult`, `Violation`, `ViolationSeverity` and the five
  legacy netlist rules listed below.
- `connectivity` — `derive_connectivity`, `run_connectivity_erc`,
  `CONNECTIVITY_ERC_RULES` and `apply_erc_severity_overrides` implement the
  KiCad-aligned physical connectivity graph, pin-conflict matrix and ERC rules
  used by Studio.

### `pcb` — PCB engine

Dependencies: `core`, `serde`, `serde_json`, `uuid`. Modules:

- `board` — `BoardZone` (with thermal gap/bridge and `IslandRemoval`),
  `ZoneFill`, `ZoneKeepout`, `BoardArc`,
  `BoardGraphic`/`BoardGraphicKind`, arc sampling and polygon-distance helpers
  used by DRC and the KiCad parser.
- `footprint` — `Footprint` (with a stable `id`, board `position`, `rotation`
  and side `layer`, plus `rotate_by`/`flip` and the shared `placed_pads`
  transform), `PlacedPad` (board-space pad centre, absolute rotation, net and
  shape outline), `PadPosition` (with copper `width`/`height`, KiCad-axis
  absolute `rotation` in degrees and optional `net_id`), `PadType`, `PadShape`
  (rect, roundrect, oval, circle, trapezoid), `PadPosition::local_outline`,
  `rotate_board_xy`, `Outline`,
  `OutlineShape::{Rectangle, RoundedRectangle}`, plus `FootprintLibrary`
  (`sorted`, `find`, `to_json`, `from_json`, `save`, `load`) and
  `FootprintLibraryError`. Missing placement and pad-size fields default, so
  older libraries still load. Libraries are KaiCad's own JSON with two-space
  indentation and one trailing newline; duplicate names are rejected on load.
  KiCad `.kicad_mod` read/write is a separate `kicad-parser` interchange path.
- `layer` — `LayerStack` (`new`, `push`, `len`, `is_empty`, `copper_layers`,
  `find`) over `core::PcbLayer`, plus `validate(&Stackup)` and
  `copper_layers_in_stackup(&Stackup)`. Validation reports `LayerIssue`s of
  kind `DuplicateId`, `DuplicateName`, `EmptyName`, `MissingFromStackup` and
  `NonCopperInStackup`, sorted by `(layer_id, kind)`.
- `drc` — `DrcRules` (validated, serde-friendly, stored on the design),
  `DrcRulesError`, `DrcSeverity`, `DrcViolation`, `DrcReport` and `run_drc`, a
  pure function implementing clearance, track, via, pad, pad-rotation,
  zone-fill and keepout rules plus rule-set validation and differential-pair
  gap/length checks. Effective limits include net classes and custom rules;
  invalid rule sets report `rule-setup`. Via spans may be through, blind or
  buried as long as both endpoints are copper; same-layer and non-copper spans
  are errors.
- `routing` — `Router`, `RoutingAlgorithm::{PushAndShove, LengthMatching,
  Hybrid}`, `RoutingOptimization`, `RouterConfig` (grid, bend cost, expansion
  limit, `allow_vias`, via cost/limit/dimensions, `allow_blind_buried`,
  `max_shoved_tracks`, `corner_style` and `corner_radius`), `RouteRequest`,
  `RouteError`, `RouteResult` (tracks, vias and `arcs`), `RouteCornerStyle`,
  `route_multilayer`, `apply_corner_style`, `route_push_and_shove`,
  `PushAndShoveResult`, `DeleteRerouteResult`, `delete_and_reroute` and
  `InteractiveRouter`. A* state is `(node, layer, direction)` plus the via
  count; in-layer moves avoid tracks, vias and pads with the design's
  clearance, and a via transition stays on the node, costs `via_cost` and
  moves to another copper layer. Candidate vias must clear every spanned layer
  and satisfy `via-drill` and annular-ring limits; they are through vias by
  default and span only the layer change when `allow_blind_buried` is set.
  Tracks are split at layer changes and simplified per layer; ids are UUIDv5
  values over the request and segment. `route` disables via insertion and
  returns the tracks only. `route_push_and_shove` tries a bounded, id-sorted
  rip-up and reroute when a direct route returns `NoPath`. `InteractiveRouter`
  keeps a preview separate from the design until `commit`, with `cancel` and
  `preview_result` helpers. Same-net tracks and vias are traversable, so a
  route can start or T off existing copper; other nets remain obstacles.
  `Sharp` leaves routes as polylines; `Mitre` replaces bends with chamfers;
  `Arc` splits tracks around circular fillets stored as `BoardArc` copper.
- `geometry` — bounds, hit testing and measurement predicates shared by the
  GUI and engine: `Bounds`, `footprint_bounds`, `track_bounds`, `via_bounds`,
  `zone_bounds`, `board_graphic_bounds`, `footprint_hit`, `track_hit`,
  `via_hit`, `zone_hit`, `board_graphic_hit`, `footprint_inside_board`,
  `bounds_inside_rect`, `track_length`, `measure` and simple-polygon
  `validate_outline_points`.
- `edit` — validated semantic property edits (`FootprintUpdate`, `PadUpdate`,
  `TrackUpdate`, `ViaUpdate`, `ZoneUpdate`, `GraphicUpdate`, `BoardEditError`)
  and atomic `PcbDesign` methods `update_footprint`, `update_pad`,
  `update_track`, `update_via`, `update_outline`, `add_zone`, `update_zone`,
  `add_graphic` and `update_graphic`; stale fills clear when a zone's net,
  layers, polygons, priority, keepout flags, thermal settings or island mode
  change.
- `constraints` — `NetClass`, `CustomRule`, `DifferentialPair`,
  `ConstraintError`, `LengthParseError` and unit-aware `parse_length_mm`
  (mm/mil/in/cm); `PcbDesign` setters validate all input before changing the
  design, and effective clearance/width/via/annular limits resolve global
  rules, custom rules and net classes.
- `pour` — `PourConfig`, `PourError` and `fill_zones`, a deterministic grid
  pour that precomputes bounds, obstacles, pad copper, keepout shapes and
  thermal/island shapes, replaces retained fills, clips cells to the zone and
  board outlines, merges vertical runs into `ZoneFill` rectangles per copper
  layer, samples copper arcs finely, accounts for keepouts, priority,
  same/foreign nets, tracks, arcs, vias and pads, adds four-axis thermal spokes
  around same-net pads and vias and removes unanchored islands according to
  `IslandRemoval` when the zone has a same-net anchor.
- `lib.rs` — `PcbDesign` (`outline`, `layers`, `stackup`, `footprints`,
  `tracks`, `vias`, `zones`, `arcs`, `graphics`, `rules`, `net_classes`,
  `custom_rules`, `differential_pairs`) built on
  `core::PcbOutline`/`core::PcbLayer`/`core::Stackup`/`core::Point`, plus
  `Track` (copper `width`, default `0.25` mm), `Via` (optional `net_id`,
  `diameter`/`drill`, defaults `0.6`/`0.3` mm) and the semantic zone/arc/
  graphic types in `pcb::board`. Footprint ids are preserved or assigned
  deterministically by `ensure_footprint_ids`; `footprint_by_id`,
  `placed_pads`, `create_net` and `assign_pad_net` provide PCB-1 board APIs;
  `Footprint.value` is semantic.   `Footprint.graphics` stores footprint-local
  `fp_line`/`fp_rect`/`fp_circle`/`fp_arc`/`fp_poly` shapes on their layer
  ids, plus visible `fp_text user` items as text graphics with `${REFERENCE}`
  and `${VALUE}` expanded for drawing; `reference_text` and `value_text`
  store Reference/Value field placement, size, thickness, layer, visibility
  and outline-font glyph polygons parsed from `property`/`fp_text`.
  Flipping a footprint mirrors local `y` and swaps standard top/bottom layer
  ids on its graphics and field text. KiCad export writes the modeled
  graphics and field placements and rewrites preserved Reference/Value
  `property`/`fp_text` nodes. Missing fields load with their defaults, so
  older documents still open.

`PcbDesign::copper_layer_count` is implemented and honours the stackup.
`copper_layer_ids` exposes stackup order and `net_ids` returns sorted, unique
assigned nets from tracks, vias and pads. Outline geometry lives on
`core::PcbOutline`: `signed_area`, `area`,
`perimeter`, `contains_point` (even-odd ray casting with boundary-inclusive
edges) and `bounding_box`. Design-rule checking lives in `pcb::drc`; single-
layer and multi-layer grid routing, push-and-shove and interactive sessions
live in `pcb::routing`. DRC uses each pad's rect/roundrect/oval/circle/
trapezoid outline; routing still treats pads as oriented rectangles.
`PcbDesign::via_kind` classifies through, blind and buried spans without
depending on start/end order.

### `renderer` — deterministic software renderer

Dependencies: `pcb`, `ash` and `serde`; `core` is a dev-dependency. Public
modules: `window`, `framebuffer`, `device`, `swapchain`, `render_pass`,
`pipeline`; `scene` is private rasterization code.

- `RendererConfig { window: WindowConfig, vsync, background }` and
  `WindowConfig { title, width, height, resizable, fullscreen }` with
  `aspect_ratio()`.
- `Color` is RGBA8. `Framebuffer` owns tightly packed RGBA rows, supports
  `pixel`/`clear` and writes binary PPM with `save_ppm`.
- `ViewMode::{TwoD, ThreeD}` selects the projection.
- `BoardView { center, zoom, visible_layers }` and `BoardTransform::for_view`
  add explicit 2D zoom and pan; `Renderer::render_pcb_view` renders that 2D
  view, `render_pcb_with_view` renders either projection with the same layer
  filter, and `render_pcb` keeps the automatically fitted framing with every
  layer visible. An empty `visible_layers` list shows all layers; non-copper
  layer ids filter graphics, the outline and keepout/zone outlines as well as
  copper.
- `Renderer::new` allocates the framebuffer and rejects zero or oversized
  images; the depth buffer is allocated on the first 3D render. `render`
  clears the background; `render_pcb`, `render_pcb_with_view` and
  `render_pcb_with_camera` rasterize a `PcbDesign` synchronously.
- `Camera` stores eye/target/up, vertical field of view and near plane;
  `Camera::fit` frames the board automatically for 3D.

The 2D view clears to the board background (the same colour as the unfilled
board), draws copper and copper zone fills in stackup order, then pads, vias,
zone outlines, board graphics, footprint graphics and field text, and the
board outline; surface-mount pads follow their footprint copper layer,
through-hole pads stay visible while any copper layer is visible, and hiding
`Edge.Cuts` hides the outline. Footprint graphics rotate with the footprint
and follow local `y` mirroring when the footprint is flipped. Silkscreen uses
KiCad-like pale yellow (`F.SilkS`) and pink (`B.SilkS`) colours; fabrication
lines are grey, courtyards magenta and other graphics light grey. Board
`gr_text` and visible Reference/Value field text are drawn with a built-in
3×5 stroke font in board space. The 3D view extrudes the
outline sides, draws flat board and zone-fill top faces with scanline fills and
exact plane depth, draws copper, pads and via prisms, projects them through the
camera and uses a depth buffer with flat shading. The layer filter applies to
both views, and the 3D view shows a "Rendering 3D view…" label while the
worker prepares the first 3D image. The 2D zoom range is `0.01..=32.0`.
Output is deterministic for a given design, camera and size. The
renderer itself uses no window, GPU or Vulkan loader; the Studio GUI presents
the resulting texture in an eframe window. The GUI rasterizes on a background
worker that drops older requests, renders a half-size preview while the view
moves, replaces the preview with a full-size image after 60 ms without view
changes, and scales the previous texture on screen during that delay so pan
and zoom do not block the UI thread.
`BoardTransform::for_board` exposes the same 2D fit as a board↔pixel mapping,
so viewport clicks and the rasterizer use identical coordinates. `BoardView`
stores the zoom and optional board centre; `BoardTransform::for_view` applies
them, keeping hit-testing and rasterization aligned at every zoom level.

The `ash`-based `device`, `swapchain`, `render_pass` and `pipeline` modules
remain configuration scaffolding for a future Vulkan backend; they are not
part of the software rendering path.

### `ai` — kAI subsystem

Dependencies: `core`, `schematic`, `serde`, `serde_json`, `uuid`. Modules:
`optimizer`, `suggester`, `validator`.

- `kAI`, `kAIConfig`, `kAIError` (the brand spelling is kept with
  `#[allow(non_camel_case_types)]`).
- `OptimizationContext { netlist: schematic::Netlist, current_design_hash,
  constraints }`.
- `SuggestionValidator::validate` implements the deterministic rules listed
  below.
- `kAI::validate_suggestion` runs the validator locally (no network, no model).
- `kAI::apply_suggestion` validates first, applies through `core::edit::apply`
  and returns `AppliedSuggestion { suggestion_id, transaction }`. Invalid or
  stale suggestions leave the project untouched; the transaction supports
  undo/redo.
- `kAI::suggest_optimization` still returns `NotImplemented`; suggestion
  generation and model calls are future work.

The default endpoint is `http://localhost:11434` (a local model server).
Deterministic validation is mandatory and always on; `kAIConfig` exposes no
switch to disable it.

### `collab` — collaboration layer

Dependencies: `core`, `serde`, `serde_json`, `uuid`, `chrono`. Modules:
`versioning`, `sync`, `sharing`, `window`.

- `CollabManager::{new, create_session, session_count, add_participant,
  set_role, can_edit, apply_edit}`. `create_session` seeds an `Owner`;
  `apply_edit` checks membership and role, applies a `core::edit` transaction,
  and bumps the session version only on success. `CollabError` covers unknown
  sessions/participants, duplicate participants, read-only viewers, edit
  failures and history failures.
- `VersioningManager::{new, record, record_transaction, latest,
  find_by_transaction}`. Transaction-linked entries store the transaction id
  and a UUIDv5 digest of the compact project JSON; legacy entries load with
  `None` fields.
- `SyncManager::{stage, drain, staged_count}` plus `pending_changes`; staging
  deduplicates by transaction id and draining preserves insertion order.
- `SharingManager::{share, unshare}` and `Window::new`.

No transport, merge algorithm or real-time sync exists yet.

### `store` — engineering database

Dependencies: `core`, `pcb`, `plugin`, `rusqlite` (with the `bundled` feature),
`serde_json`, `uuid`, `chrono`. Modules: `lib.rs` plus embedded `migrations/`.

- `Store` wraps a `rusqlite::Connection`, enables `PRAGMA foreign_keys = ON`,
  and applies migrations automatically on open.
- `Store::{open, open_in_memory}` create file-backed or in-memory databases.
- `Store::{create_project, load_project, list_projects, update_project,
  delete_project}` implement project CRUD.
- `Store::{create_symbol_library, load_symbol_library, list_symbol_libraries,
  update_symbol_library, delete_symbol_library}` implement symbol-library CRUD;
  listing is ordered by `name ASC`.
- `Store::{save_pcb_design, load_pcb_design, delete_pcb_design}` persist a
  complete `pcb::PcbDesign` (tracks, vias, footprints, pad copper and DRC
  rules) in `pcb_designs`, keyed by project. Saving is an upsert and requires
  the project to exist; deleting a project cascades to its design.
- `Store::{save_plugin, load_plugin, list_plugins, list_plugin_states,
  delete_plugin}` implement validated, id-sorted global plugin CRUD. Saving is
  an upsert that preserves activation state and validates before writing;
  loading validates the canonical manifest JSON again.
- `Store::{set_plugin_enabled, plugin_enabled, list_enabled_plugins,
  list_plugins_with_capability, list_enabled_plugins_with_capability}` manage
  activation and deterministic capability filters.
- `ProjectSummary` is returned by `list_projects` and ordered by
  `modified_at DESC, name ASC`.
- `StoreError` covers SQLite, JSON, I/O, `Duplicate`, `MissingProject`,
  `Plugin` and migration failures.

**Schema rule:** the canonical record is `projects.document`, a complete JSON
serialization of `core::Project`. The tables `sheets`, `symbols`, `components`,
`nets` and `footprints` are queryable projections rebuilt from the document
inside the same transaction on every create/update. They must never be edited
independently of the authoritative document. Their primary key is
`(project_id, id)`: entity ids are unique within a project rather than
globally, so a duplicated project may reuse the same entity ids. Symbol
libraries use the same pattern in `symbol_libraries`: canonical `data` JSON with
queryable `name` and `source` projections. PCB designs use `pcb_designs`, keyed
by `project_id` with the complete design JSON in `data`; they cascade with the
project. Plugins use the global `plugins` table: canonical `manifest` JSON with
queryable scalar/capability projections and a separate `enabled` flag that is
not part of the manifest. Migrations are numbered SQL files
embedded with `include_str!`; once applied they are immutable — add a new
numbered file rather than editing an old one.

### `kicad-parser` — KiCad file interchange

Dependencies: `core`, `pcb`, `serde_json`, `uuid` (with the `v5` feature).
KiCad's file format never becomes the internal representation.

- `parse_symbol_library(path) -> Result<core::SymbolLibrary, ParseError>` reads
a `.kicad_sym` file and maps each top-level `(symbol ...)` to
  `core::Symbol`, including pins nested inside unit sub-symbols. Derived
  symbols inherit pins/graphics/flags; `symbol_extends` reads the extends map
  and `save_symbol_library_with_extends` rewrites derived symbols with
  `(extends "Base")` and their own properties only.
- `parse_pcb(input) -> Result<PcbImport, ParseError>` and `load_pcb(path)` map
  supported `.kicad_pcb` content into `pcb::PcbDesign`; `PcbImport` carries the
  board and deterministic warnings.
- `parse_schematic`/`load_schematic` map components (including parsed property
  placements with position, rotation, font size and justification), symbol
  `arc`/`text` graphics and pin decoration styles with nested unit/body-style
  context, wires, labels, junctions, no-connects, sheet symbols and typed
  child-sheet pins, bus lines, bus aliases, wire-to-bus entries and sheet polyline/
  rectangle/circle/arc/text graphics into `core::project::SchematicData`.
- Schematic export rewrites preserved per-symbol `instances` and legacy
  `symbol_instances` references from component edits, and emits component
  mirror/convert state and property rotation semantically.
- `parse_footprint`/`load_footprint` map standalone `.kicad_mod` files into
  `pcb::Footprint`. `ProjectFile::{load, parse, save}` preserves `.kicad_pro`
  JSON and exposes parsed board DRC rules.
- `library_table::{parse, write}` handles `sym-lib-table` and `fp-lib-table`
  with entry order and unknown-node preservation. `ProjectBundle` recursively
  loads and rewrites the root and child schematics, the sibling board, both
  library tables and `${KIPRJMOD}` libraries, and applies project DRC rules.
- `write_pcb`, `write_schematic` and `write_footprint` (with file helpers) emit
  KiCad-openable documents. The CLI exposes `pcb|sch|footprint|project`
  import/export.
- Board conversion preserves the layer table and copper stackup, named nets,
  Edge.Cuts outlines, footprints/references/pad numbers, footprint rotation and
  side, standard pad shapes/copper outlines, tracks, vias, copper arcs, zones,
  keepouts and line/rectangle/circle/arc/polygon/text graphics. Custom pad
  primitives, dimensions, groups, models, setup/title data and unknown nodes
  are retained in `PcbDesign::source` or `Footprint::preserved` and re-emitted.
  DRC uses standard pad outlines and the modeled zone/arc geometry; routing
  still uses pad rectangles.
- Schematic conversion retains `lib_symbols`, property effects, pin blocks,
  instance paths, bus aliases with unknown alias children, text boxes, tables,
  images and unknown nodes; child-sheet alias definitions load with reused sheet
  instances. Child sheet
  symbols record their file name, placement and `SheetPin` entries (name,
  electrical type, position, rotation, font size and justification); source pin
  nodes stay preserved on the sheet for export. Repeated references to one child
  file load as distinct instances with deterministic cloned component/wire/bus/
  graphic/sheet ids; ancestor-path cycle checks still skip true recursive loops.
  Bundle export writes each shared child file once. Per-instance reference
  overrides and sheet page numbers from KiCad instance tables are not modeled.
- `ParseError::{Io, Syntax, Unsupported}` implements `Display` and
  `std::error::Error`; malformed input never panics.
- The parser implements a minimal deterministic S-expression tokenizer/parser
  (atoms, quoted strings, nested lists). No generic expression crate is used.
- Library and symbol names become UUIDv5 ids with `Uuid::NAMESPACE_OID`, so
  parsing the same content twice yields identical ids. PCB net ids use the net
  name, while track/via ids use KiCad's UUID when present.
- Pins map name, number, electrical type, position (`at` x/y/angle in KiCad
  symbol space, no axis conversion) and direction derived from the electrical
  type. Known types include `free` and `no_connect`; only genuinely unknown
  types become `PinType::Unspecified`.

### `plugin` — plugin metadata

Dependencies: `serde`, `serde_json` only. No workspace dependencies, and no
plugin code is loaded or executed.

- `PluginManifest { id, name, version, api_version, entry_point,
  capabilities }` with `PluginCapability::{Schematic, Pcb, Ai, ImportExport}`.
  `validate` enforces a lowercase ASCII id, non-empty name/version, API version
  `1`, at least one unique capability, and a relative entry point with no
  absolute prefix, drive prefix, backslash, `.`/`..` component or empty path
  component. It does not check whether the entry point exists.
- `PluginManifest::{from_json, to_json, save, load}` validate automatically;
  `save` writes pretty JSON with one trailing newline.
- `PluginRegistry::{register, remove, find, list, len, is_empty}` keeps
  manifests sorted by id, rejects duplicate or invalid manifests without
  mutating, and returns `list` in ascending id order.
- `discover_manifests` reads direct `*.json` regular files in file-name order,
  rejects duplicate ids and malformed files, and returns manifests sorted by
  `(id, entry_point)`. Missing directories and directories with no manifests
  return `PluginError::Io`.
- `PluginError::{InvalidManifest, UnsupportedApiVersion, DuplicateId,
  UnsafeEntryPoint, Json, Io}` implements `Display` and `std::error::Error`.
- Persistence and activation live in `store` (schema v6); the `plugin` crate
  remains metadata validation, ordering and local discovery only.

### `gui` — KaiCad Studio desktop shell

Dependencies: `core`, `pcb`, `renderer`, `kicad-parser`, `serde_json`, `uuid`,
`image` (PNG decoding only), `rfd` (native file dialogs) and the external
`eframe`/`egui` window stack. The crate has a library
(`kaicad_gui`) and the `kai-cad-gui` binary. Modules:

- `app` — `StudioApp` starts on the ported KiCad 10.99 Project Manager when no
  document path is supplied and opens a supplied `.kicad_pcb`, `.json`,
  `.kicad_sch` or `.kicad_pro` path directly. The launcher ports the upstream
  menu hierarchy, left toolbar, eight original-icon rows and a Project Files pane
  populated from `project_tree`. Schematic and PCB rows open the schematic and
  board editors respectively; unavailable utilities remain disabled.
  New/Open Project and schematic/board open/save use
  native OS file dialogs through `file_picker`, with upstream folder/extension
  rules, `ProjectBundle` loading and persistent project recents.
  New Project writes a root `.kicad_sch` stub alongside the `.kicad_pro`.
  Opening a schematic directly attaches the sibling `.kicad_pro` and sibling
  `.kicad_pcb` (when the board is not dirty); opening a board attaches the
  sibling project and sibling `.kicad_sch` (when the schematic is not dirty).
  Two-way cross-probing between schematic components/nets and board
  footprints/nets runs each frame when the persisted
  `kaicad.cross_probing` preference is on (default on). Connected schematic rows open in the schematic editor. Dirty schematics prompt
  Save/Discard/Cancel before switching, creating, opening or closing documents,
  closing the project, quitting or closing the window; untitled documents defer
  the pending action until Save As completes. The editor Home action returns
  without discarding editor state. `StudioState` is the headless application model. It owns the
  current `PcbDesign`, optional path, `ViewMode`, 2D `BoardView`, `DrcReport`,
  `TrackEditor`, active tool, dirty flag, status notice and a viewport revision.
  Zoom is clamped, panning is stored in board space, and opening or resetting a
  board restores the fitted view. It opens and saves `.kicad_pcb` natively
  through `kicad-parser` (JSON remains available), runs DRC, creates named nets
  and assigns pad nets as undoable edits, exposes explicit `.kicad_mod` file
  placement preview/commit/cancel/rotate/flip on `StudioState`, and can focus
  the view on a DRC location. `StudioApp` draws
  KiCad 10-style menus, vector icon toolbars, a narrow left tool palette, a
  tabbed right Appearance/Properties dock, a bottom Search pane, Schematic
  Hierarchy and automatic Selection Filter panels, a
  coordinate/grid/zoom/units status bar and the central canvas. The schematic
  menu bar mirrors `eeschema/menubar.cpp` and the standard Help menu, and pane
  toggles and `Ctrl+H`/`Ctrl+G` shortcuts update menu checks and toolbar
  buttons. Selection Filter visibility follows Schematic Hierarchy or Properties. Board Appearance controls grid display/pitch and
  visibility for every board layer (copper, silkscreen, fabrication,
  courtyard, mask, edge and others), applied to both the 2D and 3D views; DRC
  locations navigate the board. A "Show DRC markers" checkbox controls the
  violation markers. Markers start hidden when a board opens or is replaced,
  and appear after Run DRC (Properties button, Inspect menu, or `F5`) or for
  the selected violation. The board image is
  a texture populated from `renderer::Renderer` output at a size capped by
  `MAX_VIEWPORT_SIDE` (2048 px). Renders are cached by size, view, layer
  visibility and design revision, so idle frames do not rasterize again.
- `launcher` — `RecentDocuments` remains a session-only MRU list of at most eight
  opened/saved board or schematic documents. `RecentProjects` separately stores
  up to ten `.kicad_pro` paths with deduplication, MRU ordering, Clear and JSON
  persistence under the KaiCad config directory. Recent history is independent
  of loading the selected project through `ProjectBundle` and `project_tree`.
- `file_picker` — wraps native OS open/save dialogs through `rfd` (XDG desktop
  portal with zenity fallback on Linux; system dialogs on Windows and macOS).
  Builds mode-specific titles, filters, starting directories and suggested file
  names. `FilePicker::native()` drives desktop dialogs while `disabled()` and
  `fake()` keep headless tests deterministic; cancellation returns `None`.
- `project_tree` — builds the Project Files rows from a loaded `ProjectBundle`:
  project settings, root and recursively nested child schematics (resolved
  relative to the root sheet), board, symbol/footprint library tables and import
  warnings. Exposes entry kinds and relative depths so the launcher can open
  connected schematics and board rows in their editors.
- `launcher_ui` — owns the ported launcher metadata and embedded original KiCad
  24/48 px PNGs, decoded by `image` into egui textures. Asset provenance and the
  CC-BY-SA-4.0 license live in `crates/gui/assets/launcher/`; tests validate the
  exact eight-row order and DIP button sizing without a native window.
- `editor` — `TrackEditor` owns route layer, net, width, grid, corner style and
  radius, a pending start point, live-route preview state, multi-selection and
  filters, drag preview, an in-memory board clipboard, and bounded undo/redo
  snapshots of the board. Named board-local nets are validated and created as
  one undoable edit, including pad-net assignment through the shared placed-pad
  transform. Footprint placement keeps a preview separate from the design with
  rotate/flip, click commit, Escape cancel and unique references. A click near
  a pad snaps to its centre and adopts its net. `begin_live_route`,
  `preview_route_at`, `switch_live_layer` and `commit_live_route` keep preview
  copper separate from the design until one DRC-preflighted commit; `route_to`
  retains the single-shot path. Numeric property updates, clipboard edits,
  align/distribute, delete/reroute and drag commits use the same candidate
  DRC preflight and history. `renderer::BoardTransform` converts the viewport
  click back to board millimetres.
- `demo` — deterministic blank two-layer board and a demo with five footprints,
  front and back tracks, and two through vias. The demo is DRC-clean under the
  default rules and renders in both views.
- `document` — format detection by extension: `.kicad_pcb` and `.kicad_sch`
  are loaded and saved through `kicad-parser`, while board `.json` is an
  explicit interchange format. `LoadedBoard`/`LoadedSchematic` carry the data
  and preservation warnings; unsupported extensions are rejected before I/O.
  Saving creates parent directories, and every I/O, JSON or KiCad failure is
  returned to the UI and shown in the status bar.
- `schematic` — `SchematicDocument` owns `.kicad_sch` data, a shared bounded
  edit history and a `BoardView`-based canvas view. `SchematicTransform` fits
  the sheet content and round-trips schematic millimetres and logical points.
  Select mode hit-tests resolved component body figures and visible pin geometry
  (placeholder bounds only for unresolved or geometry-less symbols) and
  active-sheet wires, junctions, no-connects and labels by stable UUID. A
  selection filter limits which object types the Select tool can hit, and
  `search` returns deterministic component/active-sheet-label matches for the
  Search bottom pane. The Studio canvas previews pointer drag-to-move of the
  selected active-sheet object with 1.27 mm grid snap (Shift bypasses snap) and
  commits one undoable move on release; Esc cancels and dragging elsewhere pans.
  A selected pin drags its parent symbol, and connected drags compute a
  `DragNetCollisionReport` of net collisions and disconnections for red
  non-blocking canvas markers. The
  inspector edits Reference/Value/Footprint/custom fields with
  visibility/style/position controls atomically, nudges selected active-sheet
  objects by one grid step, rotates/mirrors components and deletes components
  while removing preserved instance records and retaining `lib_symbols`.
  Loaded child-sheet files can be edited through active-sheet APIs; the
  hierarchy pane and canvas switch sheets, Back/Up/Forward navigation follows
  sheet parents, child creation allocates unique files, and sheet-pin sync
  rewrites typed pins atomically. Project `sym-lib-table`/local `.kicad_sym`
  catalogs feed the symbol/power chooser; geometry-derived connectivity feeds
  Net Navigator, the ERC window/markers and the netlist adapter, and
  `app.rs` adds the Symbol Fields Table, literal find/replace, right-click
  context menus, `.bak`/autosave files and per-project display settings. Wire clicks build a non-document preview
  chain; `finish_wire` commits every segment through one candidate/history edit,
  while `undo_last_wire_point` edits only the preview. Grid resolution is shared
  by preview and commit and can be bypassed with Shift. Junction, no-connect and
  local/global label placement snaps to 1.27 mm and assigns deterministic UUIDv5
  ids; `toggle_no_connect` removes an existing snapped marker or places a new one
  as a single edit. `undo`/`redo` keep bounded snapshots for every supported
  placement, deletion, transform and field edit. The schematic canvas draws the
  KiCad worksheet and grid, resolved library symbol bodies and pins with
  parsed arcs/text and pin decorations, Reference/Value fields at parsed KiCad
  placements, child-sheet boxes with typed sheet-pin markers/labels, and
  millimetre-sized text whose size and offsets scale with zoom.
- `schematic_menu` — static KiCad 10 schematic menu model matching
  `eeschema/menubar.cpp` at `d38a98fc41`, including the exact View → Panels
  order (Properties, Version Control, Search, Hierarchy Navigator, Net
  Navigator, Design Blocks, Remote Symbols) and the standard Help menu from
  `common/eda_base_frame.cpp`. Entries map to shared `schematic_ui` actions,
  menu-only commands, session-local Open Recent and panel toggles with explicit
  support flags so unsupported commands render disabled.
- `schematic_plot` — renders any loaded schematic sheet to a vector scene and writes SVG, PDF, PostScript or HPGL, or plots all loaded sheets as a bundle into a folder (frame, title block, child sheets, components, sheet graphics, labels, buses, wires, junctions and no-connects; SVG embeds PNG images, PDF/PostScript use a placeholder box, and HPGL omits text styling). File → Print plots the current sheet to PDF and pipes it to a configured printer command (`KAICAD_PRINT_COMMAND` or `lp` by default).
- `schematic_compare` — compares two `SchematicData` values by symbol reference, changed fields and object counts for the Compare Schematic window, which also draws the current and compared schematics side by side.
- `local_history` — lists Git snapshots for the project and reads a snapshot file with `git show` for Compare Schematic with Local History.
- `footprint_catalog` — resolves project, user global and installed KiCad
  footprint library tables (including included `Table` entries and variable
  expansion, with project shadowing), lazily scans `.kicad_mod` metadata and
  pad previews, and implements KiCad-compatible numbered-pad pin counts,
  `ki_fp_filters` matching and wildcard/substring search for the Footprint
  Chooser.
- `theme` — compact KiCad 10-style dark egui chrome, default schematic/PCB
  canvas colour constants, and schematic colour themes: KiCad Default/Classic
  palettes, discovered installed KiCad theme JSON (read-only) and editable
  KaiCad theme files saved under the user config `colors` directory.
- `icons` — self-contained vector toolbar and tool-palette icons; no external
  image assets or KiCad bitmaps are loaded.
- `workspace` — headless grid presets, unit formatting and copper-layer
  visibility state shared by the GUI shell.

Input and shortcuts: `Ctrl+N` opens a new schematic, `Ctrl+O` opens the native
file picker, `Ctrl+Shift+S` opens schematic Save As, `Ctrl+S` saves to the
current path or opens Save As, `Ctrl+Q` requests quit, and
`Ctrl+Z`/`Ctrl+Shift+Z` undo and redo board or schematic edits (`Ctrl+Y` is
also accepted). `R` toggles board Select/Route, `F5` runs DRC, `Esc` cancels a
pending route/wire, leaves the current schematic tool or clears the selection,
and a dropped file opens by extension. In 2D, the wheel zooms at the pointer,
middle-drag pans (primary-drag pans in Select unless it starts on the selected
schematic object), `+`/`-` zoom and `0` fits
the board; the 3D view auto-fits. The schematic uses the same wheel, `+`/`-`
and `0`/`Ctrl+0` controls plus `Ctrl+Home` to zoom all objects, `Ctrl+R` to
refresh, `V` for Edit Value, `W` for Wire, `J` for Junction, `Q` for No-Connect
and `L`/`Ctrl+L` for Local/Global Label. Wire clicks append vertices,
double-click/Enter/End finishes the chain, Backspace removes a fixed vertex and
Shift bypasses snapping. Dragging the selected schematic object moves it with
1.27 mm grid snap (Shift bypasses), live preview, Esc cancel and one undoable
commit; a selected wire vertex or whole wire segment drags with live preview,
attached wires, labels, junctions and markers preview live during connected
drag, T connections reshape when their shared point moves, field text drags
directly with grid snap, and the wire context menu splits it or adds a
single-bend or two-bend 45-degree dogleg. Dragging elsewhere pans. Double-click in another placement tool returns to
Select. `Delete` removes a selected component or active-sheet wire, junction,
no-connect or label. In the schematic, arrow keys nudge the selection by one
1.27 mm grid step, `R`/`Shift+R` rotate a selected component and `X`/`Y` mirror
it horizontally/vertically; `Ctrl+Shift+A` clears the selection, `Ctrl+H`
toggles Schematic Hierarchy and `Ctrl+G` toggles the Search bottom pane.
Shortcuts are ignored while a text field owns the keyboard. The shell uses native OS file dialogs for project, schematic and
board open/save. Schematic editing includes project-library symbol/power
placement, recursive child-sheet editing, field style controls, label text and
orientation editing, Symbol Fields Table, find/replace, right-click context
menus, geometry-derived connectivity and ERC markers with persisted rule
severities and exclusions, continuous bus and text tools, typed
bus/bus-entry/sheet-graphic rendering, Bus Alias Definitions editing, bus
unfolding from `C`/the context menu, bus-net member synthesis, directive
labels/rule areas with class assignments, connected pointer/`G` drag that keeps
attached wire ends and markers, Properties wire start/end editing, wire vertex
drag with split and 45-degree dogleg context actions, and automatic junction
normalization, whole-segment drag with live preview and junction maintenance,
live connected-drag preview, direct field dragging, embedded files, the
library Symbol Editor with preview and validation, editable Pin Functions and
Simulation Model dialogs, multi-bend dogleg routing and T-interior reshaping
(UI-39/UI-40), plus sheet-pin add/remove, modal U/V/F field dialogs, BOM
columns/grouping, editable pin-conflict overrides, net-class precedence and
schematic-to-PCB net-class membership transfer, PostScript/HPGL and all-sheet
bundle plotting, user global symbol-library table editing, and Symbol Editor
unit/body-style and polyline/arc/style editing (UI-41); UI-42 adds two-way
schematic/board cross-probing, sibling project/board loading on direct open,
derived symbols (`extends`), editable user system symbol-library tables, pin
drag semantics, non-blocking drag-net collision markers, File → Print and
side-by-side schematic compare.
Footprint/pad/via placement, class-driven colors/DRC, complete rule-area
semantics, full graphic tool dialogs, a full library manager/editor, general
preferences remain unimplemented. Forward annotation copies project net-class
limits into board classes and applies project net-class patterns and explicit
assignments (UI-47); back annotation
renames schematic net labels from board pad and track/via nets. Forward
annotation (`UpdatePcbFromSchematic`) opens an options dialog and updates the
board through `forward_annotation::update_pcb_from_schematic_with_options` and
`StudioState::update_from_schematic`; back annotation uses
`back_annotation::apply_back_annotation` and
`SchematicDocument::back_annotate_from_pcb`. The window uses eframe/glow for presentation but the board image
itself is still the deterministic CPU rasterizer; no Vulkan code is involved.

### `kai-cad` — application binary

Depends on every library crate. `src/main.rs` prints a banner, supports
`--help`/`--version`, exposes `plugins list|show|enable|disable|discover` with
an optional `--db <path>` registry database, converts supported boards through
`pcb import|export`, and with no arguments runs a deterministic self-check: it
serializes a `Project`, generates, ERC-checks and exports a KiCad netlist,
builds a PCB design (outline measurements, layer validation, a footprint
library round trip, clean/dirty DRC runs, a DRC-clean single-layer route, a
multi-layer route across a full-width wall with through vias, a blocked-route
check, a push-and-shove reroute, an interactive preview/commit, and 2D/3D
software renders), applies a validated kAI suggestion and undoes/redoes it,
creates
a collaboration session with roles, records a versioned edit and stages/drains
its transaction, discovers and registers validated plugin manifests, exercises
the SQLite store with an in-memory database including plugin persistence and a
PCB-design round trip, parses a hermetic `.kicad_sym` fixture, and imports,
exports and re-imports PCB, schematic and footprint fixtures with
`kicad-parser`.
Integration tests live
in `crates/kai-cad/tests/smoke.rs`; the workspace root is a virtual manifest, so a
root `tests/` directory would not be built.

## Data flow: schematic netlist to PCB

The intended pipeline (steps 2, 3, 5 (single- and multi-layer), 6 and 7
(persistence) have real implementations; the rest are planned):

```mermaid
flowchart LR
    subgraph editing["Schematic editing (planned)"]
        sheets["Sheets<br/>wires · labels"]
        symbols["Symbols<br/>pins"]
    end

    netlist["schematic::Netlist<br/>nets · symbols · connections"]
    graph["schematic::Graph<br/>symbol/net nodes"]
    components["core::Component<br/>symbol_id ↔ footprint_id"]
    pcb["pcb::PcbDesign<br/>footprints · tracks · vias"]
    erc["ERC<br/>deterministic rules"]
    render["renderer<br/>software 2D/3D"]

    sheets --> netlist
    symbols --> netlist
    netlist --> graph
    netlist --> components
    components --> pcb
    netlist --> erc
    pcb --> render
```

1. **Capture.** The user places symbols, wires and labels on sheets. These live
   in `Project.schematic` (`sheets`, `symbols`, `nets`).
2. **Netlist extraction.** `schematic::generate_netlist(&symbols, &nets)`
   produces a `Netlist` of nets and pin-to-pin `Connection`s. This is
   implemented: adjacent resolvable pins within each net become connections.
3. **Graph construction.** `Graph::from_netlist(&netlist)` builds the
   symbol/net connectivity graph. This is implemented.
4. **Symbol ↔ footprint binding.** Each `core::Component` references a
   `symbol_id` and a `footprint_id`, which is how schematic instances are
   matched to physical footprints. Binding logic is not written yet.
5. **Board construction.** The PCB engine takes the netlist plus footprint
   assignments and populates `PcbDesign` (`footprints`, `tracks`, `vias`).
   Tracks reference their net by `net_id`; vias record the layers they span and
   optionally their net. `route`, `route_multilayer`, `route_push_and_shove`
   and `InteractiveRouter` can add tracks and vias, but automatic
   symbol-to-footprint binding is still manual.
6. **Validation and storage.** ERC runs on the schematic netlist and DRC runs on
   the PCB geometry, both with deterministic rules (see below). `store` can
   save and reload the complete PCB design with its rules.
7. **Cross-probing and rendering.** The software renderer draws PCB data to a
   headless framebuffer, and the Studio GUI presents it in a native window.
   The schematic workspace renders and edits supported `.kicad_sch` content;
   two-way component/footprint and net cross-probing runs when the
   `kaicad.cross_probing` preference is on.

Forward annotation transfers a derived netlist to a board, but there is no code
path yet that executes steps 4–7 end to end into routed copper.

## Deterministic validation surfaces

### Electrical rule check (ERC)

`schematic::run_erc(&netlist)` is deterministic and independent of iteration
order. It reports:

| Rule id | Severity | Trigger |
|---------|----------|---------|
| `net-single-pin` | Warning | A net has fewer than two pins |
| `duplicate-net-name` | Error | Two nets share the same non-empty name |
| `self-connection` | Error | A connection's source and target pin are identical |
| `unconnected-pin` | Warning | A symbol pin appears in no net (one per pin) |
| `duplicate-symbol-name` | Error | Two symbols share the same non-empty name (one per name) |

`ERCResult::valid` is true only when there are no `Error` or `Critical`
violations. `ERCResult::is_valid()` is the accessor.

Studio uses the extended connectivity engine instead of the legacy netlist
rules above. `run_connectivity_erc(&SchematicData)` builds a physical graph
from wires, pins, labels, child-sheet pins, junctions and no-connect markers.
`CONNECTIVITY_ERC_RULES` lists 25 rule IDs with KiCad default severities, and
`apply_erc_severity_overrides` ignores or rewrites findings without changing
deterministic order. Rules cover missing pin connections and drivers
(`pin_not_connected`, `pin_not_driven`, `power_pin_not_driven`), the KiCad
12×12 pin conflict matrix (`pin_to_pin`, with user-editable pair overrides), no-connect conflicts and dangling
markers, dangling or multiple-wire labels, isolated/multiple/similar/same-name
labels and power labels, wire endpoints, unannotated and duplicate references,
duplicate sheet names, empty label/power values, field-name whitespace, wired
implicit power, off-grid endpoints and ground pins that are not on a ground
net. Studio persists per-rule severity overrides and marker exclusions under
the project `kaicad` key.

### Design-rule check (DRC)

`pcb::run_drc(&design, &rules)` is a pure, deterministic function. Violations
are sorted by `(rule_id, objects)`, each unordered copper pair on different nets
is reported once, and the report never depends on track order or `HashMap`
iteration.

| Rule id | Severity | Trigger |
|---------|----------|---------|
| `track-width` | Error for a non-finite or `<= 0` width, Warning below `min_track_width` | Track or copper-arc width |
| `track-layer` | Error | Track/arc layer missing or not copper |
| `clearance` | Error | Tracks, arcs, vias and pads on a shared copper layer with different nets are closer than `clearance`, edge to edge |
| `zone-clearance` | Error | A zone fill is closer than `clearance` to foreign copper |
| `zone-keepout` | Error | A track, arc, via, pad, footprint or copper fill enters a keepout area |
| `track-outside-board` | Error | A track or arc path point lies outside the outline |
| `via-outside-board` | Error | A via centre lies outside the outline |
| `pad-outside-board` | Error | A pad corner lies outside the outline |
| `pad-size` | Error | A pad width or height is non-finite or `<= 0` |
| `pad-rotation` | Error | A pad rotation is non-finite |
| `via-span` | Error | Via ends on the same layer or uses a missing/non-copper layer; through, blind and buried spans are valid |
| `via-drill` | Error for a non-finite or non-positive drill/diameter, drill `>=` diameter, or drill below `min_via_drill`; Warning for a ring below `min_annular_ring` | Via drill, diameter and annular ring |
| `track-path` | Error | A track has fewer than two points or a non-finite coordinate |
| `drc-rules` | Error | A stored limit is non-finite or `<= 0`; checks then run with the defaults |

An outline with fewer than three points disables the board-containment rules.
An empty stackup means layer order is unknown, so `via-span` only requires two
distinct, existing copper layers. Pad copper is a shape-aware outline centred
on `Footprint::position + PadPosition::{x, y}` and rotated counter-clockwise by
`PadPosition::rotation`; through-hole pads occupy every copper layer,
surface-mount and tented pads the top copper layer, and pads in the same
footprint are not compared with each other. Copper arcs are sampled as short
segments for width, layer, containment and clearance checks; zone fills and
keepout polygons use the same polygon-distance helpers.
Pad-to-track and track-to-via clearance is skipped when the shared net matches;
generated vias carry `Some(net_id)`, while older documents load `None` and are
compared as different nets. Limits live on
`PcbDesign::rules` and serialize with the design; `DrcRules` defaults to a
`0.15` mm minimum width, `0.2` mm clearance, `0.05` mm minimum annular ring
and `0.2` mm minimum via drill. `DrcRules::validate` rejects non-finite or
non-positive limits, and `run_drc` reports them through `drc-rules` without
silently changing a valid rule set. `DrcReport::is_valid` ignores warnings,
and `DrcReport::count` filters by severity. A non-finite distance from
`core::geometry` is never treated as clearance.

### AI suggestion validation

`SuggestionValidator::validate(&suggestion, &constraints)` performs no network
access and no model invocation. It reports:

| Check | Field | Outcome |
|-------|-------|---------|
| `confidence_score` outside `0.0..=1.0` | `confidence_score` | Error |
| Empty `changes` list | `changes` | Error |
| `old_value == new_value` | `changes[<index>]` | Error (no-op) |
| Constraint with a negative `value` | constraint name | Warning |

`ValidationResult::valid` is true iff no errors were found.
`kAI::validate_suggestion` wraps this validator.

**AI output must pass these deterministic checks before it is applied to a
design.** This is a PRD requirement (`PRD.md` §1.3.12): kAI may propose
changes, but a human or downstream engine applies them only after validation.

## Key design rules

These come from `PRD.md` and the implementation plan in `TODO.md` and constrain
every future change.

1. **No KiCad wrapping.** KaiCad implements its own engineering database,
   geometry engine, schematic engine, PCB engine, renderer and UI. KiCad 9/10
   file formats are used only as an import/export reference, never as the
   internal representation (`PRD.md` §1.1, `TODO.md` implementation plan §5.3).
2. **No mandatory cloud.** Projects are local-first. Collaboration, AI and
   network services are optional; the application must remain useful offline
   (`PRD.md` §1.2, §1.3.11).
3. **AI output must pass deterministic validation.** kAI may propose changes,
   but nothing is applied until `SuggestionValidator::validate` (and later
   ERC/DRC) accepts it (`PRD.md` §1.3.12, `crates/ai/src/validator.rs`).
4. **Deterministic engineering operations.** No unseeded randomness in geometry,
   routing, netlisting or rule checks (`TODO.md` implementation plan §5.1).
5. **No silent data loss.** Unknown or unsupported data encountered on import
   must be preserved or reported, never dropped silently (`PRD.md` §1.3.10).
6. **Transactional editing.** Design mutations are grouped into reversible
   `core::edit` transactions with stale-value checks (`PRD.md` §1.3.7).
   Collaborative sessions and version history build on these transactions, and
   `core::history::EditHistory` adds bounded multi-step undo/redo. Merge,
   history persistence and PCB-object edits are not implemented yet.
7. **GPU-accelerated rendering.** Vulkan is the target rendering API on all
   platforms (`PRD.md` §1.1).
8. **Modular, testable subsystems.** Each subsystem is a crate with a narrow
   public API; `core` owns shared types (`TODO.md` implementation plan §2.2).
9. **Plugin metadata is untrusted.** Manifests are validated before use,
   discovery is local and sorted, and entry points remain relative. No plugin
   code is loaded or executed.

## Compatibility targets

- **Primary:** KiCad 10 project files.
- **Secondary:** KiCad 9 project files.
- `kicad-parser` imports `.kicad_sym` symbol libraries and provides
  `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` file interchange;
  `schematic` exports a KiCad netlist. Zones, keepouts, arcs, graphics, standard
  pad shapes and project DRC rules are semantically modeled; custom pad
  primitives, dimensions and some setup fields are preserved. `ProjectBundle`
  handles recursive project bundles, `sym-lib-table`/`fp-lib-table` and
  `${KIPRJMOD}` libraries. No KiCad netlist importer exists yet.

## Current milestone and next steps

**Complete (Weeks 1–15 and the Phase 2 PCB/renderer scope, starting from commit
`c864fbb`):** workspace and crate graph, shared `core` data model with JSON
persistence, SQLite engineering database (`store`, schema v6) with migrations
plus project, symbol-library, PCB-design and plugin CRUD, named symbol
libraries and a deterministic `.kicad_sym` parser (`kicad-parser`),
deterministic netlist generation and KiCad export, graph traversal, five-rule
ERC, board-outline geometry, layer-stack validation, JSON footprint
libraries, distance primitives, track/via dimensions, rotated pad copper,
track/via/pad DRC with validated limits, deterministic single-layer and
multi-layer grid routing with through, blind and buried vias, push-and-shove
rip-up/reroute, corner mitre/arc styling, delete-and-reroute, interactive
routing previews, atomic core edit transactions with validated kAI suggestion
application and undo/redo, permission-checked collaborative sessions with
versioned project digests and staged transactions, bounded multi-step undo/redo
history with branch clearing, validated plugin manifests with deterministic
registry ordering, local discovery, SQLite persistence, activation state,
capability filters and CLI management, a deterministic software 2D/3D renderer
(including copper arcs), the `kai-cad` self-check binary, a post-Phase-2 Studio
shell (`gui`) for board viewing, 2D zoom/pan, numeric object properties,
multi-selection/filters/drag preview, clipboard/align/distribute, live routing
with layer switching, measurement, filterable DRC navigation and
selection/nudge/rotate/flip/delete of board objects, and a schematic workspace for `.kicad_sch` with selection, existing
Reference/Value/Footprint editing, component pointer drag-to-move,
nudge/rotate/mirror/delete,
parsed symbol arcs/text and pin decorations with body/pin hit testing,
wire/junction/no-connect/local/global-label placement and shared undo/redo,
plus `.kicad_pcb`/`.kicad_sch`/`.kicad_mod`/`.kicad_pro` file interchange with
semantic zones/arcs/graphics, library tables, typed schematic buses/graphics,
bus aliases, unfolding and bus-net synthesis, reused-sheet instance loading
with per-path reference/page tables and opaque preservation, a five-file corpus and a
19-project template validation pass, CI (including a Markdown link check and
coverage job), and documentation. The workspace has **854 passing tests**.

**Next (Week 16):** foundation release hardening. The planned work is:

1. Harden the CLI parser and add user-facing plugin documentation.
2. Add performance baselines for serialization, routing and plugin CRUD.
3. Complete the release checklist and foundation-level compatibility audit.

The full work order is in the [Week 16 brief](TODO.md#week-16--foundation-release-readiness).
Full KiCad parity is a separate, longer program; see the
[KiCad parity program](TODO.md#kicad-parity-program).

## Licensing

GPL-3.0-or-later. See `README.md` and `docs/CONTRIBUTING.md` for the
contribution and header conventions.
