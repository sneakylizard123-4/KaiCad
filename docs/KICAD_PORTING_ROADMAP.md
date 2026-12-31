# KaiCad KiCad 10 Porting Roadmap

**Status:** authoritative porting plan, created 2026-12-26.  
**Target:** full KiCad 10 workflow parity in Rust, Linux first.  
**Extra features:** only after the KiCad port is complete.

This plan supersedes the schematic-only scope in
[SCHEMATIC_EDITOR_ROADMAP.md](SCHEMATIC_EDITOR_ROADMAP.md). The detailed
milestones in that document and in [EDITOR_PARITY_PLAN.md](EDITOR_PARITY_PLAN.md)
remain useful work slices. The source inventory in
[KICAD_SOURCE_AUDIT.md](KICAD_SOURCE_AUDIT.md) remains the checklist of what
KiCad has and KaiCad does not.

## Target and fixed decisions

1. **Parity means the KiCad 10 workflows.** A user must be able to open a
   KiCad 10 project, edit it, run ERC and DRC, and save files that KiCad 10
   opens again. Parity also includes the companion KiCad tools, shared
   infrastructure, import/export formats and automation listed in the source
   audit.
2. **Reviewers use KiCad 10.** KaiCad-written project files must be valid for
   KiCad 10. Every compatibility slice is checked with KiCad 10 command-line
   tools and, where possible, by opening the result in KiCad 10.
3. **No silent data loss.** Objects KaiCad can edit get semantic models.
   Objects not yet ported stay in preserved source form and are written back.
   Saving from KaiCad must not drop data that KiCad 10 needs.
4. **Rust-native implementation.** Do not wrap, call or embed KiCad as the
   editing engine. KiCad source and KiCad files are references and test input.
5. **Linux is the supported platform for now.** Windows and macOS packaging
   wait until the port is usable.
6. **Real projects are reference fixtures.** `mesh_hand` and `sdr_display` are
   read-only validation inputs. Never write to the user's working copies.
   Add reduced, redistributable fixtures to the repository for automated tests.
7. **Extra KaiCad features come later.** Do not spend porting time on extra
   features until the KiCad 10 port is complete.

## Definition of done

The port is complete when a KiCad 10 user can do all of these inside KaiCad
without KiCad installed:

- create, open, edit and save a complete project with schematic and board
  linked in one project document;
- place and edit symbols, wires, labels, buses, sheets and all schematic
  objects, then run full ERC;
- place footprints and edit all board objects, stackups, rules, zones and
  routes, then run full DRC;
- use the Symbol Editor, Footprint Editor, CvPcb, GerbView, Page Layout Editor,
  PCB Calculator and 3D Viewer;
- produce the same project file set that KiCad 10 reads without repair or
  data loss;
- run the ported command-line and job workflows;
- use the ported import/export formats and shared settings that those
  workflows require.

Fabrication and manufacturing outputs, simulation, scripting and plugin
execution remain part of full KiCad parity. They are deferred from the first
editor-porting pass. See [Deferred work](#deferred-work).

## Working rules

- Keep one project document as the source of truth. The schematic, board,
  libraries and settings must not drift into separate documents with no link.
- Put engineering logic in headless crates. The GUI is a thin adapter.
- Make every edit atomic and undoable. A failed edit must not change the
  document.
- Keep deterministic operations deterministic. Do not add unseeded
  randomness, input-order dependence or unordered map iteration to geometry,
  netlisting, routing, DRC or export.
- Validate every parser and writer against KiCad 10 files. Passing KaiCad's
  own round trip is not enough.
- Update this plan and the status documents when a phase gate passes. Do not
  leave "schematic-only" or "board editor disabled" claims in active docs
  after the code no longer matches them.

## Baseline

The current tree has a launcher, a partial schematic editor, a standalone
partial PCB editor, KiCad file interchange with preserved source data, netlist
and connectivity engines, DRC and routing engines, and a software renderer.
The detailed gaps are in [KICAD_SOURCE_AUDIT.md](KICAD_SOURCE_AUDIT.md).

Before using that audit as a work queue, Phase 0 must re-check it against the
current tree. Existing guides disagree with the code about whether the board
editor is available, and the documented test count is stale. Treat the code
and a fresh test run as the baseline, not old status prose.

## Delivery sequence

Each phase ends with a usable workflow and a gate that must pass before the
next phase starts.

### Phase 0 — Truthful baseline and shared foundation

**Goal:** One project model, one compatibility harness and one honest status
document.

Scope:

- Re-run the build, tests, Clippy, formatting and documentation checks on a
  machine with the Rust toolchain. Record the real counts.
- Reconcile the conflicting editor-status claims in `README.md`,
  `docs/TODO.md`, `docs/DEVELOPMENT.md` and the comparison documents.
- Define the unified project document that owns schematic, board, libraries,
  project settings and file paths. Keep stable KiCad identities across saves.
- Decide how source-preserved data is retained and re-emitted for every
  supported KiCad file type. Add tests for edit, save and reopen in KiCad 10.
- Build a compatibility harness around `kicad-cli` and a versioned corpus:
  KiCad 8 and KiCad 10 fixtures, template projects, and reduced fixtures from
  `mesh_hand` and `sdr_display`.
- Add a read-only guard for external fixture paths. Tests must never modify
  them.
- Remove or isolate stale duplicate state paths so the GUI, CLI and tests use
  the same model and serializers.

Gate:

- One project opens, edits, saves and reopens in KiCad 10 with no data loss
  and no KiCad syntax errors.
- The test suite runs in CI with real counts and no stale status claims.
- The project model and compatibility harness are documented in
  [ARCHITECTURE.md](ARCHITECTURE.md) and [DEVELOPMENT.md](DEVELOPMENT.md).

### Phase 1 — Project manager and project interchange

**Goal:** KiCad 10 projects open and save as complete projects.

Scope:

- Finish the Project Manager workflows: new/open/save, recent projects,
  project settings, templates, archive/import, upgrade/downgrade paths and
  project-local library tables.
- Load and save every file in a project as one transaction where possible.
- Model project settings that editors need: net classes, board setup, title
  blocks, drawing sheets, custom rules, layer presets, BOM and variant data.
- Add recovery, backups and local history.
- Keep project file preservation for settings that are not yet modeled.

Gate:

- A multi-sheet KiCad 10 project with board, libraries, tables and project
  settings saves and reopens in KiCad 10.
- A project copied from a reviewer's set opens in KaiCad, saves, and passes
  KiCad 10's load, ERC and DRC parsing.

### Phase 2 — Schematic capture and symbol libraries

**Goal:** The schematic editor matches KiCad 10 for capture, editing and ERC.

Scope:

- Complete all schematic item types: symbols, pins, wires, buses, bus entries,
  junctions, no-connects, labels, net chains, directive labels, rule areas,
  text, text boxes, tables, images, shapes, arcs, Beziers and groups.
- Complete the editing tools: selection modes, drag and connected drag,
  collision handling, arrays,
  align/distribute, lock/override, clipboard, attributes and bulk edit dialogs.
- Complete hierarchy and sheet workflows: reuse, instances, pages, sheet pins,
  annotation, title blocks and navigation.
- Complete connectivity and ERC: full KiCad net-name rules, all ERC providers,
  the editable pin-conflict matrix, exclusions, severity settings and marker
  navigation.
- Build the Symbol Editor and full symbol library manager: create/edit
  symbols, pins, units, body styles, fields, derived symbols, rescue/remap,
  library tables, library browser and library synchronization.
- Complete schematic outputs that feed the board workflow: netlist, BOM data
  and schematic-to-board transfer. Plot and print exports belong to Phase 6.

**UI-41 status:** sheet-pin add/remove, modal U/V/F dialogs, BOM column
selection/grouping, editable pin-conflict overrides, net-class precedence and
schematic-to-PCB net-class membership transfer, PostScript/HPGL and all-sheet
bundle plotting, user global symbol-library table editing, and Symbol Editor
unit/body-style and polyline/arc/stroke/fill editing are implemented.

**UI-42 status:** derived symbols (`extends`), user system symbol-library table
editing, pin drag semantics, drag-net collision markers, File → Print,
side-by-side Compare, sibling project/board loading and two-way cross-probing
are implemented. Track/clearance transfer, deeper back annotation and full
library synchronization remain open.

**UI-43 status:** board footprint `(path ...)` links and path-first forward
annotation, Tools → Update Schematic from PCB reference/value back annotation,
Change Symbols, Rescue Symbols (`rescue.kicad_sym` plus `Rescue` table entry),
Remap Legacy Library Symbols, netlist compare lines and geometric compare
highlight overlays are implemented. Track/clearance transfer, footprint-field
and geographic back annotation, SDF compare, a full library browser and
footprint library sync remain open.

**UI-44 status:** back annotation copies footprint `Library:Name` assignments
and updates existing symbol fields that match board footprint `(property ...)`
fields; forward annotation opens an options dialog with re-link-by-reference
and delete-unlinked-footprints options persisted in project settings.
Geographic re-annotation, the timestamp link file, creation of missing symbol
fields, a removal preview and track/clearance or pad-net/track transfer remain
open at that point.

**UI-45 status:** back annotation creates missing symbol fields with derived
placements; the forward-annotation dialog previews the footprints to delete;
project net-class clearance, track-width, via and differential-pair limits
copy into matching board classes; compare geometry covers all sheets, sheet
graphics, directive labels and sheet pins, with a Sheet selector. Geographic
re-annotation, the timestamp link file, pad-net/track back annotation and
custom net constraints remain open at that point.

**UI-46 status:** PCB Editor Tools → Geographical Reannotate... assigns board
references from footprint positions; KiCad CMP footprint-association files
export and import; back annotation renames schematic net labels from board
pad and touching track/via net names. SDF compare, a full library browser and
footprint library sync remain open.

**UI-47 status:** Schematic Setup edits project net-class patterns (`*`/`?`
wildcards) and explicit net-to-class assignments stored in `.kicad_pro`
`net_settings`; forward annotation applies them to board nets, creating
missing classes without limits and keeping existing memberships. SDF compare,
class-driven colors/DRC, a full library browser and footprint library sync
remain open.

Gate:

- A small circuit can be drawn from scratch, ERC-checked, saved, and opened in
  KiCad 10 with the same connectivity.
- Imported KiCad 10 schematics can be edited, saved, reopened in KiCad 10 and
  checked with ERC without losing unmodelled data.
- The reduced `mesh_hand` and `sdr_display` fixtures pass the same checks.

### Phase 3 — Schematic-to-board integration

**Goal:** Schematic edits drive the board, and the board reports back.

Scope:

- Link components, symbols, footprints and pads with stable identities.
- Add forward annotation ("Update PCB from Schematic") and back annotation.
  (Forward annotation matches by footprint path then reference, its options dialog can re-link by reference or delete and preview unlinked footprints, and it copies project net-class limits; Tools → Update Schematic from PCB copies references, values, footprint links and matching fields, creates missing fields and renames labels from board pad/track nets. PCB geographical re-annotation and KiCad CMP footprint-association export/import exist; project net-class patterns and explicit assignments are editable and apply during forward annotation.)
- Add the standalone/batch Assign Footprints workflow and auto-association
  rules, equivalent to CvPcb where required.
- Add ratsnest generation and display and net-class/rule transfer from
  schematic to board; component/footprint and net cross-probing exist, while
  pin/pad highlighting remains open.
- Make schematic and board share one undoable project history for linked
  operations.

Gate:

- A schematic change updates the board without losing placement or routing.
- Cross-probing selects the same component/footprint or net in both editors
  (implemented for the documented selection mapping).
- KiCad 10 reopens the linked project with matching nets, footprints and
  references.

### Phase 4 — PCB editing, footprint libraries and verification

**Goal:** The board editor matches KiCad 10 for layout and checking.

Scope:

- Complete board objects and editing commands: footprints, pads, pad stacks,
  custom pads, tracks, vias, arcs, zones, keepouts, dimensions, text, tables,
  images, targets, groups, edge cuts, board setup, stackup and layer
  management.
- Bring zone drawing and copper pouring to semantic parity, including priority,
  thermals, islands, net ties, rule areas and keepouts.
- Port the interactive router: live route preview, walkaround, shove,
  multi-drag, via/layer switching, differential pairs, length/delay tuning,
  meanders, teardrops, via stitching and Specctra import/export where it
  belongs to routing.
- Port the full DRC provider set, the custom-rule parser and condition engine,
  rule editor, exclusions, severities, courtyard checks and marker UI.
- Build the Footprint Editor, footprint library manager, footprint checker,
  wizards and library exchange.
- Support 3D model references and model-aware board data. Visual 3D rendering
  can stay on the CPU renderer until the 3D Viewer phase.

Gate:

- A KiCad 10 board with zones, custom rules, multi-layer routing and
  footprints opens, edits, runs DRC, saves and reopens in KiCad 10.
- KiCad 10 DRC accepts the saved board and reports the same rule categories.
- The reduced `mesh_hand` board passes the same checks, with no writes to the
  original.

### Phase 5 — Companion tools and shared infrastructure

**Goal:** Close the non-editor applications and shared systems that KiCad users
expect.

Scope, in dependency order:

1. Shared drawing-sheet, stroke-font and plotting foundations. Page Layout
   Editor and custom `.kicad_wks` sheets.
2. GerbView: Gerber and Excellon input, layers, X2 attributes, inspection,
   diff and export-to-board.
3. 3D Viewer with STEP/VRML/IDF/X3D model loading and caching. Use the CPU
   renderer while GPU work stays deferred.
4. PCB Calculator: all calculators and transmission-line equations.
5. Importers for the supported KiCad legacy and third-party schematic/board
   formats, as time allows after the native KiCad 10 formats are complete.
6. Simulation integration, including SPICE/IBIS libraries, simulators and
   waveform UI.
7. Preferences, hotkeys, grid/color/panel persistence, library tables and
   other shared settings that editors need.

Gate:

- Each companion tool has a headless engine test and a Studio workflow.
- Files it writes are accepted by KiCad 10 tools where the format is shared.
- The shared settings model is used by the editors, not duplicated per dialog.

### Phase 6 — Automation, outputs and release parity

**Goal:** Scripted and production workflows match KiCad 10.

Scope:

- Port the `kicad-cli` command families and the jobset runner.
- Port comparison, merge and git workflows needed for review.
- Port the supported IPC/API and scripting boundary. Do not load untrusted
  native plugin code until a sandbox and signing design exists.
- Port plot, print, BOM, Gerber, drill, pick-and-place and other fabrication
  and assembly outputs.
- Finish packaging, install layout, file associations, recovery and release
  checks on Linux.

Gate:

- Common reviewer scripts using KiCad 10 command-line tools have KaiCad
  equivalents.
- Output packages generated by KaiCad pass the same checks as KiCad 10 output
  for the supported formats.
- A full project can go from schematic to production outputs on Linux without
  KiCad.

## Deferred work

These items are out of scope for the first porting pass. They remain part of
full KiCad parity or later KaiCad work and must not block editor parity:

- AI features, including kAI suggestion generation.
- Collaboration transport, accounts and cloud sync.
- Dynamic plugin loading, plugin execution, PCM downloads and third-party
  plugin UI.
- Vulkan/GPU rendering and high-end real-time 3D rendering.
- Fabrication and manufacturing outputs. They are listed in Phase 6 for final
  parity but are not started in the first pass.
- Any extra KaiCad feature that KiCad does not have. Those come after full
  KiCad parity.

## Immediate next actions

1. Run the real build and test baseline on the development machine and record
   the true counts.
2. Fix the status documents that still describe a schematic-only build.
3. Agree the unified project document and file-ownership rules before adding
   more editor features.
4. Add the read-only compatibility harness and the reduced fixture set.
5. Start Phase 1 file and project-model work only after the Phase 0 gate
   passes.

This document is a plan only. It does not change code or claim that any phase
is complete.
