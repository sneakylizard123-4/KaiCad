# KaiCad PCB Editor vs KiCad 10

KaiCad's PCB workspace is an early interactive board viewer/editor. It already
combines board display, footprint transforms, click-to-route editing and DRC,
but it is **not yet a production PCB layout environment comparable to KiCad 10**.
The largest gaps are library-driven schematic integration, direct board-object
editing, manufacturing output and advanced routing/manufacturing rules.

For wider compatibility claims, see the
[KiCad parity program](TODO.md#kicad-parity-program). For the full source-tree
inventory of unported KiCad applications, engines, formats and infrastructure,
see the [KiCad source coverage audit](KICAD_SOURCE_AUDIT.md). The bounded implementation sequence,
including the completed standalone PCB-1, PCB-2 and PCB-3 slices, is in the
[editor parity plan](EDITOR_PARITY_PLAN.md). The schematic-specific comparison
is in [Schematic Editor vs KiCad 10](SCHEMATIC_EDITOR_COMPARISON.md).

## How this comparison was made

The KaiCad side is based on the current editor implementation and tests,
especially:

- `crates/gui/src/app.rs`: Studio menus, DRC/rule panels and editor workflow.
- `crates/gui/src/editor.rs`: board selection, transforms and routing requests.
- `crates/gui/src/document.rs`: board loading, saving and retained source.
- `crates/pcb/src/`: board model, DRC and routing engines.
- `crates/renderer/src/`: the deterministic software 2D/3D renderer.

The full source-tree inventory of unported KiCad tools, engines, exporters and
shared infrastructure is in the
[KiCad source coverage audit](KICAD_SOURCE_AUDIT.md).

The reference is the official
[KiCad 10 PCB Editor manual](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html),
versioned for KiCad 10.0.8 when this comparison was written. This is a feature
and workflow audit, not a claim that KaiCad should reproduce every KiCad menu
or pixel.

> **Important distinction:** a retained file construct, an exposed Rust engine
> or a DRC calculation is not automatically an interactive editor feature.
> The statuses below describe what users can actually do in Studio and identify
> useful lower-level foundations separately.

## What KaiCad already provides

| Area | Current KaiCad PCB editor |
|------|--------------------------|
| Documents | Create a blank two-layer board, open/save KiCad `.kicad_pcb` and KaiCad JSON, load the demo, and open boards from the launcher or project tree. Opening a board or project applies its `.kicad_pro` DRC limits and netclass clearances; direct board opens use the sibling project when present. |
| Navigation and display | Pan, zoom and fit a KiCad-palette canvas; configure visible grid pitch, toggle copper-layer visibility, choose the copper layer for a new route, and switch between 2D and a simple 3D software preview. Copper tracks, vias, pads, routed copper arcs, zone fills/outlines and board graphics are drawn (2D text is an outline box); an optional 2D ratsnest draws unconnected connections as thin lines. Dimensions and component models are not displayed. |
| Selection | Select footprints, tracks, vias, board graphics and zones with additive Shift/Ctrl-click, rectangle selection, select-all, selection filters by type and net selection; inspect a compact summary and numeric properties in the side panel. Primary drag on empty space pans; drag on a selected object previews and commits a move, and Escape cancels it. |
| Footprint and object edits | Edit reference/value and numeric footprint/pad/track/via properties; arrow-key nudge by 0.5 mm, rotate footprints in 90° increments, flip sides, copy/cut/paste/duplicate with fresh ids and references, and align/distribute selections; every committed edit is one DRC-preflighted undo step. |
| Tracks | Create validated named board-local nets, assign nets to footprint pads, choose net, width, copper layer and sharp/mitre/arc corners; click to start a live preview, move to update it, click again to commit or Escape to cancel, press `V` (or use the button) to switch copper layers through a via, and delete-and-reroute a selected track. |
| Deletion and history | Delete selected footprints, tracks and vias, delete-and-reroute a selected track, and undo/redo supported board-edit operations, clipboard edits and drag/live-route commits. |
| Inspection and DRC | Show an event-driven DRC report after open/committed edits or manual invocation, filter by rule/message text or errors only, step previous/next, select markers in the list or canvas, centre the 2D canvas on a marker and highlight the active marker; measure two-click distances on the canvas; report the unconnected ratsnest count in Board summary. Suppression, severity editing and custom rules remain missing. |
| Engines and interchange | Use a richer board model with geometry/measurement and semantic edit modules, shape-aware DRC, A* routing with push-and-shove and corner arcs, and retain supported and opaque KiCad source constructs (including standard footprint fields/metadata) on save. DRC checks copper-to-edge clearance for tracks, arcs, vias, pads and zone fills using bounding-box and edge-grid broad-phase indexes, KiCad's 0.5 µm clearance tolerance and KiCad `remove_unused_layers` handling for through-hole pad copper on inner layers. Non-plated through-hole pads carry no copper. The ratsnest engine clusters same-net copper by shared layer and shape touch, using the edge grid for filled zones. |

These capabilities form an early proof of the editing loop, not full parity.

## Missing or partial editor features

Legend: **Partial** means the current editor exposes only a limited subset or a
lower-level engine exists without an integrated UI. **Missing** means Studio
has no corresponding user-facing workflow.

### 1. Board setup and schematic integration

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Unified schematic/PCB project | **Partial** | The launcher loads a `ProjectBundle` Project Files tree, opens connected schematics and board rows in their editors, and prompts on dirty documents. Opening a schematic directly attaches the sibling `.kicad_pro` and sibling `.kicad_pcb` when clean; opening a board attaches the sibling project and schematic when clean. Separate in-memory documents remain, with no shared project undo or library/settings link table. |
| Update PCB from schematic | **Partial** | The schematic editor's Tools → Update PCB from Schematic... (`F8`) matches footprints by reference designator, creates missing footprints from assigned library footprints on a 10 mm grid, updates values and changed footprint geometry in place, creates nets and reassigns pad nets, and reports missing footprints, unmatched pins and unlinked board footprints. Changes are one undoable board edit that remains unsaved until saved. Footprints carry the KiCad `(path ...)` link to their symbol; matching uses the path first and falls back to the reference designator, and a path match updates a renamed footprint reference. Tools → Update PCB from Schematic... opens an options dialog with re-link-by-reference and delete-unlinked-footprints options, persisted in project settings. The dialog previews the footprints to delete and lists their references. Project net-class clearance, track-width, via and differential-pair limits are copied into matching board classes; custom board constraints are not transferred. |
| Back annotation | **Partial** | The schematic editor's Tools → Update Schematic from PCB... copies board footprint references, values, `Library:Name` footprint assignments and matching existing symbol fields from board `(property ...)` fields back into the schematic as one undoable edit, matching by footprint path then reference and skipping invalid or duplicate references. Missing symbol fields are created with a derived placement; schematic net labels are renamed when board pad or touching track/via net names agree. PCB Editor Tools → Geographical Reannotate... assigns references from footprint position as one undoable edit, and KiCad CMP footprint-association files export from the PCB Editor File menu and import through the schematic File → Import → Footprint Assignments command using the timestamp path first and reference second. |
| Netlist/ratsnest workflow | **Partial** | Forward annotation transfers schematic nets to board pads. A dynamic ratsnest groups same-net pads, tracks, arcs, vias and zone fills that touch on a shared copper layer and draws one line per missing connection; Studio recomputes it after board edits, shows the unconnected count in Board summary, and persists the Show ratsnest toggle as `kaicad.show_ratsnest`. Curved/footprint-local connection lines, per-net hide controls and live routing preview lines are missing. |
| Cross-probing and net highlighting | **Partial** | A persisted `kaicad.cross_probing` preference (default on) syncs schematic component reference to board footprint selection and schematic highlighted net to board net selection, and board footprint/track/via/zone selection back to schematic component selection or highlighted net. Pin/pad, 3D-view and explicit cross-probe highlight synchronization beyond these mappings are missing. |
| Physical stackup editor | **Missing** | The model stores ordered layer IDs and validates copper order, but has no dielectric/material/thickness/finish data or KiCad-style physical stackup editor. |
| Layer management | **Partial** | Copper activity and visibility can be controlled in the Appearance dock. Complete non-copper/user-layer enablement, naming, visibility, colors and custom presets are missing. |
| Rich board setup | **Missing** | No integrated setup for mask/paste expansion, zone defaults, text/graphics defaults, custom fields or embedded project files. |

KiCad documents this workflow under
[starting from a schematic](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#starting_from_a_schematic),
[board setup](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#board_setup)
and [forward/back annotation](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#forward-and-back-annotation).

### 2. Selection, placement and direct board editing

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Mouse-centric placement | **Partial** | Selection, additive/rectangle multi-selection, drag with preview/commit/Escape-cancel and explicit `.kicad_mod` file placement with preview/rotate/flip/click-commit/Escape-cancel exist, but a library chooser, connected-copper drag and auto-routed drag are missing. |
| Numeric properties | **Partial** | The board inspector edits footprint reference/value/position/rotation, pad position/size/rotation/net, track width/layer/net, via position/size/drill/span/net, outline vertices, graphic layer/width/fill/text and zone name/net/layers/priority/keepout flags with validation and DRC preflight; a full tabbed properties dialog and graphic coordinates/rotation fields are missing. |
| Multi-object selection | **Partial** | Additive Shift/Ctrl-click, rectangle selection, select-all, type filters and net selection exist; lasso selection, connected-copper expansion and locked-item filtering are missing. |
| Clipboard and transforms | **Partial** | Copy/cut/paste/duplicate with fresh ids/references, align and distribute exist; arrays, rotate/mirror for mixed selections and exact transform tools are missing. |
| Grouping and locking | **Missing** | No user-managed groups, locking, lock-aware selection/editing or multi-object operations. |
| Board outline | **Partial** | A blank board receives a rectangular outline; the inspector edits vertex X/Y coordinates, adds/removes vertices and validates one simple closed polygon. Import combines board and footprint Edge.Cuts lines, arcs, circles, rectangles and polygons into one chained outline, so footprint edge shapes can close gaps in the board edge, samples arcs finely below 0.25 µm chord error, and export writes each edge once. Multiple disjoint outlines/cutouts and point-drag handles are missing. |
| Board graphics and text | **Partial** | Line, rectangle, circle, arc, polygon and text tools draw board graphics, with selection, clipboard, delete and layer/width/fill/text properties. Dimensions, text boxes, images, barcodes, targets and coordinate property edits are missing. |
| Pads | **Missing** | No interactive pad placement/editing, pad stack setup, custom pad shapes/primitives, hole settings, mask/paste overrides or net ties. |
| Vias | **Partial** | Via geometry, span and net can be edited in the inspector, and live routing inserts through vias when switching layers; standalone via placement and micro/blind/buried via setup and treatment are missing. |
| Pin/gate swapping | **Missing** | No schematic-synchronized pin, pad or gate swapping. |

The relevant KiCad reference sections are
[placement and drawing](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#placement-and-drawing-operations),
[footprints](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#working-with-footprints),
[pads](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#working_with_pads)
and [board outlines](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#board-outlines).

### 3. Interactive routing and copper features

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Live interactive routing | **Partial** | Click-to-start live preview, pointer movement updates preview copper, second click commits and Escape cancels; sharp, mitre and arc corners are selectable, and delete-and-reroute is available. Keyboard-driven direction/layer editing beyond `V`, full walkaround/push-and-shove interactive modes and live obstacle feedback remain missing. |
| Router collision modes | **Partial** | Routing engines support push-and-shove and rip-up/reroute below the GUI, and delete-and-reroute is exposed; Studio does not expose KiCad's full walkaround, highlight-collisions and interactive shove session controls. |
| Track/via geometry editing | **Partial** | Numeric track/via width, layer, span, position, diameter, drill and net edits are available with undo/DRC preflight, and live routing switches layers with a via; standalone via placement, segment dragging, free corner editing, track splitting and detailed geometry handles are missing. |
| Layer/via switching while routing | **Partial** | `V` or the Switch layer button moves the live preview to the next copper layer with a through via at the cursor and continues previewing; a via-type/layer chooser and paired via selection are missing. |
| Differential pairs | **Partial** | Differential pairs are defined in the board-rules window with two declared nets, gap and optional maximum length delta; DRC checks gap and routed-length delta. Coupled pair routing, width editing per pair and pair-aware routing feedback are missing. |
| Length and skew tuning | **Missing** | No length/delay measurement targets, single-track tuning, differential-pair tuning, skew tuning or editable tuning patterns. |
| Teardrops and special copper | **Missing** | No editor for teardrops, custom copper shapes, backdrills, counterbores/countersinks or stacked-via constructions. |
| Zones and pouring | **Partial** | Polygon zones are drawn on the 2D board, edited for name/net/layers/priority/thermal relief/island removal, copied and repoured with a deterministic grid pour replacing stale fills; pour precomputes obstacles and shapes, clips cells to zone and board outlines, merges vertical runs, respects keepouts, priority and copper clearance, adds four-axis thermal spokes on same-net pads and vias, respects copper-to-edge clearance, and removes unanchored islands per mode when anchored, and runs with DRC preflight. Pad-level connection overrides, curved polygon clipping, fill controls and live pour are missing. |
| Keepouts/rule areas | **Partial** | Keepout polygons are drawn and edited for tracks, vias, pads, copper-pour and footprint flags; DRC checks keepout violations and the pour blocks copper-pour cells. Net-class constraints per keepout and advanced rule-area behavior are missing. |
| Net classes and custom rules | **Partial** | Net classes (members, clearance, track width, via drill) and custom rules (net class, optional copper layer and limits) are edited in the board-rules window with unit-aware validated inputs; DRC applies effective limits. Project `.kicad_pro` Default/named netclass clearances, `min_copper_edge_clearance`, explicit assignments and wildcard patterns load into board DRC rules. A dedicated rule precedence inspector, per-pair width editing and rule-driven routing constraints are missing. |

KiCad's [routing](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#routing-tracks),
[differential pairs](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#routing-differential-pairs),
[length tuning](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#length-tuning),
[zones](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#working-with-zones)
and [rule areas](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#pcb-rule-areas)
sections provide the reference behavior. KaiCad's lower-level router and zone
DRC are foundations to build on, not claims that these tools already exist.

### 4. DRC, inspection and display workflow

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Interactive DRC tools | **Partial** | Reports refresh after edits; markers can be filtered by rule/message text or errors only, stepped previous/next, selected from the list, focused on the canvas and highlighted. Copper-to-edge clearance is checked and editable in the rules window. Marker suppression/exclusion, severity editing and a complete rule-configuration navigator are missing. |
| Comprehensive DRC coverage | **Partial** | The engine implements useful geometry checks, but does not cover KiCad's complete connectivity, hole/mask/silk/courtyard, custom-rule and advanced manufacturing checks. |
| Footprint/checker tools | **Missing** | No footprint-library consistency checker or footprint editor validation tool. |
| Find/search | **Missing** | No reference/value/net/item search tool or search-results navigation. |
| Net Inspector | **Partial** | Named board-local nets can be created and selected for routing; net statistics, class assignment and click-to-highlight inspection are missing. |
| Board statistics | **Missing** | No detailed item/layer/assembly statistics comparable to KiCad's inspection tools. |
| Measurement | **Partial** | A two-click measurement tool shows the distance in the route panel and on the canvas; relative origin workflow and clearance/marker measurements are missing. |
| Display controls | **Partial** | Basic 2D/3D viewing, grid display and copper-layer visibility exist; full layer/object opacity, dim/hide inactive layers, outline-only copper, net colors, presets and saved viewports are missing. |
| Bottom-board view | **Missing** | No mirrored board-view workflow or equivalent display/selection behavior. |
| Configurable grids/snapping | **Partial** | A visible grid with configurable pitch is shared with routing, and status coordinates support mm/mil display. Endpoints use pad-center snapping within 2 mm through the shared placed-pad transform for rotated/back-side footprints. General magnetic snapping, grid overrides, polar/cursor options and persistent grid profiles are missing. |
| Preferences and shortcuts | **Missing** | No theme/toolbar/hotkey editor, configurable router/mouse behavior or persistent per-project display settings. |

See KiCad's [board inspection](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#inspecting_a_board),
[DRC](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#design-rule-checking)
and [appearance panel](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#appearance-panel).

### 5. Libraries, production output and advanced workflows

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Footprint library browser | **Partial** | Explicit `.kicad_mod` path placement works, but Studio has no integrated library browser, chooser or project/global table manager. |
| Footprint editor | **Missing** | No graphical editing of footprints, pads, graphics, fields, clearance overrides, 3D model associations or footprint wizards. |
| Fabrication output | **Missing** | No Gerber plotting, Excellon drill, drill map/report, IPC-2585, ODB++, GenCAD, IPC-D-356 or fabrication-job workflow. |
| Assembly output | **Missing** | No pick-and-place/position files, BOM, component association files or assembly plots. |
| Printing and interchange output | **Missing** | No PDF/SVG/PostScript/DXF plotting, printing, Specctra DSN/session workflow or HyperLynx export. |
| Mechanical CAD | **Missing** | No STEP, GLB, BREP, XAO, PLY, STL, STPZ, U3D, PDF3D, VRML or IDF export. |
| Full 3D viewer | **Partial** | A simple software-rendered preview is present, but not a model-aware component viewer with KiCad's display, lighting, navigation and mechanical export features. |
| Design variants | **Missing** | No inherited schematic variants, DNP/exclusion display or variant-aware fabrication/model output. |
| Reusable layouts | **Missing** | No PCB design blocks or multichannel placement/routing-copy workflow. |
| Scripting and automation | **Missing** | No footprint wizards, Python-compatible scripting, plugin execution UI or custom rule scripting. |
| Project/file ergonomics | **Partial** | Native OS file dialogs, session-only board/schematic history, persistent launcher recent projects, a `ProjectBundle` Project Files tree and dirty-document prompts exist; global library discovery, project-wide/PCB backup/autosave (schematic `.bak`/autosave exists) and cross-editor unsaved-change project flow remain missing. |

KiCad documents these areas under
[generating outputs](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#generating_outputs),
[footprint libraries](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#footprints_and_footprint_libraries),
[footprint editor](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#creating-and-editing-footprints),
[multichannel routing](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#multichannel),
[design variants](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#pcb-design-variants)
and [advanced topics](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#advanced_topics).

## Highest-priority gaps for a usable editor

This is a recommended dependency order, not a delivery schedule.

1. **Connect the schematic and board.** Forward annotation by reference
   designator, sibling project/board loading and two-way component/net
   cross-probing exist; add stable symbol/footprint identity, exact identity
   reconciliation, back annotation, ratnest and full bidirectional
   synchronization.
2. **Add library-driven footprint placement and properties.** Numeric
   footprint/pad/track/via properties and undoable transactions are present;
   add a footprint chooser, richer property dialogs and schematic synchronization.
3. **Make routing continuous and rule-aware.** Live preview routing and
   via/layer switching are present, and net classes/custom rules/differential
   pairs now define and check constraints; add constraint-aware interactive
   collision modes, coupled pair routing, cursor feedback and schematic-derived
   connectivity.
4. **Complete copper and board shape editing.** Simple-polygon outlines,
   graphics/text, zones/pouring and keepouts are present; add cutouts and
   outline handles, dimensions/text boxes, pad connection overrides and
   length/skew tuning.
5. **Finish inspection and visual navigation.** Provide searchable DRC markers,
   net inspection/highlighting, measurement, selection filters and layer views.
6. **Add production and mechanical outputs.** Generate Gerbers, drills,
   position/BOM files and validated 3D/CAD exports; then add advanced routing,
   variants, multichannel layout and automation.

A meaningful PCB-editor milestone is not merely “opens and routes a board.” It
is: **update a board from a schematic, place and modify footprints, see the
ratsnest, route with active constraints, resolve navigable DRC violations, edit
copper zones and save a fabrication-ready board with reproducible outputs.**
