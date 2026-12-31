# KaiCad vs KiCad Source Coverage Audit

This audit answers a narrow question: **which KiCad source subsystems and
user-facing capabilities exist upstream but have not yet been ported to
KaiCad?** It is a source-inventory companion to the
[schematic comparison](SCHEMATIC_EDITOR_COMPARISON.md),
[PCB comparison](PCB_EDITOR_COMPARISON.md),
[editor parity plan](EDITOR_PARITY_PLAN.md) and
[KiCad parity program](TODO.md#kicad-parity-program), not a committed schedule.

## Audit scope and method

- **KiCad reference:** local read-only checkout at `/home/sneak/vscode/kicad`,
  commit `d38a98fc410d3b9313ee909b34af0b4e4a60d0f8` (`10.99.0-7470-gd38a98fc41`,
  dated 2026-12-13). The user-facing reference alongside it is the KiCad 10.0.8
  manual cited by the editor comparison documents.
- **KaiCad reference:** current workspace on 2026-12-27: `crates/core`,
  `gui`, `schematic`, `pcb`, `renderer`, `kicad-parser`, `kai-cad`, `plugin`,
  `store`, `ai`, `collab`, current tests and documentation. Verified baseline:
  **753 passing workspace tests**.
- **Method:** walked the KiCad top-level application and `common/` source trees,
  counted source/dialog/CLI command units, inspected key source files where
  behavior mattered, and checked each area against KaiCad code, tests and docs.
  The counts below are an inventory of this checkout, not a code-quality metric.

> **Status vocabulary.** **Partial** means a subset of the workflow is
> interactive in Studio, or a lower-level engine exists without being connected
> to the editor; the gap column states which one. **Missing** means no
> corresponding KaiCad workflow exists. **Parsed/retained only** means
> `kicad-parser` or a model preserves source data but KaiCad cannot edit the
> construct semantically. Retaining an S-expression on save is not parity.

## Coverage at a glance

| KiCad area | Source snapshot (`d38a98fc41`) | KaiCad status | Largest unported areas |
|---|---|---|---|
| Project Manager / launcher | `kicad/` (105 cpp), `common/project`, `settings`, `jobs`, `git` | **Partial:** launcher shell, Project Files tree, recents, connected schematic/board opening, dirty prompts, native file dialogs, launcher title/status fields, launcher hotkeys and project symbol library editor, schematic autosave/backup, per-project display settings, template selector/copy, parts-only EAGLE schematic import, `.kicad_jobset` editor with `.kicad_prl` open-jobset persistence, git-backed `.history` snapshots/tags/restore (shells out to `git`) | Jobset runner/CLI, other third-party importers, update manager, PCM, general project settings, project archiver/downgrade, diff/merge and version-control UI |
| Schematic editor (`eeschema`) | 491 cpp / 485 h | **Partial:** capture/editing subset, symbol rendering, property placement/style, project-library symbol/power chooser, hierarchy editing with reused child-file instances, typed bus/bus-entry/sheet-graphic rendering, bus aliases, bus unfolding and bus-net synthesis, interactive bus/line/rectangle/circle/arc/bus-entry tools, bus/graphic selection/editing/clipboard, fields table, find/replace, directive labels and rule areas with class resolution, geometry-derived nets with alias-aware bus-label member expansion, 30 KiCad-keyed ERC rules with editable pin-conflict matrix and persisted severities/exclusions, footprint chooser, schematic color themes, lasso selection, class-assignment inspector, net-class precedence, project net-class patterns and explicit assignments, and schematic-to-PCB net-class transfer, SVG/PDF/PostScript/HPGL and all-sheet bundle plot, schematic compare, menus/panels | Full library manager/editor, derived symbols, class-driven colors/DRC, complete rule-area semantics, remaining graphic tools and KiCad 11 ellipses, remaining ERC providers, simulation, Print, output/import workflows, variants/design blocks |
| Symbol editor / library manager | `eeschema/symbol_editor`, `libraries`, symbol chooser/widgets, remote symbol code | **Partial** for `.kicad_sym` editing (UI-39/UI-40/UI-41/UI-42): dialog editor with preview canvas, validation list, pin/graphic unit and body style, polyline/arc geometry, stroke width and fill, derived symbols (`extends`) plus user global and system library-table editing | Full library manager/browser/sync, database and remote libraries; UI-43 adds schematic Change Symbols, Rescue Symbols (`rescue.kicad_sym` plus `Rescue` table entry) and Remap Legacy Library Symbols |
| PCB editor (`pcbnew`) | 765 cpp / 765 h | **Partial standalone:** viewer/editor, A* click-to-route, basic selection/transforms/DRC | Unified project link, footprint library placement, full interactive router, zones/pouring, stackup, full DRC/custom rules, outputs, 3D models, importers, API/scripting |
| Footprint editor / viewer / wizards | `pcbnew` footprint editor/frame/wizard files | **Missing editor; `.kicad_mod` subset I/O only** | Pad stacks/custom pads, footprint graphics/fields/3D models, validation, wizards, library browser/checker |
| CvPcb footprint assignment | `cvpcb/` (20 cpp) | **Partial:** in-editor Footprint Chooser from the Symbol Properties General tab backed by project/user/installed KiCad footprint tables (search, pin-count and `ki_fp_filters` filters, metadata/multi-layer preview, atomic field assignment) | Standalone CvPcb application, batch Assign Footprints workflow, auto-association/equ files and footprint library editor |
| Gerber viewer | `gerbview/` (55 cpp) | **Missing** | Entire Gerber/Excellon viewer, X2 attributes, layer mapping, diff/export-to-PCB |
| 3D viewer | `3d-viewer/` (116 cpp), `plugins/` 3D loaders | **Partial:** basic software 3D extrusion preview | STEP/VRML/IDF/X3D cache/import, model viewer, raytracing/PBR/OpenGL, navlib/spacemouse, lighting/display controls, image export |
| Drawing sheet editor | `pagelayout_editor/` (28 cpp), `common/drawing_sheet` | **Missing** | `.kicad_wks` parser/editor, custom worksheet editing/applying to plots |
| PCB Calculator | `pcb_calculator/` (61 cpp), `common/transline_calculations` | **Missing** | Entire calculator suite including transmission-line equations |
| Plugins / PCM / scripting | `kicad/pcm`, `plugins/` (56 cpp), `common/api`, `eeschema/api`, `pcbnew/api` | **Partial metadata only:** manifest registry/discovery/enable CLI, no execution | PCM package manager, dynamic loading, Python/IPC API, scripting, plugin UI/sandboxing |
| Jobs, CLI and automation | `kicad/cli` (54 commands), `common/jobs` (126 cpp) | **Partial:** `kai-cad` import/export/bundle/plugin CLI | All KiCad export/DRC/ERC/diff/merge/upgrade/jobset/API/render CLI families |
| Diff/merge, git, MDW workspace | `common/diff_merge`, `common/git`, `common/mdw`, `mdw/`, `signing/` | **Missing** | Semantic diff/merge, git backend and merge driver, managed design workspace/backends/ECO/review/signing |
| Shared platform | `common/` (855 cpp / 374 h), `libs/`, `api/`, `resources/schemas` | **Mostly Missing** | Drawing sheet, stroke font, plotters, graphics importers, database/HTTP/OAuth libraries, property system, tool/settings framework, modern IPC schemas, GPU RHI |

## What KaiCad already covers

KaiCad is not an empty shell; the source audit must be read against these
implemented foundations:

- **`core` / `kicad-parser`:** shared project, symbol, component, sheet, point
  and PCB data models; subset `.kicad_sym`, `.kicad_pcb`, `.kicad_mod`,
  `.kicad_sch` and `.kicad_pro` interchange with source preservation and
  warnings; recursive `ProjectBundle`; library tables; project DRC rules.
  Unmodelled KiCad 11 schematic ellipses and many PCB
  constructs are **retained opaquely**, not editable.
- **`schematic`:** deterministic netlist generation, KiCad netlist export,
  graph connectivity queries, the legacy five-rule netlist ERC and the 30-rule
  KiCad-keyed connectivity ERC with pin-conflict matrix, driver checks, bus
  member/conflict rules and severity overrides over deterministic
  geometry-derived connectivity for pins, wires, junctions, labels, power
  symbols, sheet pins and bus members. The Studio ERC window
  and Net Navigator consume the derived connectivity and netlist adapter.
- **`pcb`:** board model covering tracks, vias, footprints, rotated/basic pad
  shapes, copper arcs, zones/fills/keepouts, graphics and layer-order
  validation; shape-aware DRC; A* single/multilayer routing; blind/buried via
  option; deterministic push-and-shove; `InteractiveRouter` preview/commit.
  Studio exposes only a subset of these engines.
- **`gui` (KaiCad Studio):** KiCad 10.99 Project Manager shell and launcher;
  standalone schematic editor with root-sheet Select/Wire/Junction/No-Connect/
  Local Label/Global Label tools, continuous wire chains, free/90°/45° line
  modes, pin/wire/junction snapping, automatic T junctions, Shift override,
  no-connect toggling, component geometry hit testing, Shift/Ctrl and rectangle
  multi-selection, Select All/Unselect, Cut/Copy/Paste/Duplicate with fresh
  UUIDs, pointer drag-to-move, arrow nudge, rotate/mirror, deletion, atomic
  Reference/Value/Footprint/custom-field editing, the KiCad-style tabbed E Symbol
  Properties dialog with a Footprint book-button chooser backed by
  project/user/installed KiCad `fp-lib-table` libraries (search, pin-count and
  `ki_fp_filters` filters, pad preview), schematic color themes (KiCad
  Default/Classic, read-only installed KiCad theme JSON and editable KaiCad
  theme files), field style/position/visibility controls, reference annotation,
  Find select-and-center, find/
  replace, Symbol Fields Table, zoom-to-selection, parsed Reference/Value
  placement with rotation/justify/font size/zoom scaling and symbol-transform
  effects, eight source-aligned schematic menus, project `sym-lib-table`
  symbol and power placement with unit/body-style selection, recursive child-
  sheet loading/editing with breadcrumbs/back/forward/up and sheet-pin sync,
  Properties/Search/Schematic Hierarchy/Net Navigator/automatic Selection
  Filter panels, interactive ERC window and markers, bus aliases, bus unfolding
  and bus-net synthesis, and bounded 64-step history. Standalone
  PCB viewer/editor supports direct open/save, 2D/3D software preview,
  grid/layer visibility, named local nets, click-to-route with through vias,
  selection/nudge/rotate/flip/delete and clickable DRC locations.
- **`kai-cad` CLI:** JSON↔KiCad conversions for subset PCB/schematic/
  footprint/project files, project bundling, plugin registry management and a
  self-check. **`plugin` / `store` / `ai` / `collab`:** manifest validation and
  registry, SQLite persistence, deterministic suggestion application and local
  collaboration primitives; no dynamic plugin loading or network transport.

The rest of this document lists what is still absent.

## 1. Schematic editor and symbol ecosystem (`eeschema`)

### 1.1 Capture, editing and item types

KaiCad's schematic editor has active-sheet editing, hierarchy files, project-library placement, right-click context menus, field style controls, find/replace, Symbol Fields Table, directive labels and rule areas with class resolution, geometry-derived connectivity, Net Navigator and an interactive ERC window with KiCad-keyed rule IDs, editable pin-conflict matrix, severity overrides and persistent exclusions, plus net-class precedence, project net-class patterns and explicit assignments, and schematic-to-PCB net-class membership transfer, but still lacks many KiCad item types and commands (KiCad 11 ellipses, class-driven colors/DRC, complete rule-area semantics, remaining ERC providers, Print and remaining output workflows). Source evidence includes `sch_edit_frame.cpp`,
`sch_screen.cpp`, `sch_symbol.cpp`, `sch_sheet.cpp`, `sch_sheet_pin.cpp`,
`sch_label.cpp`, `sch_field.cpp`, `sch_shape.cpp`, `sch_text.cpp`,
`sch_textbox.cpp`, `sch_table.cpp`, `sch_tablecell.cpp`, `sch_bitmap.cpp`,
`sch_line.cpp`, `sch_bus_entry.cpp`, `sch_junction.cpp`, `sch_no_connect.cpp`,
`sch_marker.cpp`, `sch_rule_area.cpp`, `sch_netchain.cpp`, `sch_group.cpp`,
`autoplace_fields.cpp`, `fields_grid_table.cpp`, `annotate.cpp`,
`bus-wire-junction.cpp`, `junction_helpers.cpp`, plus `eeschema/tools/`
(`sch_drawing_tools.cpp`, `sch_line_wire_bus_tool.cpp`, `sch_move_tool.cpp`,
`sch_find_replace_tool.cpp`, `sch_align_tool.cpp`, `sch_group_tool.cpp`,
`sch_edit_table_tool.cpp`, `sch_point_editor.cpp`, `sch_drag_net_collision.cpp`,
`rule_area_create_helper.cpp`, `ee_graphic_tool.cpp`, `backannotate.cpp`,
`assign_footprints.cpp`, `sch_editor_control.cpp`).

Unported workflows include:

- **Symbol capture:** KaiCad has a project `sym-lib-table`/local `.kicad_sym`
  chooser with search, power filtering, unit/body-style selection, deterministic
  references, embedded `lib_symbols` and repeatable placement; the Symbol
  Properties General-tab Footprint row also opens an in-editor Footprint
  Chooser backed by project/user/installed KiCad footprint tables (see the
  CvPcb row above). User global and system symbol-library tables are editable;
  unported: a full library manager/browser, symbol change/rescue/remap and the
  standalone batch footprint-association workflows
  (`picksymbol.cpp`, `symbol_chooser_frame.cpp`,
  `symbol_library_manager.cpp`, `symbol_checker.cpp`, `project_rescue.cpp`,
  `import_local_symbol_libs.cpp`, `link_imported_footprints.cpp`).
- **Hierarchy:** KaiCad loads/saves recursive child-sheet files, edits the
  active sheet, switches sheets from the hierarchy pane or canvas, navigates
  Back/Up/Forward with breadcrumbs, creates child sheets, places hierarchical
  labels, synchronizes typed sheet pins and edits each pin's name, type and
  X/Y position in Sheet Properties; top-level sheets, explicit page numbers,
  drag reorder and per-path reference/page tables are supported. Unported:
  used-once/reused-instance trees, sheet path/instance management,
  adding/removing pins, cross-sheet label navigation, sheet/page settings and
  title-block editing. Related source:
  `sch_sheet_path.cpp`, `sch_sheet_pin.cpp`, `sync_sheet_pin/` (17 files),
  `dialog_sheet_props`, `dialog_sheet_pin_props`.
- **Electrical capture objects:** buses, bus entries, bus aliases and vector/
  net-group members parse, render and edit in KaiCad, and unfolding, bus-net
  synthesis and bus member/conflict ERC work; directive labels, legacy
  netclass flags and rule areas parse/render/edit and resolve net/component
  classes with `undefined_netclass` ERC. Unported: explicit class precedence/override
  editing and schematic-to-PCB transfer, rule-area circle/arc shapes and
  semantic BOM/board/simulation effects, net chains, extra directive field
  types, unconnected-pin markers, text variables and hyperlinks. Source: `sch_bus_entry.cpp`, `sch_netchain.cpp`,
  `sch_rule_area.cpp`, `variant_symbol_utils.cpp`, and the Search/Net Navigator
  and bus/netclass dialogs.
- **Drawing and annotation:** KaiCad edits field visibility with Show
  checkboxes in Properties, and edits field value, visibility, H/V alignment,
  custom-field add/reorder/remove, unit/body style, angle, mirror,
  pin-number/name visibility and exclusion attributes in the KiCad-style E
  Symbol Properties dialog with General, Pin Functions and Embedded Files tabs,
  including Show Name/Italic/Bold font-style flags, existing custom-field
  renaming and base64 embedded-file add/remove, and drags field text directly
  on the canvas; it also edits font size/angle/X/Y position, Symbol Fields Table Value,
  Footprint and custom-field values with sortable columns and CSV export,
  selected label names, and literal replace-all over all-sheet labels; search
  supports match case, whole words, wildcards, regular expressions and
  cross-sheet labels with Find Next/Previous; Page Settings edits paper size
  and title-block title/date/revision/company; sheet lines, polylines,
  rectangles, circles, arcs, text, text boxes, tables, Bezier curves and PNG
  images exist, and explicit child-sheet page numbers edit and persist. Pin
  Functions rows edit base name, alternate assignment, electrical type and
  graphic style, and the Simulation Model dialog edits hidden `Sim.*` SPICE
  fields; both commit with the Symbol Properties dialog in one undo step.
  Unported: KiCad 11 ellipses,
  lock/override, general wire/label/shape property dialogs, general
  text/graphics bulk editing, field autoplacement, multi-object property
  editing and per-symbol field selection (`sch_find_replace_tool.cpp`,
  `fields_grid_table.cpp`, `autoplace_fields.cpp`, `sch_table.cpp`,
  `sch_shape.cpp`, `sch_textbox.cpp`, `sch_bitmap.cpp`,
  `dialog_global_edit_text_and_graphics`, etc.).
- **Connectivity-aware editing:** deterministic geometry connectivity derives
  nets from pins, wires, junctions, labels, power symbols and sheet pins; Net
  Navigator highlights nets and the ERC window reports 29 rules with markers
  and go-to-sheet links; bus aliases, unfolding and bus-member net synthesis
  cover bus connectivity across sheet scopes. Connected pointer/`G` drag pulls
  attached wire ends and markers, selected wire vertices drag with live preview
  and move attached endpoints, markers and junctions on commit, wire start/end
  points edit in Properties, Split Wire Here creates two same-style pieces,
  45° Dogleg Here adds a 45-degree plus orthogonal elbow, Multi-Bend Dogleg
  Here adds a symmetric two-bend 45-degree route, moving a wire vertex or
  segment reshapes T connections by breaking the through-wire at the old
  point, and automatic junctions normalize after edits; whole wire segments
  drag with live preview while moving attached wire ends and markers. New
  automatic and manual junctions split crossed wires into same-style pieces,
  like KiCad's `BreakSegments`. Pin drag moves its parent symbol and connected
  drags paint non-blocking net-collision/disconnection markers. Unported: full
  KiCad net-name priority and sheet-pin/global-label connectivity beyond the
  modeled subset.
- **Reusable design:** schematic design blocks (`sch_design_block_utils.cpp`),
  design variants, library-table configuration/import, and Managed Design
  Workspace part/search/review flows (`mdw_*`, `remote_symbol_*`).
- **Persistence/undo coverage:** complete object coverage, compound commands,
  lock state, sheet-level edits, and full editor settings (grids,
  display, colors, crosshair, mouse, local history, hotkeys). Schematic edits
  cover supported active-sheet objects; reused-sheet reference/page tables
  round-trip and sync on reference edits. The launcher keeps one sibling `.bak` backup, a hidden
  autosave snapshot and per-project schematic display settings, but there is no
  recovery prompt or general project-settings UI.

### 1.2 ERC (`eeschema/erc`)

KiCad's ERC is a full rule engine plus interactive marker/exclusion/settings UI
and job output. KaiCad implements 30 KiCad-keyed connectivity rules in a GUI ERC
window with severity text, active-sheet markers and go-to-sheet links, including
the 12×12 pin-conflict matrix, driver rules, naming/grid/ground issues,
bus-label exclusion, alias-aware vector/group bus member expansion,
`bus_definition_conflict`, `bus_to_bus_conflict`, `bus_to_net_conflict`,
`net_not_bus_member`, conflicting bus label names, dangling directive labels,
project-aware `undefined_netclass` and annotation/duplicate checks, plus
persisted per-rule severities and marker exclusions. Remaining providers
include embedded-symbol/library mismatch and simulation-model checks; complete
rule-area semantic checks, KiCad net-name priority edge cases and full bus
syntax beyond the modeled subset remain open. KiCad
tests visible in `erc.cpp` cover, among others: duplicate sheet names and
suffixes, reference suffixes/mismatches, annotation state, multi-unit and
missing-unit footprints, stale/duplicate/bad/unmapped pin maps, empty power
values, empty labels, whitespace in fields, released library parts, missing
netclasses, label connected to multiple wires, four-way junctions, no-connect
pins, foreground text variables, pin-to-pin electrical conflicts, simulation
field conflicts, missing footprints/library symbols and more. The UI supports
severities, exclusions, marker navigation and configurable pin-conflict maps —
all unported.

### 1.3 Simulation (`eeschema/sim`)

Entirely unported: ngspice integration (`ngspice.cpp`),
`sim_lib_mgr`, SPICE/IBIS libraries and models (behavioral, ideal, ngspice,
R/L/mutual, multi-unit, raw SPICE, subckt, switch, transmission line, XSPICE and
device data), operating-point collection, `spice_generator`, SPICE/IBIS value
and model parsers, `kibis` IBIS parser, simulator frame/plots/signals/toolbar,
simulation commands/models/dialogs and job support.

### 1.4 Schematic I/O, imports, outputs and printing

KaiCad supports only the `.kicad_sch` subset. Unported source areas:

- **Schematic importers (`eeschema/sch_io`):** KiCad legacy, Altium, CADSTAR,
  Diptrace, EAGLE, EasyEDA/EasyEDA Pro, EasyPC, gEDA, LTspice, OrCAD, PADS,
  PCAD, Target 3001, plus database and HTTP library I/O. KaiCad has no legacy
  upgrade/downgrade path either (`downgrade/`, `sch_io/kicad_legacy`).
- **Netlist exporters:** KiCad, CadStar, OrCAD PCB2, PADS, Allegro, XML,
  SPICE and SPICE model netlists and the full `netlist_generator` workflow.
  KaiCad's geometry-derived connectivity feeds the netlist adapter, and File →
  Export → Netlist shows derived net/symbol counts; writing netlist files from
  the editor and third-party formats remain unported.
- **BOM:** plugin-based BOM export (`bom_plugins.cpp`, `dialog_bom`), grouped
  and variant-aware BOMs and Python BOM export.
- **Plot/print:** File → Plot writes the current sheet to SVG or PDF (vector
  scene, embedded PNG in SVG, placeholder in PDF); print, PostScript/HPGL,
  bundle plotting and KiCad plot/print dialogs (`sch_plotter.cpp`,
  `printing/sch_printout.cpp`) remain unported. Schematic compare with another
  file or local-history snapshot writes a summary window; graphical diff and
  merge remain unported.
- **Graphics import:** SVG/DXF/bitmap graphics import into schematics and
  symbols (`import_gfx/`, `gfx_import_utils.cpp`).
- **Editor dialogs absent:** the 50 non-base `eeschema/dialogs/` files include
  annotate, BOM, change symbols, bus alias, net chain, database library, symbol
  lib ID edit, page settings, ERC/ERC jobs, export netlist, field properties,
  global edit graphics, image/junction/label/line/pin/sheet/shape/text/textbox/
  table properties, import symbol select, lib pin/fields tables/new symbol/
  symbol props, migrate buses, plot, remote symbol config, rescue, field case
  conflicts, schematic setup, find, import settings, simulator command/model/
  format, symbol chooser/fields table/properties/remap, update from PCB, update
  symbol fields, user-defined signals, wire/bus properties and IBIS reporter.

### 1.5 Symbol editor and libraries

KaiCad parses `.kicad_sym` into `core::SymbolLibrary`, loads project
`sym-lib-table` or local `.kicad_sym` files into a searchable placement chooser,
and exposes a dialog-based Symbol Editor (UI-39) that lists project libraries,
creates, renames and deletes symbols, edits fields, pins, simple graphics and
embedded files, and saves with source preservation and a backup. There is no
unit/body-style editing, derived-symbol authoring, library
manager/browser or synchronization workflow. Unported
upstream: `eeschema/symbol_editor/` (18 files covering edit frame, tabs,
settings, undo, import/export, plotter, library manager, menubar/toolbars),
symbol body/pin/field/unit/body-style/derived-symbol editing, each symbol
checker/validation, "Edit Symbol Fields", "Edit Library Symbol", symbol
preview/viewer, bulk library link edits, rescue/remap, library table manager
(`Manage Symbol Libraries`), database/SQLite/ODBC/ACE libraries, remote symbol
download/OAuth flows and symbol-library export/import. `.kicad_sym` writes are
not exposed as an editor workflow and unsupported constructs remain preserved.

## 2. PCB editor and footprint ecosystem (`pcbnew`)

### 2.1 Project integration, placement and board objects

Studio's PCB editor is standalone. Unported:

- **Project coupling:** sibling project/board loading and two-way
  component/footprint and net cross-probing exist; board footprints carry the
  symbol `(path ...)` link written by forward annotation, which now matches
  path-first, Tools → Update Schematic from PCB copies board references,
  values, footprint links and matching fields and creates missing fields back
  into the schematic (UI-43/UI-44/UI-45), forward annotation has an options
  dialog with a removal preview for re-linking by reference and deleting
  unlinked footprints, plus project net-class limit transfer; back annotation
  renames labels from board pad/track nets, PCB geographical re-annotation
  assigns references from position, and CMP footprint-association files export
  and import (UI-46). Unported: one unified undoable project document, custom
  net constraints, ratsnest generation/display refinements and pin/pad
  highlighting (`netlist_reader/`, board netlist updater, `ratsnest/`,
  `cross-probing` integration).
- **Footprints and pads:** footprint chooser/library placement, footprint
  editor/viewer/wizard (`footprint_*.cpp`, 18-ish wizard/frame files), footprint
  library browser/adapter/reconciler, footprint checker/library parity,
  footprint fields table, pad stacks, custom pad primitives/shapes, hole
  settings, mask/paste overrides, net ties, pad/via/track properties dialogs,
  exchange footprints, footprint association/position tools and local library
  import. KaiCad `.kicad_mod` parsing retains many of these but does not edit
  them semantically in Studio.
- **Board geometry and attributes:** arbitrary `Edge.Cuts` outline drawing,
  non-copper/user layer management, board setup/stackup/dielectric/material/
  finish/panel (`board_stackup_manager/`, `board_tables/`), zone drawing,
  priority/thermal/island settings and real copper pouring (`zone_manager/`,
  `pcbnew/zones.cpp`, `zone_filler`), keepout/rule-area editing, dimensions,
  graphics, text/text boxes/tables/barcodes/images/targets, groups, locking,
  align/distribute, arrays, exact move/position-relative/offset-outset,
  multi-object selection/filters, clipboard/duplicate, pin/gate/pad swapping,
  board stats/reports/search/find-by-properties, net inspector and vertex
  editor (`pcbnew/tools/`, `pcbnew/widgets/`, `pcbnew/dialogs/`).
- **Advanced copper:** teardrops (`teardrop/`), microwave inductors/polygons/
  footprints (`microwave/`), via stitching, microvia stacks/backdrills/
  counterbores, custom copper shapes and design variants/DNP/component classes.

### 2.2 Routing, length tuning and constraint engine

KaiCad exposes basic A* click-to-route with through vias and has lower-level
push-and-shove/interactive sessions, but does not expose a KiCad-style router.
Unported source (`pcbnew/router/`, roughly 90 files; `autorouter/`,
`length_delay_calculation/`, `generators/`, `constraints/`):

- Live cursor-attached routing with topology/index/inline preview items,
  walkaround, optimizer, shove and multi-drag/block/component draggers.
- Differential-pair placement/routing, pair dimensions and phase/skew tuning,
  meander/diff-pair meander/skew placers.
- Single-track and pair length tuning, matched-length/net-chain tuning profiles,
  delay calculation, tuning-pattern generators, via stitching generators and
  netchain setup.
- Track/via/arc segment dragging, free corners, splitting/trimming, layer
  switching with automatic via insertion, interactive via/size controls,
  collision highlighting, delete-and-reroute, router settings/diff-pair dims/
  rules, test-case saving and autorouter/component autoplacement/spread.
- Specctra DSN export/import/session (`specctra_import_export/`).

### 2.3 DRC, rules and verification

KaiCad's DRC covers a useful geometry subset and clickable report. Unported:
KiCad's 31 `drc_test_provider_*.cpp` providers covering annular width,
connection width/connectivity, copper/physical clearance, courtyards, creepage,
differential-pair coupling, disallow rules, edge clearance, footprint/library
parity, hole size/hole-to-hole, line width, matched length, net-chain tuning
profiles, schematic parity, silkscreen clearance, slivers, solder mask, text
dimensions/mirroring, track angle/length/width, via diameter/stack/stitching
and zone connections; custom rule parser/condition engine and rule editor
(`pcbnew/drc/rule_editor/`), rule/exclusion/severity management, interactive
courtyard clearance, marker exclusions, DRC job configs and JSON schemas
(`resources/schemas/drc.v1.json`).

### 2.4 Footprint/PCB libraries, formats and outputs

- **Libraries:** global/project footprint library tables and installed library
  discovery exist only as parser/bundle preservation; no chooser/manager,
  library consistency checker, footprint generator/wizard, local library import
  or version/lifecycle update manager.
- **PCB import/export (`pcbnew/pcb_io`):** KiCad legacy, Allegro, Altium,
  Autotrax, CADSTAR, Diptrace, EAGLE, EasyEDA/EasyEDA Pro, EasyPC, FabMaster,
  gEDA, IPC-2585, ODB++, PADS, PCAD, Sprint Layout, Target 3001; `pcbnew/downgrade`
  upgrade/downgrade workflows.
- **Fabrication/assembly/mechanical exporters (`pcbnew/exporters`):** Gerber
  and Gerber job/place files, Excellon drill and drill reports/maps, IPC-D-356,
  IPC-2585, ODB++, GenCAD, HyperLynx, IDF, pick-and-place/position files,
  assembly/BOM variants, Specctra and DXF/PDF/SVG/PostScript/HPGL/PNG plots,
  STEP/GLB/U3D/VRML/XAO/BREP/STL/STPZ/3D PDF mechanical exports, stackup and
  fabrication job model (`exporters/fab_model`).
- **Manufacturing/quality features:** teardrops, via stitching, fabrication
  test point/net exports, panelization/board tables, component classes,
  design-block layouts and multichannel repeated layout/routing, embedded files
  and full custom-rule/footprint-rule storage.
- **3D model-aware workflow:** STEP/VRML/IDF/X3D model cache and loaders
  (`plugins/` + `3d-viewer/`), model migration/pickers/preview, material/color
  overrides, raytraced/PBR/OpenGL renderer and shaders, trackball/navlib/
  spacemouse navigation, lighting/appearance controls, render jobs and 3D image
  export. KaiCad's renderer only extrudes basic board geometry in software.
- **Plugin editor dialogs:** 85 non-base `pcbnew/dialogs/` files cover board
  setup/reannotation/statistics, cleanup, constraints, copper zones, arrays,
  diff skew, dimensions, DRC/jobs, drill groups, pad enumeration, footprint
  exchange/fields/checker/properties/wizard, GenCAD/ODB++/STEP/VRML/IDF/BOM/
  position exports, find/search, teardrops/text/graphics/tracks/netlist/settings
  global edits, layer mapping, microvia stack, multichannel, move exact,
  non-copper zones, offset/outset, pad/text/via/track properties, plot/print,
  PNS settings/diff-pair dims, reference image, render jobs, rule areas/shapes/
  tables/targets/textboxes/tuning patterns/via stitching, unused pad layers and
  updates — none are ported in comparable form.

## 3. Standalone KiCad applications not ported

| Application | Source inventory | What is missing in KaiCad |
|---|---|---|
| **CvPcb** | `cvpcb/` — 20 cpp files: association lists, auto-associate, symbol/footprint/library views, equ files, conflict selector, main frame, tools | Entire component-to-footprint assignment application and workflow |
| **GerbView** | `gerbview/` — 55 cpp files: RS-274X/D Gerber + Excellon readers, aperture macros/primitives, D-codes, X2 attributes, collectors/painter, layer/image lists, jobs handler, draw panel, printout, PNG conversion, Gerber diff, export-to-PCBnew, layer mapping dialogs, tools/widgets | Entire Gerber/Excellon viewer and inspection/comparison workflow |
| **3D Viewer** | `3d-viewer/` — 116 cpp files: cache/plugin manager, board adapter/copper/graphics, model viewer, OpenGL/raytrace renderer + shaders/SSAO, trackball/navlib/spacemouse, appearance controls, export image | Model-aware 3D viewer, realistic rendering and navigation, 3D model loading/caching and image export (KaiCad only has basic extruded software preview) |
| **Page Layout Editor** | `pagelayout_editor/` — 28 cpp files: layout/frame/settings/undo/files, drawing tools, design inspector, properties, print/color/display options, import graphics | Entire `.kicad_wks` worksheet editor and custom title-block/plot-sheet workflow |
| **PCB Calculator** | `pcb_calculator/` — 61 cpp files plus `common/transline_calculations` and attenuators | All calculators: board class, cable size, electrical spacing/creepage, color code, E-series, fusing current, galvanic corrosion, PTH size, resistor/divider/regulator, RF attenuators, track width, via size, wavelength and all transmission-line models |
| **Project Manager extras** | `kicad/` menus/dialogs/jobs/PCM/update-manager/local-history/mergetool/import-project files | **Partial:** template selector/copy, parts-only EAGLE schematic import, `.kicad_jobset` create/open/edit/save with `.kicad_prl` `open_jobsets`, and git-backed `.history` snapshots/save tags/restore with backups. Missing: start wizard, other importers, downgrade/archive, jobs runner/execution/destinations, Git Commit/diff-merge UI, update manager, PCM package manager |
| **Plugin system / PCM** | `plugins/` (56 cpp: IDF/OCE-STEP/VRML/X3D loaders, dynamic loader, MDW git backend), `kicad/pcm/`, `common/api` plugin manager | Dynamic native plugin loaders, sandboxing/signing, PCM repositories/downloads/install UI, plugin execution inside editors, Python manager |
| **Serial/space navigation** | `common/spacenav` | Spacemouse/3D navigation device support |

## 4. CLI, jobs, IPC API and automation

**KaiCad `kai-cad` currently offers:** `--help`, `--version`, self-check,
`pcb import|export`, `sch import|export`, `footprint import|export`,
`project import|export|bundle`, `plugins list|show|enable|disable|discover`.

**KiCad `kicad-cli` has 54 `command_*.cpp` commands** across:

- Schematic: ERC; netlist export; plot export; Python BOM export; diff;
  downgrade/upgrade; import.
- Symbol: SVG export; diff; downgrade/upgrade.
- PCB: DRC; Gerber/gerbers/drill/pos/IPC-2585/IPC-D-356/ODB++/GenCAD/
  HyperLynx/IDF/DXF/PDF/SVG/PS/PNG/render/3D/stackup/stats/export formats;
  Specctra export/import; diff; downgrade/upgrade; import.
- Footprint: SVG export; diff; downgrade/upgrade.
- Gerber: PNG conversion, info and diff.
- Project/jobs/git/API: project downgrade, jobset run, API server, merge tool,
  git merge driver, generic import.

**Partly ported jobs architecture (`common/jobs`, 126 files):** KaiCad has a
`.kicad_jobset` JSON editor with KiCad's `meta.version=1`/`jobs`/`outputs`/`only`
schema, a static common job-type catalog, default folder/archive outputs and
unknown-type preservation, but no job execution. Unported: jobset registry/
dispatcher, destinations, archive/copy-file/execute-command execution, all
export/import/diff/DRC/ERC/upgrade/downgrade job classes, jobs runner UI and
typed `resources/schemas/jobs.v1.json`.

**Unported API and automation:** modern IPC API (`common/api`, `api/proto`,
`api/schemas/api.v1.schema.json`) with command/task/job schemas, cross-probe,
annotation, variants, libraries, schematic rules and MDW proto definitions;
Python plugin/scripting runtime and embedded Python integration; `eeschema/api`
and `pcbnew/api` handlers for libraries, tasks and board/schematic objects;
HTTP/OAuth remote library and remote symbol downloads; external plugin CLI
execution.

## 5. Shared infrastructure and platform (`common/`, `libs/`)

KaiCad uses its own Rust/egui architecture rather than wxWidgets/KiCad's
GAL/RHI stack, so not every line needs a literal port. The following
capabilities and behaviors are nevertheless source systems KaiCad does not yet
have equivalents for:

| Source area | Unported capabilities |
|---|---|
| `common/drawing_sheet` | `.kicad_wks` parser/model/IO/painter/undo/proxy; custom worksheet and title-block definitions |
| `common/font`, `newstroke` | KiCad stroke font engine, fontconfig/outline decomposition, text attributes, stroke-text plotter quality |
| `common/plotters` | Common/DXF/Gerber/PDF/PNG/PostScript/SVG plotters, drill markers, font and line-style machinery, plot previews |
| `common/import_gfx` | SVG/DXF/bitmap importer plugins and manager |
| `common/netlist_reader` | KiCad/legacy netlist import for forward annotation |
| `common/libraries`, `common/database` | Library tables/managers, SQLite/ODBC/ACE database libraries, autofill, DB worker |
| `common/properties`, widgets | Typed/editable property system and property manager, fields tables, property variants, search widgets, grid/color/netclass/layer selectors, HTML help, dockable panels |
| `common/settings`, `common/project` | App/JSON/color/grid/board/netclass/component-class/BOM/CvPcb/tuning settings persistence, project archiver, project templates/downgrade/local settings |
| `common/tool`, `common/view`, `common/gal`, `common/rhi` | Action/tool/selection/point/grid/zoom frameworks, OpenGL GAL, Vulkan/RHI compute/compositor pipelines (KaiCad uses egui and a CPU renderer) |
| `common/git`, `common/diff_merge`, `mdw/`, `common/mdw` | Full git backend/SSH/merge driver/trivial merge, semantic diff/merge engine and validators, Managed Design Workspace backend registry/supervisor/credentials/sessions/locking/events/review/ECO/revisions, signing |
| `common/jobs`, `common/http_lib`, `common/oauth` | Jobs framework, remote HTTP library, OAuth loopback/PKCE/session/token store |
| `common/transline_calculations`, microwave/attenuator libs | Shared calculation engines behind PCB Calculator |
| `common/text_eval`, `common/api`, `resources/schemas` | Expression evaluator (`libleval`), IPC/API and DRC/ERC/remote-symbol schemas |
| `qa/`, `demos/`, tooling | Upstream regression/visual/DRC/ERC/Gerber/plotter test harnesses and demos (KaiCad has its own Rust tests and fixture corpus) |

KaiCad's UI shell already has menus, toolbar assets, docks, themes, headless
testing and project persistence tailored to egui; those are not expected to
mirror KiCad's wxWidgets internals. Missing user-visible equivalents include
preferences/setup dialogs, configurable grids/colors/hotkeys/toolbars, autosave/
recovery, panel layout persistence, context menus, cross-editor clipboard
classification and version-control/diff-merge UI (local history snapshots and
restore are partly ported through the `git` command).

## 6. Schema and protocol assets not yet represented

`resources/schemas/` and `api/` define machine-readable contracts absent from
KaiCad:

- `drc.v1.json`, `erc.v1.json`, `jobs.v1.json` — structured DRC/ERC/jobset
  schemas.
- Remote symbol provider metadata/manifest/RPC schemas — remote library
  service integration.
- `api/schemas/api.v1.schema.json` and `api/proto` — API command/task/job,
  cross-probe, annotation, variant, schematic rules, library and MDW envelope/
  lifecycle/locking/parts/search/review/BOM/ECO/revision protocols.

KaiCad's existing JSON interchange for `.kicad_pro`/`.kicad_mod` and its
`core` documents is separate from these upstream schemas.

## 7. Source-driven porting priorities

This sequence aligns with existing plans rather than replacing them. For
dependency-ordered editor slices and acceptance gates, use
[EDITOR_PARITY_PLAN.md](EDITOR_PARITY_PLAN.md); for project-wide delivery see
[TODO.md](TODO.md#kicad-porting-priorities).

1. **Close the schematic capture loop (highest leverage):** symbol chooser and
   project/global library placement from `.kicad_sym`, power symbols, recursive
   hierarchy/child sheets and sheet pin/label editing, geometry-derived
   connectivity and net highlight/Net Navigator, then full ERC rules/UI and
   marker navigation. Add general property/field dialogs and Symbol Fields
   Table, schematic graphics/text, explicit class precedence/override editing and
   schematic-to-PCB transfer, and output commands (netlist/BOM/plot/print). Each slice should reuse parser/
   engine semantics and preserve source.
2. **Connect schematic to board:** unified project document, stable identity,
   forward/back annotation, footprint assignment/chooser and ratsnest;
   footprint/board property editing and direct board object manipulation next.
3. **Make PCB editing production-oriented:** expose physical stackup/board
   setup, arbitrary outlines, zone pouring, rule areas/netclasses/custom rules
   and full DRC providers/exclusions; expand routing toward KiCad PNS live
   modes, layer/via switching, differential pairs and length tuning; add
   manufacturing/assembly/mechanical exports and validate against KiCad CLI.
4. **Build the missing companion tools:** Symbol Editor and Footprint Editor/
   Wizards plus library managers/synchronization, then CvPcb, GerbView, full
   3D model viewer, Page Layout Editor and shared PCB Calculator equations.
5. **Add automation and shared workflows:** jobs/jobsets and `kicad-cli`-style
   command coverage for scripted exports/checks, modern IPC API/Python/
   scripting boundary, PCM/plugin execution and signing, then semantic diff/
   merge, git integration, local history and MDW workspace capabilities.
   Introduce shared settings/preferences, drawing-sheet, font/plotter and
   library infrastructure incrementally where slices above require them.

## Appendix A — Source snapshot counts

| Directory | `.cpp` / `.h` (approx.) | Notes |
|---|---:|---|
| `eeschema` | 491 / 485 | Includes 50 non-base dialogs, ERC, simulation, netlist exporters, importers, symbol editor, tools/widgets |
| `pcbnew` | 765 / 765 | Includes 85 non-base dialogs, router, DRC, 3D/fab exporters, footprint editor, importers, tools/widgets |
| `kicad` | 105 / 119 | Project Manager UI plus 54 CLI command implementations |
| `cvpcb` | 20 / 16 | Component-to-footprint assignment tool |
| `gerbview` | 55 / 46 | Gerber/Excellon viewer |
| `3d-viewer` | 116 / 100 | 3D viewer/renderers |
| `pagelayout_editor` | 28 / 25 | Drawing sheet editor |
| `pcb_calculator` | 61 / 73 | Calculator application |
| `plugins` | 56 / 53 | 3D/model plugins, loader, MDW git backend |
| `common` | 855 / 374 | Shared engines, jobs, API, plotters, drawing sheet, git/diff/MDW, widgets |
| `api`, `resources/schemas` | — | IPC protobuf/JSON schemas; DRC/ERC/jobs/remote-symbol schemas |

Source counts exclude headers outside these trees and third-party code; they
are included to convey breadth, not to imply a line-by-line porting target.

## Appendix B — Immediate KaiCad-side gaps already tracked

The detailed current-code editor inventories remain in:
[SCHEMATIC_EDITOR_COMPARISON.md](SCHEMATIC_EDITOR_COMPARISON.md),
[PCB_EDITOR_COMPARISON.md](PCB_EDITOR_COMPARISON.md),
[TODO.md](TODO.md#-kicad-porting-priorities) sections 1–9 and the ranked
schematic gaps, and
[EDITOR_PARITY_PLAN.md](EDITOR_PARITY_PLAN.md). This audit adds the full source
breadth beyond those editor slices: the standalone KiCad tools, shared
infrastructure, jobs/CLI/API/jobsets, git/diff/merge/MDW, schemas and
specialized manufacturing/simulation systems that the editor-focused documents
do not enumerate.
