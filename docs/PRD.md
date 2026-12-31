# KaiCad — Master Product Requirements Document

**Project:** KaiCad  
**Codename:** KaiCad  
**AI subsystem:** kAI  
**Document type:** Master PRD + Technical Implementation Specification  
**Target implementation:** Rust  
**License:** GPL-3.0-or-later  
**Primary platform:** Linux  
**Additional platforms:** Windows and macOS  
**Primary EDA compatibility:** KiCad 10  
**Secondary EDA compatibility:** KiCad 9  
**Rendering:** Vulkan target; deterministic software 2D/3D renderer implemented\
**Status:** Architecture decisions finalized; Phase 1, Weeks 9–15, Phase 2 functional scope, a KiCad 10-style Studio launcher/editor shell, board-object/routing/grid/layer/named-net/DRC workflows, schematic parsed-symbol rendering/hit testing, component transforms/deletion, Reference/Value/Footprint editing plus wire/junction/no-connect/label placement and `.kicad_pcb`/`.kicad_sch`/`.kicad_mod`/`.kicad_pro` file interchange implemented, with the P2 KiCad interoperability milestone complete; the integrated schematic/board project document remains a post-beta program; pre-alpha

---

# 1. Product vision

## 1.1 Overview

KaiCad is a complete, high-performance, open-source electronic design automation (EDA) application written primarily in Rust.

Its objective is to provide a modern alternative to KiCad with:

- A completely custom GUI.
- A high-performance Vulkan-based rendering engine.
- Native, bidirectional KiCad 9 and KiCad 10 project compatibility.
- Full schematic and PCB design capabilities.
- Integrated design-rule and electrical-rule checking.
- Advanced PCB routing and engineering analysis.
- Built-in AI engineering assistance through kAI.
- Collaborative project workflows.
- An extensible plugin and scripting architecture.
- A robust native project model and persistence system.

KaiCad must not be a superficial KiCad frontend or a wrapper around the KiCad application.

It must implement its own engineering database, geometry engine, schematic engine, PCB engine, renderer, user interface and AI subsystem.

## 1.2 Core philosophy

**Performance without sacrificing correctness.**

**Compatibility without requiring KiCad internally.**

**AI assistance without trusting AI-generated engineering results blindly.**

**Collaboration without requiring a proprietary cloud service.**

**A complete EDA application that remains useful without AI, network connectivity or external services.**

## 1.3 Product principles

1. Rust-first architecture.
2. Deterministic engineering operations.
3. Native KiCad interoperability.
4. Local-first project ownership.
5. GPU-accelerated rendering.
6. Incremental computation.
7. Transactional editing.
8. Explicit data preservation.
9. Modular and testable subsystems.
10. No silent data loss.
11. No mandatory cloud dependencies.
12. AI-generated changes must undergo deterministic validation.

---

# 2. Target users

### Primary users

- Electronics hobbyists.
- PCB designers.
- Embedded systems engineers.
- Hardware developers.
- Open-source hardware developers.
- Students and researchers.

### Secondary users

- Professional electrical engineers.
- Hardware development teams.
- PCB manufacturing engineers.
- AI-assisted hardware design researchers.

### Main use cases

1. Design a complete electronic circuit from scratch.
2. Import and continue editing an existing KiCad project.
3. Design complex multi-layer PCBs.
4. Review and debug schematics.
5. Generate and optimize circuits using kAI.
6. Collaborate with other KaiCad users.
7. Exchange projects with regular KiCad users.
8. Produce manufacturing-ready outputs.

---

# 3. Scope and requirements

## 3.1 Full EDA functionality

KaiCad must ultimately support:

### Schematic design

- Multiple schematic sheets.
- Hierarchical designs.
- Symbols and symbol libraries.
- Wires, junctions and buses.
- Global, local and hierarchical labels.
- Power symbols.
- Net naming.
- Pin configuration.
- Component properties.
- Electrical rule checking.
- Cross-probing between schematic and PCB.
- Sheet navigation.
- Symbol editing.
- Custom symbol libraries.

### PCB design

- Arbitrary board outlines.
- Multi-layer PCB designs.
- Custom stackups.
- Footprints and footprint libraries.
- Pads, tracks, vias and copper zones.
- Through-hole, SMD and mixed-technology boards.
- Keepouts.
- Copper clearances.
- Differential pairs.
- Length matching.
- Net classes.
- Impedance constraints.
- Push-and-shove routing.
- Interactive routing.
- Ratsnest visualization.
- Board annotations.
- PCB measurements.
- 3D board visualization.
- Mechanical layers and documentation layers.
- Mounting holes and board cutouts.
- 3D component models and enclosure export.
- Manufacturing outputs: Gerber, drill files, pick-and-place and BOM.

## 3.2 Document scope

This revision covers the product vision, target users and the functional scope
that every later design decision must serve. Detailed subsystem design,
milestones and task breakdowns are maintained separately:

- [`TODO.md`](TODO.md) — completed work, upcoming tasks, implementation
  roadmap, Phase 1 tasks, Week 1 evidence, full-KiCad gap analysis and the
  current release-hardening brief.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — crate graph, data model and
  design rules as implemented.

Implementation status: Weeks 1–15 and the Phase 2 PCB/renderer scope are
complete — scaffolding, the shared data model, the SQLite engineering database,
symbol management, the schematic engine, PCB geometry and DRC, rotated pads,
deterministic single-layer and multi-layer routing with through/blind/buried
vias, push-and-shove and interactive routing, PCB-design persistence, a
headless software 2D/3D renderer, atomic kAI suggestion application with
undo/redo, permission-checked collaborative edit sessions with version history
and sync staging, bounded multi-step edit history, and a validated local
plugin registry with SQLite persistence, activation state and CLI management.
A native eframe-based Studio shell now starts at a Rust port of the KiCad 10.99
Project Manager when no path is supplied. It reproduces the left toolbar, eight
original-icon entries, menu hierarchy and a Project Files tree populated from
loaded `ProjectBundle` projects (project settings, root/child schematics, board
and library tables), with only the schematic editor enabled. New/Open Project
use native OS file dialogs, support upstream folder and extension rules and keep
persistent recent projects; connected schematic rows open in the schematic
editor, dirty documents prompt Save/Discard/Cancel before switching, closing or
quitting, and board rows report the schematic-only build. Compact dark menus,
icon toolbars, left tool palettes, Appearance/Properties docks and status bars
surround KiCad-palette canvases; the schematic editor uses the eight KiCad
schematic menus matching `eeschema/menubar.cpp`, a bottom Search pane, and
Schematic Hierarchy and automatic Selection Filter panels. The
shell opens and saves `.kicad_pcb` boards, renders 2D/3D views with grid and
copper-layer visibility controls, reports DRC with clickable location focus,
and supports undoable named-net/click-to-route editing with DRC preflight. The schematic workspace opens and saves `.kicad_sch` hierarchies, draws a light
worksheet with resolved symbol bodies/pins with arcs/text and pin decorations,
placed visible Reference/Value fields, child-sheet boxes/pins and zoom-scaled
text, selects components by parsed geometry and active-sheet objects by UUID,
drag-moves selected objects with 1.27 mm grid snap (Shift bypasses) and one
undoable commit, uses connected drag to keep attached wire ends and markers
with one undo step, edits wire start/end points in Properties, normalizes
automatic junctions after edits, nudges/rotates/mirrors/deletes components while preserving
instance records, edits Reference/Value/Footprint/custom fields atomically with
per-field Show checkboxes, the KiCad-style E Symbol Properties dialog (General,
Pin Functions and Embedded Files tabs (embedded files add/remove from disk); fields grid, unit/body style, angle,
mirror, pin visibility and exclusion attributes; Footprint book-button library
chooser) and field visibility/style/position controls, selects schematic color
themes (KiCad Default/Classic, read-only installed KiCad themes and editable
KaiCad themes persisted per project), and places wires, junctions,
no-connects, local/global/hierarchical labels, directive labels, rule areas,
library symbols and power symbols through shared undo/redo; modal `U`/`V`/`F`
field dialogs, BOM column selection/grouping, editable pin-conflict overrides,
net-class precedence and schematic-to-PCB net-class membership transfer,
PostScript/HPGL and all-sheet bundle plotting, a user global symbol-library
table, and Symbol Editor unit/body-style, polyline/arc and stroke/fill editing
round out the workflow; directive/rule-area
class assignments resolve into net and component classes for ERC. Continuous wire chains commit as one edit, Backspace
removes preview vertices, Shift bypasses the grid for wire entry and dragging,
and the No-Connect tool toggles markers. The schematic menu bar exposes
implemented commands, while the Search bottom pane (Ctrl+G, find/replace),
Schematic Hierarchy pane (Ctrl+H, active-sheet editing, Back/Up/Forward, child
creation and sheet-pin sync), Net Navigator, Symbol Fields Table, Electrical
Rules Checker window/markers and automatic Selection Filter cover editing,
bulk field updates and geometry-derived connectivity/ERC. Right-click canvas
context menus expose common actions, including wire split and single-bend or two-bend 45-degree dogleg.
Selected wire vertices and whole wire segments drag with live preview; attachments and junctions follow on commit, T connections reshape when their shared point moves, and connected drag previews attached wires and labels live. Field text drags directly on the canvas with grid snap, live preview and undo. Symbol Properties edits Pin Functions rows and opens a Simulation Model dialog for `Sim.*` SPICE fields. The Symbol Editor shows a preview canvas and validation list.
Pin selection and pin drag semantics, derived symbols saved with `(extends)`,
editable user system symbol-library tables, drag-net collision markers, File →
Print, side-by-side schematic compare, two-way schematic/board cross-probing
and sibling project/board loading on direct open are implemented for the
documented subset. Standalone Assign Footprints/CvPcb-style batch footprint
assignment, theme import/export and non-schematic theme colors, a SPICE
simulation engine, class-driven
colors/DRC, remaining graphic tools and text boxes/tables/images, remaining
rule-area semantics, remaining ERC providers, remaining dock panels (Version
Control, Design Blocks, Remote Symbols, Simulator, Message), SDF compare,
manufacturing outputs and full KiCad project-file compatibility have not been
implemented. Back annotation, geographic board re-annotation and CMP
footprint-association files are implemented (UI-46); project net-class patterns
and explicit assignments edit in Schematic Setup and apply during forward
annotation (UI-47). The CLI imports and exports supported `.kicad_pcb`, `.kicad_sch`, `.kicad_mod`
and `.kicad_pro` files. P2 interoperability models zones, keepouts, copper
arcs, graphics, standard pad shapes and project DRC rules, reads and writes
library tables, and copies project-local libraries through `project bundle`.
Custom pad primitives, dimensions, schematic library symbols and unknown nodes
are retained for export instead of being silently dropped. The compatibility
corpus covers the installed KiCad 10 template set, but KaiCad is not yet a
usable end-to-end KiCad replacement. Week 16 release hardening remains outstanding; the full parity
sequence and the exact board-conversion limits are in
[the KiCad parity program section](TODO.md#kicad-parity-program). KaiCad is pre-alpha.
