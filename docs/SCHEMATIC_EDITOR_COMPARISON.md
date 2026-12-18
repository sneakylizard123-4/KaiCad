# KaiCad Schematic Editor vs KiCad 10

This is a **current-code comparison**, not a statement of KaiCad's long-term
scope. KaiCad is pre-alpha. Its schematic workspace is currently an early
schematic editor with selection, limited field editing and placement commands; it is
not yet a general-purpose schematic capture editor comparable to KiCad 10.

For project-wide goals and file-format boundaries, see the
[KiCad parity program](TODO.md#kicad-parity-program). The dependency-ordered implementation
status is in the [editor parity plan](EDITOR_PARITY_PLAN.md); M1 is complete for
its documented standalone/root-sheet subset. The PCB-specific comparison is in
[PCB Editor vs KiCad 10](PCB_EDITOR_COMPARISON.md).

## How this comparison was made

The KaiCad side is based on the current `gui`, `core`, `schematic` and
`kicad-parser` implementations and tests, especially:

- `crates/gui/src/schematic.rs`: schematic document, wire commands and canvas.
- `crates/gui/src/app.rs`: menus, file actions, status and editor integration.
- `crates/gui/src/document.rs`: schematic loading, saving and source retention.
- `crates/kicad-parser/src/schematic.rs`: supported interchange semantics.
- `crates/schematic/src/`: netlist, graph and library-independent ERC engines.

The reference is the official
[KiCad 10 Schematic Editor manual](https://docs.kicad.org/10.0/en/eeschema/eeschema.html),
versioned for KiCad 10.0.8 at the time of this audit. The comparison covers
user-facing editing and related workflows; it is not an inventory of every
KiCad preference or toolbar icon. Continuous-wire and no-connect interactions
were also checked against the local KiCad source checkout at `d38a98fc41`,
especially `sch_line_wire_bus_tool.cpp` (`doDrawSegments`) and
`sch_drawing_tools.cpp` (`SingleClickPlace`), then reimplemented in Rust.

> **Important distinction:** parsing, retaining or exporting an object does
> not make it editable in Studio. Likewise, an engine API is not an interactive
> editor feature until the GUI exposes it and connects the result to the right
> document. Statuses below reflect the integrated user workflow.

## What KaiCad already provides

| Area | Current KaiCad schematic editor |
|------|---------------------------------|
| Documents | Create an empty schematic and open/save the requested `.kicad_sch` file directly. |
| Navigation | Pan, pointer-centered zoom and fit the schematic canvas. Text and label offsets scale with zoom using millimetre sizes, like KiCad. There is no navigation into child-sheet files. |
| Display | Show a light KiCad worksheet with grid/border/title block, zoom-scaled text, wires, junctions, no-connects, parsed labels, resolved library symbol bodies/pins (rectangle/polyline/circle graphics, pin lines, names and numbers), Reference/Value fields at parsed KiCad placements (position, rotation, font size and justification), and child-sheet boxes with name, file name and typed sheet-pin markers/labels. Unresolved symbols use placeholder rectangles. Selected objects are highlighted. |
| Selection and inspection | Click a component placeholder hit box, root-sheet wire, junction, no-connect or label to select it by stable UUID; the inspector shows component identity and existing Value/Footprint fields. Component rows are selectable. There is no multi-select or selection filter. |
| Wire entry | In the explicit Wire tool, clicks build a continuous multi-segment chain. Double-click or Enter finishes every segment in one undoable edit; Backspace removes the last fixed vertex. Select mode never adds wires. |
| Wire feedback | Fixed preview vertices and the rubber-band segment use the same 1.27 mm snap as commit. Shift bypasses snapping, and Esc cancels the chain before leaving Wire mode. Fixed points do not mutate document data or history. |
| Placement | Place root-sheet junctions, no-connects and local/global labels on the 1.27 mm grid. Label text is validated and entered in the Properties dock; placement tools remain active for repeated insertion. The No-Connect tool removes an existing marker at the snapped point or places one at an empty point. |
| Property editing | Atomically edit existing Value and/or Footprint fields on a selected component, with one-step Apply and shared undo/redo. Missing fields are not invented; Reference remains read-only. |
| Deletion and history | Delete a selected root-sheet wire, junction, no-connect or label and undo/redo placements, deletions and field edits through up to 64 whole-document snapshots. Component deletion is explicitly deferred. |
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
| Object selection | **Partial** | Click selection exists for components (using placeholder hit bounds), root-sheet wires, junctions, no-connects and labels, with stable-UUID identity and highlighting. Rectangle/lasso, multi-select, pin selection and selection filters are missing. |
| Move, drag and transform | **Missing** | Symbols, wires, labels, pins and fields cannot be interactively moved, dragged with connectivity, rotated or mirrored. |
| Property editing | **Partial** | Existing component Value/Footprint fields can be edited atomically in the inspector. There are no general symbol/wire/label/sheet property dialogs, custom-field creation or multi-object property editing. |
| Deletion and clipboard operations | **Partial** | Selected root-sheet wires, junctions, no-connects and labels can be deleted through undoable history. Component deletion is deferred until instance-record ownership is implemented; cut, copy, paste and duplicate are missing. |
| Complete undo/redo | **Partial** | Supported placements/deletions and Value/Footprint edits share a bounded document history; a complete wire chain is one undoable compound edit. Other object types and compound commands are not yet covered. |
| Symbols | **Partial** | Imported components are represented, but there is no library chooser, placement tool, multi-unit handling or alternate body-style workflow. |
| Symbol fields | **Partial** | Existing Value and Footprint fields are editable with save/reopen preservation. Parsed Reference/Value position, rotation, font size and justification are rendered, but field position/style/visibility are not editable; Reference, datasheet and custom fields are not editable, and missing fields are not created. |
| Annotation | **Missing** | No automatic/manual annotation, annotation scope controls or resolution of duplicate/unassigned references in the editor. |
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
| Wire drawing | **Partial** | Continuous multi-segment preview, double-click/Enter finish, Backspace point removal, one-step chain commit and Shift grid override exist. Configurable 90°/45°/any-angle routing, drag behavior and editing of existing wire geometry are missing. |
| Connection-aware editing | **Missing** | Endpoints are only rounded to the grid (with a Shift override). There is no lookup/snapping to existing wires, components or pins; no automatic junction maintenance; and no connectivity-preserving dragging. |
| Junctions and no-connects | **Partial** | Root-sheet junctions and no-connects can be placed, selected and deleted on the 1.27 mm grid; the No-Connect tool also toggles an existing marker. There is no connectivity-aware junction maintenance, hierarchy support or property editing. |
| Labels | **Partial** | Local and global labels can be named, placed, selected and deleted on the root sheet; parsed hierarchical labels render. Hierarchical/directive label placement, rotation, general property editing and cross-sheet navigation are missing. |
| Power symbols | **Missing** | No power-symbol chooser, placement workflow or full power-pin/net semantics in the editor. |
| Buses | **Missing** | No buses, bus entries, bus members, vector/net-group handling or associated connectivity editing. |
| Net and component classes | **Missing** | No editor for class assignments, directive labels, component classes or schematic rule areas. |
| Accurate symbol graphics and pins | **Partial** | Resolved symbols render rectangle/polyline/circle body graphics, pin lines, pin names/numbers and pin-type geometry from parsed library symbols; Reference/Value fields use parsed placement/style. Arc/text symbol graphics, full pin style coverage and unconnected-pin markers are incomplete, and selection hit testing still uses placeholder bounds. |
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
| Hierarchy navigator | **Missing** | No tree showing sheet instances, used-once/reused sheets, root sheets or the current sheet. |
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
| Find and search | **Missing** | No schematic find tool, search panel, reference/text search or navigation to results. |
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
| Grid, snapping and units | **Partial** | A visible fixed 1.27 mm schematic grid, pan/zoom, pointer coordinates and mm/mil status units exist. Placement and wire preview/commit use the same snapped point. Configurable schematic pitch, connected-object/pin snapping, grid overrides and zoom-to-selection/page are missing. |
| Preferences and shortcuts | **Missing** | No configurable themes, toolbars, mouse behavior, display options or hotkey editor. |
| File browser and project settings | **Partial** | Native OS file dialogs and a launcher `ProjectBundle` Project Files tree exist, but no project-level settings UI, persistent project workspace or autosave/recovery workflow exists. |

Reference areas in KiCad's manual include
[symbol libraries and editing](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#symbols-and-symbol-libraries),
[output generation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#generating-outputs),
[simulation](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#simulator)
and [advanced topics](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#advanced).
The available Studio import-format workflow should also be contrasted with
KiCad's [schematic importers](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#importing-schematics).

### Keyboard workflow

KaiCad has shared open/save/undo commands, view shortcuts, `V` for Select, `W`
for Wire, `J` for Junction, `Q` for No-Connect, `L`/`G` for Local/Global Label,
`Delete` for supported selected objects and `Esc` to cancel a pending wire or
leave the current tool. During Wire entry, double-click/Enter finishes,
Backspace removes a fixed vertex and Shift bypasses the grid. These shortcuts
are disabled while text input owns the keyboard. It still lacks schematic editing shortcuts such as KiCad's symbol,
power, bus, hierarchical label, general properties, move, drag, rotate, find,
hierarchy and Update PCB commands; arrows/rotation/flip remain board-only, and
there is no hotkey customization. See KiCad's
[hotkey reference](https://docs.kicad.org/10.0/en/eeschema/eeschema.html#hotkeys).
Shortcuts should follow real editor tools; adding bindings before placement and
connectivity exist would not close the feature gap.

## Highest-priority gaps for a usable editor

The order below favors a usable engineering loop over isolated toolbar parity.
It is a recommendation, not a committed schedule.

1. **General selection, properties and transactional editing.** M1 and the
   KiCad-style workflow pass now select components (by placeholder hit bounds)
   and root-sheet objects, edit existing Value/Footprint fields, place/delete
   wires, junctions, no-connects and local/global labels with shared undo/redo.
   Next expand this to body/pin-aware selection, movement, annotation and
   compound editing.
2. **Real symbol placement and graphics.** Add a library browser and placement,
   complete the remaining symbol graphics/pin rendering, rotation/mirroring,
   field editing and annotation.
3. **Complete connectivity tools.** Continuous wires, connectivity-aware
   junction/no-connect behavior, hierarchical/directive labels, power symbols
   and buses, followed by geometry-derived connectivity.
4. **Hierarchy and ERC navigation.** Build the sheet hierarchy, sheet pins,
   annotation across instances and an interactive ERC/results workflow.
5. **Schematic-to-PCB linkage.** Assign footprints, update the PCB, cross-probe,
   maintain stable identity and expose unconnected nets in both editors.
6. **Libraries, BOM/plots and simulation.** Complete production workflows once
   the underlying editable schematic is trustworthy.

A meaningful first editor milestone is not “opens `.kicad_sch` files.” It is:
**capture a small multi-component circuit from an empty document, annotate it,
run meaningful ERC, save/reopen it, and update a PCB from its connectivity.**
