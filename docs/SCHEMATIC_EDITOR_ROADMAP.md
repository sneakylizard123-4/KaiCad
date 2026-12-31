# KaiCad Schematic Editor Porting Roadmap

> **Scope note (2026-12-26):** This schematic-only scope is superseded by the
> [KiCad 10 porting roadmap](KICAD_PORTING_ROADMAP.md). Use this document for
> its detailed schematic work slices, but not as the product direction. KaiCad
> targets full KiCad 10 parity, including the PCB editor and companion tools.

## Purpose

This roadmap defines the next porting sequence for making KaiCad a usable KiCad-compatible **schematic editor** (schematic-only for now). It is grounded in the current codebase state on `main` and the read-only fixture projects under `/home/sneak/KicadProjects/` (primary reference: `mesh_hand`).

This is **not** a PCB-editor roadmap and **not** a claim of full KiCad eeschema parity. PCB editor porting comes later. For the full source-tree inventory of KiCad subsystems and tools not yet ported, including areas outside the schematic editor, see the [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

## Current baseline (already in code)

- KiCad schematic import/export exists for a supported subset (`.kicad_sch`) with preserved unknown/source constructs.
- Schematic document model has:
  - root-sheet wire/junction/no-connect/label placement and deletion (undoable),
  - component selection by parsed body/pin geometry and root-sheet object selection by UUID, component deletion preserving `lib_symbols` (undoable),
  - atomic `Reference` / `Value` / `Footprint` field edits (undoable), including rewrite of preserved per-symbol and legacy instance references,
  - component pointer drag-to-move with 1.27 mm grid snap and Shift override (live preview, one undoable commit, Esc cancel), plus nudge (arrow keys/API), CCW/CW rotation and horizontal/vertical mirror with property placements transformed (undoable),
  - pan/zoom/fit canvas transform, fixed 1.27mm grid, wire preview chain with finish/backspace/cancel,
  - eight source-aligned KiCad schematic menus with honest enabled/disabled entries, Properties right-dock tab, Search bottom pane, Schematic Hierarchy and automatic Selection Filter panels, Open Recent/Import/Export/Attributes/Variants/External Plugins/Set Language/Help structure, `Ctrl+G`/`Ctrl+H` pane shortcuts and source-aligned action shortcuts (UI-9), and pointer drag-to-move for the selected root-sheet object with preview/commit/cancel and pan fallback (UI-10),
  - Shift/Ctrl and rectangle multi-selection, clipboard cut/copy/paste/duplicate with fresh UUIDs, custom-field add/edit/remove (UI-11), snapping to pins/wire endpoints/junctions with automatic T junctions and free/90°/45° line modes (UI-12), reference annotation, Find select-and-center and zoom-to-selection (UI-13),
  - project `sym-lib-table` symbol/power chooser and placement with unit/body-style selection, recursive child-sheet loading/editing/navigation with child creation and sheet-pin sync, hierarchical label placement, field style/position/visibility controls, per-field Show checkboxes and the E Symbol Properties dialog (UI-31), expanded to the KiCad-style tabbed dialog (UI-32), Symbol Fields Table, find/replace, geometry-derived netlist connectivity, Net Navigator highlight, interactive ERC window/markers, right-click canvas context menus, launcher schematic autosave/backup and per-project display settings (UI-14),
  - per-field Show checkboxes in Properties and the E Symbol Properties dialog edit field values and visibility atomically, render visible custom fields and reveal hidden fields in the hidden color when Show Hidden Fields is on (UI-31),
  - the KiCad-style Symbol Properties dialog adds General, Pin Functions and Embedded Files tabs, an 8-column fields grid with add/reorder/delete custom rows and H/V alignment, unit/body style, angle, mirror, pin visibility, exclusion attributes, a read-only Library link and an action bar, committing all edits in one undo step (UI-32),
  - the Footprint Chooser opened from the Symbol Properties General-tab Footprint book button searches project/user/installed KiCad footprint libraries with library, pin-count and `ki_fp_filters` filters and multi-layer preview, applying the chosen `Library:Name` into the dialog, and Preferences/Schematic Setup select built-in, installed KiCad (read-only) or editable KaiCad schematic color themes persisted per project (UI-33),
  - field typography honoring parsed absolute positions, rotation, font size and effective justification under symbol rotation/mirror, scaled with zoom.
- M1 landed and M2 is partly landed:
  - `core` symbol/component model includes graphics (rectangle/polyline/circle/arc/text), pins with decoration styles, units/body styles/mirror/placement transforms and atomic rotate/mirror methods.
  - `kicad-parser` parses embedded `lib_symbols` into `SchematicData.symbols` (arcs, text, pin styles, nested unit/body-style context), placed-symbol fields (`lib_name`, pins, body_style/convert, mirror), property placements (position, rotation, font size, justification) and typed child-sheet pins; export writes mirror/convert, property rotation and updated instance references.
  - GUI renders resolved symbol bodies/pins/labels (rect/polyline/circle/arc, symbol text, pin lines/names/numbers and decorations), Reference/Value fields at parsed KiCad placements, read-only child-sheet pin markers/labels and millimetre-sized text that scales with zoom; hit testing uses parsed body figures and visible pin geometry with placeholder fallback; KiCad-style schematic toolbar shell assets/actions remain (unsupported actions stay visible but disabled).
- Studio is being moved to schematic-only UX; the Project Manager launcher enables schematic rows and leaves board rows disabled for the schematic-only build, while direct `.kicad_pcb` launch and the standalone PCB surface remain available. For unported KiCad source breadth outside this roadmap, see the [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

## Constraints / rules

- Preserve existing schematic behavior while porting (no regressions in open/save/undo/selection/wire/label/junction/no-connect flows).
- Reuse `core`/`kicad-parser`/`schematic` semantics; avoid GUI-only geometry logic when model data exists.
- Keep edits atomic and undoable; failed operations must not mutate document state.
- Prefer real parsed symbol/pin geometry over placeholder bounds before claiming hit-test/movement parity.
- Validate against real fixtures from `/home/sneak/KicadProjects/` (read-only), especially `mesh_hand/kicad/mesh_hand.kicad_sch`.
- Every milestone must state whether it supports **new schematics**, **imported KiCad schematics**, or both.

## Reference fixtures

- Primary: `/home/sneak/KicadProjects/mesh_hand/kicad/mesh_hand.kicad_sch`
  - root sheet contains wires, symbols, junctions, hierarchical sheets, no-connects.
  - good for: symbol rendering, wire/junction/no-connect fidelity, sheet objects visibility.
- Secondary: `/home/sneak/KicadProjects/sdr_display/power.kicad_sch` (larger symbol/pin variety), other `sdr_display` sheets.
- Use fixtures as read-only validation inputs; add minimal reduced test fixtures in-repo for automated tests.

## Milestones

### M0 — Schematic-only shell hardening (in progress)

**Goal:** KaiCad Studio behaves as a schematic editor only.

**Scope**
- Schematic-only startup/launcher/menu/file-open behavior (no PCB editor surface).
- KiCad-style top/left/right schematic toolbars wired to supported actions only.
- Unsupported actions visible but disabled with clear "not implemented" feedback (no fake edits).
- Keep schematic canvas/status/dock workflows functional.

**Acceptance**
- Opening a `.kicad_pcb` path from launcher/CLI handoff shows a clear schematic-only error; no PCB editor opens.
- Supported toolbar actions map to real schematic behavior (new/open/save/undo/redo/zoom/grid/tool select/place actions).
- Existing GUI tests pass; add/adjust tests for schematic-only launcher/navigation behavior.

**Status note:** landed. Arc/text symbol graphics, pin decorations, unit/body-style context, filled-shape rendering and body/pin-aware hit testing are implemented; Bezier graphics and exact KiCad pin-decoration geometry remain source-preserved or approximate. UI-9 replaced the generic editor menus with the eight KiCad schematic menus matching `eeschema/menubar.cpp` and added working Properties, Search (bottom pane), Schematic Hierarchy and automatic Selection Filter panels; UI-14 added Net Navigator, the Symbol Fields Table, the ERC results window, right-click canvas context menus and enabled commands. Version Control, Design Blocks, Remote Symbols, Simulator and Message panels and remaining disabled menu commands stay open. Continue cleanup of dead board-only UI code paths as needed.

### M1 — Real symbol fidelity + hit testing (landed)

**Goal:** Imported schematics render and select using actual symbol geometry/pins, not placeholder boxes.

**Scope**
- Expand symbol graphics parsing/rendering coverage used by fixtures (at least: rectangle/polyline/circle/arc/text basics needed by common libs; gracefully retain unsupported).
- Render pin graphics/orientation/name/number with correct transforms (rotation/mirror/unit/body_style).
- Replace placeholder component hit-testing with symbol-body/pin-aware bounds/hit tests in schematic space.
- Selection highlight and property panel must work on real rendered symbol instances.
- Ensure `mesh_hand` root sheet opens with visible symbols/pins/wires/junctions/labels/sheets.

**Acceptance (imported)**
- For `mesh_hand` and `sdr_display/power`, component bodies/pins are visible at default and non-default zoom/pan.
- Clicking a rendered symbol selects the correct component; empty space clears selection.
- No regression to wire/junction/no-connect/label placement/selection.
- Parser/render tests cover representative symbol graphic + pin transform cases.

### M2 — Core object editing parity (minimum usable editing, partial)

**UI-24 note:** sheet text, lines/polylines, rectangles, circles and arcs can be parsed, rendered, placed through undoable document APIs (`place_sheet_text`, `place_sheet_polyline`, `place_sheet_rectangle`, `place_sheet_circle`, `place_sheet_arc`) and round-tripped; a `T` Text tool is wired in the GUI.

**UI-25 note:** interactive line (`I`), rectangle, circle, start/end/midpoint arc and wire-to-bus entry (`Z`) tools, previews, bus/bus-entry/sheet-graphic selection, move/copy/paste/delete, style and text editing, and bounded bus-label member expansion/ERC are implemented. Text boxes/tables/images and full graphic style dialogs remain open (rule areas landed in UI-27).

**UI-26 note:** bus aliases (`Sheet.bus_aliases`, top-level `(bus_alias ...)` round-trip), alias-aware vector/group expansion, connected-bus conflict checks, bus-net member synthesis across sheet scopes and GUI bus unfolding (`C`/context menu member chooser, next-click entry/wire/label, then continue wiring) and the Bus Alias Definitions editor are implemented. Remaining KiCad net-name priority edge cases remain open.

**UI-27 note:** directive labels and legacy netclass flags plus rule areas parse/render/round-trip, place/select/edit/clipboard/delete in the GUI, and resolve net and component classes from rule-area borders and anchors. ERC adds `undefined_netclass` (30 rules) and dangling directive-label checks using project `net_settings` class names. Full class-assignment inspection and schematic-to-PCB rule transfer, rule-area semantic/BOM/board effects beyond the modeled flags, text boxes/tables/images and full graphic style dialogs remain open.

**UI-28 note:** connected pointer/`G` drag pulls attached wire ends and attached markers, labels, junctions and bus entries; `M` keeps wires in place; selected wire start/end points edit in Properties; automatic junctions normalize after edits.

**UI-29 note:** selected wire vertices drag with live preview and grid snap; attached wire endpoints, labels, junctions, no-connects and bus entries move on commit; Split Wire Here creates two same-style wires; 45° Dogleg Here inserts a 45-degree plus orthogonal elbow; undo and automatic junction normalization apply. Whole wire segment drag landed in UI-30, attached-wire live preview in UI-39, and T-interior reshaping and multi-bend routing in UI-40.

**UI-30 note:** selected wire segments drag with live preview and grid snap; both segment endpoints move as one piece, keeping neighboring segments attached; other wire endpoints, labels, directive labels, manual junctions, no-connects and bus entries at the moved endpoints move on commit; automatic junctions normalize; undo applies. Drag-net collision handling and bus/shape connectivity remain open (attached-wire live preview landed in UI-39; T-interior reshaping and multi-bend routing landed in UI-40).

**UI-31 note:** Properties field rows have a Show checkbox; `E` or the symbol context Properties... action opens a Symbol Properties window with Name/Value/Show columns; value and visibility edits commit atomically; hidden fields stay hidden unless Show Hidden Fields is on; visible custom fields render with the field color. Dialog add/remove/style controls, direct field dragging and modal U/V/F dialogs landed later; a full autoplace dialog remains open.

**UI-32 note:** the E Symbol Properties dialog now mirrors KiCad 10's tabbed layout: General (fields grid with Name/Value/Show/Show Name/H Align/V Align/Italic/Bold, add/up/down/delete custom rows, Unit/Body style/Angle/Mirror, Show pin numbers/Show pin names, five exclusion attributes), Pin Functions (Number/Base Name/Alternate Assignment/Electrical Type/Graphic Style) and Embedded Files (file list; add/remove landed in UI-39), plus Library link and action buttons. All dialog edits commit atomically; UI-35 enables Show Name/Italic/Bold and edits custom-field names. Simulation Model and Pin Functions editing landed in UI-40; modal U/V/F dialogs landed in UI-41; full autoplace remains open (UI-39 added the Symbol Editor, Embedded Files management and field dragging).

**UI-33 note:** the Symbol Properties General-tab Footprint row shows a library book button when selected; it opens a Footprint Chooser backed by project `fp-lib-table`, user global and installed KiCad footprint tables (including `Table` includes and variable expansion, project shadowing, lazy metadata/multi-layer preview, KiCad numbered-pad pin count and symbol `ki_fp_filters`). Search supports wildcards and substrings, pin-count and footprint-filter checkboxes filter the list, and choosing a footprint writes only the Footprint field for atomic dialog OK/undo. Preferences/Schematic Setup add a live Color theme section: KiCad Default/Classic, discovered installed KiCad themes (read-only) and editable KaiCad themes under the user config `colors` folder, with auto-saving color pickers, New Theme... and `kaicad.schematic_theme` project persistence; all schematic canvas painting uses the active palette. A standalone Assign Footprints/CvPcb-style batch tool, auto-association/equ files, footprint library editor, theme import/export and non-schematic color editing remain open.

**UI-35 note:** Symbol Properties edits Show Name, Italic and Bold with parse/write round-trip, and edits custom-field names in place; core-field renames are rejected. Show Name renders `Name: value` and Italic/Bold style the rendered field text.

**UI-36 note:** `schematic_plot` renders the current sheet to SVG or PDF through File → Plot, covering the frame, title block, child sheets, components, sheet graphics, labels, buses, entries, wires, junctions, no-connects, directive labels and rule areas; SVG embeds PNG images and PDF uses a placeholder box. HPGL/PostScript and all-sheet bundle plotting landed in UI-41; UI-42 added File → Print (PDF plotted to a printer command). KiCad re-open checks remain open.

**UI-37 note:** File → Compare Schematic with File and with Local History compare the current schematic against another `.kicad_sch` or a selected Git snapshot and show added/removed symbols, changed fields and object counts in a window; UI-42 added side-by-side Current/Compared canvas views. Highlighted geometric overlays and netlist/SDF comparison remain open.

**UI-38 note:** Sheet Properties lists child-sheet pins and edits each pin's name, electrical type and X/Y position in one undoable sheet edit; pins round-trip through save/reopen. Adding/removing pins landed in UI-41; KiCad's per-pin dialog remains open.

**UI-39 note:** Tools → Symbol Editor and the Symbol Properties Edit Symbol/Edit Library Symbol buttons open a library Symbol Editor that lists project-table and project-folder `.kicad_sym` files, creates, renames and deletes symbols, edits fields, pins, basic graphics and embedded files, and saves with source preservation and a `.kicad_sym.bak` backup. Symbol Properties adds and removes base64-embedded files in the same undo step as other dialog edits. Field text drags directly on the canvas with grid snap, live preview and undo, and connected pointer drag previews attached wires, labels, junctions and markers live. UI-40 added the preview canvas and validation list, UI-41 added unit/body-style editing plus polyline/arc and stroke/fill geometry, and UI-42 added derived symbols.

**UI-40 note:** Symbol Properties Pin Functions rows edit base name, alternate assignment, electrical type and graphic style, and the Simulation Model button opens a dialog that edits `Sim.*` SPICE fields in the same undoable properties edit. The Symbol Editor adds a live preview canvas and a validation issue list. The wire context menu adds Multi-Bend Dogleg Here with two symmetric 45-degree bends, and moving a wire vertex or segment reshapes a T connection by breaking the through-wire interior at the moved point. No SPICE simulation engine and no KiCad 10 native simulation-model node exist; drag-net collision handling, bus/shape connectivity and hierarchy junction maintenance remain open.

**UI-41 note:** Sheet Properties adds/removes pins; U/V/F open modal field dialogs; BOM export has persisted column choices and optional grouping of identical rows; the ERC pin-conflict matrix accepts persisted pair overrides; net-class precedence edits and Update PCB from Schematic transfers net-class membership; Plot writes PostScript/HPGL and all-sheet bundles; Manage Symbol Libraries edits a user global table (`kaicad/global-sym-lib-table`); Symbol Editor edits pin/graphic unit and body style, polyline/arc points, stroke width and fill.

**UI-42 note:** Direct schematic or board open loads sibling project and companion document when that companion is clean; persisted cross-probing syncs component/footprint and net selection both ways; the Symbol Editor creates derived symbols saved with `(extends)` and validation rejects self/missing/cyclic bases, while pin/graphic edits on derived symbols are not saved; Manage Symbol Libraries edits the user system table at the config `system-sym-lib-table` (project > global > system > defaults); dragging a selected pin moves its parent symbol and connected drags paint non-blocking net-collision/disconnection markers; File → Print pipes a plotted PDF to a configured printer command; Compare Schematic shows Current and Compared canvases side by side alongside its text diff list. Back annotation, highlighted geometric compare overlays, design blocks, variants, SPICE and importers remain open.

**UI-43 note:** Board footprints model the KiCad `(path ...)` link; forward annotation matches path-first and updates renamed footprint references, and Tools → Update Schematic from PCB copies board references and values back into the schematic as one undo step (invalid or duplicate references are skipped). Tools → Change Symbols swaps selected or all symbols to a catalog symbol; Rescue Symbols writes unresolved embedded symbols to `<project>/rescue.kicad_sym`, adds a `Rescue` table entry and remaps the links; Remap Legacy Library Symbols proposes unique same-name catalog matches. Compare Schematic adds derived-netlist difference lines and red/green/amber geometric highlight overlays on the side-by-side canvases. SDF compare, child-sheet/graphic overlays, geographic back annotation, a full library browser and library sync remain open (footprint-field back annotation and forward-annotation options landed in UI-44).

**UI-44 note:** Tools → Update Schematic from PCB also copies the board footprint `Library:Name` link into the schematic `Footprint` field and updates existing symbol fields that match board footprint `(property ...)` fields; Tools → Update PCB from Schematic (`F8`) opens an options dialog with re-link-by-reference and delete-unlinked-footprints options stored in project settings. Geographic re-annotation, the timestamp link file, a removal preview and pad-net/track back annotation remain open.

**UI-45 note:** Back annotation creates missing symbol fields from board footprint `(property ...)` fields with derived placements; the Update PCB from Schematic dialog previews `Footprints to delete` and lists unlinked board footprints; forward annotation copies project net-class clearance, track-width, via and differential-pair limits into matching board classes; Compare Schematic geometry covers every sheet plus sheet graphics, directive labels and sheet pins, with a Sheet selector that switches both canvases and filters overlays to the chosen sheet. Geographic re-annotation, the timestamp link file, pad-net/track back annotation and custom net constraints remain open.

**UI-46 note:** PCB Editor Tools → Geographical Reannotate... assigns references from footprint position; KiCad CMP footprint-association files export from PCB Editor File and schematic File → Export → Footprint Associations and import through schematic File → Import → Footprint Assignments; back annotation renames schematic net labels from agreeing board pad or touching track/via net names. SDF compare, design blocks, variants, SPICE and importers remain open.

**UI-47 note:** Schematic Setup edits project net-class patterns (`*`/`?` wildcards) and explicit net-to-class assignments under `.kicad_pro` `net_settings`; forward annotation joins matching board nets to every matching or assigned class and creates missing classes without limits. SDF compare, class-driven colors/DRC, design blocks, variants, SPICE and importers remain open.

**Goal:** Daily schematic edits beyond placement.

**Landed slices (UI-8, UI-10, UI-11):** arrow-key/API nudge and pointer
drag-to-move of selected root-sheet objects (1.27 mm grid snap with Shift
bypass, live preview, Esc cancel and one undoable commit), component CCW/CW
rotation and horizontal/vertical mirror with transformed property placements,
component deletion with preserved instance records handled and `lib_symbols`
retained, atomic Reference/Value/Footprint editing with instance-reference
save/reopen coverage, Shift/Ctrl additive selection, Rectangle box selection,
multi-object move/delete, Cut/Copy/Paste/Duplicate with fresh deterministic
UUIDs and general/custom field add/edit/remove, plus field style/position/
visibility controls, selected-label renaming and orientation editing (UI-14,
UI-21) and undoable child-sheet rename/delete/reorder (UI-22). **Remaining:**
general property dialogs beyond Symbol Properties, pin drag semantics and drag-net collision handling (UI-39 added the Symbol Editor, Embedded Files management and field dragging; UI-40 added the Simulation Model dialog, Pin Functions editing, T-interior reshaping and multi-bend dogleg routing; UI-41 added modal U/V/F field dialogs).

**Scope**
- Move/drag selected component(s) with undo/redo (grid snap, no-connectivity magic yet).
- Rotate/mirror component (X/Y) with correct pin/graphic transforms.
- Delete selected component with safe handling of preserved KiCad instance/source records (or explicit guarded behavior if not safe yet).
- Edit reference/value/footprint fields reliably; add visible field placement defaults (no full field editor required).
- Copy/paste/duplicate (basic) for supported objects where IDs/remap are safe.

**Acceptance (new + imported)**
- Move/rotate/mirror/delete operations are atomic, undoable, and survive save/reopen.
- Imported symbol instances retain library linkage/IDs needed for round-trip.
- `mesh_hand` can be opened, a symbol moved/rotated, saved, reopened without losing unsupported constructs.

### M3 — Connectivity-aware wiring

**Goal:** Wire tool behaves like KiCad for practical capture.

**Status note:** UI-12 landed pin/wire-endpoint/junction snapping, automatic junction creation on T/three-end connections and free/90-degree/45-degree wire line modes; UI-13 landed prefix-based reference annotation that preserves unique references; UI-14 landed deterministic geometry-derived connectivity, Net Navigator highlighting and an interactive ERC window/markers over the modeled pin/wire/label subset; UI-21 added KiCad rule IDs, the 12×12 pin-conflict matrix, driver rules, persisted rule severities/exclusions and editable label orientation. UI-24 added typed buses, bus entries, a continuous `B` bus tool, and rendered/round-tripped bus objects; UI-25 added interactive line/rectangle/circle/arc/bus-entry tools, bus and graphic selection/editing, and bus-label member expansion with `net_not_bus_member`, conflicting bus label names and bus-entry-aware dangling checks. UI-26 added bus aliases, unfolding and bus-net member synthesis; UI-27 added directive labels, rule areas, class resolution and `undefined_netclass` ERC; UI-28 added connected drag, wire endpoint editing and automatic junction normalization; UI-29 added wire vertex drag, wire splitting and a 45-degree dogleg bend; UI-30 added whole wire segment drag with junction maintenance; UI-39/UI-40 added attached-wire live preview, T-interior reshaping and multi-bend dogleg routing; UI-41 added editable pin-conflict overrides, net-class precedence editing and schematic-to-PCB net-class membership transfer; UI-42 added pin drag semantics and non-blocking drag-net collision/disconnection markers. Complete rule-area semantics remain open.

**Scope**
- Endpoint snapping to pin endpoints/junctions/wire endpoints (not grid-only).
- Auto-junction on T/connections where required; no-connect/junction interaction rules.
- Wire drag/edit of existing segments (basic), orthogonal/45-degree mode support from toolbar state.
- Net highlight / pin/wire connectivity inspection (read-only) using schematic connectivity engine.
- Keep wire-chain commit semantics (single undo step) intact.

**Acceptance**
- Can connect pins with snapped endpoints and produce expected junctions.
- Net highlight selects connected wires/pins/labels for a chosen net.
- Connectivity result is consistent with imported `mesh_hand` geometry (no false disconnected pins for rendered cases).

### M4 — Hierarchy and sheet navigation

**Goal:** Work across real multi-sheet KiCad projects.

**Status note:** UI-14 landed recursive child-sheet loading and saving, active-sheet editing, hierarchy click and canvas double-click sheet switching, Back/Up/Forward navigation, active sheet path/breadcrumb display, undoable child-sheet creation with unique files, hierarchical label placement, synchronized typed sheet pins and root/direct-child hierarchy export. UI-22 added child-sheet rename, delete with confirmation and sibling reorder as undoable edits that round-trip. UI-23 added the Sheet Properties dialog (name, file, position, size) and row-targeted child creation. UI-24 loads repeated references to one child file as distinct sheet instances with deterministic per-instance object IDs, keeps true ancestor cycles skipped, and writes each shared child file once. Per-instance reference/page tables, sheet page-number editing, new top-level-sheet actions and sheet pin name/type/position editing in Sheet Properties (UI-38) landed later (see TODO.md); page/title-block settings remain open.

**Scope**
- Load/display sheet hierarchy (root + child sheets) from project/schematic references.
- Navigate into/out of hierarchical sheets (breadcrumbs/history).
- Render hierarchical sheet pins/labels (imported sheet pins already render read-only); support placing/editing sheet pins/labels (minimum).
- Cross-sheet label/global/power connectivity awareness.

**Acceptance (imported)**
- `mesh_hand` root sheet shows 6 child sheets; user can open/navigate them.
- Sheet labels/pins/global labels are visible and connectivity-aware.
- Save/reopen preserves hierarchy and child-sheet references.

### M5 — Library/symbol workflows

**Goal:** Place and manage symbols like a schematic editor.

**Status note:** UI-14 landed a project `sym-lib-table`/local `.kicad_sym` catalog and chooser with search, power filtering, unit/body-style selection, deterministic free references, embedded missing `lib_symbols`, power-symbol placement and undoable repeat placement. UI-19 added the project library table editor, update/compare/bulk-link editing and read-only automatic inclusion of KiCad's installed default symbol library table with lazy indexing. UI-39 added a dialog-based library symbol editor; UI-40 added the preview canvas and validation list; UI-41 added a user global table editor and unit/body-style plus polyline/arc/style geometry; UI-42 added the editable user system table at the config `system-sym-lib-table` (precedence project > global > system > defaults) and derived symbols saved with `(extends "Base")` (pin/graphic edits on derived symbols are not saved). Library synchronization and rescue/remap remain open.

**Scope**
- Symbol chooser/browser (project/global libs) and place-symbol tool.
- Power symbol placement.
- Symbol fields/properties dialog (basic), reference annotation helpers.
- Symbol/library cache handling for imported and newly placed symbols.

**Acceptance**
- New schematic: place symbol, wire pins, annotate reference, save/reopen.
- Imported schematic: add a new symbol from libs without breaking existing lib_symbols block.

### M6 — ERC, find, and editor productivity

**Goal:** Trustworthy editing loop.

**Status note:** UI-9 landed the source-aligned schematic menu bar, Search bottom pane (symbols and active-sheet labels, click to select, `Ctrl+G`), automatic Selection Filter and `Ctrl+H` Schematic Hierarchy toggle. UI-13 added Find (`Ctrl+F`) pane focus, Enter/click select-and-center and Zoom to Selected Objects. UI-14 added geometry-derived nets, Net Navigator highlight, ERC window/markers/navigation, field style controls, Symbol Fields Table, literal find/replace, right-click canvas context menus, schematic autosave/backup and per-project display settings. UI-20 added the Annotate Schematic dialog and UI-21 added KiCad-aligned connectivity ERC rules, persisted rule severities and exclusions, editable label orientation and KiCad E-format netlist export. UI-42 added Print, two-way schematic/board cross-probing (persisted toggle) and sibling project/board loading on direct open. Find next/previous, remaining ERC providers, general preferences, hotkey editing and remaining output formats remain open; reference/value back annotation landed in UI-43.

**Scope**
- ERC UI action + markers panel/navigation (using/expanding existing schematic ERC engine).
- Find/search (refs, values, nets, labels).
- Properties panel parity improvements, selection filter, status/hotkey coverage for supported actions.
- Plot/print/BOM/netlist export hooks (as supported by engines).

**Acceptance**
- ERC can run on `mesh_hand` and report navigable markers.
- Find jumps to object and centers canvas.
- No regression in save/reopen fidelity.

## Suggested implementation order (practical)

1. **M1 first** (symbol geometry + hit-testing) — required before trustworthy move/connect tool parity.
2. **M2** (move/rotate/mirror/delete) — minimum usable editor.
3. **M3** (snapping/connectivity) — real capture quality.
4. **M4** (hierarchy) — required for real projects like `mesh_hand`.
5. **M5/M6** as capability/UX expansion.

## Verification checklist per change

- `cargo check -p core -p kicad-parser -p gui`
- relevant parser/gui tests (`cargo test -p kicad-parser`, `cargo test -p gui --lib`)
- manual smoke (when possible): open `mesh_hand`, pan/zoom, select symbol, place wire/junction/label, undo/redo, save/reopen.
- confirm no unsupported KiCad nodes are dropped in imported fixtures (round-trip/source-preservation tests).
