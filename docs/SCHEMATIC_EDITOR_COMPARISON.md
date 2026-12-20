# KaiCad Schematic Editor vs KiCad 10

This is a **current-code comparison**, not a statement of KaiCad's long-term
scope. KaiCad is pre-alpha. Its schematic workspace is currently an early
schematic editor with parsed symbol graphics and hit testing, component
transforms, deletion, Reference/Value/Footprint editing and placement commands;
it is not yet a general-purpose schematic capture editor comparable to KiCad 10.

For project-wide goals and file-format boundaries, see the
[KiCad parity program](TODO.md#kicad-parity-program). For the full source-tree
inventory of unported KiCad applications, engines and infrastructure, see the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md). The dependency-ordered implementation
status is in the [editor parity plan](EDITOR_PARITY_PLAN.md); M1 is complete for
its documented standalone/root-sheet subset. The PCB-specific comparison is in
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
| Navigation | Pan, pointer-centered zoom, fit the schematic canvas and zoom to selected objects. Text and label offsets scale with zoom using millimetre sizes, like KiCad. There is no navigation into child-sheet files. |
| Menus | The eight KiCad schematic menus (File, Edit, View, Place, Inspect, Tools, Preferences, Help) mirror `eeschema/menubar.cpp` and `common/eda_base_frame.cpp` at `d38a98fc41`, including File → Open Recent, Save As, Import/Export and Compare entries, Edit clipboard/selection/Find/Attributes entries, View → Panels, zoom, navigation and display toggles, Place order, Inspect markers/Simulator, Tools Variants/External Plugins, Preferences Set Language and the standard Help entries. Implemented commands are enabled with active shortcuts; the rest stay visible and disabled. View → Panels lists Properties, Version Control, Search, Hierarchy Navigator, Net Navigator, Design Blocks and Remote Symbols; Properties, Search and Hierarchy Navigator work in KaiCad. There are no right-click canvas context menus. |
| Panels | Properties is the default right-dock tab beside Appearance (KiCad docks Properties on the left with the hierarchy panes); the left side holds the **Schematic Hierarchy** pane (menu label Hierarchy Navigator) and the Selection Filter, which has no visibility toggle and shows automatically while Schematic Hierarchy or Properties is visible. Search is an independent bottom pane, hidden by default. Properties edits existing component fields; Search filters symbols and root-sheet labels and selects a clicked result; Schematic Hierarchy lists loaded sheets and child-sheet symbols; Selection Filter sets Select-tool object types. Version Control, Net Navigator, Design Blocks, Remote Symbols, Simulator, Message and ERC-results panels are not implemented. |
| Display | Show a light KiCad worksheet with grid/border/title block, zoom-scaled text, wires, junctions, no-connects, parsed labels, resolved library symbol bodies/pins (rectangle/polyline/circle/arc graphics, symbol text, pin lines/names/numbers and pin decorations), Reference/Value fields at parsed KiCad placements (position, rotation, font size and justification), and child-sheet boxes with name, file name and typed sheet-pin markers/labels. Unresolved symbols use placeholder rectangles. Selected objects are highlighted. |
| Selection and inspection | Click a component's resolved body figure or visible pin geometry to select it, or select a root-sheet wire, junction, no-connect or label by stable UUID. Shift/Ctrl clicks add or toggle objects, Select All (`Ctrl+A`) selects enabled object types, and Rectangle mode drags a box around fully enclosed geometry. The inspector summarizes multi-selection and shows component identity plus Reference/Value/Footprint and custom fields; the automatic Selection Filter controls which object types the Select tool hits. Unresolved components fall back to placeholder bounds. Lasso selection is missing. |
| Wire entry | In the explicit Wire tool, clicks build a continuous multi-segment chain with free, 90-degree or 45-degree constraints. Double-click or Enter finishes every segment in one undoable edit; Backspace removes the last fixed vertex. Select mode never adds wires. |
| Wire feedback | Preview and clicks resolve nearby pins, wire endpoints and junctions before the 1.27 mm grid, and finished chains add automatic T junctions. Shift bypasses snapping, and Esc cancels the chain before leaving Wire mode. Fixed points do not mutate document data or history. |
| Placement | Place root-sheet junctions, no-connects and local/global labels on the 1.27 mm grid. Label text is validated and entered in the Properties dock; placement tools remain active for repeated insertion. The No-Connect tool removes an existing marker at the snapped point or places one at an empty point. |
| Component editing | In Select, dragging the currently selected root-sheet object previews its offset and commits one undoable move on release with 1.27 mm grid snap; Shift bypasses snapping, Esc cancels, and dragging elsewhere pans. Arrow keys nudge selected root-sheet objects (components, wires, junctions, no-connects, labels) by one 1.27 mm grid step; components rotate counterclockwise/clockwise with `R`/`Shift+R` and mirror horizontally/vertically with `X`/`Y` (toolbar and inspector buttons too), moving property placements with the body in one undoable edit. |
| Property editing | Atomically edit existing Reference, Value and/or Footprint fields plus custom fields on a selected component, add fields with derived placements and remove non-core fields, with one-step Apply and shared undo/redo. Reference must be nonempty, whitespace-free and at most 64 characters; saved per-symbol and legacy instance references are rewritten together. Core fields are not invented. |
| Deletion and history | Delete selected components plus their preserved instance records (keeping `lib_symbols`) and selected root-sheet wires, junctions, no-connects or labels in one undo step. Cut/Copy/Paste/Duplicate use fresh UUIDs and share the bounded 64-snapshot history with placements, transforms and field edits. |
| Interchange | Preserve the current schematic document's source and parser retention information on save. This is not full semantic coverage. |
| Supporting engines | Lower-level APIs can generate a netlist and run five ERC rules over caller-supplied symbols/nets; they are not connected to Studio's canvas workflow. |

These features are a starting point. They do not yet form a complete
place–connect–annotate–check–transfer-to-PCB workflow.

## Missing or partial editor features

Legend: **Partial** means that only a limited workflow or a lower-level engine
exists. **Missing** means the Studio schematic editor does not expose the
capability.

### 1. Fundamental schematic editing

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|-----------------------------|
| Object selection | **Partial** | Click and Shift/Ctrl additive/toggle selection exist for components (using parsed body/pin geometry with placeholder fallback), root-sheet wires, junctions, no-connects and labels, with stable-UUID identity and highlighting. Rectangle selection encloses fully bounded objects and Select All uses the automatic Selection Filter; lasso and pin selection are missing. |
| Move, drag and transform | **Partial** | Pointer drag moves the currently selected root-sheet object with 1.27 mm grid snap (Shift bypasses snap), live preview, Esc cancel and one undoable commit; arrow keys/API nudge selected root-sheet objects by one grid step; multi-object selection/move/delete and components' CCW/CW rotation and horizontal/vertical mirror work with property placements transformed in one atomic edit. Drag-with-connectivity, wire/label/pin drag semantics and arbitrary field movement are missing. |
| Property editing | **Partial** | Existing component Reference/Value/Footprint fields and general/custom fields can be edited atomically in the inspector, including custom-field add/remove, derived placements and instance reference rewriting on save. There are no general wire/label/sheet property dialogs, field style/position/visibility editing or multi-object property editing. |
| Deletion and clipboard operations | **Partial** | Selected components and root-sheet wires, junctions, no-connects and labels can be deleted, moved or copied together. Cut/Copy/Paste/Duplicate create fresh deterministic UUIDs in one undo step, including preserved S-expression UUIDs. Sheet objects and richer format-preserving clipboard exchange remain absent. |
| Complete undo/redo | **Partial** | Supported placements, deletions, transforms and Reference/Value/Footprint edits share a bounded document history; a complete wire chain is one undoable compound edit. Other object types and compound commands are not yet covered. |
| Symbols | **Partial** | Imported components are represented, but there is no library chooser, placement tool, multi-unit handling or alternate body-style workflow. |
| Symbol fields | **Partial** | Existing Reference, Value, Footprint and custom fields are editable or removable with save/reopen preservation, including placement rotation/font/justification round-trip for generated fields and instance reference rewriting. Parsed placement is rendered and moves/rotates/mirrors with component transforms, but field position/style/visibility are not directly editable and custom fields are added with derived placements only. |
| Annotation | **Partial** | Tools → Annotate Schematic fills unannotated (`R?`) references and renumbers duplicate references per prefix in one undo step while preserving unique annotated references. Scope dialogs, ordering options, front/back annotation and manual per-symbol annotation controls are missing. |
| Symbol Fields Table | **Missing** | No spreadsheet-like bulk editing of symbol fields across the schematic or hierarchy. |
| Groups and alignment | **Missing** | No groups, align/distribute commands or object-array convenience workflows. |

KiCad's
[schematic editing tools](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-editing-operations),
[object properties](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#editing-object-properties),
[symbol workflows](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#working-with-symbols)
and [annotation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#reference-designators-and-symbol-annotation)
are the reference areas for this group.

### 2. Drawing, connectivity and electrical meaning

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|-----------------------------|
| Wire drawing | **Partial** | Continuous multi-segment preview, double-click/Enter finish, Backspace point removal, one-step chain commit, free/90-degree/45-degree line modes, nearby pin/wire-endpoint/junction snapping and Shift grid override exist. Drag behavior and editing of existing wire geometry remain missing. |
| Connection-aware editing | **Partial** | Wire clicks resolve nearby pins, wire endpoints and junctions before the 1.27 mm grid, finished chains create automatic T junctions and Shift bypasses snapping. Connectivity-preserving dragging, junction cleanup/maintenance for later edits, bus/shape connectivity and net highlighting are missing. |
| Junctions and no-connects | **Partial** | Root-sheet junctions and no-connects can be placed, selected and deleted on the 1.27 mm grid; finished wire chains automatically insert T junctions and the No-Connect tool toggles an existing marker. Connectivity-aware junction maintenance during later edits, hierarchy support and property editing are missing. |
| Labels | **Partial** | Local and global labels can be named, placed, selected and deleted on the root sheet; parsed hierarchical labels render. Hierarchical/directive label placement, rotation, general property editing and cross-sheet navigation are missing. |
| Power symbols | **Missing** | No power-symbol chooser, placement workflow or full power-pin/net semantics in the editor. |
| Buses | **Missing** | No buses, bus entries, bus members, vector/net-group handling or associated connectivity editing. |
| Net and component classes | **Missing** | No editor for class assignments, directive labels, component classes or schematic rule areas. |
| Accurate symbol graphics and pins | **Partial** | Resolved symbols render rectangle/polyline/circle/arc body graphics, symbol text, pin lines, pin names/numbers, pin decorations (inverted, clock, low/edge variants, non-logic) from parsed library symbols and nested unit/body-style context; selection hit testing uses resolved body figures and visible pin geometry with placeholder fallback for unresolved symbols. Bezier graphics, exact KiCad pin-decoration geometry, hidden power pins and unconnected-pin markers are incomplete. |
| Drawing objects | **Missing** | No creation/editing of graphic lines, rectangles, circles, arcs, curves, text, text boxes, tables or bitmap images. |
| Net derived from canvas geometry | **Missing** | Adding a wire only appends geometry to the root sheet. The netlist engine consumes caller-supplied symbols/nets, is not a dependency of the GUI, and is not driven by canvas geometry; imported schematics initialize its corresponding semantic symbol/net slices empty. |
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
| Multi-sheet editing | **Missing** | Wire edits and most drawing target the root sheet. There is no create/open/navigate workflow for multiple top-level sheets or hierarchical subsheets; Studio loads only the requested file, not recursive child-sheet contents. |
| Hierarchy navigator | **Partial** | The Schematic Hierarchy pane (View → Panels → Hierarchy Navigator, `Ctrl+H`) lists loaded sheets and imported child-sheet symbols with file names and pin counts, marking the root as the active edit sheet. Recursive child-sheet loading, used-once/reused-sheet trees, sheet switching, tree actions and breadcrumbs are missing. |
| Sheet connections | **Partial** | Child-sheet pins parsed from imported files render with names, direction and electrical-type markers. Editable sheet pins, pin/label synchronization, hierarchical label placement and global-label navigation across sheets are missing. |
| Sheet settings | **Missing** | No sheet/page settings, title-block editing or per-sheet presentation controls in Studio. |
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
| Interactive ERC | **Missing** | Studio has no schematic ERC action, markers, navigation, severity configuration, exclusions or geometry-aware run. A separate library engine implements five checks over caller-supplied netlists, but that is only a partial backend foundation. |
| Pin-conflict rules | **Missing** | No configurable pin-type/electrical-type conflict map or equivalent comprehensive ERC coverage in the editor. |
| Find and search | **Partial** | Edit → Find (`Ctrl+F`) opens and focuses the Search bottom pane (also `Ctrl+G`), which filters symbols and root-sheet labels by case-insensitive substring, including component fields. Enter or clicking a result selects it and centers the canvas. Find next/previous, replace, hidden-field/metadata search, wildcard/regex support and cross-sheet search are missing. |
| Net inspection | **Missing** | No interactive net highlighting, net navigator or connected-pin inspection. |
| Footprint assignment | **Missing** | No footprint chooser, footprint field picker or footprint assignment tool connected to library metadata. |
| Update PCB from schematic | **Missing** | No forward annotation of components, nets, footprints, UUID links or design constraints into the current board. |
| Back annotation | **Missing** | No controlled update of schematic references/fields from PCB edits. |
| Cross-probing | **Missing** | No symbol/footprint, pin/pad or net synchronization and highlighting between schematic, PCB and 3D views. |
| Unified project | **Missing** | Schematic and board are independent in-memory documents; loading a schematic does not load its corresponding project and PCB. |

KiCad's [inspection](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#inspecting-a-schematic),
[ERC](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#erc),
[footprint assignment](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#assigning-footprints)
and [forward/back annotation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#schematic-to-pcb)
describe the missing end-to-end workflow. KaiCad's launcher changes documents;
it is not a substitute for project-level annotation or cross-probing.

### 5. Libraries, outputs and configuration

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Symbol library browser/manager | **Missing** | No installed-library chooser, library table management, project/global library discovery or symbol search in Studio. |
| Symbol editor | **Missing** | No graphical symbol/pin/field creation, body-style/unit editing, derived symbols or symbol validation UI. |
| Library synchronization | **Missing** | No compare/update/exchange-symbol workflow or project/library link management. |
| Simulation | **Missing** | No ngspice integration, simulation model assignment, SPICE directives, analyses, probes or result views. |
| Printing and plotting | **Missing** | No schematic PDF/SVG/PostScript/HPGL plotting or print workflow from the editor. |
| Bill of materials | **Missing** | No configurable, variant-aware BOM generation from the schematic editor. |
| Netlist output | **Partial** | KiCad netlist export exists below the GUI; the editor has no export workflow, third-party formats or geometry-complete connectivity. |
| Studio import formats | **Partial** | Studio accepts only `.kicad_sch`. Legacy KiCad, Altium, EAGLE, LTspice, PADS Logic, CADSTAR, gEDA/Lepton and EasyEDA schematic import workflows are absent. |
| Grid, snapping and units | **Partial** | A visible fixed 1.27 mm schematic grid, pan/zoom, pointer coordinates and mm/mil status units exist. Placement, wire preview/commit and pointer drag preview/commit use the same snapped point; wire entry and drag snap to nearby pins, wire endpoints and junctions before the grid, and Shift temporarily bypasses snapping. Zoom-to-selection works. Configurable schematic pitch, general object/geometry snapping, polar/crosshair options and configurable page size are missing. |
| Preferences and shortcuts | **Partial** | The schematic menu bar shows active source shortcuts for supported commands, including `Ctrl+G` (Search), `Ctrl+H` (Hierarchy Navigator), `Ctrl+R` (Refresh), `Ctrl+0` (Zoom to Fit), `Ctrl+Home` (Zoom to All Objects), `Ctrl+Shift+Z` (Redo), `Ctrl+Shift+S` (Save As) and `Ctrl+Shift+A` (Unselect All). There are no Preferences dialogs, configurable themes, toolbars, mouse behavior, display options or hotkey editor. |
| File browser and project settings | **Partial** | Native OS file dialogs and a launcher `ProjectBundle` Project Files tree exist, but no project-level settings UI, persistent project workspace or autosave/recovery workflow exists. |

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
| Menu bar | **Partial** | The eight KiCad schematic top-level menus mirror `eeschema/menubar.cpp` and the standard Help menu from `common/eda_base_frame.cpp`, including Open Recent (session-local), Save As, Import/Export, Attributes, Variants, External Plugins and Set Language submenus. Implemented actions and commands are enabled with active shortcuts, including Save As/Quit, clipboard/Delete, Select All/Unselect All, Find, Zoom to Selected Objects, Switch to Project Manager and About; the rest stay visible and disabled. Still disabled: revert, import/export, compare, schematic setup/page/print/plot, find-and-replace, interactive delete, attributes, sheet navigation, display toggles, bus syntax/ERC/markers, board transfer, calculator/tools dialogs, variants, plugins, preferences/language and most Help entries. Menus cannot be configured. |
| Canvas and object context menus | **Missing** | No right-click context menu on the canvas or selected objects for actions such as delete, rotate, mirror, properties or highlight net. |
| Dock panels | **Partial** | Properties (right-dock tab beside Appearance), Search (bottom pane, hidden by default), Schematic Hierarchy (menu label Hierarchy Navigator) and automatic Selection Filter work. Version Control, Net Navigator, Design Blocks, Remote Symbols, Simulator, ERC-results and Message panels are missing; panels have no close buttons and their size, order or visibility is not saved. KiCad docks Properties on the left with the hierarchy panes, and its Properties tab is not shared with Appearance. |
| Search panel depth | **Partial** | Filters symbols and root-sheet labels by substring and selects one result. There are no per-type tabs, hidden-field or metadata options, wildcard/regex patterns, cross-sheet contents or pan/zoom-to-result actions. |
| Message and status bar | **Partial** | The status bar shows pointer coordinates, a notice, units, zoom and grid. A persistent KiCad-style message panel with selected-object and net-class details is missing. |
| Menu, toolbar and hotkey customization | **Missing** | Toolbars and menus are fixed, and there is no preferences dialog or hotkey editor. |

KiCad's [Search panel](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#search_panel),
[net navigator](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#net_navigator),
[Properties Manager](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#editing-object-properties)
and [selection filter](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#selection)
are the reference areas for the panels. The manual's "The Schematic Editor User
Interface" section describes the KiCad dock layout and the Actions Reference
lists the native menu commands and default hotkeys.

### Keyboard workflow

KaiCad has shared `Ctrl+N`, `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S` and `Ctrl+Q`
new/open/save/save-as/quit commands, `Ctrl+Z`/`Ctrl+Shift+Z` undo/redo (with
`Ctrl+Y` also accepted), `Ctrl+Shift+A` Unselect All, `Ctrl+R` Refresh,
`Ctrl+0` (or `0`) Zoom to Fit and `Ctrl+Home` Zoom to All Objects. Schematic
tools use `V` Edit Value (focuses Properties for a selected component), `W`
Wire, `J` Junction, `Q` No-Connect and `L`/`Ctrl+L` Local/Global Label; dragging the currently selected schematic
object with the primary pointer button moves it with 1.27 mm grid snap (Shift
bypasses snap), while `G` (upstream Drag) has no keyboard action yet. `Delete`
removes supported selected objects
(including components), arrow keys nudge selected root-sheet objects by one
grid step, `R`/`Shift+R` rotate a selected component and `X`/`Y` mirror it
horizontally/vertically, `Ctrl+G` toggles the Search bottom pane, `Ctrl+H`
toggles Schematic Hierarchy, and `Esc` cancels an active pointer drag, cancels
a pending wire or leaves the current tool. During Wire entry, double-click/Enter/End finishes, Backspace
removes a fixed vertex and Shift bypasses the grid. These shortcuts are
disabled while text input owns the keyboard. The menu bar lists supported
commands with their active shortcuts. It still lacks schematic editing
shortcuts such as KiCad's symbol, power, bus, hierarchical label, general
properties, find/replace and Update PCB commands, and there is no
hotkey customization. See KiCad's
[hotkey reference](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#hotkeys).
Shortcuts should follow real editor tools; adding bindings before placement and
connectivity exist would not close the feature gap.

## Highest-priority gaps for a usable editor

The order below favors a usable engineering loop over isolated toolbar parity.
It is a recommendation, not a committed schedule.

1. **Connectivity-preserving editing, field presentation and capture depth.**
   The editor now supports component/root-sheet selection, multi-select and
   rectangle selection, clipboard and duplicate, pointer drag/nudge/rotate/
   mirror/delete, atomic Reference/Value/Footprint/custom-field editing,
   snapping and automatic junctions for new wires, reference annotation, Find
   and zoom-to-selection. Next add drag-with-connectivity and junction
   maintenance, lasso/pin selection, field style/position/visibility dialogs and
   general object property dialogs.
2. **Real symbol placement and graphics.** Add a library browser and placement,
   power symbols and annotation scope/order controls; finish remaining fidelity
   (Bezier graphics, exact pin-decoration geometry, hidden power pins), and
   complete symbol field/placement workflows.
3. **Complete connectivity tools.** Bus/directive/hierarchical labels and
   buses, geometry-derived connectivity, net highlighting/Net Navigator and
   connectivity-aware junction maintenance beyond newly drawn chains, then
   multi-sheet hierarchy.
4. **Hierarchy and ERC navigation.** Build the sheet hierarchy, sheet pins,
   annotation across instances and an interactive ERC/results workflow.
5. **Schematic-to-PCB linkage.** Assign footprints, update the PCB, cross-probe,
   maintain stable identity and expose unconnected nets in both editors.
6. **Libraries, BOM/plots and simulation.** Complete production workflows once
   the underlying editable schematic is trustworthy.

A meaningful first editor milestone is not “opens `.kicad_sch` files.” It is:
**capture a small multi-component circuit from an empty document, annotate it,
run meaningful ERC, save/reopen it, and update a PCB from its connectivity.**
