# KaiCad — Editor Parity Implementation Plan

## Status and scope

**Status:** M0, M1 and the bounded UI-1/UI-2/UI-3/UI-4/UI-5/UI-6 visual and
interaction increments are implemented and verified (487 workspace tests). The
remaining M2 symbol fidelity/hit-testing work is the next schematic increment;
a bounded standalone PCB slice can proceed in parallel.
This plan does not claim KiCad feature parity.

This document breaks the editor portions of the
[KiCad parity program](TODO.md#kicad-parity-program) into testable vertical slices. The gap
inventories remain in the [schematic comparison](SCHEMATIC_EDITOR_COMPARISON.md)
and [PCB comparison](PCB_EDITOR_COMPARISON.md). The existing P2 interchange
milestone is complete for its documented subset; completing these editor
milestones must not be confused with supporting every KiCad file construct.

“Parity” here means usable editing workflows plus tested save/reopen fidelity,
not identical menus, shortcuts or rendering pixels.

## Baseline

KaiCad already has reusable schematic, PCB, routing, DRC, library and KiCad
interchange engines. Studio can open supported board and schematic files, edit
some objects and retain many unmodelled KiCad constructs. A KiCad-style dark
shell surrounds a light schematic sheet and dark PCB canvas. The schematic has
Select/Wire/Junction/No-Connect/Local Label/Global Label tools, continuous
wire-chain preview/one-step commit, no-connect toggling, root-sheet
selection/deletion, existing Value/Footprint editing and shared undo/redo.
Resolved symbols render library bodies/pins, placed Reference/Value fields,
read-only child-sheet pin labels and zoom-scaled text; hit testing still uses
placeholder bounds. The PCB exposes grid/layer visibility,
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
the current verified workspace total is 487.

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

### M2 — Real library symbol graphics, pin geometry and component transforms

**Partial groundwork:** UI-6 added parsed rectangle/polyline/circle body
rendering, pin lines/names/numbers, Reference/Value field placement/font/
justify, read-only sheet-pin rendering and zoom-scaled text. Body/pin-aware hit
testing, arc/text graphics and full pin style coverage remain.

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

- Add a symbol chooser backed by an explicit `.kicad_sym` file or a project
  library table. Scope the first browser honestly; global/system library
  discovery is separate work.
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

**Status: planned; may proceed in parallel with schematic M2–M4.** This is
manual board editing, not schematic-derived connectivity, forward annotation or
a ratsnest.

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

**Gate:** a blank board can receive two explicit-file footprints, board-local
net assignments and a routed connection; each edit is independently undoable,
and `.kicad_pcb` save/reopen preserves IDs, nets, geometry and retained source.
This gate does not require a schematic netlist or a native window.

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
- Add footprint placement from a chooser, cancellation and undo/redo; add
  pad-pin mapping, unplaced/missing-net reporting, a basic ratsnest and basic
  schematic/PCB cross-probing.

**Gate:** a small circuit can be captured, ERC-checked, transferred to a board,
assigned footprints, partially routed and saved/reopened as a KiCad project
without replacing the remaining schematic or board source with an empty model.

### PCB-2 — Core object and route editing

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

### PCB-3 — Board shapes and constrained copper

- Add outline/text/zone/property editing and actual copper pouring/clearance
  integration with DRC. Do not call retained zone fill polygons a new pour.
- Add keepouts, net classes, differential pairs and custom constraints with
  unit-aware validated inputs; retain rules Studio does not yet expose.
- Treat physical stackup editing as a separate data-model increment: ordered
  copper layer IDs alone are not dielectric/material/thickness/finish support.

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

### Later — Remaining parity classes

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
