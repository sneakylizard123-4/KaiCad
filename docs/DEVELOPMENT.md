# Development Guide

Practical instructions for building, testing and hacking on KaiCad. See the
[documentation index](README.md) for the complete documentation map.

All Cargo packages are grouped under `crates/`. Package names are unchanged, so
commands such as `cargo test -p core` still work from the repository root. Source
paths in this guide use the new `crates/<package>/...` layout.

> KaiCad is **pre-alpha**. The data model, schematic and PCB engines, routing,
> software renderer, persistence, collaboration primitives and a desktop GUI
> editor/inspection shell are implemented and tested, together with a supported
> `.kicad_pcb`, `.kicad_sch`, `.kicad_mod` and `.kicad_pro` file interchange.
> Full semantic KiCad project compatibility, full board/schematic editing, the
> Vulkan GPU backend, AI generation and real-time transport are not. See [`ARCHITECTURE.md`](ARCHITECTURE.md) for
> details.
>
> **Current state:** Weeks 1–15, the Phase 2 PCB/renderer scope, the first
> Studio editing increment and the P2 KiCad interoperability milestone are
> complete (702 tests, clippy/fmt/doc clean). Week 16 release
> hardening is described in the [Week 16 brief](TODO.md#week-16--foundation-release-readiness);
> full KiCad parity is tracked separately in the
> [KiCad parity program](TODO.md#kicad-parity-program).

## Prerequisites

### All platforms

- [Rustup](https://rustup.rs/) — `rust-toolchain.toml` pins the `stable`
  channel with the `rustfmt` and `clippy` components, so rustup installs the
  right toolchain automatically.
- Git.
- A C linker (`cc`/`clang` or MSVC `link.exe`).

### Linux

Ubuntu/Debian:

```bash
sudo apt-get update
sudo apt-get install build-essential pkg-config libssl-dev libudev-dev \
    libvulkan-dev vulkan-tools
```

Fedora:

```bash
sudo dnf install gcc pkgconf-pkg-config openssl-devel systemd-devel \
    vulkan-loader-devel vulkan-tools
```

Arch:

```bash
sudo pacman -S base-devel pkgconf openssl systemd-libs \
    vulkan-icd-loader vulkan-tools
```

`libssl`/`libudev` are not linked by any crate today; they are listed because
future OS integration and the Vulkan GPU backend will need them. The current
software renderer is pure Rust and needs no Vulkan runtime.

### macOS

```bash
brew install pkg-config openssl
```

Install the Vulkan SDK (which provides MoltenVK) from
<https://vulkan.lunarg.com/> only if you intend to work on the future GPU
backend; the current software renderer does not need it.

### Windows

- Visual Studio Build Tools with the "Desktop development with C++" workload.
- The Vulkan SDK from <https://vulkan.lunarg.com/> only for future GPU-backend work.
- Rustup using the `stable-x86_64-pc-windows-msvc` toolchain.

### Vulkan runtime

`renderer` keeps `ash` for the future Vulkan backend, but its current software
rendering path never loads the loader. Building and running the renderer need
no Vulkan SDK. For future GPU work, install a loader plus an ICD (Mesa, NVIDIA,
AMD or MoltenVK) and verify with `vulkaninfo --summary`.

### Desktop GUI runtime

The `gui` crate builds the native KaiCad Studio window with eframe and glow.
Running it needs an X11 or Wayland session, an OpenGL-capable driver,
`libxkbcommon` and an XDG desktop portal (or `zenity`) for native open/save
dialogs on Linux; Windows and macOS use their system dialogs. It does not need
a Vulkan loader. Unit tests, `cargo check`, and the headless renderer run
without a display or native dialog.

## Toolchain

| File | Setting |
|------|---------|
| `rust-toolchain.toml` | `channel = "stable"`, components `rustfmt`, `clippy` |
| `rustfmt.toml` | edition 2024, max width 100, 4 spaces, Unix newlines |
| `clippy.toml` | `msrv = "1.85"` |
| root `Cargo.toml` | `resolver = "3"`, `rust-version = "1.85"`, workspace lints, dev/release profiles |

**MSRV:** edition 2024 requires Rust **1.85** or newer; `[workspace.package]
rust-version = "1.85"` records this for the whole workspace and `clippy.toml`
sets `msrv = "1.85"` so lints do not suggest newer APIs. Distro-packaged Rust
is often too old — use rustup.

**Lockfile:** `Cargo.lock` is committed to version control. The workspace
ships binaries, so the lockfile is part of the reproducible build. Do not add
it to `.gitignore`.

**Packaging:** `cargo package` refuses to run on a dirty working tree. When
checking packaging locally, use `cargo package --allow-dirty` (or commit
first).

## Commands

Run these from the workspace root (`/path/to/KaiCad`).

| Task | Command |
|------|---------|
| Type-check everything, including tests/benches/examples | `cargo check --workspace --all-targets` |
| Build everything | `cargo build --workspace --all-targets` |
| Run all tests | `cargo test --workspace` |
| Lint | `cargo clippy --workspace --all-targets` |
| Lint and fail on warnings (what CI does) | `cargo clippy --workspace --all-targets -- -D warnings` |
| Format | `cargo fmt --all` |
| Verify formatting without writing | `cargo fmt --all -- --check` |
| Build API documentation | `cargo doc --workspace --no-deps` |
| Run the application (banner + self-check) | `cargo run -p kai-cad` |
| Open the desktop GUI launcher | `cargo run -p gui` |
| Open a board directly in the GUI | `cargo run -p gui -- path/to/board.kicad_pcb` |
| Open a schematic directly in the GUI | `cargo run -p gui -- path/to/schematic.kicad_sch` |
| Import a supported KiCad PCB | `cargo run -p kai-cad -- pcb import board.kicad_pcb board.json` |
| Export a board as KiCad PCB | `cargo run -p kai-cad -- pcb export board.json board.kicad_pcb` |
| Import/export a KiCad schematic | `cargo run -p kai-cad -- sch import main.kicad_sch main.json` |
| Import/export a KiCad footprint | `cargo run -p kai-cad -- footprint import part.kicad_mod part.json` |
| Preserve a KiCad project file | `cargo run -p kai-cad -- project import project.kicad_pro project.json` |
| Round-trip a schematic hierarchy | `cargo run -p kai-cad -- project bundle project.kicad_pro output-dir` |
| Print CLI usage | `cargo run -p kai-cad -- --help` |
| Print the version | `cargo run -p kai-cad -- --version` |
| Build a release binary | `cargo build --workspace --release` |
| Run the store CRUD example | `cargo run -p store --example project_crud` |
| Parse a KiCad symbol library | `cargo run -p kicad-parser --example parse_library` |
| Check relative Markdown links | `python3 scripts/check_markdown_links.py` |
| Measure test coverage locally (after `cargo install cargo-llvm-cov`) | `cargo llvm-cov --workspace --all-targets --summary-only` |

Note that `--all-targets` is required to lint/check tests, examples and
benchmarks; a bare `cargo check` misses them.

## Tests

`cargo test --workspace` currently runs **854 tests**, all passing:

| Suite | Tests |
|-------|------:|
| `ai` (`src/lib.rs`) | 12 |
| `collab` (`src/lib.rs`) | 27 |
| `core` (`src/tests.rs`, `edit.rs`, `history.rs` and inline modules) | 71 |
| `gui` (`src/app.rs`, `editor.rs`, `file_picker.rs`, `footprint_catalog.rs`, `launcher.rs`, `launcher_ui.rs`, `local_history.rs`, `project_tree.rs`, `schematic.rs`, `schematic_compare.rs`, `schematic_library.rs`, `schematic_menu.rs`, `schematic_plot.rs`, `symbol_editor.rs`, `theme.rs`, `icons.rs`, `workspace.rs`, `demo.rs`, `document.rs`) | 352 |
| `kicad-parser` (`src/lib.rs`, `pcb.rs`, `schematic.rs`, `project.rs`, `library_table.rs`, corpus tests) | 91 |
| `pcb` (`src/lib.rs`, `annotation.rs`, `drc.rs`, `routing.rs`, `board.rs`, `ratsnest.rs` and modules) | 133 |
| `plugin` (`src/lib.rs` and inline modules) | 18 |
| `renderer` (`src/lib.rs`, `framebuffer.rs`, `stroke_font.rs` and modules) | 35 |
| `schematic` (`src/lib.rs` and modules) | 55 |
| `store` (`src/tests.rs`) | 38 |
| `crates/kai-cad/tests/smoke.rs` (cross-crate integration) | 22 |

Unit tests live next to the code (inline `#[cfg(test)] mod tests`, or
`src/tests.rs` for `core`). Cross-crate integration tests live in
`crates/kai-cad/tests/smoke.rs`: the workspace root is a virtual manifest, so a root
`tests/` directory would not be built.

## Running the binary

With no arguments, `kai-cad` prints a banner and runs a deterministic
self-check that calls every subsystem:

```bash
cargo run -p kai-cad
```

```text
KaiCad — Modern EDA Application in Rust
Version: 0.1.0 (pre-alpha)
License: GPL-3.0-or-later

subsystem self-check:
  core: project JSON round trip ok (500 bytes), history 3 undo / 0 redo, limit 2
  plugin: discovered 2, registered 2, deterministic order and validation ok
  schematic: 1 net(s), 1 connection(s), ERC valid=true, 0 violation(s), export 208 bytes
  pcb: outline 4 points, area 8000 mm^2, 2 layer(s), 2 copper layer(s), 1 footprint(s), DRC clean=true (1 violation(s) before fixing), routed 5 point(s), multi-layer 2 track(s)/2 via(s), shoved 1 track(s), interactive 1 track(s)
  renderer: software 2D/3D 640x480, 204020 / 71789 foreground pixels, vsync=true
  ai: endpoint=http://localhost:11434, deterministic validation=always, applied 1 change(s), undo/redo ok (tx 97f81c80)
  collab: 1 session(s), 3 participant(s), session version 1, history 1 entry, staged 1 -> 0
  store: created, loaded and deleted 1 project with its PCB design (schema v6), 2 plugin(s) persisted/2 enabled
  kicad-parser: loaded 1 symbol(s) from <temp path>.kicad_sym, PCB/schematic/footprint round trips ok
self-check: ok
```

`--help`/`-h` prints usage and exits; `--version`/`-V` prints `kai-cad
<version>` and exits. Both return exit code 0 without running the self-check.

The plugin registry is managed through `plugins` subcommands. `--db <path>`
selects the SQLite database and defaults to `kaicad.db`:

```bash
cargo run -p kai-cad -- plugins list
cargo run -p kai-cad -- plugins discover ./plugins --db my-project.db
cargo run -p kai-cad -- plugins show com.example.alpha --db my-project.db
cargo run -p kai-cad -- plugins disable com.example.alpha --db my-project.db
cargo run -p kai-cad -- plugins enable com.example.alpha --db my-project.db
```

`discover` validates every manifest before opening the database. `list` prints
`id`, `version`, state and comma-separated capabilities, one plugin per line.

## Running the desktop GUI

```bash
# Open the KaiCad Studio launcher
cargo run -p gui

# Open a KiCad board or schematic directly, bypassing the launcher
cargo run -p gui -- path/to/board.kicad_pcb
cargo run -p gui -- path/to/schematic.kicad_sch
```

Without a document path, the `kai-cad-gui` binary opens **KaiCad 0.1**, a Rust
port of the KiCad 10.99 Project Manager layout. It has the original left New/Open
toolbar, a 250 px **Project Files** pane and eight launcher rows with
KiCad's original 48 px icons. Schematic Editor opens KaiCad's schematic editor;
unavailable KiCad tools remain visibly disabled, and board rows report the
schematic-only build.
**File → Open Recent** stores up to ten `.kicad_pro` paths in
`$XDG_CONFIG_HOME/kaicad/recent_projects.json` (or `~/.config/kaicad/`) and can
be cleared. New/Open Project and schematic/board open/save use native OS file
dialogs (`rfd`), with mode-specific titles, filters, starting directories and
suggested file names. New Project defaults to creating a same-named folder,
appends `.kicad_pro` without discarding another extension, refuses to overwrite
an existing file and writes a root `.kicad_sch` stub. Opening or
creating a project loads a `ProjectBundle` and lists the project settings, root
and child schematics, board and library tables; connected schematic rows open in
the schematic editor. Dirty schematics prompt Save/Discard/Cancel before
switching, closing or quitting, and untitled documents defer the pending action
until Save As completes. Dropping a project loads it; dropping a board/schematic
opens that editor. Separate board/schematic recent-document state remains
session-only. Original launcher icons are unmodified CC-BY-SA-4.0 KiCad assets
with notices in `crates/gui/assets/launcher/`.

Both editors use a KiCad 10-style dark shell: menu and icon toolbars above the
canvas, a narrow left tool palette, a tabbed dock on the right and a
coordinate/grid/zoom/units status bar. The schematic editor uses the eight
KiCad schematic menus (matching `eeschema/menubar.cpp`) and adds the
**Schematic Hierarchy** pane (menu label Hierarchy Navigator) and an automatic
Selection Filter on the left, **Appearance**/**Properties** tabs in the right
dock, and an independent **Search** bottom pane hidden by default; `Ctrl+H`
toggles Schematic Hierarchy and `Ctrl+G` toggles Search. The PCB
canvas uses KiCad's default near-black palette; the schematic retains its light
worksheet. The board Appearance dock controls the visible grid, grid pitch and
visibility of every board layer (copper first, then silkscreen, fabrication,
courtyard, mask, edge and other layers); the same filter applies to the 2D and
3D views, and the 3D view shows "Rendering 3D view…" while its image is
prepared. The Appearance dock also has a "Show DRC markers" checkbox; markers
stay hidden until a DRC run (Properties Run DRC, Inspect menu, or `F5`) or a
violation is selected, and they reset when a board opens or is replaced.
Footprint silkscreen/fabrication/courtyard graphics and visible
Reference/Value field text are drawn in the 2D view with KiCad-like layer
colours and a small built-in stroke font. Properties contains the document path, routing,
selection, summary, rules and DRC controls. Board nets can be created by name as undoable edits;
DRC locations can be clicked to centre the canvas on the violation. The centre
panel is a live texture rendered by the deterministic software rasterizer. The
2D view starts fitted; the wheel zooms at the pointer, middle-drag pans,
primary-drag pans the board view in Select, and Fit (or `0`) restores the fitted view. Boards
open from the Document path field, the File menu, a dropped file, or a
command-line path. `.kicad_pcb` is the native format: Save writes it through
`kicad-parser`, preserving constructs the editor does not model. `.json` is
accepted when interoperability or debugging needs an explicit KaiCad board
document.

**Schematic workspace.** File → New/Open schematic switches Studio to the
schematic document. The light canvas draws wires, junctions, local/global and
parsed hierarchical labels, no-connects, child-sheet symbols with pin labels and
markers, resolved library symbol bodies/pins, and Reference/Value fields at
parsed KiCad placements (position, rotation, font size and justification).
Unresolved symbols use placeholders. Text and text offsets use millimetre sizes
and scale with zoom, with wheel zoom, drag panning and `+`/`-`/`0` controls.
Dragging the selected schematic object previews a 1.27 mm grid-snapped move
(Shift bypasses snap) and commits one undoable edit on release; dragging a
selected wire vertex previews the moved vertex and commits the edit with
attached objects on release. The wire context menu splits the wire or inserts a
single-bend or two-bend 45-degree dogleg; dragging a T point reshapes the
through-wire. Dragging elsewhere pans and Esc cancels an active drag. `V`
opens Edit Value for a selected component, `W` draws continuous wire chains, `J`
places junctions, `Q` places or removes no-connects, and `L`/`Ctrl+L` place
local/global labels using the editable label-name field. In Wire mode each
click fixes a vertex, double-click, `Enter` or `End` commits the whole chain as
one undo step, and `Backspace` removes the last fixed vertex. Holding `Shift`
bypasses the grid for both the rubber-band preview and committed points; only
the finished chain enters document history. Select mode hit-tests resolved
component bodies and pins, active-sheet wires, junctions, no-connects and labels
by stable UUID. The Selection Filter has no visibility toggle and shows while
the Schematic Hierarchy pane or Properties is visible; it limits which object
types the Select tool can hit.
The Properties dock edits existing component Reference/Value/Footprint and
general/custom fields with one-step Apply and supports adding/removing custom
fields; missing core fields are not created. Shift/Ctrl clicks extend selection,
Rectangle mode drags a selection box, and Cut/Copy/Paste/Duplicate create fresh
IDs in one undo step; Annotate fills unannotated and duplicate references.
Arrow keys nudge selected active-sheet objects by 1.27 mm, `R`/`Shift+R` rotate
components, `X`/`Y` mirror them and `Delete` removes the selection (keeping
`lib_symbols` when components are deleted). Wire drawing snaps to pins, wire
endpoints and junctions, adds automatic junctions at T connections and supports
free/90°/45° line modes. Placement uses the same 1.27 mm snap as wires, and all
supported edits share bounded `Ctrl+Z`/`Ctrl+Shift+Z` document history (`Ctrl+Y`
is also accepted). `.kicad_sch` hierarchy files are loaded and saved through
`kicad-parser`, retaining unmodelled nodes. The menu bar mirrors
`eeschema/menubar.cpp` and lists enabled commands with their active shortcuts;
the Search bottom pane filters symbols and active-sheet labels, Enter selects and
centers the first result, and Replace All edits component fields and label names.
Zoom to Selected Objects fits the selection.

Project `sym-lib-table` libraries load into a searchable symbol/power chooser with
unit/body-style selection, deterministic references, embedded `lib_symbols` and
repeatable placement. KiCad's installed default symbol library table is included
automatically as read-only defaults; project libraries shadow same-named
defaults, chooser rows use a lazily built cached index, and definitions load on
demand. Recursive child-sheet files load and save; the Hierarchy
pane and canvas double-click switch the active edit sheet, Back/Up/Forward and
breadcrumb paths work, new child sheets get unique files, hierarchical labels can
be placed and sheet pins synchronize atomically; Sheet Properties adds and
removes pins in the same undoable edit. Field visibility, font size,
angle and X/Y are editable, `U`/`V`/`F` open modal field dialogs, and the
Symbol Fields Table edits Value/Footprint in bulk; BOM export uses persisted
built-in/custom column choices and optional grouping of identical rows;
right-click canvas menus offer transform, edit, highlight, delete and sheet
actions. Deterministic geometry-derived connectivity links pins, wires,
junctions, labels, power symbols and sheet pins; Net Navigator highlights selected
nets, and the Electrical Rules Checker window shows findings with markers and
go-to-sheet links. The launcher writes a sibling `.bak` before overwriting a
schematic, keeps a hidden autosave snapshot while dirty and stores schematic
display settings under the `.kicad_pro` `kaicad` key. Bus aliases parse and
round-trip, and `C` or the bus context menu unfolds a member into a bus entry,
wire and local label in one undo step and continues wiring; bus-net synthesis
and 30 bus-aware ERC rules cover member and conflict checks, directive labels
and rule areas resolve net/component classes, and project net settings drive
`undefined_netclass` ERC. Connected drag keeps attached wire ends and markers,
wire start/end points edit in Properties, selected wire vertices drag with live
preview, split and 45°/multi-bend dogleg context actions edit wire geometry, T
connections reshape when their shared point moves, and automatic junctions
normalize after edits; whole wire segments drag with live preview and junction
maintenance, connected drag previews attached wires and labels live, and field
text drags directly with grid snap. Symbol Properties edits Pin Functions rows
and opens a Simulation Model dialog for `Sim.*` SPICE fields. The Symbol Editor
shows a preview canvas and validation list and edits pin/graphic unit and body
style, polyline/arc geometry, stroke width and fill. Project and user global
symbol-library tables edit in Manage Symbol Libraries; project libraries shadow
global ones, which shadow installed defaults. File → Plot writes SVG, PDF,
PostScript or HPGL, or all loaded sheets as a bundle. Lasso selection selects fully
enclosed objects with a freehand polygon; the Net Navigator lists derived
class assignments; pin-conflict pair overrides and net-class precedence edit in
Preferences/Schematic Setup. Pin selection, pin drag semantics, drag-net
collision markers, derived symbols, user system library tables, File → Print,
side-by-side Compare, two-way cross-probing (with sibling project/board loading
on direct open), footprint path links, reference/value back annotation,
Change Symbols, Rescue Symbols and Remap Legacy Library Symbols (UI-43),
footprint-assignment/matching-field back annotation and the forward-annotation
options dialog (UI-44), plus missing-field creation, the removal preview,
project net-class limit transfer and all-sheet/graphic compare overlays
(UI-45), and geographic board re-annotation, CMP footprint-association
files and pad-net/track back annotation (UI-46), plus editable project
net-class patterns and explicit assignments applied by forward annotation
(UI-47), are implemented. Class-driven colors/DRC, complete rule-area
semantics, remaining graphic tool dialogs and text boxes/tables/images and a
full symbol library manager/editor are not implemented. Forward annotation (Tools → Update PCB
from Schematic... or `F8`) opens an options dialog with a removal preview and
updates footprints, values, nets, pad nets, net-class limits and net-class
membership (with the configured precedence) in the project board, matching
footprints by path first and then reference designator unless
re-link-by-reference is chosen.

In the 2D board view, select **Route**, a copper layer, a net and a width, then
click a start point and a destination. A click within 2 mm of a pad snaps to its
centre and adopts its net. The grid router adds copper immediately, runs DRC
before applying it, and stores a board snapshot for undo. A route that adds a
new DRC finding is rejected without changing the board.

In **Select** mode, a click selects a footprint, track or via and highlights it
on the canvas. Arrow keys nudge the selection by 0.5 mm, `Ctrl+R` rotates a
footprint by 90 degrees, `F` flips it between `F.Cu` and `B.Cu`, and `Del`
deletes it. Every move, rotation, flip and deletion is one undoable board edit
and re-runs DRC. The inspector shows the selected object and exposes the same
commands as buttons. This remains a first editor increment: there is no route
preview, footprint placement from a library, pad/via editing, symbol placement
inside schematics or project-wide file navigation yet.

| Input | Action |
|-------|--------|
| `Ctrl+N` | new schematic |
| `Ctrl+O` | open the active document's native file picker |
| `Ctrl+S` | save the active document, or open Save As |
| `Ctrl+Shift+S` | open Save As for the schematic |
| `Ctrl+Q` | quit Studio (prompting on unsaved changes) |
| Mouse wheel | zoom the 2D board view or schematic at the pointer |
| Middle-drag, or primary-drag in Select away from the selected schematic object | pan the 2D view |
| `+` / `-` | zoom in / out |
| `0` / `Ctrl+0` | fit the board or schematic |
| `Ctrl+Home` | zoom to all schematic objects |
| `Ctrl+G` | toggle the schematic Search bottom pane |
| `Ctrl+H` | toggle the Schematic Hierarchy pane |
| `Ctrl+R` | refresh the schematic |
| `Ctrl+Shift+A` | clear the schematic selection |
| `V` | open Edit Value (Properties) for a selected schematic component |
| `W` | switch the schematic workspace to Wire |
| `J` / `Q` | place a schematic junction / toggle a no-connect |
| `B` / `I` / `Z` / `T` | select Bus, Draw Lines, Wire-to-Bus Entry or text-note tool |
| `C` | open Unfold from Bus for the bus under the cursor or selected bus; next click places entry, wire and label |
| `L` / `Ctrl+L` | place a local / global schematic label |
| Click in the schematic Wire tool | start a chain or append a fixed vertex |
| Double-click / `Enter` / `End` in Wire | finish the whole wire chain as one undoable edit |
| `Backspace` in Wire | remove the last fixed preview vertex |
| `Shift` while wiring | bypass the 1.27 mm grid for preview and clicks |
| Double-click in another placement tool | finish placement and return to Select |
| Click in a schematic placement tool | place the selected junction, no-connect or label |
| Primary-drag on the selected schematic object | move it with 1.27 mm grid snap in one undoable edit; Shift bypasses snap |
| Primary-drag elsewhere, or middle-drag, in the schematic | pan the schematic canvas |
| Click in schematic Select | select a component by body/pin geometry, or an active-sheet wire, junction, no-connect or label |
| Click in board Select | select a footprint, track or via |
| Arrow keys | nudge the board selection by 0.5 mm |
| `Ctrl+R` | rotate the selected board footprint by 90 degrees; refresh the schematic |
| `F` | flip the selected board footprint between board sides |
| `Del` | delete the selected schematic wire/junction/no-connect/label or board object |
| `Ctrl+Z` | undo the last committed edit, or remove the last wire-preview vertex |
| `Ctrl+Shift+Z` (or `Ctrl+Y`) | redo the last board or schematic edit |
| `F5` | run DRC |
| `R` | toggle board Select / Route |
| `Esc` | cancel a pending route/wire or active drag, leave a tool or clear the selection |
| Drop a file on the window | open that board |

Current limits: footprint, pad and via editing are not implemented; the 3D
view auto-fits the board while the 2D views support zoom and pan; remaining
graphic tool dialogs and text boxes/tables/images, schematic-to-PCB
track/clearance rule transfer, class-driven colors/DRC, complete rule-area
semantics, a full symbol library manager/editor beyond the dialog editor, and
full import/export workflows and SDF compare are not implemented (project
net-class patterns and explicit assignment editing landed in UI-47;
reference/value, footprint-link, field and
pad/track-net back annotation exist, KiCad CMP footprint-association files
export and import, PCB geographical re-annotation assigns references from
position, and forward annotation of footprints, values, nets, pad nets,
net-class limits and membership matches by footprint path then reference
designator, with a dialog for re-link-by-reference, deleting unlinked
footprints and previewing the deletion list). Schematic/board cross-probing
runs through the persisted `kaicad.cross_probing` preference; direct schematic
or board open attaches the sibling project and companion document; File → Print
pipes a plotted PDF to the configured printer command; the Symbol Editor saves
derived symbols with `(extends)`; and side-by-side Compare draws current and
compared schematics;
native open/save
dialogs use the XDG desktop portal (with zenity fallback) on Linux and system
dialogs on Windows/macOS; the KiCad-style icons are drawn in code and are not KiCad's original bitmap assets. `.kicad_pcb` and
`.kicad_sch` are the native Studio formats, while board `.json` is optional. The board viewport is capped at 2048 pixels on its
longest side. The window uses OpenGL through eframe; board pixels still come
from the CPU renderer, and no Vulkan loader is required.

## Examples

Examples live in each package under `crates/<crate>/examples/`. The workspace root is
a virtual manifest (no `[package]`), so a root-level `examples/` directory
would **not** be built by Cargo.

```bash
# Build a Project, serialize it to pretty JSON, deserialize it and verify it
cargo run -p core --example project_roundtrip

# Construct a board outline, layer stack, track and DRC report
cargo run -p pcb --example board_outline

# Create, list, load, update and delete a project in a SQLite database
cargo run -p store --example project_crud

# Parse a KiCad symbol library and print a summary
cargo run -p kicad-parser --example parse_library

# Convert a supported KiCad PCB through the CLI
cargo run -p kai-cad -- pcb import board.kicad_pcb board.json
cargo run -p kai-cad -- pcb export board.json board.kicad_pcb
cargo run -p kai-cad -- project bundle project.kicad_pro output-dir
```

List the examples of a package with:

```bash
cargo run -p core --example
```

## Benchmarks

Benchmarks live in `crates/<crate>/benches/` and use
[Criterion](https://bheisler.github.io/criterion.rs/book/) with
`harness = false` (declared in `crates/core/Cargo.toml`).

```bash
# Compile the benchmark without running it
cargo bench -p core --no-run

# Run the serialization benchmarks (Criterion default: ~15-30 s total)
cargo bench -p core

# Run only one benchmark target, with a short measurement window
cargo bench -p core --bench serialization -- \
    --warm-up-time 0.2 --measurement-time 0.5 --sample-size 10
```

Criterion writes reports to `target/criterion/` (already ignored by
`.gitignore` via `target/`; `criterion/` is also ignored in case a custom
output directory is configured). Open `target/criterion/report/index.html` in a
browser after a run.

## Continuous integration

`.github/workflows/ci.yml` runs on every push and pull request targeting
`main`. It has a `Check` job and a `Coverage` job, both on `ubuntu-latest`.

The `Check` job runs:

1. `actions/checkout@v4`
2. `dtolnay/rust-toolchain@stable` with `rustfmt, clippy`
3. `Swatinem/rust-cache@v2`
4. `cargo fmt --all -- --check`
5. `python3 scripts/check_markdown_links.py` ("Check Markdown links")
6. `cargo check --workspace --all-targets`
7. `cargo clippy --workspace --all-targets -- -D warnings`
8. `cargo doc --workspace --no-deps` ("Build docs")
9. `cargo test --workspace`
10. `cargo build --workspace --release`

The `Coverage` job installs `llvm-tools-preview` and `cargo-llvm-cov`, runs
`cargo llvm-cov --workspace --all-targets --lcov --output-path lcov.info`,
prints the summary and uploads `lcov.info` as a `coverage-lcov` artifact.

`CARGO_TERM_COLOR` is set to `always` for readable logs. `-D warnings` is
passed to Clippy only, not through a global `RUSTFLAGS`, because global flags
also apply to dependencies and build scripts where warnings are not ours to
fix.

## Working on the next milestone

Weeks 1–15, the Phase 2 PCB/renderer scope, the first Studio editing
increment and the P2 KiCad interoperability milestone are finished; Week 16
hardens the CLI, adds user documentation and
performance baselines, and completes the release checklist. Before starting,
read the [Week 16 brief](TODO.md#week-16--foundation-release-readiness), which contains the API
requirements, acceptance criteria and verification commands. The existing JSON
persistence in `core::serialization` and the footprint-library format must keep
working while new persistence layers are added. Footprint placement, schematic
capture, full project-file compatibility and manufacturing outputs are parity
work, not Week 16 work; see the [KiCad parity program](TODO.md#kicad-parity-program). Keep the
current shell compiling and tested.

When a milestone changes the crate graph, commands or task status, update
`docs/ARCHITECTURE.md`, this guide and the plan/milestone sections of
`docs/TODO.md` in the same change.

## Troubleshooting

### `cargo` reports "Blocking waiting for file lock on build directory"

Two Cargo invocations are sharing the same `target/` directory (for example an
IDE running `cargo check` while you run `cargo test`). Wait for the other
process, or give one of them a private target directory:

```bash
CARGO_TARGET_DIR=target/my-task cargo test --workspace
```

The same applies to the package-cache lock (`Blocking waiting for file lock on
package cache`) while Cargo downloads dependencies.

### Vulkan loader or driver not found

Symptoms include `vulkaninfo` failing, or (once the Vulkan GPU backend is
implemented) `ash` failing to load `libvulkan.so.1` / `vulkan-1.dll` /
`libvulkan.dylib`. The current software renderer does not use the loader.
Install a Vulkan loader and an ICD, then check:

```bash
vulkaninfo --summary
VK_LOADER_DEBUG=all cargo run -p kai-cad   # verbose loader output
```

On headless machines, use a software ICD such as Mesa's `lavapipe`
(`mesa-vulkan-drivers` on Debian/Ubuntu).

### Tests and `panic = "abort"`

The root `Cargo.toml` sets `panic = "abort"` for the `dev` and `release`
profiles. Cargo ignores that setting for the `test` and `bench` profiles (the
test harness needs unwinding), so `cargo test --workspace` works normally.
Consequences:

- Do not add a custom profile that inherits `panic = "abort"` and then expect
  `#[should_panic]` tests to work.
- Release builds (`lto = true`, `opt-level = "z"`, `codegen-units = 1`) are
  slow to link; use dev builds while iterating.

### SQLite `bundled` build is slow the first time

`store` depends on `rusqlite` with the `bundled` feature, which compiles SQLite
from source. The first `cargo check -p store` or `cargo build --workspace` can
take a minute or two while `libsqlite3-sys` builds; later builds are
incremental. This feature avoids requiring a system `libsqlite3` and keeps CI
and Windows/macOS builds self-contained.

### KiCad import or export looks wrong

`kicad-parser` reads `.kicad_sym` symbol libraries, `.kicad_pcb` boards,
`.kicad_sch` schematics, `.kicad_mod` footprints and `.kicad_pro` project JSON.
It preserves many constructs it does not model, but it is not a full-fidelity
converter. `ProjectBundle` recursively follows child sheet files, library tables
and `${KIPRJMOD}` libraries. `sym-lib-table` and `fp-lib-table` entries are
parsed, rewritten and preserved with unknown nodes; global/user tables outside
the project directory are not edited. The schematic editor catalog separately
adds KiCad's installed stock symbol table as read-only defaults. Convert files through:

```bash
cargo run -p kai-cad -- pcb import board.kicad_pcb board.json
cargo run -p kai-cad -- pcb export board.json board.kicad_pcb
```

Import warnings on stderr are part of the result, not noise. Known limits:

- Zones, fills, keepouts, copper arcs, top-level line/rectangle/circle/arc/
  polygon/text graphics, standard pad shapes and project DRC rules are modeled
  semantically. DRC checks copper arcs, zone fills and keepouts. It applies
  project `min_clearance`, `min_track_width` and `min_via_annular_width`, the
  `.kicad_pro` Default and named netclass clearances (including explicit
  assignments and wildcard patterns), `min_copper_edge_clearance` against the
  board outline for tracks, arcs, vias, pads and zone fills, and KiCad's 0.5 µm
  clearance tolerance. Copper-to-edge checks and zone pouring use a 1 mm edge
  grid broad phase. Board outlines include footprint Edge.Cuts shapes and
  sample arcs finely enough to keep chord error below 0.25 µm; board export
  writes those footprint edges once. Through-hole pads with
  `remove_unused_layers` drop copper on unconnected inner layers, matching
  KiCad pad flashing. Non-plated through-hole pads have no copper in DRC,
  pouring, ratsnest or routing. The board ratsnest (`pcb::build_ratsnest`) uses
  the same copper layer and pad model to cluster same-net items and reports one
  line per missing connection; Studio caches it per board revision and draws it
  on the 2D canvas when Show ratsnest is on.
- Custom pad primitives, dimensions, groups, images, targets, some setup fields,
  unknown footprint metadata and 3D models are retained in the source document
  and re-emitted. Standard footprint fields and metadata are retained without
  conversion warnings. Footprint line/rect/circle/arc/polygon graphics and
  Reference/Value field placements are modeled and round-trip; the 2D view
  draws them with a simplified 3×5 stroke font and without field justification.
  DRC uses a custom pad's bounding rectangle, and routing still uses each pad's
  rectangle.
- Pad numbers, net names, layer tables and track/via UUIDs are preserved where
  KiCad supplies them. Net UUIDs are derived from net names because KiCad's net
  table has no UUID. KiCad 9 integer net codes and KiCad 10 name-only net
  references such as `(net "GND")` are both accepted; exports follow the source
  board's version.
- KiCad board files have no board-level UUID. KaiCad's internal design id is
  kept in its JSON format and is not written as a top-level `(uuid ...)` node,
  which KiCad rejects as an unknown board token.
- Symbol libraries use the file stem as the library name because KiCad files do
  not record one. Pin positions remain in KiCad symbol space; no axis
  conversion is applied.
- Symbol and pin ids are UUIDv5 derivations, so re-parsing the same library
  yields the same ids. If ids differ, check that the file content changed.

Malformed S-expressions return `ParseError::Syntax`; unreadable files return
`ParseError::Io`; valid but unrepresentable data is warned about through
`PcbImport::warnings`. None of these paths panics.

The file layer has been validated with KiCad 10.0.6: `kicad-cli sch export svg`
and `kicad-cli fp export svg` plotted generated files, and `sch erc` / `pcb drc`
parsed the generated schematic and board. For boards, `pcb export svg`,
`pcb export gerbers` and `pcb export drill` accepted the Studio demo and a
KiCad-upgraded `20260206` board before and after a KaiCad re-export. All 19
installed template boards and all 19 template project hierarchies with root
schematics were imported, exported/bundled, reopened and plotted by KiCad
10.0.6. The five-fixture corpus plus the template pass is evidence for the
documented subset, not a byte-for-byte or third-party-project guarantee;
custom pad primitives and dimensions remain source-preserved.

### KiCad netlist export looks wrong

`to_kicad_netlist` is export only; KaiCad never reads a KiCad netlist back.
Known limits:

- `value` and `footprint` are always empty because a `Netlist` carries no
  component properties yet.
- Components use `Symbol::name` as their reference. Net codes start at 1 and
  follow sorted `(name, id)` order, so insertion order never changes the bytes.
- A net whose pins resolve to no known symbol pin is still emitted, without
  nodes, so the caller can see every net in the netlist.
- Quotes, backslashes and line breaks are escaped, the document ends with
  exactly one `\n`, and repeated calls on the same netlist are byte identical.

If the output changes between runs, check that no upstream code reintroduced
`HashMap` iteration order into symbol or net collections.

### DRC results look wrong

`pcb::run_drc` is pure and deterministic: the same design and rules always
produce the same report, sorted by `(rule_id, objects)`. If a result surprises
you, check these semantics before changing a rule:

- Clearance is measured **edge to edge** on shared copper layers:
  tracks use `segment_distance - width_a / 2 - width_b / 2`, via-track pairs
  subtract the via radius, pads use their shape-aware local outline offset by
  the footprint position and rotated by `PadPosition::rotation`, and copper
  arcs are sampled as short segments. Tracks on other layers, non-copper
  layers and the **same net** are skipped, because same-net copper is an
  intentional connection. Pad-to-track and pad-to-via clearance is skipped
  when the nets match, and track-to-via clearance is skipped when
  `via.net_id` matches the track's net. Pads in one footprint are not compared
  with each other. Zone fills are checked against foreign tracks, arcs, vias
  and pads; keepouts reject covered tracks, arcs, vias, pads, footprints and
  copper fills.
- Limits live on `PcbDesign::rules` and serialize with the design. Every limit
  must be finite and greater than zero; `DrcRules::validate` checks this and
  `run_drc` reports an invalid set as a `drc-rules` error, then checks with the
  defaults so the rest of the report stays useful.
- `track-outside-board` and `via-outside-board` are disabled when the outline
  has fewer than three points, so an unnamed or empty board does not report
  every object as outside.
- An empty stackup means layer order is unknown, not that no layer is valid: a
  via only needs two distinct, existing copper layers. With a non-empty
  stackup, a via must span the first to the last copper layer in stackup order.
- `track-width` reports a non-finite or `<= 0` width as an error and widths
  below `DrcRules::min_track_width` as a warning. `via-drill` reports a
  non-finite or non-positive drill or diameter, a drill that is not smaller
  than its diameter, or a drill below `DrcRules::min_via_drill` as an error;
  a ring below `DrcRules::min_annular_ring` is only a warning. The ring limit
  is independent of `min_track_width`.
- Non-finite coordinates are reported by `track-path`; the distance helpers
  return `f64::INFINITY` for them, and clearance ignores non-finite distances
  or widths rather than calling them clear.
- `pad-size` reports a non-finite or non-positive pad width/height, and
  `pad-outside-board` checks every modeled outline point. Through-hole pads
  occupy every copper layer in the stackup; surface-mount and tented pads
  occupy the top copper layer only. Pad copper defaults to 1 mm square and net
  `None`. `zone-clearance` and `zone-keepout` use polygon distances; keepout
  footprints are reported at the footprint placement.

If the report changes between identical runs, look for code that consumes
`HashMap` iteration order or track insertion order instead of the sorted
report.

### Plugin manifests look wrong

`plugin` is metadata-only. Check these rules before changing it:

- `PluginManifest::validate` rejects invalid ids, empty names/versions,
  unsupported API versions, empty or duplicate capabilities, and unsafe entry
  points (absolute paths, `..`, empty path components, drive prefixes or
  backslashes). It does not check whether the entry point exists.
- `PluginManifest::{from_json, to_json, save, load}` validate automatically.
  `from_json` returns `Json` for malformed input and the validation error for a
  well-formed but invalid manifest.
- `PluginRegistry::register` validates first, rejects duplicate ids, and keeps
  the registry sorted by id. A rejected manifest leaves the registry unchanged.
- `discover_manifests` reads only direct `*.json` regular files in file-name
  order, rejects duplicate ids and invalid files, and returns manifests sorted
  by `(id, entry_point)`. Missing directories and directories with no JSON
  manifests return `Io`.
- Discovery never opens, resolves, copies or executes an entry point.
- `store` persists the canonical manifest JSON in the global `plugins` table,
  validates it again on load, and keeps activation in a separate `enabled`
  column. Re-saving a manifest never resets its state.
- `plugins list` uses `list_plugin_states` (id order); `enable`/`disable`
  report a missing id as an error; `discover` imports all valid manifests but
  fails before opening the database if any manifest is invalid.

### Edit history looks wrong

`core::history::EditHistory` wraps `core::edit`; check these rules before
changing it:

- `apply` pushes onto undo only after the underlying edit succeeds, clears the
  redo stack, and evicts the oldest undo entry when the configured limit is
  exceeded. History starts at 100 by default; `new(0)` is rejected.
- `undo` and `redo` move a transaction between stacks only after the underlying
  edit succeeds. Empty operations return `EmptyUndo`/`EmptyRedo`.
- New edits always discard the redo branch. Undo and redo preserve their
  relative order (newest undo first, newest redo first).
- Labels and `can_undo`/`can_redo` are read-only views of the stack tops.
- History is in memory only; it is not serialized, persisted or shared across
  collaborators.

### Collaborative edits look wrong

Collaboration builds on `core::edit`; check these rules before changing it:

- `apply_edit` checks the session, participant and role before it touches the
  project. Viewers, unknown users and unknown sessions leave both the project
  and the session version unchanged.
- The session version increments only after `core::edit::apply` succeeds. A
  stale or failed edit returns `CollabError::Edit` and does not bump it.
- `record_transaction` stores the transaction id and a UUIDv5 digest of the
  compact project JSON. Identical JSON produces the same digest; an edit
  changes it. `record` keeps storing `None` for both fields.
- `SyncManager::stage` deduplicates by transaction id, and `drain` returns
  transactions in insertion order without applying them.
- No transport, merge or real-time sync exists; these APIs only prepare and
  describe local edits.

### Applied edits or undo look wrong

`core::edit` is strict by design: `apply` stages every change on a project
clone and only swaps it in when all changes succeed. Check these semantics
before changing it:

- Targets are `project` and `component:<reference_designator>`. Component
  fields are `value` (the property named `Value`), `property:<name>` and
  `reference_designator`; project fields are `name`, `version`, `author` and
  `description`. Text fields use JSON strings.
- `old_value` must match the current value exactly. A mismatch is a
  `StaleChange`, never an overwrite. Creating a missing property requires
  `old_value: null`; undo removes it again.
- Undo walks the recorded changes in reverse and redo walks them forward. Both
  verify the expected current value first and are atomic on failure.
- Transaction ids are UUIDv5 values over the label and ordered
  `(target, field, old_value, new_value)` tuples. Identical edits on identical
  starting projects must produce the same id.
- `kAI::apply_suggestion` validates before calling `core::edit::apply`, maps
  edit failures to `kAIError::ApplyFailed`, and never mutates on failure.
- Only component properties and project text fields are editable today. PCB
  objects, multi-step history and collaborative merge are not.

### Routing results look wrong

`pcb::routing::route` snaps both endpoints to an origin-anchored grid (half-grid
values round away from zero), runs four-neighbour A* and returns simplified
tracks; `route_multilayer` uses the same search and may insert through vias,
or blind/buried vias when `allow_blind_buried` is enabled.
Check these semantics before changing the router:

- The start and end nodes must be inside the outline and not blocked by
  copper on another net. A blocked endpoint is an `InvalidRequest`, not
  `NoPath`.
- Nodes and each moved segment are tested against tracks, vias and pads on the
  requested layer, using the design's clearance plus half of the route width.
  Same-net pads, tracks and vias are ignored, so a route can start on its own
  pad, existing trace or via and form a T-junction.
- Search ties are broken by `(f, g, y, x, direction, layer, vias)`, and track
  and via ids are UUIDv5 values over the request and path segment. Routing the
  same request twice must produce identical JSON.
- `NoPath` means the reachable search space was exhausted; `ExpansionLimit`
  means `max_expansions` was reached first. A larger limit can turn the latter
  into a path or into `NoPath`, never into a different successful path for the
  same limit.
- `route` always disables vias and keeps Week 7 behaviour. `route_multilayer`
  adds a via transition at the same snapped node, costs `via_cost` and moves to
  another layer in stackup order; `allow_vias: false` reproduces `route`.
- A candidate via must clear every copper layer it spans and satisfy
  `min_via_drill` and `min_annular_ring`. By default it is a through via from
  the first to the last stackup layer; with `allow_blind_buried: true` it spans
  only the two layers of the transition. `max_vias` caps transitions. Generated
  vias carry the requested net so their own tracks are not reported as
  clearance violations.
- Returned points are the snapped lattice coordinates, and collinear points are
  merged within each layer run. Tracks are split at every layer change, so each
  track is single-layer and at least two points long.

### Footprint libraries behave unexpectedly

Footprint libraries are KaiCad's own JSON, not KiCad `.kicad_mod` files;
standalone `.kicad_mod` import/export is a separate `kicad-parser` path.
Known limits:

- `FootprintLibrary::from_json` rejects duplicate footprint names with
  `FootprintLibraryError::Duplicate` rather than keeping the first or last
  copy. Rename the footprint or remove the duplicate.
- `to_json` and `save` always write two-space indentation and one trailing
  newline, so a saved file is byte-stable. Do not hand-edit it into compact
  JSON and expect `save` to preserve the layout.
- `save` creates missing parent directories; `load` reads the file as UTF-8
  and reports I/O and JSON errors through `FootprintLibraryError`.
- `sorted` orders by `(name, reference_designator)` for display only; the
  library keeps insertion order, so `to_json` output follows the vector.
- Pad copper is separate from the footprint outline: each `PadPosition` has
  `width`/`height`, a counter-clockwise `rotation` in degrees, an optional
  `net_id`, and is placed by `Footprint::position`. Outlines are documentation
  shapes and are not checked as copper. DRC and routing use the rotated copper
  rectangle, not an axis-aligned approximation.

### Build is slow the first time

Criterion and the Vulkan bindings pull in a large dependency tree. The first
`cargo check --workspace --all-targets` and `cargo bench --no-run` can take
minutes; later builds are incremental.

### Formatting check fails on a file you did not touch

`cargo fmt --all` formats every target in every crate. If a file fails the
check, format the workspace (or just your crate) rather than the individual
file, so line-length decisions stay consistent:

```bash
cargo fmt -p core
```

### Rust version is too old

If Cargo complains about `edition2024` or `resolver = "3"`, the compiler is
older than 1.85. Install rustup and let `rust-toolchain.toml` select `stable`.
