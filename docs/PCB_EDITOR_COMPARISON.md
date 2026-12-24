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
including the completed standalone PCB-1 foundation, is in the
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
| Documents | Create a blank two-layer board, open/save KiCad `.kicad_pcb` and KaiCad JSON, load the demo, and open boards from the launcher or project tree. |
| Navigation and display | Pan, zoom and fit a KiCad-palette canvas; configure visible grid pitch, toggle copper-layer visibility, choose the copper layer for a new route, and switch between 2D and a simple 3D software preview. The 2D renderer does not display every retained zone, arc, graphic/text or component model. |
| Selection | Select footprints, tracks and vias and inspect a compact summary in the side panel; primary drag pans rather than moving objects. |
| Footprint transforms | Arrow-key nudge selected objects by 0.5 mm, rotate footprints in 90° increments and flip them between board sides. |
| Tracks | Create validated named board-local nets, assign nets to footprint pads in the inspector, select a net, width and copper layer, then create a complete A* route with two endpoint clicks; default routing can insert through vias. No collision/corner/router algorithm mode is exposed. |
| Deletion and history | Delete selected footprints, tracks and vias and undo/redo supported board-edit operations. |
| DRC | Show an event-driven DRC report after open/committed edits or manual invocation, with clickable locations that centre the 2D canvas and selected global rule values; this is not continuous interactive feedback. |
| Engines and interchange | Use a richer board model, shape-aware DRC and A* routing below the GUI; retain supported and opaque KiCad source constructs on save. |

These capabilities form an early proof of the editing loop, not full parity.

## Missing or partial editor features

Legend: **Partial** means the current editor exposes only a limited subset or a
lower-level engine exists without an integrated UI. **Missing** means Studio
has no corresponding user-facing workflow.

### 1. Board setup and schematic integration

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Unified schematic/PCB project | **Partial** | The launcher loads a `ProjectBundle` Project Files tree, opens connected schematics and board rows in their editors, and prompts on dirty documents; Studio still opens `.kicad_pcb` as an independent document. There is no unified in-memory project linking schematic, board, libraries and settings. |
| Update PCB from schematic | **Missing** | No forward annotation, automatic footprint/net creation, reference matching, removal/update preview or error report. |
| Back annotation | **Missing** | No update of schematic references/fields from board changes or geographical re-annotation workflow. |
| Netlist/ratsnest workflow | **Missing** | No schematic-derived connectivity, dynamic ratsnest, connection-line controls or live update as nets are routed. |
| Cross-probing and net highlighting | **Missing** | No synchronized symbol/footprint, pin/pad or net selection/highlighting between schematic, PCB and 3D. |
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
| Mouse-centric placement | **Partial** | Selection, keyboard nudging and explicit `.kicad_mod` file placement with preview/rotate/flip/click-commit/Escape-cancel exist, but direct drag/move/drag-connected workflow and a library chooser are missing. |
| Numeric properties | **Missing** | No full footprint/pad/track/via/graphics properties dialog or live properties manager for coordinates, sizes, angles, nets and layers. |
| Multi-object selection | **Missing** | No rectangle/lasso selection, connected-copper expansion, selection filters or filtering locked items. |
| Clipboard and transforms | **Missing** | No general copy/cut/paste/duplicate, align/distribute, array creation or exact transform tools. |
| Grouping and locking | **Missing** | No user-managed groups, locking, lock-aware selection/editing or multi-object operations. |
| Board outline | **Partial** | A blank board receives a rectangular outline; arbitrary Edge.Cuts geometry cannot be drawn or edited in Studio. |
| Board graphics and text | **Missing** | No drawing/editing of lines, polygons, arcs, circles, dimensions, text, text boxes, barcodes, images or targets. |
| Pads | **Missing** | No interactive pad placement/editing, pad stack setup, custom pad shapes/primitives, hole settings, mask/paste overrides or net ties. |
| Vias | **Partial** | Via data and routing support exist below the GUI; there is no standalone via placement/properties workflow or user control of micro/blind/buried via setup and treatment. |
| Pin/gate swapping | **Missing** | No schematic-synchronized pin, pad or gate swapping. |

The relevant KiCad reference sections are
[placement and drawing](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#placement-and-drawing-operations),
[footprints](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#working-with-footprints),
[pads](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#working_with_pads)
and [board outlines](https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html#board-outlines).

### 3. Interactive routing and copper features

| Capability | Status | Gap compared with KiCad 10 |
|----------|--------|----------------------------|
| Live interactive routing | **Partial** | Click-to-route is available, but KiCad's cursor-attached routing, live obstacle feedback, corner completion and keyboard-driven direction/layer editing are missing. |
| Router collision modes | **Partial** | Routing engines exist, but Studio does not expose KiCad's full walkaround, push-and-shove and highlight-collisions interaction. |
| Track/via geometry editing | **Partial** | Existing vias can be selected, nudged and deleted, and routes can insert automatic through vias. Manual via placement/property editing, interactive via insertion during live routing, segment dragging, free corner editing, track splitting, net reassignment and detailed track properties are missing. |
| Layer/via switching while routing | **Missing** | No KiCad-style interactive layer switch with automatic via selection and continuation during a live route. |
| Differential pairs | **Missing** | No coupled pair discovery, gap/width constraints, paired routing or pair-aware rule workflow. |
| Length and skew tuning | **Missing** | No length/delay measurement targets, single-track tuning, differential-pair tuning, skew tuning or editable tuning patterns. |
| Teardrops and special copper | **Missing** | No editor for teardrops, custom copper shapes, backdrills, counterbores/countersinks or stacked-via constructions. |
| Zones and pouring | **Missing** | No zone outline editing, fill controls, thermal/connection settings, island removal, priorities, live fill or repour UI. Imported fills/semantic zones are not a pour editor. |
| Keepouts/rule areas | **Missing** | No drawing or editing of rule areas and their layer/net/track/via/pad/zone restrictions in the editor. |
| Net classes and custom rules | **Missing** | No per-net/differential classes, conditional/custom design rules, dedicated rule editor or rule-driven routing constraints. |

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
| Interactive DRC tools | **Partial** | Reports refresh after edits and locations can centre the 2D canvas. Marker suppression/exclusion, severity editing, filtering and a complete rule-configuration navigator are missing. |
| Comprehensive DRC coverage | **Partial** | The engine implements useful geometry checks, but does not cover KiCad's complete connectivity, hole/mask/silk/courtyard, custom-rule and advanced manufacturing checks. |
| Footprint/checker tools | **Missing** | No footprint-library consistency checker or footprint editor validation tool. |
| Find/search | **Missing** | No reference/value/net/item search tool or search-results navigation. |
| Net Inspector | **Partial** | Named board-local nets can be created and selected for routing; net statistics, class assignment and click-to-highlight inspection are missing. |
| Board statistics | **Missing** | No detailed item/layer/assembly statistics comparable to KiCad's inspection tools. |
| Measurement | **Missing** | No interactive measurement tool, relative origin workflow or marker clearance/distance measurements. |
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

1. **Connect the schematic and board.** Establish one project document, stable
   symbol/footprint identity, net transfer, forward annotation and ratsnest.
2. **Add library-driven footprint placement and properties.** Make footprints,
   pads, tracks and vias directly editable with selection, numeric properties
   and undoable transactions.
3. **Make routing continuous and rule-aware.** Add live interactive routing,
   via/layer switching, net classes, cursor feedback and correct connectivity.
4. **Complete copper and board shape editing.** Implement arbitrary board
   outlines, zone drawing/pouring, keepouts, graphics/text and dimensions.
5. **Finish inspection and visual navigation.** Provide searchable DRC markers,
   net inspection/highlighting, measurement, selection filters and layer views.
6. **Add production and mechanical outputs.** Generate Gerbers, drills,
   position/BOM files and validated 3D/CAD exports; then add advanced routing,
   variants, multichannel layout and automation.

A meaningful PCB-editor milestone is not merely “opens and routes a board.” It
is: **update a board from a schematic, place and modify footprints, see the
ratsnest, route with active constraints, resolve navigable DRC violations, edit
copper zones and save a fabrication-ready board with reproducible outputs.**
