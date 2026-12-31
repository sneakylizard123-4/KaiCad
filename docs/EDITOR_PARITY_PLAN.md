# KaiCad — Editor Parity Implementation Plan

## Status and scope

**Status:** M0, M1, the bounded UI-1/UI-2/UI-3/UI-4/UI-5/UI-6 increments, the
UI-7/UI-8 symbol-graphics, hit-testing, transform, deletion and Reference
editing slices, the source-aligned UI-9 schematic menu/panel slice, the UI-10
pointer drag-to-move slice, the UI-11/UI-12/UI-13 multi-selection,
clipboard/custom-field, connectivity-aware wire, line-mode, annotation and
Find/zoom-to-selection slices, the UI-14 project-library symbol/power
placement, recursive hierarchy editing, geometry-derived connectivity/ERC,
fields table, find/replace, autosave/backup and project display-setting slices,
the UI-15 KiCad schematic view/keybind alignment slice, the UI-16 schematic
grid-preset and dock-control slice, the UI-17 Properties-grid/Hierarchy-tree
slice, the UI-18 schematic top-bar action slice, the UI-19 schematic library
management slice, the UI-20 schematic annotation dialog slice, the UI-21
connectivity ERC slice, the UI-24 bus/graphics/reused-sheet-instance slice,
the UI-25 bus/graphics editing and bus-aware ERC slice, the UI-26 bus alias,
unfolding and bus-net synthesis slice, the UI-27 directive-label/rule-area and
class-resolution slice, the UI-28 connectivity-safe drag, wire endpoint editing
and automatic junction normalization slice, the UI-29 wire vertex drag,
split and 45-degree dogleg slice, the UI-30 whole wire segment drag with
junction maintenance slice, the UI-31 per-field Show checkbox and Symbol
Properties (E) dialog slice, the UI-32 KiCad-style tabbed Symbol Properties
dialog slice, the UI-33 footprint chooser and schematic color themes slice,
and the UI-34 lasso selection, design-class inspector and Switch to PCB Editor
slice are implemented (re-run the test count on a machine with the Rust
toolchain). Editing global/system
library tables and user/third-party
global libraries, full library/symbol editing,
explicit class precedence/override editing
and schematic-to-PCB transfer, complete rule-area semantics, remaining graphic
tool dialogs and text boxes/tables/images,
pin selection, remaining ERC providers and output workflows and a bounded
standalone PCB slice remain open. Reused-sheet per-path reference/page tables
landed after UI-34; later slices added field style flags and custom-field
renaming (UI-35), SVG/PDF plot (UI-36), schematic compare with file/local
history (UI-37), sheet pin editing (UI-38), a library Symbol Editor, Embedded Files management, direct field dragging and live connected-drag preview (UI-39), editable Pin Functions/Simulation Model dialogs, Symbol Editor preview/validation, multi-bend dogleg routing and T-interior reshaping (UI-40), and sheet-pin add/remove, modal U/V/F field dialogs, BOM columns/grouping, an editable pin conflict matrix, net-class precedence and schematic-to-PCB net-class transfer, PostScript/HPGL and all-sheet bundle plotting, a user global symbol-library table, and Symbol Editor unit/body-style and polyline/arc/style editing (UI-41).
This plan does not claim KiCad feature parity. For the broader source-tree
inventory of unported KiCad applications, engines, job/API infrastructure and
shared systems, see the [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

This document breaks the editor portions of the
[KiCad parity program](TODO.md#kicad-parity-program) into testable vertical slices. The gap
inventories remain in the [schematic comparison](SCHEMATIC_EDITOR_COMPARISON.md)
and [PCB comparison](PCB_EDITOR_COMPARISON.md). The existing P2 interchange
milestone is complete for its documented subset; completing these editor
milestones must not be confused with supporting every KiCad file construct.

“Parity” here means usable editing workflows plus tested save/reopen fidelity
and KiCad-aligned views/keybinds for the documented subset, not identical
rendering pixels.

## Baseline

KaiCad already has reusable schematic, PCB, routing, DRC, library and KiCad
interchange engines. Studio can open supported board and schematic files, edit
some objects and retain many unmodelled KiCad constructs. A KiCad-style dark
shell surrounds a light schematic sheet and dark PCB canvas. The schematic has
Select/Wire/Junction/No-Connect/Local Label/Global Label tools, continuous
wire-chain preview/one-step commit, no-connect toggling, root-sheet
selection/deletion, existing Reference/Value/Footprint editing, component
pointer drag-to-move, nudge/rotate/mirror/delete and shared undo/redo. Resolved symbols render
library bodies/pins with arcs/text and pin decorations, placed Reference/Value
fields, read-only child-sheet pin labels and zoom-scaled text; component hit
testing uses parsed body/pin geometry with a placeholder fallback for
unresolved symbols. The PCB exposes grid/layer visibility,
named board-local nets and DRC location focus. Board and schematic documents
remain independent, and several engine capabilities are not connected to the GUI.

The first milestone must therefore improve an actual editor workflow without
creating another disconnected engine. Every milestone must make clear whether
it supports **new documents**, **imported documents**, or both.

## Working rules

1. Reuse semantic operations in `core`, `schematic`, `pcb` and `kicad-parser`;
   do not implement private GUI geometry, netlists, DRC or file exporters when
   an existing engine can do the job.
2. Keep interactive state and commands testable without a native window.
   Headless tests must not depend on fabricated GUI coordinates or a display
   server.
3. Treat imported and new objects through the same code paths. Preserve stable
   identifiers, library definitions, child-sheet references, settings and
   retained unknown S-expressions on every supported save path.
4. Make edits atomic and undoable. Rejected edits leave the previous document
   intact; a new edit invalidates redo history.
5. Do not claim rendered or connected pins from position guesses. Parsed pin
   geometry and explicit connectivity predicates are required.
6. Distinguish an interoperability round-trip test from an editing test and
   from a connectivity/DRC test. A successful parse is not evidence of parity.
7. Keep concurrent work file-scoped. A symbol/parser subagent must not edit the
   GUI integration owned by another agent. The parent integrates both and runs
   workspace verification.
8. Update capability claims, controls and fixture validation with the feature;
   leave old milestone test totals as historical evidence.

## Delivery sequence

The stages below subdivide the existing P0/P1 program into smaller enabling
increments. An early standalone-editor increment does **not** by itself complete
P0, P1 or the integrated-project exit criterion.

### M0 — Fidelity and regression baseline

**Status: complete.** The pre-change workspace baseline was 415 passing tests;
the current verified workspace total is 854.

- Preserve the completed launcher, existing CLI entry points and current file
  behavior while introducing the new editing commands.
- Establish focused fixtures for component metadata edits, object deletion,
  nested sheets and retained symbol definitions/unknown nodes.
- Separate domain, rendering and hit-testing regression tests so a canvas can
  be tested headlessly through real view transforms.
- Run the current workspace suite before assessing the first change. Record
  new totals only from actual verification output.

**Gate:** the existing behavior has a regression baseline and no editor change
silently discards source constructs that were previously retained.

### M1 — Select and edit existing schematic objects

**Status: complete for the documented standalone/root-sheet subset.** This was
the first vertical slice; it does not complete the integrated-project P0/P1
exit criteria.

**Completed vertical slice.**

- Add an explicit Select mode and a separate Wire tool; a normal selection
  click must not create a wire.
- Hit-test placed components and wires using the same world/screen transforms
  as painting. Select by stable object identity and draw a visible selection.
- First fix semantic component-property export: imported properties are both
  parsed and source-preserved, and the current export branch ignores semantic
  changes whenever a preserved property exists. Merge supported semantic edits
  with retained formatting/source rather than displaying edits that save drops.
- Show component identity and properties in an inspector. Initially support
  deliberate **Value** and **Footprint** edits with deterministic validation
  and a clear failure path. Keep Reference read-only until annotation and
  KiCad `instances`/`symbol_instances` ownership are handled together.
- Delete selected wires through bounded undo/redo history. Include existing
  wire-capture history and new property/wire edits in one coherent document
  history, rather than letting the two histories drift. Defer component
  deletion to the annotation/instance milestone rather than leaving conflicting
  preserved instance records behind.
- Preserve current sheet-scoped WIRE semantics. Moving connected symbols,
  multi-selection, pin snapping and netlist synchronization are not accepted
  merely because a component or wire happened to change position. Component
  movement additionally requires retained property-field positions to move
  with the body; implement it with semantic symbol geometry in M2, not with
  disconnected body/property updates.

**Implementation focus:** semantic property import/export merging, schematic
document/selection APIs, canvas input, inspector and parser-backed round-trip
tests. No `.kicad_pro` manager, manufacturing export, Reference annotation,
component deletion or hand-authored substitute symbol graphics is in scope.

**Acceptance:**

- Component and wire hit tests work at non-default pan and zoom.
- Clicking empty space clears selection without inserting geometry.
- Value/Footprint edits and wire deletion repaint immediately and survive undo,
  redo, save and reopen in the supported `.kicad_sch` subset. Semantic edits
  merge with preserved fields rather than causing duplicate properties or
  discarding untouched effects and source nodes.
- Invalid edits and failed opens preserve the prior editable document.
- Existing `lib_symbols`, unknown nodes and untouched child-sheet references
  survive an edit/save/reopen test. Tests must also forbid snapshot-only wire
  undo, which previously failed to clear the exclusive imported root body.

**Verified M1 evidence:** semantic property placement/merge support is in
`core`/`kicad-parser`; selection, shared history and canvas/inspector actions
are in `gui`. Headless tests cover non-default-view hit testing, atomic field
validation, mixed undo/redo, grid preview/commit and imported save/reopen
preservation. Reference editing, component deletion, body/pin-aware hit
testing, connectivity and component movement remain explicitly deferred.

### UI-1 — KiCad 10 shell and bounded object workflows

**Status: complete for the documented visual/interaction subset.** This increment
improves recognition and daily editing ergonomics; it does not satisfy M2 or
PCB-1 acceptance gates and is not a pixel-identical KiCad clone.

- Rebuild the launcher as a Project Manager-style workspace and the editors with
  compact menus, icon toolbars, a left tool palette, Appearance/Properties dock
  and coordinate/grid/units status bar. Icons are self-contained vector drawing.
- Use the installed KiCad 10 default schematic and PCB canvas palettes. Add a
  light schematic worksheet/grid and PCB grid/copper-layer visibility controls.
- Add undoable root-sheet junction, no-connect and local/global-label placement,
  selection and deletion to the schematic, using the existing 1.27 mm snap.
- Add validated named board-local net creation, declared-plus-used route net
  selection and clickable DRC locations that centre the PCB canvas.
- Keep native-window-independent tests for commands and complete launcher/editor
  shell rendering. Real symbol graphics, footprint placement, connectivity,
  forward annotation and integrated projects remain in their original milestones.

**Verified evidence:** 454 workspace tests pass, including headless shell renders,
placement/undo, atomic net validation, layer/grid behavior and DRC focus.

### UI-2 — KiCad-source-derived schematic interactions

**Status: complete for the documented bounded interaction subset.** The behavior
was studied in the local KiCad checkout at `d38a98fc41` and reimplemented in
Rust; no C++ implementation was copied verbatim.

- Port continuous Wire behavior from `doDrawSegments`: clicks fix preview
  vertices, double-click or Enter finishes the chain, Backspace removes the last
  fixed point and Escape cancels before leaving the tool.
- Keep fixed/rubber-band preview points outside `SchematicData` and history;
  commit every segment through one candidate and one undo step.
- Apply Shift grid override to both preview and clicks. Configurable 45°/90°
  modes, object/pin snapping, automatic junctions and terminal-point auto-finish
  remain deferred until their geometry/connectivity prerequisites exist.
- Port the No-Connect `SingleClickPlace` toggle behavior: clicking an existing
  snapped marker removes it, while an empty point places one, each as one edit.
- Retain the legacy immediate two-point API as a compatibility wrapper.

**Verified evidence:** 458 workspace tests pass. Six GUI tests cover preview-only
state, one-step chain undo/redo, point removal, Shift override, start-only finish,
no-connect toggling, real egui input dispatch and continuous-chain save/reopen.
This does not complete M2 geometry or M4 connectivity.

### UI-3 — KiCad 10.99 Project Manager launcher port

**Status: complete for the empty Project Manager plus recent-project scope.**
This increment ports the launcher from the local KiCad source at
`d38a98fc410d3b9313ee909b34af0b4e4a60d0f8`; it does not implement a loaded
project workspace or change either editor.

- Match the six menu families, left New/Open toolbar, empty 250 px Project Files
  pane, eight launcher rows and three-field status bar. Only Schematic Editor
  and PCB Editor launch implemented KaiCad functionality; other tools stay
  disabled rather than opening placeholder windows.
- Embed KiCad's original unmodified 24 px/48 px launcher PNGs, including their
  CC-BY-SA-4.0 license and contributor attribution under
  `crates/gui/assets/launcher/`.
- Keep a separate persistent, bounded `.kicad_pro` history with Open Recent and
  Clear Recent Projects. Existing board/schematic recent-document history stays
  session-only.
- Port New Project folder and extension behavior: create a same-named folder by
  default, preserve other filename extensions, append `.kicad_pro`, and refuse
  overwrites. Open Project validates the JSON and records it without pretending
  to load or connect a project tree.
- Preserve typed path dialogs and headless operation; a native file picker and
  loaded-project tree remain separate work.

**Verified evidence:** 465 workspace tests pass. Seven new GUI tests cover
launcher metadata/assets, recent-project persistence, create/open validation,
shortcut actions, folder/extension rules and a populated headless launcher.
Original PNGs were verified byte-for-byte against the KiCad source checkout.

### UI-4 — Launcher project tree and dirty-document prompts

**Status: complete for schematic-only launcher project loading.**

- Load opened and created projects through `ProjectBundle` and populate the
  Project Files pane with project settings, root/child schematics, the board and
  library tables; New Project writes a root `.kicad_sch` stub.
- Open connected schematic rows in the schematic editor. Board rows report that
  the PCB editor is unavailable in this schematic-only build; library-table rows
  report their loaded library counts.
- Prompt Save/Discard/Cancel for dirty schematics before switching, creating,
  opening or closing documents, closing the project, quitting or closing the
  window. Untitled documents defer the pending action until Save As completes.

**Verified evidence:** 481 workspace tests pass. Five new GUI tests cover the
project tree and bundle loading, connected schematic/board/library activation,
dirty-document prompts with save/discard/cancel, untitled deferred saves and
headless rendering of the tree and prompt.

### UI-5 — Native file pickers

**Status: complete.**

- Add a `file_picker` module using `rfd` for native OS open/save dialogs
  (XDG desktop portal with zenity fallback on Linux; system dialogs on Windows
  and macOS), with mode-specific titles, filters, starting directories and
  suggested file names.
- Route New/Open Project and board/schematic open/save through the native
  picker; keep the typed path dialog as an internal fallback for empty-path
  correction.
- Cancelling leaves the current document untouched; cancelling an untitled
  Save As from the dirty prompt clears the pending action and keeps the dirty
  document open.
- Keep headless testability through injectable fake/disabled pickers that do
  not create a window.

**Verified evidence:** 486 workspace tests pass. Two new picker unit tests and
three new GUI flow tests cover fake selection/cancellation, New Project
folder/extension rules, project/schematic opening and untitled deferred Save As
through the native picker.

### UI-6 — Schematic text and sheet-pin rendering

**Status: complete for the documented rendering subset.**

- Parse and render KiCad property placements for component fields: absolute
  position, rotation, font size and justify flags now place Reference/Value
  text; missing placements fall back to symbol bounds.
- Parse child-sheet pins into typed `SheetPin` records and render their markers
  and labels inside the child-sheet border; preserved source pin nodes still
  round-trip through export.
- Convert schematic text and text offsets from KiCad millimetre heights so zoom
  changes text size with geometry, instead of keeping fixed pixel fonts.
- Add one headless GUI canvas render test (486 to 487 total); extend parser
  and GUI test assertions for property placement/font/justify, sheet-pin label
  anchors/rotation and text size growth with zoom.

**Verified evidence:** 487 workspace tests pass, including parser assertions
for property placement/font/justify and sheet pins, and the headless schematic
render test that checks field anchors, sheet-pin label anchors/rotation and
text size growth with zoom.

### UI-7 — Symbol graphics, pin decorations and geometry hit testing

**Status: complete for the documented standalone/root-sheet subset.**

- Parse and model symbol `arc` (start/mid/end) and `text` (content, position,
  rotation, font size, justification, hidden flag, style) graphics plus all
  KiCad pin decoration styles (inverted, clock, inverted clock, input low,
  clock low, output low, edge clock high, non-logic). Derive nested-symbol
  unit/body-style context, including shared `*_0_1` graphics for every unit.
- Render sampled arcs, symbol text, pin decorations, filled shapes and
  zoom-scaled pin-name offsets. Hit-test resolved components by parsed
  rectangle/circle/polyline/arc figures and visible pin geometry in schematic
  space, include filled-shape interiors, and keep placeholder bounds only for
  unresolved or geometry-less symbols. Component bounds include pins and arcs.
- Keep Bezier graphics and unsupported path constructs source-preserved.

**Verified evidence:** parser tests cover symbol arcs, text, pin styles and
unit/body-style context; GUI tests cover geometry hit testing, arc sampling and
bounds, and the headless render test draws arcs, symbol text and an inverted
pin. `mesh_hand` and `sdr_display/power` smoke-imported with parsed arcs,
polyline/circle graphics and pin lines.

### UI-8 — Component transforms, deletion and Reference editing

**Status: complete for the documented standalone/root-sheet subset (M2 slice).**

- Arrow keys nudge selected root-sheet objects (components, wires, junctions,
  no-connects, labels) by one 1.27 mm grid step; component move moves typed
  property placements with the body. `Component::rotate_ccw/cw` and
  `mirror_in_place` update placement, graphics, pins and property placements in
  one atomic edit; `R`/`Shift+R` rotate and `X`/`Y` mirror, with toolbar and
  inspector actions enabled for selected components.
- Delete selected components while removing their preserved KiCad per-symbol
  instance records and retaining `lib_symbols`; undo/redo restores the record.
  Reference, Value and Footprint edit together as one undoable field edit;
  Reference validation rejects empty, whitespace-containing or overlong names.
  The parser exporter rewrites preserved per-symbol `instances` and legacy
  `symbol_instances` references, writes mirror/convert semantically and merges
  property placement rotation.
- Pointer drag landed in UI-10; multi-select, copy/paste/duplicate and
  general/custom field editing landed in UI-11; wire snapping/auto-junctions
  and line modes landed in UI-12; annotation and Find/zoom-to-selection landed
  in UI-13.

**Verified evidence:** 497 workspace tests pass. New tests cover core
rotate/mirror transforms, parser export/reopen round trip and legacy instance
rewrite, GUI move/rotate/mirror/delete save/reopen round trip, root-object move,
reference editing undo/redo and app inspector field buffers.

### UI-9 — Schematic menus and dock panels

**Status: complete for the documented standalone/root-sheet subset; menu and
panel structure aligned with the local KiCad source at `d38a98fc41`.**

- Replace the generic Studio editor menus with the KiCad 10 schematic menu model
  from `eeschema/menubar.cpp` and `common/eda_base_frame.cpp` (File, Edit, View,
  Place, Inspect, Tools, Preferences, Help), including Open Recent (session
  files), Save As, Import/Export, Attributes, Variants, External Plugins, Set
  Language and the standard Help entries. Entries reuse shared toolbar action
  metadata; implemented commands and panel toggles are enabled and unsupported
  items stay visible but disabled.
- View → Panels matches the source list: Properties, Version Control, Search,
  Hierarchy Navigator, Net Navigator (default upstream because incremental
  connectivity is enabled), Design Blocks and Remote Symbols. Properties, Search,
  Hierarchy Navigator and Net Navigator (added by UI-14) toggle in KaiCad; the
  remaining panels stay disabled. Selection Filter has no menu entry and shows
  automatically while Schematic Hierarchy/Net Navigator or Properties is
  visible, matching `updateSelectionFilterVisbility()`. Simulator stays under
  Inspect.
- Working panes at UI-9: Properties (default right-dock tab beside Appearance),
  Search (independent bottom pane, hidden by default, `Ctrl+G`), Schematic
  Hierarchy (source pane caption; menu label Hierarchy Navigator, `Ctrl+H` and the
  left-toolbar button) and automatic Selection Filter. The Selection Filter
  limits which object types the Select tool can hit; Search filters symbols and
  active-sheet labels and root-sheet labels by case-insensitive text and selects
  a clicked result (UI-14 extended search to active-sheet labels and
  replace-all); Schematic Hierarchy lists loaded sheets and child-sheet symbols
  with file names and pin counts. UI-14 extended Search with active-sheet labels and
  replace-all, Hierarchy with active-sheet switching/creation/pin sync, and added
  Net Navigator, Symbol Fields Table, the ERC window, context menus and persisted
  display settings.
- Toolbar/action shortcuts and key handling follow the source defaults: Redo
  `Ctrl+Shift+Z`, Refresh `Ctrl+R`, Zoom to Fit `Ctrl+0`, Save As
  `Ctrl+Shift+S`, New `Ctrl+N`, Quit `Ctrl+Q`, Unselect All `Ctrl+Shift+A`,
  Zoom to All Objects `Ctrl+Home`, End finishes the wire tool, `V` runs Edit
  Value and `Ctrl+L` places a global label (upstream `G` Drag is not implemented).
- At UI-9, Version Control, Net Navigator, Design Blocks, Remote Symbols,
  Simulator, Message and ERC-results panels, canvas context menus and most
  disabled menu commands were still planned; UI-14 later delivered Net
  Navigator, the ERC window, context menus and several enabled commands.

**Verified evidence:** 503 workspace tests pass. Tests cover the source menu
structure and View → Panels entries, selection-filter hit testing, deterministic
search results and label selection, automatic Selection Filter visibility,
shortcut toggles and headless rendering of the panels.

### UI-10 — Pointer drag-to-move

**Status: complete for the documented standalone/root-sheet subset (M2 slice).**

- In Select mode, dragging from the currently selected component, root-sheet
  wire, junction, no-connect or label previews a move of that object with its
  properties. Pointer motion snaps to the 1.27 mm grid; holding Shift bypasses
  snapping. Dragging from anywhere else still pans the schematic canvas.
- The preview draws the selected object at the offset without mutating
  `SchematicData`, dirty state or undo history. Release commits one undoable
  `move_selected` edit; Esc cancels the drag without committing; a zero delta
  adds no history.
- Tests cover grid-snapped component and wire drags, preview state and drawing,
  Shift override, empty-space pan fallback, Esc cancellation, undo/redo and
  read-only selection hit checks.

**Verified evidence:** 509 workspace tests passed at that increment (6 new GUI
tests since UI-9).

### UI-11 — Multi-selection, clipboard and general/custom fields

**Status: complete for the documented standalone/root-sheet subset (M2 slice).**

- Selection is a `Vec` of components, root-sheet wires, junctions, no-connects and
  labels. Shift/Ctrl clicks add or toggle objects, `Ctrl+A`/Select All selects
  every enabled object type, and the Rectangle selection mode drags a box that
  selects fully enclosed geometry; default Cursor mode keeps empty-space drag
  as pan. Multi-object delete and grid-snapped move commit one undo step, and
  dragging any selected object moves the whole selection together.
- `Ctrl+C`/`Ctrl+X`/`Ctrl+V`/`Ctrl+D` and menu Cut/Copy/Paste work through a
  document-owned clipboard. Pasted and duplicated objects get deterministic
  fresh UUIDs (including preserved S-expression UUID tokens and property
  nodes), copy property placements and preserved records, select the copies and
  commit one undo step. The exporter now writes typed object UUIDs and skips
  preserved duplicate UUID nodes.
- The Properties dock lists general/custom fields, edits them in one Apply,
  adds new fields with derived placements and removes non-core fields. Field
  names are validated; core Reference/Value/Footprint fields cannot be removed.
  Batch edits validate atomically before history changes and round-trip through
  save/reopen, including placement rotation, font size and justification.

**Verified evidence:** 523 workspace tests pass. GUI tests cover additive/toggle
selection, select-all, rectangle drag and filtered rectangle selection, one-step
multi move/delete, copy/paste/duplicate/cut with fresh UUID save/reopen, custom
field add/edit/remove and batch atomicity, and headless app shortcut histories.

### UI-12 — Connectivity-aware wire snapping, auto-junctions and line modes

**Status: complete for the documented root-sheet subset (M3 slice).**

- Wire preview and clicks resolve nearby parsed pin connection points, root-sheet
  wire endpoints and junctions inside a connection tolerance before falling back
  to the 1.27 mm grid; Shift bypasses snapping.
- Finished wire chains add an automatic junction where wire ends meet an existing
  wire interior or where three or more wire ends meet. Existing junctions and
  no-connect markers at the point suppress duplicate or automatic junctions.
- Free, 90-degree and 45-degree line modes constrain preview, clicks and legacy
  wire add from the last fixed vertex; the left toolbar shows the active mode.

**Verified evidence:** covered in the 523-test total with pin/wire-anchor snap,
free/90/45 constraints and auto-junction suppression tests.

### UI-13 — Reference annotation, Find and zoom-to-selection

**Status: complete for the documented root-sheet subset (M3/M6 slices).**

- Tools → Annotate Schematic fills unannotated (`R?`) and duplicate references
  with the next free number per prefix while keeping first occurrences and all
  unique annotated references unchanged; changes commit in one undo step and
  update Reference properties and export instance records.
- Edit → Find (`Ctrl+F`) opens and focuses the Search pane. Pressing Enter or
  clicking a result selects the symbol/label and centers the canvas. Edit →
  Zoom to Selected Objects fits the view to the selection's geometry bounds and
  is disabled with an empty selection.

**Verified evidence:** covered in the 523-test total with annotation numbering,
no-op/undo/redo, selection-bounds/zoom, Find focus/action and headless app tests.

### UI-14 — Launcher and schematic editor integration

**Status: complete for the documented subset; remaining gaps are listed below.**

- Project `sym-lib-table` and project-directory `.kicad_sym` files load into a
  searchable symbol catalog; the chooser filters power symbols, selects units
  and body styles, embeds missing `lib_symbols`, allocates free references and
  places symbols and power symbols as undoable edits.
- Deterministic geometry-derived connectivity links pins, wires, junctions,
  labels, power symbols and sheet pins and adapts derived nets to the schematic
  netlist/ERC engine. Studio lists nets, highlights a selected net and shows
  ERC findings with markers and go-to-sheet links.
- Recursive child-sheet files load and save; active-sheet editing,
  hierarchy/canvas sheet switching, Back/Up/Forward history, breadcrumb path
  display, child creation, hierarchical-label placement and atomic sheet-pin
  synchronization are implemented.
- Properties add field visibility/font/angle/X/Y controls and label renaming (UI-31 later added per-field Show checkboxes and the E Symbol Properties dialog; UI-32 expanded the dialog to KiCad's tabbed fields/General/Attributes layout);
  the Symbol Fields Table edits Value/Footprint in bulk; Find and Replace does
  literal replace-all; right-click canvas context menus select the object
  under the pointer and offer transform/edit/highlight/delete/sheet actions;
  new actions are enabled in the toolbar/menu.
- The launcher writes a sibling `.bak` before overwriting a schematic, keeps a
  hidden `.autosave.kicad_sch` snapshot while dirty and clears it on save, and
  persists schematic display settings under the `.kicad_pro` `kaicad` key.
- **Still open:** pin selection, general object property dialogs,
  explicit class precedence/override editing and schematic-to-PCB class transfer, complete rule-area semantics,
  remaining graphic tool dialogs and text boxes/tables/images, full library
  manager/editor, remaining ERC providers, reused-sheet annotation tables,
  full import/export workflows,
  configurable grid/preferences and PCB integration.

**Verified evidence:** 535 workspace tests pass. New tests cover catalog
resolution and filtering, chooser/unit/power placement, field style edits,
active-sheet hierarchy navigation and save/reopen with pins and hierarchical
labels, field-table/replace atomic edits, connectivity-driven ERC/net rendering,
autosave/backup recovery and per-project display-setting round trips.

### UI-15 — KiCad schematic views, status/message panels and keybinds

**Status: complete for the documented subset; supersedes the earlier UI-9/UI-14
layout and shortcut descriptions for current behavior.**

- The schematic now uses one resizable stacked KiCad-style left dock in KiCad
  order: Net Navigator (caption; hidden by default), Schematic Hierarchy,
  Properties and automatic Selection Filter (shown while any left docked pane is
  visible). The schematic right Appearance/Properties dock was removed. The
  canvas retains the separate left and right tool palettes, and Workbench
  branding/right-dock extras are removed from the schematic shell.
- The Selection Filter uses KiCad's 11 checkboxes in KiCad order and KiCad
  tooltips: All items/Locked items, Symbols/Pins, Wires/Labels,
  Graphics/Images, Text/Other items, Rule Areas. All items excludes Locked
  items. Existing `SelectionFilter` API stays unchanged: Symbols, Wires and
  Labels map to components/wires/labels and Other items maps to junctions plus
  no-connects; Pins, Graphics, Images, Text, Locked items and Rule Areas stay in
  app-local view state because those selection models are not implemented.
- The top toolbar shows Current variant (Default, separator, Add New Design
  Variant notice), hides IPC/Scripting when no plugins exist, and shows an
  Override locks checkbox. The old Home button and right-side filename were
  removed. The schematic status bar now shows KiCad fields: zoom `Z`, cursor
  `X`/`Y`, `dx`/`dy`/`dist` relative to the Space-reset local origin, fixed grid
  `1.27 mm (50 mils)`, units suffix, notice, `Constraints` and `Schematic
  Editor`. A bottom message panel above it shows selected object details. The
  window title uses dirty `*`, file stem, active-sheet name, `[Unsaved]` and
  ` — Schematic Editor`.
- Linux/non-mac keybinds follow KiCad defaults for supported commands: Redo
  `Ctrl+Y` (`Ctrl+Shift+Z` unbound), Refresh `F5`, Zoom In/Out at Cursor
  `F1`/`F2`, Center on Cursor `F4`, Zoom to Fit `Home`, Zoom to All Objects
  `Ctrl+Home`, Find `Ctrl+F`, Find/Replace `Ctrl+Alt+F`, Find Next/Previous
  `F3`/`Shift+F3`, Search pane `Ctrl+G`, Hierarchy pane `Ctrl+H`, Switch Units
  `Ctrl+U`, Reset Local Coordinates `Space`, line mode `Shift+Space`,
  Highlight/Clear Net `` ` ``/`~`, fixed-grid notices `N`/`Shift+N`, Leave Sheet
  `Alt+Backspace`, Navigate Up `Alt+Up`, history `Alt+Left`/`Alt+Right`, sheet
  Previous/Next `PgUp`/`PgDn`, keyboard cursor arrows (`Ctrl+arrows` 10 grids,
  `Shift+arrows` pan 10 grids), editing `E`/`U`/`V`/`F`/`O`/`M`/`G`/`R`/`Shift+R`/
  `X`/`Y`/`Delete`/`Backspace`, tools `A`/`P`/`W`/`J`/`Q`/`L`/`Ctrl+L`/`H`/`S`,
  `Ctrl+Shift+C` Copy as Text, and `Help → List Hotkeys`.
- Keyboard M/G arms click-to-move; the next canvas click moves the selection by
  the snapped delta. Arrow keys draw a snapped keyboard cursor crosshair;
  pointer movement clears it. Sheet navigation and first/simplified autoplace
  APIs support the new actions.
- **Still open:** AUI drag/detach/close/panel ordering and saved sizes; variant
  add/remove; IPC plugin toolbar; selectable schematic grid pitches; full
  collision-aware field autoplace; modal U/V/F dialogs (E opens Symbol
  Properties in UI-31; U/V/F focus Properties); net-item tab navigation; Pins/
  Graphics/Images/Text/Locked/Rule Area selection/lock models; Copy as Text
  beyond simple tab text; configurable hotkeys/mouse preferences; net-class
  message details.

**Verified evidence:** 543 workspace tests pass. New GUI tests check the KiCad
left-dock labels/order, toolbar controls, hotkey window, Selection Filter
mapping, navigation/view/tool/edit keybinds, M/G click-to-move, status/message
fields, title format, keyboard-cursor modifiers and simplified autoplace.

### UI-16 — KiCad schematic grid presets and dock pane controls

**Status: complete for the documented subset; supersedes the UI-15 schematic
grid and dock-size/close notes for current behavior.**

- The schematic grid follows KiCad's `eeschema` default grid list: 100, 50, 25
  and 10 mils, with 50 mils (1.27 mm) as the initial grid. `N`/`Shift+N` cycle
  the list in KiCad order, redraw the canvas grid, update snapping for wires,
  junctions, labels, symbols, child sheets, autoplace and drag/move deltas, and
  show a `Grid: <value>` notice in the current units. The status bar shows
  KiCad's `grid <value>` field plus the `mm`/`mils` unit field. Grid pitch
  persists as `schematic_grid_mm` under the project `kaicad` settings.
- Each stacked left-dock pane heading has a close button (Net Navigator,
  Schematic Hierarchy, Properties). Dock width is resizable and persists as
  `schematic_dock_width`; visibility for Properties and Search now also persists
  with Hierarchy and Net Navigator. `Esc` clears net highlighting after tool
  and selection cancellation when nothing else is active.
- **Still open:** AUI drag/detach and panel ordering; custom/user grid pitches
  and grid overrides; variant add/remove; IPC plugin toolbar; full
  collision-aware field autoplace; modal U/V/F dialogs (E opens Symbol
  Properties since UI-31); net-item `Tab`/`Shift+Tab` navigation; Pins/Graphics/
  Images/Text/Locked/Rule Area selection/lock models; configurable hotkeys/mouse
  preferences; net-class message details.

**Verified evidence:** 545 workspace tests pass. New tests cover schematic grid
preset cycling and labels, document grid snapping and undo/dirty isolation,
`N`/`Shift+N` app behavior, KiCad `grid`/unit status fields, rendered dock
close buttons, project round trips for grid/dock width/pane visibility, and
`Esc` net-highlight clearing.

### UI-17 — KiCad-style Properties grid and Hierarchy tree

**Status: complete for the documented subset.**

- The left Properties pane now matches KiCad's layout: a caption (`No objects
  selected`, friendly object names such as `Symbol`, `Wire`, `Net Label`,
  `Global Label`, `Hierarchical Label`, `Junction` and `No-Connect Flag`, or
  `N objects selected`) above a two-column Property/Value grid with collapsible
  `Basic Properties`, `Fields` and `Custom Properties` categories and `+`
  buttons for new fields.
- Component core and custom field values edit inline and commit on Enter or
  focus loss as one undoable edit; field rows open a right-click menu with
  `Field Placement and Style...` and `Remove Field` for non-core fields, and
  visibility/size/angle/X/Y controls moved into that popup. Label `Text` edits
  inline; pending symbols and wires, junctions and no-connects show their
  details in the same grid. The old large headings and property action buttons
  were removed (shortcuts, menus and the canvas context menu still copy, cut
  and delete).
- The Schematic Hierarchy pane now draws KiCad-style tree rows with expand and
  collapse arrows, grey/blue circle icons, a bold active row, `name (page N)`
  labels in DFS page order, click-to-open sheet switching and magenta rows for
  sheets on the highlighted net. Right-clicking a row offers `Add Child Sheet`,
  `Sync Sheet Pins`, `Expand All` and `Collapse All`; active-sheet ancestors
  auto-expand. Helper text, detail lines, path line and bottom buttons were
  removed.
- **Still open:** KiCad tree actions for page number, new top-level sheet and
  drag reorder; persisted tree collapse state; used-once and reused sheet
  instances; symbol Attributes checkboxes, Pin Map and full field dialogs.
  Child-sheet rename, delete and sibling move up/down landed in UI-22.

**Verified evidence:** 547 workspace tests pass. New GUI tests cover the
Properties captions, categories and rows for symbol, wire, label, junction,
no-connect and multi-selection, the field style popup, and the Hierarchy page
labels, removed legacy text and active-ancestor expansion.

### UI-18 — Schematic top-bar actions

**Status: complete for the documented subset.**

- File → Revert reloads the saved schematic after the dirty-document prompt;
  File → Export → Netlist writes the KiCad S-expression netlist from derived
  connectivity to a chosen `.net` file; Tools → Generate Bill of Materials
  writes a CSV with a `Do Not Populate` column and skips components excluded
  from the BOM; Schematic Setup opens the shared display-controls window.
- Edit attribute commands toggle Exclude from Simulation, Exclude from Bill of
  Materials, Exclude from Board, Exclude from Position Files and Do Not Populate
  for selected components as one undoable edit. Flags persist as preserved
  S-expression nodes. Tools → Increment Annotations From asks for a start
  reference, step and current/all-sheet scope. Interactive Delete removes clicked
  objects until Escape or another tool is selected.
- View/Inspect add Show Hidden Pins and persisted Show ERC Errors/Warnings/
  Exclusions toggles, Previous/Next Marker navigation, marker Exclude Marker
  (made persistent in UI-21), and a Bus Syntax Help window. Preferences edits
  grid, units, hidden-field/pin, net-highlight, override-lock and ERC marker
  display options.
  Help links open the KiCad documentation/support pages.
- Unsupported import/export formats, compare, board transfer, variants, plugins,
  library managers, plot/print, simulation and remaining bus/graphics tools stay
  visible and disabled. Empty child sheet files no longer copy root components during
  hierarchy export.

**Verified evidence:** 553 workspace tests pass. Four new headless GUI tests
cover the menu-backed file/edit/attributes/exports, annotation and interactive
delete, ERC marker navigation/exclusions and Help links, preferences/Schematic
Setup/hidden pins, plus component attribute and annotation undo tests.

### UI-19 — Schematic library management

**Status: complete for the documented subset.**

- Preferences → Manage Symbol Libraries opens a project `sym-lib-table` editor
  with Enabled, Nickname, Library Path, Type, Options, Description and Status
  columns, Add Library, Move Up, Move Down, Remove Library, OK and Cancel.
  Nicknames must be non-empty and unique and library paths must be non-empty;
  validation errors stay in the window without writing. OK rewrites the
  project/schematic base `sym-lib-table` through `LibraryTable::save`, updates
  the loaded bundle table/path and Project Files tree, refreshes the symbol
  catalog and shows the `${KIPRJMOD}` path substitution. Global and system
  libraries are out of scope and are not edited.
- Tools → Update Symbols from Library updates all or selected placed symbols
  from the catalog, with optional Value and Footprint field updates. Missing
  links are reported without changing the document. Updates replace the
  embedded `lib_symbols` entry, including its preserved source node, and commit
  as one undoable edit; a no-op adds no history.
- Inspect → Compare Symbol with Library opens a headless-testable report window
  that compares component fields and the embedded symbol with the catalog
  definition: properties, pins, graphics, power flag, pin-name/number
  visibility and offset. Missing, disabled and removed library items use the
  KiCad messages; identical symbols report `No relevant differences detected.`
  The window can update the selected symbol from the library.
- Tools → Bulk Edit Symbol Library Links groups components by library link,
  lets each group's new link be edited, validates every changed link against
  the catalog and then applies link changes plus embedded catalog definitions
  in one undoable edit without partial changes.
- Rescue Symbols and Remap Legacy Library Symbols were visible and disabled at
  this slice; UI-43 implements both.
- Default library follow-up: KiCad's installed default `sym-lib-table` is
  discovered automatically from standard Linux prefixes and KiCad path
  environment variables (`KICAD10_TEMPLATE_DIR`, `KICAD_TEMPLATE_DIR`,
  `KICAD_LIBRARY_DATA`, `APPDIR`), with `${KICAD10_SYMBOL_DIR}` resolved to the
  sibling `symbols` directory and missing files skipped. A sibling `symbols`
  scan is the fallback when the template table is absent. Default libraries are
  merged as read-only defaults; project libraries shadow same-named defaults.
  A lightweight scanner collects symbol names, power flags and unit counts for
  the chooser, the app caches that index across catalog refreshes, and full
  symbol definitions parse only when placed, compared or updated. Editing
  global/system tables and user/third-party global libraries stay out of scope.

**Verified evidence:** covered in the 562-test total by catalog availability,
compare, stock table resolution, metadata scanner and lazy default-library
index tests plus headless GUI tests for the manager window, validation, row
movement, save/round trip, catalog refresh, Project Files tree refresh and
placing/comparing/updating a symbol from a default library without a project
`sym-lib-table`.

### UI-20 — Schematic annotation dialog

**Status: complete for the documented subset.**

- Tools → Annotate Schematic opens a KiCad-like Annotate Schematic window with
  Scope (Entire schematic, Current sheet only, Selection), Order, Options (Keep
  existing annotations, Reset existing annotations, disabled Regroup symbol
  units), Numbering (Use first free number after with a start value, First free
  after sheet number X 100, First free after sheet number X 1000), an annotation
  message area and Clear Annotation, Annotate and Close buttons.
- `AnnotationOptions`, scope/order/mode/numbering types and
  `annotate_with_options`/`clear_annotation` implement deterministic KiCad-style
  behavior: prefix (case-insensitive), DFS sheet page, X or Y position, other
  coordinate and UUID sort; incremental numbering starting after the start
  value; sheet page × 100/1000 numbering; keep mode preserves the first unique
  annotated reference and renumbers unannotated and later duplicate references;
  reset renumbers the whole scope while keeping out-of-scope references
  reserved. Clear Annotation resets references in scope to `<prefix>?`. Each
  edit is one undoable step and a no-op adds no history. Legacy `annotate()` is
  unchanged.
- Dialog options persist under the project `kaicad` settings key alongside
  display settings. Reused-sheet instances and unit regrouping were later
  modeled; back annotation remains unimplemented. Annotate Automatically
  remains unsupported.

**Verified evidence:** covered in the 558-test total by a document test for
sort order, reset, keep, sheet numbering, scope reservation, clear and undo,
plus a headless GUI test for the dialog labels, apply, clear, persisted options
and reload.

### UI-21 — Schematic ERC, connectivity and interchange parity

**Status: complete for the documented subset.**

- `schematic::run_connectivity_erc` now builds a physical connectivity graph
  from wires, pins, labels, child-sheet pins, junctions and no-connect markers
  and evaluates KiCad-keyed rules (30 after UI-27) with KiCad default severities and messages,
  including the 12×12 pin conflict matrix and signal/power driver rules.
  `CONNECTIVITY_ERC_RULES` lists every rule and default severity;
  `apply_erc_severity_overrides` ignores or rewrites findings deterministically.
- Schematic Setup and Preferences list ERC rule severities (Default, Warning,
  Error or Ignore); overrides persist under `kaicad.erc_severities`, and marker
  exclusions persist under `kaicad.erc_exclusions`. Exclude Marker saves the
  project settings immediately.
- Label Properties offers 0/90/180/270 degree orientation as one undoable edit
  that saves and reopens with the schematic.
- Symbol parsing handles `extends` inheritance, alternate pins, `power_global`,
  `PowerOut`, hide syntax and stock symbol library scanning; File → Export →
  Netlist writes the KiCad E-format netlist through `export_kicad_netlist`.
- **Still open:** KiCad embedded-symbol/library mismatch and simulation-model
  ERC providers, complete rule-area semantics, remaining bus net-name priority edge cases,
  excluded-marker comments, reused-sheet instances and a user-editable pin
  conflict matrix.

**Verified evidence:** covered by the workspace test suite; new tests cover
physical connectivity ERC rules/drivers/pin conflicts, no-connect and naming /
grid / ground rules, severity ignore/rewrite overrides, GUI persistence of
severities and exclusions, label orientation undo/save/reopen, symbol
inheritance and stock-library parsing, and KiCad E-format netlist export.

### UI-22 — Hierarchy sheet management

**Status: complete for the documented subset.**

- Hierarchy row context menus offer Rename Sheet..., Move Up, Move Down and
  Delete Sheet for child rows. Rename opens a sheet-name dialog and rejects
  empty, control-character, oversized and duplicate sibling names. Delete asks
  for confirmation, removes the child sheet and all descendants with their
  components, falls back to a surviving parent or root sheet when needed and
  keeps child files on disk. Move Up/Down clamp at the sibling ends and
  normalize both the parent child list and saved sheet order.
- `rename_sheet`, `delete_sheet` and `move_sheet` are atomic undoable document
  edits. Renamed sheet names and sibling order round-trip through hierarchy
  save/reopen.
- **Still open:** sheet page-number editing, new top-level sheets, drag reorder,
  page-number fields and reused sheet instances (name, file, position and size
  editing landed in UI-23).

**Verified evidence:** document tests cover rename validation, delete of nested
subtrees with active-sheet fallback, sibling reorder clamping, undo/redo and
save/reopen name/order round-trip; a headless GUI test covers the Rename Sheet
and Delete Sheet dialog labels, confirmation state, notices and hierarchy moves.

### UI-23 — Sheet properties and targeted sheet creation

**Status: complete for the documented subset.**

- Hierarchy child rows add Sheet Properties..., which opens a Sheet Properties
  dialog with name, file, position X/Y and size W/H. `update_sheet_properties`
  validates names and relative unique file names, snaps position to the active
  grid, is one undoable edit and round-trips through save/reopen.
- `create_sheet_under` creates a child under an explicit parent sheet. Add Child
  Sheet in the Hierarchy pane now uses the clicked row as its parent instead of
  always using the active sheet.
- **Still open:** sheet page-number fields and leading-slash paths, file rename
  of external files on disk page/title-block settings and reused-sheet
  annotation/page tables (reused child files load as distinct instances since
  UI-24).

**Verified evidence:** a document test covers property validation, undo/redo,
reopen and explicit-parent creation; the headless hierarchy GUI test covers the
Sheet Properties dialog labels, apply/error handling and targeted Add Child.

### UI-24 — Buses, sheet graphics and reused sheet instances

**Status: complete for the documented subset.**

- `core::sheet::Sheet` adds `buses`, `bus_entries` and `graphics` with serde
  defaults. `Bus`, `BusEntry` and `SheetGraphic::{Polyline, Rectangle, Circle,
  Arc, Text}` preserve source stroke/fill/effects and UUIDs.
- Parser reads/writes `(bus ...)`, `(bus_entry ...)` and sheet `polyline`,
  `rectangle`, `circle`, `arc` and `text`; text boxes, tables, images and
  instance paths stay opaque-preserved. Saved files contain valid KiCad syntax
  accepted by the installed `kicad-cli` netlist export.
- Document APIs add continuous undoable bus chains (`begin_bus`/`bus_click`/
  `finish_bus`), `place_bus_entry`, `place_sheet_text`, `place_sheet_polyline`,
  `place_sheet_rectangle`, `place_sheet_circle` and `place_sheet_arc`. Studio
  renders buses, bus entries and all five graphics, and wires the `B` Bus tool
  and `T` Text tool with Properties input.
- Reused sheet files load once per referenced file into distinct `Sheet`
  entries. Repeated instances clone components, wires, buses, entries,
  graphics, labels, junctions, no-connects and nested sheet ids with
  deterministic UUIDv5 ids; true ancestor-path cycles are skipped with a
  warning. Bundle and hierarchy save write each shared child file once and
  `sheet_file_count` counts distinct files.
- **Still open at UI-24:** bus unfolding and member/net connectivity, bus labels in
  connectivity/ERC, rectangle/circle/arc/line GUI tools,
  bus/graphic selection, editing and deletion, text-box/table/image objects and
  KiCad per-instance symbol reference/page tables. UI-25 later closed the
  interactive tools, selection/editing and bus-label ERC items; UI-26 later
  closed bus aliases, unfolding and bus-net synthesis. Text-box/table/image
  objects and per-instance reference/page tables landed later.

**Verified evidence:** parser tests cover bus/entry/graphics parse-write-reopen
and repeated-sheet load/save; GUI document and headless paint tests cover bus
chains, graphic placement, undo/redo, round-trip and rendering without a window.

### UI-25 — Interactive bus/graphic tools, editing and bus-aware ERC

**Status: complete for the documented subset.**

- `SchematicTool` adds `Line`, `Rectangle`, `Circle`, `Arc` and `BusEntry`;
  `SchematicSelection` adds `Bus`, `BusEntry` and `SheetGraphic`. Buses and
  entries follow the `wires` selection filter; app-local graphics/text flags
  gate non-electrical sheet graphics and text notes without changing the
  public `SelectionFilter` API.
- Undoable document APIs add shape tool clicks/finish, bus/entry/graphic
  clipboard copy/paste, move, delete, selection bounds/hit tests and text/style
  editing (`set_selected_sheet_graphic_text`,
  `set_selected_sheet_graphic_style`). Studio wires `I` Draw Lines, `Z`
  Wire-to-Bus Entries, toolbar/menu rectangle, circle and arc tools with
  previews, selection rendering, Properties editing, context/delete support
  and message-panel fields.
- `schematic::parse_bus_members` expands vector buses (`DATA[0..7]`) and group
  buses (`CTRL{EN RST}`), unnamed groups and nested vector tokens. Bus labels
  are excluded from signal nets and dangling-label checks; conflicting bus
  labels on connected buses use `multiple_net_names`; wire labels connected
  through bus entries must match a bus member or report `net_not_bus_member`;
  bus-entry endpoints count for dangling-wire checks while entries remain
  graphical.
- **Still open:** text-box/table/image objects and full graphic style dialogs
  (bus aliases, unfolding and bus-net synthesis landed in UI-26; directive
  labels and rule areas landed in UI-27).

**Verified evidence:** document tests cover shape tools, selection, style/text
editing, clipboard, filters and round-trip; app headless tests cover keybinds,
menus, selection filter mapping, properties and canvas paint; schematic tests
cover bus expansion rules, bus-label exclusion, dangling endpoints, membership
and conflicting bus names.

### UI-26 — Bus aliases, unfolding and bus-net synthesis

**Status: complete for the documented subset.**

- `core::sheet::BusAlias` and `Sheet.bus_aliases` store top-level
  `(bus_alias "USB" (members "DP" "DM"))` definitions with serde defaults;
  parser read/write preserves unknown alias children and copies child-sheet
  aliases into loaded instances.
- Alias expansion inside bus groups (`{USB}`, `USB1{USB}`), nested bus
  expressions, quoted names and markup precedence (`MEM{D_{[1..2]} ~{LATCH}}`)
  resolves deterministic member lists with non-negative bounds, cycle
  rejection and a 1024-member cap. First definition in sheet order wins and
  disjoint definitions report `bus_definition_conflict`.
- Bus ERC adds `bus_definition_conflict`, `bus_to_bus_conflict` and
  `bus_to_net_conflict` (29 total rules); `net_not_bus_member` is alias-aware,
  reports at bus entries, suppresses global/power labels and warns for
  unlabeled buses.
- Bus-net synthesis shares global/power bus-label members across sheets and
  scopes local/hierarchical bus labels per sheet; matching non-bus wire labels
  on wires touching bus entries attach to member nodes, and only members with
  attached wires, labels or pins emit nets.
- GUI document APIs add `active_bus_aliases`, `set_active_bus_aliases`,
  `bus_members_for_bus` and `unfold_bus_member`. Unfold creates a bus entry at
  the nearest point on the connected bus group, a straight or L-shaped wire and
  a local label in one undo step, selects the label and arms Wire at the target
  to continue wiring. Studio wires `C` and the bus context menu to a member
  chooser and next canvas click; Preferences → Schematic Setup has a Bus Alias
  Definitions editor; Bus Syntax Help and Help → List Hotkeys document aliases
  and unfolding.
- **Still open:** KiCad net-name priority edge cases and full bus syntax edge
  cases beyond the modeled subset (directive labels, rule areas and class
  resolution landed in UI-27).

**Verified evidence:** parser tests cover alias round-trip with preserved
children and root/child/reused-sheet loading; schematic tests cover markup,
aliases, cycles, nesting, alias validation/conflicts, 29-rule ERC and
cross-sheet bus-net synthesis; GUI document tests cover alias validation/history
and unfold geometry/continuation/undo; app headless tests cover the `C` hotkey,
member chooser, canvas-click placement, alias editor, Bus Syntax Help and
Preferences labels. Total workspace tests: 618 (historical).

### UI-27 — Directive labels, rule areas and class resolution

**Status: complete for the documented subset.**

- `core::sheet::{DirectiveLabel, DirectiveField, RuleArea}` and
  `Sheet.directive_labels`/`rule_areas` store class directive fields,
  polygon points, stroke/fill and preserved exclude-from-simulation/BOM/board/
  DNP and unknown nodes.
- Parser support reads/writes `directive_label`, legacy `netclass_flag` and
  `rule_area` (polyline and rectangle) with preserved effects and unknown
  children; `ProjectFile::netclass_names()` reads unique trimmed project net
  class names from `net_settings.classes`.
- `schematic::derive_class_assignments` applies directives on rule-area borders
  to covered nets/wires/pins and components, anchors off-border directives to
  the net at their point, reads `Component Class`/`ComponentClass` symbol
  properties and returns deterministic sorted class names keyed by net or
  component UUID.
- Connectivity ERC adds `undefined_netclass` (30 rules) and dangling
  directive-label detection. `run_connectivity_erc_with_netclasses` takes
  project class names; `run_connectivity_erc` uses an empty table, and the GUI
  passes the loaded project's class names.
- GUI document APIs and Studio wiring add Directive Label and Rule Area tools,
  placement, selection, move, clipboard, delete, net/component-class field
  editing, rule-area attribute editing, directive-label visibility and
  rule-area selection filter flags, canvas drawing and menu actions.
- **Still open:** class-driven colors/DRC, rule-area circle/arc shapes,
  rule-area semantic effects on BOM/board/simulation beyond stored flags, and
  extra directive field properties. UI-41 added net-class precedence editing
  and schematic-to-PCB net-class membership transfer.

**Verified evidence:** parser tests cover directive/legacy/rule-area round-trip
and sorted project netclass names; schematic tests cover class derivation,
border/anchor geometry, 30-rule ERC and dangling directives; GUI document tests
cover placement/editing/clipboard/visibility; app headless tests cover menu,
filter, properties, render, ERC with project netclass names. Total workspace
tests: 636 (historical at UI-27).

### UI-28 — Connectivity-safe drag, wire endpoint editing and junction normalization

**Status: complete for the documented subset.**

- `SchematicDocument::drag_selected` moves selected objects and attached
  unselected wire points plus markers, labels, junctions and bus entries at
  selected pin/wire points in one undo step; `move_selected` keeps wires in
  place. Studio pointer drag and `G` use connected drag and `M` uses plain move.
- `SchematicDocument::set_selected_wire_endpoints` edits selected wire first
  and last points atomically, keeps middle points, rejects non-finite or
  degenerate results, and Studio `Properties` edits start/end X/Y.
- Automatic junctions have deterministic point-based ids with legacy count-
  based id recognition. Normalization adds or removes automatic junctions after
  wire capture, endpoint edits, wire/connected moves, wire/no-connect deletion
  and no-connect placement/removal while preserving manual junctions and
  user-deleted junction positions.
- **Still open:** drag-net collision handling, bus/shape connectivity and
  hierarchy junction maintenance (whole wire segment dragging landed in UI-30;
  attached-wire preview landed in UI-39; T-interior reshaping landed in UI-40).

**Verified evidence:** schematic document tests cover component-pin connected
  drag with wire/label attachment, shared-endpoint wire drag, automatic
  junction add/remove/delete protection and endpoint-edit errors/undo; app
  headless tests cover `M`/`G` flags, connected drag notice, Properties panel
  rendering and endpoint editing. Total workspace tests: 645 (historical at UI-28).

### UI-29 — Wire vertex drag, wire splitting and 45-degree dogleg

**Status: complete for the documented subset.**

- `SchematicDocument::move_selected_wire_vertex` moves one selected-wire
  vertex atomically and moves attached other wire endpoints, labels, directive
  labels, manual junctions, no-connects and bus entries at that point.
  Automatic junctions normalize after the move. Studio pointer drag on a
  selected wire vertex previews the moved vertex with grid snap (Shift
  bypasses) and commits on release in one undoable edit; attached objects
  update on commit.
- `SchematicDocument::split_selected_wire` splits the selected wire into two
  same-style wires at a projected point with deterministic IDs; the wire
  context menu offers Split Wire Here.
- `SchematicDocument::dogleg_selected_wire` inserts one 45-degree plus
  orthogonal elbow in the selected segment nearest the cursor; the wire
  context menu offers 45° Dogleg Here.
- **Still open:** drag-net collision handling, bus/shape connectivity and
  hierarchy junction maintenance (whole wire segment dragging landed in UI-30;
  attached-wire and label live preview landed in UI-39; T-interior reshaping and
  multi-bend dogleg routing landed in UI-40).

**Verified evidence:** schematic tests cover attached wire/marker/junction
  vertex moves, split style preservation/deterministic IDs/no-ops, dogleg
  angles/no-ops/undo; app headless tests cover pointer vertex drag
  preview/commit/undo and split/dogleg action notices. Total workspace tests:
  662 (historical at UI-29).

### UI-30 — Whole wire segment drag with junction maintenance

**Status: complete for the documented subset.**

- `SchematicDocument::move_selected_wire_segment` moves both endpoints of one
  selected-wire segment by a delta in one undo step. The segment translates as
  one piece, neighboring segments stay attached, and attached other wire
  endpoints, labels, directive labels, manual junctions, no-connects and bus
  entries at both old endpoints move by the same delta. Automatic junctions
  normalize after the move. Invalid points, zero-length results and out-of-range
  segments fail atomically; zero deltas add no history.
- Studio pointer drag on a selected wire segment away from a vertex previews
  the moved segment endpoints with 1.27 mm grid snap (Shift bypasses) and
  commits on release with one undoable edit and junction maintenance.
- **Still open:** drag-net collision handling, bus/shape connectivity and
  hierarchy junction maintenance (attached-wire and label live preview landed
  in UI-39; T-interior reshaping and multi-bend dogleg routing landed in UI-40).

**Verified evidence:** schematic tests cover segment endpoint/attachment/junction
moves, zero-delta/error/no-op handling and undo; app headless tests cover
pointer segment drag preview/commit/undo with an attached label. Total workspace
tests: 674.

### UI-31 — Per-field Show checkboxes and Symbol Properties dialog

**Status: complete for the documented subset.**

- `SchematicDocument::apply_selected_component_field_dialog` applies field
  value and visibility edits atomically in one undo step, validates Reference
  edits, creates a placement for explicit visibility changes, rejects missing
  fields without changes and treats no-op edits as no history.
- The Properties dock shows a Show checkbox on every Reference, Value,
  Footprint and custom field row; changing it updates and redraws the field.
  Pressing `E` or choosing Properties... in the symbol canvas context menu opens
  a Symbol Properties window with Name, Value and Show columns, OK/Cancel,
  Enter-to-apply and inline validation errors; edits commit in one undo step and
  selection changes close the dialog.
- Visible custom fields render with the field color; hidden Reference, Value,
  Footprint and custom fields stay hidden unless View → Show Hidden Fields is
  enabled, then render with the hidden-field color.
- **Still open after UI-31 (dialog add/remove, H/V alignment and general/attribute
  controls landed in UI-32):** Show Name/Italic/Bold style flags, renaming
  existing custom fields, modal U/V/F dialogs and a full field autoplace
  dialog; direct field dragging landed in UI-39.

**Verified evidence:** schematic tests cover atomic value/visibility edits,
Reference validation, missing-field rejection, no-op handling and undo; app
headless tests cover dialog rendering/labels, apply/undo, hiding and showing
Reference/Value/custom fields, hidden-field rendering and Show Hidden Fields.
Total workspace tests: 676.

### UI-32 — KiCad-style Symbol Properties dialog

**Status: complete for the documented subset.**

- `SchematicDocument::apply_selected_component_properties_dialog` applies field
  order, values, Show visibility and H/V alignment, custom-field add/remove,
  unit/body style, angle, mirror, pin-number/name visibility and five attributes
  atomically in one undo step; it validates unique field names and Reference,
  rejects mandatory-field removal without changes and treats no-op edits as no
  history.
- `E` and the symbol context Properties... action open a resizable KiCad-style
  Symbol Properties window with General, Pin Functions and Embedded Files
  tabs, the Name/Value/Show/Show Name/H Align/V Align/Italic/Bold fields grid,
  add/up/down/delete custom rows, Unit/Body style/Angle/Mirror and pin-visibility
  controls, five exclusion attributes, Pin Functions table, read-only Library
  link, action buttons and Cancel/OK; errors show inline and selection changes
  close the dialog.
- **Still open:** full field autoplace remains open. Modal U/V/F field dialogs landed in UI-41.
  Show Name/Italic/Bold flags, custom-field renaming, Embedded Files
  management, the Symbol Editor and direct field dragging landed in
  UI-35/UI-39; editable Pin Functions rows and the Simulation Model dialog
  landed in UI-40.

**Verified evidence:** schematic tests cover dialog field add/reorder/remove,
H/V alignment, unit/body style, validation, no-op handling and undo; app
headless tests cover tab/page rendering, labels, controls, apply and undo.
Total workspace tests: 681.

### UI-33 — Footprint chooser and schematic color themes

**Status: complete for the documented subset.**

- `FootprintCatalog` resolves project `fp-lib-table`, the user global KiCad
  table and installed stock footprint tables, follows `type "Table"` includes
  with a depth limit, expands `${KIPRJMOD}`/environment variables, lets project
  libraries shadow user/stock entries and lists disabled/missing tables as
  warnings without failing. Footprint names come from `.kicad_mod` directory
  entries; description, tags, pin count and pad preview geometry are read
  lazily.
- The Symbol Properties General-tab Footprint value cell shows a KiCad
  `small_library`-style book button while the Footprint row is selected. It
  opens a modal Footprint Chooser with search (case-insensitive substring terms
  and `*`/`?` wildcards), library list, virtualized footprint list, metadata
  and pad preview, "Filter by pin count (N)" using KiCad's unique numbered
  copper-pad count, "Apply footprint filters (patterns)" from the symbol's
  `ki_fp_filters`, double-click/Enter/OK accept and Cancel/Escape/close.
- Choosing a footprint writes only the Footprint field of the still-open Symbol
  Properties dialog; OK commits all dialog edits atomically in one undo step
  and Cancel discards the choice.
- `theme::SchematicColors` keys the 37 KiCad schematic color slots, with
  built-in KiCad Default and KiCad Classic palettes (legacy KiBitmap colors).
  Preferences/Schematic Setup has a live Color theme section listing built-ins,
  discovered installed KiCad theme JSON (read-only, CSS `rgb()`/`rgba()` parsed)
  and editable KaiCad theme files saved under `~/.config/kaicad/colors` (or
  XDG config); New Theme... copies the current palette into a named user theme,
  editable palette color pickers auto-save, and the selected theme id persists
  as `kaicad.schematic_theme` in `.kicad_pro`. Schematic canvas painting uses
  the active palette for background, grid, worksheet, wires, buses, symbols,
  pins, fields, labels, sheets, note/rule-area fills, ERC markers and
  directive labels.
- **Still open:** a standalone Assign Footprints/CvPcb-style batch tool with
  auto-association/equ files, footprint library management/editor, forward
  annotation to PCB, theme editing of non-schematic (PCB/3D) colors, theme
  import/export UI, color-picker presets and per-item color overrides.

**Verified evidence:** footprint catalog tests cover table resolution,
shadowing/includes/disabled entries, environment expansion, metadata/pin-count
scanning (gated pins and `A1_B12`), previews, filters and wildcards; theme
tests cover CSS parsing, classic/default palettes, KiCad JSON loading with
fallbacks, malformed theme rejection and saving/collision handling; app
headless tests cover the book button click opening the chooser, chooser
rendering/filtering/applying into the dialog and undo, live theme rendering,
new-theme creation/error handling and project theme persistence.
Total workspace tests: 702.

### M2 — Real library symbol graphics, pin geometry and component transforms

**Partial groundwork implemented in UI-6/UI-7/UI-8/UI-10/UI-11:** parsed
rectangle/polyline/circle/arc graphics, symbol text, pin lines/names/numbers,
pin decorations, nested unit/body-style context, Reference/Value field
placement/font/justify, sheet-pin rendering (UI-14 made pins editable and
synchronized), zoom-scaled text and body/pin-aware hit testing with placeholder
fallback. Component move, pointer drag-to-move, rotate, mirror, deletion and
Reference editing are implemented, UI-9 adds an automatic Selection Filter panel
for object-type filtering, UI-10 adds live grid-snapped drag with one undoable
commit, and UI-11 adds Shift/Ctrl additive selection, rectangle multi-select,
clipboard cut/copy/paste/duplicate and general/custom field editing. UI-14 adds
project-library symbol/power placement. Pin selection, general object
property dialogs, Bezier graphics and exact KiCad pin-decoration geometry remain
open or source-preserved/approximate.

- Parse/port the embedded `lib_symbols` definitions needed by rendering,
  including units/body styles, symbol transforms and the supported pin
  attributes/context, while retaining unsupported source constructs.
- Resolve each placed component to its library definition and render the actual
  body and pins instead of a fixed placeholder rectangle.
- Support placed rotation/mirroring and text placement deliberately; IDs and
  instance/library identity must remain stable across edits. Move retained
  property text positions with component deltas so Reference/Value/Footprint do
  not remain behind in KiCad after moving a component.
- Expose resolved pins and precise hit-testing only from parsed pin geometry.
  Render unresolved symbols as an explicitly marked placeholder and report the
  resolution limitation instead of inventing pins.
- Add orientation, repeat-unit, fill, pin-name/number visibility and mixed
  fixture tests. Renderer snapshots are evidence of drawing behavior, not proof
  of net connectivity.

**Gate:** supported imported and newly inserted components display the same
library definition and pin geometry that will be used by later connectivity.

### M3 — Placement, drawing and annotation basics

**Partial status:** UI-12 landed pin/wire-endpoint/junction snapping,
automatic T junctions and free/90/45 line modes; UI-13 landed prefix-based
annotation that preserves unique references and resolves duplicates; UI-14
landed project-library symbol/power chooser placement with units/body styles.
Symbol editor, user global library editing and naming edge cases remain.

- Add a symbol chooser backed by an explicit `.kicad_sym` file or a project
  library table. Stock KiCad default libraries are included read-only; editing
  global/system tables is separate work.
- Add undoable placement, deletion, move and rotation of components. Label a
  simple move as a move until wire-preserving drag semantics are implemented.
- Add orthogonal/multi-segment wires, wire endpoints, junctions, supported
  labels and power objects with clear snapping candidates.
- Add annotation that uses real numbering, preserves intentional annotations
  and handles duplicate references without renumbering unrelated components.
- Test a small circuit created from scratch as well as edited imported circuits
  and atomic undo/redo for compound placement operations.

**Gate:** a small flat circuit can be drawn and annotated entirely in Studio;
creating a junction from coincident geometry is not, by itself, evidence of a
correct netlist.

### M4 — Geometry-derived connectivity and integrated ERC

**Status: partial; UI-14 delivered the core slice, UI-21 expanded ERC, and
UI-28/UI-29/UI-30 added connected drag, wire endpoint editing, wire vertex drag,
split, 45-degree dogleg and whole wire segment drag with junction maintenance,
and UI-31 added per-field Show checkboxes and the E Symbol Properties dialog,
expanded to KiCad's tabbed layout in UI-32.**
Deterministic connection points and net identity cover component pins, wires,
junctions, labels, power symbols and sheet pins, with a netlist adapter, Net
Navigator highlight, ERC window/markers/navigation and 30 KiCad-keyed rules
including the 12×12 pin conflict matrix, driver rules, alias-aware bus-label
member and bus conflict checks, bus-net synthesis, directive/rule-area class
resolution with `undefined_netclass`, severity configuration and persistent
exclusions. Remaining KiCad ERC providers, full net-name priority edge cases,
complete rule-area semantic checks remain open; UI-41 made the pin conflict
matrix user-editable.
Child-sheet files and active-sheet editing landed in UI-14; reused-sheet
instances landed in UI-24 and per-path reference/page tables later; full sheet
management remains open.

- Reuse the `schematic` engine for netlist, graph and rule evaluation; define a
  deliberate adapter between parsed canvas geometry and that API.
- Use pin endpoints, wire crossings/endpoints, junction intent, labels,
  no-connects and power pins as connectivity evidence. Test crossings with and
  without junctions, pin-on-wire cases, label aliasing and multi-sheet source
  identity deterministically.
- Derive deterministic net identity from semantic anchors rather than pointer
  values, hash-map iteration or repeated regeneration order.
- Run the existing ERC checks and add pin-conflict/connectivity rules against
  derived connectivity. Display violations with navigable object locations.
- Integrate hierarchical sheet pins and root-qualified net names only when the
  corresponding child/root ownership and preservation tests exist.

**Gate:** an intentionally incomplete/invalid fixture and a connected fixture
produce correct, stable netlists and relevant ERC findings from Studio geometry.
This gate precedes reliable schematic-to-board synchronization.

### PCB-1 — Standalone board editing foundation

**Status: complete on 2026-12-23 for the standalone manual-editing gates.**
The Studio PCB workspace is active again behind `StudioMode::Board`; it opens
blank, demo, project-tree and command-line boards. This is manual board
editing without a ratsnest; forward annotation from the schematic landed later
as a separate, reference-matched update.

Landed: stable footprint UUIDs (KiCad source UUIDs preserved, deterministic
UUIDv5 ids for old JSON), validated board-local nets and pad-net assignment,
explicit `.kicad_mod` placement with preview/commit/cancel, unique reference
allocation, one shared KiCad-axis placed-pad transform used by DRC, routing,
rendering and editor snapping/hit testing, DRC preflight and undo for each edit.
Board rotation maps `(x, y)` to `(x cos + y sin, y cos - x sin)`; pad angles
are absolute; flipping mirrors local `y` and maps angles to `180 - angle`.
The Studio board inspector keeps named-net creation and selection visible,
assigns nets to each pad of a selected footprint, and loads an explicit
`.kicad_mod` path into a canvas preview with rotate, flip, click-commit and
Escape-cancel controls. Launcher, project-tree and dirty prompts now handle
board documents; board export rewrites the semantic reference inside preserved
footprint metadata so renamed placeholder references survive reopen.

- Add stable footprint UUID identity and migrate board selection away from
  vector indices. Preserve KiCad footprint UUIDs and provide deterministic IDs
  for old KaiCad JSON without them.
- Create validated board-local named nets, expose declared-plus-used nets to
  routing, display net names and assign an existing net or unassigned state to
  a pad through the inspector.
- Load one explicitly supplied `.kicad_mod` with the existing parser and place
  instances with unique references, a preview/click commit and Escape cancel.
  Do not add global library discovery or a native picker in this slice.
- Share one authoritative placed-pad transform between PCB geometry, rendering
  and route snapping, including rotated and back-side footprints. Reuse the
  existing bounded board history and DRC preflight for every edit.
- Preserve untouched footprint source nodes, pad shapes and models on save;
  reject duplicate references/nets, invalid pads/nets, missing files and
  outside-board placement without changing the design or history.

**Gate passed:** the headless `pcb1_blank_board_gate_places_files_assigns_nets_routes_and_round_trips`
test creates a blank 100×80 board, places two explicit-file footprints,
assigns GND and VCC pad nets, routes a clean GND connection, and checks
independent undo/redo for placement, pad-net assignment and routing. Save and
reopen preserve footprint UUIDs, references R1/R2, net names and pad nets,
routed geometry and modeled footprint `fp_line` graphics; a headless Studio UI test also
exercises file placement, Escape cancel and board-shell rendering. This gate
does not require a schematic netlist or a native window.

### M5 — Integrated project and forward annotation

- Add a project document that composes the root schematic, child sheets, board,
  project settings and library tables through the existing `ProjectBundle`
  support; do not flatten children into a root-only drawing.
- Extend the launcher with explicit new/open-project actions while retaining
  standalone document workflows. Dirty-document prompts must protect every
  owned document on project switch, close and exit.
- Traverse project-local symbol/footprint library tables first. Missing or
  conflicting library resolution must be visible and must not drop source data.
- Transfer supported component/reference/footprint/net assignments from the
  derived netlist to the board. Build on PCB-1's stable footprint identity;
  reconcile by explicit identity, not display-name array positions. Report
  unmatched or unsupported items rather than guessing.
  (Bounded step landed: Tools → Update PCB from Schematic... (`F8`) creates,
  updates and matches footprints by reference designator, transfers nets and
  pad nets, and reports missing/unlinked items; stable UUID links, explicit
  identity reconciliation and back annotation remain open.)
- Add footprint placement from a chooser, cancellation and undo/redo; add
  pad-pin mapping, unplaced/missing-net reporting, a basic ratsnest and basic
  schematic/PCB cross-probing.
  (Bounded step landed: `pcb::build_ratsnest` clusters same-net copper and
  Studio draws the lines on the 2D board with an unconnected count and a
  persisted Show ratsnest toggle; cross-probing and connection-line controls
  remain open.)

**Gate:** a small circuit can be captured, ERC-checked, transferred to a board,
assigned footprints, partially routed and saved/reopened as a KiCad project
without replacing the remaining schematic or board source with an empty model.

### PCB-2 — Core object and route editing

**Status: complete on 2026-12-24 for the standalone manual-editing gates.**
This remains manual board editing; schematic nets reach the board through
forward annotation, and the ratsnest reports unconnected connections, while
back annotation and cross-probing remain open.

Landed: semantic footprint `value` parsing/rewriting and numeric inspector
controls for footprint/pad/track/via geometry, layers, nets and reference/value;
validated atomic edits in `pcb::edit` with DRC preflight and one undo step;
geometry predicates and measurement in `pcb::geometry`; additive and rectangle
selection with footprint/track/via filters; explicit drag preview/commit/cancel
separate from primary-drag panning; copy/cut/paste/duplicate with fresh UUIDs and
references; align and distribute; live route preview/commit/cancel with
interactive `V`/button copper-layer switching through a via; sharp, mitre and
arc corner styles with copper arcs stored in the design and drawn by the 2D/3D
renderer; delete-and-reroute; a two-click measurement tool with distance
readout and overlay; and DRC filtering, errors-only toggle, previous/next marker
navigation, selectable marker list and selected-marker overlay.

- Add numeric footprint/pad/via/track properties, reference/value control,
  selection extension and safer move-versus-drag semantics; require PCB-1
  identity/history first.
- Expose existing track-width and layer-aware routing controls, then add live
  preview/commit/cancel, mitring, arc corners, interactive multi-layer routing
  and delete-and-reroute behavior. A preview must not mutate the design, and
  one commit must be one undo step.
- Add measurement, advanced selection and navigable DRC presentation while
  keeping all geometry predicates in the PCB engine. Verify fixes against
  inputs with actual known violations, not only clean boards and absence of
  crashes.

**Gate passed:** engine tests cover geometry bounds/hit/measurement, atomic
property validation, mitre/arc corners, multilayer routes with arc output,
delete-and-reroute and exact-value parser round trips. Editor tests cover
property editing/validation, multi-selection, filters, clipboard operations,
align/distribute, drag and live-route previews with no design mutation before
commit, layer switching, undo/redo, delete-and-reroute, and DRC navigation
against a board with real clearance violations. Headless Studio tests exercise
the live-route state, measurement, property/clipboard/align wrappers, DRC
filtering/navigation, keyboard layer switch and duplicate, and render the board
UI with selection, route preview, measurement and selection-box overlays. This
gate does not require a native window.

### PCB-3 — Board shapes and constrained copper

**Status: complete on 2026-12-24 for the bounded standalone gate.** Zone thermal
relief and island removal followed as a bounded increment. Dimensions,
teardrops, special copper, pad connection overrides, coupled differential
routing, length/skew tuning and physical stackup editing remain open.

Landed: validated simple-polygon board outline editing with Edge.Cuts arc
sampling on import; board line, rectangle, circle, arc, polygon and text tools
plus properties, selection, clipboard and delete; zone/keepout polygon drawing,
properties and clipboard; deterministic grid pour in `pcb::pour` that handles
board containment, keepouts, priority, same/foreign-net tracks, arcs, vias and
pads, replaces retained fills and runs as one undoable, DRC-preflighted edit;
net classes, custom rules and differential pairs in `pcb::constraints` with
unit-aware `parse_length_mm` inputs (mm, mil, in, cm); effective clearance,
track-width, via-drill and annular-ring limits in DRC plus rule-setup,
differential-pair gap and length-delta checks; zone thermal relief (4-axis
spokes on same-net vias, optional gap and bridge width) and island removal
(`Always`, `Never`, `BelowArea` for unanchored components) with parser/writer
round-trip and preservation of unknown `fill` children; precomputed pour
obstacles, bounds and shapes; Studio outline/zones/rules controls with thermal
and island settings in zone properties and a board rules window; and 2D/3D
rendering of fills, zone outlines and board graphics (2D text is an outline
box).

- Add outline/text/zone/property editing and actual copper pouring/clearance
  integration with DRC. Do not call retained zone fill polygons a new pour.
- Add keepouts, net classes, differential pairs and custom constraints with
  unit-aware validated inputs; retain rules Studio does not yet expose.
- Treat physical stackup editing as a separate data-model increment: ordered
  copper layer IDs alone are not dielectric/material/thickness/finish support.

**Gate passed:** engine tests cover polygon outline validation, zone/graphic
bounds and hit tests, semantic zone/graphic updates with fill invalidation,
grid pouring with foreign-net clearance, keepouts, priority and stale-fill
replacement, thermal spokes and island removal, net-class/custom-rule
precedence, length parsing and diff-pair DRC findings. Editor tests cover draw
tools, zone/keepout creation, pour and no-op repour, property updates including
thermal/island validation and fill invalidation, clipboard/filter behavior,
outline validation and atomic board-setup edits with undo. Parser tests cover
sampled Edge.Cuts arcs, zone thermal/island round-trip with unknown fill-child
preservation and round-trip export. Headless Studio tests exercise zone/keepout/graphic
tools, Enter/Escape handling, pour and rules-window UI, and render the new
panels and overlays. This gate does not require a native window.

### M7 — Fabrication and project outputs

- Implement and validate BOM, Gerber, Excellon drill and component position
  outputs with real units, layers, polarity, mirroring and net-class rules.
- Add project-local filename/settings behavior and preservation of unknown
  output settings before broadening the output dialogs.
- Validate generated outputs with available independent KiCad CLI/tooling and
  representative fixtures; document the independent tool version and any
  unavailable validation.
- Treat orientation, pin-one origin and fabrication conventions as tested
  semantic behavior, not visual guesses.

### UI-35 — Field style flags and custom-field renaming

**Status: complete for the documented subset.**

- `ComponentPropertyPlacement` carries `show_name`, `italic` and `bold`; the
  schematic parser reads/writes `(show_name yes)` and font `italic`/`bold`, and
  Symbol Properties edits them with save/reopen round-trip.
- The Symbol Properties fields grid lets custom-field names be edited in place
  and rejects core-field renames without changing the document; Show Name draws
  the field as `Name: value` and Italic/Bold style the field text.

**Verified evidence:** parser property round-trip test and GUI dialog apply/undo
test cover the new flags and custom-field rename.

### UI-36 — Schematic SVG/PDF plot

**Status: complete for the documented subset.**

- `schematic_plot::plot_document` renders the root sheet to an SVG or PDF
  vector scene covering the frame and title block, child-sheet symbols and
  pins, components (graphics, pins, fields, placeholders), sheet graphics
  (polylines, Beziers, rectangles, circles, arcs, text, text boxes, tables and
  embedded PNG in SVG), directive labels, rule areas, buses, bus entries, wires,
  junctions, no-connects and labels. PDF draws a placeholder box for embedded
  images.
- File → Plot opens a headless-testable dialog, writes the chosen `.svg` or
  `.pdf` file and reports errors without changing the schematic.

**Verified evidence:** unit tests check SVG content, PDF structure and the
no-sheet error; a GUI test opens the dialog, writes both formats and checks the
files.

### UI-37 — Compare schematic with file and local history

**Status: complete for the documented subset.**

- `schematic_compare::compare_schematics_lines` compares two `SchematicData`
  values by symbol reference (added/removed and changed fields) and reports
  sheet/symbol/wire/label/junction/no-connect count differences.
- File → Compare Schematic with File loads another `.kicad_sch` without changing
  the current document; Compare Schematic with Local History lists Git
  snapshots and compares the selected snapshot file with the current document
  via `local_history::snapshot_file`.

**Verified evidence:** unit tests cover identical documents, changed values
and counts, and added/removed symbols; a GUI test compares a modified fixture
file and renders the Compare window.

### UI-38 — Sheet pin editing in Sheet Properties

**Status: complete for the documented subset.**

- `SchematicDocument::update_sheet_with_pins` updates child-sheet properties
  and the sheet pin list in one undoable edit, validating names and finite
  positions; `update_sheet_properties` delegates with unchanged pins.
- The Sheet Properties window lists the child sheet's pins and edits each
  pin's name, electrical type and X/Y position.

**Verified evidence:** document test covers validation, undo/redo and
save/reopen round-trip of edited pins.

### UI-40 — Pin functions, Simulation Model, multi-bend dogleg, T reshaping, Symbol Editor preview and validation

**Status: complete for the documented subset.**

- The Symbol Properties Pin Functions tab is editable: Base Name text, an
  Alternate Assignment combo of the symbol pin's alternates, and Electrical
  Type and Graphic Style combos. OK writes base name, electrical type and
  graphic style to the embedded symbol and the chosen alternate to the placed
  component pin in the same undoable dialog edit. The `.kicad_sym` writer emits
  pin `(alternate "name" type graphic)` nodes and the parser reads them back.
- Simulation Model... opens a Simulation Model dialog that edits `Sim.Device`,
  `Sim.Type`, `Sim.Pins`, `Sim.Params`, `Sim.Library` and `Sim.Name`. Its values
  join the still-open Symbol Properties field rows so OK commits them with the
  other dialog edits in one undo step and Cancel discards them. These are
  legacy `Sim.*` symbol fields: there is no SPICE simulation engine and no
  KiCad 10 native simulation-model node.
- `SchematicDocument::dogleg_selected_wire_multi` inserts a symmetric two-bend
  45-degree route (two equal 45-degree bends with a straight middle leg) into a
  non-octilinear selected wire segment; the wire context menu adds Multi-Bend
  Dogleg Here.
- Moving a selected wire vertex or segment whose old point lies on another
  wire's segment interior breaks that through-wire at the old point and moves
  the shared point with the drag, so T connections reshape with automatic
  junctions normalized.
- The Symbol Editor adds a live Preview box that draws rectangles, polylines,
  circles, arcs, text, pins, pin names and pin numbers, and lists Validation
  findings: errors (missing or duplicate names, fields and pin numbers, invalid
  positions or lengths) block save; warnings (no pins, no graphics, empty
  alternate names) do not.
- **Still open:** drag-net collision handling, bus/shape connectivity and
  hierarchy junction maintenance; derived symbols and library sync/browser
  (UI-41 added unit/body-style and fuller graphic geometry editing); a SPICE
  engine and KiCad 10 native simulation-model storage; full field autoplace.

**Verified evidence:** schematic tests cover two-bend geometry/no-op/undo and
T-interior reshaping/junction cleanup; `kicad-parser` tests cover pin alternate
write/parse round-trip; app headless tests cover the editable Pin Functions
grid, alternate/type/style/undo, Simulation Model fields/undo and the Symbol
Editor Preview/Validation labels; `symbol_editor.rs` tests cover issue listing,
preview bounds, arc sampling and validation. Total workspace tests: 813.

### UI-41 — Remaining small gaps, plotting formats, global libraries and Symbol Editor depth

**Status: complete for the documented subset.**

- Sheet Properties adds and removes sheet pins in the same undoable edit as
  the other sheet fields; new pins get unique names, deterministic ids and a
  snapped position on the left border.
- `U`, `V` and `F` open modal Reference, Value and Footprint field dialogs on
  the selected symbol. Enter or OK commits through the atomic field-edit path
  and Escape or Cancel discards.
- Generate Bill of Materials uses project-persisted column choices (six
  built-ins plus discovered custom fields) and an optional Group identical rows
  switch that merges references in one row.
- The 12×12 ERC pin conflict matrix accepts per-pair Warning/Error/Critical/
  Ignore overrides from Preferences/Schematic Setup, persisted in project
  settings; `run_connectivity_erc_with_options` applies them.
- Net-class precedence is editable in Preferences/Schematic Setup. Update PCB
  from Schematic transfers schematic-derived net-class membership to matching
  board classes, creates missing classes without limits and keeps board
  membership for nets without a schematic class.
- File → Plot supports SVG, PDF, PostScript and HPGL and can plot all loaded
  sheets as a bundle into a folder; PlotFormat has four formats and duplicate
  sheet file stems get numeric suffixes.
- Manage Symbol Libraries opens a Global Libraries... editor that saves a user
  global table at `kaicad/global-sym-lib-table`; the catalog loads global
  libraries after project libraries and before installed defaults.
- The Symbol Editor edits pin unit/body style and graphic unit/body style,
  stroke width, fill, polyline points (add/remove/modify) and arc start/mid/
  end points; Add Arc creates an arc. Derived-symbol creation remains open.
- **Still open:** drag-net collision handling, bus/shape connectivity,
  hierarchy junction maintenance, pin drag semantics, full field autoplace,
  general wire/junction/no-connect property dialogs, derived symbols, rescue/
  remap, KiCad's system global table path, Print, graphical compare, design
  blocks, variants, back annotation, cross-probing, unified project loading,
  SPICE and importers.

**Verified evidence:** schematic test covers pin conflict overrides; app tests
cover BOM columns/grouping, bucket sheet-pin add/remove, modal U/V/F field
edits and the Symbol Editor labels; `schematic_plot` tests cover PostScript,
HPGL and bundle output; `schematic_library` tests cover global library loading
and project shadowing; `forward_annotation` tests cover net-class precedence
transfer; `symbol_editor` tests cover pin unit/body-style and graphic geometry/
style save/reopen. Total workspace tests: 819.

### UI-42 — Cross-probing, unified open, derived symbols, system table, drag semantics, Print and side-by-side compare

**Status: complete for the documented subset.**

- Opening a schematic directly loads the sibling `.kicad_pro` bundle and the
  sibling `.kicad_pcb` (when the board is not dirty); opening a board directly
  loads the sibling project and sibling `.kicad_sch` (when the schematic is not
  dirty). Project-open activation is unchanged.
- Cross-probing between schematic and board is always available through the
  persistent `kaicad.cross_probing` preference (default on). Each frame syncs
  the schematic component reference to the board footprint and the schematic
  selected net to the board net, and board footprint/track/via/zone selection
  back to the schematic component or highlighted net.
- Derived symbols save as `(symbol "Name" (extends "Base") <properties...>)`
  with inherited pins and graphics; the Symbol Editor has Derive Symbol and a
  Derived from base field, and validation rejects self, missing and cyclic
  bases. Pin and graphic edits on derived symbols are not saved.
- Manage Symbol Libraries has a System Libraries editor for the user system
  table at `$XDG_CONFIG_HOME`/`~/.config/kaicad/system-sym-lib-table` (seeded
  from installed defaults when absent); precedence is project > global > system
  > installed defaults.
- Selecting and dragging a schematic pin moves its parent symbol. Connected
  pointer drags compute non-blocking net-collision and disconnection markers
  and paint them as red overlays without changing the cursor.
- File → Print opens a printer-command dialog (default `KAICAD_PRINT_COMMAND`
  or `lp`), plots the current sheet to PDF and pipes the bytes to
  `sh -c <command>`; failures show the command error.
- Compare Schematic renders the current and compared schematics side by side
  under a Current/Compared heading pair in addition to the text difference list.
- **Still open:** back annotation, highlighted geometric compare overlays and
  Netlist/SDF compare, design blocks, variants, SPICE, importers, remaining ERC
  providers, hierarchy junction maintenance, autoplace and general property
  dialogs.

**Verified evidence:** `kicad-parser` tests cover derived-symbol extends
round-trip; `symbol_editor` tests cover derive/save/reopen and invalid base
bases; `schematic_library` tests cover system/global/default precedence;
`schematic` tests cover pin drag and collision markers; app headless/unified
open tests cover sibling loading, two-way selection cross-probe, Print dialog
labels and PDF piping to `cat`; app compare test covers Current/Compared
headings and painted shapes. Headless only: this environment has no display,
Xvfb or `kicad-cli`, so GUI visuals and KiCad re-open are not checked. Total
workspace tests: 826.

### UI-43 — Back annotation and footprint links, symbol change/rescue/remap, netlist and geometric compare

**Status: complete for the documented subset.**

- Forward annotation writes each board footprint's KiCad link path
  `/<root>/<sheet...>/<symbol>` into the new `Footprint::path` field and
  matches footprints by path first, then by reference; a path match updates a
  renamed footprint reference. The parser reads and writes `(path "...")`
  without duplicating it.
- Tools → Update Schematic from PCB... copies board footprint references and
  values back into the schematic as one undoable edit. Matching uses the path
  link first and the reference as fallback. Invalid or duplicate board
  references are skipped and reported; unmatched symbols and unlinked
  footprints are listed. Only reference and value transfer: footprint field,
  extra fields, geographic re-annotation, pad-net/track back annotation and
  KiCad's timestamp link file are not implemented.
- Tools → Change Symbols... replaces selected or all placed symbols with a
  chosen catalog symbol, keeping placement, reference, value and footprint
  fields and embedding the new definition in one undo step.
- Tools → Rescue Symbols... copies unresolved embedded symbols into
  `<project>/rescue.kicad_sym`, adds a `Rescue` entry to the project
  `sym-lib-table` and remaps those components to `Rescue:<name>` in one undo
  step.
- Tools → Remap Legacy Library Symbols... lists unresolved links that match
  exactly one configured catalog symbol by local name and remaps them through
  the bulk link editor.
- Compare Schematic adds derived-netlist comparison lines (nets added, removed
  or with changed pins) and root-sheet geometric differences (added, removed
  and changed components, wires, buses, bus entries, junctions, no-connects,
  labels and rule areas). The side-by-side canvases draw non-blocking
  highlight overlays: red for removed, green for added and amber for changed
  objects. SDF comparison is not implemented.
- **Still open:** back annotation of footprint fields beyond reference/value,
  geographic re-annotation, timestamp link file, library browser and footprint
  library sync, highlighted compare for child sheets/graphics, SDF compare,
  design blocks, variants, SPICE, importers, remaining ERC providers,
  hierarchy junction maintenance, autoplace and general property dialogs.

**Verified evidence:** `kicad-parser` tests cover footprint path round-trip;
`forward_annotation` tests cover path linking and renaming; `back_annotation`
tests cover path/reference matching, value/reference transfer, duplicates,
unmatched symbols and unlinked footprints; `schematic_library` tests cover
rescue candidates/library writing and legacy remap matching; `schematic_compare`
tests cover netlist and geometry differences; app headless tests cover the
Update Schematic from PCB, Remap Legacy Library Symbols, Change Symbols and
Rescue Symbols commands plus the existing compare window test. Headless only:
no display, Xvfb or `kicad-cli` are available, so GUI visuals and KiCad re-open
are not checked. Total workspace tests: 836 at that point.

### UI-44 — Annotation fields and forward-annotation options

**Status: complete for the documented subset.**

- Tools → Update Schematic from PCB... also copies a board footprint
  `Library:Name` link into the schematic `Footprint` field when it differs.
  Board footprint `(property ...)` fields update existing symbol fields with
  the same name (for example Datasheet, Description or custom fields); missing
  symbol fields are not created. The report and status summary count footprint
  and field changes.
- `kicad_parser::footprint_property_fields` reads named preserved footprint
  properties without changing the model or export format.
- Tools → Update PCB from Schematic... (`F8`) opens an options dialog instead
  of running immediately. The two checkboxes choose whether to re-link
  footprints by reference designator (instead of matching the stored path
  first) and whether to delete board footprints that have no schematic symbol.
  The options persist in project `kaicad` settings.
- **Still open:** a footprint-removal preview, geographic re-annotation, KiCad's
  timestamp link file, creation of missing symbol fields from board fields,
  pad-net/track back annotation, track/clearance rule transfer and child-sheet
  or graphic compare overlays.

**Verified evidence:** `kicad-parser` tests cover named footprint property
reading; `forward_annotation` tests cover path linking, re-link-by-reference
and deleting unlinked footprints; `back_annotation` tests cover path and
reference matching, reference/value/footprint/field transfer, duplicates,
unmatched symbols and unlinked footprints; app headless tests cover the
footprint-link back-annotation command and the Update PCB options dialog.
Headless only: no display, Xvfb or `kicad-cli` are available, so GUI visuals
and KiCad re-open are not checked. Total workspace tests: 840 at that point.

### UI-45 — Field creation, removal preview, net-class limits and all-sheet compare

**Status: complete for the documented subset.**

- Tools → Update Schematic from PCB creates missing symbol fields from board
  footprint `(property ...)` fields with a derived text placement. The report
  counts created fields separately from updated fields.
- The Update PCB from Schematic dialog previews `Footprints to delete: N` and
  lists the unlinked board footprint references before the run. The unlinked
  list compares against all schematic components, including components whose
  symbol cannot be resolved, so their board footprints are not reported or
  deleted.
- Forward annotation copies clearance, track width, via and differential-pair
  limits from project net settings (`net_settings.classes`, without the
  `Default` class) into matching board net classes. Missing classes are created
  without members and existing members stay. `ProjectFile::net_class_limits`
  exposes the parsed limits.
- Compare Schematic geometry covers every sheet and also sheet graphics,
  directive labels and sheet pins. The compare window has a Sheet selector,
  switches both canvases to the chosen sheet and draws only that sheet's
  red/green/amber overlays.
- **Still open:** SDF compare, design blocks, variants, SPICE and importers
  (geographic re-annotation, the timestamp link file, pad-net/track back
  annotation and project net-class patterns/assignments landed in UI-46 and
  UI-47).

**Verified evidence:** `kicad-parser` tests cover named footprint properties and
project net-class limits; `forward_annotation` tests cover the unlinked
footprint preview and copying limits; `back_annotation` tests cover created
fields and placements; `schematic_compare` tests cover child-sheet and sheet
graphic differences; app headless tests cover the dialog removal preview.
Headless only: no display, Xvfb or `kicad-cli` are available, so GUI visuals
and KiCad re-open are not checked. Total workspace tests: 844 at that point.

### UI-46 — Geographic re-annotation, CMP link file and net-name back annotation

**Status: complete for the documented subset.**

- PCB Editor Tools → Geographical Reannotate... opens a window with row-first
  or column-first order, a position rounding grid and a start number. It sorts
  each reference prefix by footprint position and assigns references as one
  undoable board edit. `pcb::reannotate_geographically` exposes the same rule.
- KiCad footprint-association (`.cmp`) files export from the PCB Editor File
  menu and from the schematic Export menu, and import through Schematic Editor
  File → Import → Footprint Assignments. Matching uses the timestamp path link
  first and the reference second; `Library:Name` assignments update the
  schematic Footprint field as one undoable edit.
- Back annotation renames schematic net labels when the board pad or track/via
  net names of a derived net agree on a different name. Pads without their own
  net use a touching track or via net. Conflicting names and nets without
  labels are skipped and reported.
- **Still open:** SDF compare, design blocks, variants, SPICE, full library
  browser/sync, complete ERC providers, importers and the other broad parity
  items.

**Verified evidence:** `pcb` tests cover geographic ordering and undo through
app headless tests; `footprint_assignment` tests cover CMP export, parse,
import by timestamp and reference, duplicate/skipped records and report lines;
`back_annotation` tests cover pad-net label renaming; app headless tests cover
the geographic window and CMP export/import commands. Headless only: no
display, Xvfb or `kicad-cli` are available, so GUI visuals and KiCad re-open are
not checked. Total workspace tests: 851.

### UI-47 — Project net-class patterns and explicit assignments

**Status: complete for the documented subset.**

- Schematic Setup/Preferences edits project net-class patterns (`*` and `?`
  wildcards) and explicit net-to-class assignments. Patterns and assignments
  persist under `.kicad_pro` `net_settings`, keeping other project settings;
  assignments save as lists and accept comma-separated classes for one net.
- `kicad_parser::ProjectFile` exposes `netclass_patterns`,
  `netclass_assignments`, `set_netclass_patterns`,
  `set_netclass_assignments` and `wildcard_match`. `net_classes_for` uses the
  same normalized data.
- Update PCB from Schematic applies project patterns and explicit assignments
  to board nets in the same undoable edit. Each net joins every assigned or
  matching class; missing classes are created without limits and existing
  memberships stay.
- **Still open:** SDF compare, class-driven colors/DRC, design blocks,
  variants, SPICE and importers.

**Verified evidence:** `kicad-parser` tests cover pattern/assignment
normalization, string and list forms, wildcard matching and setter
round-trip; `forward_annotation` tests cover matching, class creation,
skipped empty/`Default` entries and idempotence; app headless tests cover
project load and persist. Headless only: no display, Xvfb or `kicad-cli` are
available, so GUI visuals and KiCad re-open are not checked. Total workspace
tests: 854.

### Later — Remaining parity classes

Project net-class patterns and explicit assignments landed in UI-47.

Hierarchical/bus variants, DNP and variant-aware output, custom-pad and library
editors, 3D/step workflows, simulation, plugins, full compatibility breadth,
large-design performance, accessibility, cloud collaboration and advanced
routing remain separate milestones. Neither Vulkan nor a large toolbar is a
prerequisite for a correct small-project editing loop.

## Dependency boundaries

| Capability | Must come before it |
|------------|---------------------|
| Reliable reference/property synchronization | M1 identity/property ownership and preservation tests |
| Pin snapping and real symbol hit boxes | M2 parsed symbol/pin geometry and transforms |
| Correct netlist and connectivity ERC | M3 construction semantics plus M4 geometry derivation |
| Reliable board net transfer/ratsnest | M4 stable nets, PCB-1 identity and M5 shared project ownership |
| Manual board-local footprint/net editing | PCB-1 stable footprint identity and placed-pad geometry |
| Meaningful footprint assignment validation | PCB-1 identity plus M5 project/library resolution |
| Net-aware interactive routing | M5 connectivity and board-object identity; standalone PCB-1 routing is explicitly manual |
| Variant-aware manufacturing output | Variant model plus M7 baseline outputs |

## Verification per completed increment

Run targeted tests throughout implementation, then the applicable complete
verification set:

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace
python3 scripts/check_markdown_links.py
git diff --check
cargo build --workspace --release
```

A completion claim requires the exact final checks to pass. Do not run git
mutations without explicit user confirmation. Record any unavailable native
GUI/manual validation separately from successful headless tests.
