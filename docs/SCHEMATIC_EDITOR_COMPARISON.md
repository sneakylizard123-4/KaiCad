# KaiCad Schematic Editor vs KiCad 10

This is a **current-code comparison**, not a statement of KaiCad's long-term
scope. KaiCad is pre-alpha. Its schematic workspace is an early schematic
editor with parsed symbol graphics and hit testing, project-library symbol and
power placement, recursive child-sheet editing and navigation, component
transforms/deletion/field editing with style controls, Symbol Fields Table,
find/replace, right-click context menus, geometry-derived connectivity with Net
Navigator, interactive ERC window/markers and working top-bar actions for the
documented subset; it is not yet a
general-purpose schematic capture editor comparable to KiCad 10.

For project-wide goals and file-format boundaries, see the
[KiCad parity program](TODO.md#kicad-parity-program). For the full source-tree
inventory of unported KiCad applications, engines and infrastructure, see the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md). The dependency-ordered implementation
status is in the [editor parity plan](EDITOR_PARITY_PLAN.md); M1 is complete for
its documented active-sheet subset, UI-14 is complete for the documented
library, hierarchy, connectivity/ERC and editing-polish slices, UI-15 aligns the
schematic views, status/message panels, title and Linux/non-mac keybinds with
KiCad, UI-16 adds KiCad schematic grid presets plus dock pane close buttons
and saved width/visibility, UI-17 aligns the Properties grid and Hierarchy
tree with KiCad's layout for the documented subset, and UI-18 adds working
schematic top-bar file/edit/view/inspect/tools/preferences/help actions for the
documented subset. The E Symbol Properties dialog (UI-32) follows KiCad 10's
General, Pin Functions and Embedded Files tabs and field-grid layout for the
documented subset. The Footprint Chooser (UI-33) adds a Footprint-field book
button in the Symbol Properties General tab backed by project, user and
installed KiCad footprint tables, and Preferences/Schematic Setup select
built-in, installed or editable KaiCad schematic color themes. The PCB-specific comparison is in
[PCB Editor vs KiCad 10](PCB_EDITOR_COMPARISON.md).

## How this comparison was made

The KaiCad side is based on the current `gui`, `core`, `schematic` and
`kicad-parser` implementations and tests, especially:

- `crates/gui/src/schematic.rs`: schematic document, selection/filter/search, wire commands and canvas.
- `crates/gui/src/schematic_menu.rs`: schematic menu-bar model (matching `eeschema/menubar.cpp`), View → Panels entries and standard Help menu.
- `crates/gui/src/app.rs`: menu/panel rendering, file actions, status and editor integration.
- `crates/gui/src/document.rs`: schematic loading, saving and source retention.
- `crates/kicad-parser/src/schematic.rs`: supported interchange semantics.
- `crates/schematic/src/`: netlist, graph and library-independent ERC engines.

The full source-tree inventory of unported KiCad tools, engines, formats and
shared infrastructure is in the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

The reference is the official
[KiCad 10 Schematic Editor manual](https://docs.kicad.org/10.0/en/eeschema/eeschema.html),
versioned for KiCad 10.0.8 at the time of this audit. The comparison covers
user-facing editing and related workflows; it is not an inventory of every
KiCad preference or toolbar icon. Continuous-wire and no-connect interactions
were also checked against the local KiCad source checkout at `d38a98fc41`,
especially `sch_line_wire_bus_tool.cpp` (`doDrawSegments`) and
`sch_drawing_tools.cpp` (`SingleClickPlace`), then reimplemented in Rust. The
menu bar, View → Panels entries, pane defaults and automatic Selection Filter
visibility, Search pane placement, and action labels/shortcuts were checked
against `eeschema/menubar.cpp`, `eeschema/sch_edit_frame.cpp`,
`eeschema/eeschema_settings.cpp`, `eeschema/toolbars_sch_editor.cpp`,
`common/eda_base_frame.cpp` and the shared schematic action tables at the same
commit.

> **Important distinction:** parsing, retaining or exporting an object does
> not make it editable in Studio. Likewise, an engine API is not an interactive
> editor feature until the GUI exposes it and connects the result to the right
> document. Statuses below reflect the integrated user workflow.

## What KaiCad already provides

| Area | Current KaiCad schematic editor |
|------|---------------------------------|
| Documents | Create an empty schematic and open/save the requested `.kicad_sch` file directly. |
| Navigation | Pan, pointer-centered zoom, fit the schematic canvas and zoom to selected objects. Text and label offsets scale with zoom using millimetre sizes, like KiCad. Child-sheet files load recursively; double-click a sheet symbol or click a hierarchy row to edit it, with Navigate Back/Up/Forward actions and the active sheet path shown in the worksheet title block. |
| Menus | The eight KiCad schematic menus (File, Edit, View, Place, Inspect, Tools, Preferences, Help) mirror `eeschema/menubar.cpp` and `common/eda_base_frame.cpp` at `d38a98fc41`, including File → Open Recent, Save As, Import/Export and Compare entries, Edit clipboard/selection/Find/Attributes entries, View → Panels, zoom, navigation and display toggles, Place order, Inspect markers/Simulator, Tools Variants/External Plugins, Preferences Set Language and the standard Help entries. Implemented commands are enabled with active shortcuts, including Find and Replace, Revert, File → Export → Netlist, Tools → Generate Bill of Materials, Edit attribute toggles (Exclude from Simulation/Bill of Materials/Board/Position Files, Do Not Populate), Increment Annotations From, Manage Symbol Libraries, Update Symbols from Library, Compare Symbol with Library, Bulk Edit Symbol Library Links, the Annotate Schematic dialog, Interactive Delete, Show Hidden Pins, ERC error/warning/exclusion markers with Previous/Next Marker and Exclude Marker, Schematic Setup, Preferences, Bus Syntax Help, Help links, sheet navigation, Showing Hidden Fields, symbol/power/hierarchical-label placement, child-sheet creation and sheet-pin synchronization; the rest stay visible and disabled. View → Panels lists Properties, Version Control, Search, Hierarchy Navigator, Net Navigator, Design Blocks and Remote Symbols; Properties, Search, Hierarchy Navigator and Net Navigator work in KaiCad. Page Settings edits paper size and title-block text for the active sheet file. Right-clicking the canvas selects the object under the pointer and opens a context menu with component rotate/mirror/edit/delete/net-highlight actions, object highlight/delete actions, Open Sheet for child-sheet symbols, and empty-canvas symbol/power/sheet/zoom/unselect actions. |
| Panels | One resizable KiCad-style stacked **left** dock shows, in order, **Net Navigator** (pane caption; hidden by default), **Schematic Hierarchy** (menu label Hierarchy Navigator), **Properties**, and the automatic **Selection Filter** (shown while any left docked pane is visible). There is no schematic right Appearance dock; Properties is not shared with Appearance. Search is an independent bottom pane, hidden by default. The Symbol Fields Table opens as a bottom pane; the Electrical Rules Checker opens as a window. Properties uses KiCad's caption and two-column Property/Value grid with Basic Properties, Fields and Custom Properties categories, inline field edits, `+` add rows and a right-click Field Placement and Style popup; Search filters symbols and all-sheet labels with case, whole-word, wildcard, regex and cross-sheet options, selects and centers results, and supports replace-all; Schematic Hierarchy uses KiCad-style tree rows with expand/collapse arrows, page-number labels, active-row highlight and right-click sheet actions; Net Navigator lists derived nets and toggles highlight, and runs ERC. Each stacked pane heading has a close button; the dock is resizable and its width, plus visibility for hierarchy, net navigator, properties and search, persists in project settings. A bottom message panel shows selected-object fields above the status bar. Version Control, Design Blocks, Remote Symbols and Simulator panels are missing; AUI drag/detach and panel ordering are missing. |
| Display | Show a light KiCad worksheet with grid/border/title block whose paper size and title, date, revision and company come from the active sheet file, zoom-scaled text, wires, typed thick buses and bus entries, junctions, no-connects, parsed labels, sheet graphics (polyline, rectangle, circle, sampled arc and rotated text), resolved library symbol bodies/pins (rectangle/polyline/circle/arc graphics, symbol text, pin lines/names/numbers and pin decorations), visible Reference/Value/system fields at parsed KiCad placements (position, rotation, font size and justification; toggles can reveal hidden fields and hidden symbol pins), and direct child-sheet boxes with name, file name and typed sheet-pin markers/labels. Unresolved symbols use placeholder rectangles. Canvas colors follow the selected schematic theme (KiCad Default, KiCad Classic, installed KiCad theme JSON or editable KaiCad theme), and selected objects, a highlighted derived net and filtered ERC warning/error/exclusion markers are drawn. The dot grid is one mesh across the whole viewport; it is visible at fit zoom, hides only when dots would be under 3 px apart, and Show Grid toggles it independently of the board grid. |
| Selection and inspection | Click a component's resolved body figure or visible pin geometry to select it, or select an active-sheet wire, bus, bus entry, junction, no-connect, label, sheet graphic or text note by stable UUID. Shift/Ctrl clicks add or toggle objects, Select All (`Ctrl+A`) selects enabled object types, Rectangle mode drags a box around fully enclosed geometry, and Lasso mode drags a freehand polygon that selects fully enclosed objects under the active filter. The Properties pane shows friendly KiCad captions (Symbol, Pin, Wire, Bus, Bus Entry, Net Label, Global Label, Hierarchical Label, Junction, No-Connect Flag, Text, Text Box, Line, Bezier Curve, Rectangle, Circle, Arc or N objects selected) with the Property/Value grid; pending-symbol details, label text editing, sheet-graphic text/stroke/fill/orientation/size editing and field style/position/visibility controls use the same grid and popup; the message panel summarizes the selection. The automatic Selection Filter shows KiCad's 11 checkboxes in KiCad order with KiCad tooltips: All items and Locked items; Symbols/Pins; Wires/Labels; Graphics/Images; Text/Other items; Rule Areas. All items excludes Locked items. Symbols, Wires (including buses and bus entries), Labels, Graphics (including embedded images), Text, Pins and Other items (mapped to junctions and no-connects) affect hit testing; Locked items are stored in the UI only because a lock model is not yet selectable, and Rule Areas have their own filter flag. Unresolved components fall back to placeholder bounds. Clicking the body of an unselected symbol selects the symbol; clicking one of its pins while the symbol is selected and the Pins filter is on selects the pin, showing its component, number, name, type and position in Properties and the message panel and highlighting the pin on the canvas. Deleting a selected pin does nothing. |
| Wire entry | In the explicit Wire tool, clicks build a continuous multi-segment chain with free, 90-degree or 45-degree constraints. Double-click or Enter finishes every segment in one undoable edit; Backspace removes the last fixed vertex. Select mode never adds wires. |
| Wire feedback | Preview and clicks resolve nearby pins, wire endpoints and junctions before the 1.27 mm grid, and finished chains add automatic T junctions. Shift bypasses snapping, and Esc cancels the chain before leaving Wire mode. Fixed points do not mutate document data or history. |
| Placement | Place active-sheet junctions, no-connects and local/global/hierarchical labels on the 1.27 mm grid. Label text is validated and entered in the Properties dock; placement tools remain active for repeated insertion. The No-Connect tool removes an existing marker at the snapped point or places one at an empty point. The Symbol/Power chooser reads the project `sym-lib-table` (resolving `${KIPRJMOD}` and environment variables, plus a project-directory `.kicad_sym` fallback), filters power symbols separately, selects unit/body style, embeds missing `lib_symbols`, allocates free references and places repeatably on the canvas. The child-sheet action creates a hierarchy sheet with a unique file name. |
| Component editing | In Select, dragging the currently selected active-sheet object previews its offset and commits one undoable move on release with 1.27 mm grid snap; Shift bypasses snapping, Esc cancels, and dragging elsewhere pans. Arrow keys now move a keyboard cursor crosshair (snapped to the 1.27 mm grid; `Ctrl+arrows` 10 grids, `Shift+arrows` pan 10 grids) rather than nudging the selection. `M` and `G` arm Move/Drag; the next canvas click moves the selection by the snapped delta (Shift bypasses snap). Components rotate counterclockwise/clockwise with `R`/`Shift+R` and mirror horizontally/vertically with `X`/`Y` (toolbar too), moving property placements with the body in one undoable edit. Edit attribute commands toggle Exclude from Simulation, Exclude from Bill of Materials, Exclude from Board, Exclude from Position Files and Do Not Populate for selected components in one undoable edit and persist them as preserved S-expression nodes. Edit → Align/Distribute aligns two or more selected objects (left, horizontal center, right, top, vertical center, bottom) or spaces three or more evenly (horizontally or vertically) in one undoable edit. Group Items and Ungroup Items toolbar actions create persistent `(group ...)` groups that select as a unit, and Edit → Create Array... duplicates the selection in a rows by columns grid in one undo step. |
| Property editing | Atomically edit existing Reference, Value and/or Footprint fields plus custom fields on a selected component, add fields with derived placements and remove non-core fields, with shared undo/redo; edits commit on Enter or focus loss, and `+` on the Fields/Custom Properties headers opens an inline new-field row. Change each field's visibility, font size, angle and X/Y position in the Field Placement and Style popup opened from a field row's right-click menu; rename the selected label inline and choose its orientation (0, 90, 180 or 270 degrees) as an undoable edit; edit a selected sheet text note's text, orientation and font size, and a selected shape's stroke width and fill, as undoable edits; bulk-edit Value, Footprint and custom fields in the sortable Symbol Fields Table, with CSV export; run literal replace-all over component fields and labels on all loaded sheets. Reference must be nonempty, whitespace-free and at most 64 characters; saved per-symbol and legacy instance references are rewritten together. Core fields are not invented. |
| Deletion and history | Delete selected components plus their preserved instance records (keeping `lib_symbols`) and selected active-sheet wires, buses, bus entries, sheet graphics, junctions, no-connects or labels in one undo step. Cut/Copy/Paste/Duplicate use fresh UUIDs and share the bounded 64-snapshot history with placements, transforms, field edits, sheet creation and sheet-pin synchronization. The Interactive Delete tool deletes the object clicked on the canvas until Escape or another tool is chosen. |
| Interchange | Load and save the root schematic plus recursive child-sheet files, updating `Sheetname`/`Sheetfile`, typed sheet pins, roots, direct children and generated `lib_symbols` while preserving unknown source nodes. This is not full semantic coverage (buses, bus aliases, bus entries and sheet polyline/Bezier/rectangle/circle/arc/text/text-box/image graphics are typed; tables and instance paths stay preserved). Repeated references to one child file load as separate sheet instances with deterministic cloned object IDs; bundle export writes the shared child file once. Saving over an existing schematic writes a sibling `.bak` file; dirty edits write a deterministic hidden `.autosave.kicad_sch` snapshot that is removed after a successful save. |
| Supporting engines | Deterministic geometry-derived connectivity links pins, wires, junctions, labels, power symbols and sheet pins into nets. A netlist adapter feeds the existing netlist/ERC engine; Studio's Net Navigator, highlighting, ERC window and markers use the derived connectivity. Derived nets cover the modeled pin/wire/label subset and feed 30 KiCad-keyed connectivity ERC rules, including the pin-conflict matrix, driver checks, bus-label exclusion, alias-aware vector/group bus member expansion, conflicting bus label names, bus definition/bus-to-bus/bus-to-net conflicts, `net_not_bus_member`, dangling directive labels and `undefined_netclass`. Global and power bus labels share member nets across sheets, local and hierarchical bus labels use sheet scope, and unfolded bus entries connect matching wire labels. Directive labels and rule areas are modeled; `derive_class_assignments` resolves net and component classes from rule-area borders, anchors and component-class properties against project `net_settings` class names. |

These features are a starting point. They do not yet form a complete
place–connect–annotate–check–transfer-to-PCB workflow.

## Missing or partial editor features

Legend: **Partial** means that only a limited workflow or a lower-level engine
exists. **Missing** means the Studio schematic editor does not expose the
capability.

### 1. Fundamental schematic editing

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|-----------------------------|
| Object selection | **Partial** | Click and Shift/Ctrl additive/toggle selection exist for active-sheet components (using parsed body/pin geometry with placeholder fallback), wires, junctions, no-connects and labels, with stable-UUID identity and highlighting. Rectangle and freehand lasso selection enclose fully bounded objects and Select All uses the automatic Selection Filter. Pins of the selected symbol can be selected when the Pins filter is on. |
| Move, drag and transform | **Partial** | Pointer drag moves the currently selected active-sheet object with 1.27 mm grid snap (Shift bypasses snap), live preview, Esc cancel and one undoable commit; `M`/`G` arm click-to-move by the snapped delta (the API also moves selections); arrow keys move a keyboard cursor crosshair instead of scripting an object nudge; multi-object selection/move/delete and components' CCW/CW rotation and horizontal/vertical mirror work with property placements transformed in one atomic edit. Field X/Y, angle, font size and visibility are editable. Pointer drag and `G` connected drag move selected objects with grid snap and one undo step; connected drag also moves wire ends and attached markers, labels, junctions and bus entries at selected pin or wire points, while `M` move keeps wires in place. Selected wire vertices and whole wire segments drag directly with live preview and grid snap, moving attached wire ends, markers and junctions on commit. Direct pointer dragging of individual fields and pin drag semantics are missing. |
| Property editing | **Partial** | Existing component Reference/Value/Footprint fields and general/custom fields can be edited atomically in the inspector, including custom-field add/remove, derived placements and instance reference rewriting on save. Field visibility, position, rotation and font size are editable per component, label names and orientations and sheet name/file are editable through creation, and Symbol Fields Table edits Value/Footprint in bulk. Wire start/end X/Y coordinates edit in Properties. The KiCad-style E Symbol Properties dialog (UI-32) edits fields in a Name/Value/Show/Show Name/H Align/V Align/Italic/Bold grid with add/up/down/delete custom rows, plus unit/body style, angle, mirror, pin visibility, five exclusion attributes, a Pin Functions table and an Embedded Files placeholder, all in one undo step; every field row in Properties has a Show checkbox. The General-tab Footprint row shows a library book button while selected that opens a Footprint Chooser with search/wildcards, library list, pin-count and `ki_fp_filters` filters, metadata and a multi-layer preview (copper, mask, paste, silkscreen, fabrication, courtyard and user layers, plated and non-plated drills and visible texts), applying the chosen `Library:Name` into the open dialog for atomic OK/undo. Show Name/Italic/Bold flags and existing custom-field renaming edit in the dialog and persist through save/reopen; Edit Symbol/Edit Library Symbol/Simulation Model show not-implemented notices, and general wire-style, junction/no-connect/sheet property dialogs, general field justification edits outside the dialog and multi-object property editing are missing. |
| Deletion and clipboard operations | **Partial** | Selected components and active-sheet wires, junctions, no-connects and labels can be deleted, moved or copied together. Cut/Copy/Paste/Duplicate create fresh deterministic UUIDs in one undo step, including preserved S-expression UUIDs. Sheet objects and richer format-preserving clipboard exchange remain absent. |
| Complete undo/redo | **Partial** | Supported placements, deletions, transforms and Reference/Value/Footprint edits share a bounded document history; a complete wire chain is one undoable compound edit. Other object types and compound commands are not yet covered. |
| Symbols | **Partial** | Imported components are represented, and project `sym-lib-table` libraries open in a filtered chooser with unit/body-style selection, deterministic free references, embedded `lib_symbols` and repeatable placement. KiCad's installed default symbol libraries are included automatically as read-only defaults (lazy chooser index, symbol definitions loaded on demand); project libraries shadow same-named defaults. Preferences → Manage Symbol Libraries edits the project table; Tools → Update Symbols from Library, Inspect → Compare Symbol with Library and Tools → Bulk Edit Symbol Library Links update/compare links and embedded definitions. Symbol `extends` inheritance and alternate pins are parsed; global/system library table editing, user/third-party global libraries, symbol editor/swap and derived-symbol authoring are missing. |
| Symbol fields | **Partial** | Existing Reference, Value, Footprint and custom fields are editable or removable with save/reopen preservation, including placement rotation/font/justification round-trip for generated fields and instance reference rewriting. Parsed placement is rendered, moves/rotates/mirrors with component transforms, and field visibility/size/angle/X/Y can be edited; each field row in Properties and the KiCad-style E Symbol Properties dialog has a Show checkbox, the dialog adds/reorders/removes custom fields and edits H/V alignment, visible custom fields render with the field color, hidden fields stay hidden unless View → Show Hidden Fields is on (then drawn in the hidden-field color), and newly added custom fields get a placement. The dialog edits Show Name/Italic/Bold style flags and renames existing custom fields. Autoplace, field tables per symbol and general justification controls outside the dialog are missing. |
| Annotation | **Partial** | Tools → Annotate Schematic opens a dialog with Entire schematic/Current sheet/Selection scope, X/Y sorting, keep/reset existing annotations, Regroup symbol units, first-free-after start and sheet × 100/sheet × 1000 numbering, a message area and Clear Annotation/Annotate/Close actions; edits are one undo step, options persist in project settings, and sheet-based numbering uses explicit sheet page numbers. Reused-sheet instance numbering works through per-path tables; back annotation and manual per-symbol annotation controls are missing. |
| Symbol Fields Table | **Partial** | A bottom Symbol Fields Table lists every symbol with Reference, Library, Value, Footprint, every custom field and owning sheet, applies Value/Footprint/custom-field edits in one undoable edit, sorts by any column, groups rows by any field, library or sheet, shows or hides columns with the Columns menu, keeps edits in a persistent buffer and exports CSV. Per-symbol field selection and variant-aware tables are missing. |
| Groups and alignment | **Partial** | Edit → Align/Distribute aligns selected objects to their shared bounds (left, horizontal center, right, top, vertical center, bottom) and distributes three or more objects evenly along either axis, each in one undoable edit. Persistent groups and object-array convenience workflows are missing. |

KiCad's
[schematic editing tools](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-editing-operations),
[object properties](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#editing-object-properties),
[symbol workflows](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#working-with-symbols)
and [annotation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#reference-designators-and-symbol-annotation)
are the reference areas for this group.

### 2. Drawing, connectivity and electrical meaning

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|-----------------------------|
| Wire drawing | **Partial** | Continuous multi-segment preview, double-click/Enter finish, Backspace point removal, one-step chain commit, free/90-degree/45-degree line modes, nearby pin/wire-endpoint/junction snapping and Shift grid override exist. Selected wire start/end points edit in Properties, selected wire vertices drag with live preview, connected drag moves shared wire endpoints with selected pins/labels/markers in one undo step, Split Wire Here splits the selected wire into two same-style pieces, 45° Dogleg Here inserts a 45-degree plus orthogonal elbow, and automatic junctions normalize after edits. Selected wire segments drag as one piece with live preview, moving both endpoints and attached objects and normalizing junctions. New automatic and manual junctions split crossed wires into same-style pieces, as KiCad does; multi-bend routing and attached-wire live preview remain missing. |
| Connection-aware editing | **Partial** | Wire clicks resolve nearby pins, wire endpoints and junctions before the 1.27 mm grid, finished chains create automatic T junctions and Shift bypasses snapping. Derived connectivity drives Net Navigator selection, wire/label/pin highlighting and ERC markers. Pointer/`G` connected drag keeps attached wire ends and markers/labels/junctions/no-connects/bus entries attached and normalizes automatic junctions; `M` move leaves wires in place. Wire vertex drag and whole-segment drag move attached wire endpoints, labels, junctions, no-connects and bus entries at the moved points; split and 45-degree dogleg edits normalize junctions, and new junctions break crossed wires into pieces. Drag-net collision handling and bus/shape connectivity are missing. |
| Junctions and no-connects | **Partial** | Root-sheet junctions and no-connects can be placed, selected and deleted on the 1.27 mm grid; finished wire chains automatically insert T junctions and the No-Connect tool toggles an existing marker. Automatic junctions are added or removed after wire placement, endpoint edits, wire/no-connect deletion, no-connect placement/removal, wire/connected moves and wire vertex/segment drags; manual junctions and user-deleted junction points stay preserved. New automatic and manual junctions split crossed wires into same-style pieces; hierarchy junction maintenance and junction property editing are missing. |
| Labels | **Partial** | Local, global and hierarchical labels can be named, placed, selected, renamed, replaced and deleted on the active sheet. Directive labels and legacy netclass flags parse, render and round-trip; directive labels can be placed, selected, moved, copied/pasted, deleted and edited for net/component class fields, and floating directives report a dangling-label ERC finding. Hierarchical labels synchronize to sheet pins. General label property dialogs and extra directive field editing are missing. |
| Power symbols | **Partial** | Power-flagged library symbols have a dedicated filtered chooser, hidden references, visible value names, embedded definitions and deterministic `#PWR01` references; derived connectivity treats power-symbol values as global power nets. Hidden power pins and full KiCad power-flag semantics are incomplete. |
| Buses | **Partial** | Bus lines and wire-to-bus entries have typed models, parse/export round-trip, render on the canvas, and the `B` Bus tool creates continuous undoable bus chains; the `Z` and Draw Lines (`I`) tools place wire-to-bus entries and sheet lines. Buses and entries can be selected, moved, copied/pasted and deleted; the Properties pane shows their geometry. Bus labels are excluded from signal nets and expand vector/group members for connectivity/ERC (`net_not_bus_member`, conflicting bus labels via `multiple_net_names`) and wires ending at entries are not dangling. Bus aliases expand inside group/prefix expressions (`{USB}`, `USB1{USB}`); `C` or the bus context menu opens Unfold from Bus and the next canvas click places a bus entry, wire and local label in one undo step and continues wiring. Preferences/Schematic Setup has a Bus Alias Definitions editor and Bus Syntax Help documents aliases. Derived nets synthesize bus members with global/power cross-sheet scope or local/hierarchical sheet scope. Bus ERC adds `bus_definition_conflict`, `bus_to_bus_conflict` and `bus_to_net_conflict`. |
| Sheet graphics and text | **Partial** | Sheet polyline, Bezier curve, rectangle, circle, arc, text, text box, table and embedded PNG image objects parse, render with stroke width/fill and rotation, and export with preserved styles/effects. Undoable document APIs place them, and GUI tools draw lines (`I`), rectangles, circles, start/end/midpoint arcs, text (`T`), text boxes (two clicks with text from Properties), four-point cubic Bezier curves and tables (one click places a 2 by 2 table); placed graphics can be selected, moved, copied/pasted, deleted and edited in Properties (stroke width, fill, text, table cells as tab-separated rows, rotation, font size, and image scale). Place → Place Images opens a PNG picker, base64-embeds the file, places it at the page centre, selects it and renders it at 300 DPI with its texture cached; Delete removes it and Cut/Copy/Paste/Duplicate move it. Ellipses and full graphic tool dialogs remain missing; sheet rule areas have their own placement/editing flow. |
| Net and component classes | **Partial** | Directive labels (`DirectiveLabel`, legacy `netclass_flag`) and rule areas (`RuleArea` with polygon points, stroke, fill and preserved exclude/DNP flags) parse, write and round-trip. GUI tools place, select, move, copy/paste, delete and edit directive class fields and rule-area attributes, with visibility and selection-filter controls. `schematic::derive_class_assignments` assigns net classes from directives and rule-area borders to covered wires/nets, and component classes from directives, rule-area coverage and `Component Class` symbol properties; ERC `undefined_netclass` compares referenced classes with project `net_settings` names and its GUI uses the loaded project table. The Net Navigator adds an expandable class-assignment inspector that lists nets and symbols with derived net/component classes and selects or highlights them on click. Missing: explicit precedence/override editing, class-driven colors/DRC, rule-area circle/arc shapes, rule-area effects on BOM/board/simulation beyond stored flags, and schematic-to-PCB netclass transfer. |
| Accurate symbol graphics and pins | **Partial** | Resolved symbols render rectangle/polyline/circle/arc body graphics, symbol text, pin lines, pin names/numbers, pin decorations (inverted, clock, low/edge variants, non-logic) from parsed library symbols and nested unit/body-style context; selection hit testing uses resolved body figures and visible pin geometry with placeholder fallback for unresolved symbols. Bezier symbol graphics, exact KiCad pin-decoration geometry, hidden power pins and unconnected-pin markers are incomplete. |
| Drawing objects | **Partial** | Sheet lines, Bezier curves, rectangles, circles, arcs, text notes, text boxes, text tables, embedded PNG images, polygonal rule areas and persistent groups can be created, selected, moved, copied/pasted, deleted and styled; Edit → Create Array... repeats the selection in a grid. Ellipses are not part of the KiCad 10 format (they are a KiCad 11 addition), so they are intentionally absent. |
| Net derived from canvas geometry | **Partial** | Deterministic geometry connectivity derives nets from component pins, wires, junctions, labels, power symbols and sheet pins, and adapts them to the existing netlist/ERC engine. Studio lists nets, highlights a selected net and runs ERC with markers. Bus aliases, vector/group member normalization, unfolding labels and bus-net synthesis are implemented; netclass-aware naming and full KiCad anchor/name priority rules remain incomplete. |
| Net design rules | **Missing** | Net-class definitions are not connected to board constraints or a schematic-to-PCB rule transfer workflow. |

See KiCad's sections on
[wires and electrical connections](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#electrical-connections),
[buses](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#buses),
[power symbols](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#power-symbols),
[net classes](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-netclasses)
and [graphics](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#graphics_and_text).

### 3. Hierarchy and reusable design

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Multi-sheet editing | **Partial** | Recursive child-sheet files load and save; the active sheet owns edits, and users switch sheets by hierarchy clicks or double-clicking a sheet symbol with Back/Up/Forward navigation and breadcrumb path display. New child sheets have unique files, and sheet pins synchronize with hierarchical labels. Hierarchy row context actions open Sheet Properties (name, file, position, size and a per-pin list where each sheet pin's name, electrical type and X/Y position can be edited in the same undo step), rename a child sheet, delete a child sheet and its descendants after confirmation, and move child sheets up or down among siblings; these edits are undoable and persist through save/reopen, and child files on disk are kept on delete. Add Child Sheet uses the clicked row as its parent, the root row adds a top-level sheet under the root, and dragging a row onto a sibling reorders child sheets. Child sheet page numbers save and load through `(instances ...)`, and Edit → Edit Sheet Page Number or the Hierarchy context menu sets or clears them with undo; explicit pages feed hierarchy labels and sheet-based annotation numbering. Reused-sheet instance reference tables, leading-slash page numbering and full KiCad sheet property dialogs are missing. |
| Hierarchy navigator | **Partial** | The Schematic Hierarchy pane (View → Panels → Hierarchy Navigator, `Ctrl+H`) renders KiCad-style tree rows with expand/collapse arrows, grey/blue circle icons, bold active row, `name (page N)` labels (DFS page order), click-to-switch sheets and magenta net-highlighted sheets; right-click offers Add Child Sheet, Add Top-Level Sheet on the root row, Sync Sheet Pins, Edit Sheet Page Number..., Sheet Properties..., Rename Sheet..., Move Up, Move Down, Delete Sheet, Expand All and Collapse All. Dragging a row onto a sibling reorders child sheets. The active path appears in the worksheet title block. Persisted collapse state and used-once/reused-sheet trees are missing. |
| Sheet connections | **Partial** | Typed sheet pins render and persist; hierarchical labels can be placed and synchronize into child-sheet pins, preserving matching pin placement while adding stock positions and removing stale pins. Individual pin name/type/X/Y edits persist through Sheet Properties and save/reopen; adding or removing pins, global-label navigation across sheets and KiCad's full pin dialogs are missing. |
| Sheet settings | **Partial** | Page Settings edits the active sheet file's paper size (KiCad paper presets with portrait orientation) and title, date, revision, company and Comments 1 through 9 in one undoable edit; comments round-trip and the worksheet draws the chosen paper size, fields and first four comments. Per-sheet presentation controls are missing. |
| Reusable design blocks | **Missing** | No design-block browser, creation, update or placement workflow. |
| Assembly/design variants | **Missing** | No variant definitions, per-symbol field/population overrides, DNP view or variant-aware outputs. |

KiCad 10 supports flat, simple and complex hierarchy in its
[multiple-sheet editor workflow](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#hierarchical-schematics),
plus [design blocks](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-design-blocks)
and [design variants](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-design-variants).
Source retention for hierarchical constructs is not equivalent to these editor
workflows.

### 4. Checking, inspection and PCB integration

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Interactive ERC | **Partial** | Studio's Electrical Rules Checker runs 30 geometry-derived checks with KiCad rule IDs and default severities, opens a results window with severity text and go-to-sheet links, and draws warning/error markers on the active sheet. Rules cover missing pin connections and drivers, the KiCad 12×12 pin conflict matrix, no-connect conflicts and dangling markers, dangling/multiple-wire/isolated/similar/same-name labels and power labels, wire endpoints, unannotated and duplicate references, duplicate sheet names, empty labels/power values, field-name whitespace, wired implicit power, off-grid endpoints and ground pins outside a ground net. Alias-aware bus member checks add `bus_definition_conflict`, `bus_to_bus_conflict`, `bus_to_net_conflict` and `net_not_bus_member`; directive checks add dangling directive labels and project-aware `undefined_netclass`. Error/warning/exclusion display filters persist, markers can be navigated with Previous/Next Marker, Exclude Marker persists marker exclusions, and Schematic Setup/Preferences edit each rule severity (Default, Warning, Error or Ignore) under project settings. KiCad embedded-symbol/library mismatch and simulation-model rules, complete rule-area semantic checks, name-priority edge cases, excluded-marker comments and a full ERC-provider configuration dialog are missing. | Pin-conflict rules | **Partial** | The KiCad default 12×12 electrical pin conflict matrix, signal/power driver rules and per-rule severity overrides are implemented; pin-function rules, a user-editable conflict matrix and exclusion comments are missing. |
| Find and search | **Partial** | Edit → Find (`Ctrl+F`) opens and focuses the Search bottom pane (also `Ctrl+G`), which filters symbols (all fields, including hidden ones) and labels on all loaded sheets, with Match case, Whole words, Wildcards, Regex and All sheets options. Enter or clicking a result selects it, switches to the owning sheet and centers the canvas. Find Next (`F3`) and Find Previous (`Shift+F3`) cycle matches. Find and Replace performs literal replace-all over component fields and labels on all loaded sheets. Metadata-only properties and replacement regular expressions are missing. |
| Net inspection | **Partial** | Net Navigator lists derived nets with pin counts, toggles highlighting of wires, labels and pins on the canvas, and clears the highlight. Connected-pin inspection details, cross-sheet net tracing and persistent highlight settings beyond the per-project toggle are limited. |
| Footprint assignment | **Partial** | The Symbol Properties General-tab Footprint book button opens a searchable Footprint Chooser backed by project `fp-lib-table`, user global and installed KiCad footprint tables (including `Table` includes and `${KIPRJMOD}`/environment expansion, project shadowing, lazy metadata/multi-layer preview, KiCad numbered-pad pin count and symbol `ki_fp_filters`). Search accepts wildcard/substring terms, pin-count and footprint-filter checkboxes filter the list, and choosing a footprint writes only the Footprint field of the still-open dialog for atomic OK/undo. A standalone Assign Footprints/CvPcb-style batch tool, auto-association/equ files and footprint library management/editor are missing. |
| Update PCB from schematic | **Partial** | Tools → Update PCB from Schematic... (`F8`) updates the project board from the derived netlist. Board footprints match schematic symbols by reference designator; missing footprints are created from the `Footprint` field through the project/user/stock footprint catalog on a 10 mm grid, existing footprints keep placement while Value and changed footprint geometry update, and managed pad nets are cleared and reassigned from schematic nets with name-matched board nets. Symbols excluded from the board are skipped; missing library footprints, symbols without a footprint field, unmatched pins and board footprints without a symbol are reported. Changes are one undoable board edit that stays unsaved until the board is saved. There is no options/removal-preview dialog, extra footprints are not deleted, symbols link by reference rather than stable UUID, and design constraints/classes are not transferred. |
| Back annotation | **Missing** | No controlled update of schematic references/fields from PCB edits. |
| Cross-probing | **Missing** | No symbol/footprint, pin/pad or net synchronization and highlighting between schematic, PCB and 3D views. |
| Unified project | **Missing** | Schematic and board are independent in-memory documents; loading a schematic does not load its corresponding project and PCB. |

KiCad's [inspection](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#inspecting-a-schematic),
[ERC](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#erc),
[footprint assignment](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#assigning-footprints)
and [forward/back annotation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-to-pcb)
describe the missing end-to-end workflow. Tools → Switch to PCB Editor opens the
project board, a sibling `.kicad_pcb` or a new blank board instead of reporting a
schematic-only build. Tools → Update PCB from Schematic... (`F8`) transfers
supported netlist data into that board; KaiCad's launcher changes documents and
still has no project-level back annotation or cross-probing.

### 5. Libraries, outputs and configuration

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Symbol library browser/manager | **Partial** | Project `sym-lib-table` libraries and project-directory `.kicad_sym` files load into a searchable symbol/power chooser with library warnings. KiCad's installed default symbol library table is discovered automatically as read-only defaults; project libraries shadow same-named defaults. Preferences → Manage Symbol Libraries edits the project table with validation, status and `${KIPRJMOD}` substitution. Global/system library table editing, user/third-party global libraries, the symbol editor, footprint links and a full symbol library manager are missing. |
| Symbol editor | **Missing** | No graphical symbol/pin/field creation, body-style/unit editing, derived symbols or symbol validation UI. |
| Library synchronization | **Partial** | Compare Symbol with Library reports component field and embedded-symbol differences with KiCad missing/disabled/removed messages; Update Symbols from Library applies embedded definitions and optional Value/Footprint updates; Bulk Edit Symbol Library Links remaps links and embedded definitions atomically. Footprint-library synchronization and full symbol-editor exchange are missing. |
| Simulation | **Missing** | No ngspice integration, simulation model assignment, SPICE directives, analyses, probes or result views. |
| Printing and plotting | **Partial** | File → Plot opens a dialog and writes the current sheet to SVG or PDF: frame and title block, child-sheet symbols and pins, components (graphics, pins, fields, placeholders), sheet graphics (polyline, Bezier, rectangle, circle, arc, text, text box, table, embedded PNG in SVG), directive labels, rule areas, buses, bus entries, wires, junctions, no-connects and labels. PDF draws a placeholder box instead of an embedded image. Print workflow, HPGL/PostScript output, bundle plotting of all sheets and KiCad re-open visual verification are missing. |
| Compare | **Partial** | File → Compare Schematic with File and with Local History open a summary window with added/removed symbols and sheets, changed component fields, and count differences for sheets, symbols, wires, labels, junctions and no-connects. Local History lists Git snapshots and can compare the selected snapshot file with the current schematic. No graphical side-by-side diff, and Netlist/SDF comparison remains absent. |
| Bill of materials | **Partial** | Tools → Generate Bill of Materials writes a CSV of Reference, Value, Footprint, Library, Sheet and `Do Not Populate`, skipping components excluded from the BOM. Custom column sets, grouping and variant-aware output are missing. |
| Netlist output | **Partial** | Geometry-derived connectivity feeds the netlist adapter; File → Export → Netlist writes a KiCad S-expression netlist to a chosen `.net` file. Third-party formats and full geometry coverage remain missing. |
| Studio import formats | **Partial** | Studio accepts only `.kicad_sch`. Legacy KiCad, Altium, EAGLE, LTspice, PADS Logic, CADSTAR, gEDA/Lepton and EasyEDA schematic import workflows are absent. |
| Grid, snapping and units | **Partial** | A visible schematic grid cycles through KiCad's 100/50/25/10 mil presets (default 1.27 mm) with `N`/`Shift+N`; the selected pitch drives canvas grid drawing, placement, wire preview/commit, pointer drag, keyboard-cursor steps and the status bar `grid`/unit fields. Pan/zoom, pointer coordinates, mm/mils units, Shift override and zoom-to-selection exist; wire entry and drag snap to nearby pins, wire endpoints and junctions before the grid. Grid pitch persists under project `kaicad` settings. Custom/user grid pitches, grid overrides, general object/geometry snapping, polar/crosshair options and configurable page size are missing. |
| Preferences and shortcuts | **Partial** | A Preferences window and Schematic Setup window share a Color theme section (KiCad Default/Classic, discovered installed KiCad themes shown read-only, editable KaiCad themes saved under the user config `colors` folder, auto-saving color pickers and New Theme...) plus grid-preset, units, hidden fields, hidden pins, net highlight, override locks and ERC marker visibility controls; changes and the selected `kaicad.schematic_theme` persist in project settings. Linux/non-mac defaults are used: `Ctrl+Y` Redo (`Ctrl+Shift+Z` unbound), `F5` Refresh, `F1`/`F2` Zoom In/Out at Cursor, `F4` Center on Cursor, `Home` Zoom to Fit, `Ctrl+Home` Zoom to All Objects, `Ctrl+F` Find, `Ctrl+G` Search pane, `Ctrl+H` Hierarchy pane, `Ctrl+Alt+F` Find and Replace, `F3`/`Shift+F3` Find Next/Previous, `Ctrl+U` Switch Units, `Space` Reset Local Coordinates, `Shift+Space` line mode, `` ` ``/`~` Highlight/Clear Net, `N`/`Shift+N` next/previous grid, `Alt+Backspace` Leave Sheet, `Alt+Up` Navigate Up, `Alt+Left`/`Alt+Right` history, `PgUp`/`PgDn` sheet navigation, arrow keyboard cursor with 10× modifiers, letter tool keys (`A`/`P`/`W`/`J`/`Q`/`L`/`Ctrl+L`/`H`/`S`), edit/autoplace (`E`/`U`/`V`/`F`/`O`), transforms (`R`/`Shift+R`/`X`/`Y`), `M`/`G` click-to-move, and `Ctrl+Shift+C` Copy as Text. Help → List Hotkeys lists supported active shortcuts. ERC rule severities (Default, Warning, Error or Ignore) are editable in the shared Preferences/Schematic Setup controls and persist per project. Toolbars, mouse behavior, annotation style presets, global/system library table editing and a hotkey editor are missing; E opens the Symbol Properties dialog, U/V/F focus Properties, and some unsupported tool keys are notices; modal U/V/F dialogs are missing. |
| File browser and project settings | **Partial** | Native OS file dialogs and a launcher `ProjectBundle` Project Files tree exist. Schematic display settings (schematic color theme, grid, units, hidden fields, hidden pins, net highlight, ERC error/warning/exclusion marker visibility, ERC rule severity overrides, persistent marker exclusions and dock pane visibility/width) and Annotate Schematic dialog options persist under the `kaicad` key of `.kicad_pro`; saving keeps one sibling `.bak` backup and dirty edits write a deterministic autosave snapshot that is cleared on save. Preferences/Schematic Setup edit display options, schematic color theme and ERC rule severities; general project settings, global library table editing and a crash-recovery dialog are missing. |

Reference areas in KiCad's manual include
[symbol libraries and editing](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#symbols-and-symbol-libraries),
[output generation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#generating-outputs),
[simulation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#simulator)
and [advanced topics](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#advanced).
The available Studio import-format workflow should also be contrasted with
KiCad's [schematic importers](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#importing-schematics).

### 6. Menus, panels and context menus

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|-----------------------------|
| Menu bar | **Partial** | The eight KiCad schematic top-level menus mirror `eeschema/menubar.cpp` and the standard Help menu from `common/eda_base_frame.cpp`, including Open Recent (session-local), Save As, Import/Export, Attributes, Variants, External Plugins and Set Language submenus. Implemented actions and commands are enabled with active shortcuts, including Save As/Quit, Revert, Copy as Text, clipboard/Delete, Select All/Unselect All, Find, Find and Replace, Previous/Next Sheet, Zoom to Selected Objects, Show Hidden Fields/Pins, ERC display filters, marker navigation and marker exclusion, sheet navigation, symbol/power/hierarchical-label placement, sheet creation/pin sync, KiCad netlist export, CSV BOM generation, component attribute toggles, annotation increment, Manage Symbol Libraries, Update Symbols from Library, Compare Symbol with Library, Bulk Edit Symbol Library Links, Compare Schematic with File, Compare Schematic with Local History, the Annotate Schematic dialog, interactive delete, Schematic Setup, Preferences, Bus Syntax Help, Help links, net highlight, List Hotkeys, About, Plot and Update PCB from Schematic; the rest stay visible and disabled. Still disabled: file import and remaining export actions, page/print, bus/line/arc/text/graphics tools, back annotation, calculator/tools dialogs, variant add/remove, plugins, language, symbol editor and legacy remapping entries. Menus cannot be configured. |
| Canvas and object context menus | **Partial** | Right-click selects the object under the pointer and opens a menu with component rotate/mirror/edit fields/highlight net/delete, object highlight/delete, child-sheet open, and empty-canvas place symbol/power, add child sheet, zoom-to-fit and unselect actions. Context-specific submenus, pin actions, sheet-pin actions and custom menu editing are missing. |
| Dock panels | **Partial** | One resizable stacked left dock holds Net Navigator (hidden by default), Schematic Hierarchy, Properties and automatic Selection Filter in KiCad order; each stacked heading has a close button and the dock width and pane visibility persist. Search (bottom pane, hidden by default, persisted visibility), the bottom Symbol Fields Table, the ERC results window and a bottom selected-object message panel work. The schematic has no right Appearance/Properties dock, and the top toolbar has Current variant (Default, separator, Add New Design Variant notice), hidden IPC/Scripting when no plugins exist, and Override locks (checkbox). Version Control, Design Blocks, Remote Symbols and Simulator panels are missing; AUI drag/detach and panel ordering are missing. |
| Search panel depth | **Partial** | Filters symbols (all fields, including hidden ones) and labels on every loaded sheet, with Match case, Whole words, Wildcards, Regex and All sheets options; selects the owning sheet and centers the result, and offers literal Replace All for component fields and label names. There are no per-type tabs, hidden-field or metadata only options, and replacement regular expressions are missing. |
| Message and status bar | **Partial** | A bottom message panel above the status bar shows selected-object details (Reference/Value/Footprint/Library for a symbol, Start/End for a wire, net name for a label, position for junctions/no-connects, or item count). The KiCad-style status bar shows `Z`, `X`/`Y`, `dx`/`dy`/`dist` relative to a local origin (`Space` resets), `grid <value>` in the current units plus the `mm`/`mils` field, notice, `Constraints` and a `Schematic Editor` pill. The window title uses dirty `*`, file stem, active child-sheet name, `[Unsaved]` and ` — Schematic Editor`. Net-class details and configurable status fields are missing. |
| Menu, toolbar and hotkey customization | **Missing** | Toolbars and menus are fixed, and there is no preferences dialog or hotkey editor. |

KiCad's [Search panel](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#search_panel),
[net navigator](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#net_navigator),
[Properties Manager](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#editing-object-properties)
and [selection filter](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#selection)
are the reference areas for the panels. The manual's "The Schematic Editor User
Interface" section describes the KiCad dock layout and the Actions Reference
lists the native menu commands and default hotkeys.

### Keyboard workflow

KaiCad now follows KiCad's Linux/non-mac defaults for its supported schematic
commands. Shared commands are `Ctrl+N`, `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S` and
`Ctrl+Q`, `Ctrl+Z` undo, `Ctrl+Y` redo (`Ctrl+Shift+Z` is consumed as unbound),
`Ctrl+Shift+A` Unselect All, `Ctrl+A` Select All, `Ctrl+Shift+C` Copy as Text,
and `Ctrl+Shift+V` Paste Special (notice). View and navigation keys are `F5`
Refresh, `F1`/`F2` Zoom In/Out at Cursor, `F4` Center on Cursor, `Home` Zoom to
Fit, `Ctrl+Home` Zoom to All Objects, `Ctrl+F` Find, `Ctrl+G` Search pane,
`Ctrl+H` Hierarchy pane, `Ctrl+Alt+F` Find and Replace, `F3`/`Shift+F3` Find Next/Previous,
`Ctrl+Shift+F3` Find Next Marker (notice), `Ctrl+U` Switch Units, `Space` Reset
Local Coordinates, `Shift+Space` line mode cycle, `N`/`Shift+N` next/previous
grid (KiCad 100/50/25/10 mil presets), `` ` `` Highlight Net, `~` Clear Net
Highlighting, `Alt+Backspace` Leave Sheet, `Alt+Up` Navigate Up,
`Alt+Left`/`Alt+Right` navigation history, `PgUp`/`PgDn` Previous/Next Sheet,
`F8` Update PCB from Schematic, and arrows that move a snapped keyboard cursor (`Ctrl+arrows` 10 grids,
`Shift+arrows` pan 10 grids). Editing uses `E` Properties focus, `U`/`V`/`F`
focus Reference/Value/Footprint in Properties (E opens the Symbol Properties dialog; U/V/F modal dialogs are not implemented), `O`
simplified autoplace, `M`/`G` armed click-to-move, `R`/`Shift+R` rotate, `X`/`Y`
mirror, `Delete`/`Backspace` delete (or remove a fixed wire vertex),
`Enter`/`End` finish a wire, and `Esc` cancels a drag, move, pending wire,
tool or selection, then clears net highlighting. Tools use `A`/`P`
symbol/power chooser, `W` Wire, `J` Junction, `Q` No-Connect, `L`/`Ctrl+L`
Local/Global Label, `H` Hierarchical Label, `S` child sheet, and
`B` selects Bus, `I` Draw Lines, `Z` Wire-to-Bus Entries and `T` text notes via Properties; `C` (Unfold from Bus) opens the member chooser and the next canvas click places a bus entry, wire and local label and continues wiring; rectangle, circle and arc tools are available from the toolbar/menus. Dragging a selected object
with the primary pointer moves it with the active grid snap (Shift bypasses
snap). Shortcuts are disabled while text input owns the keyboard, and
`Help → List Hotkeys` lists supported actions/commands with active shortcuts.
Still missing or approximate: AUI panel drag/detach and ordering,
remaining graphic tools, tables, explicit class precedence/override editing and schematic-to-PCB class transfer, modal object property dialogs,
custom/unlisted
schematic grid pitches and grid overrides, connected-pin net-item navigation
(`Tab`/`Shift+Tab`), select node/expand connection shortcuts, back annotation,
preference commands and hotkey customization.
See KiCad's
[hotkey reference](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#hotkeys).

## Highest-priority gaps for a usable editor

The order below favors a usable engineering loop over isolated toolbar parity.
It is a recommendation, not a committed schedule.

1. **Connectivity-preserving editing and capture depth.** The editor supports
   active-sheet selection, multi-select, rectangle and lasso selection, clipboard and
   duplicate, pointer drag and M/G click-move/rotate/mirror/delete, atomic component/custom/
   label field editing, per-field Show checkboxes, the KiCad-style E Symbol Properties dialog,
   field visibility/style/position controls, Symbol Fields
   Table Value/Footprint/custom-field updates, sorting and CSV export, snapping and automatic junctions for new
   wires, dialog-based reference annotation, Find/Replace and zoom-to-selection.
   Next add attached-wire drag previews, pin
   selection, sheet actions and general wire/label/sheet property dialogs.
2. **Remaining symbol and graphics depth.** Project-library symbol/power
   selection with units and body styles works, along with the project library
   table manager, update/compare and bulk link editing, and annotation dialog
   scope/order/numbering controls; add a symbol editor, global/system discovery,
   library synchronization refinements, back annotation,
   Bezier symbol graphics and exact pin-decoration geometry.
3. **Complete connectivity tools.** Geometry-derived nets, highlight, Net
   Navigator, the KiCad pin-conflict matrix, rule severities, persistent
   exclusions and ERC markers work over the modeled subset; bus aliases expand
   members, unfolding creates entry/wire/label placements, and derived nets
   synthesize bus-member nets with bus-aware ERC rules; bus-entry, graphic,
   directive-label and rule-area tools are interactive. Add explicit class precedence and
   schematic-to-PCB class transfer, complete rule-area semantics, connectivity-aware junction
   maintenance beyond new chains and the remaining net-name priority edge cases.
4. **Hierarchy depth.** Recursive child-sheet load/save, active-sheet editing,
   Back/Up/Forward navigation, child creation, hierarchical-label/sheet-pin
   sync, and child-sheet rename/delete/sibling reorder work; typed bus/graphics and reused child-sheet instances with deterministic
   per-instance ids and per-path reference/page tables now round-trip; add
   cross-sheet label search/ERC navigation and full sheet page settings.
5. **Schematic-to-PCB linkage.** Assign footprints and update the PCB forward
   (`F8`) work; add back annotation, cross-probing, stable UUID links and
   unconnected-net views in both editors.
6. **Libraries, BOM/plots and simulation.** Complete production workflows once
   the underlying editable schematic is trustworthy.

A meaningful first editor milestone is not “opens `.kicad_sch` files.” It is:
**capture a small multi-component circuit from an empty document, annotate it,
run meaningful ERC, save/reopen it, and update a PCB from its connectivity.**
