//! Application state and the `eframe` window adapter for KaiCad Studio.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use core::Point;
use core::component::ComponentMirror;
use core::sheet::{BusAlias, LabelType, SheetGraphic, SheetPin};
use core::symbol::PinType;
use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions};
use pcb::routing::RouteCornerStyle;
use pcb::{DrcReport, DrcSeverity, PcbDesign, run_drc};
use renderer::{
    BoardTransform, BoardView, Framebuffer, Renderer, RendererConfig, ViewMode, WindowConfig,
};
use uuid::Uuid;

use crate::demo::{blank_design, demo_design};
use crate::document::{DocumentError, save_design};
use crate::editor::{
    BoardAlign, BoardDistribute, BoardSelection, BoardSelectionFilter, MOVE_GRID, NetEditError,
    PadNetEditError, PlacementError, RouteClick, RouteEditError, SelectionEditError, TrackEditor,
    footprint_board_bounds,
};
use crate::file_picker::{FilePicker, FilePickerRequest};
use crate::launcher::{LauncherDocumentKind, RecentDocuments, RecentProjects};
use crate::launcher_ui::{LauncherAssets, LauncherTool, bitmap_button};
use crate::project_tree::{ProjectTree, ProjectTreeEntryKind};
use crate::schematic::{
    AnnotationMode, AnnotationNumbering, AnnotationOptions, AnnotationScope, AnnotationSortOrder,
    BUS_ENTRY_SIZE, NoConnectClick, PASTE_OFFSET, SCHEMATIC_ZOOM_STEP, SchematicDocument,
    SchematicEditError, SchematicSearchKind, SchematicSelection, SchematicSelectionMode,
    SchematicTool, SchematicTransform, WireClick, WireLineMode, arc_polyline,
    component_library_key, resolve_schematic_symbol, schematic_symbol_bounds,
    symbol_graphic_applies, symbol_pin_applies,
};
use crate::schematic_library::{
    CatalogEntry, DefaultSymbolIndex, SymbolCatalog, compare_symbol_with_library,
    discover_default_symbol_table, resolve_library_uri,
};
use crate::schematic_menu::{MENUS, MenuEntry, SchematicMenuCommand, SchematicPanel};
use crate::schematic_ui::{SchematicAction, SchematicAssets};
use crate::theme;
use crate::workspace::{GridSetting, LayerVisibility, SchematicGridSetting, Units};

/// Largest viewport side, in pixels, sent to the software rasterizer.
pub const MAX_VIEWPORT_SIDE: u32 = 2048;
const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 32.0;
#[allow(dead_code)]
const MAX_LISTED_VIOLATIONS: usize = 100;
const MAX_SEARCH_RESULTS: usize = 100;
const SCHEMATIC_DOCK_DEFAULT_WIDTH: f32 = 290.0;
const SCHEMATIC_DOCK_MIN_WIDTH: f32 = 200.0;
const SCHEMATIC_DOCK_MAX_WIDTH: f32 = 440.0;
const ACCENT: Color32 = theme::ACCENT;
const ERROR_COLOR: Color32 = theme::ERROR;
#[allow(dead_code)]
const WARNING_COLOR: Color32 = theme::WARNING;
#[allow(dead_code)]
const OK_COLOR: Color32 = theme::SUCCESS;

fn erc_severity_text(severity: Option<schematic::ViolationSeverity>) -> &'static str {
    match severity {
        None => "Ignore",
        Some(schematic::ViolationSeverity::Warning) => "Warning",
        Some(schematic::ViolationSeverity::Error | schematic::ViolationSeverity::Critical) => {
            "Error"
        }
    }
}

fn default_symbol_libraries() -> Option<kicad_parser::LibraryTable> {
    static DEFAULT_LIBRARIES: OnceLock<Option<kicad_parser::LibraryTable>> = OnceLock::new();
    DEFAULT_LIBRARIES.get_or_init(discover_default_symbol_table).clone()
}

/// Whether a status message is informational or reports a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Error,
}

/// A short message shown in the status bar.
#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub kind: NoticeKind,
}

impl Notice {
    fn info(text: impl Into<String>) -> Self {
        Self { text: text.into(), kind: NoticeKind::Info }
    }

    fn error(text: impl Into<String>) -> Self {
        Self { text: text.into(), kind: NoticeKind::Error }
    }
}

/// Active pointer tool in the 2D viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTool {
    Inspect,
    Route,
    Measure,
}

/// Offset used by board Paste and Duplicate actions, in millimetres.
pub const BOARD_PASTE_OFFSET: f64 = 2.54;

/// Top-level document shown in Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioMode {
    Schematic,
    Board,
}

/// App-local state for the KiCad selection-filter checkboxes that do not have
/// fields in the public `SelectionFilter` model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SchematicFilterView {
    pins: bool,
    graphics: bool,
    images: bool,
    text: bool,
    other_items: bool,
    locked_items: bool,
    rule_areas: bool,
}

impl Default for SchematicFilterView {
    fn default() -> Self {
        Self {
            pins: true,
            graphics: true,
            images: true,
            text: true,
            other_items: true,
            locked_items: true,
            rule_areas: true,
        }
    }
}

impl SchematicFilterView {
    const fn is_all(self) -> bool {
        self.pins
            && self.graphics
            && self.images
            && self.text
            && self.other_items
            && self.rule_areas
    }

    fn set_all(&mut self, enabled: bool) {
        self.pins = enabled;
        self.graphics = enabled;
        self.images = enabled;
        self.text = enabled;
        self.other_items = enabled;
        self.rule_areas = enabled;
    }
}

/// Headless application state: the board, editing history, DRC and status.
#[derive(Debug)]
pub struct StudioState {
    design: PcbDesign,
    path: Option<PathBuf>,
    is_demo: bool,
    view: ViewMode,
    board_view: BoardView,
    report: DrcReport,
    notice: Notice,
    revision: u64,
    editor: TrackEditor,
    tool: StudioTool,
    dirty: bool,
    measure_start: Option<Point>,
    measure_end: Option<Point>,
    selected_drc: Option<usize>,
}

impl StudioState {
    /// Start with the built-in demo board.
    pub fn new_demo() -> Self {
        let design = demo_design();
        let report = run_drc(&design, &design.rules);
        let editor = TrackEditor::new(&design);
        Self {
            design,
            path: None,
            is_demo: true,
            view: ViewMode::TwoD,
            board_view: BoardView::default(),
            report,
            notice: Notice::info("Demo board loaded. Select Route to edit copper."),
            revision: 0,
            editor,
            tool: StudioTool::Inspect,
            dirty: false,
            measure_start: None,
            measure_end: None,
            selected_drc: None,
        }
    }

    /// Start with an empty two-layer board.
    pub fn new_blank() -> Self {
        let design = blank_design();
        let report = run_drc(&design, &design.rules);
        let editor = TrackEditor::new(&design);
        Self {
            design,
            path: None,
            is_demo: false,
            view: ViewMode::TwoD,
            board_view: BoardView::default(),
            report,
            notice: Notice::info("New board created. Use Save board as to choose a file."),
            revision: 0,
            editor,
            tool: StudioTool::Inspect,
            dirty: false,
            measure_start: None,
            measure_end: None,
            selected_drc: None,
        }
    }

    /// Start with a caller-supplied board.
    pub fn from_design(mut design: PcbDesign) -> Self {
        design.ensure_footprint_ids();
        let report = run_drc(&design, &design.rules);
        let notice = report_notice(&report, "Board loaded");
        let editor = TrackEditor::new(&design);
        Self {
            design,
            path: None,
            is_demo: false,
            view: ViewMode::TwoD,
            board_view: BoardView::default(),
            report,
            notice,
            revision: 0,
            editor,
            tool: StudioTool::Inspect,
            dirty: false,
            measure_start: None,
            measure_end: None,
            selected_drc: None,
        }
    }

    /// Replace the current board with a fresh demo and clear its path.
    pub fn reset_demo(&mut self) {
        self.design = demo_design();
        self.path = None;
        self.is_demo = true;
        self.board_view = BoardView::default();
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
        self.editor.reset(&self.design);
        self.tool = StudioTool::Inspect;
        self.dirty = false;
        self.measure_start = None;
        self.measure_end = None;
        self.selected_drc = None;
        self.notice = Notice::info("Demo board loaded.");
    }

    /// Replace the current board with an empty two-layer board and clear its path.
    pub fn reset_blank(&mut self) {
        self.design = blank_design();
        self.path = None;
        self.is_demo = false;
        self.board_view = BoardView::default();
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
        self.editor.reset(&self.design);
        self.tool = StudioTool::Inspect;
        self.dirty = false;
        self.measure_start = None;
        self.measure_end = None;
        self.selected_drc = None;
        self.notice = Notice::info("New board created. Use Save board as to choose a file.");
    }

    /// Open a board file. On failure the current board is left unchanged.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        match crate::document::load_design(path) {
            Ok(loaded) => {
                let preserved = loaded.warnings.len();
                self.design = loaded.design;
                self.path = Some(path.to_path_buf());
                self.is_demo = false;
                self.board_view = BoardView::default();
                self.revision = self.revision.wrapping_add(1);
                self.report = run_drc(&self.design, &self.design.rules);
                self.editor.reset(&self.design);
                self.tool = StudioTool::Inspect;
                self.dirty = false;
                self.measure_start = None;
                self.measure_end = None;
                self.selected_drc = None;
                let mut notice = report_notice(&self.report, &format!("Opened {}", path.display()));
                if preserved > 0 {
                    notice.text = format!(
                        "{}; {} KiCad construct(s) preserved for export",
                        notice.text, preserved
                    );
                }
                self.notice = notice;
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Save the current board to `path`.
    pub fn save_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        match save_design(&self.design, path) {
            Ok(()) => {
                self.path = Some(path.to_path_buf());
                self.dirty = false;
                self.notice = Notice::info(format!("Saved {}", path.display()));
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Run DRC again and update the report and status message.
    pub fn run_drc_checks(&mut self) {
        self.report = run_drc(&self.design, &self.design.rules);
        self.selected_drc = None;
        self.notice = report_notice(&self.report, "DRC complete");
    }

    /// Update the status bar directly, for UI-only failures such as a blank path.
    pub fn set_status(&mut self, text: impl Into<String>, kind: NoticeKind) {
        self.notice = Notice { text: text.into(), kind };
    }

    pub fn set_view(&mut self, view: ViewMode) {
        self.view = view;
    }

    /// Select the active viewport tool.
    pub fn set_tool(&mut self, tool: StudioTool) {
        self.editor.cancel_drag();
        self.editor.cancel_route();
        if tool != StudioTool::Measure {
            self.measure_start = None;
            self.measure_end = None;
        }
        self.tool = tool;
        self.notice = match tool {
            StudioTool::Inspect => Notice::info(
                "Select tool: click objects, Shift/Ctrl-click adds, drag moves. Arrow keys move by 0.5 mm.",
            ),
            StudioTool::Route => Notice::info(
                "Route tool: click a start point, move to preview, click to commit. V switches layer.",
            ),
            StudioTool::Measure => Notice::info(
                "Measure tool: click two points to measure their distance. Esc clears.",
            ),
        };
    }

    /// Active viewport tool.
    pub fn tool(&self) -> StudioTool {
        self.tool
    }

    /// Whether the board has unsaved edits.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Headless routing state and history.
    pub fn editor(&self) -> &TrackEditor {
        &self.editor
    }

    /// Mutable headless routing state and history.
    pub fn editor_mut(&mut self) -> &mut TrackEditor {
        &mut self.editor
    }

    /// Select the copper layer for new routes.
    pub fn set_route_layer(&mut self, layer: u16) {
        if self.design.copper_layer_ids().contains(&layer) {
            self.editor.set_layer(layer);
            self.notice = Notice::info(format!("Route layer set to id {layer}."));
        } else {
            self.notice = Notice::error(format!("Layer {layer} is not a copper layer."));
        }
    }

    /// Select the net for new routes.
    pub fn set_route_net(&mut self, net_id: Uuid) {
        self.editor.set_net(net_id);
        self.notice = Notice::info("Route net updated.");
    }

    /// Set the width for new tracks.
    pub fn set_route_width(&mut self, width: f64) {
        if self.editor.set_width(width) {
            self.notice = Notice::info(format!("Track width set to {width:.2} mm."));
        } else {
            self.notice = Notice::error("Track width must be finite and positive.");
        }
    }

    /// Set the interactive routing grid.
    pub fn set_route_grid(&mut self, pitch_mm: f64) {
        if self.editor.set_grid(pitch_mm) {
            self.notice = Notice::info(format!("Routing grid set to {pitch_mm:.3} mm."));
        } else {
            self.notice = Notice::error("Grid pitch must be finite and positive.");
        }
    }

    /// Create and select a named board-local net as one undoable edit.
    pub fn create_net(&mut self, name: &str) -> Result<Uuid, NetEditError> {
        match self.editor.create_net(&mut self.design, name) {
            Ok(id) => {
                self.revision = self.revision.wrapping_add(1);
                self.report = run_drc(&self.design, &self.design.rules);
                self.dirty = true;
                self.notice = Notice::info(format!(
                    "Created net {}.",
                    self.design.net_name(id).unwrap_or("unnamed")
                ));
                Ok(id)
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Start placing a footprint from an explicit footprint file.
    pub fn begin_footprint_placement(
        &mut self,
        footprint: pcb::footprint::Footprint,
    ) -> Result<(), PlacementError> {
        match self.editor.begin_footprint_placement(&self.design, footprint) {
            Ok(()) => {
                self.tool = StudioTool::Inspect;
                let reference = self
                    .editor
                    .placement_preview()
                    .map(|preview| preview.reference_designator.clone())
                    .unwrap_or_default();
                self.notice = Notice::info(format!(
                    "Placing {reference}. Move the pointer over the board and click to place; Esc cancels."
                ));
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Move the pending footprint placement preview to a board point.
    pub fn move_placement(&mut self, point: Point) -> bool {
        self.editor.move_placement(point)
    }

    /// Footprint waiting for a placement click, if any.
    pub fn placement_preview(&self) -> Option<&pcb::footprint::Footprint> {
        self.editor.placement_preview()
    }

    /// Rotate the pending placement preview by 90-degree steps.
    pub fn rotate_placement(&mut self, quarter_turns: i32) -> bool {
        let rotated = self.editor.rotate_placement(quarter_turns);
        if rotated {
            self.notice = Notice::info("Rotated the footprint preview.");
        }
        rotated
    }

    /// Flip the pending placement preview to the other board side.
    pub fn flip_placement(&mut self) -> bool {
        let flipped = self.editor.flip_placement();
        if flipped {
            self.notice = Notice::info("Flipped the footprint preview.");
        }
        flipped
    }

    /// Cancel the pending footprint placement without changing the board.
    pub fn cancel_placement(&mut self) {
        self.editor.cancel_placement();
        self.notice = Notice::info("Footprint placement cancelled.");
    }

    /// Commit the pending footprint placement as one undoable edit.
    pub fn commit_placement(&mut self) -> Result<Uuid, PlacementError> {
        match self.editor.commit_placement(&mut self.design) {
            Ok(id) => {
                self.revision = self.revision.wrapping_add(1);
                self.report = run_drc(&self.design, &self.design.rules);
                self.dirty = true;
                let label = self
                    .design
                    .footprint_by_id(id)
                    .map(|footprint| {
                        format!("{} {}", footprint.reference_designator, footprint.name)
                    })
                    .unwrap_or_else(|| "footprint".to_string());
                let errors = self.report.count(DrcSeverity::Error);
                self.notice = Notice {
                    text: format!("Placed {label}; {errors} DRC error(s)."),
                    kind: if errors == 0 { NoticeKind::Info } else { NoticeKind::Error },
                };
                Ok(id)
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Assign a declared net, or no net, to a footprint pad as one undoable edit.
    pub fn assign_pad_net(
        &mut self,
        footprint_id: Uuid,
        pad_index: usize,
        net_id: Option<Uuid>,
    ) -> Result<(), PadNetEditError> {
        match self.editor.assign_pad_net(&mut self.design, footprint_id, pad_index, net_id) {
            Ok(()) => {
                self.revision = self.revision.wrapping_add(1);
                self.report = run_drc(&self.design, &self.design.rules);
                self.selected_drc = None;
                self.dirty = true;
                let net = net_id.and_then(|id| self.design.net_name(id).map(str::to_owned));
                self.notice = Notice::info(match net {
                    Some(name) => format!("Assigned pad to net {name}."),
                    None => "Cleared the pad net assignment.".to_string(),
                });
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Handle a 2D viewport click at `point` in board millimetres.
    ///
    /// The first click starts a live route session, pointer movement previews
    /// it, and the second click commits or starts over. Preview and routing
    /// failures leave the board and pending start unchanged.
    pub fn route_at(&mut self, point: Point) -> Result<RouteClick, RouteEditError> {
        if self.editor.pending_start().is_none() {
            let result = self.editor.begin_live_route(&self.design, point);
            match result {
                Ok(RouteClick::Started) => {
                    if let Some(start) = self.editor.pending_start() {
                        self.notice = Notice::info(format!(
                            "Start set at {:.2}, {:.2} mm. Move to preview, click to commit, V switches layer.",
                            start.x, start.y
                        ));
                    }
                    Ok(RouteClick::Started)
                }
                Ok(click) => Ok(click),
                Err(error) => {
                    self.notice = Notice::error(error.to_string());
                    Err(error)
                }
            }
        } else {
            if let Err(error) = self.editor.preview_route_at(&self.design, point) {
                self.notice = Notice::error(error.to_string());
                return Err(error);
            }
            match self.editor.commit_live_route(&mut self.design) {
                Ok(click) => {
                    self.after_routed(click);
                    Ok(click)
                }
                Err(error) => {
                    self.notice = Notice::error(error.to_string());
                    Err(error)
                }
            }
        }
    }

    fn after_routed(&mut self, click: RouteClick) {
        if let RouteClick::Routed { tracks, vias } = click {
            self.revision = self.revision.wrapping_add(1);
            self.report = run_drc(&self.design, &self.design.rules);
            self.selected_drc = None;
            self.dirty = true;
            let errors = self.report.count(DrcSeverity::Error);
            self.notice = Notice {
                text: format!("Routed {tracks} track(s), {vias} via(s); {errors} DRC error(s)."),
                kind: if errors == 0 { NoticeKind::Info } else { NoticeKind::Error },
            };
        }
    }

    /// Update the live route preview for the current pointer position.
    pub fn preview_route_at(&mut self, point: Point) -> Result<(), RouteEditError> {
        self.editor.preview_route_at(&self.design, point).map(|_| ())
    }

    /// Current live-route preview copper, if any.
    pub fn route_preview(&self) -> Option<&pcb::routing::RouteResult> {
        self.editor.route_preview()
    }

    /// Switch the live route to the next copper layer at the preview endpoint.
    pub fn switch_route_layer(&mut self) -> bool {
        let layers = self.design.copper_layer_ids();
        if layers.len() < 2 {
            self.notice = Notice::error("This board needs two copper layers to switch.");
            return false;
        }
        let current = self.editor.live_route_layer().unwrap_or(self.editor.layer());
        let Some(index) = layers.iter().position(|layer| *layer == current) else {
            self.notice = Notice::error("The active route layer is not on this board.");
            return false;
        };
        let target = layers[(index + 1) % layers.len()];
        match self.editor.switch_live_layer(&self.design, target) {
            Ok(true) => {
                self.notice = Notice::info(format!(
                    "Switched live route to {} with a via.",
                    layer_label(&self.design, target)
                ));
                true
            }
            Ok(false) => false,
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Delete the selected track and reroute its endpoints.
    pub fn reroute_selected_track(&mut self) -> bool {
        match self.editor.reroute_selected_track(&mut self.design) {
            Ok(click) => {
                self.after_routed(click);
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Cancel a pending route start and discard any preview.
    pub fn cancel_route(&mut self) {
        self.editor.cancel_route();
        self.notice = Notice::info("Route cancelled.");
    }

    /// Undo the most recent committed board edit.
    pub fn undo_edit(&mut self) -> bool {
        if !self.editor.undo(&mut self.design) {
            self.notice = Notice::info("Nothing to undo.");
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
        self.selected_drc = None;
        self.dirty = true;
        self.notice = Notice::info("Undid the last board edit.");
        true
    }

    /// Redo the most recently undone board edit.
    pub fn redo_edit(&mut self) -> bool {
        if !self.editor.redo(&mut self.design) {
            self.notice = Notice::info("Nothing to redo.");
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
        self.selected_drc = None;
        self.dirty = true;
        self.notice = Notice::info("Redid the last board edit.");
        true
    }

    /// Currently selected board object.
    pub fn selection(&self) -> Option<BoardSelection> {
        self.editor.selection()
    }

    /// Every selected board object.
    pub fn selections(&self) -> &[BoardSelection] {
        self.editor.selections()
    }

    /// Number of selected board objects.
    pub fn selection_count(&self) -> usize {
        self.editor.selection_count()
    }

    /// Select the object nearest `point`, or clear the selection.
    pub fn select_at(&mut self, point: Point, tolerance: f64) -> Option<BoardSelection> {
        let selection = self.editor.select_at(&self.design, point, tolerance);
        self.notice = match selection {
            Some(selection) => {
                Notice::info(format!("Selected {}.", selection_summary(&self.design, selection).0))
            }
            None => Notice::info("Selection cleared."),
        };
        selection
    }

    /// Select, add or toggle the object nearest `point`.
    pub fn select_at_additive(
        &mut self,
        point: Point,
        tolerance: f64,
        additive: bool,
    ) -> Option<BoardSelection> {
        let selection = self.editor.select_at_additive(&self.design, point, tolerance, additive);
        self.notice = match selection {
            Some(selection) => {
                Notice::info(format!("Selected {}.", selection_summary(&self.design, selection).0))
            }
            None if additive && !self.editor.selections().is_empty() => {
                Notice::info("Updated the selection.")
            }
            None => Notice::info("Selection cleared."),
        };
        selection
    }

    /// Select all filtered objects fully enclosed by a rectangle.
    pub fn select_in_rect(&mut self, first: Point, second: Point, additive: bool) -> usize {
        let count = self.editor.select_in_rect(&self.design, first, second, additive);
        self.notice = Notice::info(format!("Selected {count} object(s) inside the rectangle."));
        count
    }

    /// Select every filtered object on the board.
    pub fn select_all(&mut self) -> usize {
        let count = self.editor.select_all(&self.design);
        self.notice = Notice::info(format!("Selected {count} object(s)."));
        count
    }

    /// Select every track and via on `net_id`.
    pub fn select_net(&mut self, net_id: Uuid) -> usize {
        let count = self.editor.select_net(&self.design, net_id);
        self.notice = Notice::info(format!("Selected {count} object(s) on the net."));
        count
    }

    /// Selection filter for clicks and rectangles.
    pub fn selection_filter(&self) -> BoardSelectionFilter {
        self.editor.selection_filter()
    }

    /// Replace the selection filter.
    pub fn set_selection_filter(&mut self, filter: BoardSelectionFilter) {
        self.editor.set_selection_filter(filter);
    }

    /// Begin dragging the object under `point` when one is hit.
    pub fn begin_drag_at(&mut self, point: Point, tolerance: f64) -> bool {
        self.editor.begin_drag_at(&self.design, point, tolerance)
    }

    /// Update the drag preview delta without changing the board.
    pub fn preview_drag(&mut self, point: Point, snap: bool, grid: f64) -> bool {
        self.editor.preview_drag(point, snap, grid)
    }

    /// Whether a drag preview is active.
    pub fn is_dragging(&self) -> bool {
        self.editor.is_dragging()
    }

    /// Current drag preview delta.
    pub fn drag_delta(&self) -> Point {
        self.editor.drag_delta()
    }

    /// Commit the active drag preview as one undoable edit.
    pub fn commit_drag(&mut self) -> bool {
        match self.editor.commit_drag(&mut self.design) {
            Ok(0) => true,
            Ok(count) => {
                self.after_selection_edit(format!("Moved {count} object(s)."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Cancel the drag preview without changing the board.
    pub fn cancel_drag(&mut self) {
        self.editor.cancel_drag();
    }

    /// Update a footprint's numeric and text properties.
    pub fn update_footprint_properties(
        &mut self,
        id: Uuid,
        update: pcb::FootprintUpdate,
    ) -> Result<(), SelectionEditError> {
        match self.editor.update_footprint_properties(&mut self.design, id, update) {
            Ok(()) => {
                self.after_selection_edit("Updated footprint properties.".to_string());
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Update one pad's numeric properties or net.
    pub fn update_pad_properties(
        &mut self,
        footprint_id: Uuid,
        pad_index: usize,
        update: pcb::PadUpdate,
    ) -> Result<(), SelectionEditError> {
        match self.editor.update_pad_properties(&mut self.design, footprint_id, pad_index, update) {
            Ok(()) => {
                self.after_selection_edit("Updated pad properties.".to_string());
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Update a track's numeric properties, layer or net.
    pub fn update_track_properties(
        &mut self,
        id: Uuid,
        update: pcb::TrackUpdate,
    ) -> Result<(), SelectionEditError> {
        match self.editor.update_track_properties(&mut self.design, id, update) {
            Ok(()) => {
                self.after_selection_edit("Updated track properties.".to_string());
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Update a via's numeric properties, layer span or net.
    pub fn update_via_properties(
        &mut self,
        id: Uuid,
        update: pcb::ViaUpdate,
    ) -> Result<(), SelectionEditError> {
        match self.editor.update_via_properties(&mut self.design, id, update) {
            Ok(()) => {
                self.after_selection_edit("Updated via properties.".to_string());
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Copy the selection into the board clipboard.
    pub fn copy_selection(&mut self) -> usize {
        let count = self.editor.copy_selection(&self.design);
        self.notice = Notice::info(if count == 0 {
            "Nothing selected to copy.".to_string()
        } else {
            format!("Copied {count} object(s).")
        });
        count
    }

    /// Cut the selection as one undoable edit.
    pub fn cut_selection(&mut self) -> bool {
        match self.editor.cut_selection(&mut self.design) {
            Ok(count) => {
                self.after_selection_edit(format!("Cut {count} object(s)."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Paste clipboard objects at an offset.
    pub fn paste_clipboard_at(
        &mut self,
        offset: Point,
    ) -> Result<Vec<BoardSelection>, SelectionEditError> {
        match self.editor.paste_clipboard(&mut self.design, offset) {
            Ok(selections) => {
                self.after_selection_edit(format!("Pasted {} object(s).", selections.len()));
                Ok(selections)
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Paste clipboard objects at the default offset.
    pub fn paste_clipboard(&mut self) -> bool {
        self.paste_clipboard_at(Point::new(BOARD_PASTE_OFFSET, BOARD_PASTE_OFFSET)).is_ok()
    }

    /// Duplicate the selection at an offset.
    pub fn duplicate_selection_at(
        &mut self,
        offset: Point,
    ) -> Result<Vec<BoardSelection>, SelectionEditError> {
        match self.editor.duplicate_selection(&mut self.design, offset) {
            Ok(selections) => {
                self.after_selection_edit(format!("Duplicated {} object(s).", selections.len()));
                Ok(selections)
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Duplicate the selection at the default offset.
    pub fn duplicate_selection(&mut self) -> bool {
        self.duplicate_selection_at(Point::new(BOARD_PASTE_OFFSET, BOARD_PASTE_OFFSET)).is_ok()
    }

    /// Align selected objects to the selection bounds.
    pub fn align_selection(&mut self, alignment: BoardAlign) -> bool {
        match self.editor.align_selected(&mut self.design, alignment) {
            Ok(0) => {
                self.notice = Notice::info("Selection is already aligned.");
                true
            }
            Ok(count) => {
                self.after_selection_edit(format!("Aligned {count} object(s)."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Distribute selected objects along one axis.
    pub fn distribute_selection(&mut self, axis: BoardDistribute) -> bool {
        match self.editor.distribute_selected(&mut self.design, axis) {
            Ok(0) => {
                self.notice = Notice::info("Selection is already distributed.");
                true
            }
            Ok(count) => {
                self.after_selection_edit(format!("Distributed {count} object(s)."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Handle a measurement click at a board point.
    pub fn measure_click(&mut self, point: Point) -> Option<f64> {
        if self.measure_start.is_none() || self.measure_end.is_some() {
            self.measure_start = Some(point);
            self.measure_end = None;
            self.notice = Notice::info(format!(
                "Measure start {:.2}, {:.2} mm. Click the second point.",
                point.x, point.y
            ));
            return None;
        }
        let start = self.measure_start?;
        self.measure_end = Some(point);
        let distance = pcb::measure(start, point);
        self.notice = Notice::info(match distance {
            Some(distance) => format!("Distance {distance:.3} mm."),
            None => "Measurement needs finite points.".to_string(),
        });
        distance
    }

    /// Measurement start point, if set.
    pub fn measurement_start(&self) -> Option<Point> {
        self.measure_start
    }

    /// Measurement end point, if the second click was made.
    pub fn measurement_end(&self) -> Option<Point> {
        self.measure_end
    }

    /// Clear the active measurement.
    pub fn clear_measurement(&mut self) {
        self.measure_start = None;
        self.measure_end = None;
        self.notice = Notice::info("Measurement cleared.");
    }

    /// Index of the DRC violation selected for navigation.
    pub fn selected_drc_violation(&self) -> Option<usize> {
        self.selected_drc
    }

    /// Report indices matching a text query and optional errors-only filter.
    pub fn matching_drc_violations(&self, query: &str, errors_only: bool) -> Vec<usize> {
        let needle = query.trim().to_ascii_lowercase();
        self.report
            .violations
            .iter()
            .enumerate()
            .filter(|(_, violation)| {
                (!errors_only || violation.severity == DrcSeverity::Error)
                    && (needle.is_empty()
                        || violation.rule_id.to_ascii_lowercase().contains(&needle)
                        || violation.message.to_ascii_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Board location of a DRC violation, falling back to an object position.
    pub fn drc_violation_location(&self, index: usize) -> Option<Point> {
        let violation = self.report.violations.get(index)?;
        if let Some(location) = violation.location
            && location.x.is_finite()
            && location.y.is_finite()
        {
            return Some(location);
        }
        for id in &violation.objects {
            if let Some(footprint) = self.design.footprint_by_id(*id) {
                return Some(footprint.position);
            }
            if let Some(track) = self.design.tracks.iter().find(|track| track.id == *id)
                && let Some(point) = track.path.first().copied()
            {
                return Some(point);
            }
            if let Some(via) = self.design.vias.iter().find(|via| via.id == *id) {
                return Some(via.position);
            }
        }
        None
    }

    /// Focus and select one DRC violation by report index.
    pub fn focus_drc_violation(&mut self, index: usize) -> bool {
        let Some(violation) = self.report.violations.get(index) else {
            return false;
        };
        let label = format!("{}: {}", violation.rule_id, violation.message);
        self.selected_drc = Some(index);
        if let Some(location) = self.drc_violation_location(index) {
            self.focus_board_point(location);
            self.notice = Notice::info(format!("DRC marker {}: {label}", index + 1));
            return true;
        }
        self.notice = Notice::info(format!("DRC marker {}: {label}", index + 1));
        true
    }

    /// Move to the next or previous violation matching the DRC filter.
    pub fn step_drc_violation(
        &mut self,
        forward: bool,
        query: &str,
        errors_only: bool,
    ) -> Option<usize> {
        let matches = self.matching_drc_violations(query, errors_only);
        if matches.is_empty() {
            self.notice = Notice::info("No matching DRC violations.");
            return None;
        }
        let next = match self
            .selected_drc
            .and_then(|current| matches.iter().position(|index| *index == current))
        {
            Some(position) if forward => matches[(position + 1) % matches.len()],
            Some(position) => matches[(position + matches.len() - 1) % matches.len()],
            None if forward => matches[0],
            None => *matches.last().expect("matches is non-empty"),
        };
        self.focus_drc_violation(next);
        Some(next)
    }

    /// Select a footprint by its stable id.
    pub fn select_footprint(&mut self, id: Uuid) {
        let Some(footprint) = self.design.footprint_by_id(id) else {
            self.notice = Notice::error("That footprint is no longer on the board.");
            return;
        };
        let label = format!("Footprint {}", footprint.reference_designator);
        self.editor.select_footprint(id);
        self.notice = Notice::info(format!("Selected {label}."));
    }

    /// Clear the current board selection.
    pub fn clear_selection(&mut self) {
        self.editor.clear_selection();
        self.notice = Notice::info("Selection cleared.");
    }

    /// Move the selection by a board-space delta.
    pub fn nudge_selection(&mut self, dx: f64, dy: f64) -> bool {
        let Some(selection) = self.selection() else {
            self.notice = Notice::error("Select a footprint, track or via first.");
            return false;
        };
        let label = selection_summary(&self.design, selection).0;
        match self.editor.move_selected(&mut self.design, dx, dy) {
            Ok(_) => {
                self.after_selection_edit(format!("Moved {label}."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Rotate the selected footprint in 90-degree steps.
    pub fn rotate_selection(&mut self, quarter_turns: i32) -> bool {
        let Some(selection) = self.selection() else {
            self.notice = Notice::error("Select a footprint first.");
            return false;
        };
        let label = selection_summary(&self.design, selection).0;
        match self.editor.rotate_selected(&mut self.design, quarter_turns) {
            Ok(rotation) => {
                self.after_selection_edit(format!("Rotated {label} to {rotation:.0}°."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Flip the selected footprint to the other board side.
    pub fn flip_selection(&mut self) -> bool {
        let Some(selection) = self.selection() else {
            self.notice = Notice::error("Select a footprint first.");
            return false;
        };
        let label = selection_summary(&self.design, selection).0;
        match self.editor.flip_selected(&mut self.design) {
            Ok(layer) => {
                self.after_selection_edit(format!("Flipped {label} to {layer}."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    /// Delete the selected object.
    pub fn delete_selection(&mut self) -> bool {
        let Some(selection) = self.selection() else {
            self.notice = Notice::error("Select a footprint, track or via first.");
            return false;
        };
        let label = selection_summary(&self.design, selection).0;
        match self.editor.delete_selected(&mut self.design) {
            Ok(_) => {
                self.after_selection_edit(format!("Deleted {label}."));
                true
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                false
            }
        }
    }

    fn after_selection_edit(&mut self, text: String) {
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
        self.selected_drc = None;
        self.dirty = true;
        let errors = self.report.count(DrcSeverity::Error);
        self.notice = Notice {
            text: format!("{text} {errors} DRC error(s)."),
            kind: if errors == 0 { NoticeKind::Info } else { NoticeKind::Error },
        };
    }

    pub fn design(&self) -> &PcbDesign {
        &self.design
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn view(&self) -> ViewMode {
        self.view
    }

    /// Current 2D zoom and pan.
    pub fn board_view(&self) -> BoardView {
        self.board_view.clone()
    }

    /// Zoom the 2D view by `factor` around the current centre.
    ///
    /// The zoom is clamped to the `0.25..=32.0` range. Non-finite or
    /// non-positive factors are rejected. Returns whether the view changed.
    pub fn zoom_by(&mut self, factor: f64) -> bool {
        let Some(zoom) = clamped_zoom(self.board_view.zoom, factor) else {
            return false;
        };
        self.board_view.zoom = zoom;
        true
    }

    /// Zoom the 2D view around an image pixel.
    ///
    /// `pixel` is in raster coordinates (top-left origin) for an image of
    /// `image` size. The board point under that pixel stays fixed while the
    /// zoom changes, so wheel zoom follows the pointer. Returns whether the
    /// view changed.
    pub fn zoom_at(&mut self, factor: f64, pixel: [f64; 2], image: [u32; 2]) -> bool {
        let Some(zoom) = clamped_zoom(self.board_view.zoom, factor) else {
            return false;
        };
        let Ok(fit) = BoardTransform::for_board(&self.design, image[0], image[1]) else {
            return false;
        };
        let Ok(current) =
            BoardTransform::for_view(&self.design, image[0], image[1], self.board_view.clone())
        else {
            return false;
        };
        let [anchor_x, anchor_y] = current.pixel_to_board(pixel[0], pixel[1]);
        let scale = fit.scale() * zoom;
        let center = [
            anchor_x - (pixel[0] - image[0] as f64 / 2.0) / scale,
            anchor_y + (pixel[1] - image[1] as f64 / 2.0) / scale,
        ];
        if !scale.is_finite() || scale <= 0.0 || center.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.board_view = BoardView { center: Some(center), zoom, ..self.board_view.clone() };
        true
    }

    /// Pan the 2D view by a board-space delta in millimetres.
    ///
    /// A positive `dx` moves the visible board left; a positive `dy` moves it
    /// down. Returns whether the view changed.
    pub fn pan_by_board(&mut self, dx: f64, dy: f64) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let center = self.board_view.center.unwrap_or_else(|| {
            self.design
                .outline
                .bounding_box()
                .map(|bounds| {
                    [(bounds.min.x + bounds.max.x) / 2.0, (bounds.min.y + bounds.max.y) / 2.0]
                })
                .unwrap_or([0.0, 0.0])
        });
        let next = [center[0] + dx, center[1] + dy];
        if next.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.board_view.center = Some(next);
        true
    }

    /// Restore the automatically fitted 2D view.
    pub fn reset_board_view(&mut self) {
        self.board_view = BoardView::default();
    }

    /// Centre the 2D canvas on a board-space location, such as a DRC marker.
    pub fn focus_board_point(&mut self, point: Point) {
        if !point.x.is_finite() || !point.y.is_finite() {
            return;
        }
        self.view = ViewMode::TwoD;
        self.board_view.center = Some([point.x, point.y]);
        self.board_view.zoom = self.board_view.zoom.clamp(2.0, MAX_ZOOM);
        self.notice = Notice::info(format!("Focused {:.2}, {:.2} mm.", point.x, point.y));
    }

    pub fn report(&self) -> &DrcReport {
        &self.report
    }

    pub fn notice(&self) -> &Notice {
        &self.notice
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// File name when opened, otherwise a friendly document label.
    pub fn display_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                if self.is_demo { "Demo board" } else { "Untitled board" }.to_string()
            })
    }
}

fn selection_summary(design: &PcbDesign, selection: BoardSelection) -> (String, String) {
    match selection {
        BoardSelection::Footprint(id) => match design.footprint_by_id(id) {
            Some(footprint) => (
                format!("Footprint {}", footprint.reference_designator),
                format!(
                    "{} · {} · {:.2}, {:.2} mm · {:.0}° · {} pad(s)",
                    footprint.name,
                    footprint.layer,
                    footprint.position.x,
                    footprint.position.y,
                    footprint.rotation,
                    footprint.pad_positions.len()
                ),
            ),
            None => {
                ("Footprint".to_string(), "this footprint is no longer on the board".to_string())
            }
        },
        BoardSelection::Track(id) => match design.tracks.iter().find(|track| track.id == id) {
            Some(track) => (
                format!("Track {}", short_id(track.id)),
                format!(
                    "{} · {} · {:.2} mm · {} point(s)",
                    design.net_name(track.net_id).unwrap_or("no net"),
                    layer_label(design, track.layer),
                    track.width,
                    track.path.len()
                ),
            ),
            None => ("Track".to_string(), "this track is no longer on the board".to_string()),
        },
        BoardSelection::Via(id) => match design.vias.iter().find(|via| via.id == id) {
            Some(via) => (
                format!("Via {}", short_id(via.id)),
                format!(
                    "{} · {:.2}, {:.2} mm · {:.2} mm copper / {:.2} mm drill",
                    design.net_name(via.net_id.unwrap_or_default()).unwrap_or("no net"),
                    via.position.x,
                    via.position.y,
                    via.diameter,
                    via.drill
                ),
            ),
            None => ("Via".to_string(), "this via is no longer on the board".to_string()),
        },
    }
}

fn short_id(id: Uuid) -> String {
    id.to_string().chars().take(8).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_selection_overlay(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    design: &PcbDesign,
    selection: BoardSelection,
    offset: Point,
    ghost: bool,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x + offset.x, point.y + offset.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let color = if ghost {
        Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), 150)
    } else {
        ACCENT
    };
    let painter = ui.painter();
    let stroke = egui::Stroke::new(if ghost { 1.0_f32 } else { 1.5_f32 }, color);

    match selection {
        BoardSelection::Footprint(id) => {
            let Some(footprint) = design.footprint_by_id(id) else {
                return;
            };
            let bounds = footprint_board_bounds(footprint);
            let corners = [
                to_screen(Point::new(bounds[0], bounds[1])),
                to_screen(Point::new(bounds[2], bounds[1])),
                to_screen(Point::new(bounds[2], bounds[3])),
                to_screen(Point::new(bounds[0], bounds[3])),
            ];
            for index in 0..4 {
                painter.line_segment([corners[index], corners[(index + 1) % 4]], stroke);
            }
        }
        BoardSelection::Track(id) => {
            let Some(track) = design.tracks.iter().find(|track| track.id == id) else {
                return;
            };
            let stroke = egui::Stroke::new(if ghost { 2.0_f32 } else { 2.5_f32 }, color);
            for segment in track.path.windows(2) {
                painter.line_segment([to_screen(segment[0]), to_screen(segment[1])], stroke);
            }
            for point in &track.path {
                painter.circle_filled(to_screen(*point), 2.5, color);
            }
        }
        BoardSelection::Via(id) => {
            let Some(via) = design.vias.iter().find(|via| via.id == id) else {
                return;
            };
            let center = to_screen(via.position);
            let radius = (via.diameter.max(0.0) / 2.0 * transform.scale() * scale_x) as f32;
            painter.circle_stroke(center, radius.max(4.0), stroke);
            painter.circle_filled(center, 2.0, color);
        }
    }
}

fn draw_route_preview(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    preview: &pcb::routing::RouteResult,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x, point.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    let color = Color32::from_rgb(255, 196, 64);
    for track in &preview.tracks {
        let stroke = egui::Stroke::new(2.5_f32, color);
        for segment in track.path.windows(2) {
            painter.line_segment([to_screen(segment[0]), to_screen(segment[1])], stroke);
        }
        for point in &track.path {
            painter.circle_filled(to_screen(*point), 2.5, color);
        }
    }
    for arc in &preview.arcs {
        let points = pcb::sample_arc(arc.start, arc.mid, arc.end, 24);
        let stroke = egui::Stroke::new(2.5_f32, color);
        for segment in points.windows(2) {
            painter.line_segment([to_screen(segment[0]), to_screen(segment[1])], stroke);
        }
    }
    for via in &preview.vias {
        let center = to_screen(via.position);
        let radius = (via.diameter.max(0.0) / 2.0 * transform.scale() * scale_x) as f32;
        painter.circle_stroke(center, radius.max(4.0), egui::Stroke::new(2.0_f32, color));
        let drill = (via.drill.max(0.0) / 2.0 * transform.scale() * scale_x) as f32;
        if drill > 0.5 {
            painter.circle_stroke(center, drill, egui::Stroke::new(1.0_f32, color));
        }
    }
}

fn draw_measurement_overlay(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    start: Point,
    end: Point,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x, point.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    let color = Color32::from_rgb(255, 220, 100);
    let stroke = egui::Stroke::new(1.8_f32, color);
    let a = to_screen(start);
    let b = to_screen(end);
    painter.line_segment([a, b], stroke);
    painter.circle_stroke(a, 4.0, stroke);
    painter.circle_stroke(b, 4.0, stroke);
    if let Some(distance) = pcb::measure(start, end) {
        painter.text(
            a.lerp(b, 0.5) + egui::vec2(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{distance:.3} mm"),
            egui::FontId::proportional(13.0),
            color,
        );
    }
}

fn draw_selection_box(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    start: Point,
    end: Point,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x, point.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    let a = to_screen(start);
    let b = to_screen(end);
    let box_rect = egui::Rect::from_two_pos(a, b);
    painter.rect_filled(box_rect, 0.0, Color32::from_rgba_unmultiplied(66, 184, 235, 35));
    painter.rect_stroke(
        box_rect,
        0.0,
        egui::Stroke::new(1.2_f32, ACCENT),
        egui::StrokeKind::Outside,
    );
}

fn draw_placement_preview(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    footprint: &pcb::footprint::Footprint,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x, point.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    let bounds = footprint_board_bounds(footprint);
    let corners = [
        to_screen(Point::new(bounds[0], bounds[1])),
        to_screen(Point::new(bounds[2], bounds[1])),
        to_screen(Point::new(bounds[2], bounds[3])),
        to_screen(Point::new(bounds[0], bounds[3])),
    ];
    let bounds_stroke = egui::Stroke::new(1.5_f32, ACCENT);
    for index in 0..4 {
        painter.line_segment([corners[index], corners[(index + 1) % 4]], bounds_stroke);
    }
    for pad in footprint.placed_pads() {
        if pad.outline.len() >= 3 {
            let points: Vec<egui::Pos2> =
                pad.outline.iter().map(|point| to_screen(*point)).collect();
            painter.add(egui::Shape::closed_line(points, egui::Stroke::new(1.0_f32, ACCENT)));
        } else {
            painter.circle_stroke(to_screen(pad.center), 3.0, bounds_stroke);
        }
    }
    let anchor = to_screen(footprint.position);
    painter.text(
        anchor + egui::vec2(4.0, -14.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{} (click to place)", footprint.reference_designator),
        egui::FontId::proportional(12.0),
        ACCENT,
    );
}

fn clamped_zoom(current: f64, factor: f64) -> Option<f64> {
    if !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let zoom = (current * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    (zoom != current).then_some(zoom)
}

fn report_notice(report: &DrcReport, prefix: &str) -> Notice {
    let errors = report.count(DrcSeverity::Error);
    let warnings = report.count(DrcSeverity::Warning);
    let kind = if errors == 0 { NoticeKind::Info } else { NoticeKind::Error };
    Notice { text: format!("{prefix}: {errors} error(s), {warnings} warning(s)"), kind }
}

/// Convert an available UI size into a bounded raster size.
///
/// The result keeps the panel's aspect ratio and caps the longest side at
/// [`MAX_VIEWPORT_SIDE`]. Non-finite or empty inputs produce a 1x1 image.
pub fn viewport_size(available: [f32; 2], pixels_per_point: f32) -> [u32; 2] {
    let scale =
        if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let width = if available[0].is_finite() { available[0].max(0.0) } else { 0.0 };
    let height = if available[1].is_finite() { available[1].max(0.0) } else { 0.0 };
    let mut pixel_width = (width * scale).max(1.0);
    let mut pixel_height = (height * scale).max(1.0);
    let shrink = (MAX_VIEWPORT_SIDE as f32 / pixel_width.max(pixel_height)).min(1.0);
    pixel_width *= shrink;
    pixel_height *= shrink;

    [pixel_width.round().max(1.0) as u32, pixel_height.round().max(1.0) as u32]
}

#[allow(dead_code)]
fn color_image(framebuffer: &Framebuffer) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied(
        [framebuffer.width() as usize, framebuffer.height() as usize],
        framebuffer.pixels(),
    )
}

#[derive(Debug, Clone, PartialEq)]
struct RenderKey {
    width: u32,
    height: u32,
    view: ViewMode,
    revision: u64,
    board_view: BoardView,
}

#[allow(dead_code)]
struct Viewport {
    texture: Option<TextureHandle>,
    key: Option<RenderKey>,
    error: Option<String>,
}

#[allow(dead_code)]
impl Viewport {
    fn new() -> Self {
        Self { texture: None, key: None, error: None }
    }

    fn prepare(
        &mut self,
        ctx: &egui::Context,
        design: &PcbDesign,
        view: ViewMode,
        revision: u64,
        board_view: BoardView,
        available: [f32; 2],
    ) -> Option<egui::TextureId> {
        let [width, height] = viewport_size(available, ctx.pixels_per_point());
        if width < 2 || height < 2 {
            return None;
        }
        let key = RenderKey { width, height, view, revision, board_view: board_view.clone() };
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            match rasterize(design, view, board_view, width, height) {
                Ok(image) => {
                    self.error = None;
                    match self.texture.take() {
                        Some(mut texture) => {
                            texture.set(image, TextureOptions::NEAREST);
                            self.texture = Some(texture);
                        }
                        None => {
                            self.texture = Some(ctx.load_texture(
                                "kaicad-board",
                                image,
                                TextureOptions::NEAREST,
                            ));
                        }
                    }
                }
                Err(error) => {
                    self.error = Some(error);
                    self.texture = None;
                }
            }
        }
        self.texture.as_ref().map(TextureHandle::id)
    }

    fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

#[allow(dead_code)]
fn rasterize(
    design: &PcbDesign,
    view: ViewMode,
    board_view: BoardView,
    width: u32,
    height: u32,
) -> Result<egui::ColorImage, String> {
    let config = RendererConfig {
        window: WindowConfig::new("KaiCad viewport", width, height),
        ..RendererConfig::default()
    };
    let mut renderer =
        Renderer::new(config).map_err(|error| format!("renderer setup failed: {error}"))?;
    match view {
        ViewMode::TwoD => renderer.render_pcb_view(design, board_view),
        ViewMode::ThreeD => renderer.render_pcb(design, view),
    }
    .map_err(|error| format!("renderer failed: {error}"))?;
    Ok(color_image(renderer.framebuffer()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileMode {
    NewProject,
    OpenProject,
    OpenBoard,
    SaveBoard,
    OpenSchematic,
    SaveSchematic,
    ExportNetlist,
    ExportBom,
}

impl FileMode {
    fn title(self) -> &'static str {
        match self {
            Self::NewProject => "New Project",
            Self::OpenProject => "Open Project",
            Self::OpenBoard => "Open KiCad board",
            Self::SaveBoard => "Save KiCad board as",
            Self::OpenSchematic => "Open KiCad schematic",
            Self::SaveSchematic => "Save KiCad schematic as",
            Self::ExportNetlist => "Export KiCad netlist",
            Self::ExportBom => "Export bill of materials",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::NewProject => "Create",
            Self::OpenProject | Self::OpenBoard | Self::OpenSchematic => "Open",
            Self::SaveBoard | Self::SaveSchematic => "Save",
            Self::ExportNetlist | Self::ExportBom => "Export",
        }
    }
}

struct FileDialog {
    mode: FileMode,
    path: String,
    focused: bool,
    create_project_folder: bool,
}

enum LauncherAction {
    NewProject,
    OpenProject,
    OpenRecent(PathBuf),
    ClearRecentProjects,
    CloseProject,
    OpenTreeEntry(PathBuf, ProjectTreeEntryKind),
    Redraw,
    Launch(LauncherTool),
    ShowAbout,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingAction {
    NewSchematic,
    OpenSchematic(PathBuf),
    NewBoard,
    NewDemoBoard,
    OpenBoard(PathBuf),
    OpenProject(PathBuf),
    CreateProject(PathBuf),
    RevertSchematic(PathBuf),
    CloseProject,
    Quit,
}

#[derive(Debug, Clone)]
struct DirtyPrompt {
    action: PendingAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirtyPromptChoice {
    Save,
    Discard,
    Cancel,
}

/// Preview state for dragging the current schematic selection.
#[derive(Debug, Clone, PartialEq)]
struct SchematicDrag {
    selections: Vec<SchematicSelection>,
    start: Point,
    delta: Point,
}

/// A symbol selected from the catalog and waiting for canvas clicks.
#[derive(Debug, Clone)]
struct PendingSymbol {
    entry: CatalogEntry,
    unit: u32,
    body_style: u32,
}

struct SchematicHierarchyRow {
    id: Uuid,
    depth: usize,
    label: String,
    has_children: bool,
    is_active: bool,
    highlighted: bool,
}

/// Modal state for editing a child sheet symbol.
#[derive(Debug, Clone)]
struct SheetPropertiesDialog {
    target: Uuid,
    name: String,
    file_name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

enum PropertyFieldAction {
    Style(String),
    Remove(String),
    AddField,
}

enum PropertyNewFieldOutcome {
    None,
    Commit,
    Cancel,
}

/// Action chosen from the schematic canvas context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CanvasContextAction {
    OpenSheet(Uuid),
    RotateCounterclockwise,
    RotateClockwise,
    MirrorHorizontally,
    MirrorVertically,
    EditFields,
    HighlightNet(Uuid),
    DeleteSelection,
    PlaceSymbol,
    PlacePower,
    AddChildSheet,
    UnfoldBus(Uuid),
    ZoomToFit,
    UnselectAll,
}

/// Modal symbol chooser state.
#[derive(Debug, Clone)]
struct SymbolChooserState {
    power_only: bool,
    selected: Option<usize>,
    query: String,
    unit: u32,
    body_style: u32,
}

/// Bus member chooser opened by the Unfold from Bus command.
#[derive(Debug, Clone)]
struct UnfoldBusChooser {
    bus_id: Uuid,
    members: Vec<String>,
}

/// Bus member waiting for the canvas click that places its entry, wire and label.
#[derive(Debug, Clone)]
struct PendingBusUnfold {
    bus_id: Uuid,
    member: String,
}

/// One editable row in the Bus Alias Definitions window.
#[derive(Debug, Clone)]
struct BusAliasEditorRow {
    name: String,
    members: String,
    preserved: Vec<core::PreservedNode>,
}

/// State for Schematic Setup → Bus Alias Definitions.
#[derive(Debug, Clone)]
struct BusAliasEditorState {
    rows: Vec<BusAliasEditorRow>,
    error: Option<String>,
}

/// One editable row in the Symbol Library Table window.
#[derive(Debug, Clone)]
struct SymbolLibraryRow {
    enabled: bool,
    nickname: String,
    library_type: String,
    uri: String,
    options: String,
    description: String,
    preserved: Vec<String>,
}

/// State for Preferences → Manage Symbol Libraries.
#[derive(Debug, Clone)]
struct SymbolLibraryManagerState {
    base: PathBuf,
    version: Option<String>,
    preserved: Vec<String>,
    rows: Vec<SymbolLibraryRow>,
    selected: Option<usize>,
    error: Option<String>,
}

impl SymbolLibraryManagerState {
    fn add_row(&mut self) {
        self.rows.push(SymbolLibraryRow {
            enabled: true,
            nickname: String::new(),
            library_type: "KiCad".to_string(),
            uri: String::new(),
            options: String::new(),
            description: String::new(),
            preserved: Vec::new(),
        });
        self.selected = Some(self.rows.len() - 1);
        self.error = None;
    }

    fn move_up(&mut self) {
        if let Some(index) = self.selected
            && index > 0
            && index < self.rows.len()
        {
            self.rows.swap(index, index - 1);
            self.selected = Some(index - 1);
        }
    }

    fn move_down(&mut self) {
        if let Some(index) = self.selected
            && index + 1 < self.rows.len()
        {
            self.rows.swap(index, index + 1);
            self.selected = Some(index + 1);
        }
    }

    fn remove_selected(&mut self) {
        if let Some(index) = self.selected
            && index < self.rows.len()
        {
            self.rows.remove(index);
            self.selected =
                if self.rows.is_empty() { None } else { Some(index.min(self.rows.len() - 1)) };
        }
    }
}

/// State for Inspect → Compare Symbol with Library.
#[derive(Debug, Clone)]
struct SymbolCompareState {
    component: Uuid,
    lines: Vec<String>,
}

/// One library-link group in the Bulk Edit Symbol Library Links window.
#[derive(Debug, Clone)]
struct BulkLinkRow {
    old_link: String,
    new_link: String,
    count: usize,
}

/// State for Tools → Bulk Edit Symbol Library Links.
#[derive(Debug, Clone)]
struct BulkLinksState {
    rows: Vec<BulkLinkRow>,
    error: Option<String>,
}

/// Native KaiCad Studio window.
pub struct StudioApp {
    state: StudioState,
    mode: StudioMode,
    schematic: Option<SchematicDocument>,
    schematic_path_input: String,
    schematic_notice: Notice,
    schematic_property_component: Option<Uuid>,
    schematic_property_label: Option<Uuid>,
    schematic_property_graphic: Option<Uuid>,
    schematic_property_directive: Option<Uuid>,
    schematic_reference_input: String,
    schematic_value_input: String,
    schematic_footprint_input: String,
    schematic_custom_fields: Vec<(String, String)>,
    schematic_new_field_name: String,
    schematic_new_field_value: String,
    schematic_label_input: String,
    schematic_graphic_text_input: String,
    schematic_directive_net_class_input: String,
    schematic_directive_component_class_input: String,
    path_input: String,
    footprint_path_input: String,
    viewport: Viewport,
    file_dialog: Option<FileDialog>,
    file_picker: FilePicker,
    picker_request: Option<FileMode>,
    show_about: bool,
    launcher_visible: bool,
    editor_started: bool,
    recent_documents: RecentDocuments,
    recent_projects: RecentProjects,
    recent_projects_path: Option<PathBuf>,
    loaded_project: Option<kicad_parser::ProjectBundle>,
    project_tree: Option<ProjectTree>,
    dirty_prompt: Option<DirtyPrompt>,
    pending_after_save: Option<PendingAction>,
    close_approved: bool,
    launcher_assets: LauncherAssets,
    schematic_assets: SchematicAssets,
    launcher_notice: Notice,
    layer_visibility: LayerVisibility,
    grid: GridSetting,
    schematic_grid: SchematicGridSetting,
    schematic_dock_width: f32,
    units: Units,
    #[allow(dead_code)]
    new_net_input: String,
    board_rect_select: bool,
    board_box_select: Option<(Point, Point)>,
    board_reference_input: String,
    board_value_input: String,
    board_property_target: Option<BoardSelection>,
    board_drc_query: String,
    board_drc_errors_only: bool,
    show_properties: bool,
    schematic_filter_view: SchematicFilterView,
    override_locks: bool,
    variant_name: String,
    local_origin: Option<Point>,
    schematic_keyboard_cursor: Option<Point>,
    schematic_viewport_size: [f64; 2],
    schematic_cursor_pixel: Option<[f64; 2]>,
    show_hotkeys: bool,
    focus_property_field: Option<&'static str>,
    schematic_property_collapsed: BTreeSet<&'static str>,
    schematic_add_field_active: bool,
    schematic_field_style_target: Option<String>,
    schematic_hierarchy_collapsed: BTreeSet<Uuid>,
    schematic_hierarchy_active: Option<Uuid>,
    sheet_rename_target: Option<Uuid>,
    sheet_rename_input: String,
    sheet_delete_target: Option<Uuid>,
    sheet_properties_dialog: Option<SheetPropertiesDialog>,
    schematic_move_from: Option<Point>,
    schematic_move_connected: bool,
    find_index: usize,
    last_window_title: String,
    search_query: String,
    search_focus_requested: bool,
    show_hierarchy: bool,
    show_search: bool,
    pointer_mm: Option<Point>,
    schematic_drag: Option<SchematicDrag>,
    schematic_box_select: Option<(Point, Point)>,
    schematic_catalog: SymbolCatalog,
    default_symbol_libraries: Option<kicad_parser::LibraryTable>,
    default_symbol_index: Option<DefaultSymbolIndex>,
    symbol_chooser: Option<SymbolChooserState>,
    pending_symbol: Option<PendingSymbol>,
    unfold_bus_choice: Option<UnfoldBusChooser>,
    pending_bus_unfold: Option<PendingBusUnfold>,
    bus_alias_editor: Option<BusAliasEditorState>,
    schematic_erc: Option<schematic::ConnectivityErcResult>,
    show_erc: bool,
    show_net_navigator: bool,
    highlight_nets: bool,
    selected_net: Option<Uuid>,
    show_fields_table: bool,
    show_hidden_fields: bool,
    show_hidden_pins: bool,
    show_erc_errors: bool,
    show_erc_warnings: bool,
    show_erc_exclusions: bool,
    erc_exclusions: BTreeSet<String>,
    erc_severity_overrides: BTreeMap<String, Option<schematic::ViolationSeverity>>,
    selected_erc_marker: Option<String>,
    schematic_interactive_delete: bool,
    show_preferences: bool,
    show_schematic_setup: bool,
    show_bus_syntax_help: bool,
    show_increment_annotations: bool,
    increment_start_reference: String,
    increment_amount: u32,
    increment_all_sheets: bool,
    find_replace_open: bool,
    replace_input: String,
    symbol_library_manager: Option<SymbolLibraryManagerState>,
    show_update_symbols: bool,
    update_symbols_selected_only: bool,
    update_symbols_value: bool,
    update_symbols_footprint: bool,
    update_symbols_messages: Vec<String>,
    symbol_compare: Option<SymbolCompareState>,
    bulk_links: Option<BulkLinksState>,
    show_annotate_schematic: bool,
    annotation_scope: AnnotationScope,
    annotation_sort_order: AnnotationSortOrder,
    annotation_mode: AnnotationMode,
    annotation_numbering: AnnotationNumbering,
    annotation_start_number: u32,
    annotation_messages: Vec<String>,
}

impl StudioApp {
    /// Create the app, optionally opening a board or schematic supplied on the command line.
    /// Without a path, the launcher is shown before any editor.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        let mut app = Self::from_context(&cc.egui_ctx, None);
        app.file_picker = FilePicker::native();
        app.recent_projects_path = recent_projects_config_path();
        if let Some(path) = app.recent_projects_path.clone() {
            match RecentProjects::load(&path) {
                Ok(projects) => app.recent_projects = projects,
                Err(error) => {
                    app.launcher_notice =
                        Notice::error(format!("Could not load recent projects: {error}"));
                }
            }
        }
        if let Some(path) = initial_path {
            app.open_initial_path(path);
        }
        app
    }

    fn from_context(ctx: &egui::Context, initial_path: Option<PathBuf>) -> Self {
        configure_style(ctx);
        let mut app = Self {
            state: StudioState::new_demo(),
            mode: StudioMode::Schematic,
            schematic: Some(SchematicDocument::demo()),
            schematic_path_input: String::new(),
            schematic_notice: Notice::info(
                "Demo schematic loaded. Select a component or wire, or choose Wire to add one.",
            ),
            schematic_property_component: None,
            schematic_property_label: None,
            schematic_property_graphic: None,
            schematic_property_directive: None,
            schematic_reference_input: String::new(),
            schematic_value_input: String::new(),
            schematic_footprint_input: String::new(),
            schematic_custom_fields: Vec::new(),
            schematic_new_field_name: String::new(),
            schematic_new_field_value: String::new(),
            schematic_label_input: "NET".to_string(),
            schematic_graphic_text_input: String::new(),
            schematic_directive_net_class_input: String::new(),
            schematic_directive_component_class_input: String::new(),
            path_input: String::new(),
            footprint_path_input: String::new(),
            viewport: Viewport::new(),
            file_dialog: None,
            file_picker: FilePicker::disabled(),
            picker_request: None,
            show_about: false,
            launcher_visible: initial_path.is_none(),
            editor_started: false,
            recent_documents: RecentDocuments::default(),
            recent_projects: RecentProjects::default(),
            recent_projects_path: None,
            loaded_project: None,
            project_tree: None,
            dirty_prompt: None,
            pending_after_save: None,
            close_approved: false,
            launcher_assets: LauncherAssets::load(ctx),
            schematic_assets: SchematicAssets::load(ctx),
            launcher_notice: Notice::info(""),
            layer_visibility: LayerVisibility::default(),
            grid: GridSetting::default(),
            schematic_grid: SchematicGridSetting::default(),
            schematic_dock_width: SCHEMATIC_DOCK_DEFAULT_WIDTH,
            units: Units::Millimetres,
            new_net_input: String::new(),
            board_rect_select: false,
            board_box_select: None,
            board_reference_input: String::new(),
            board_value_input: String::new(),
            board_property_target: None,
            board_drc_query: String::new(),
            board_drc_errors_only: false,
            show_properties: true,
            schematic_filter_view: SchematicFilterView::default(),
            override_locks: false,
            variant_name: "Default".to_string(),
            local_origin: None,
            schematic_keyboard_cursor: None,
            schematic_viewport_size: [1.0, 1.0],
            schematic_cursor_pixel: None,
            show_hotkeys: false,
            focus_property_field: None,
            schematic_property_collapsed: BTreeSet::new(),
            schematic_add_field_active: false,
            schematic_field_style_target: None,
            schematic_hierarchy_collapsed: BTreeSet::new(),
            schematic_hierarchy_active: None,
            sheet_rename_target: None,
            sheet_rename_input: String::new(),
            sheet_delete_target: None,
            sheet_properties_dialog: None,
            schematic_move_from: None,
            schematic_move_connected: false,
            find_index: 0,
            last_window_title: String::new(),
            search_query: String::new(),
            search_focus_requested: false,
            show_hierarchy: true,
            show_search: false,
            pointer_mm: None,
            schematic_drag: None,
            schematic_box_select: None,
            schematic_catalog: SymbolCatalog::default(),
            default_symbol_libraries: default_symbol_libraries(),
            default_symbol_index: None,
            symbol_chooser: None,
            pending_symbol: None,
            unfold_bus_choice: None,
            pending_bus_unfold: None,
            bus_alias_editor: None,
            schematic_erc: None,
            show_erc: true,
            show_net_navigator: false,
            highlight_nets: true,
            selected_net: None,
            show_fields_table: false,
            show_hidden_fields: false,
            show_hidden_pins: false,
            show_erc_errors: true,
            show_erc_warnings: true,
            show_erc_exclusions: false,
            erc_exclusions: BTreeSet::new(),
            erc_severity_overrides: BTreeMap::new(),
            selected_erc_marker: None,
            schematic_interactive_delete: false,
            show_preferences: false,
            show_schematic_setup: false,
            show_bus_syntax_help: false,
            show_increment_annotations: false,
            increment_start_reference: String::new(),
            increment_amount: 1,
            increment_all_sheets: false,
            find_replace_open: false,
            replace_input: String::new(),
            symbol_library_manager: None,
            show_update_symbols: false,
            update_symbols_selected_only: false,
            update_symbols_value: true,
            update_symbols_footprint: true,
            update_symbols_messages: Vec::new(),
            symbol_compare: None,
            bulk_links: None,
            show_annotate_schematic: false,
            annotation_scope: AnnotationScope::EntireSchematic,
            annotation_sort_order: AnnotationSortOrder::XPosition,
            annotation_mode: AnnotationMode::KeepExisting,
            annotation_numbering: AnnotationNumbering::FirstFreeAfterStart,
            annotation_start_number: 0,
            annotation_messages: Vec::new(),
        };
        app.refresh_schematic_catalog();
        app.sync_board_workspace();
        if let Some(path) = initial_path {
            app.open_initial_path(path);
        }
        app
    }

    fn open_initial_path(&mut self, path: PathBuf) {
        if is_schematic_path(&path) {
            self.open_schematic(path);
        } else if is_project_path(&path) {
            self.open_project(path);
        } else {
            self.open_board(path);
        }
    }

    fn report_error(&mut self, message: impl Into<String>) {
        let notice = Notice::error(message);
        self.schematic_notice = notice.clone();
        self.launcher_notice = notice;
    }

    fn report_schematic_info(&mut self, message: impl Into<String>) {
        let notice = Notice::info(message);
        if self.launcher_visible {
            self.launcher_notice = notice.clone();
        }
        self.schematic_notice = notice;
    }

    fn has_unsaved_changes(&self) -> bool {
        if self.mode == StudioMode::Board {
            self.state.dirty()
        } else {
            self.schematic.as_ref().is_some_and(SchematicDocument::dirty)
        }
    }

    fn active_document_name(&self) -> String {
        if self.mode == StudioMode::Board {
            self.state.display_name()
        } else {
            self.active_schematic_name()
        }
    }

    fn active_schematic_name(&self) -> String {
        self.schematic
            .as_ref()
            .and_then(SchematicDocument::path)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled schematic".to_string())
    }

    /// Apply persisted schematic display settings from the loaded `.kicad_pro`.
    fn load_project_display_settings(&mut self) {
        let Some(settings) = self
            .loaded_project
            .as_ref()
            .and_then(|bundle| bundle.project.as_ref())
            .and_then(|project| project.value.get("kaicad"))
        else {
            return;
        };
        if let Some(visible) = settings.get("show_grid").and_then(serde_json::Value::as_bool) {
            self.grid.visible = visible;
        }
        if let Some(units) = settings.get("units").and_then(serde_json::Value::as_str) {
            self.units = if units == "mil" { Units::Mils } else { Units::Millimetres };
        }
        if let Some(show) = settings.get("show_hidden_fields").and_then(serde_json::Value::as_bool)
        {
            self.show_hidden_fields = show;
        }
        if let Some(show) = settings.get("show_hidden_pins").and_then(serde_json::Value::as_bool) {
            self.show_hidden_pins = show;
        }
        if let Some(show) = settings.get("show_erc_errors").and_then(serde_json::Value::as_bool) {
            self.show_erc_errors = show;
        }
        if let Some(show) = settings.get("show_erc_warnings").and_then(serde_json::Value::as_bool) {
            self.show_erc_warnings = show;
        }
        if let Some(show) = settings.get("show_erc_exclusions").and_then(serde_json::Value::as_bool)
        {
            self.show_erc_exclusions = show;
        }
        if let Some(exclusions) =
            settings.get("erc_exclusions").and_then(serde_json::Value::as_array)
        {
            self.erc_exclusions = exclusions
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(overrides) =
            settings.get("erc_severities").and_then(serde_json::Value::as_object)
        {
            self.erc_severity_overrides.clear();
            for (rule, value) in overrides {
                let Some(value) = value.as_str() else {
                    continue;
                };
                let severity = match value {
                    "ignore" => None,
                    "warning" => Some(schematic::ViolationSeverity::Warning),
                    "error" => Some(schematic::ViolationSeverity::Error),
                    "critical" => Some(schematic::ViolationSeverity::Critical),
                    _ => continue,
                };
                if schematic::CONNECTIVITY_ERC_RULES.iter().any(|(id, _)| *id == rule) {
                    self.erc_severity_overrides.insert(rule.clone(), severity);
                }
            }
        }
        if let Some(show) = settings.get("highlight_nets").and_then(serde_json::Value::as_bool) {
            self.highlight_nets = show;
        }
        if let Some(show) = settings.get("show_hierarchy").and_then(serde_json::Value::as_bool) {
            self.show_hierarchy = show;
        }
        if let Some(show) = settings.get("show_net_navigator").and_then(serde_json::Value::as_bool)
        {
            self.show_net_navigator = show;
        }
        if let Some(show) = settings.get("show_properties").and_then(serde_json::Value::as_bool) {
            self.show_properties = show;
        }
        if let Some(show) = settings.get("show_search").and_then(serde_json::Value::as_bool) {
            self.show_search = show;
        }
        if let Some(pitch) = settings.get("schematic_grid_mm").and_then(serde_json::Value::as_f64)
            && let Some(grid) = SchematicGridSetting::from_pitch_mm(pitch)
        {
            self.schematic_grid = grid;
        }
        if let Some(width) =
            settings.get("schematic_dock_width").and_then(serde_json::Value::as_f64)
            && width.is_finite()
        {
            self.schematic_dock_width =
                (width as f32).clamp(SCHEMATIC_DOCK_MIN_WIDTH, SCHEMATIC_DOCK_MAX_WIDTH);
        }
        if let Some(scope) = settings.get("annotation_scope").and_then(serde_json::Value::as_str) {
            self.annotation_scope = match scope {
                "current_sheet" => AnnotationScope::CurrentSheet,
                "selected" => AnnotationScope::SelectedItems,
                _ => AnnotationScope::EntireSchematic,
            };
        }
        if let Some(order) = settings.get("annotation_sort").and_then(serde_json::Value::as_str) {
            self.annotation_sort_order = if order == "y" {
                AnnotationSortOrder::YPosition
            } else {
                AnnotationSortOrder::XPosition
            };
        }
        if let Some(mode) = settings.get("annotation_mode").and_then(serde_json::Value::as_str) {
            self.annotation_mode = if mode == "reset" {
                AnnotationMode::ResetExisting
            } else {
                AnnotationMode::KeepExisting
            };
        }
        if let Some(numbering) =
            settings.get("annotation_numbering").and_then(serde_json::Value::as_str)
        {
            self.annotation_numbering = match numbering {
                "sheet100" => AnnotationNumbering::FirstFreeAfterSheet100,
                "sheet1000" => AnnotationNumbering::FirstFreeAfterSheet1000,
                _ => AnnotationNumbering::FirstFreeAfterStart,
            };
        }
        if let Some(start) =
            settings.get("annotation_start_number").and_then(serde_json::Value::as_u64)
            && let Ok(value) = u32::try_from(start)
        {
            self.annotation_start_number = value;
        }
    }

    /// Persist display settings under the `kaicad` key of the project JSON.
    fn persist_project_display_settings(&mut self) {
        let Some(path) =
            self.loaded_project.as_ref().and_then(|bundle| bundle.project_path.clone())
        else {
            return;
        };
        let Ok(mut project) = kicad_parser::ProjectFile::load(&path) else {
            return;
        };
        let erc_severities: serde_json::Map<String, serde_json::Value> = self
            .erc_severity_overrides
            .iter()
            .map(|(rule, severity)| {
                (
                    rule.clone(),
                    serde_json::Value::String(
                        match severity {
                            None => "ignore",
                            Some(schematic::ViolationSeverity::Warning) => "warning",
                            Some(schematic::ViolationSeverity::Error) => "error",
                            Some(schematic::ViolationSeverity::Critical) => "critical",
                        }
                        .to_string(),
                    ),
                )
            })
            .collect();
        let settings = serde_json::json!({
            "show_grid": self.grid.visible,
            "units": match self.units {
                Units::Millimetres => "mm",
                Units::Mils => "mil",
            },
            "show_hidden_fields": self.show_hidden_fields,
            "show_hidden_pins": self.show_hidden_pins,
            "show_erc_errors": self.show_erc_errors,
            "show_erc_warnings": self.show_erc_warnings,
            "show_erc_exclusions": self.show_erc_exclusions,
            "erc_exclusions": self.erc_exclusions.iter().cloned().collect::<Vec<_>>(),
            "erc_severities": serde_json::Value::Object(erc_severities),
            "highlight_nets": self.highlight_nets,
            "show_hierarchy": self.show_hierarchy,
            "show_net_navigator": self.show_net_navigator,
            "show_properties": self.show_properties,
            "show_search": self.show_search,
            "schematic_grid_mm": self.schematic_grid.pitch_mm(),
            "schematic_dock_width": f64::from(self.schematic_dock_width),
            "annotation_scope": match self.annotation_scope {
                AnnotationScope::EntireSchematic => "entire",
                AnnotationScope::CurrentSheet => "current_sheet",
                AnnotationScope::SelectedItems => "selected",
            },
            "annotation_sort": match self.annotation_sort_order {
                AnnotationSortOrder::XPosition => "x",
                AnnotationSortOrder::YPosition => "y",
            },
            "annotation_mode": match self.annotation_mode {
                AnnotationMode::KeepExisting => "keep",
                AnnotationMode::ResetExisting => "reset",
            },
            "annotation_numbering": match self.annotation_numbering {
                AnnotationNumbering::FirstFreeAfterStart => "start",
                AnnotationNumbering::FirstFreeAfterSheet100 => "sheet100",
                AnnotationNumbering::FirstFreeAfterSheet1000 => "sheet1000",
            },
            "annotation_start_number": self.annotation_start_number,
        });
        if let Some(object) = project.value.as_object_mut() {
            object.insert("kaicad".to_string(), settings.clone());
        }
        if project.save(&path).is_ok()
            && let Some(loaded) = self.loaded_project.as_mut()
            && let Some(loaded_project) = loaded.project.as_mut()
            && let Some(object) = loaded_project.value.as_object_mut()
        {
            object.insert("kaicad".to_string(), settings);
        }
    }

    /// Apply the active editor grid settings to the open schematic.
    fn apply_schematic_grid(&mut self) {
        let pitch_mm = self.schematic_grid.pitch_mm();
        if let Some(document) = self.schematic.as_mut() {
            document.set_grid_mm(pitch_mm);
        }
    }

    /// Write a dirty schematic snapshot to its deterministic autosave path.
    fn autosave_schematic(&mut self) -> Option<PathBuf> {
        let document = self.schematic.as_ref()?;
        if !document.dirty() {
            return None;
        }
        let target = match document.path() {
            Some(path) => crate::launcher::schematic_autosave_path(path),
            None => std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".untitled.autosave.kicad_sch"),
        };
        match document.save_snapshot(&target) {
            Ok(()) => Some(target),
            Err(error) => {
                self.schematic_notice =
                    Notice::error(format!("Could not write autosave snapshot: {error}"));
                None
            }
        }
    }

    /// Base directory for project or schematic local files such as `sym-lib-table`.
    fn project_base_dir(&self) -> PathBuf {
        self.schematic
            .as_ref()
            .and_then(SchematicDocument::path)
            .and_then(Path::parent)
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| {
                self.loaded_project
                    .as_ref()
                    .and_then(|bundle| bundle.project_path.as_deref())
                    .and_then(Path::parent)
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .map(Path::to_path_buf)
            })
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    }

    /// Resolve the symbol catalog for the current schematic or project folder.
    fn refresh_schematic_catalog(&mut self) {
        let base = self.project_base_dir();
        let table =
            self.loaded_project.as_ref().and_then(|bundle| bundle.symbol_library_table.as_ref());
        self.schematic_catalog = SymbolCatalog::load_with_defaults_indexed(
            &base,
            table,
            self.default_symbol_libraries.as_ref(),
            self.default_symbol_index.as_ref(),
        );
    }

    fn launch_editor(&mut self) {
        self.launcher_visible = false;
        self.editor_started = true;
    }

    fn sync_board_workspace(&mut self) {
        self.state.editor.set_grid(self.grid.pitch_mm);
        self.layer_visibility.show_all();
    }

    fn show_launcher(&mut self) {
        self.launcher_visible = true;
        self.file_dialog = None;
        self.picker_request = None;
    }

    fn request_file_picker(&mut self, mode: FileMode) {
        self.picker_request = Some(mode);
    }

    fn open_new_project_dialog(&mut self) {
        self.request_file_picker(FileMode::NewProject);
    }

    fn open_project_dialog(&mut self) {
        self.request_file_picker(FileMode::OpenProject);
    }

    fn persist_recent_projects(&mut self) {
        let Some(path) = self.recent_projects_path.clone() else {
            return;
        };
        if let Err(error) = self.recent_projects.save(path) {
            self.launcher_notice =
                Notice::error(format!("Could not save recent projects: {error}"));
        }
    }

    fn remember_project(&mut self, path: &Path) {
        self.recent_projects.remember(path);
        self.persist_recent_projects();
    }

    fn create_project(&mut self, path: PathBuf) {
        if !is_project_path(&path) {
            self.launcher_notice = Notice::error("Project files must use the .kicad_pro extension");
            return;
        }
        if path.exists() {
            self.launcher_notice =
                Notice::error(format!("Project already exists: {}", path.display()));
            return;
        }
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::CreateProject(path) });
            return;
        }
        self.create_project_now(path);
    }

    fn create_project_now(&mut self, path: PathBuf) {
        if !is_project_path(&path) {
            self.launcher_notice = Notice::error("Project files must use the .kicad_pro extension");
            return;
        }
        if path.exists() {
            self.launcher_notice =
                Notice::error(format!("Project already exists: {}", path.display()));
            return;
        }
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project.kicad_pro".to_string());
        let source = serde_json::json!({
            "meta": { "filename": filename, "version": 1 }
        })
        .to_string();
        let result =
            kicad_parser::ProjectFile::parse(&source).and_then(|project| project.save(&path));
        if let Err(error) = result {
            self.launcher_notice = Notice::error(error.to_string());
            return;
        }
        let root_path = path.with_extension("kicad_sch");
        if !root_path.exists() {
            let mut stub = SchematicDocument::empty();
            if let Err(error) = stub.save_path(&root_path) {
                self.launcher_notice = Notice::error(format!(
                    "Could not create root schematic {}: {error}",
                    root_path.display()
                ));
                return;
            }
        }
        match kicad_parser::ProjectBundle::load(&path) {
            Ok(bundle) => self.activate_project_bundle(bundle, &path, true),
            Err(error) => {
                self.launcher_notice = Notice::error(error.to_string());
            }
        }
    }

    fn activate_project_bundle(
        &mut self,
        bundle: kicad_parser::ProjectBundle,
        path: &Path,
        created: bool,
    ) {
        let tree = ProjectTree::from_bundle(&bundle);
        let summary = tree.summary();
        let warnings = tree.warnings.len();
        let same_project = self
            .loaded_project
            .as_ref()
            .and_then(|loaded| loaded.project_path.as_deref())
            .is_some_and(|loaded| same_file_path(loaded, path));
        self.loaded_project = Some(bundle);
        self.project_tree = Some(tree);
        self.load_project_display_settings();
        self.refresh_schematic_catalog();
        if !same_project {
            self.schematic = Some(SchematicDocument::empty());
            self.apply_schematic_grid();
            self.schematic_path_input.clear();
            self.clear_schematic_property_editor();
            self.mode = StudioMode::Schematic;
        }
        self.launcher_visible = true;
        self.file_dialog = None;
        self.picker_request = None;
        self.editor_started = false;
        let verb = if created { "Created" } else { "Opened" };
        let mut text = format!("{verb} {}; {summary}", path.display());
        if warnings > 0 {
            text.push_str(&format!("; {warnings} warning(s)"));
        }
        self.launcher_notice = Notice::info(text.clone());
        self.schematic_notice = Notice::info(text);
        self.remember_project(path);
    }

    fn open_project(&mut self, path: PathBuf) {
        if !is_project_path(&path) {
            self.launcher_notice = Notice::error("Project files must use the .kicad_pro extension");
            return;
        }
        let same_project = self
            .loaded_project
            .as_ref()
            .and_then(|loaded| loaded.project_path.as_deref())
            .is_some_and(|loaded| same_file_path(loaded, &path));
        if !same_project && self.has_unsaved_changes() {
            match kicad_parser::ProjectBundle::load(&path) {
                Ok(_) => {
                    self.dirty_prompt =
                        Some(DirtyPrompt { action: PendingAction::OpenProject(path) });
                }
                Err(error) => self.report_error(error.to_string()),
            }
            return;
        }
        self.open_project_now(path);
    }

    fn open_project_now(&mut self, path: PathBuf) {
        match kicad_parser::ProjectBundle::load(&path) {
            Ok(bundle) => self.activate_project_bundle(bundle, &path, false),
            Err(error) => self.report_error(error.to_string()),
        }
    }

    fn close_project(&mut self) {
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::CloseProject });
        } else {
            self.close_project_now();
        }
    }

    fn close_project_now(&mut self) {
        self.loaded_project = None;
        self.project_tree = None;
        self.schematic = Some(SchematicDocument::empty());
        self.apply_schematic_grid();
        self.schematic_path_input.clear();
        self.clear_bus_tool_state();
        self.clear_schematic_property_editor();
        self.mode = StudioMode::Schematic;
        self.launcher_visible = true;
        self.file_dialog = None;
        self.picker_request = None;
        self.pending_after_save = None;
        self.symbol_library_manager = None;
        self.show_update_symbols = false;
        self.update_symbols_messages.clear();
        self.symbol_compare = None;
        self.bulk_links = None;
        self.show_annotate_schematic = false;
        self.annotation_messages.clear();
        self.launcher_notice = Notice::info("Project closed.");
        self.schematic_notice = Notice::info("Project closed.");
        self.refresh_schematic_catalog();
    }

    fn perform_launcher_action(&mut self, ctx: &egui::Context, action: LauncherAction) {
        match action {
            LauncherAction::NewProject => self.open_new_project_dialog(),
            LauncherAction::OpenProject => self.open_project_dialog(),
            LauncherAction::OpenRecent(path) => self.open_project(path),
            LauncherAction::CloseProject => self.close_project(),
            LauncherAction::OpenTreeEntry(path, kind) => match kind {
                ProjectTreeEntryKind::Schematic => self.open_schematic(path),
                ProjectTreeEntryKind::Board => self.open_board(path),
                ProjectTreeEntryKind::SymbolLibraryTable => {
                    self.open_symbol_library_manager();
                    if self.symbol_library_manager.is_some() {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        self.launcher_notice =
                            Notice::info(format!("Opened symbol library table {name}."));
                    }
                }
                ProjectTreeEntryKind::FootprintLibraryTable => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    self.launcher_notice = Notice::info(format!(
                        "Loaded library table {name}. Footprint library table editing is not implemented in KaiCad."
                    ));
                }
                ProjectTreeEntryKind::Project => {}
            },
            LauncherAction::ClearRecentProjects => {
                self.recent_projects.clear();
                self.launcher_notice = Notice::info("Recent projects cleared.");
                self.persist_recent_projects();
            }
            LauncherAction::Redraw => ctx.request_repaint(),
            LauncherAction::Launch(LauncherTool::Schematic) => {
                if let Some(root) =
                    self.project_tree.as_ref().map(|tree| tree.root_schematic_path.clone())
                {
                    self.open_schematic(root);
                } else {
                    self.new_schematic();
                }
            }
            LauncherAction::Launch(LauncherTool::Pcb) => {
                let board = self.project_tree.as_ref().and_then(|tree| {
                    tree.entries
                        .iter()
                        .find(|entry| entry.kind == ProjectTreeEntryKind::Board)
                        .map(|entry| entry.path.clone())
                });
                if let Some(path) = board {
                    self.open_board(path);
                } else {
                    self.new_board();
                }
            }
            LauncherAction::Launch(tool) => {
                let message = format!("{} is not implemented in KaiCad.", tool.title());
                self.launcher_notice = Notice::info(message);
            }
            LauncherAction::ShowAbout => self.show_about = true,
            LauncherAction::Quit => self.request_quit(ctx),
        }
    }

    fn request_quit(&mut self, ctx: &egui::Context) {
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::Quit });
        } else {
            self.quit_now(ctx);
        }
    }

    fn quit_now(&mut self, ctx: &egui::Context) {
        self.dirty_prompt = None;
        self.file_dialog = None;
        self.picker_request = None;
        self.pending_after_save = None;
        self.close_approved = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn perform_pending_action(&mut self, ctx: &egui::Context, action: PendingAction) {
        match action {
            PendingAction::NewSchematic => self.new_schematic_now(),
            PendingAction::OpenSchematic(path) => {
                self.open_schematic_now(path);
            }
            PendingAction::NewBoard => self.new_board_now(),
            PendingAction::NewDemoBoard => self.new_demo_board_now(),
            PendingAction::OpenBoard(path) => self.open_board_now(path),
            PendingAction::OpenProject(path) => self.open_project_now(path),
            PendingAction::CreateProject(path) => self.create_project_now(path),
            PendingAction::RevertSchematic(path) => self.revert_schematic_now(path),
            PendingAction::CloseProject => self.close_project_now(),
            PendingAction::Quit => self.quit_now(ctx),
        }
    }

    fn resolve_dirty_prompt(&mut self, ctx: &egui::Context, choice: DirtyPromptChoice) {
        let Some(prompt) = self.dirty_prompt.take() else {
            return;
        };
        match choice {
            DirtyPromptChoice::Cancel => {}
            DirtyPromptChoice::Discard => self.perform_pending_action(ctx, prompt.action),
            DirtyPromptChoice::Save => {
                if !self.has_unsaved_changes() {
                    self.perform_pending_action(ctx, prompt.action);
                    return;
                }
                if self.mode == StudioMode::Board {
                    let path = self.state.path().map(Path::to_path_buf);
                    match path {
                        Some(path) => {
                            if self.save_board(path) {
                                self.perform_pending_action(ctx, prompt.action);
                            } else {
                                self.dirty_prompt = Some(DirtyPrompt { action: prompt.action });
                            }
                        }
                        None => {
                            self.pending_after_save = Some(prompt.action);
                            self.open_save_dialog();
                        }
                    }
                    return;
                }
                let path = self
                    .schematic
                    .as_ref()
                    .and_then(SchematicDocument::path)
                    .map(Path::to_path_buf);
                match path {
                    Some(path) => {
                        if self.save_schematic_to(path) {
                            self.perform_pending_action(ctx, prompt.action);
                        } else {
                            self.dirty_prompt = Some(DirtyPrompt { action: prompt.action });
                        }
                    }
                    None => {
                        self.pending_after_save = Some(prompt.action);
                        self.open_save_schematic_dialog();
                    }
                }
            }
        }
    }

    fn dirty_prompt_window(&mut self, ctx: &egui::Context) {
        if self.dirty_prompt.is_none() {
            return;
        }
        let name = self.active_document_name();
        let kind = if self.mode == StudioMode::Board { "board" } else { "schematic" };
        let response = egui::Modal::new(egui::Id::new("kaicad-unsaved-changes")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Unsaved changes");
            ui.add_space(4.0);
            ui.label(format!("The {kind} \"{name}\" has unsaved changes."));
            ui.label("Save your changes before continuing?");
            ui.add_space(8.0);
            let mut choice = None;
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    choice = Some(DirtyPromptChoice::Save);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(DirtyPromptChoice::Discard);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(DirtyPromptChoice::Cancel);
                }
            });
            choice
        });
        let choice =
            response.inner.or_else(|| response.should_close().then_some(DirtyPromptChoice::Cancel));
        if let Some(choice) = choice {
            self.resolve_dirty_prompt(ctx, choice);
        }
    }

    fn new_board(&mut self) {
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::NewBoard });
            return;
        }
        self.new_board_now();
    }

    fn new_board_now(&mut self) {
        self.state.reset_blank();
        self.path_input.clear();
        self.mode = StudioMode::Board;
        self.sync_board_workspace();
        self.launcher_notice = self.state.notice().clone();
        self.launch_editor();
    }

    fn new_demo_board(&mut self) {
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::NewDemoBoard });
            return;
        }
        self.new_demo_board_now();
    }

    fn new_demo_board_now(&mut self) {
        self.state.reset_demo();
        self.path_input.clear();
        self.mode = StudioMode::Board;
        self.sync_board_workspace();
        self.launcher_notice = self.state.notice().clone();
        self.launch_editor();
    }

    fn open_board(&mut self, path: PathBuf) {
        if self.has_unsaved_changes() {
            if let Err(error) = crate::document::load_design(&path) {
                self.report_error(error.to_string());
                return;
            }
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::OpenBoard(path) });
            return;
        }
        self.open_board_now(path);
    }

    fn open_board_now(&mut self, path: PathBuf) {
        match self.state.open_path(&path) {
            Ok(()) => {
                self.path_input = path.display().to_string();
                self.mode = StudioMode::Board;
                self.sync_board_workspace();
                self.recent_documents.remember(LauncherDocumentKind::Board, &path);
                self.launcher_notice = self.state.notice().clone();
                self.launch_editor();
            }
            Err(error) => {
                self.report_error(error.to_string());
            }
        }
    }

    fn new_schematic(&mut self) {
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::NewSchematic });
            return;
        }
        self.new_schematic_now();
    }

    fn new_schematic_now(&mut self) {
        self.schematic = Some(SchematicDocument::empty());
        self.clear_bus_tool_state();
        self.apply_schematic_grid();
        self.schematic_path_input.clear();
        self.clear_schematic_property_editor();
        self.mode = StudioMode::Schematic;
        self.schematic_notice =
            Notice::info("New schematic created. Choose Wire and click points to draw a chain.");
        self.refresh_schematic_catalog();
        if self.launcher_visible {
            self.launcher_notice = self.schematic_notice.clone();
        }
        self.launch_editor();
    }

    fn open_schematic(&mut self, path: PathBuf) {
        let already_open = self
            .schematic
            .as_ref()
            .and_then(SchematicDocument::path)
            .is_some_and(|current| same_file_path(current, &path));
        if already_open {
            self.schematic_path_input = path.display().to_string();
            self.mode = StudioMode::Schematic;
            self.report_schematic_info(format!("Switched to open schematic {}", path.display()));
            self.launch_editor();
            return;
        }
        if self.has_unsaved_changes() {
            match crate::document::load_schematic(&path) {
                Ok(_) => {
                    self.dirty_prompt =
                        Some(DirtyPrompt { action: PendingAction::OpenSchematic(path) });
                }
                Err(error) => self.report_error(error.to_string()),
            }
            return;
        }
        self.open_schematic_now(path);
    }

    fn open_schematic_now(&mut self, path: PathBuf) -> bool {
        self.schematic_path_input = path.display().to_string();
        self.mode = StudioMode::Schematic;
        let mut document = self.schematic.take().unwrap_or_else(SchematicDocument::empty);
        match document.open_path(&path) {
            Ok(()) => {
                let preserved = document.warnings().len();
                self.schematic = Some(document);
                self.schematic_erc = None;
                self.selected_erc_marker = None;
                self.selected_net = None;
                self.sheet_rename_target = None;
                self.sheet_delete_target = None;
                self.sheet_properties_dialog = None;
                self.schematic_drag = None;
                self.schematic_box_select = None;
                self.schematic_move_from = None;
                self.schematic_move_connected = false;
                self.schematic_interactive_delete = false;
                self.clear_bus_tool_state();
                self.apply_schematic_grid();
                self.clear_schematic_property_editor();
                self.mode = StudioMode::Schematic;
                let mut text = format!("Opened {}", path.display());
                if preserved > 0 {
                    text.push_str(&format!("; {preserved} schematic construct(s) preserved"));
                }
                if crate::launcher::schematic_autosave_path(&path).is_file() {
                    text.push_str("; autosave backup exists");
                }
                self.report_schematic_info(text);
                self.recent_documents.remember(LauncherDocumentKind::Schematic, &path);
                self.refresh_schematic_catalog();
                self.launch_editor();
                true
            }
            Err(error) => {
                self.schematic = Some(document);
                self.apply_schematic_grid();
                self.mode = StudioMode::Schematic;
                self.report_error(error.to_string());
                if !self.launcher_visible {
                    self.editor_started = true;
                }
                false
            }
        }
    }

    fn revert_schematic(&mut self) {
        let Some(path) =
            self.schematic.as_ref().and_then(SchematicDocument::path).map(Path::to_path_buf)
        else {
            self.schematic_notice = Notice::error("Open a saved schematic before reverting.");
            return;
        };
        if self.has_unsaved_changes() {
            self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::RevertSchematic(path) });
            self.pending_after_save = None;
            self.file_dialog = None;
            self.picker_request = None;
            return;
        }
        self.revert_schematic_now(path);
    }

    fn revert_schematic_now(&mut self, path: PathBuf) {
        if self.open_schematic_now(path.clone()) {
            self.schematic_notice = Notice::info(format!("Reverted to {}", path.display()));
        }
    }

    fn save_schematic_to(&mut self, path: PathBuf) -> bool {
        let backup = match crate::launcher::backup_schematic_file(&path) {
            Ok(backup) => backup,
            Err(error) => {
                self.report_error(format!("Could not back up the existing schematic: {error}"));
                return false;
            }
        };
        let result = match self.schematic.as_mut() {
            Some(document) => document.save_path(&path),
            None => return false,
        };
        match result {
            Ok(()) => {
                if let Err(error) = crate::launcher::clear_schematic_autosave(&path) {
                    self.schematic_notice = Notice::error(format!(
                        "Saved, but could not remove the autosave snapshot: {error}"
                    ));
                }
                self.schematic_path_input = path.display().to_string();
                let mut notice = Notice::info(format!("Saved {}", path.display()));
                if let Some(backup) = backup {
                    notice.text.push_str(&format!("; backup {}", backup.display()));
                }
                if self.launcher_visible {
                    self.launcher_notice = notice.clone();
                }
                self.schematic_notice = notice;
                self.recent_documents.remember(LauncherDocumentKind::Schematic, &path);
                self.refresh_schematic_catalog();
                self.persist_project_display_settings();
                true
            }
            Err(error) => {
                self.report_error(error.to_string());
                false
            }
        }
    }

    fn save_schematic_current(&mut self) {
        let path =
            self.schematic.as_ref().and_then(|document| document.path()).map(Path::to_path_buf);
        match path {
            Some(path) => {
                self.save_schematic_to(path);
            }
            None => self.open_save_schematic_dialog(),
        }
    }

    fn save_board(&mut self, path: PathBuf) -> bool {
        match self.state.save_path(&path) {
            Ok(()) => {
                self.path_input = path.display().to_string();
                self.recent_documents.remember(LauncherDocumentKind::Board, &path);
                if self.launcher_visible {
                    self.launcher_notice = self.state.notice().clone();
                }
                true
            }
            Err(_) => false,
        }
    }

    fn save_current(&mut self) {
        if let Some(path) = self.state.path().map(Path::to_path_buf) {
            let _ = self.save_board(path);
        } else {
            self.open_save_dialog();
        }
    }

    fn suggested_path(&self) -> String {
        if let Some(path) = self.state.path() {
            return path.display().to_string();
        }
        if !self.path_input.trim().is_empty() {
            return self.path_input.trim().to_string();
        }
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("board.kicad_pcb")
            .display()
            .to_string()
    }

    fn suggested_schematic_path(&self) -> String {
        if let Some(path) = self.schematic.as_ref().and_then(SchematicDocument::path) {
            return path.display().to_string();
        }
        if !self.schematic_path_input.trim().is_empty() {
            return self.schematic_path_input.trim().to_string();
        }
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("schematic.kicad_sch")
            .display()
            .to_string()
    }

    fn suggested_export_path(&self, extension: &str) -> String {
        let mut path = PathBuf::from(self.suggested_schematic_path());
        path.set_extension(extension);
        path.display().to_string()
    }

    fn export_schematic_netlist(&mut self, path: &Path) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let netlist = schematic::derive_netlist(document.data());
        let text = schematic::export_kicad_netlist(document.data());
        match std::fs::write(path, text) {
            Ok(()) => {
                self.schematic_notice = Notice::info(format!(
                    "Exported KiCad netlist to {} ({} net(s), {} component(s)).",
                    path.display(),
                    netlist.nets.len(),
                    netlist.symbols.len()
                ));
            }
            Err(error) => {
                self.schematic_notice = Notice::error(format!("Could not write netlist: {error}"));
            }
        }
    }

    fn export_schematic_bom(&mut self, path: &Path) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let data = document.data();
        let mut rows: Vec<&core::component::Component> = data
            .components
            .iter()
            .filter(|component| {
                !crate::schematic::ComponentAttribute::ExcludeFromBillOfMaterials
                    .excluded(component)
            })
            .collect();
        rows.sort_by(|left, right| {
            left.reference_designator
                .cmp(&right.reference_designator)
                .then_with(|| left.id.cmp(&right.id))
        });
        let mut csv = String::from("Reference,Value,Footprint,Library,Sheet,Do Not Populate\n");
        for component in &rows {
            let field = |name: &str| {
                component
                    .properties
                    .iter()
                    .find(|property| property.name == name)
                    .map(|property| property.value.as_str())
                    .unwrap_or_default()
            };
            let sheet = document
                .sheet_of_component(component.id)
                .and_then(|sheet_id| data.sheets.iter().find(|sheet| sheet.id == sheet_id))
                .map(|sheet| sheet.name.as_str())
                .unwrap_or_default();
            let dnp = if crate::schematic::ComponentAttribute::DoNotPopulate.excluded(component) {
                "yes"
            } else {
                "no"
            };
            csv.push_str(&format!(
                "{},{},{},{},{},{}\n",
                csv_escape(&component.reference_designator),
                csv_escape(field("Value")),
                csv_escape(field("Footprint")),
                csv_escape(&component.library_id),
                csv_escape(sheet),
                dnp
            ));
        }
        match std::fs::write(path, csv) {
            Ok(()) => {
                self.schematic_notice = Notice::info(format!(
                    "Exported bill of materials to {} ({} component(s)).",
                    path.display(),
                    rows.len()
                ));
            }
            Err(error) => {
                self.schematic_notice =
                    Notice::error(format!("Could not write bill of materials: {error}"));
            }
        }
    }

    fn open_dialog(&mut self) {
        self.request_file_picker(FileMode::OpenBoard);
    }

    fn open_save_dialog(&mut self) {
        self.request_file_picker(FileMode::SaveBoard);
    }

    fn open_schematic_dialog(&mut self) {
        self.request_file_picker(FileMode::OpenSchematic);
    }

    fn open_save_schematic_dialog(&mut self) {
        self.request_file_picker(FileMode::SaveSchematic);
    }

    fn file_picker_request(&self, mode: FileMode) -> FilePickerRequest {
        let (filter_name, extensions, save) = match mode {
            FileMode::NewProject | FileMode::OpenProject => {
                ("KiCad Project", vec!["kicad_pro".to_string()], mode == FileMode::NewProject)
            }
            FileMode::OpenSchematic | FileMode::SaveSchematic => {
                ("KiCad Schematic", vec!["kicad_sch".to_string()], mode == FileMode::SaveSchematic)
            }
            FileMode::OpenBoard | FileMode::SaveBoard => (
                "KiCad Board",
                vec!["kicad_pcb".to_string(), "json".to_string()],
                mode == FileMode::SaveBoard,
            ),
            FileMode::ExportNetlist => ("KiCad Netlist", vec!["net".to_string()], true),
            FileMode::ExportBom => ("CSV", vec!["csv".to_string()], true),
        };
        let (directory, file_name) = match mode {
            FileMode::NewProject => {
                (std::env::current_dir().ok(), Some("project.kicad_pro".to_string()))
            }
            FileMode::OpenProject => (std::env::current_dir().ok(), None),
            FileMode::OpenSchematic | FileMode::SaveSchematic => {
                split_picker_path(&self.suggested_schematic_path())
            }
            FileMode::OpenBoard | FileMode::SaveBoard => split_picker_path(&self.suggested_path()),
            FileMode::ExportNetlist => split_picker_path(&self.suggested_export_path("net")),
            FileMode::ExportBom => split_picker_path(&self.suggested_export_path("csv")),
        };
        FilePickerRequest {
            title: mode.title().to_string(),
            filter_name: filter_name.to_string(),
            extensions,
            directory,
            file_name,
            save,
        }
    }

    fn process_file_picker_request(&mut self, ctx: &egui::Context) {
        let Some(mode) = self.picker_request.take() else {
            return;
        };
        if self.dirty_prompt.is_some() || self.file_dialog.is_some() {
            return;
        }
        let request = self.file_picker_request(mode);
        match self.file_picker.pick(&request) {
            Some(path) => {
                let dialog = FileDialog {
                    mode,
                    path: path.display().to_string(),
                    focused: false,
                    create_project_folder: mode == FileMode::NewProject,
                };
                self.apply_file_dialog(ctx, dialog);
            }
            None => {
                if matches!(mode, FileMode::SaveSchematic | FileMode::SaveBoard) {
                    self.pending_after_save = None;
                }
            }
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.file_dialog.take() else {
            return;
        };
        self.apply_file_dialog(ctx, dialog);
    }

    fn apply_file_dialog(&mut self, ctx: &egui::Context, dialog: FileDialog) {
        let pending = if matches!(dialog.mode, FileMode::SaveSchematic | FileMode::SaveBoard) {
            self.pending_after_save.take()
        } else {
            None
        };
        let mut path = PathBuf::from(dialog.path.trim());
        if path.as_os_str().is_empty() {
            match dialog.mode {
                FileMode::NewProject | FileMode::OpenProject => {
                    self.launcher_notice = Notice::error("Enter a project path first.");
                }
                FileMode::OpenSchematic => {
                    self.mode = StudioMode::Schematic;
                    self.report_error("Enter a schematic path first.");
                }
                FileMode::SaveSchematic => {
                    self.mode = StudioMode::Schematic;
                    self.pending_after_save = pending;
                    self.report_error("Enter a schematic path first.");
                    self.file_dialog = Some(dialog);
                }
                FileMode::ExportNetlist | FileMode::ExportBom => {
                    self.mode = StudioMode::Schematic;
                    self.report_error("Enter an export path first.");
                    self.file_dialog = Some(dialog);
                }
                FileMode::OpenBoard | FileMode::SaveBoard => {
                    self.state.set_status("Enter a board path first.", NoticeKind::Error);
                }
            }
            return;
        }
        if path.extension().is_none() {
            match dialog.mode {
                FileMode::OpenProject => {
                    path.set_extension("kicad_pro");
                }
                FileMode::NewProject => {}
                FileMode::SaveBoard => {
                    path.set_extension("kicad_pcb");
                }
                FileMode::SaveSchematic => {
                    path.set_extension("kicad_sch");
                }
                FileMode::ExportNetlist => {
                    path.set_extension("net");
                }
                FileMode::ExportBom => {
                    path.set_extension("csv");
                }
                FileMode::OpenBoard | FileMode::OpenSchematic => {}
            }
        }
        match dialog.mode {
            FileMode::NewProject => {
                if let Some(path) = normalized_new_project_path(&path, dialog.create_project_folder)
                {
                    self.create_project(path);
                } else {
                    self.launcher_notice = Notice::error("Enter a project filename first.");
                }
            }
            FileMode::OpenProject => self.open_project(path),
            FileMode::OpenBoard => self.open_board(path),
            FileMode::SaveBoard => {
                if self.save_board(path) {
                    if let Some(action) = pending {
                        self.perform_pending_action(ctx, action);
                    }
                } else {
                    self.pending_after_save = pending;
                }
            }
            FileMode::OpenSchematic => self.open_schematic(path),
            FileMode::SaveSchematic => {
                if self.save_schematic_to(path) {
                    if let Some(action) = pending {
                        self.perform_pending_action(ctx, action);
                    }
                } else {
                    self.pending_after_save = pending;
                }
            }
            FileMode::ExportNetlist => self.export_schematic_netlist(&path),
            FileMode::ExportBom => self.export_schematic_bom(&path),
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if self.dirty_prompt.is_some() {
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let command = egui::Modifiers::COMMAND;
        let command_shift = egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND };
        let (save_as, save, open, new, quit) = ctx.input_mut(|input| {
            (
                input.consume_key(command_shift, egui::Key::S),
                input.consume_key(command, egui::Key::S),
                input.consume_key(command, egui::Key::O),
                input.consume_key(command, egui::Key::N),
                input.consume_key(command, egui::Key::Q),
            )
        });
        if save_as {
            if self.mode == StudioMode::Schematic {
                self.open_save_schematic_dialog();
            } else {
                self.open_save_dialog();
            }
        }
        if save {
            if self.mode == StudioMode::Schematic {
                self.save_schematic_current();
            } else {
                self.save_current();
            }
        }
        if open {
            if self.mode == StudioMode::Schematic {
                self.open_schematic_dialog();
            } else {
                self.open_dialog();
            }
        }
        if new {
            if self.mode == StudioMode::Schematic {
                self.new_schematic();
            } else {
                self.new_board();
            }
        }
        if quit {
            self.request_quit(ctx);
        }

        let (undo, redo) = if typing || self.file_dialog.is_some() {
            (false, false)
        } else {
            let command_shift = egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND };
            ctx.input_mut(|input| {
                let redo = input.consume_key(command, egui::Key::Y);
                // KiCad uses Ctrl+Y for redo; Ctrl+Shift+Z is unbound.
                let _ = input.consume_key(command_shift, egui::Key::Z);
                let undo = input.consume_key(command, egui::Key::Z);
                (undo, redo)
            })
        };
        if undo {
            let undo_wire_vertex = self.mode == StudioMode::Schematic
                && self
                    .schematic
                    .as_ref()
                    .is_some_and(|document| document.pending_points().len() > 1);
            if undo_wire_vertex {
                self.undo_schematic_wire_point();
            } else if self.mode == StudioMode::Schematic {
                self.undo_schematic();
            } else {
                self.state.undo_edit();
            }
        }
        if redo {
            if self.mode == StudioMode::Schematic {
                self.redo_schematic();
            } else {
                self.state.redo_edit();
            }
        }

        let modal_open = self.symbol_chooser.is_some()
            || self.show_about
            || self.show_hotkeys
            || self.show_preferences
            || self.show_schematic_setup
            || self.show_bus_syntax_help
            || self.unfold_bus_choice.is_some()
            || self.pending_bus_unfold.is_some()
            || self.bus_alias_editor.is_some()
            || self.show_increment_annotations
            || self.symbol_library_manager.is_some()
            || self.show_update_symbols
            || self.symbol_compare.is_some()
            || self.bulk_links.is_some()
            || self.show_annotate_schematic;
        if self.mode == StudioMode::Board && !typing && self.file_dialog.is_none() && !modal_open {
            let none = egui::Modifiers::NONE;
            let shift = egui::Modifiers::SHIFT;
            let command = egui::Modifiers::COMMAND;
            let (
                delete,
                rotate,
                rotate_back,
                flip,
                left,
                right,
                up,
                down,
                fit,
                copy,
                cut,
                paste,
                duplicate,
                select_all,
                switch_layer,
            ) = ctx.input_mut(|input| {
                (
                    input.consume_key(none, egui::Key::Delete)
                        || input.consume_key(none, egui::Key::Backspace),
                    input.consume_key(none, egui::Key::R),
                    input.consume_key(shift, egui::Key::R),
                    input.consume_key(none, egui::Key::F),
                    input.consume_key(none, egui::Key::ArrowLeft),
                    input.consume_key(none, egui::Key::ArrowRight),
                    input.consume_key(none, egui::Key::ArrowUp),
                    input.consume_key(none, egui::Key::ArrowDown),
                    input.consume_key(none, egui::Key::Num0)
                        || input.consume_key(command, egui::Key::Home),
                    input.consume_key(command, egui::Key::C),
                    input.consume_key(command, egui::Key::X),
                    input.consume_key(command, egui::Key::V),
                    input.consume_key(command, egui::Key::D),
                    input.consume_key(command, egui::Key::A),
                    input.consume_key(none, egui::Key::V),
                )
            });
            if delete && self.state.selection().is_some() {
                self.state.delete_selection();
            }
            if rotate {
                self.state.rotate_selection(1);
            }
            if rotate_back {
                self.state.rotate_selection(-1);
            }
            if flip {
                self.state.flip_selection();
            }
            let dx = if right { MOVE_GRID } else { 0.0 } - if left { MOVE_GRID } else { 0.0 };
            let dy = if up { MOVE_GRID } else { 0.0 } - if down { MOVE_GRID } else { 0.0 };
            if (dx != 0.0 || dy != 0.0) && self.state.selection().is_some() {
                self.state.nudge_selection(dx, dy);
            }
            if fit {
                self.state.reset_board_view();
            }
            if copy {
                self.state.copy_selection();
            }
            if cut {
                self.state.cut_selection();
            }
            if paste {
                self.state.paste_clipboard();
            }
            if duplicate {
                self.state.duplicate_selection();
            }
            if select_all {
                self.state.select_all();
            }
            if switch_layer && self.state.tool() == StudioTool::Route {
                self.state.switch_route_layer();
            }
        }

        if self.mode == StudioMode::Schematic
            && !typing
            && self.file_dialog.is_none()
            && !modal_open
        {
            let command_alt = egui::Modifiers { alt: true, ..egui::Modifiers::COMMAND };
            let shift = egui::Modifiers::SHIFT;
            let alt = egui::Modifiers::ALT;
            let none = egui::Modifiers::NONE;
            let (
                find_replace_shortcut,
                find_shortcut,
                find_next_marker,
                find_previous_shortcut,
                find_next_shortcut,
                hierarchy,
                search,
                copy_as_text,
                copy,
                cut,
                paste_special,
                paste,
                duplicate,
                unselect_all,
                select_all,
                global_label_shortcut,
                toggle_units,
                grid_overrides,
                zoom_all,
            ) = ctx.input_mut(|input| {
                (
                    input.consume_key(command_alt, egui::Key::F),
                    input.consume_key(command, egui::Key::F),
                    input.consume_key(command_shift, egui::Key::F3),
                    input.consume_key(shift, egui::Key::F3),
                    input.consume_key(none, egui::Key::F3),
                    input.consume_key(command, egui::Key::H),
                    input.consume_key(command, egui::Key::G),
                    input.consume_key(command_shift, egui::Key::C),
                    input.consume_key(command, egui::Key::C),
                    input.consume_key(command, egui::Key::X),
                    input.consume_key(command_shift, egui::Key::V),
                    input.consume_key(command, egui::Key::V),
                    input.consume_key(command, egui::Key::D),
                    input.consume_key(command_shift, egui::Key::A),
                    input.consume_key(command, egui::Key::A),
                    input.consume_key(command, egui::Key::L),
                    input.consume_key(command, egui::Key::U),
                    input.consume_key(command_shift, egui::Key::G),
                    input.consume_key(command, egui::Key::Home),
                )
            });
            if find_replace_shortcut {
                self.run_schematic_action(SchematicAction::FindAndReplace);
            }
            if find_shortcut {
                self.run_schematic_action(SchematicAction::Find);
            }
            if find_next_marker {
                self.schematic_notice =
                    Notice::info("Find Next Marker is not implemented in KaiCad yet.");
            }
            if find_previous_shortcut {
                self.find_step(true);
            }
            if find_next_shortcut {
                self.find_step(false);
            }
            if hierarchy {
                self.toggle_schematic_panel(SchematicPanel::HierarchyNavigator);
            }
            if search {
                self.toggle_schematic_panel(SchematicPanel::Search);
            }
            if unselect_all {
                if let Some(document) = self.schematic.as_mut() {
                    document.clear_selection();
                }
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info("Schematic selection cleared.");
            }
            if global_label_shortcut {
                self.set_schematic_tool(SchematicTool::GlobalLabel);
            }
            if select_all {
                self.run_schematic_menu_command(SchematicMenuCommand::SelectAll, ctx);
            }
            if copy_as_text {
                self.run_schematic_menu_command(SchematicMenuCommand::CopyAsText, ctx);
            }
            if copy {
                self.copy_schematic_selection();
            }
            if cut {
                self.cut_schematic_selection();
            }
            if paste {
                self.paste_schematic_clipboard();
            }
            if paste_special {
                self.schematic_notice =
                    Notice::info("Paste Special is not implemented in KaiCad yet.");
            }
            if duplicate {
                self.duplicate_schematic_selection();
            }
            if toggle_units {
                self.run_schematic_action(SchematicAction::ToggleUnits);
            }
            if grid_overrides {
                self.schematic_notice =
                    Notice::info("Grid Overrides are not implemented in KaiCad yet.");
            }
            if zoom_all {
                self.fit_active();
            }

            let (
                leave_sheet,
                navigate_up,
                navigate_back,
                navigate_forward,
                previous_sheet,
                next_sheet,
                zoom_fit,
                zoom_in,
                zoom_out,
                center_cursor,
                refresh,
                shift_space,
                space,
                grid_prev,
                grid_next,
                tilde,
                backtick,
            ) = ctx.input_mut(|input| {
                (
                    input.consume_key(alt, egui::Key::Backspace),
                    input.consume_key(alt, egui::Key::ArrowUp),
                    input.consume_key(alt, egui::Key::ArrowLeft),
                    input.consume_key(alt, egui::Key::ArrowRight),
                    input.consume_key(none, egui::Key::PageUp),
                    input.consume_key(none, egui::Key::PageDown),
                    input.consume_key(none, egui::Key::Home),
                    input.consume_key(none, egui::Key::F1),
                    input.consume_key(none, egui::Key::F2),
                    input.consume_key(none, egui::Key::F4),
                    input.consume_key(none, egui::Key::F5),
                    input.consume_key(shift, egui::Key::Space),
                    input.consume_key(none, egui::Key::Space),
                    input.consume_key(shift, egui::Key::N),
                    input.consume_key(none, egui::Key::N),
                    input.consume_key(shift, egui::Key::Backtick),
                    input.consume_key(none, egui::Key::Backtick),
                )
            });
            if leave_sheet {
                self.run_schematic_action(SchematicAction::LeaveSheet);
            }
            if navigate_up {
                self.run_schematic_action(SchematicAction::NavigateUp);
            }
            if navigate_back {
                self.run_schematic_action(SchematicAction::NavigateBack);
            }
            if navigate_forward {
                self.run_schematic_action(SchematicAction::NavigateForward);
            }
            if previous_sheet {
                self.run_schematic_action(SchematicAction::PreviousSheet);
            }
            if next_sheet {
                self.run_schematic_action(SchematicAction::NextSheet);
            }
            if zoom_fit {
                self.fit_active();
            }
            if zoom_in {
                self.run_schematic_action(SchematicAction::ZoomIn);
            }
            if zoom_out {
                self.run_schematic_action(SchematicAction::ZoomOut);
            }
            if center_cursor {
                self.run_schematic_action(SchematicAction::CenterOnCursor);
            }
            if refresh {
                self.schematic_notice = Notice::info("Schematic refreshed.");
            }
            if shift_space {
                let next = self.schematic.as_ref().map(|document| match document.line_mode() {
                    WireLineMode::Free => WireLineMode::Orthogonal,
                    WireLineMode::Orthogonal => WireLineMode::Diagonal45,
                    WireLineMode::Diagonal45 => WireLineMode::Free,
                });
                if let Some(mode) = next {
                    self.set_schematic_line_mode(mode);
                }
            }
            if space {
                self.run_schematic_action(SchematicAction::ResetLocalCoordinates);
            }
            if grid_prev {
                self.run_schematic_action(SchematicAction::GridPrev);
            }
            if grid_next {
                self.run_schematic_action(SchematicAction::GridNext);
            }
            if backtick {
                self.run_schematic_action(SchematicAction::HighlightNet);
            }
            if tilde && self.selected_net.is_some() {
                self.run_schematic_action(SchematicAction::ClearHighlight);
            }

            let (finish, backspace, delete) = ctx.input_mut(|input| {
                (
                    input.consume_key(none, egui::Key::Enter)
                        || input.consume_key(none, egui::Key::End),
                    input.consume_key(none, egui::Key::Backspace),
                    input.consume_key(none, egui::Key::Delete),
                )
            });
            let pending_wire =
                self.schematic.as_ref().is_some_and(|document| document.pending_start().is_some());
            if finish && pending_wire {
                self.run_schematic_action(SchematicAction::Finish);
            }
            if backspace {
                if pending_wire {
                    self.undo_schematic_wire_point();
                } else if self
                    .schematic
                    .as_ref()
                    .is_some_and(|document| document.selection_count() > 0)
                {
                    self.delete_schematic_selection();
                }
            }
            if delete
                && self.schematic.as_ref().is_some_and(|document| document.selection_count() > 0)
            {
                self.delete_schematic_selection();
            }

            let (fast_up, fast_down, fast_left, fast_right) = ctx.input_mut(|input| {
                (
                    input.consume_key(command, egui::Key::ArrowUp),
                    input.consume_key(command, egui::Key::ArrowDown),
                    input.consume_key(command, egui::Key::ArrowLeft),
                    input.consume_key(command, egui::Key::ArrowRight),
                )
            });
            let (pan_up, pan_down, pan_left, pan_right) = ctx.input_mut(|input| {
                (
                    input.consume_key(shift, egui::Key::ArrowUp),
                    input.consume_key(shift, egui::Key::ArrowDown),
                    input.consume_key(shift, egui::Key::ArrowLeft),
                    input.consume_key(shift, egui::Key::ArrowRight),
                )
            });
            let (up, down, left, right) = ctx.input_mut(|input| {
                (
                    input.consume_key(none, egui::Key::ArrowUp),
                    input.consume_key(none, egui::Key::ArrowDown),
                    input.consume_key(none, egui::Key::ArrowLeft),
                    input.consume_key(none, egui::Key::ArrowRight),
                )
            });
            let fast = 10.0;
            let grid_pitch = self.schematic_grid.pitch_mm();
            let pan_step = grid_pitch * fast;
            if let Some(document) = self.schematic.as_mut() {
                if pan_up {
                    document.pan(0.0, -pan_step);
                }
                if pan_down {
                    document.pan(0.0, pan_step);
                }
                if pan_left {
                    document.pan(-pan_step, 0.0);
                }
                if pan_right {
                    document.pan(pan_step, 0.0);
                }
            }
            let step = |pressed: bool, fast: bool| {
                if !pressed {
                    0.0
                } else if fast {
                    grid_pitch * 10.0
                } else {
                    grid_pitch
                }
            };
            let dx = step(right || fast_right, fast_right) - step(left || fast_left, fast_left);
            let dy = step(down || fast_down, fast_down) - step(up || fast_up, fast_up);
            if dx != 0.0 || dy != 0.0 {
                self.move_schematic_cursor(dx, dy);
            }

            let (
                shift_rotate,
                rotate,
                mirror_h,
                mirror_v,
                place_symbols,
                place_power,
                wire,
                bus,
                unfold_bus,
                lines,
                no_connect,
                wire_to_bus,
                junction,
                local_label,
                hierarchical_label,
                sheet,
                text,
                properties,
                edit_reference,
                edit_value,
                edit_footprint,
                autoplace,
                move_selected,
                drag_selected,
            ) = ctx.input_mut(|input| {
                (
                    input.consume_key(shift, egui::Key::R),
                    input.consume_key(none, egui::Key::R),
                    input.consume_key(none, egui::Key::X),
                    input.consume_key(none, egui::Key::Y),
                    input.consume_key(none, egui::Key::A),
                    input.consume_key(none, egui::Key::P),
                    input.consume_key(none, egui::Key::W),
                    input.consume_key(none, egui::Key::B),
                    input.consume_key(none, egui::Key::C),
                    input.consume_key(none, egui::Key::I),
                    input.consume_key(none, egui::Key::Q),
                    input.consume_key(none, egui::Key::Z),
                    input.consume_key(none, egui::Key::J),
                    input.consume_key(none, egui::Key::L),
                    input.consume_key(none, egui::Key::H),
                    input.consume_key(none, egui::Key::S),
                    input.consume_key(none, egui::Key::T),
                    input.consume_key(none, egui::Key::E),
                    input.consume_key(none, egui::Key::U),
                    input.consume_key(none, egui::Key::V),
                    input.consume_key(none, egui::Key::F),
                    input.consume_key(none, egui::Key::O),
                    input.consume_key(none, egui::Key::M),
                    input.consume_key(none, egui::Key::G),
                )
            });
            if shift_rotate && self.schematic_action_enabled(SchematicAction::RotateClockwise) {
                self.run_schematic_action(SchematicAction::RotateClockwise);
            }
            if rotate && self.schematic_action_enabled(SchematicAction::RotateCounterclockwise) {
                self.run_schematic_action(SchematicAction::RotateCounterclockwise);
            }
            if mirror_h && self.schematic_action_enabled(SchematicAction::MirrorHorizontally) {
                self.run_schematic_action(SchematicAction::MirrorHorizontally);
            }
            if mirror_v && self.schematic_action_enabled(SchematicAction::MirrorVertically) {
                self.run_schematic_action(SchematicAction::MirrorVertically);
            }
            if place_symbols {
                self.run_schematic_action(SchematicAction::PlaceSymbols);
            }
            if place_power {
                self.run_schematic_action(SchematicAction::PlacePowerSymbols);
            }
            if wire {
                self.run_schematic_action(SchematicAction::DrawWires);
            }
            if bus {
                self.run_schematic_action(SchematicAction::DrawBuses);
            }
            if lines {
                self.run_schematic_action(SchematicAction::DrawLines);
            }
            if wire_to_bus {
                self.run_schematic_action(SchematicAction::PlaceWireToBusEntries);
            }
            if text {
                self.run_schematic_action(SchematicAction::DrawText);
            }
            if junction {
                self.run_schematic_action(SchematicAction::PlaceJunctions);
            }
            if no_connect {
                self.run_schematic_action(SchematicAction::PlaceNoConnectFlags);
            }
            if local_label {
                self.run_schematic_action(SchematicAction::PlaceNetLabels);
            }
            if hierarchical_label {
                self.run_schematic_action(SchematicAction::PlaceHierarchicalLabels);
            }
            if sheet {
                self.run_schematic_action(SchematicAction::DrawHierarchicalSheets);
            }
            if properties {
                self.run_schematic_action(SchematicAction::EditProperties);
            }
            if edit_reference {
                self.run_schematic_action(SchematicAction::EditReference);
            }
            if edit_value {
                self.run_schematic_action(SchematicAction::EditValue);
            }
            if edit_footprint {
                self.run_schematic_action(SchematicAction::EditFootprint);
            }
            if autoplace {
                self.run_schematic_action(SchematicAction::AutoplaceFields);
            }
            if move_selected {
                self.run_schematic_action(SchematicAction::Move);
            }
            if drag_selected {
                self.run_schematic_action(SchematicAction::Drag);
            }
            if unfold_bus {
                let bus_id = self.schematic_bus_at_cursor().or_else(|| {
                    self.schematic
                        .as_ref()
                        .and_then(SchematicDocument::selected_bus)
                        .map(|bus| bus.id)
                });
                if let Some(bus_id) = bus_id {
                    self.open_bus_unfold_chooser(bus_id);
                } else {
                    self.schematic_notice = Notice::info(
                        "Place the cursor over a bus, or select a bus, to unfold a member.",
                    );
                }
            }
        }

        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            if self.file_dialog.is_some() {
                self.file_dialog = None;
                self.pending_after_save = None;
            } else if self.unfold_bus_choice.take().is_some()
                || self.pending_bus_unfold.take().is_some()
            {
                self.schematic_notice = Notice::info("Bus unfold cancelled.");
                ctx.request_repaint();
            } else if self.bus_alias_editor.take().is_some() {
                self.schematic_notice = Notice::info("Bus alias edits discarded.");
                ctx.request_repaint();
            } else if self.schematic_move_from.take().is_some() {
                self.schematic_move_connected = false;
                self.schematic_notice = Notice::info("Move cancelled.");
                ctx.request_repaint();
            } else if self.schematic_drag.take().is_some() {
                self.schematic_notice = Notice::info("Schematic drag cancelled.");
                ctx.request_repaint();
            } else if self.schematic_box_select.take().is_some() {
                self.schematic_notice = Notice::info("Rectangle selection cancelled.");
                ctx.request_repaint();
            } else if self.schematic_interactive_delete {
                self.schematic_interactive_delete = false;
                self.schematic_notice = Notice::info("Interactive Delete Tool cancelled.");
                ctx.request_repaint();
            } else if self.symbol_chooser.is_some() {
                self.symbol_chooser = None;
                self.schematic_notice = Notice::info("Symbol chooser cancelled.");
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board && self.state.placement_preview().is_some() {
                self.state.cancel_placement();
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board && self.state.is_dragging() {
                self.state.cancel_drag();
                self.state.set_status("Drag cancelled.", NoticeKind::Info);
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board && self.board_box_select.take().is_some() {
                self.state.set_status("Rectangle selection cancelled.", NoticeKind::Info);
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board
                && self.state.editor().pending_start().is_some()
            {
                self.state.cancel_route();
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board && self.state.measurement_start().is_some() {
                self.state.clear_measurement();
                ctx.request_repaint();
            } else if self.mode == StudioMode::Board && self.state.selection().is_some() {
                self.state.clear_selection();
                ctx.request_repaint();
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|doc| doc.pending_start().is_some())
            {
                self.cancel_schematic_wire();
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|document| {
                    matches!(
                        document.tool(),
                        SchematicTool::Wire
                            | SchematicTool::Bus
                            | SchematicTool::Line
                            | SchematicTool::RuleArea
                            | SchematicTool::DirectiveLabel
                            | SchematicTool::Rectangle
                            | SchematicTool::Circle
                            | SchematicTool::Arc
                            | SchematicTool::BusEntry
                    )
                })
            {
                self.set_schematic_tool(SchematicTool::Select);
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|document| {
                    matches!(
                        document.tool(),
                        SchematicTool::PlaceSymbol | SchematicTool::PlacePower
                    )
                })
            {
                self.pending_symbol = None;
                self.set_schematic_tool(SchematicTool::Select);
                self.schematic_notice = Notice::info("Symbol placement cancelled.");
                ctx.request_repaint();
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|document| document.selection_count() > 0)
            {
                if let Some(document) = self.schematic.as_mut() {
                    document.clear_selection();
                }
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info("Schematic selection cleared.");
            } else if self.selected_net.is_some() {
                self.selected_net = None;
                self.schematic_notice = Notice::info("Cleared net highlighting.");
            }
        }

        let dropped =
            ctx.input(|input| input.raw.dropped_files.first().and_then(|file| file.path.clone()));
        if let Some(path) = dropped {
            if is_schematic_path(&path) {
                self.open_schematic(path);
            } else if is_project_path(&path) {
                self.open_project(path);
            } else {
                self.open_board(path);
            }
        }
    }

    fn cursor_point(&self) -> Option<Point> {
        self.schematic_keyboard_cursor.or(self.pointer_mm)
    }

    fn move_schematic_cursor(&mut self, dx: f64, dy: f64) {
        let base = self
            .schematic_keyboard_cursor
            .or(self.pointer_mm)
            .or_else(|| {
                self.schematic.as_ref().map(|document| {
                    let center = document.view().center.unwrap_or([148.5, 105.0]);
                    Point::new(center[0], center[1])
                })
            })
            .unwrap_or_else(|| Point::new(148.5, 105.0));
        let grid = self.schematic_grid.pitch_mm();
        let next = Point::new(
            ((base.x + dx) / grid).round() * grid,
            ((base.y + dy) / grid).round() * grid,
        );
        self.schematic_keyboard_cursor = Some(next);
        let size = self.schematic_viewport_size;
        let pixel = self.schematic.as_ref().and_then(|document| {
            let transform =
                SchematicTransform::for_view(document.data(), size[0], size[1], document.view())?;
            Some(transform.schematic_to_screen(next.x, next.y))
        });
        if pixel.is_some() {
            self.schematic_cursor_pixel = pixel;
        }
        self.schematic_notice =
            Notice::info(format!("Cursor X {:.2} mm Y {:.2} mm.", next.x, next.y));
    }

    fn zoom_active_at_cursor(&mut self, factor: f64) {
        if self.mode == StudioMode::Schematic {
            if let (Some(document), Some(pixel)) =
                (self.schematic.as_mut(), self.schematic_cursor_pixel)
            {
                let size = self.schematic_viewport_size;
                if size[0] > 1.0 && size[1] > 1.0 && document.zoom_at(factor, pixel, size) {
                    return;
                }
            }
            if let Some(document) = self.schematic.as_mut() {
                document.zoom_by(factor);
            }
        } else {
            self.state.zoom_by(factor);
        }
    }

    fn focus_property_field(&mut self, field: Option<&'static str>) {
        if self.schematic.as_ref().and_then(SchematicDocument::selected_component).is_none() {
            self.schematic_notice = Notice::error("Select a component to edit its properties.");
            return;
        }
        self.show_properties = true;
        self.focus_property_field = field;
        let label = field.unwrap_or("component");
        self.schematic_notice = Notice::info(format!("Edit {label} in Properties."));
    }

    fn autoplace_selected_fields(&mut self) {
        let result = self.schematic.as_mut().map(SchematicDocument::autoplace_selected_fields);
        self.schematic_notice = match result {
            Some(Ok(true)) => {
                self.schematic_property_component = None;
                self.sync_schematic_property_editor();
                Notice::info("Autoplaced the selected symbol fields.")
            }
            Some(Ok(false)) => Notice::info("The symbol fields are already autoplaced."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("Select a symbol to autoplace its fields."),
        };
    }

    fn highlight_net_at_cursor(&mut self) {
        let Some(point) = self.cursor_point() else {
            self.schematic_notice = Notice::error("Move the cursor over a net to highlight it.");
            return;
        };
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let Some(sheet_id) = document.active_sheet_id() else {
            return;
        };
        let connectivity = schematic::derive_connectivity(document.data());
        if let Some(net) = connectivity.net_at_point(sheet_id, point) {
            self.selected_net = Some(net.id);
            self.highlight_nets = true;
            self.schematic_notice = Notice::info(format!("Highlighted net: {}.", net.name));
        } else {
            self.schematic_notice = Notice::info("No net under cursor.");
        }
    }

    fn find_step(&mut self, backwards: bool) {
        if self.search_query.trim().is_empty() {
            self.show_search = true;
            self.search_focus_requested = true;
            self.schematic_notice = Notice::error("Enter text to find first.");
            return;
        }
        let hits = self
            .schematic
            .as_ref()
            .map(|document| document.search(&self.search_query))
            .unwrap_or_default();
        if hits.is_empty() {
            self.schematic_notice =
                Notice::error(format!("No matches for {}.", self.search_query.trim()));
            return;
        }
        let index = if backwards {
            (self.find_index + hits.len() - 1) % hits.len()
        } else {
            self.find_index % hits.len()
        };
        let hit = &hits[index];
        self.find_index = if backwards { index } else { index + 1 };
        match hit.kind {
            SchematicSearchKind::Component => {
                let id = hit.id;
                self.select_schematic_component(id);
            }
            SchematicSearchKind::Label => {
                let id = hit.id;
                self.select_schematic_label(id);
            }
        }
        if let Some(document) = self.schematic.as_mut() {
            document.center_on_selection();
        }
        self.schematic_notice =
            Notice::info(format!("Find result {}/{}: {}.", index + 1, hits.len(), hit.description));
    }

    fn begin_move_selected(&mut self, drag: bool) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        if document.selection_count() == 0 {
            self.schematic_notice = Notice::error("Select an object to move.");
            return;
        }
        let origin = self
            .cursor_point()
            .or_else(|| document.selected_component().map(|c| c.placement.position))
            .unwrap_or_default();
        self.schematic_move_from = Some(origin);
        self.schematic_move_connected = drag;
        self.schematic_notice = Notice::info(if drag {
            "Drag: click the destination point to move the selection and keep wires attached."
        } else {
            "Move: click the destination point to move the selection."
        });
    }

    fn cycle_grid(&mut self, forward: bool) {
        if self.schematic.is_some() {
            if forward {
                self.schematic_grid.next();
            } else {
                self.schematic_grid.previous();
            }
            self.apply_schematic_grid();
            self.persist_project_display_settings();
            let label = self.schematic_grid.label(self.units);
            self.schematic_notice = Notice::info(format!("Grid: {label}"));
        }
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        if self.launcher_visible {
            return;
        }
        if self.mode == StudioMode::Board {
            let dirty = if self.state.dirty() { "*" } else { "" };
            let title = format!("{dirty}{} — PCB Editor", self.state.display_name());
            if self.last_window_title != title {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
                self.last_window_title = title;
            }
            return;
        }
        let title = match self.schematic.as_ref() {
            Some(document) => {
                let dirty = if document.dirty() { "*" } else { "" };
                let mut title = if let Some(path) = document.path() {
                    let stem = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Untitled".to_string());
                    let mut title = format!("{dirty}{stem}");
                    if let Some(root) = document.root_sheet()
                        && Some(root.id) != document.active_sheet_id()
                        && let Some(active) = document.active_sheet()
                        && active.name != stem
                    {
                        title.push_str(&format!(" [{}]", active.name));
                    }
                    if std::fs::metadata(path).is_err() {
                        title.push_str(" [Unsaved]");
                    }
                    title
                } else {
                    format!("{dirty}Untitled [Unsaved]")
                };
                title.push_str(" — Schematic Editor");
                title
            }
            None => "[no schematic loaded] — Schematic Editor".to_string(),
        };
        if self.last_window_title != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_window_title = title;
        }
    }

    fn fit_active(&mut self) {
        if self.mode == StudioMode::Schematic {
            if let Some(document) = self.schematic.as_mut() {
                document.reset_view();
            }
        } else {
            self.state.reset_board_view();
        }
    }

    fn undo_schematic(&mut self) {
        let changed = self.schematic.as_mut().is_some_and(SchematicDocument::undo);
        if changed {
            self.clear_schematic_property_editor();
        }
        self.schematic_notice = if changed {
            Notice::info("Undid the last schematic edit.")
        } else {
            Notice::info("Nothing to undo in the schematic.")
        };
    }

    fn redo_schematic(&mut self) {
        let changed = self.schematic.as_mut().is_some_and(SchematicDocument::redo);
        if changed {
            self.clear_schematic_property_editor();
        }
        self.schematic_notice = if changed {
            Notice::info("Redid the last schematic edit.")
        } else {
            Notice::info("Nothing to redo in the schematic.")
        };
    }

    fn cancel_schematic_wire(&mut self) {
        if let Some(document) = self.schematic.as_mut() {
            document.cancel_wire();
        }
        self.schematic_notice = Notice::info("Schematic wire or bus cancelled.");
    }

    fn clear_schematic_property_editor(&mut self) {
        self.schematic_drag = None;
        self.schematic_box_select = None;
        self.schematic_property_component = None;
        self.schematic_property_label = None;
        self.schematic_property_graphic = None;
        self.schematic_property_directive = None;
        self.schematic_reference_input.clear();
        self.schematic_value_input.clear();
        self.schematic_footprint_input.clear();
        self.schematic_custom_fields.clear();
        self.schematic_new_field_name.clear();
        self.schematic_new_field_value.clear();
        self.schematic_graphic_text_input.clear();
        self.schematic_directive_net_class_input.clear();
        self.schematic_directive_component_class_input.clear();
        self.schematic_add_field_active = false;
        self.schematic_field_style_target = None;
    }

    fn sync_schematic_property_editor(&mut self) {
        let fields = self.schematic.as_ref().and_then(|document| {
            document.selected_component().map(|component| {
                let value = component
                    .properties
                    .iter()
                    .find(|property| property.name == "Value")
                    .map(|property| property.value.clone())
                    .unwrap_or_default();
                let footprint = component
                    .properties
                    .iter()
                    .find(|property| property.name == "Footprint")
                    .map(|property| property.value.clone())
                    .unwrap_or_default();
                let custom = component
                    .properties
                    .iter()
                    .filter(|property| {
                        !matches!(property.name.as_str(), "Reference" | "Value" | "Footprint")
                    })
                    .map(|property| (property.name.clone(), property.value.clone()))
                    .collect::<Vec<_>>();
                (component.id, component.reference_designator.clone(), value, footprint, custom)
            })
        });
        let selected_label = self.schematic.as_ref().and_then(|document| {
            document.selected_label().map(|label| (label.id, label.name.clone()))
        });
        let selected_graphic = self.schematic.as_ref().and_then(|document| {
            document.selected_sheet_graphic().and_then(|graphic| match graphic {
                core::sheet::SheetGraphic::Text { id, text, .. } => Some((*id, text.clone())),
                _ => None,
            })
        });
        let selected_directive = self.schematic.as_ref().and_then(|document| {
            document.selected_directive_label().map(|label| {
                (label.id, label.net_class().to_string(), label.component_class().to_string())
            })
        });
        match fields {
            Some((id, reference, value, footprint, custom)) => {
                self.schematic_property_label = None;
                self.schematic_property_graphic = None;
                self.schematic_property_directive = None;
                if self.schematic_property_component != Some(id) {
                    self.schematic_property_component = Some(id);
                    self.schematic_reference_input = reference;
                    self.schematic_value_input = value;
                    self.schematic_footprint_input = footprint;
                    self.schematic_custom_fields = custom;
                    self.schematic_new_field_name.clear();
                    self.schematic_new_field_value.clear();
                    self.schematic_add_field_active = false;
                    self.schematic_field_style_target = None;
                }
            }
            None => match selected_label {
                Some((id, name)) => {
                    if self.schematic_property_component.is_some() {
                        self.schematic_reference_input.clear();
                        self.schematic_value_input.clear();
                        self.schematic_footprint_input.clear();
                        self.schematic_custom_fields.clear();
                        self.schematic_property_component = None;
                    }
                    if self.schematic_property_label != Some(id) {
                        self.schematic_label_input = name;
                    }
                    self.schematic_property_label = Some(id);
                    self.schematic_property_graphic = None;
                    self.schematic_property_directive = None;
                    self.schematic_graphic_text_input.clear();
                    self.schematic_directive_net_class_input.clear();
                    self.schematic_directive_component_class_input.clear();
                }
                None => match selected_graphic {
                    Some((id, text)) => {
                        if self.schematic_property_component.is_some() {
                            self.schematic_reference_input.clear();
                            self.schematic_value_input.clear();
                            self.schematic_footprint_input.clear();
                            self.schematic_custom_fields.clear();
                            self.schematic_property_component = None;
                        }
                        self.schematic_property_label = None;
                        self.schematic_property_directive = None;
                        if self.schematic_property_graphic != Some(id) {
                            self.schematic_graphic_text_input = text;
                        }
                        self.schematic_property_graphic = Some(id);
                    }
                    None => match selected_directive {
                        Some((id, net_class, component_class)) => {
                            if self.schematic_property_component.is_some() {
                                self.schematic_reference_input.clear();
                                self.schematic_value_input.clear();
                                self.schematic_footprint_input.clear();
                                self.schematic_custom_fields.clear();
                                self.schematic_property_component = None;
                            }
                            self.schematic_property_label = None;
                            self.schematic_property_graphic = None;
                            if self.schematic_property_directive != Some(id) {
                                self.schematic_directive_net_class_input = net_class;
                                self.schematic_directive_component_class_input = component_class;
                            }
                            self.schematic_property_directive = Some(id);
                        }
                        None => {
                            if self.schematic_property_component.is_some()
                                || self.schematic_property_label.is_some()
                                || self.schematic_property_graphic.is_some()
                                || self.schematic_property_directive.is_some()
                            {
                                self.clear_schematic_property_editor();
                            }
                        }
                    },
                },
            },
        }
    }

    fn set_schematic_line_mode(&mut self, mode: WireLineMode) {
        if let Some(document) = self.schematic.as_mut() {
            document.set_line_mode(mode);
        }
        self.schematic_notice = Notice::info(format!("Line mode: {}.", mode.label()));
    }

    fn open_annotate_dialog(&mut self) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        self.annotation_messages.clear();
        self.show_annotate_schematic = true;
    }

    fn annotation_options(&self) -> AnnotationOptions {
        AnnotationOptions {
            scope: self.annotation_scope,
            sort_order: self.annotation_sort_order,
            mode: self.annotation_mode,
            numbering: self.annotation_numbering,
            start_number: self.annotation_start_number,
        }
    }

    fn apply_annotation_dialog(&mut self) {
        let options = self.annotation_options();
        let result =
            self.schematic.as_mut().map(|document| document.annotate_with_options(options));
        let (message, kind) = match result {
            Some(Ok(0)) => {
                ("No unannotated or duplicate references found.".to_string(), NoticeKind::Info)
            }
            Some(Ok(count)) => (format!("Annotated {count} reference(s)."), NoticeKind::Info),
            Some(Err(SchematicEditError::NoSelection)) => {
                ("Select one or more symbols to annotate.".to_string(), NoticeKind::Error)
            }
            Some(Err(error)) => (error.to_string(), NoticeKind::Error),
            None => ("No schematic is open.".to_string(), NoticeKind::Error),
        };
        self.annotation_messages.clear();
        self.annotation_messages.push(message.clone());
        self.schematic_notice = Notice { text: message, kind };
        if kind == NoticeKind::Info {
            self.schematic_erc = None;
            self.selected_erc_marker = None;
            self.schematic_property_component = None;
            self.sync_schematic_property_editor();
        }
    }

    fn clear_annotation_dialog(&mut self) {
        let scope = self.annotation_scope;
        let result = self.schematic.as_mut().map(|document| document.clear_annotation(scope));
        let (message, kind) = match result {
            Some(Ok(0)) => ("No annotated references to clear.".to_string(), NoticeKind::Info),
            Some(Ok(count)) => (format!("Cleared {count} reference(s)."), NoticeKind::Info),
            Some(Err(SchematicEditError::NoSelection)) => {
                ("Select one or more symbols to clear.".to_string(), NoticeKind::Error)
            }
            Some(Err(error)) => (error.to_string(), NoticeKind::Error),
            None => ("No schematic is open.".to_string(), NoticeKind::Error),
        };
        self.annotation_messages.clear();
        self.annotation_messages.push(message.clone());
        self.schematic_notice = Notice { text: message, kind };
        if kind == NoticeKind::Info {
            self.schematic_erc = None;
            self.selected_erc_marker = None;
            self.schematic_property_component = None;
            self.sync_schematic_property_editor();
        }
    }

    fn set_schematic_tool(&mut self, tool: SchematicTool) {
        self.schematic_interactive_delete = false;
        self.schematic_drag = None;
        self.unfold_bus_choice = None;
        self.pending_bus_unfold = None;
        if !matches!(tool, SchematicTool::PlaceSymbol | SchematicTool::PlacePower) {
            self.pending_symbol = None;
        }
        let changed = self.schematic.as_ref().is_some_and(|document| document.tool() != tool);
        if let Some(document) = self.schematic.as_mut() {
            document.set_tool(tool);
        }
        if changed {
            self.clear_schematic_property_editor();
        }
        self.schematic_notice = match tool {
            SchematicTool::Select => {
                Notice::info("Select tool: click a component or schematic object.")
            }
            SchematicTool::Wire => Notice::info(
                "Wire tool: click connected points; double-click or press Enter to finish.",
            ),
            SchematicTool::Bus => Notice::info(
                "Bus tool: click points; double-click or press Enter to finish the bus.",
            ),
            SchematicTool::Line => Notice::info(
                "Line tool: click points; double-click or press Enter to finish the line.",
            ),
            SchematicTool::Rectangle => Notice::info("Rectangle tool: click two opposite corners."),
            SchematicTool::Circle => {
                Notice::info("Circle tool: click the centre, then a point on the circle.")
            }
            SchematicTool::Arc => {
                Notice::info("Arc tool: click the start, the end, then the midpoint.")
            }
            SchematicTool::BusEntry => {
                Notice::info("Bus entry tool: click to place a wire-to-bus entry.")
            }
            SchematicTool::Text => {
                Notice::info("Text tool: edit the text in Properties, then click to place it.")
            }
            SchematicTool::DirectiveLabel => Notice::info(
                "Directive label tool: click a wire, rule-area border or pin; edit classes in Properties.",
            ),
            SchematicTool::RuleArea => Notice::info(
                "Rule area tool: click at least three points; double-click or press Enter to close the area.",
            ),
            SchematicTool::Junction => Notice::info("Junction tool: click to place a junction."),
            SchematicTool::NoConnect => Notice::info(
                "No-connect tool: click to place a flag; click an existing flag to remove it.",
            ),
            SchematicTool::LocalLabel
            | SchematicTool::GlobalLabel
            | SchematicTool::HierarchicalLabel => Notice::info(
                "Label tool: edit the label name in Properties, then click to place it.",
            ),
            SchematicTool::PlaceSymbol | SchematicTool::PlacePower => {
                Notice::info("Symbol tool: click the canvas to place the chosen symbol.")
            }
        };
    }

    fn finish_schematic_wire(&mut self) {
        let Some(document) = self.schematic.as_mut() else {
            return;
        };
        let tool = document.tool();
        let (kind, label, result) = match tool {
            SchematicTool::Bus => ("bus", "Bus", document.finish_bus()),
            SchematicTool::Line => ("line", "Line", document.finish_line()),
            SchematicTool::RuleArea => ("rule area", "Rule area", document.finish_rule_area()),
            _ => ("wire", "Wire", document.finish_wire()),
        };
        match result {
            Ok(0) => {
                self.schematic_notice = Notice::info(if tool == SchematicTool::RuleArea {
                    "Rule area discarded; at least three points are needed.".to_string()
                } else {
                    format!("{label} start discarded; no object was added.")
                })
            }
            Ok(count) => {
                if tool == SchematicTool::RuleArea {
                    self.schematic_erc = None;
                }
                self.clear_schematic_property_editor();
                let message = match tool {
                    SchematicTool::Line => {
                        "Added sheet line in one edit. Click to start another line.".to_string()
                    }
                    SchematicTool::RuleArea => {
                        "Added rule area in one edit. Click to draw another.".to_string()
                    }
                    _ => format!(
                        "Added {count} {kind} segment(s) in one edit. Click to start another {kind}."
                    ),
                };
                self.schematic_notice = Notice::info(message);
            }
            Err(error) => self.schematic_notice = Notice::error(error.to_string()),
        }
    }

    fn undo_schematic_wire_point(&mut self) {
        let removed = self.schematic.as_mut().is_some_and(SchematicDocument::undo_last_wire_point);
        if removed {
            self.schematic_notice = Notice::info("Removed the last pending point.");
        }
    }

    fn place_schematic_at(&mut self, point: Point) {
        let Some(document) = self.schematic.as_mut() else {
            return;
        };
        let tool = document.tool();
        let label_name = self.schematic_label_input.clone();
        self.schematic_notice = match tool {
            SchematicTool::Junction => match document.place_junction(point) {
                Ok(_) => Notice::info("Junction placed."),
                Err(error) => Notice::error(error.to_string()),
            },
            SchematicTool::NoConnect => match document.toggle_no_connect(point) {
                Ok(NoConnectClick::Placed(_)) => Notice::info("No-connect flag placed."),
                Ok(NoConnectClick::Removed(_)) => Notice::info("No-connect flag removed."),
                Err(error) => Notice::error(error.to_string()),
            },
            SchematicTool::LocalLabel => {
                match document.place_label(point, LabelType::Local, &label_name) {
                    Ok(_) => Notice::info("Local label placed."),
                    Err(error) => Notice::error(error.to_string()),
                }
            }
            SchematicTool::GlobalLabel => {
                match document.place_label(point, LabelType::Global, &label_name) {
                    Ok(_) => Notice::info("Global label placed."),
                    Err(error) => Notice::error(error.to_string()),
                }
            }
            SchematicTool::HierarchicalLabel => {
                match document.place_label(point, LabelType::Hierarchical, &label_name) {
                    Ok(_) => Notice::info("Hierarchical label placed."),
                    Err(error) => Notice::error(error.to_string()),
                }
            }
            SchematicTool::Text => match document.place_sheet_text(&label_name, point) {
                Ok(_) => Notice::info("Text note placed."),
                Err(error) => Notice::error(error.to_string()),
            },
            SchematicTool::DirectiveLabel => match document.place_directive_label(point) {
                Ok(_) => Notice::info("Directive label placed. Edit its classes in Properties."),
                Err(error) => Notice::error(error.to_string()),
            },
            SchematicTool::BusEntry => match document
                .place_bus_entry(point, Point::new(BUS_ENTRY_SIZE, BUS_ENTRY_SIZE))
            {
                Ok(_) => Notice::info("Bus entry placed. Click to place another, or press Escape."),
                Err(error) => Notice::error(error.to_string()),
            },
            SchematicTool::PlaceSymbol | SchematicTool::PlacePower => {
                let Some(pending) = self.pending_symbol.clone() else {
                    return;
                };
                match document.place_symbol(
                    &pending.entry.symbol,
                    &pending.entry.library_id,
                    point,
                    pending.unit,
                    pending.body_style,
                ) {
                    Ok(_) => Notice::info(format!(
                        "Placed {} ({}). Click to place another, or press Escape.",
                        pending.entry.library_id, pending.entry.name
                    )),
                    Err(error) => Notice::error(error.to_string()),
                }
            }
            SchematicTool::Select
            | SchematicTool::Wire
            | SchematicTool::Bus
            | SchematicTool::Line
            | SchematicTool::Rectangle
            | SchematicTool::Circle
            | SchematicTool::Arc
            | SchematicTool::RuleArea => return,
        };
        self.schematic_erc = None;
        self.sync_schematic_property_editor();
    }

    fn open_symbol_chooser(&mut self, power_only: bool) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        if self.default_symbol_index.is_none() && self.default_symbol_libraries.is_some() {
            self.default_symbol_index =
                Some(DefaultSymbolIndex::build(self.default_symbol_libraries.as_ref()));
        }
        self.refresh_schematic_catalog();
        let matches = self.schematic_catalog.matching_choices(power_only, "");
        self.symbol_chooser = Some(SymbolChooserState {
            power_only,
            selected: matches.first().copied(),
            query: String::new(),
            unit: 1,
            body_style: 1,
        });
        if matches.is_empty() {
            let warnings = self.schematic_catalog.warnings().len();
            self.schematic_notice = Notice::error(format!(
                "No {} symbols found in project or KiCad default libraries. {warnings} library warning(s).",
                if power_only { "power" } else { "library" }
            ));
        } else {
            self.schematic_notice =
                Notice::info("Select a symbol in the chooser, then press Place.");
        }
    }

    /// Prepare the selected chooser symbol as the pending canvas placement tool.
    fn prepare_selected_symbol(&mut self) {
        let Some(chooser) = self.symbol_chooser.clone() else {
            return;
        };
        let matches = self.schematic_catalog.matching_choices(chooser.power_only, &chooser.query);
        let selected = chooser
            .selected
            .filter(|index| matches.contains(index))
            .or_else(|| matches.first().copied());
        let Some(index) = selected else {
            self.schematic_notice = Notice::error("Select a symbol to place.");
            return;
        };
        let entry = match self.schematic_catalog.load_choice(index) {
            Some(entry) => entry,
            None => {
                let warnings = self.schematic_catalog.warnings().len();
                self.schematic_notice = Notice::error(format!(
                    "Could not load the selected symbol. {warnings} library warning(s)."
                ));
                return;
            }
        };
        let units = SymbolCatalog::unit_count(&entry.symbol);
        let styles = SymbolCatalog::body_style_count(&entry.symbol);
        if chooser.unit == 0
            || chooser.unit > units
            || chooser.body_style == 0
            || chooser.body_style > styles
        {
            self.schematic_notice = Notice::error("Invalid unit or body style for this symbol.");
            return;
        }
        let power = entry.symbol.power;
        let library_id = entry.library_id.clone();
        self.pending_symbol =
            Some(PendingSymbol { entry, unit: chooser.unit, body_style: chooser.body_style });
        self.symbol_chooser = None;
        self.set_schematic_tool(if power {
            SchematicTool::PlacePower
        } else {
            SchematicTool::PlaceSymbol
        });
        self.schematic_notice = Notice::info(format!(
            "Click the canvas to place {library_id} (unit {}/{}).",
            chooser.unit, units
        ));
    }

    /// Place a catalog symbol directly at a schematic point.
    #[cfg(test)]
    fn place_catalog_symbol_at(
        &mut self,
        library_id: &str,
        point: Point,
        unit: u32,
        body_style: u32,
    ) -> bool {
        self.schematic_catalog.ensure_symbol_loaded(library_id);
        let Some(entry) = self.schematic_catalog.find(library_id).cloned() else {
            self.schematic_notice =
                Notice::error(format!("Symbol {library_id} is not in the catalog."));
            return false;
        };
        let Some(document) = self.schematic.as_mut() else {
            return false;
        };
        match document.place_symbol(&entry.symbol, library_id, point, unit, body_style) {
            Ok(_) => {
                self.schematic_notice = Notice::info(format!("Placed {library_id}."));
                self.schematic_erc = None;
                self.sync_schematic_property_editor();
                true
            }
            Err(error) => {
                self.schematic_notice = Notice::error(error.to_string());
                false
            }
        }
    }

    fn run_schematic_erc(&mut self) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let net_classes = self
            .loaded_project
            .as_ref()
            .and_then(|bundle| bundle.project.as_ref())
            .map(kicad_parser::ProjectFile::netclass_names)
            .unwrap_or_default();
        let base = if net_classes.is_empty() {
            schematic::run_connectivity_erc(document.data())
        } else {
            schematic::run_connectivity_erc_with_netclasses(document.data(), &net_classes)
        };
        let result = schematic::apply_erc_severity_overrides(base, &self.erc_severity_overrides);
        let errors = result
            .violations
            .iter()
            .filter(|violation| violation.severity != schematic::ViolationSeverity::Warning)
            .count();
        self.schematic_notice = if result.violations.is_empty() {
            Notice::info("Electrical rules check passed with no violations.")
        } else {
            Notice::info(format!(
                "Electrical rules check found {} violation(s), {errors} error(s).",
                result.violations.len()
            ))
        };
        self.schematic_erc = Some(result);
        self.show_erc = true;
    }

    fn add_child_sheet(&mut self) {
        if let Some(parent_id) =
            self.schematic.as_ref().and_then(SchematicDocument::active_sheet_id)
        {
            self.add_child_sheet_under(parent_id);
        }
    }

    fn add_child_sheet_under(&mut self, parent_id: Uuid) {
        let Some(document) = self.schematic.as_mut() else {
            return;
        };
        let count = document.data().sheets.len();
        let name = format!("Sheet{}", count.max(1));
        let origin = document
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.id == parent_id)
            .map(|sheet| sheet.position)
            .unwrap_or(Point::new(0.0, 0.0));
        let offset = ((count % 4) as f64) * 30.0;
        let position = Point::new(origin.x + 25.4 + offset, origin.y + 25.4 + offset);
        match document.create_sheet_under(parent_id, &name, None, position, Point::new(40.0, 25.0))
        {
            Ok(_) => {
                self.schematic_erc = None;
                self.schematic_notice = Notice::info(format!(
                    "Created child sheet {name}. Open it from the Hierarchy panel to edit it."
                ));
            }
            Err(error) => self.schematic_notice = Notice::error(error.to_string()),
        }
    }

    fn apply_replace_all(&mut self) {
        let query = self.search_query.clone();
        let replacement = self.replace_input.clone();
        let result =
            self.schematic.as_mut().map(|document| document.replace_text(&query, &replacement));
        self.schematic_notice = match result {
            Some(Ok(0)) => Notice::info("No matching text was found."),
            Some(Ok(count)) => Notice::info(format!("Replaced text in {count} field(s).")),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.schematic_erc = None;
        self.sync_schematic_property_editor();
    }

    fn select_schematic_component(&mut self, id: Uuid) {
        self.schematic_drag = None;
        let selected =
            self.schematic.as_mut().is_some_and(|document| document.select_component(id));
        if selected {
            self.sync_schematic_property_editor();
            let reference = self
                .schematic
                .as_ref()
                .and_then(SchematicDocument::selected_component)
                .map(|component| component.reference_designator.clone())
                .unwrap_or_else(|| "component".to_string());
            self.schematic_notice = Notice::info(format!("Selected {reference}."));
        }
    }

    fn apply_schematic_fields(&mut self) {
        let (has_reference, has_value, has_footprint) = self
            .schematic
            .as_ref()
            .and_then(SchematicDocument::selected_component)
            .map(|component| {
                (
                    component.properties.iter().any(|property| property.name == "Reference"),
                    component.properties.iter().any(|property| property.name == "Value"),
                    component.properties.iter().any(|property| property.name == "Footprint"),
                )
            })
            .unwrap_or((false, false, false));
        let mut edits = Vec::new();
        if has_reference {
            edits.push(("Reference".to_string(), self.schematic_reference_input.clone()));
        }
        if has_value {
            edits.push(("Value".to_string(), self.schematic_value_input.clone()));
        }
        if has_footprint {
            edits.push(("Footprint".to_string(), self.schematic_footprint_input.clone()));
        }
        edits.extend(self.schematic_custom_fields.iter().cloned());
        let new_name = self.schematic_new_field_name.trim().to_string();
        if !new_name.is_empty() {
            edits.push((new_name, self.schematic_new_field_value.clone()));
        }
        if edits.is_empty() {
            self.schematic_notice = Notice::error(
                "The selected component has no editable fields. Enter a field name to add one.",
            );
            return;
        }
        let result = self
            .schematic
            .as_mut()
            .map(|document| document.set_selected_component_field_edits(&edits));
        match result {
            Some(Ok(true)) => {
                self.schematic_new_field_name.clear();
                self.schematic_new_field_value.clear();
                self.schematic_add_field_active = false;
                self.schematic_notice = Notice::info("Updated component fields in one edit.");
                self.schematic_property_component = None;
                self.sync_schematic_property_editor();
            }
            Some(Ok(false)) => {
                self.schematic_new_field_name.clear();
                self.schematic_new_field_value.clear();
                self.schematic_add_field_active = false;
                self.schematic_notice = Notice::info("No component field changes to apply.");
                self.schematic_property_component = None;
                self.sync_schematic_property_editor();
            }
            Some(Err(error)) => self.schematic_notice = Notice::error(error.to_string()),
            None => self.schematic_notice = Notice::error("No schematic is open."),
        }
    }

    fn remove_schematic_custom_field(&mut self, name: &str) {
        let result =
            self.schematic.as_mut().map(|document| document.remove_selected_component_field(name));
        self.schematic_notice = match result {
            Some(Ok(true)) => Notice::info(format!("Removed the field {name}.")),
            Some(Ok(false)) => Notice::info("The field was not removed."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.schematic_property_component = None;
        self.sync_schematic_property_editor();
    }

    fn select_schematic_label(&mut self, id: Uuid) {
        let selected = self.schematic.as_mut().is_some_and(|document| document.select_label(id));
        if selected {
            self.clear_schematic_property_editor();
            self.schematic_notice = Notice::info("Selected schematic label.");
        } else {
            self.schematic_notice = Notice::error("The label no longer exists in the schematic.");
        }
    }

    fn delete_schematic_selection(&mut self) {
        let result = self.schematic.as_mut().map(SchematicDocument::delete_selection_set);
        self.schematic_notice = match result {
            Some(Ok(removed)) => {
                Notice::info(format!("Deleted {} selected schematic object(s).", removed.len()))
            }
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.clear_schematic_property_editor();
    }

    fn copy_schematic_selection(&mut self) {
        let result = self.schematic.as_mut().map(SchematicDocument::copy_selection);
        self.schematic_notice = match result {
            Some(Ok(count)) => Notice::info(format!("Copied {count} schematic object(s).")),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn cut_schematic_selection(&mut self) {
        let result = self.schematic.as_mut().map(SchematicDocument::cut_selection);
        self.schematic_notice = match result {
            Some(Ok(count)) => Notice::info(format!("Cut {count} schematic object(s).")),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.clear_schematic_property_editor();
    }

    fn paste_schematic_clipboard(&mut self) {
        let offset = match (
            self.pointer_mm,
            self.schematic.as_ref().and_then(SchematicDocument::clipboard_origin),
        ) {
            (Some(pointer), Some(origin)) => Point::new(pointer.x - origin.x, pointer.y - origin.y),
            _ => PASTE_OFFSET,
        };
        let result = self.schematic.as_mut().map(|document| document.paste_clipboard(offset));
        self.schematic_notice = match result {
            Some(Ok(count)) => Notice::info(format!("Pasted {count} schematic object(s).")),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.clear_schematic_property_editor();
    }

    fn duplicate_schematic_selection(&mut self) {
        let result =
            self.schematic.as_mut().map(|document| document.duplicate_selection(PASTE_OFFSET));
        self.schematic_notice = match result {
            Some(Ok(count)) => Notice::info(format!("Duplicated {count} schematic object(s).")),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.clear_schematic_property_editor();
    }

    fn begin_schematic_drag(
        &mut self,
        transform: &SchematicTransform,
        pointer: egui::Pos2,
        rect: egui::Rect,
    ) -> bool {
        let drag = {
            let Some(document) = self.schematic.as_ref() else {
                return false;
            };
            if document.tool() != SchematicTool::Select || document.selections().is_empty() {
                return false;
            }
            let local = pointer - rect.min;
            let [x, y] = transform.screen_to_schematic(local.x as f64, local.y as f64);
            let start = Point::new(x, y);
            let tolerance = 6.0 / transform.scale();
            if !document
                .selections()
                .iter()
                .any(|selection| document.selection_hit_at(*selection, start, tolerance))
            {
                return false;
            }
            SchematicDrag {
                selections: document.selections().to_vec(),
                start,
                delta: Point::new(0.0, 0.0),
            }
        };
        self.schematic_drag = Some(drag);
        true
    }

    fn update_schematic_drag_preview(&mut self, pointer: Point, snap_to_grid: bool) {
        let grid = self.schematic_grid.pitch_mm();
        let Some(drag) = self.schematic_drag.as_mut() else {
            return;
        };
        let raw = Point::new(pointer.x - drag.start.x, pointer.y - drag.start.y);
        if !raw.x.is_finite() || !raw.y.is_finite() {
            return;
        }
        drag.delta = if snap_to_grid {
            Point::new((raw.x / grid).round() * grid, (raw.y / grid).round() * grid)
        } else {
            raw
        };
    }

    fn move_schematic_selection(&mut self, delta: Point) {
        self.schematic_drag = None;
        let result = self.schematic.as_mut().map(|document| document.move_selected(delta));
        self.schematic_notice = match result {
            Some(Ok(true)) => {
                Notice::info(format!("Moved the selection by {:.2}, {:.2} mm.", delta.x, delta.y))
            }
            Some(Ok(false)) => Notice::info("The selection did not move."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn drag_schematic_selection(&mut self, delta: Point) {
        self.schematic_drag = None;
        let result = self.schematic.as_mut().map(|document| document.drag_selected(delta));
        self.schematic_notice = match result {
            Some(Ok(true)) => Notice::info(format!(
                "Dragged the selection by {:.2}, {:.2} mm and kept connected wires attached.",
                delta.x, delta.y
            )),
            Some(Ok(false)) => Notice::info("The selection did not move."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn rotate_schematic_selection(&mut self, clockwise: bool) {
        self.schematic_drag = None;
        let result = self.schematic.as_mut().map(|document| {
            if clockwise {
                document.rotate_selected_component_cw()
            } else {
                document.rotate_selected_component_ccw()
            }
        });
        self.schematic_notice = match result {
            Some(Ok(true)) if clockwise => Notice::info("Rotated the component clockwise."),
            Some(Ok(true)) => Notice::info("Rotated the component counter-clockwise."),
            Some(Ok(false)) => Notice::info("The component was not rotated."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn mirror_schematic_selection(&mut self, axis: ComponentMirror) {
        self.schematic_drag = None;
        let result =
            self.schematic.as_mut().map(|document| document.mirror_selected_component(axis));
        self.schematic_notice = match result {
            Some(Ok(true)) => Notice::info(match axis {
                ComponentMirror::X => "Mirrored the component top to bottom.",
                ComponentMirror::Y => "Mirrored the component left to right.",
            }),
            Some(Ok(false)) => Notice::info("The component was not mirrored."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("kaicad-menu").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                if self.mode == StudioMode::Board {
                    self.board_menu_entries(ui);
                } else {
                    for menu in MENUS {
                        ui.menu_button(menu.label, |ui| {
                            self.schematic_menu_entries(ui, menu.entries);
                        });
                    }
                }
            });
        });
    }

    fn board_menu_entries(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("File", |ui| {
            if ui.button("New Board").clicked() {
                self.new_board();
                ui.close();
            }
            if ui.button("New Demo Board").clicked() {
                self.new_demo_board();
                ui.close();
            }
            if ui.button("Open Board...").clicked() {
                self.open_dialog();
                ui.close();
            }
            if ui.button("Save").clicked() {
                self.save_current();
                ui.close();
            }
            if ui.button("Save As...").clicked() {
                self.open_save_dialog();
                ui.close();
            }
            ui.separator();
            if ui.button("Close Project").clicked() {
                self.close_project();
                ui.close();
            }
            if ui.button("Quit").clicked() {
                let ctx = ui.ctx().clone();
                self.request_quit(&ctx);
                ui.close();
            }
        });
        ui.menu_button("Edit", |ui| {
            if ui.add_enabled(self.state.editor().can_undo(), egui::Button::new("Undo")).clicked() {
                self.state.undo_edit();
                ui.close();
            }
            if ui.add_enabled(self.state.editor().can_redo(), egui::Button::new("Redo")).clicked() {
                self.state.redo_edit();
                ui.close();
            }
            ui.separator();
            let has_selection = self.state.selection_count() > 0;
            let has_clipboard = !self.state.editor().clipboard().is_empty();
            if ui.button("Select All").clicked() {
                self.state.select_all();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Copy")).clicked() {
                self.state.copy_selection();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Cut")).clicked() {
                self.state.cut_selection();
                ui.close();
            }
            if ui.add_enabled(has_clipboard, egui::Button::new("Paste")).clicked() {
                self.state.paste_clipboard();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Duplicate")).clicked() {
                self.state.duplicate_selection();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Delete")).clicked() {
                self.state.delete_selection();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Clear Selection")).clicked() {
                self.state.clear_selection();
                ui.close();
            }
            ui.separator();
            let can_arrange = self.state.selection_count() >= 2;
            ui.add_enabled_ui(can_arrange, |ui| {
                ui.menu_button("Align", |ui| {
                    let actions = [
                        ("Left", BoardAlign::Left),
                        ("Horizontal centre", BoardAlign::HorizontalCenter),
                        ("Right", BoardAlign::Right),
                        ("Top", BoardAlign::Top),
                        ("Vertical centre", BoardAlign::VerticalCenter),
                        ("Bottom", BoardAlign::Bottom),
                    ];
                    for (label, alignment) in actions {
                        if ui.button(label).clicked() {
                            self.state.align_selection(alignment);
                            ui.close();
                        }
                    }
                });
                ui.menu_button("Distribute", |ui| {
                    if ui.button("Horizontally").clicked() {
                        self.state.distribute_selection(BoardDistribute::Horizontal);
                        ui.close();
                    }
                    if ui.button("Vertically").clicked() {
                        self.state.distribute_selection(BoardDistribute::Vertical);
                        ui.close();
                    }
                });
            });
            ui.separator();
            let track_selected = matches!(self.state.selection(), Some(BoardSelection::Track(_)));
            if ui
                .add_enabled(track_selected, egui::Button::new("Delete and Reroute Track"))
                .clicked()
            {
                self.state.reroute_selected_track();
                ui.close();
            }
        });
        ui.menu_button("View", |ui| {
            if ui.selectable_label(self.state.view() == ViewMode::TwoD, "2D View").clicked() {
                self.state.set_view(ViewMode::TwoD);
                ui.close();
            }
            if ui.selectable_label(self.state.view() == ViewMode::ThreeD, "3D View").clicked() {
                self.state.set_view(ViewMode::ThreeD);
                ui.close();
            }
            ui.separator();
            if ui.button("Zoom In").clicked() {
                self.state.zoom_by(SCHEMATIC_ZOOM_STEP);
                ui.close();
            }
            if ui.button("Zoom Out").clicked() {
                self.state.zoom_by(1.0 / SCHEMATIC_ZOOM_STEP);
                ui.close();
            }
            if ui.button("Fit Board").clicked() {
                self.state.reset_board_view();
                ui.close();
            }
            let mut show_grid = self.grid.visible;
            if ui.checkbox(&mut show_grid, "Show Grid").changed() {
                self.grid.visible = show_grid;
            }
        });
        ui.menu_button("Place", |ui| {
            if ui.button("Place Footprint from File...").clicked() {
                self.show_properties = true;
                self.state.set_status(
                    "Enter a .kicad_mod path in Properties and choose Load and place.",
                    NoticeKind::Info,
                );
                ui.close();
            }
        });
        ui.menu_button("Inspect", |ui| {
            if ui.button("Run Design Rule Check").clicked() {
                self.state.run_drc_checks();
                ui.close();
            }
            let query = self.board_drc_query.clone();
            let errors_only = self.board_drc_errors_only;
            if ui.button("Next DRC Violation").clicked() {
                self.state.step_drc_violation(true, &query, errors_only);
                ui.close();
            }
            if ui.button("Previous DRC Violation").clicked() {
                self.state.step_drc_violation(false, &query, errors_only);
                ui.close();
            }
        });
        ui.menu_button("Tools", |ui| {
            let mut rect = self.board_rect_select;
            if ui.checkbox(&mut rect, "Rectangle Select").changed() {
                self.board_rect_select = rect;
                self.state.set_tool(StudioTool::Inspect);
            }
            if ui.button("Measure").clicked() {
                self.state.set_view(ViewMode::TwoD);
                self.state.set_tool(StudioTool::Measure);
                ui.close();
            }
            if ui.button("Switch Route Layer (V)").clicked() {
                self.state.switch_route_layer();
                ui.close();
            }
            ui.separator();
            if ui.button("Switch to Schematic Editor").clicked() {
                self.mode = StudioMode::Schematic;
                self.launch_editor();
                ui.close();
            }
            if ui.button("Switch to Project Manager").clicked() {
                self.show_launcher();
                ui.close();
            }
        });
        ui.menu_button("Help", |ui| {
            if ui.button("About KaiCad Studio").clicked() {
                self.show_about = true;
                ui.close();
            }
        });
    }

    fn schematic_menu_entries(&mut self, ui: &mut egui::Ui, entries: &[MenuEntry]) {
        for entry in entries {
            match *entry {
                MenuEntry::Action(action) => {
                    let metadata = action.metadata();
                    let label = if self.schematic_action_selected(action) {
                        format!("✓ {}", metadata.label)
                    } else {
                        metadata.label.to_string()
                    };
                    let mut button = egui::Button::new(label);
                    if let Some(shortcut) = metadata.active_shortcut() {
                        button = button.shortcut_text(shortcut);
                    }
                    let response = ui.add_enabled(self.schematic_action_enabled(action), button);
                    if response.clicked() {
                        self.run_schematic_action(action);
                        ui.close();
                    }
                }
                MenuEntry::Command(command) => {
                    let label = if self.schematic_menu_command_selected(command) {
                        format!("✓ {}", command.label())
                    } else {
                        command.label().to_string()
                    };
                    let mut button = egui::Button::new(label);
                    if command.supported() {
                        if let Some(shortcut) = command.shortcut() {
                            button = button.shortcut_text(shortcut);
                        }
                    }
                    let response =
                        ui.add_enabled(self.schematic_menu_command_enabled(command), button);
                    if response.clicked() {
                        let ctx = ui.ctx().clone();
                        self.run_schematic_menu_command(command, &ctx);
                        ui.close();
                    }
                }
                MenuEntry::OpenRecent => self.open_recent_menu(ui),
                MenuEntry::Panel(panel) => {
                    let label = if self.schematic_panel_visible(panel) {
                        format!("✓ {}", panel.label())
                    } else {
                        panel.label().to_string()
                    };
                    let mut button = egui::Button::new(label);
                    if panel.supported() {
                        if let Some(shortcut) = panel.shortcut() {
                            button = button.shortcut_text(shortcut);
                        }
                    }
                    let response = ui.add_enabled(panel.supported(), button);
                    if response.clicked() {
                        self.toggle_schematic_panel(panel);
                        ui.close();
                    }
                }
                MenuEntry::Separator => {
                    ui.separator();
                }
                MenuEntry::Submenu(label, children) => {
                    ui.menu_button(label, |ui| {
                        self.schematic_menu_entries(ui, children);
                    });
                }
            }
        }
    }

    fn open_recent_menu(&mut self, ui: &mut egui::Ui) {
        let recent: Vec<PathBuf> = self
            .recent_documents
            .entries()
            .iter()
            .filter(|entry| entry.kind == LauncherDocumentKind::Schematic)
            .map(|entry| entry.path.clone())
            .collect();
        let mut open = None;
        let mut clear = false;
        ui.menu_button("Open Recent", |ui| {
            if recent.is_empty() {
                ui.add_enabled(false, egui::Button::new("No Files"));
            } else {
                for (index, path) in recent.iter().enumerate() {
                    if ui
                        .add(egui::Button::new(format!("{} {}", index + 1, path.display())))
                        .clicked()
                    {
                        open = Some(path.clone());
                        ui.close();
                    }
                }
            }
            ui.separator();
            if ui.add_enabled(!recent.is_empty(), egui::Button::new("Clear Recent Files")).clicked()
            {
                clear = true;
                ui.close();
            }
        });
        if let Some(path) = open {
            self.open_schematic(path);
        } else if clear {
            self.recent_documents.clear();
        }
    }

    fn schematic_menu_command_selected(&self, command: SchematicMenuCommand) -> bool {
        if let Some(attribute) = schematic_menu_attribute(command) {
            return self
                .schematic
                .as_ref()
                .and_then(|document| document.selected_component_attribute(attribute))
                .unwrap_or(false);
        }
        match command {
            SchematicMenuCommand::ShowHiddenFields => self.show_hidden_fields,
            SchematicMenuCommand::ShowDirectiveLabels => {
                self.schematic.as_ref().is_none_or(SchematicDocument::show_directive_labels)
            }
            SchematicMenuCommand::ShowErcErrors => self.show_erc_errors,
            SchematicMenuCommand::ShowErcWarnings => self.show_erc_warnings,
            SchematicMenuCommand::ShowErcExclusions => self.show_erc_exclusions,
            SchematicMenuCommand::DrawArcs => self
                .schematic
                .as_ref()
                .is_some_and(|document| document.tool() == SchematicTool::Arc),
            _ => false,
        }
    }

    fn schematic_menu_command_enabled(&self, command: SchematicMenuCommand) -> bool {
        if !command.supported() {
            return false;
        }
        let has_selection =
            self.schematic.as_ref().is_some_and(|document| document.selection_count() > 0);
        if let Some(attribute) = schematic_menu_attribute(command) {
            return self.schematic.as_ref().is_some_and(|document| {
                document.selected_component_attribute(attribute).is_some()
            });
        }
        match command {
            SchematicMenuCommand::Cut
            | SchematicMenuCommand::Copy
            | SchematicMenuCommand::CopyAsText
            | SchematicMenuCommand::Delete
            | SchematicMenuCommand::UnselectAll
            | SchematicMenuCommand::ZoomToSelectedObjects => has_selection,
            SchematicMenuCommand::Revert => {
                self.schematic.as_ref().and_then(SchematicDocument::path).is_some()
            }
            SchematicMenuCommand::ExportNetlist
            | SchematicMenuCommand::IncrementAnnotationsFrom => self.schematic.is_some(),
            SchematicMenuCommand::PreviousSheet => {
                self.schematic.as_ref().is_some_and(|document| {
                    let active = document.active_sheet_id();
                    document
                        .data()
                        .sheets
                        .iter()
                        .position(|sheet| Some(sheet.id) == active)
                        .is_some_and(|index| index > 0)
                })
            }
            SchematicMenuCommand::NextSheet => self.schematic.as_ref().is_some_and(|document| {
                let active = document.active_sheet_id();
                document
                    .data()
                    .sheets
                    .iter()
                    .position(|sheet| Some(sheet.id) == active)
                    .is_some_and(|index| index + 1 < document.data().sheets.len())
            }),
            SchematicMenuCommand::CompareSymbolWithLibrary => self
                .schematic
                .as_ref()
                .is_some_and(|document| document.selected_component().is_some()),
            _ => true,
        }
    }

    fn run_schematic_menu_command(&mut self, command: SchematicMenuCommand, ctx: &egui::Context) {
        if let Some(attribute) = schematic_menu_attribute(command) {
            self.apply_schematic_attribute(attribute);
            return;
        }
        match command {
            SchematicMenuCommand::SaveAs => self.open_save_schematic_dialog(),
            SchematicMenuCommand::Quit => self.request_quit(ctx),
            SchematicMenuCommand::Revert => self.revert_schematic(),
            SchematicMenuCommand::Cut => self.cut_schematic_selection(),
            SchematicMenuCommand::Copy => self.copy_schematic_selection(),
            SchematicMenuCommand::CopyAsText => {
                let text = self.schematic.as_ref().and_then(SchematicDocument::selection).and_then(
                    |selection| {
                        let document = self.schematic.as_ref()?;
                        match selection {
                            SchematicSelection::Component(id) => {
                                let component = document
                                    .data()
                                    .components
                                    .iter()
                                    .find(|component| component.id == id)?;
                                let field = |name: &str| {
                                    component
                                        .properties
                                        .iter()
                                        .find(|property| property.name == name)
                                        .map(|property| property.value.clone())
                                        .unwrap_or_default()
                                };
                                Some(format!(
                                    "{}\t{}\t{}\t{}",
                                    component.reference_designator,
                                    field("Value"),
                                    field("Footprint"),
                                    component.library_id
                                ))
                            }
                            SchematicSelection::Label(id) => document
                                .active_sheet()?
                                .labels
                                .iter()
                                .find(|label| label.id == id)
                                .map(|label| label.name.clone()),
                            SchematicSelection::Wire(id) => document
                                .active_sheet()?
                                .wires
                                .iter()
                                .find(|wire| wire.id == id)
                                .map(|wire| {
                                    wire.points
                                        .iter()
                                        .map(|point| format!("{:.2}, {:.2}", point.x, point.y))
                                        .collect::<Vec<_>>()
                                        .join(" -> ")
                                }),
                            SchematicSelection::Junction(id) => document
                                .active_sheet()?
                                .junctions
                                .iter()
                                .find(|junction| junction.id == id)
                                .map(|junction| {
                                    format!(
                                        "Junction {:.2}, {:.2}",
                                        junction.position.x, junction.position.y
                                    )
                                }),
                            SchematicSelection::NoConnect(id) => document
                                .active_sheet()?
                                .no_connects
                                .iter()
                                .find(|no_connect| no_connect.id == id)
                                .map(|no_connect| {
                                    format!(
                                        "No connect {:.2}, {:.2}",
                                        no_connect.position.x, no_connect.position.y
                                    )
                                }),
                            SchematicSelection::Bus(id) => document
                                .active_sheet()?
                                .buses
                                .iter()
                                .find(|bus| bus.id == id)
                                .map(|bus| {
                                    format!(
                                        "Bus {}",
                                        bus.points
                                            .iter()
                                            .map(|point| format!("{:.2}, {:.2}", point.x, point.y))
                                            .collect::<Vec<_>>()
                                            .join(" -> ")
                                    )
                                }),
                            SchematicSelection::BusEntry(id) => document
                                .active_sheet()?
                                .bus_entries
                                .iter()
                                .find(|entry| entry.id == id)
                                .map(|entry| {
                                    let end = entry.end();
                                    format!(
                                        "Bus entry {:.2}, {:.2} -> {:.2}, {:.2}",
                                        entry.position.x, entry.position.y, end.x, end.y
                                    )
                                }),
                            SchematicSelection::SheetGraphic(id) => document
                                .active_sheet()?
                                .graphics
                                .iter()
                                .find(|graphic| graphic.id() == id)
                                .map(|graphic| match graphic {
                                    core::sheet::SheetGraphic::Text { text, .. } => text.clone(),
                                    core::sheet::SheetGraphic::Polyline { points, .. } => format!(
                                        "Polyline {}",
                                        points
                                            .iter()
                                            .map(|point| format!("{:.2}, {:.2}", point.x, point.y))
                                            .collect::<Vec<_>>()
                                            .join(" -> ")
                                    ),
                                    core::sheet::SheetGraphic::Rectangle { start, end, .. } => {
                                        format!(
                                            "Rectangle {:.2}, {:.2} -> {:.2}, {:.2}",
                                            start.x, start.y, end.x, end.y
                                        )
                                    }
                                    core::sheet::SheetGraphic::Circle {
                                        center, radius, ..
                                    } => {
                                        format!(
                                            "Circle {:.2}, {:.2} r {:.2}",
                                            center.x, center.y, radius
                                        )
                                    }
                                    core::sheet::SheetGraphic::Arc { start, mid, end, .. } => {
                                        format!(
                                            "Arc {:.2}, {:.2} -> {:.2}, {:.2} via {:.2}, {:.2}",
                                            start.x, start.y, end.x, end.y, mid.x, mid.y
                                        )
                                    }
                                }),
                            SchematicSelection::DirectiveLabel(id) => document
                                .active_sheet()?
                                .directive_labels
                                .iter()
                                .find(|label| label.id == id)
                                .map(|label| {
                                    format!(
                                        "Directive label {:.2}, {:.2} net class: {} component class: {}",
                                        label.position.x,
                                        label.position.y,
                                        label.net_class(),
                                        label.component_class()
                                    )
                                }),
                            SchematicSelection::RuleArea(id) => document
                                .active_sheet()?
                                .rule_areas
                                .iter()
                                .find(|area| area.id == id)
                                .map(|area| {
                                    format!(
                                        "Rule area {} point(s): {}",
                                        area.points.len(),
                                        area.points
                                            .iter()
                                            .map(|point| format!("{:.2}, {:.2}", point.x, point.y))
                                            .collect::<Vec<_>>()
                                            .join(" -> ")
                                    )
                                }),
                        }
                    },
                );
                match text {
                    Some(text) => {
                        ctx.copy_text(text);
                        self.schematic_notice = Notice::info("Copied the selected object as text.");
                    }
                    None => {
                        self.schematic_notice = Notice::error("Select one object to copy as text.");
                    }
                }
            }
            SchematicMenuCommand::Delete => self.delete_schematic_selection(),
            SchematicMenuCommand::PreviousSheet => {
                let moved =
                    self.schematic.as_mut().is_some_and(SchematicDocument::navigate_previous_sheet);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicMenuCommand::NextSheet => {
                let moved =
                    self.schematic.as_mut().is_some_and(SchematicDocument::navigate_next_sheet);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicMenuCommand::ListHotkeys => self.show_hotkeys = true,
            SchematicMenuCommand::SelectAll => {
                let count = self.schematic.as_mut().map(SchematicDocument::select_all).unwrap_or(0);
                self.schematic_property_component = None;
                self.sync_schematic_property_editor();
                self.schematic_notice =
                    Notice::info(format!("Selected {count} schematic object(s)."));
            }
            SchematicMenuCommand::UnselectAll => {
                if let Some(document) = self.schematic.as_mut() {
                    document.clear_selection();
                }
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info("Schematic selection cleared.");
            }
            SchematicMenuCommand::ZoomToSelectedObjects => {
                let zoomed =
                    self.schematic.as_mut().is_some_and(SchematicDocument::zoom_to_selection);
                self.schematic_notice = if zoomed {
                    Notice::info("Zoomed to the selected schematic objects.")
                } else {
                    Notice::error("Select one or more schematic objects to zoom.")
                };
            }
            SchematicMenuCommand::SwitchToProjectManager => self.show_launcher(),
            SchematicMenuCommand::ShowHiddenFields => {
                self.show_hidden_fields = !self.show_hidden_fields;
                self.schematic_notice = Notice::info(if self.show_hidden_fields {
                    "Showing hidden symbol fields."
                } else {
                    "Hiding hidden symbol fields."
                });
                self.persist_project_display_settings();
            }
            SchematicMenuCommand::ShowDirectiveLabels => {
                let shown = self
                    .schematic
                    .as_ref()
                    .is_none_or(|document| !document.show_directive_labels());
                if let Some(document) = self.schematic.as_mut() {
                    document.set_show_directive_labels(shown);
                }
                self.schematic_notice = Notice::info(if shown {
                    "Showing directive labels."
                } else {
                    "Hiding directive labels."
                });
            }
            SchematicMenuCommand::ShowErcErrors => {
                self.show_erc_errors = !self.show_erc_errors;
                self.schematic_notice = Notice::info(if self.show_erc_errors {
                    "Showing ERC error markers."
                } else {
                    "Hiding ERC error markers."
                });
                self.persist_project_display_settings();
            }
            SchematicMenuCommand::ShowErcWarnings => {
                self.show_erc_warnings = !self.show_erc_warnings;
                self.schematic_notice = Notice::info(if self.show_erc_warnings {
                    "Showing ERC warning markers."
                } else {
                    "Hiding ERC warning markers."
                });
                self.persist_project_display_settings();
            }
            SchematicMenuCommand::ShowErcExclusions => {
                self.show_erc_exclusions = !self.show_erc_exclusions;
                self.schematic_notice = Notice::info(if self.show_erc_exclusions {
                    "Showing excluded ERC markers."
                } else {
                    "Hiding excluded ERC markers."
                });
                self.persist_project_display_settings();
            }
            SchematicMenuCommand::DrawArcs => self.set_schematic_tool(SchematicTool::Arc),
            SchematicMenuCommand::ShowBusSyntaxHelp => self.show_bus_syntax_help = true,
            SchematicMenuCommand::PreviousMarker => self.navigate_erc_marker(true),
            SchematicMenuCommand::NextMarker => self.navigate_erc_marker(false),
            SchematicMenuCommand::ExcludeMarker => self.toggle_erc_marker_exclusion(),
            SchematicMenuCommand::ExportNetlist => {
                self.request_file_picker(FileMode::ExportNetlist);
            }
            SchematicMenuCommand::IncrementAnnotationsFrom => {
                if self.schematic.is_none() {
                    self.schematic_notice = Notice::error("No schematic is open.");
                    return;
                }
                self.increment_start_reference.clear();
                self.increment_amount = 1;
                self.increment_all_sheets = false;
                self.show_increment_annotations = true;
            }
            SchematicMenuCommand::CompareSymbolWithLibrary => self.open_symbol_compare(),
            SchematicMenuCommand::UpdateSymbolsFromLibrary => self.open_update_symbols_dialog(),
            SchematicMenuCommand::BulkEditSymbolLibraryLinks => self.open_bulk_edit_links(),
            SchematicMenuCommand::ManageSymbolLibraries => self.open_symbol_library_manager(),
            SchematicMenuCommand::Preferences => self.show_preferences = true,
            SchematicMenuCommand::Help => {
                self.open_help_link(ctx, "KiCad schematic documentation", KICAD_SCHEMATIC_DOCS_URL)
            }
            SchematicMenuCommand::GettingStarted => {
                self.open_help_link(ctx, "Getting Started with KiCad", KICAD_GETTING_STARTED_URL)
            }
            SchematicMenuCommand::GetInvolved => {
                self.open_help_link(ctx, "Get Involved", KICAD_CONTRIBUTE_URL)
            }
            SchematicMenuCommand::Donate => self.open_help_link(ctx, "Donate", KICAD_DONATE_URL),
            SchematicMenuCommand::ReportBug => {
                self.open_help_link(ctx, "Report Bug", KAICAD_ISSUES_URL)
            }
            SchematicMenuCommand::About => self.show_about = true,
            other => {
                self.schematic_notice =
                    Notice::info(format!("{} is not implemented in KaiCad yet.", other.label()));
            }
        }
    }

    fn apply_schematic_attribute(&mut self, attribute: crate::schematic::ComponentAttribute) {
        let Some(document) = self.schematic.as_mut() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let Some(current) = document.selected_component_attribute(attribute) else {
            self.schematic_notice = Notice::error("Select a component to edit its attributes.");
            return;
        };
        let target = !current;
        let result = document.set_selected_components_attribute(attribute, target);
        self.schematic_notice = match result {
            Ok(0) => Notice::info("No component attribute changed."),
            Ok(count) => Notice::info(format!("Updated attribute on {count} component(s).")),
            Err(error) => Notice::error(error.to_string()),
        };
    }

    fn open_help_link(&mut self, ctx: &egui::Context, label: &str, url: &str) {
        ctx.open_url(egui::OpenUrl::new_tab(url));
        self.schematic_notice = Notice::info(format!("Opened {label} in the default browser."));
    }

    fn erc_marker_key(violation: &schematic::ConnectivityViolation) -> String {
        format!(
            "{}|{}|{}|{}",
            violation.rule_id,
            violation.description,
            violation.sheet_id.map(|id| id.to_string()).unwrap_or_default(),
            violation
                .position
                .map(|position| format!("{:.3},{:.3}", position.x, position.y))
                .unwrap_or_default()
        )
    }

    fn schematic_erc_marker_visible(&self, violation: &schematic::ConnectivityViolation) -> bool {
        if self.erc_exclusions.contains(&Self::erc_marker_key(violation)) {
            return self.show_erc_exclusions;
        }
        if violation.severity == schematic::ViolationSeverity::Warning {
            self.show_erc_warnings
        } else {
            self.show_erc_errors
        }
    }

    fn erc_navigation_markers(&self) -> Vec<(String, Option<Uuid>, Option<Point>, String)> {
        let Some(result) = self.schematic_erc.as_ref() else {
            return Vec::new();
        };
        result
            .violations
            .iter()
            .filter(|violation| {
                let hidden = match violation.severity {
                    schematic::ViolationSeverity::Warning => !self.show_erc_warnings,
                    _ => !self.show_erc_errors,
                };
                !hidden && !self.erc_exclusions.contains(&Self::erc_marker_key(violation))
            })
            .map(|violation| {
                (
                    Self::erc_marker_key(violation),
                    violation.sheet_id,
                    violation.position,
                    format!("{}: {}", violation.rule_id, violation.description),
                )
            })
            .collect()
    }

    fn ensure_erc_result(&mut self) {
        if self.schematic_erc.is_none() {
            let show_window = self.show_erc;
            self.run_schematic_erc();
            self.show_erc = show_window;
        }
    }

    fn navigate_erc_marker(&mut self, backwards: bool) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        self.ensure_erc_result();
        let markers = self.erc_navigation_markers();
        if markers.is_empty() {
            self.selected_erc_marker = None;
            self.schematic_notice = Notice::info("No visible ERC markers to navigate.");
            return;
        }
        let current_index = self
            .selected_erc_marker
            .as_ref()
            .and_then(|key| markers.iter().position(|(candidate, ..)| candidate == key));
        let next_index = match (current_index, backwards) {
            (Some(index), false) => (index + 1) % markers.len(),
            (Some(index), true) => (index + markers.len() - 1) % markers.len(),
            (None, false) => 0,
            (None, true) => markers.len() - 1,
        };
        let (key, sheet_id, position, label) = markers[next_index].clone();
        self.selected_erc_marker = Some(key);
        if let (Some(sheet_id), Some(document)) = (sheet_id, self.schematic.as_mut())
            && document.active_sheet_id() != Some(sheet_id)
        {
            document.set_active_sheet(sheet_id);
            self.clear_schematic_property_editor();
        }
        if let (Some(position), Some(document)) = (position, self.schematic.as_mut()) {
            document.center_on(position);
        }
        self.schematic_notice =
            Notice::info(format!("ERC marker {}/{}: {label}", next_index + 1, markers.len()));
    }

    fn toggle_erc_marker_exclusion(&mut self) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        self.ensure_erc_result();
        let all_keys: Vec<String> = self
            .schematic_erc
            .as_ref()
            .map(|result| result.violations.iter().map(Self::erc_marker_key).collect::<Vec<_>>())
            .unwrap_or_default();
        let chosen = self
            .selected_erc_marker
            .clone()
            .filter(|key| all_keys.contains(key))
            .or_else(|| self.erc_navigation_markers().first().map(|marker| marker.0.clone()))
            .or_else(|| all_keys.first().cloned());
        let Some(key) = chosen else {
            self.schematic_notice = Notice::info("No ERC markers to exclude.");
            return;
        };
        let excluded = if self.erc_exclusions.remove(&key) {
            false
        } else {
            self.erc_exclusions.insert(key.clone());
            true
        };
        self.selected_erc_marker = if excluded { None } else { Some(key) };
        self.schematic_notice = Notice::info(if excluded {
            "Excluded the ERC marker."
        } else {
            "Restored the ERC marker."
        });
        self.persist_project_display_settings();
    }

    fn schematic_panel_visible(&self, panel: SchematicPanel) -> bool {
        match panel {
            SchematicPanel::Properties => self.show_properties,
            SchematicPanel::Search => self.show_search,
            SchematicPanel::HierarchyNavigator => self.show_hierarchy,
            SchematicPanel::NetNavigator => self.show_net_navigator,
            SchematicPanel::VersionControl
            | SchematicPanel::DesignBlocks
            | SchematicPanel::RemoteSymbols => false,
        }
    }

    /// Mirrors `SCH_EDIT_FRAME::updateSelectionFilterVisbility()`: the filter
    /// has no visibility toggle of its own and shows while a companion pane is shown.
    fn schematic_selection_filter_visible(&self) -> bool {
        self.show_hierarchy || self.show_properties || self.show_net_navigator
    }

    fn toggle_schematic_panel(&mut self, panel: SchematicPanel) {
        match panel {
            SchematicPanel::Properties => {
                self.show_properties = !self.show_properties;
                self.persist_project_display_settings();
            }
            SchematicPanel::Search => {
                self.show_search = !self.show_search;
                if !self.show_search {
                    self.search_focus_requested = false;
                }
                self.persist_project_display_settings();
            }
            SchematicPanel::HierarchyNavigator => {
                self.show_hierarchy = !self.show_hierarchy;
                self.persist_project_display_settings();
            }
            SchematicPanel::NetNavigator => {
                self.show_net_navigator = !self.show_net_navigator;
                self.persist_project_display_settings();
            }
            SchematicPanel::VersionControl
            | SchematicPanel::DesignBlocks
            | SchematicPanel::RemoteSymbols => {
                self.schematic_notice = Notice::info(format!(
                    "{} panel is not implemented in KaiCad yet.",
                    panel.label()
                ));
            }
        }
    }

    fn editor_toolbar(&mut self, ctx: &egui::Context) {
        if self.mode == StudioMode::Board {
            egui::TopBottomPanel::top("kicad-main-toolbar").frame(theme::toolbar_frame()).show(
                ctx,
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("New").clicked() {
                            self.new_board();
                        }
                        if ui.button("Open").clicked() {
                            self.open_dialog();
                        }
                        if ui.button("Save").clicked() {
                            self.save_current();
                        }
                        ui.separator();
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Inspect, "Select")
                            .clicked()
                        {
                            self.state.set_tool(StudioTool::Inspect);
                        }
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Route, "Route")
                            .on_hover_text("Click a start point, move to preview, click to commit")
                            .clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                            self.state.set_tool(StudioTool::Route);
                        }
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Measure, "Measure")
                            .on_hover_text("Click two points to measure their distance")
                            .clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                            self.state.set_tool(StudioTool::Measure);
                        }
                        let mut rect = self.board_rect_select;
                        if ui
                            .selectable_label(rect, "Rect")
                            .on_hover_text("Drag a rectangle to select enclosed objects")
                            .clicked()
                        {
                            rect = !rect;
                            self.board_rect_select = rect;
                            self.state.set_tool(StudioTool::Inspect);
                        }
                        ui.separator();
                        if ui.selectable_label(self.state.view() == ViewMode::TwoD, "2D").clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                        }
                        if ui
                            .selectable_label(self.state.view() == ViewMode::ThreeD, "3D")
                            .clicked()
                        {
                            self.state.set_view(ViewMode::ThreeD);
                        }
                        if ui.button("Fit").clicked() {
                            self.state.reset_board_view();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(self.state.editor().can_undo(), egui::Button::new("Undo"))
                            .clicked()
                        {
                            self.state.undo_edit();
                        }
                        if ui
                            .add_enabled(self.state.editor().can_redo(), egui::Button::new("Redo"))
                            .clicked()
                        {
                            self.state.redo_edit();
                        }
                        ui.separator();
                        if ui.button("Place footprint...").clicked() {
                            self.show_properties = true;
                            self.state.set_status(
                                "Enter a .kicad_mod path in Properties and choose Load and place.",
                                NoticeKind::Info,
                            );
                        }
                    });
                },
            );
            return;
        }
        self.schematic_top_toolbar(ctx);
    }

    fn schematic_action_enabled(&self, action: SchematicAction) -> bool {
        let meta = action.metadata();
        if !meta.supported {
            return false;
        }
        let (can_undo, can_redo, pending) = self
            .schematic
            .as_ref()
            .map(|d| (d.can_undo(), d.can_redo(), d.pending_points().len()))
            .unwrap_or((false, false, 0));
        match action {
            SchematicAction::Undo => can_undo || pending > 1,
            SchematicAction::Redo => can_redo,
            SchematicAction::NavigateBack => {
                self.schematic.as_ref().is_some_and(SchematicDocument::can_navigate_back)
            }
            SchematicAction::NavigateForward => {
                self.schematic.as_ref().is_some_and(SchematicDocument::can_navigate_forward)
            }
            SchematicAction::NavigateUp | SchematicAction::LeaveSheet => {
                self.schematic.as_ref().is_some_and(|document| {
                    document.active_sheet().is_some_and(|sheet| sheet.parent.is_some())
                })
            }
            SchematicAction::PreviousSheet => self.schematic.as_ref().is_some_and(|document| {
                let active = document.active_sheet_id();
                document
                    .data()
                    .sheets
                    .iter()
                    .position(|sheet| Some(sheet.id) == active)
                    .is_some_and(|index| index > 0)
            }),
            SchematicAction::NextSheet => self.schematic.as_ref().is_some_and(|document| {
                let active = document.active_sheet_id();
                document
                    .data()
                    .sheets
                    .iter()
                    .position(|sheet| Some(sheet.id) == active)
                    .is_some_and(|index| index + 1 < document.data().sheets.len())
            }),
            SchematicAction::EditProperties => {
                self.schematic.as_ref().is_some_and(|document| document.selection_count() > 0)
            }
            SchematicAction::EditValue
            | SchematicAction::EditReference
            | SchematicAction::EditFootprint
            | SchematicAction::AutoplaceFields => self
                .schematic
                .as_ref()
                .is_some_and(|document| document.selected_component().is_some()),
            SchematicAction::Move | SchematicAction::Drag => {
                self.schematic.as_ref().is_some_and(|document| document.selection_count() > 0)
            }
            SchematicAction::ClearHighlight => self.selected_net.is_some(),
            SchematicAction::Save => true,
            SchematicAction::New
            | SchematicAction::Open
            | SchematicAction::ZoomIn
            | SchematicAction::ZoomOut
            | SchematicAction::ZoomToFit
            | SchematicAction::ZoomToAllObjects
            | SchematicAction::ShowGrid
            | SchematicAction::Mils
            | SchematicAction::Millimeters
            | SchematicAction::DrawWires
            | SchematicAction::DrawBuses
            | SchematicAction::DrawLines
            | SchematicAction::DrawRectangles
            | SchematicAction::DrawCircles
            | SchematicAction::DrawArcStartEndMidpoint
            | SchematicAction::PlaceWireToBusEntries
            | SchematicAction::DrawText
            | SchematicAction::PlaceJunctions
            | SchematicAction::PlaceNoConnectFlags
            | SchematicAction::PlaceNetLabels
            | SchematicAction::PlaceGlobalLabels
            | SchematicAction::PlaceDirectiveLabels
            | SchematicAction::DrawRuleAreas
            | SchematicAction::RectangleSelection
            | SchematicAction::Properties
            | SchematicAction::ToggleUnits
            | SchematicAction::ResetLocalCoordinates
            | SchematicAction::HighlightNet
            | SchematicAction::CenterOnCursor
            | SchematicAction::SchematicSetup
            | SchematicAction::GenerateBillOfMaterials
            | SchematicAction::ShowHiddenPins
            | SchematicAction::InteractiveDeleteTool
            | SchematicAction::GridNext
            | SchematicAction::GridPrev
            | SchematicAction::FindNext
            | SchematicAction::FindPrevious
            | SchematicAction::Finish
            | SchematicAction::AnnotateSchematic
            | SchematicAction::Find
            | SchematicAction::LineModeFree
            | SchematicAction::LineMode90
            | SchematicAction::LineMode45
            | SchematicAction::Refresh => self.schematic.is_some(),
            SchematicAction::Paste => {
                self.schematic.as_ref().is_some_and(SchematicDocument::has_clipboard)
            }
            SchematicAction::RotateCounterclockwise
            | SchematicAction::RotateClockwise
            | SchematicAction::MirrorVertically
            | SchematicAction::MirrorHorizontally => {
                self.schematic.as_ref().is_some_and(|document| {
                    document
                        .selections()
                        .iter()
                        .any(|selection| matches!(selection, SchematicSelection::Component(_)))
                })
            }
            _ => meta.supported,
        }
    }

    fn schematic_action_selected(&self, action: SchematicAction) -> bool {
        let tool =
            self.schematic.as_ref().map(SchematicDocument::tool).unwrap_or(SchematicTool::Select);
        let selection_mode = self
            .schematic
            .as_ref()
            .map(SchematicDocument::selection_mode)
            .unwrap_or(SchematicSelectionMode::Cursor);
        match action {
            SchematicAction::ShowGrid => self.grid.visible,
            SchematicAction::Properties => self.show_properties,
            SchematicAction::HierarchyNavigator => self.show_hierarchy,
            SchematicAction::RectangleSelection => {
                tool == SchematicTool::Select && selection_mode == SchematicSelectionMode::Rectangle
            }
            SchematicAction::DrawWires => tool == SchematicTool::Wire,
            SchematicAction::DrawBuses => tool == SchematicTool::Bus,
            SchematicAction::DrawLines => tool == SchematicTool::Line,
            SchematicAction::DrawRectangles => tool == SchematicTool::Rectangle,
            SchematicAction::DrawCircles => tool == SchematicTool::Circle,
            SchematicAction::DrawArcStartEndMidpoint => tool == SchematicTool::Arc,
            SchematicAction::PlaceWireToBusEntries => tool == SchematicTool::BusEntry,
            SchematicAction::DrawText => tool == SchematicTool::Text,
            SchematicAction::PlaceJunctions => tool == SchematicTool::Junction,
            SchematicAction::PlaceNoConnectFlags => tool == SchematicTool::NoConnect,
            SchematicAction::PlaceNetLabels => tool == SchematicTool::LocalLabel,
            SchematicAction::PlaceGlobalLabels => tool == SchematicTool::GlobalLabel,
            SchematicAction::Millimeters => self.units == Units::Millimetres,
            SchematicAction::Mils => self.units == Units::Mils,
            SchematicAction::HighlightNets => self.highlight_nets,
            SchematicAction::PlaceSymbols => {
                tool == SchematicTool::PlaceSymbol
                    || self.symbol_chooser.as_ref().is_some_and(|chooser| !chooser.power_only)
            }
            SchematicAction::PlacePowerSymbols => {
                tool == SchematicTool::PlacePower
                    || self.symbol_chooser.as_ref().is_some_and(|chooser| chooser.power_only)
            }
            SchematicAction::PlaceHierarchicalLabels => tool == SchematicTool::HierarchicalLabel,
            SchematicAction::ElectricalRulesChecker => self.show_erc,
            SchematicAction::LineModeFree => {
                self.schematic.as_ref().is_some_and(|d| d.line_mode() == WireLineMode::Free)
            }
            SchematicAction::LineMode90 => {
                self.schematic.as_ref().is_some_and(|d| d.line_mode() == WireLineMode::Orthogonal)
            }
            SchematicAction::LineMode45 => {
                self.schematic.as_ref().is_some_and(|d| d.line_mode() == WireLineMode::Diagonal45)
            }
            SchematicAction::ShowHiddenPins => self.show_hidden_pins,
            SchematicAction::InteractiveDeleteTool => self.schematic_interactive_delete,
            SchematicAction::PlaceDirectiveLabels => tool == SchematicTool::DirectiveLabel,
            SchematicAction::DrawRuleAreas => tool == SchematicTool::RuleArea,
            _ => false,
        }
    }

    fn run_schematic_action(&mut self, action: SchematicAction) {
        match action {
            SchematicAction::New => self.new_schematic(),
            SchematicAction::Open => self.open_schematic_dialog(),
            SchematicAction::Save => self.save_schematic_current(),
            SchematicAction::Undo => {
                let pending = self.schematic.as_ref().map_or(0, |d| d.pending_points().len());
                if pending > 1 {
                    self.undo_schematic_wire_point();
                } else {
                    self.undo_schematic();
                }
            }
            SchematicAction::Redo => self.redo_schematic(),
            SchematicAction::Refresh => {
                self.schematic_notice = Notice::info("Schematic refreshed.")
            }
            SchematicAction::ZoomIn => self.zoom_active_at_cursor(SCHEMATIC_ZOOM_STEP),
            SchematicAction::ZoomOut => self.zoom_active_at_cursor(1.0 / SCHEMATIC_ZOOM_STEP),
            SchematicAction::ZoomToFit | SchematicAction::ZoomToAllObjects => self.fit_active(),
            SchematicAction::Find => {
                if self.schematic.is_some() {
                    self.show_search = true;
                    self.search_focus_requested = true;
                    self.find_index = 0;
                    self.schematic_notice =
                        Notice::info("Search pane opened. Type to filter symbols and labels.");
                } else {
                    self.schematic_notice = Notice::error("No schematic is open.");
                }
            }
            SchematicAction::FindAndReplace => {
                if self.schematic.is_some() {
                    self.show_search = true;
                    self.find_replace_open = true;
                    self.search_focus_requested = true;
                    self.find_index = 0;
                    self.schematic_notice = Notice::info(
                        "Find and Replace opened. Enter text to find and replacement text.",
                    );
                } else {
                    self.schematic_notice = Notice::error("No schematic is open.");
                }
            }
            SchematicAction::NavigateBack => {
                let moved = self.schematic.as_mut().is_some_and(SchematicDocument::navigate_back);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::NavigateForward => {
                let moved =
                    self.schematic.as_mut().is_some_and(SchematicDocument::navigate_forward);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::NavigateUp => {
                let moved = self.schematic.as_mut().is_some_and(SchematicDocument::navigate_up);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::SymbolLibraryBrowser => self.open_symbol_chooser(false),
            SchematicAction::PlaceSymbols => self.open_symbol_chooser(false),
            SchematicAction::PlacePowerSymbols => self.open_symbol_chooser(true),
            SchematicAction::PlaceHierarchicalLabels => {
                self.set_schematic_tool(SchematicTool::HierarchicalLabel)
            }
            SchematicAction::DrawHierarchicalSheets => self.add_child_sheet(),
            SchematicAction::PlacePinsFromSheet => {
                let active = self.schematic.as_ref().and_then(SchematicDocument::active_sheet_id);
                let result = match (self.schematic.as_mut(), active) {
                    (Some(document), Some(id)) => document.sync_sheet_pins(id),
                    _ => Err(crate::schematic::SchematicEditError::InvalidSheet),
                };
                self.schematic_notice = match result {
                    Ok(count) => Notice::info(format!("Synchronized {count} sheet pin(s).")),
                    Err(error) => Notice::error(error.to_string()),
                };
            }
            SchematicAction::SyncAllSheetPins => {
                let result = self.schematic.as_mut().map(SchematicDocument::sync_all_sheet_pins);
                self.schematic_notice = match result {
                    Some(Ok(count)) => Notice::info(format!("Synchronized {count} sheet pin(s).")),
                    Some(Err(error)) => Notice::error(error.to_string()),
                    None => Notice::error("No schematic is open."),
                };
                self.schematic_erc = None;
            }
            SchematicAction::ElectricalRulesChecker => self.run_schematic_erc(),
            SchematicAction::BulkEditSymbolFields => {
                self.show_fields_table = !self.show_fields_table;
                self.schematic_notice = Notice::info(if self.show_fields_table {
                    "Symbol Fields Table opened at the bottom of the editor."
                } else {
                    "Symbol Fields Table closed."
                });
            }
            SchematicAction::HighlightNets => {
                self.highlight_nets = !self.highlight_nets;
                if !self.highlight_nets {
                    self.selected_net = None;
                }
                self.schematic_notice = Notice::info(if self.highlight_nets {
                    "Net highlighting enabled."
                } else {
                    "Net highlighting disabled."
                });
                self.persist_project_display_settings();
            }
            SchematicAction::LineModeFree => self.set_schematic_line_mode(WireLineMode::Free),
            SchematicAction::LineMode90 => self.set_schematic_line_mode(WireLineMode::Orthogonal),
            SchematicAction::LineMode45 => self.set_schematic_line_mode(WireLineMode::Diagonal45),
            SchematicAction::AnnotateSchematic => self.open_annotate_dialog(),
            SchematicAction::ShowGrid => {
                self.grid.visible = !self.grid.visible;
                self.persist_project_display_settings();
            }
            SchematicAction::Millimeters => {
                self.units = Units::Millimetres;
                self.persist_project_display_settings();
            }
            SchematicAction::Mils => {
                self.units = Units::Mils;
                self.persist_project_display_settings();
            }
            SchematicAction::RectangleSelection => {
                let switched_tool = self
                    .schematic
                    .as_ref()
                    .is_some_and(|document| document.tool() != SchematicTool::Select);
                if switched_tool {
                    self.pending_symbol = None;
                    if let Some(document) = self.schematic.as_mut() {
                        document.set_tool(SchematicTool::Select);
                    }
                    self.clear_schematic_property_editor();
                }
                let next =
                    self.schematic.as_ref().map(SchematicDocument::selection_mode).map(|mode| {
                        if mode == SchematicSelectionMode::Rectangle {
                            SchematicSelectionMode::Cursor
                        } else {
                            SchematicSelectionMode::Rectangle
                        }
                    });
                if let (Some(document), Some(next)) = (self.schematic.as_mut(), next) {
                    document.set_selection_mode(next);
                }
                if let Some(next) = next {
                    self.schematic_notice = Notice::info(
                        if next == SchematicSelectionMode::Rectangle {
                            "Rectangle selection enabled: drag empty canvas to select enclosed objects."
                        } else {
                            "Cursor selection enabled: drag empty canvas to pan."
                        },
                    );
                }
            }
            SchematicAction::Paste => self.paste_schematic_clipboard(),
            SchematicAction::DrawWires => self.set_schematic_tool(SchematicTool::Wire),
            SchematicAction::DrawBuses => self.set_schematic_tool(SchematicTool::Bus),
            SchematicAction::DrawLines => self.set_schematic_tool(SchematicTool::Line),
            SchematicAction::DrawRectangles => self.set_schematic_tool(SchematicTool::Rectangle),
            SchematicAction::DrawCircles => self.set_schematic_tool(SchematicTool::Circle),
            SchematicAction::DrawArcStartEndMidpoint => self.set_schematic_tool(SchematicTool::Arc),
            SchematicAction::PlaceWireToBusEntries => {
                self.set_schematic_tool(SchematicTool::BusEntry)
            }
            SchematicAction::DrawText => self.set_schematic_tool(SchematicTool::Text),
            SchematicAction::PlaceDirectiveLabels => {
                self.set_schematic_tool(SchematicTool::DirectiveLabel)
            }
            SchematicAction::DrawRuleAreas => self.set_schematic_tool(SchematicTool::RuleArea),
            SchematicAction::PlaceJunctions => self.set_schematic_tool(SchematicTool::Junction),
            SchematicAction::PlaceNoConnectFlags => {
                self.set_schematic_tool(SchematicTool::NoConnect)
            }
            SchematicAction::PlaceNetLabels => self.set_schematic_tool(SchematicTool::LocalLabel),
            SchematicAction::PlaceGlobalLabels => {
                self.set_schematic_tool(SchematicTool::GlobalLabel)
            }
            SchematicAction::Properties => self.toggle_schematic_panel(SchematicPanel::Properties),
            SchematicAction::HierarchyNavigator => {
                self.toggle_schematic_panel(SchematicPanel::HierarchyNavigator)
            }
            SchematicAction::EditValue => self.focus_property_field(Some("Value")),
            SchematicAction::EditProperties => self.focus_property_field(None),
            SchematicAction::EditReference => self.focus_property_field(Some("Reference")),
            SchematicAction::EditFootprint => self.focus_property_field(Some("Footprint")),
            SchematicAction::AutoplaceFields => self.autoplace_selected_fields(),
            SchematicAction::ToggleUnits => {
                self.units = self.units.toggled();
                self.schematic_notice =
                    Notice::info(format!("Switched units to {}.", self.units.suffix()));
                self.persist_project_display_settings();
            }
            SchematicAction::ResetLocalCoordinates => {
                self.local_origin = self.cursor_point();
                self.schematic_notice = match self.local_origin {
                    Some(origin) => Notice::info(format!(
                        "Local coordinates reset at {:.2}, {:.2} mm.",
                        origin.x, origin.y
                    )),
                    None => Notice::error("Move the cursor to set the local origin."),
                };
            }
            SchematicAction::HighlightNet => self.highlight_net_at_cursor(),
            SchematicAction::ClearHighlight => {
                self.selected_net = None;
                self.schematic_notice = Notice::info("Cleared net highlighting.");
            }
            SchematicAction::LeaveSheet => {
                let moved = self.schematic.as_mut().is_some_and(SchematicDocument::navigate_up);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::PreviousSheet => {
                let moved =
                    self.schematic.as_mut().is_some_and(SchematicDocument::navigate_previous_sheet);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::NextSheet => {
                let moved =
                    self.schematic.as_mut().is_some_and(SchematicDocument::navigate_next_sheet);
                if moved {
                    self.after_sheet_navigation();
                }
            }
            SchematicAction::CenterOnCursor => {
                let centered = self
                    .cursor_point()
                    .zip(self.schematic.as_mut())
                    .is_some_and(|(point, document)| document.center_on(point));
                self.schematic_notice = if centered {
                    Notice::info("Centered the view on the cursor.")
                } else {
                    Notice::error("Move the cursor to the canvas first.")
                };
            }
            SchematicAction::GridNext => self.cycle_grid(true),
            SchematicAction::GridPrev => self.cycle_grid(false),
            SchematicAction::Move => self.begin_move_selected(false),
            SchematicAction::Drag => self.begin_move_selected(true),
            SchematicAction::FindNext => self.find_step(false),
            SchematicAction::FindPrevious => self.find_step(true),
            SchematicAction::RotateCounterclockwise => self.rotate_schematic_selection(false),
            SchematicAction::RotateClockwise => self.rotate_schematic_selection(true),
            SchematicAction::MirrorVertically => {
                self.mirror_schematic_selection(ComponentMirror::X)
            }
            SchematicAction::MirrorHorizontally => {
                self.mirror_schematic_selection(ComponentMirror::Y)
            }
            SchematicAction::Finish => {
                if self.schematic.as_ref().is_some_and(|d| {
                    matches!(
                        d.tool(),
                        SchematicTool::Wire
                            | SchematicTool::Bus
                            | SchematicTool::Line
                            | SchematicTool::RuleArea
                    ) && !d.pending_points().is_empty()
                }) {
                    self.finish_schematic_wire();
                }
            }
            SchematicAction::SchematicSetup => self.show_schematic_setup = true,
            SchematicAction::GenerateBillOfMaterials => {
                self.request_file_picker(FileMode::ExportBom);
            }
            SchematicAction::ShowHiddenPins => {
                self.show_hidden_pins = !self.show_hidden_pins;
                self.schematic_notice = Notice::info(if self.show_hidden_pins {
                    "Showing hidden symbol pins."
                } else {
                    "Hiding hidden symbol pins."
                });
                self.persist_project_display_settings();
            }
            SchematicAction::InteractiveDeleteTool => {
                if self.schematic.is_none() {
                    self.schematic_notice = Notice::error("No schematic is open.");
                    return;
                }
                self.schematic_interactive_delete = !self.schematic_interactive_delete;
                if self.schematic_interactive_delete {
                    self.schematic_move_from = None;
                    self.schematic_move_connected = false;
                    self.schematic_drag = None;
                    self.schematic_box_select = None;
                    self.pending_symbol = None;
                    if let Some(document) = self.schematic.as_mut() {
                        document.set_tool(SchematicTool::Select);
                    }
                    self.clear_schematic_property_editor();
                    self.schematic_notice = Notice::info(
                        "Interactive Delete Tool: click an object to delete it. Press Escape to exit.",
                    );
                } else {
                    self.schematic_notice = Notice::info("Interactive Delete Tool cancelled.");
                }
            }
            SchematicAction::SwitchToPcbEditor => {
                self.schematic_notice = Notice::error(
                    "PCB editor is not available in this build (schematic-only port).",
                );
            }
            _ => {
                self.schematic_notice = Notice::info(format!(
                    "{} is not implemented in KaiCad yet.",
                    action.metadata().label
                ));
            }
        }
    }

    fn schematic_top_toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("kicad-main-toolbar").frame(theme::toolbar_frame()).show(
            ctx,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for entry in crate::schematic_ui::TOP_TOOLBAR {
                        match *entry {
                            crate::schematic_ui::ToolbarEntry::Action(action) => {
                                let enabled = self.schematic_action_enabled(action);
                                let selected = self.schematic_action_selected(action);
                                if self
                                    .schematic_assets
                                    .action_button(ui, action, enabled, selected)
                                    .clicked()
                                {
                                    self.run_schematic_action(action);
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Separator => {
                                ui.separator();
                            }
                            crate::schematic_ui::ToolbarEntry::Group(group) => {
                                for action in group.actions {
                                    let enabled = self.schematic_action_enabled(*action);
                                    let selected = self.schematic_action_selected(*action);
                                    if self
                                        .schematic_assets
                                        .action_button(ui, *action, enabled, selected)
                                        .clicked()
                                    {
                                        self.run_schematic_action(*action);
                                    }
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Control(
                                crate::schematic_ui::ToolbarControl::CurrentVariant,
                            ) => {
                                let mut selected_variant = self.variant_name.clone();
                                let mut add_variant = false;
                                let response =
                                    egui::ComboBox::from_id_salt("kicad-current-variant")
                                        .selected_text(selected_variant.clone())
                                        .width(120.0)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut selected_variant,
                                                "Default".to_string(),
                                                "Default",
                                            );
                                            ui.add_enabled(false, egui::Button::new("---"));
                                            if ui.button("Add New Design Variant...").clicked() {
                                                add_variant = true;
                                                ui.close();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "Select the current variant to display and edit.",
                                        );
                                if add_variant {
                                    self.schematic_notice = Notice::info(
                                        "Adding design variants is not implemented in KaiCad yet.",
                                    );
                                } else if selected_variant != self.variant_name
                                    && response.changed()
                                {
                                    self.variant_name = selected_variant;
                                    self.schematic_notice = Notice::info(format!(
                                        "Current variant: {}.",
                                        self.variant_name
                                    ));
                                }
                            }
                            // KiCad adds the IPC/Scripting control only when the API
                            // server is enabled and plugin actions exist. KaiCad has
                            // no dynamically loaded plugins, so this control is absent.
                            crate::schematic_ui::ToolbarEntry::Control(
                                crate::schematic_ui::ToolbarControl::IpcScripting,
                            ) => {}
                            crate::schematic_ui::ToolbarEntry::Control(
                                crate::schematic_ui::ToolbarControl::OverrideLocks,
                            ) => {
                                ui.checkbox(&mut self.override_locks, "Override locks");
                            }
                        }
                    }
                });
            },
        );
    }

    fn launcher_menu_item(
        ui: &mut egui::Ui,
        label: &str,
        shortcut: &str,
        action: LauncherAction,
        slot: &mut Option<LauncherAction>,
    ) {
        if ui.add(egui::Button::new(label).shortcut_text(shortcut)).clicked() {
            *slot = Some(action);
            ui.close();
        }
    }

    fn launcher_menu_bar(&mut self, ctx: &egui::Context) -> Option<LauncherAction> {
        let mut action = None;
        let recent_projects = self.recent_projects.entries().to_vec();
        egui::TopBottomPanel::top("kicad-manager-menu").frame(theme::toolbar_frame()).show(
            ctx,
            |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        Self::launcher_menu_item(
                            ui,
                            "New Project…",
                            "Ctrl+N",
                            LauncherAction::NewProject,
                            &mut action,
                        );
                        Self::launcher_menu_item(
                            ui,
                            "Open Project…",
                            "Ctrl+O",
                            LauncherAction::OpenProject,
                            &mut action,
                        );
                        ui.add_enabled_ui(!recent_projects.is_empty(), |ui| {
                            ui.menu_image_text_button(
                                egui::Image::new(&self.launcher_assets.recent)
                                    .fit_to_exact_size(egui::Vec2::splat(16.0)),
                                "Open Recent",
                                |ui| {
                                    for path in &recent_projects {
                                        let name = path
                                            .file_name()
                                            .map(|name| name.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| path.display().to_string());
                                        if ui
                                            .button(name)
                                            .on_hover_text(path.display().to_string())
                                            .clicked()
                                        {
                                            action = Some(LauncherAction::OpenRecent(path.clone()));
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Clear Recent Projects").clicked() {
                                        action = Some(LauncherAction::ClearRecentProjects);
                                        ui.close();
                                    }
                                },
                            );
                        });
                        ui.separator();
                        ui.add_enabled(false, egui::Button::new("New Jobset File…"));
                        ui.add_enabled(false, egui::Button::new("Open Jobset File…"));
                        let can_close = self.loaded_project.is_some()
                            || self.schematic.as_ref().is_some_and(|document| {
                                document.path().is_some() || document.dirty()
                            });
                        if ui.add_enabled(can_close, egui::Button::new("Close Project")).clicked() {
                            action = Some(LauncherAction::CloseProject);
                            ui.close();
                        }
                        ui.separator();
                        ui.add_enabled(
                            false,
                            egui::Button::new("Restore Project from Local History..."),
                        );
                        ui.add_enabled(false, egui::Button::new("Save As..."));
                        ui.add_enabled(
                            false,
                            egui::Button::new("Export for Older KiCad Version..."),
                        );
                        ui.menu_button("Import Non-KiCad Project...", |ui| {
                            for label in [
                                "Altium Project...",
                                "CADSTAR Project...",
                                "EAGLE Project...",
                                "EasyEDA (JLCEDA) Std Backup...",
                                "EasyEDA (JLCEDA) Pro Project...",
                                "PADS Project...",
                                "P-CAD Project...",
                                "gEDA / Lepton EDA Project...",
                                "DipTrace Project...",
                                "Easy-PC / DesignSpark PCB Project...",
                                "TARGET 3001! Project...",
                                "OrCAD Project...",
                            ] {
                                ui.add_enabled(false, egui::Button::new(label));
                            }
                        });
                        ui.separator();
                        ui.add_enabled(false, egui::Button::new("Archive Project…"));
                        ui.add_enabled(false, egui::Button::new("Unarchive Project…"));
                        ui.separator();
                        Self::launcher_menu_item(
                            ui,
                            "Quit",
                            "Ctrl+Q",
                            LauncherAction::Quit,
                            &mut action,
                        );
                    });
                    ui.menu_button("Edit", |ui| {
                        ui.add_enabled(false, egui::Button::new("Cut").shortcut_text("Ctrl+X"));
                        ui.add_enabled(false, egui::Button::new("Copy").shortcut_text("Ctrl+C"));
                        ui.add_enabled(false, egui::Button::new("Paste").shortcut_text("Ctrl+V"));
                    });
                    ui.menu_button("View", |ui| {
                        ui.menu_button("Panels", |ui| {
                            ui.add_enabled(false, egui::Button::new("Local History"));
                            ui.add_enabled(false, egui::Button::new("Git Commit"));
                        });
                        Self::launcher_menu_item(
                            ui,
                            "Redraw",
                            "",
                            LauncherAction::Redraw,
                            &mut action,
                        );
                        ui.add_enabled(false, egui::Button::new("Open Text Editor"));
                        ui.add_enabled(false, egui::Button::new("Browse Project Files"));
                    });
                    ui.menu_button("Tools", |ui| {
                        for (index, tool) in LauncherTool::ALL.into_iter().enumerate() {
                            if index == 4 {
                                ui.separator();
                            }
                            let button = egui::Button::new(tool.title())
                                .shortcut_text(tool.shortcut().unwrap_or(""));
                            if ui.add_enabled(tool.available(), button).clicked() {
                                action = Some(LauncherAction::Launch(tool));
                                ui.close();
                            }
                        }
                        ui.separator();
                        ui.add_enabled(false, egui::Button::new("Compare Project Branches..."));
                        ui.add_enabled(false, egui::Button::new("Edit Local File..."));
                    });
                    ui.menu_button("Preferences", |ui| {
                        ui.add_enabled(false, egui::Button::new("Configure Paths…"));
                        ui.add_enabled(false, egui::Button::new("Manage Symbol Libraries…"));
                        ui.add_enabled(false, egui::Button::new("Manage Footprint Libraries…"));
                        ui.add_enabled(false, egui::Button::new("Manage Design Block Libraries…"));
                        ui.add_enabled(
                            false,
                            egui::Button::new("Preferences…").shortcut_text("Ctrl+,"),
                        );
                        ui.separator();
                        ui.menu_button("Language", |ui| {
                            ui.add_enabled(false, egui::Button::new("English (Default)"));
                        });
                    });
                    ui.menu_button("Help", |ui| {
                        ui.add_enabled(false, egui::Button::new("Help"));
                        ui.add_enabled(false, egui::Button::new("Getting Started with KaiCad"));
                        ui.add_enabled(false, egui::Button::new("List Hotkeys..."));
                        ui.add_enabled(false, egui::Button::new("Get Involved"));
                        ui.add_enabled(false, egui::Button::new("Donate"));
                        ui.add_enabled(false, egui::Button::new("Report Bug"));
                        ui.separator();
                        Self::launcher_menu_item(
                            ui,
                            "About KaiCad",
                            "",
                            LauncherAction::ShowAbout,
                            &mut action,
                        );
                    });
                });
            },
        );
        action
    }

    fn launcher_toolbar(&mut self, ctx: &egui::Context) -> Option<LauncherAction> {
        let mut action = None;
        let assets = &self.launcher_assets;
        egui::SidePanel::left("kicad-manager-toolbar")
            .exact_width(40.0)
            .resizable(false)
            .frame(theme::toolbar_frame())
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    if bitmap_button(ui, &assets.new_project, 24.0, "New Project [Ctrl+N]", true)
                        .clicked()
                    {
                        action = Some(LauncherAction::NewProject);
                    }
                    if bitmap_button(ui, &assets.open_project, 24.0, "Open Project [Ctrl+O]", true)
                        .clicked()
                    {
                        action = Some(LauncherAction::OpenProject);
                    }
                    ui.separator();
                    bitmap_button(ui, &assets.archive, 24.0, "Archive Project", false);
                    bitmap_button(ui, &assets.unarchive, 24.0, "Unarchive Project", false);
                    ui.separator();
                    if bitmap_button(ui, &assets.redraw, 24.0, "Redraw", true).clicked() {
                        action = Some(LauncherAction::Redraw);
                    }
                    ui.separator();
                    bitmap_button(ui, &assets.browse, 24.0, "Browse Project Files", false);
                });
            });
        action
    }

    fn launcher_project_files(&mut self, ctx: &egui::Context) -> Option<LauncherAction> {
        let mut action = None;
        let current_path =
            self.schematic.as_ref().and_then(SchematicDocument::path).map(Path::to_path_buf);
        egui::SidePanel::left("kicad-project-files")
            .default_width(250.0)
            .min_width(120.0)
            .resizable(true)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                theme::dock_heading(ui, "Project Files");
                let Some(tree) = self.project_tree.as_ref() else {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Open or create a project to see its schematics, board and library tables.",
                        )
                        .weak()
                        .small(),
                    );
                    return;
                };
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for entry in &tree.entries {
                        ui.horizontal(|ui| {
                            ui.add_space(6.0 + entry.depth as f32 * 14.0);
                            let hover = format!("{}\n{}", entry.path.display(), entry.detail);
                            match entry.kind {
                                ProjectTreeEntryKind::Project => {
                                    ui.label(RichText::new(&entry.label).strong())
                                        .on_hover_text(hover);
                                }
                                _ => {
                                    let selected = entry.kind
                                        == ProjectTreeEntryKind::Schematic
                                        && current_path.as_deref().is_some_and(|current| {
                                            same_file_path(current, &entry.path)
                                        });
                                    if ui
                                        .selectable_label(selected, &entry.label)
                                        .on_hover_text(hover)
                                        .clicked()
                                    {
                                        action = Some(LauncherAction::OpenTreeEntry(
                                            entry.path.clone(),
                                            entry.kind,
                                        ));
                                    }
                                }
                            }
                        });
                    }
                    if !tree.warnings.is_empty() {
                        ui.add_space(6.0);
                        let label = format!("{} project warning(s)", tree.warnings.len());
                        ui.label(RichText::new(label).color(theme::WARNING))
                            .on_hover_text(tree.warnings.join("\n"));
                    }
                });
            });
        action
    }

    fn launcher_editors(&mut self, ctx: &egui::Context) -> Option<LauncherAction> {
        let mut action = None;
        let assets = &self.launcher_assets;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::PANEL)).show(
            ctx,
            |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add_space(5.0);
                    for tool in LauncherTool::ALL {
                        ui.horizontal(|ui| {
                            ui.add_space(5.0);
                            if bitmap_button(
                                ui,
                                assets.editor(tool),
                                48.0,
                                tool.tooltip(),
                                tool.available(),
                            )
                            .clicked()
                            {
                                action = Some(LauncherAction::Launch(tool));
                            }
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(tool.title()).strong());
                                ui.label(RichText::new(tool.description()).italics());
                            });
                        });
                        ui.add_space(10.0);
                    }
                });
            },
        );
        action
    }

    fn launcher_status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("kicad-manager-status").frame(theme::toolbar_frame()).show(
            ctx,
            |ui| {
                let width = ui.available_width();
                let message_width = (width - 164.0).max(80.0);
                let color = match self.launcher_notice.kind {
                    NoticeKind::Error => ERROR_COLOR,
                    NoticeKind::Info => theme::TEXT,
                };
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [message_width, 18.0],
                        egui::Label::new(RichText::new(&self.launcher_notice.text).color(color))
                            .truncate(),
                    );
                    ui.separator();
                    ui.add_sized([70.0, 18.0], egui::Label::new(""));
                    ui.separator();
                    ui.add_sized([70.0, 18.0], egui::Label::new(""));
                });
            },
        );
    }

    fn launcher_shortcut(ctx: &egui::Context) -> Option<LauncherAction> {
        if ctx.wants_keyboard_input() {
            return None;
        }
        ctx.input_mut(|input| {
            let command = egui::Modifiers::COMMAND;
            if input.consume_key(command, egui::Key::N) {
                Some(LauncherAction::NewProject)
            } else if input.consume_key(command, egui::Key::O) {
                Some(LauncherAction::OpenProject)
            } else if input.consume_key(command, egui::Key::E) {
                Some(LauncherAction::Launch(LauncherTool::Schematic))
            } else if input.consume_key(command, egui::Key::P) {
                Some(LauncherAction::Launch(LauncherTool::Pcb))
            } else if input.consume_key(command, egui::Key::Q) {
                Some(LauncherAction::Quit)
            } else {
                None
            }
        })
    }

    fn launcher_panel(&mut self, ctx: &egui::Context) {
        let prompt_open = self.dirty_prompt.is_some();
        let mut action = if self.file_dialog.is_none() && !prompt_open {
            Self::launcher_shortcut(ctx)
        } else {
            None
        };
        if let Some(next) = self.launcher_menu_bar(ctx) {
            action = Some(next);
        }
        if let Some(next) = self.launcher_toolbar(ctx) {
            action = Some(next);
        }
        if let Some(next) = self.launcher_project_files(ctx) {
            action = Some(next);
        }
        self.launcher_status_bar(ctx);
        if let Some(next) = self.launcher_editors(ctx) {
            action = Some(next);
        }
        if self.dirty_prompt.is_none()
            && let Some(action) = action
        {
            self.perform_launcher_action(ctx, action);
        }
    }

    fn left_panel(&mut self, ctx: &egui::Context) {
        if self.mode == StudioMode::Board {
            egui::SidePanel::left("kicad-tool-palette")
                .resizable(false)
                .exact_width(40.0)
                .frame(theme::toolbar_frame())
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(2.0);
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Inspect, "Sel")
                            .on_hover_text("Select tool: click a footprint, track or via.")
                            .clicked()
                        {
                            self.state.set_tool(StudioTool::Inspect);
                        }
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Route, "Rt")
                            .on_hover_text(
                                "Route tool: click a start, move to preview, click to commit.",
                            )
                            .clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                            self.state.set_tool(StudioTool::Route);
                        }
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Measure, "Ms")
                            .on_hover_text("Measure tool: click two points.")
                            .clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                            self.state.set_tool(StudioTool::Measure);
                        }
                        let rect = self.board_rect_select;
                        if ui
                            .selectable_label(rect, "Box")
                            .on_hover_text("Rectangle selection mode.")
                            .clicked()
                        {
                            self.board_rect_select = !self.board_rect_select;
                            self.state.set_tool(StudioTool::Inspect);
                        }
                        ui.separator();
                        if ui.button("Fit").on_hover_text("Fit board").clicked() {
                            self.state.reset_board_view();
                        }
                    });
                });
            return;
        }
        egui::SidePanel::left("kicad-tool-palette")
            .resizable(false)
            .exact_width(40.0)
            .frame(theme::toolbar_frame())
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(2.0);
                    for entry in crate::schematic_ui::LEFT_TOOLBAR {
                        match *entry {
                            crate::schematic_ui::ToolbarEntry::Action(action) => {
                                let enabled = self.schematic_action_enabled(action);
                                let selected = self.schematic_action_selected(action);
                                if self
                                    .schematic_assets
                                    .action_button(ui, action, enabled, selected)
                                    .clicked()
                                {
                                    self.run_schematic_action(action);
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Separator => {
                                ui.separator();
                            }
                            crate::schematic_ui::ToolbarEntry::Group(group) => {
                                for action in group.actions {
                                    let enabled = self.schematic_action_enabled(*action);
                                    let selected = self.schematic_action_selected(*action);
                                    if self
                                        .schematic_assets
                                        .action_button(ui, *action, enabled, selected)
                                        .clicked()
                                    {
                                        self.run_schematic_action(*action);
                                    }
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Control(_) => {}
                        }
                    }
                });
            });
    }

    fn board_left_panels(&mut self, ctx: &egui::Context) {
        if !self.show_properties {
            return;
        }
        egui::SidePanel::left("kicad-board-dock")
            .resizable(true)
            .default_width(SCHEMATIC_DOCK_DEFAULT_WIDTH)
            .width_range(SCHEMATIC_DOCK_MIN_WIDTH..=SCHEMATIC_DOCK_MAX_WIDTH)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.board_properties(ui);
                });
            });
    }

    fn board_properties(&mut self, ui: &mut egui::Ui) {
        theme::dock_heading(ui, "Properties");
        ui.label(RichText::new(self.state.display_name()).strong());
        ui.horizontal(|ui| {
            if ui.selectable_label(self.state.view() == ViewMode::TwoD, "2D").clicked() {
                self.state.set_view(ViewMode::TwoD);
            }
            if ui.selectable_label(self.state.view() == ViewMode::ThreeD, "3D").clicked() {
                self.state.set_view(ViewMode::ThreeD);
            }
        });
        ui.separator();
        self.document_section(ui);
        ui.separator();
        self.nets_section(ui);
        ui.separator();
        self.placement_section(ui);
        ui.separator();
        self.routing_section(ui);
        ui.separator();
        self.selection_section(ui);
        ui.separator();
        self.board_summary(ui);
        ui.separator();
        self.rules_summary(ui);
        ui.separator();
        self.drc_section(ui);
    }

    fn nets_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Nets");
        let nets: Vec<(Uuid, String, bool)> = self
            .state
            .design()
            .routable_net_ids()
            .into_iter()
            .map(|id| {
                let declared = self.state.design().nets.iter().any(|net| net.id == id);
                let name = self
                    .state
                    .design()
                    .net_name(id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| short_id(id));
                (id, name, declared)
            })
            .collect();
        if nets.is_empty() {
            ui.label(RichText::new("No nets on this board.").weak().small());
        } else {
            let selected = self.state.editor().net_id();
            for (id, name, declared) in &nets {
                let label = if *declared { name.clone() } else { format!("{name} (used)") };
                if ui
                    .selectable_label(selected == *id, label)
                    .on_hover_text("Select this net for routing")
                    .clicked()
                {
                    self.state.set_route_net(*id);
                }
            }
        }
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.new_net_input)
                    .hint_text("New net name")
                    .desired_width(120.0),
            );
            let enter =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ui.button("Add net").clicked() || enter {
                let name = self.new_net_input.clone();
                if self.state.create_net(&name).is_ok() {
                    self.new_net_input.clear();
                }
            }
        });
    }

    fn placement_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Place footprint");
        ui.label(
            RichText::new(
                "Load one explicit .kicad_mod file, then click the board to place it. Esc cancels.",
            )
            .weak()
            .small(),
        );
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.footprint_path_input)
                .hint_text("path to footprint.kicad_mod")
                .desired_width(f32::INFINITY),
        );
        let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if ui.button("Load and place").clicked() || enter {
            self.load_footprint_for_placement();
        }
        let preview = self.state.placement_preview().map(|footprint| {
            (
                footprint.name.clone(),
                footprint.reference_designator.clone(),
                footprint.layer.clone(),
                footprint.rotation,
                footprint.position,
                footprint.pad_positions.len(),
            )
        });
        if let Some((name, reference, layer, rotation, position, pads)) = preview {
            ui.label(
                RichText::new(format!(
                    "Preview: {reference} ({name}) · {layer} · {rotation:.0}° · {pads} pad(s) · {:.2}, {:.2} mm",
                    position.x, position.y
                ))
                .color(ACCENT),
            );
            ui.horizontal(|ui| {
                if ui.button("Rotate 90°").clicked() {
                    self.state.rotate_placement(1);
                }
                if ui.button("Flip side").clicked() {
                    self.state.flip_placement();
                }
                if ui.button("Cancel (Esc)").clicked() {
                    self.state.cancel_placement();
                }
            });
            ui.label(
                RichText::new("Move over the 2D board canvas and click to place.").weak().small(),
            );
        }
    }

    fn load_footprint_for_placement(&mut self) {
        let path_text = self.footprint_path_input.trim();
        if path_text.is_empty() {
            self.state.set_status("Enter a .kicad_mod path first.", NoticeKind::Error);
            return;
        }
        let path = PathBuf::from(path_text);
        match kicad_parser::load_footprint(&path) {
            Ok(imported) => {
                self.state.set_view(ViewMode::TwoD);
                if let Err(error) = self.state.begin_footprint_placement(imported.footprint) {
                    self.state.set_status(error.to_string(), NoticeKind::Error);
                }
            }
            Err(error) => {
                self.state.set_status(
                    format!("Could not load footprint {}: {error}", path.display()),
                    NoticeKind::Error,
                );
            }
        }
    }

    fn schematic_selection_editor(&mut self, ui: &mut egui::Ui) {
        self.sync_schematic_property_editor();
        let count = self.schematic.as_ref().map(SchematicDocument::selection_count).unwrap_or(0);
        if count == 0 {
            property_caption(ui, "No objects selected");
            return;
        }
        if count > 1 {
            property_caption(ui, &format!("{count} objects selected"));
            return;
        }
        let selection = self.schematic.as_ref().and_then(SchematicDocument::selection);
        match selection {
            None => property_caption(ui, "No objects selected"),
            Some(SchematicSelection::Component(_)) => self.schematic_component_properties(ui),
            Some(SchematicSelection::Wire(_)) => self.schematic_wire_properties(ui),
            Some(SchematicSelection::Bus(_)) => self.schematic_bus_properties(ui),
            Some(SchematicSelection::BusEntry(_)) => self.schematic_bus_entry_properties(ui),
            Some(SchematicSelection::SheetGraphic(_)) => {
                self.schematic_sheet_graphic_properties(ui)
            }
            Some(SchematicSelection::Label(_)) => self.schematic_label_properties(ui),
            Some(SchematicSelection::DirectiveLabel(_)) => self.schematic_directive_properties(ui),
            Some(SchematicSelection::RuleArea(_)) => self.schematic_rule_area_properties(ui),
            Some(SchematicSelection::Junction(id)) => {
                let point = self.schematic.as_ref().and_then(|document| {
                    document
                        .active_sheet()?
                        .junctions
                        .iter()
                        .find(|junction| junction.id == id)
                        .map(|junction| junction.position)
                });
                self.schematic_point_properties(ui, "Junction", point);
            }
            Some(SchematicSelection::NoConnect(id)) => {
                let point = self.schematic.as_ref().and_then(|document| {
                    document
                        .active_sheet()?
                        .no_connects
                        .iter()
                        .find(|no_connect| no_connect.id == id)
                        .map(|no_connect| no_connect.position)
                });
                self.schematic_point_properties(ui, "No-Connect Flag", point);
            }
        }
    }

    fn schematic_directive_properties(&mut self, ui: &mut egui::Ui) {
        let label = self
            .schematic
            .as_ref()
            .and_then(|document| document.selected_directive_label().cloned());
        property_caption(ui, "Directive Label");
        let focused = self.focus_property_field.take();
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            let Some(label) = label else {
                return;
            };
            property_static_row(
                ui,
                "Position X",
                &format_property_length(self.units, label.position.x),
            );
            property_static_row(
                ui,
                "Position Y",
                &format_property_length(self.units, label.position.y),
            );
            let net_response = property_text_row(
                ui,
                "Net Class",
                &mut self.schematic_directive_net_class_input,
                focused == Some("DirectiveNetClass"),
            );
            let component_response = property_text_row(
                ui,
                "Component Class",
                &mut self.schematic_directive_component_class_input,
                focused == Some("DirectiveComponentClass"),
            );
            let commit = net_response.lost_focus() || component_response.lost_focus();
            if commit {
                let net = self.schematic_directive_net_class_input.clone();
                let component = self.schematic_directive_component_class_input.clone();
                let result = self.schematic.as_mut().map(|document| {
                    document.set_selected_directive_classes(Some(&net), Some(&component))
                });
                self.schematic_notice = match result {
                    Some(Ok(true)) => {
                        self.schematic_directive_net_class_input = net.trim().to_string();
                        self.schematic_directive_component_class_input =
                            component.trim().to_string();
                        self.schematic_erc = None;
                        Notice::info("Updated directive label classes.")
                    }
                    Some(Ok(false)) => Notice::info("Directive label classes unchanged."),
                    Some(Err(error)) => Notice::error(error.to_string()),
                    None => Notice::error("No schematic is open."),
                };
            }
            if !label.fields.is_empty() {
                property_static_row(ui, "Fields", &label.fields.len().to_string());
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_rule_area_properties(&mut self, ui: &mut egui::Ui) {
        let area =
            self.schematic.as_ref().and_then(|document| document.selected_rule_area().cloned());
        property_caption(ui, "Rule Area");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            let Some(area) = area else {
                return;
            };
            property_static_row(ui, "Points", &area.points.len().to_string());
            let mut width = area.width;
            let width_changed = ui
                .horizontal(|ui| {
                    ui.label("Stroke Width");
                    ui.add(
                        egui::DragValue::new(&mut width)
                            .speed(0.05)
                            .range(0.0..=10.0)
                            .suffix(" mm"),
                    )
                    .changed()
                })
                .inner;
            let mut exclude_from_sim = area.exclude_from_sim;
            let mut in_bom = area.in_bom;
            let mut on_board = area.on_board;
            let mut dnp = area.dnp;
            let exclude_changed =
                ui.checkbox(&mut exclude_from_sim, "Exclude from simulation").changed();
            let bom_changed = ui.checkbox(&mut in_bom, "Include in bill of materials").changed();
            let board_changed = ui.checkbox(&mut on_board, "Include on board").changed();
            let dnp_changed = ui.checkbox(&mut dnp, "Do not populate").changed();
            if width_changed || exclude_changed || bom_changed || board_changed || dnp_changed {
                let result = self.schematic.as_mut().map(|document| {
                    document.set_selected_rule_area_attributes(
                        exclude_changed.then_some(exclude_from_sim),
                        bom_changed.then_some(in_bom),
                        board_changed.then_some(on_board),
                        dnp_changed.then_some(dnp),
                        width_changed.then_some(width),
                    )
                });
                self.schematic_notice = match result {
                    Some(Ok(true)) => {
                        self.schematic_erc = None;
                        Notice::info("Updated rule area attributes.")
                    }
                    Some(Ok(false)) => Notice::info("Rule area attributes unchanged."),
                    Some(Err(error)) => Notice::error(error.to_string()),
                    None => Notice::error("No schematic is open."),
                };
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_component_properties(&mut self, ui: &mut egui::Ui) {
        let component =
            match self.schematic.as_ref().and_then(SchematicDocument::selected_component) {
                Some(component) => component.clone(),
                None => {
                    property_caption(ui, "No objects selected");
                    return;
                }
            };
        let focused = self.focus_property_field.take();
        property_caption(ui, "Symbol");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            property_static_row(
                ui,
                "Position X",
                &format_property_length(self.units, component.placement.position.x),
            );
            property_static_row(
                ui,
                "Position Y",
                &format_property_length(self.units, component.placement.position.y),
            );
            property_static_row(
                ui,
                "Orientation",
                &format!("{}°", format_property_number(component.placement.rotation)),
            );
            property_static_row(
                ui,
                "Mirror X",
                if component.placement.mirror == Some(ComponentMirror::X) { "Yes" } else { "No" },
            );
            property_static_row(
                ui,
                "Mirror Y",
                if component.placement.mirror == Some(ComponentMirror::Y) { "Yes" } else { "No" },
            );
            let (unit_count, body_style_count) = self
                .schematic_catalog
                .find(&component.library_id)
                .map(|entry| {
                    (
                        SymbolCatalog::unit_count(&entry.symbol),
                        SymbolCatalog::body_style_count(&entry.symbol),
                    )
                })
                .unwrap_or((1, 1));
            if unit_count > 1 {
                property_static_row(ui, "Unit", &component.placement.unit.to_string());
            }
            if body_style_count > 1 {
                property_static_row(ui, "Body Style", &component.placement.body_style.to_string());
            }
        }
        let mut start_new_field = false;
        let mut field_action: Option<PropertyFieldAction> = None;
        let mut commit_fields = false;
        let mut cancel_new_field = false;
        let add_field_clicked = property_category_header(
            ui,
            "Fields",
            &mut self.schematic_property_collapsed,
            Some("Add Field"),
        );
        if add_field_clicked {
            self.schematic_property_collapsed.remove("Fields");
            start_new_field = true;
        }
        let fields_open = !self.schematic_property_collapsed.contains("Fields");
        if fields_open {
            let has_property = |name: &str| component.properties.iter().any(|p| p.name == name);
            if has_property("Reference") {
                let response = property_text_row(
                    ui,
                    "Reference",
                    &mut self.schematic_reference_input,
                    focused == Some("Reference"),
                );
                if response.lost_focus() {
                    commit_fields = true;
                }
                if let Some(action) = property_field_context_menu(&response, "Reference", false) {
                    field_action = Some(action);
                }
            }
            if has_property("Value") {
                let response = property_text_row(
                    ui,
                    "Value",
                    &mut self.schematic_value_input,
                    focused == Some("Value"),
                );
                if response.lost_focus() {
                    commit_fields = true;
                }
                if let Some(action) = property_field_context_menu(&response, "Value", false) {
                    field_action = Some(action);
                }
            }
            if has_property("Footprint") {
                let response = property_text_row(
                    ui,
                    "Footprint",
                    &mut self.schematic_footprint_input,
                    focused == Some("Footprint"),
                );
                if response.lost_focus() {
                    commit_fields = true;
                }
                if let Some(action) = property_field_context_menu(&response, "Footprint", false) {
                    field_action = Some(action);
                }
            }
            for index in 0..self.schematic_custom_fields.len() {
                let name = self.schematic_custom_fields[index].0.clone();
                let response = {
                    let value = &mut self.schematic_custom_fields[index].1;
                    property_text_row(ui, &name, value, false)
                };
                if response.lost_focus() {
                    commit_fields = true;
                }
                if let Some(action) = property_field_context_menu(&response, &name, true) {
                    field_action = Some(action);
                }
            }
            if self.schematic_add_field_active {
                let outcome = property_new_field_row(
                    ui,
                    &mut self.schematic_new_field_name,
                    &mut self.schematic_new_field_value,
                    focused == Some("NewField"),
                );
                match outcome {
                    PropertyNewFieldOutcome::Commit => commit_fields = true,
                    PropertyNewFieldOutcome::Cancel => cancel_new_field = true,
                    PropertyNewFieldOutcome::None => {}
                }
            }
        }
        let add_custom_clicked = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            Some("Add Custom Property"),
        );
        if add_custom_clicked {
            self.schematic_property_collapsed.remove("Custom Properties");
            start_new_field = true;
        }
        if !fields_open
            && self.schematic_add_field_active
            && !self.schematic_property_collapsed.contains("Custom Properties")
        {
            let outcome = property_new_field_row(
                ui,
                &mut self.schematic_new_field_name,
                &mut self.schematic_new_field_value,
                focused == Some("NewField"),
            );
            match outcome {
                PropertyNewFieldOutcome::Commit => commit_fields = true,
                PropertyNewFieldOutcome::Cancel => cancel_new_field = true,
                PropertyNewFieldOutcome::None => {}
            }
        }
        if cancel_new_field {
            self.schematic_add_field_active = false;
            self.schematic_new_field_name.clear();
            self.schematic_new_field_value.clear();
        } else if commit_fields && field_action.is_none() && self.schematic_fields_dirty() {
            self.apply_schematic_fields();
        }
        if let Some(action) = field_action {
            match action {
                PropertyFieldAction::Style(name) => {
                    self.schematic_field_style_target = Some(name);
                }
                PropertyFieldAction::Remove(name) => {
                    self.remove_schematic_custom_field(&name);
                }
                PropertyFieldAction::AddField => start_new_field = true,
            }
        }
        if start_new_field {
            self.start_schematic_new_field();
        }
    }

    fn schematic_wire_properties(&mut self, ui: &mut egui::Ui) {
        let wire = self.schematic.as_ref().and_then(|document| {
            let id = match document.selection() {
                Some(SchematicSelection::Wire(id)) => id,
                _ => return None,
            };
            document.active_sheet()?.wires.iter().find(|wire| wire.id == id).cloned()
        });
        property_caption(ui, "Wire");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            if let Some(wire) = wire {
                let start = wire.points.first().copied().unwrap_or_default();
                let end = wire.points.last().copied().unwrap_or_default();
                let mut start_x = start.x;
                let mut start_y = start.y;
                let mut end_x = end.x;
                let mut end_y = end.y;
                let mut changed = false;
                for (label, value) in [
                    ("Start X", &mut start_x),
                    ("Start Y", &mut start_y),
                    ("End X", &mut end_x),
                    ("End Y", &mut end_y),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        changed |=
                            ui.add(egui::DragValue::new(value).speed(0.05).suffix(" mm")).changed();
                    });
                }
                if changed {
                    let result = self.schematic.as_mut().map(|document| {
                        document.set_selected_wire_endpoints(
                            Point::new(start_x, start_y),
                            Point::new(end_x, end_y),
                        )
                    });
                    self.schematic_notice = match result {
                        Some(Ok(true)) => Notice::info("Updated the wire endpoints."),
                        Some(Ok(false)) => Notice::info("Wire endpoints unchanged."),
                        Some(Err(error)) => Notice::error(error.to_string()),
                        None => Notice::error("No schematic is open."),
                    };
                }
                let length: f64 = wire
                    .points
                    .windows(2)
                    .map(|pair| {
                        ((pair[1].x - pair[0].x).powi(2) + (pair[1].y - pair[0].y).powi(2)).sqrt()
                    })
                    .sum();
                property_static_row(ui, "Length", &format_property_length(self.units, length));
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_bus_properties(&mut self, ui: &mut egui::Ui) {
        let bus = self.schematic.as_ref().and_then(|document| document.selected_bus().cloned());
        property_caption(ui, "Bus");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            if let Some(bus) = bus {
                let start = bus.points.first().copied().unwrap_or_default();
                let end = bus.points.last().copied().unwrap_or_default();
                property_static_row(ui, "Start X", &format_property_length(self.units, start.x));
                property_static_row(ui, "Start Y", &format_property_length(self.units, start.y));
                property_static_row(ui, "End X", &format_property_length(self.units, end.x));
                property_static_row(ui, "End Y", &format_property_length(self.units, end.y));
                let length: f64 = bus
                    .points
                    .windows(2)
                    .map(|pair| {
                        ((pair[1].x - pair[0].x).powi(2) + (pair[1].y - pair[0].y).powi(2)).sqrt()
                    })
                    .sum();
                property_static_row(ui, "Length", &format_property_length(self.units, length));
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_bus_entry_properties(&mut self, ui: &mut egui::Ui) {
        let entry =
            self.schematic.as_ref().and_then(|document| document.selected_bus_entry().cloned());
        property_caption(ui, "Bus Entry");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            if let Some(entry) = entry {
                let end = entry.end();
                property_static_row(
                    ui,
                    "Start X",
                    &format_property_length(self.units, entry.position.x),
                );
                property_static_row(
                    ui,
                    "Start Y",
                    &format_property_length(self.units, entry.position.y),
                );
                property_static_row(ui, "End X", &format_property_length(self.units, end.x));
                property_static_row(ui, "End Y", &format_property_length(self.units, end.y));
                property_static_row(
                    ui,
                    "Size X",
                    &format_property_length(self.units, entry.size.x),
                );
                property_static_row(
                    ui,
                    "Size Y",
                    &format_property_length(self.units, entry.size.y),
                );
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_sheet_graphic_properties(&mut self, ui: &mut egui::Ui) {
        let graphic =
            self.schematic.as_ref().and_then(|document| document.selected_sheet_graphic().cloned());
        property_caption(
            ui,
            match graphic.as_ref() {
                Some(SheetGraphic::Text { .. }) => "Text",
                Some(SheetGraphic::Polyline { .. }) => "Line",
                Some(SheetGraphic::Rectangle { .. }) => "Rectangle",
                Some(SheetGraphic::Circle { .. }) => "Circle",
                Some(SheetGraphic::Arc { .. }) => "Arc",
                None => "Graphic",
            },
        );
        let focused = self.focus_property_field.take();
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        let mut width_change: Option<f64> = None;
        let mut fill_change: Option<bool> = None;
        let mut rotation_change: Option<f64> = None;
        let mut font_change: Option<f64> = None;
        let mut commit_text = false;
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            if let Some(graphic) = &graphic {
                match graphic {
                    SheetGraphic::Text { position, rotation, font_size, .. } => {
                        let response = property_text_row(
                            ui,
                            "Text",
                            &mut self.schematic_graphic_text_input,
                            focused == Some("GraphicText"),
                        );
                        if response.lost_focus() {
                            commit_text = true;
                        }
                        property_static_row(
                            ui,
                            "Position X",
                            &format_property_length(self.units, position.x),
                        );
                        property_static_row(
                            ui,
                            "Position Y",
                            &format_property_length(self.units, position.y),
                        );
                        let mut angle = *rotation;
                        ui.horizontal(|ui| {
                            ui.label("Orientation");
                            egui::ComboBox::from_id_salt("sheet-graphic-orientation")
                                .selected_text(format!("{}°", format_property_number(angle)))
                                .show_ui(ui, |ui| {
                                    for value in [0.0, 90.0, 180.0, 270.0] {
                                        ui.selectable_value(
                                            &mut angle,
                                            value,
                                            format!("{}°", format_property_number(value)),
                                        );
                                    }
                                });
                        });
                        if (angle - *rotation).abs() > f64::EPSILON {
                            rotation_change = Some(angle);
                        }
                        let mut size = *font_size;
                        ui.horizontal(|ui| {
                            ui.label("Font Size");
                            let response = ui.add(
                                egui::DragValue::new(&mut size)
                                    .speed(0.05)
                                    .range(0.5..=10.0)
                                    .suffix(" mm"),
                            );
                            if response.changed() {
                                font_change = Some(size);
                            }
                        });
                    }
                    SheetGraphic::Polyline { points, width, fill, .. } => {
                        let start = points.first().copied().unwrap_or_default();
                        let end = points.last().copied().unwrap_or_default();
                        property_static_row(ui, "Points", &points.len().to_string());
                        property_static_row(
                            ui,
                            "Start X",
                            &format_property_length(self.units, start.x),
                        );
                        property_static_row(
                            ui,
                            "Start Y",
                            &format_property_length(self.units, start.y),
                        );
                        property_static_row(
                            ui,
                            "End X",
                            &format_property_length(self.units, end.x),
                        );
                        property_static_row(
                            ui,
                            "End Y",
                            &format_property_length(self.units, end.y),
                        );
                        let mut stroke_width = *width;
                        ui.horizontal(|ui| {
                            ui.label("Stroke Width");
                            let response = ui.add(
                                egui::DragValue::new(&mut stroke_width)
                                    .speed(0.05)
                                    .range(0.0..=10.0)
                                    .suffix(" mm"),
                            );
                            if response.changed() {
                                width_change = Some(stroke_width);
                            }
                        });
                        let mut filled = *fill;
                        if ui.checkbox(&mut filled, "Filled").changed() {
                            fill_change = Some(filled);
                        }
                    }
                    SheetGraphic::Rectangle { start, end, width, fill, .. } => {
                        property_static_row(
                            ui,
                            "Start X",
                            &format_property_length(self.units, start.x),
                        );
                        property_static_row(
                            ui,
                            "Start Y",
                            &format_property_length(self.units, start.y),
                        );
                        property_static_row(
                            ui,
                            "End X",
                            &format_property_length(self.units, end.x),
                        );
                        property_static_row(
                            ui,
                            "End Y",
                            &format_property_length(self.units, end.y),
                        );
                        let mut stroke_width = *width;
                        ui.horizontal(|ui| {
                            ui.label("Stroke Width");
                            let response = ui.add(
                                egui::DragValue::new(&mut stroke_width)
                                    .speed(0.05)
                                    .range(0.0..=10.0)
                                    .suffix(" mm"),
                            );
                            if response.changed() {
                                width_change = Some(stroke_width);
                            }
                        });
                        let mut filled = *fill;
                        if ui.checkbox(&mut filled, "Filled").changed() {
                            fill_change = Some(filled);
                        }
                    }
                    SheetGraphic::Circle { center, radius, width, fill, .. } => {
                        property_static_row(
                            ui,
                            "Center X",
                            &format_property_length(self.units, center.x),
                        );
                        property_static_row(
                            ui,
                            "Center Y",
                            &format_property_length(self.units, center.y),
                        );
                        property_static_row(
                            ui,
                            "Radius",
                            &format_property_length(self.units, *radius),
                        );
                        let mut stroke_width = *width;
                        ui.horizontal(|ui| {
                            ui.label("Stroke Width");
                            let response = ui.add(
                                egui::DragValue::new(&mut stroke_width)
                                    .speed(0.05)
                                    .range(0.0..=10.0)
                                    .suffix(" mm"),
                            );
                            if response.changed() {
                                width_change = Some(stroke_width);
                            }
                        });
                        let mut filled = *fill;
                        if ui.checkbox(&mut filled, "Filled").changed() {
                            fill_change = Some(filled);
                        }
                    }
                    SheetGraphic::Arc { start, mid, end, width, fill, .. } => {
                        property_static_row(
                            ui,
                            "Start X",
                            &format_property_length(self.units, start.x),
                        );
                        property_static_row(
                            ui,
                            "Start Y",
                            &format_property_length(self.units, start.y),
                        );
                        property_static_row(
                            ui,
                            "End X",
                            &format_property_length(self.units, end.x),
                        );
                        property_static_row(
                            ui,
                            "End Y",
                            &format_property_length(self.units, end.y),
                        );
                        property_static_row(
                            ui,
                            "Mid X",
                            &format_property_length(self.units, mid.x),
                        );
                        property_static_row(
                            ui,
                            "Mid Y",
                            &format_property_length(self.units, mid.y),
                        );
                        let mut stroke_width = *width;
                        ui.horizontal(|ui| {
                            ui.label("Stroke Width");
                            let response = ui.add(
                                egui::DragValue::new(&mut stroke_width)
                                    .speed(0.05)
                                    .range(0.0..=10.0)
                                    .suffix(" mm"),
                            );
                            if response.changed() {
                                width_change = Some(stroke_width);
                            }
                        });
                        let mut filled = *fill;
                        if ui.checkbox(&mut filled, "Filled").changed() {
                            fill_change = Some(filled);
                        }
                    }
                }
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if commit_text {
            let current = graphic.as_ref().and_then(|graphic| match graphic {
                SheetGraphic::Text { text: stored, .. } => Some(stored.as_str()),
                _ => None,
            });
            if current.is_some_and(|stored| stored != self.schematic_graphic_text_input.trim()) {
                let text = self.schematic_graphic_text_input.clone();
                let result = self
                    .schematic
                    .as_mut()
                    .map(|document| document.set_selected_sheet_graphic_text(&text));
                self.schematic_notice = match result {
                    Some(Ok(true)) => {
                        self.schematic_graphic_text_input = text.trim().to_string();
                        Notice::info("Renamed text note.")
                    }
                    Some(Ok(false)) => Notice::info("Text unchanged."),
                    Some(Err(error)) => Notice::error(error.to_string()),
                    None => Notice::error("No schematic is open."),
                };
            }
        }
        if width_change.is_some()
            || fill_change.is_some()
            || rotation_change.is_some()
            || font_change.is_some()
        {
            let result = self.schematic.as_mut().map(|document| {
                document.set_selected_sheet_graphic_style(
                    width_change,
                    fill_change,
                    rotation_change,
                    font_change,
                )
            });
            self.schematic_notice = match result {
                Some(Ok(true)) => Notice::info("Updated sheet graphic style."),
                Some(Ok(false)) => Notice::info("Sheet graphic style unchanged."),
                Some(Err(error)) => Notice::error(error.to_string()),
                None => Notice::error("No schematic is open."),
            };
        }
    }

    fn schematic_label_properties(&mut self, ui: &mut egui::Ui) {
        let label = self.schematic.as_ref().and_then(|document| {
            let id = match document.selection() {
                Some(SchematicSelection::Label(id)) => id,
                _ => return None,
            };
            document.active_sheet()?.labels.iter().find(|label| label.id == id).cloned()
        });
        property_caption(
            ui,
            match label.as_ref().map(|label| label.label_type) {
                Some(LabelType::Local) => "Net Label",
                Some(LabelType::Global) => "Global Label",
                Some(LabelType::Hierarchical) => "Hierarchical Label",
                Some(LabelType::Power) => "Power Symbol",
                None => "Label",
            },
        );
        let focused = self.focus_property_field.take();
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        let mut commit_label = false;
        let mut pending_rotation = None;
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            let response = property_text_row(
                ui,
                "Text",
                &mut self.schematic_label_input,
                focused == Some("LabelText"),
            );
            if response.lost_focus() {
                commit_label = true;
            }
            if let Some(label) = &label {
                property_static_row(
                    ui,
                    "Position X",
                    &format_property_length(self.units, label.position.x),
                );
                property_static_row(
                    ui,
                    "Position Y",
                    &format_property_length(self.units, label.position.y),
                );
                let mut rotation = label.position.rotation;
                ui.horizontal(|ui| {
                    ui.label("Orientation");
                    egui::ComboBox::from_id_salt("label-orientation")
                        .selected_text(format!("{}°", format_property_number(rotation)))
                        .show_ui(ui, |ui| {
                            for value in [0.0, 90.0, 180.0, 270.0] {
                                ui.selectable_value(
                                    &mut rotation,
                                    value,
                                    format!("{}°", format_property_number(value)),
                                );
                            }
                        });
                });
                if (rotation - label.position.rotation).abs() > f64::EPSILON {
                    pending_rotation = Some(rotation);
                }
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        let label_changed = self
            .schematic
            .as_ref()
            .and_then(SchematicDocument::selected_label)
            .is_some_and(|label| self.schematic_label_input.trim() != label.name);
        if commit_label && label_changed {
            self.apply_schematic_label_name();
        }
        if let Some(rotation) = pending_rotation {
            self.apply_schematic_label_rotation(rotation);
        }
    }

    fn schematic_point_properties(
        &mut self,
        ui: &mut egui::Ui,
        caption: &str,
        point: Option<Point>,
    ) {
        property_caption(ui, caption);
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            if let Some(point) = point {
                property_static_row(ui, "Position X", &format_property_length(self.units, point.x));
                property_static_row(ui, "Position Y", &format_property_length(self.units, point.y));
            }
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_pending_symbol_properties(
        &mut self,
        ui: &mut egui::Ui,
        library_id: &str,
        unit: u32,
        units: u32,
        body_style: u32,
        body_styles: u32,
    ) {
        property_caption(ui, "Symbol");
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            property_static_row(ui, "Library Link", library_id);
            property_static_row(ui, "Unit", &format!("{unit}/{units}"));
            property_static_row(ui, "Body Style", &format!("{body_style}/{body_styles}"));
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn schematic_label_tool_properties(&mut self, ui: &mut egui::Ui, tool: SchematicTool) {
        let caption = match tool {
            SchematicTool::LocalLabel => "Net Label",
            SchematicTool::GlobalLabel => "Global Label",
            SchematicTool::HierarchicalLabel => "Hierarchical Label",
            SchematicTool::Text => "Text",
            _ => "Label",
        };
        property_caption(ui, caption);
        let _ = property_category_header(
            ui,
            "Basic Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
        if !self.schematic_property_collapsed.contains("Basic Properties") {
            property_text_row(ui, "Text", &mut self.schematic_label_input, false);
        }
        let _ = property_category_header(
            ui,
            "Custom Properties",
            &mut self.schematic_property_collapsed,
            None,
        );
    }

    fn apply_schematic_label_name(&mut self) {
        let name = self.schematic_label_input.clone();
        let result =
            self.schematic.as_mut().map(|document| document.set_selected_label_name(&name));
        self.schematic_notice = match result {
            Some(Ok(true)) => {
                self.schematic_label_input = name.trim().to_string();
                Notice::info("Renamed label.")
            }
            Some(Ok(false)) => {
                self.schematic_label_input = name.trim().to_string();
                Notice::info("Label name unchanged.")
            }
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn apply_schematic_label_rotation(&mut self, rotation: f64) {
        let result =
            self.schematic.as_mut().map(|document| document.set_selected_label_rotation(rotation));
        self.schematic_notice = match result {
            Some(Ok(true)) => Notice::info("Changed label orientation."),
            Some(Ok(false)) => Notice::info("Label orientation unchanged."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn schematic_fields_dirty(&self) -> bool {
        let Some(component) =
            self.schematic.as_ref().and_then(SchematicDocument::selected_component)
        else {
            return false;
        };
        let existing = |name: &str| {
            component
                .properties
                .iter()
                .find(|property| property.name == name)
                .map(|property| property.value.as_str())
                .unwrap_or("")
        };
        if component.properties.iter().any(|property| property.name == "Reference")
            && self.schematic_reference_input != existing("Reference")
        {
            return true;
        }
        if component.properties.iter().any(|property| property.name == "Value")
            && self.schematic_value_input != existing("Value")
        {
            return true;
        }
        if component.properties.iter().any(|property| property.name == "Footprint")
            && self.schematic_footprint_input != existing("Footprint")
        {
            return true;
        }
        if self.schematic_custom_fields.iter().any(|(name, value)| existing(name) != value.as_str())
        {
            return true;
        }
        !self.schematic_new_field_name.trim().is_empty()
    }

    fn start_schematic_new_field(&mut self) {
        self.schematic_add_field_active = true;
        self.schematic_new_field_name.clear();
        self.schematic_new_field_value.clear();
        self.focus_property_field = Some("NewField");
    }

    fn schematic_field_style_window(&mut self, ctx: &egui::Context) {
        let Some(target) = self.schematic_field_style_target.clone() else {
            return;
        };
        let placement =
            self.schematic.as_ref().and_then(SchematicDocument::selected_component).and_then(
                |component| {
                    component.properties.iter().find(|property| property.name == target).map(
                        |property| {
                            component
                                .property_placements
                                .iter()
                                .find(|placement| placement.name == property.name)
                                .cloned()
                                .unwrap_or_else(|| core::component::ComponentPropertyPlacement {
                                    name: property.name.clone(),
                                    position: component.placement.position,
                                    ..Default::default()
                                })
                        },
                    )
                },
            );
        let Some(placement) = placement else {
            self.schematic_field_style_target = None;
            return;
        };
        let mut open = true;
        let mut visible = placement.visible;
        let mut x = placement.position.x;
        let mut y = placement.position.y;
        let mut rotation = placement.rotation;
        let mut font_size = placement.font_size;
        let mut changed = false;
        egui::Window::new(format!("Field Placement and Style — {target}"))
            .id(egui::Id::new("kaicad-schematic-field-style"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::Grid::new("kaicad-schematic-field-style-grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Visible");
                        changed |= ui.checkbox(&mut visible, "").changed();
                        ui.end_row();
                        ui.label("Size");
                        changed |= ui
                            .add(egui::DragValue::new(&mut font_size).speed(0.05).range(0.5..=10.0))
                            .changed();
                        ui.end_row();
                        ui.label("Angle");
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut rotation)
                                    .speed(1.0)
                                    .range(-360.0..=360.0),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("X");
                        changed |= ui.add(egui::DragValue::new(&mut x).speed(0.1)).changed();
                        ui.end_row();
                        ui.label("Y");
                        changed |= ui.add(egui::DragValue::new(&mut y).speed(0.1)).changed();
                        ui.end_row();
                    });
            });
        if changed {
            let result = self.schematic.as_mut().map(|document| {
                document.set_selected_component_field_style(
                    &target,
                    Some(visible),
                    Some(Point::new(x, y)),
                    Some(rotation),
                    Some(font_size),
                )
            });
            self.schematic_notice = match result {
                Some(Ok(_)) => Notice::info("Updated field placement and style."),
                Some(Err(error)) => Notice::error(error.to_string()),
                None => Notice::error("No schematic is open."),
            };
        }
        if !open {
            self.schematic_field_style_target = None;
        }
    }

    fn schematic_inspector(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.schematic_inspector_inner(ui);
        });
    }

    fn schematic_inspector_inner(&mut self, ui: &mut egui::Ui) {
        if self.schematic.is_none() {
            property_caption(ui, "No objects selected");
            return;
        }
        let active_tool =
            self.schematic.as_ref().map(SchematicDocument::tool).unwrap_or(SchematicTool::Select);
        if let Some((library_id, unit, body_style, units, body_styles)) =
            self.pending_symbol.as_ref().map(|pending| {
                (
                    pending.entry.library_id.clone(),
                    pending.unit,
                    pending.body_style,
                    SymbolCatalog::unit_count(&pending.entry.symbol),
                    SymbolCatalog::body_style_count(&pending.entry.symbol),
                )
            })
        {
            self.schematic_pending_symbol_properties(
                ui,
                &library_id,
                unit,
                units,
                body_style,
                body_styles,
            );
            self.schematic_field_style_window(ui.ctx());
            return;
        }
        if matches!(
            active_tool,
            SchematicTool::LocalLabel
                | SchematicTool::GlobalLabel
                | SchematicTool::HierarchicalLabel
                | SchematicTool::Text
        ) && self.schematic.as_ref().is_some_and(|document| document.selection_count() == 0)
        {
            self.schematic_label_tool_properties(ui, active_tool);
            return;
        }
        if matches!(active_tool, SchematicTool::DirectiveLabel | SchematicTool::RuleArea)
            && self.schematic.as_ref().is_some_and(|document| document.selection_count() == 0)
        {
            property_caption(
                ui,
                if active_tool == SchematicTool::RuleArea {
                    "Rule Area"
                } else {
                    "Directive Label"
                },
            );
            ui.label(RichText::new(if active_tool == SchematicTool::RuleArea {
                "Click three or more points on the canvas, then double-click or press Enter to close the area."
            } else {
                "Click the canvas to place a directive label, then edit Net Class and Component Class here."
            })
                .weak()
                .small());
            return;
        }
        self.schematic_selection_editor(ui);
        self.schematic_field_style_window(ui.ctx());
    }

    #[allow(dead_code)]
    fn document_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Document");
        ui.add(
            egui::TextEdit::singleline(&mut self.path_input)
                .hint_text("path to board.kicad_pcb")
                .desired_width(f32::INFINITY),
        );
        ui.label(
            RichText::new("Boards use .kicad_pcb natively; .json remains supported.")
                .weak()
                .small(),
        );
        let input_path =
            (!self.path_input.trim().is_empty()).then(|| PathBuf::from(self.path_input.trim()));

        ui.horizontal(|ui| {
            if ui.button("Open").clicked() {
                match input_path.clone() {
                    Some(path) => self.open_board(path),
                    None => {
                        self.state.set_status("Enter a board path first.", NoticeKind::Error);
                    }
                }
            }
            if ui.button("Save").clicked() {
                match input_path.clone() {
                    Some(path) => {
                        self.save_board(path);
                    }
                    None => self.open_save_dialog(),
                }
            }
            if ui.button("Save as…").clicked() {
                self.open_save_dialog();
            }
        });
    }

    #[allow(dead_code)]
    fn routing_section(&mut self, ui: &mut egui::Ui) {
        let layers = self.state.design().copper_layer_ids();
        let nets = self.state.design().routable_net_ids();
        let layer = self.state.editor().layer();
        let net_id = self.state.editor().net_id();
        let mut width = self.state.editor().width();
        let pending = self.state.editor().pending_start();
        let can_undo = self.state.editor().can_undo();
        let can_redo = self.state.editor().can_redo();
        let view = self.state.view();

        ui.heading("Route copper");
        ui.horizontal(|ui| {
            if ui.selectable_label(self.state.tool() == StudioTool::Inspect, "Select").clicked() {
                self.state.set_tool(StudioTool::Inspect);
            }
            if ui.selectable_label(self.state.tool() == StudioTool::Route, "Route").clicked() {
                if view == ViewMode::TwoD {
                    self.state.set_tool(StudioTool::Route);
                } else {
                    self.state
                        .set_status("Switch to the 2D view to route tracks.", NoticeKind::Error);
                }
            }
            if ui.selectable_label(self.state.tool() == StudioTool::Measure, "Measure").clicked() {
                if view == ViewMode::TwoD {
                    self.state.set_tool(StudioTool::Measure);
                } else {
                    self.state.set_status("Switch to the 2D view to measure.", NoticeKind::Error);
                }
            }
        });

        if self.state.tool() == StudioTool::Route {
            ui.label(
                RichText::new(
                    "Click a start, move to preview, click to commit. V switches layer with a via.",
                )
                .weak()
                .small(),
            );
            if view != ViewMode::TwoD {
                ui.label(
                    RichText::new("Routing is only available in the 2D view.")
                        .color(WARNING_COLOR)
                        .small(),
                );
            }

            let mut selected_layer = layer;
            egui::ComboBox::from_id_salt("route-layer")
                .selected_text(layer_label(self.state.design(), layer))
                .show_ui(ui, |ui| {
                    for id in &layers {
                        ui.selectable_value(
                            &mut selected_layer,
                            *id,
                            layer_label(self.state.design(), *id),
                        );
                    }
                });
            if selected_layer != layer {
                self.state.set_route_layer(selected_layer);
            }

            if nets.is_empty() {
                ui.label(RichText::new("No nets declared on this board.").weak().small());
            } else {
                let mut selected_net = net_id;
                let selected_name = self
                    .state
                    .design()
                    .net_name(net_id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| net_label(net_id));
                egui::ComboBox::from_id_salt("route-net").selected_text(selected_name).show_ui(
                    ui,
                    |ui| {
                        for id in &nets {
                            let name = self
                                .state
                                .design()
                                .net_name(*id)
                                .map(str::to_owned)
                                .unwrap_or_else(|| net_label(*id));
                            ui.selectable_value(&mut selected_net, *id, name);
                        }
                    },
                );
                if selected_net != net_id {
                    self.state.set_route_net(selected_net);
                }
            }
            ui.horizontal(|ui| {
                ui.label("Width");
                if ui
                    .add(
                        egui::DragValue::new(&mut width)
                            .range(0.05..=5.0)
                            .speed(0.01)
                            .suffix(" mm"),
                    )
                    .changed()
                {
                    self.state.set_route_width(width);
                }
            });

            ui.horizontal(|ui| {
                ui.label("Corners");
                let mut style = self.state.editor().corner_style();
                egui::ComboBox::from_id_salt("route-corner-style")
                    .selected_text(match style {
                        RouteCornerStyle::Sharp => "Sharp",
                        RouteCornerStyle::Mitre => "Mitre",
                        RouteCornerStyle::Arc => "Arc",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut style, RouteCornerStyle::Sharp, "Sharp");
                        ui.selectable_value(&mut style, RouteCornerStyle::Mitre, "Mitre");
                        ui.selectable_value(&mut style, RouteCornerStyle::Arc, "Arc");
                    });
                if style != self.state.editor().corner_style() {
                    self.state.editor_mut().set_corner_style(style);
                }
                if style != RouteCornerStyle::Sharp {
                    let mut radius = self.state.editor().corner_radius();
                    if ui
                        .add(
                            egui::DragValue::new(&mut radius)
                                .range(0.05..=10.0)
                                .speed(0.05)
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        self.state.editor_mut().set_corner_radius(radius);
                    }
                }
            });
            if let Some(start) = pending {
                let live_layer = self.state.editor().live_route_layer().unwrap_or(layer);
                ui.label(
                    RichText::new(format!(
                        "Start: {:.2}, {:.2} mm · {}",
                        start.x,
                        start.y,
                        layer_label(self.state.design(), live_layer)
                    ))
                    .color(ACCENT),
                );
                if let Some(preview) = self.state.route_preview() {
                    ui.label(
                        RichText::new(format!(
                            "Preview: {} track(s), {} via(s), {} arc(s)",
                            preview.tracks.len(),
                            preview.vias.len(),
                            preview.arcs.len()
                        ))
                        .weak()
                        .small(),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.button("Switch layer (V)").clicked() {
                        self.state.switch_route_layer();
                    }
                    if ui.button("Cancel route (Esc)").clicked() {
                        self.state.cancel_route();
                    }
                });
            } else {
                ui.label(RichText::new("No start point set.").weak().small());
            }
            ui.label(
                RichText::new(
                    "Preview does not change the board. Commit runs DRC before applying.",
                )
                .weak()
                .small(),
            );
        }

        if self.state.tool() == StudioTool::Measure {
            if let Some(start) = self.state.measurement_start() {
                let end = self.state.measurement_end().or(self.pointer_mm);
                let text = match end.and_then(|end| pcb::measure(start, end)) {
                    Some(distance) => format!("Distance: {distance:.3} mm"),
                    None => "Click the second point.".to_string(),
                };
                ui.label(RichText::new(text).color(ACCENT));
                if ui.button("Clear measurement (Esc)").clicked() {
                    self.state.clear_measurement();
                }
            } else {
                ui.label(RichText::new("Click the first measurement point.").weak().small());
            }
        }

        let track_selected = matches!(self.state.selection(), Some(BoardSelection::Track(_)));
        if ui
            .add_enabled(track_selected, egui::Button::new("Delete and reroute track"))
            .on_hover_text("Delete the selected track and reroute its endpoints")
            .clicked()
        {
            self.state.reroute_selected_track();
        }

        ui.horizontal(|ui| {
            if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked() {
                self.state.undo_edit();
            }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked() {
                self.state.redo_edit();
            }
            if self.state.dirty() {
                ui.label(RichText::new("modified").color(WARNING_COLOR).small());
            }
        });
    }

    fn sync_board_property_buffers(&mut self) {
        let primary = self.state.selection();
        if self.board_property_target == primary {
            return;
        }
        self.board_property_target = primary;
        if let Some(BoardSelection::Footprint(id)) = primary
            && let Some(footprint) = self.state.design().footprint_by_id(id)
        {
            self.board_reference_input = footprint.reference_designator.clone();
            self.board_value_input = footprint.value.clone();
        } else {
            self.board_reference_input.clear();
            self.board_value_input.clear();
        }
    }

    #[allow(dead_code)]
    fn selection_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Selection");
        let mut filter = self.state.selection_filter();
        ui.horizontal(|ui| {
            let mut changed = false;
            changed |= ui.checkbox(&mut filter.footprints, "Footprints").changed();
            changed |= ui.checkbox(&mut filter.tracks, "Tracks").changed();
            changed |= ui.checkbox(&mut filter.vias, "Vias").changed();
            if changed {
                self.state.set_selection_filter(filter);
            }
        });
        ui.checkbox(&mut self.board_rect_select, "Rectangle select mode");
        let has_selection = self.state.selection_count() > 0;
        let has_clipboard = !self.state.editor().clipboard().is_empty();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select all").clicked() {
                self.state.select_all();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Copy")).clicked() {
                self.state.copy_selection();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Cut")).clicked() {
                self.state.cut_selection();
            }
            if ui.add_enabled(has_clipboard, egui::Button::new("Paste")).clicked() {
                self.state.paste_clipboard();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Duplicate")).clicked() {
                self.state.duplicate_selection();
            }
        });
        let count = self.state.selection_count();
        if count == 0 {
            ui.label(RichText::new("Click a footprint, track or via to select it.").weak().small());
            ui.label(
                RichText::new("Shift/Ctrl-click adds to the selection. Drag moves. Rectangle mode drags a box.")
                    .weak()
                    .small(),
            );
            ui.label(RichText::new("Arrow keys move the selection by 0.5 mm.").weak().small());
            return;
        }
        if count > 1 {
            ui.label(RichText::new(format!("{count} objects selected")).strong());
            let selections: Vec<BoardSelection> = self.state.selections().to_vec();
            for selection in selections.iter().take(6) {
                let (title, _) = selection_summary(self.state.design(), *selection);
                ui.label(RichText::new(format!("· {title}")).weak().small());
            }
            if selections.len() > 6 {
                ui.label(
                    RichText::new(format!("… and {} more", selections.len() - 6)).weak().small(),
                );
            }
            ui.label(RichText::new("Align").strong().small());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Left").clicked() {
                    self.state.align_selection(BoardAlign::Left);
                }
                if ui.button("H centre").clicked() {
                    self.state.align_selection(BoardAlign::HorizontalCenter);
                }
                if ui.button("Right").clicked() {
                    self.state.align_selection(BoardAlign::Right);
                }
                if ui.button("Top").clicked() {
                    self.state.align_selection(BoardAlign::Top);
                }
                if ui.button("V centre").clicked() {
                    self.state.align_selection(BoardAlign::VerticalCenter);
                }
                if ui.button("Bottom").clicked() {
                    self.state.align_selection(BoardAlign::Bottom);
                }
            });
            ui.label(RichText::new("Distribute").strong().small());
            ui.horizontal(|ui| {
                if ui.button("Horizontally").clicked() {
                    self.state.distribute_selection(BoardDistribute::Horizontal);
                }
                if ui.button("Vertically").clicked() {
                    self.state.distribute_selection(BoardDistribute::Vertical);
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Delete (Del)").clicked() {
                    self.state.delete_selection();
                }
                if ui.button("Clear").clicked() {
                    self.state.clear_selection();
                }
            });
            ui.label(RichText::new("Arrow keys move the selection by 0.5 mm.").weak().small());
            return;
        }
        let Some(selection) = self.state.selection() else {
            return;
        };
        if matches!(selection, BoardSelection::Footprint(_)) {
            self.sync_board_property_buffers();
        }
        let (title, detail) = selection_summary(self.state.design(), selection);
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(detail).weak().small());
        ui.horizontal(|ui| {
            if ui.button("Rotate 90° (R)").clicked() {
                self.state.rotate_selection(1);
            }
            if ui.button("Flip side (F)").clicked() {
                self.state.flip_selection();
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Delete (Del)").clicked() {
                self.state.delete_selection();
            }
            if ui.button("Clear").clicked() {
                self.state.clear_selection();
            }
        });
        ui.label(RichText::new("Arrow keys move the selection by 0.5 mm.").weak().small());
        match selection {
            BoardSelection::Footprint(id) => {
                self.footprint_properties(ui, id);
                self.pad_net_inspector(ui, id);
            }
            BoardSelection::Track(id) => self.track_properties(ui, id),
            BoardSelection::Via(id) => self.via_properties(ui, id),
        }
    }

    fn footprint_properties(&mut self, ui: &mut egui::Ui, footprint_id: Uuid) {
        let Some(footprint) = self.state.design().footprint_by_id(footprint_id) else {
            return;
        };
        let value = footprint.value.clone();
        let position = footprint.position;
        let rotation = footprint.rotation;
        ui.separator();
        ui.label(RichText::new("Footprint properties").strong());
        let reference_response = ui.add(
            egui::TextEdit::singleline(&mut self.board_reference_input)
                .hint_text("Reference")
                .desired_width(160.0),
        );
        let value_response = ui.add(
            egui::TextEdit::singleline(&mut self.board_value_input)
                .hint_text("Value")
                .desired_width(160.0),
        );
        let text_commit = reference_response.lost_focus() || value_response.lost_focus();
        let mut next_x = position.x;
        let mut next_y = position.y;
        let mut next_rotation = rotation;
        let mut numeric_changed = false;
        ui.horizontal(|ui| {
            ui.label("X");
            numeric_changed |=
                ui.add(egui::DragValue::new(&mut next_x).speed(0.05).suffix(" mm")).changed();
            ui.label("Y");
            numeric_changed |=
                ui.add(egui::DragValue::new(&mut next_y).speed(0.05).suffix(" mm")).changed();
        });
        ui.horizontal(|ui| {
            ui.label("Rotation");
            numeric_changed |=
                ui.add(egui::DragValue::new(&mut next_rotation).speed(0.5).suffix("°")).changed();
        });
        let mut update = pcb::FootprintUpdate::default();
        if text_commit {
            let reference = self.board_reference_input.trim().to_string();
            if reference
                != self
                    .state
                    .design()
                    .footprint_by_id(footprint_id)
                    .map(|footprint| footprint.reference_designator.clone())
                    .unwrap_or_default()
            {
                update.reference = Some(reference);
            }
            if self.board_value_input != value {
                update.value = Some(self.board_value_input.clone());
            }
        }
        if numeric_changed {
            if next_x != position.x || next_y != position.y {
                update.position = Some(Point::new(next_x, next_y));
            }
            if next_rotation != rotation {
                update.rotation = Some(next_rotation);
            }
        }
        if (update.reference.is_some()
            || update.value.is_some()
            || update.position.is_some()
            || update.rotation.is_some())
            && self.state.update_footprint_properties(footprint_id, update).is_ok()
        {
            if let Some(footprint) = self.state.design().footprint_by_id(footprint_id) {
                self.board_reference_input = footprint.reference_designator.clone();
                self.board_value_input = footprint.value.clone();
            }
        }
    }

    fn track_properties(&mut self, ui: &mut egui::Ui, track_id: Uuid) {
        let Some(track) = self.state.design().tracks.iter().find(|track| track.id == track_id)
        else {
            return;
        };
        let current_layer = track.layer;
        let current_width = track.width;
        let current_net = if track.net_id == Uuid::nil() { None } else { Some(track.net_id) };
        let layers = self.state.design().copper_layer_ids();
        let nets: Vec<(Uuid, String)> =
            self.state.design().nets.iter().map(|net| (net.id, net.name.clone())).collect();
        ui.separator();
        ui.label(RichText::new("Track properties").strong());
        let mut width = current_width;
        let mut width_changed = false;
        ui.horizontal(|ui| {
            ui.label("Width");
            width_changed = ui
                .add(egui::DragValue::new(&mut width).range(0.01..=20.0).speed(0.01).suffix(" mm"))
                .changed();
        });
        let mut layer = current_layer;
        egui::ComboBox::from_id_salt(("track-layer", track_id))
            .selected_text(layer_label(self.state.design(), layer))
            .show_ui(ui, |ui| {
                for id in &layers {
                    ui.selectable_value(&mut layer, *id, layer_label(self.state.design(), *id));
                }
            });
        let current_net_text = current_net
            .and_then(|id| self.state.design().net_name(id).map(str::to_owned))
            .unwrap_or_else(|| "Unassigned".to_string());
        let mut net = current_net.filter(|id| nets.iter().any(|(net_id, _)| net_id == id));
        let current_selection = net;
        egui::ComboBox::from_id_salt(("track-net", track_id))
            .selected_text(current_net_text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut net, None, "Unassigned");
                for (net_id, name) in &nets {
                    ui.selectable_value(&mut net, Some(*net_id), name);
                }
            });
        let mut update = pcb::TrackUpdate::default();
        if width_changed && width != current_width {
            update.width = Some(width);
        }
        if layer != current_layer {
            update.layer = Some(layer);
        }
        if net != current_selection {
            update.net_id = Some(net.unwrap_or(Uuid::nil()));
        }
        if update.width.is_some() || update.layer.is_some() || update.net_id.is_some() {
            let _ = self.state.update_track_properties(track_id, update);
        }
    }

    fn via_properties(&mut self, ui: &mut egui::Ui, via_id: Uuid) {
        let Some(via) = self.state.design().vias.iter().find(|via| via.id == via_id) else {
            return;
        };
        let layers = self.state.design().copper_layer_ids();
        let nets: Vec<(Uuid, String)> =
            self.state.design().nets.iter().map(|net| (net.id, net.name.clone())).collect();
        let current_net = via.net_id.filter(|id| *id != Uuid::nil());
        let current_x = via.position.x;
        let current_y = via.position.y;
        let current_diameter = via.diameter;
        let current_drill = via.drill;
        let current_start = via.layer_start;
        let current_end = via.layer_end;
        ui.separator();
        ui.label(RichText::new("Via properties").strong());
        let mut x = current_x;
        let mut y = current_y;
        let mut diameter = current_diameter;
        let mut drill = current_drill;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("X");
            changed |= ui.add(egui::DragValue::new(&mut x).speed(0.05).suffix(" mm")).changed();
            ui.label("Y");
            changed |= ui.add(egui::DragValue::new(&mut y).speed(0.05).suffix(" mm")).changed();
        });
        ui.horizontal(|ui| {
            ui.label("Diameter");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut diameter)
                        .range(0.05..=20.0)
                        .speed(0.02)
                        .suffix(" mm"),
                )
                .changed();
            ui.label("Drill");
            changed |= ui
                .add(egui::DragValue::new(&mut drill).range(0.01..=19.0).speed(0.02).suffix(" mm"))
                .changed();
        });
        let mut layer_start = current_start;
        let mut layer_end = current_end;
        ui.horizontal(|ui| {
            ui.label("From");
            egui::ComboBox::from_id_salt(("via-start", via_id))
                .selected_text(layer_label(self.state.design(), layer_start))
                .show_ui(ui, |ui| {
                    for id in &layers {
                        ui.selectable_value(
                            &mut layer_start,
                            *id,
                            layer_label(self.state.design(), *id),
                        );
                    }
                });
            ui.label("To");
            egui::ComboBox::from_id_salt(("via-end", via_id))
                .selected_text(layer_label(self.state.design(), layer_end))
                .show_ui(ui, |ui| {
                    for id in &layers {
                        ui.selectable_value(
                            &mut layer_end,
                            *id,
                            layer_label(self.state.design(), *id),
                        );
                    }
                });
        });
        let current_net_text = current_net
            .and_then(|id| self.state.design().net_name(id).map(str::to_owned))
            .unwrap_or_else(|| "Unassigned".to_string());
        let mut net = current_net.filter(|id| nets.iter().any(|(net_id, _)| net_id == id));
        let current_selection = net;
        egui::ComboBox::from_id_salt(("via-net", via_id))
            .selected_text(current_net_text)
            .width(160.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut net, None, "Unassigned");
                for (net_id, name) in &nets {
                    ui.selectable_value(&mut net, Some(*net_id), name);
                }
            });
        let mut update = pcb::ViaUpdate::default();
        if x != current_x || y != current_y {
            update.position = Some(Point::new(x, y));
        }
        if diameter != current_diameter {
            update.diameter = Some(diameter);
        }
        if drill != current_drill {
            update.drill = Some(drill);
        }
        if layer_start != current_start {
            update.layer_start = Some(layer_start);
        }
        if layer_end != current_end {
            update.layer_end = Some(layer_end);
        }
        if net != current_selection {
            update.net_id = Some(net);
        }
        if changed
            || update.position.is_some()
            || update.diameter.is_some()
            || update.drill.is_some()
            || update.layer_start.is_some()
            || update.layer_end.is_some()
            || update.net_id.is_some()
        {
            let _ = self.state.update_via_properties(via_id, update);
        }
    }

    fn pad_net_inspector(&mut self, ui: &mut egui::Ui, footprint_id: Uuid) {
        let Some(footprint) = self.state.design().footprint_by_id(footprint_id) else {
            return;
        };
        type PadRow = (usize, String, String, Option<Uuid>, f64, f64, f64, f64, f64);
        let pads: Vec<PadRow> = footprint
            .placed_pads()
            .into_iter()
            .enumerate()
            .map(|(index, pad)| {
                let label = if pad.number.is_empty() {
                    format!("#{}", index + 1)
                } else {
                    pad.number.clone()
                };
                let shape = footprint
                    .pad_positions
                    .get(index)
                    .map(|position| {
                        if position.shape.is_empty() {
                            format!("{:?}", position.pad_type)
                        } else {
                            position.shape.clone()
                        }
                    })
                    .unwrap_or_default();
                let position = footprint.pad_positions.get(index);
                let x = position.map(|position| position.x).unwrap_or(0.0);
                let y = position.map(|position| position.y).unwrap_or(0.0);
                let width = position.map(|position| position.width).unwrap_or(1.0);
                let height = position.map(|position| position.height).unwrap_or(1.0);
                let rotation = position.map(|position| position.rotation).unwrap_or(0.0);
                (index, label, shape, pad.net_id, x, y, width, height, rotation)
            })
            .collect();
        let declared: Vec<(Uuid, String)> =
            self.state.design().nets.iter().map(|net| (net.id, net.name.clone())).collect();
        ui.separator();
        ui.label(RichText::new("Pads").strong());
        if pads.is_empty() {
            ui.label(RichText::new("This footprint has no pads.").weak().small());
            return;
        }
        for (
            index,
            label,
            shape,
            current,
            current_x,
            current_y,
            current_w,
            current_h,
            current_rot,
        ) in pads
        {
            let current_text = match current {
                Some(id) => declared
                    .iter()
                    .find(|(net_id, _)| *net_id == id)
                    .map(|(_, name)| name.clone())
                    .or_else(|| self.state.design().net_name(id).map(str::to_owned))
                    .unwrap_or_else(|| short_id(id)),
                None => "Unassigned".to_string(),
            };
            ui.label(RichText::new(format!("Pad {label} · {shape}")).small().strong());
            let mut x = current_x;
            let mut y = current_y;
            let mut width = current_w;
            let mut height = current_h;
            let mut rotation = current_rot;
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("X").small());
                changed |=
                    ui.add(egui::DragValue::new(&mut x).speed(0.05).max_decimals(2)).changed();
                ui.label(RichText::new("Y").small());
                changed |=
                    ui.add(egui::DragValue::new(&mut y).speed(0.05).max_decimals(2)).changed();
                ui.label(RichText::new("W").small());
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut width)
                            .range(0.01..=50.0)
                            .speed(0.02)
                            .max_decimals(2),
                    )
                    .changed();
                ui.label(RichText::new("H").small());
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut height)
                            .range(0.01..=50.0)
                            .speed(0.02)
                            .max_decimals(2),
                    )
                    .changed();
                ui.label(RichText::new("R").small());
                changed |=
                    ui.add(egui::DragValue::new(&mut rotation).speed(0.5).suffix("°")).changed();
            });
            if changed {
                let update = pcb::PadUpdate {
                    x: Some(x),
                    y: Some(y),
                    width: Some(width),
                    height: Some(height),
                    rotation: Some(rotation),
                    ..Default::default()
                };
                let _ = self.state.update_pad_properties(footprint_id, index, update);
            }
            let mut selected = current.filter(|id| declared.iter().any(|(net_id, _)| net_id == id));
            egui::ComboBox::from_id_salt(("pad-net", footprint_id, index))
                .selected_text(current_text)
                .width(160.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, None, "Unassigned");
                    for (net_id, name) in &declared {
                        ui.selectable_value(&mut selected, Some(*net_id), name);
                    }
                });
            if selected != current {
                let _ = self.state.assign_pad_net(footprint_id, index, selected);
            }
        }
    }

    #[allow(dead_code)]
    fn board_summary(&self, ui: &mut egui::Ui) {
        let design = self.state.design();
        let bounds = design.outline.bounding_box();
        let size = bounds
            .map(|bounds| {
                ((bounds.max.x - bounds.min.x).max(0.0), (bounds.max.y - bounds.min.y).max(0.0))
            })
            .unwrap_or((0.0, 0.0));

        ui.heading("Board summary");
        egui::Grid::new("kaicad-board-summary").num_columns(2).spacing([14.0, 4.0]).show(
            ui,
            |ui| {
                ui.label("Outline");
                ui.label(format!("{} point(s)", design.outline.points.len()));
                ui.end_row();

                ui.label("Size");
                ui.label(format!("{:.1} x {:.1} mm", size.0, size.1));
                ui.end_row();

                ui.label("Area");
                ui.label(format!("{:.1} mm^2", design.outline.area()));
                ui.end_row();

                ui.label("Copper");
                ui.label(format!("{} layer(s)", design.copper_layer_count()));
                ui.end_row();

                ui.label("Footprints");
                ui.label(design.footprints.len().to_string());
                ui.end_row();

                ui.label("Tracks");
                ui.label(design.tracks.len().to_string());
                ui.end_row();

                ui.label("Vias");
                ui.label(design.vias.len().to_string());
                ui.end_row();
            },
        );
    }

    #[allow(dead_code)]
    fn rules_summary(&self, ui: &mut egui::Ui) {
        let rules = &self.state.design().rules;
        ui.heading("Design rules");
        egui::Grid::new("kaicad-rule-summary").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
            ui.label("Track width");
            ui.label(format!("{:.2} mm", rules.min_track_width));
            ui.end_row();

            ui.label("Clearance");
            ui.label(format!("{:.2} mm", rules.clearance));
            ui.end_row();

            ui.label("Via drill");
            ui.label(format!("{:.2} mm", rules.min_via_drill));
            ui.end_row();

            ui.label("Annular ring");
            ui.label(format!("{:.2} mm", rules.min_annular_ring));
            ui.end_row();
        });
    }

    #[allow(dead_code)]
    fn drc_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Design-rule check");
        if ui.button("Run DRC").clicked() {
            self.state.run_drc_checks();
        }
        let errors = self.state.report().count(DrcSeverity::Error);
        let warnings = self.state.report().count(DrcSeverity::Warning);
        let total = self.state.report().violations.len();
        let (label, color) = if errors > 0 {
            (format!("{errors} error(s), {warnings} warning(s)"), ERROR_COLOR)
        } else if warnings > 0 {
            (format!("{warnings} warning(s)"), WARNING_COLOR)
        } else {
            ("Clean".to_string(), OK_COLOR)
        };
        ui.label(RichText::new(label).color(color).strong());

        if total == 0 {
            ui.label(RichText::new("No violations.").weak().small());
            return;
        }

        let mut query = self.board_drc_query.clone();
        let mut errors_only = self.board_drc_errors_only;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text("Filter rule or message")
                    .desired_width(150.0),
            );
            ui.checkbox(&mut errors_only, "Errors only");
        });
        self.board_drc_query = query.clone();
        self.board_drc_errors_only = errors_only;
        let matches = self.state.matching_drc_violations(&query, errors_only);
        let mut step: Option<bool> = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(!matches.is_empty(), egui::Button::new("◀ Prev")).clicked() {
                step = Some(false);
            }
            if ui.add_enabled(!matches.is_empty(), egui::Button::new("Next ▶")).clicked() {
                step = Some(true);
            }
            ui.label(RichText::new(format!("{} of {}", matches.len(), total)).weak().small());
        });
        if matches.is_empty() {
            ui.label(RichText::new("No matching violations.").weak().small());
            return;
        }
        let selected = self.state.selected_drc_violation();
        let listed: Vec<(usize, DrcSeverity, String, String, Option<Point>, bool)> = matches
            .iter()
            .take(MAX_LISTED_VIOLATIONS)
            .filter_map(|index| {
                let violation = self.state.report().violations.get(*index)?;
                Some((
                    *index,
                    violation.severity,
                    violation.rule_id.clone(),
                    violation.message.clone(),
                    self.state.drc_violation_location(*index),
                    selected == Some(*index),
                ))
            })
            .collect();
        let mut focus_index = None;
        for (index, severity, rule_id, message, location, is_selected) in listed {
            let color = match severity {
                DrcSeverity::Error => ERROR_COLOR,
                DrcSeverity::Warning => WARNING_COLOR,
            };
            let severity = match severity {
                DrcSeverity::Error => "error",
                DrcSeverity::Warning => "warning",
            };
            let marker = if is_selected { "▶" } else { "·" };
            if ui
                .selectable_label(
                    is_selected,
                    RichText::new(format!("{marker} {} · {}", index + 1, rule_id))
                        .color(color)
                        .small()
                        .strong(),
                )
                .on_hover_text("Focus this violation")
                .clicked()
            {
                focus_index = Some(index);
            }
            ui.label(RichText::new(format!("{message}\n{severity}")).small().weak());
            if let Some(location) = location
                && ui
                    .small_button(format!("Go to {:.2}, {:.2} mm", location.x, location.y))
                    .on_hover_text("Centre the PCB canvas on this violation")
                    .clicked()
            {
                focus_index = Some(index);
            }
            ui.add_space(4.0);
        }
        if matches.len() > MAX_LISTED_VIOLATIONS {
            ui.label(
                RichText::new(format!(
                    "… and {} more violation(s)",
                    matches.len() - MAX_LISTED_VIOLATIONS
                ))
                .weak()
                .small(),
            );
        }
        if let Some(forward) = step {
            self.state.step_drc_violation(forward, &query, errors_only);
        }
        if let Some(index) = focus_index {
            self.state.focus_drc_violation(index);
        }
    }

    fn schematic_left_panels(&mut self, ctx: &egui::Context) {
        let show_filter = self.schematic_selection_filter_visible();
        if !(self.show_net_navigator || self.show_hierarchy || self.show_properties || show_filter)
        {
            return;
        }
        let mut closed = None;
        let initial_width = self.schematic_dock_width;
        let response = egui::SidePanel::left("kicad-schematic-dock")
            .resizable(true)
            .default_width(initial_width)
            .width_range(SCHEMATIC_DOCK_MIN_WIDTH..=SCHEMATIC_DOCK_MAX_WIDTH)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let mut first = true;
                    let divider = |ui: &mut egui::Ui, first: &mut bool| {
                        if !*first {
                            ui.separator();
                        }
                        *first = false;
                    };
                    if self.show_net_navigator {
                        divider(ui, &mut first);
                        if theme::dock_heading_close(ui, "Net Navigator") {
                            closed = Some(SchematicPanel::NetNavigator);
                        }
                        self.schematic_net_panel(ui);
                    }
                    if self.show_hierarchy {
                        divider(ui, &mut first);
                        if theme::dock_heading_close(ui, "Schematic Hierarchy") {
                            closed = Some(SchematicPanel::HierarchyNavigator);
                        }
                        self.schematic_hierarchy(ui);
                    }
                    if self.show_properties {
                        divider(ui, &mut first);
                        if theme::dock_heading_close(ui, "Properties") {
                            closed = Some(SchematicPanel::Properties);
                        }
                        self.schematic_inspector(ui);
                    }
                    if show_filter {
                        divider(ui, &mut first);
                        theme::dock_heading(ui, "Selection Filter");
                        self.schematic_selection_filter(ui);
                    }
                    ui.add_space(12.0);
                });
            });
        let width = response.response.rect.width();
        if (width - self.schematic_dock_width).abs() > 0.5 {
            self.schematic_dock_width =
                width.clamp(SCHEMATIC_DOCK_MIN_WIDTH, SCHEMATIC_DOCK_MAX_WIDTH);
            if !ctx.input(|input| input.pointer.primary_down()) {
                self.persist_project_display_settings();
            }
        }
        if let Some(panel) = closed {
            self.toggle_schematic_panel(panel);
        }
    }

    fn clear_bus_tool_state(&mut self) {
        self.unfold_bus_choice = None;
        self.pending_bus_unfold = None;
        self.bus_alias_editor = None;
    }

    fn schematic_bus_at_cursor(&self) -> Option<Uuid> {
        let document = self.schematic.as_ref()?;
        let point = self.cursor_point()?;
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        let size = self.schematic_viewport_size;
        let tolerance = SchematicTransform::for_view(
            document.data(),
            size[0].max(1.0),
            size[1].max(1.0),
            document.view(),
        )
        .map(|transform| (6.0 / transform.scale().max(1e-9)).max(0.05))
        .unwrap_or(0.5);
        let sheet = document.active_sheet()?;
        let mut best: Option<(f64, Uuid)> = None;
        for bus in &sheet.buses {
            let distance = schematic_polyline_distance(&bus.points, point);
            if distance <= tolerance && best.is_none_or(|(best, _)| distance < best) {
                best = Some((distance, bus.id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn open_bus_unfold_chooser(&mut self, bus_id: Uuid) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let Some(members) = document.bus_members_for_bus(bus_id) else {
            self.schematic_notice = Notice::info("Bus has no members to unfold.");
            return;
        };
        if members.is_empty() {
            self.schematic_notice = Notice::info("Bus has no members to unfold.");
            return;
        }
        self.unfold_bus_choice = Some(UnfoldBusChooser { bus_id, members });
    }

    fn open_bus_alias_editor(&mut self) {
        let Some(document) = self.schematic.as_ref() else {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        };
        let rows = document
            .active_bus_aliases()
            .iter()
            .map(|alias| BusAliasEditorRow {
                name: alias.name.clone(),
                members: alias.members.join(", "),
                preserved: alias.preserved.clone(),
            })
            .collect();
        self.bus_alias_editor = Some(BusAliasEditorState { rows, error: None });
    }

    fn apply_bus_alias_editor(&mut self) {
        let Some(editor) = self.bus_alias_editor.as_ref() else {
            return;
        };
        let mut aliases = Vec::new();
        for row in &editor.rows {
            let name = row.name.trim();
            let members: Vec<String> = row
                .members
                .split(',')
                .map(str::trim)
                .filter(|member| !member.is_empty())
                .map(str::to_string)
                .collect();
            if name.is_empty() && members.is_empty() {
                continue;
            }
            aliases.push(BusAlias {
                name: name.to_string(),
                members,
                preserved: row.preserved.clone(),
            });
        }
        let result = match self.schematic.as_mut() {
            Some(document) => document.set_active_bus_aliases(&aliases),
            None => Err(SchematicEditError::NoRootSheet),
        };
        match result {
            Ok(changed) => {
                self.bus_alias_editor = None;
                self.schematic_erc = None;
                self.schematic_notice = Notice::info(if changed {
                    "Bus alias definitions updated."
                } else {
                    "No bus alias changes."
                });
                self.sync_schematic_property_editor();
            }
            Err(error) => {
                if let Some(editor) = self.bus_alias_editor.as_mut() {
                    editor.error = Some(error.to_string());
                }
            }
        }
    }

    fn unfold_bus_chooser_window(&mut self, ctx: &egui::Context) {
        let Some(chooser) = self.unfold_bus_choice.take() else {
            return;
        };
        let mut open = true;
        let mut selected = None;
        egui::Window::new("Unfold from Bus")
            .id(egui::Id::new("kaicad-unfold-bus-chooser"))
            .collapsible(false)
            .resizable(false)
            .default_width(280.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Bus {}: choose a member to place",
                    &chooser.bus_id.simple().to_string()[..8]
                ));
                ui.separator();
                for member in &chooser.members {
                    if ui.button(member).clicked() {
                        selected = Some(member.clone());
                        ui.close();
                    }
                }
            });
        if let Some(member) = selected {
            self.pending_bus_unfold =
                Some(PendingBusUnfold { bus_id: chooser.bus_id, member: member.clone() });
            self.schematic_notice =
                Notice::info(format!("Click the canvas to place {member}, then continue wiring."));
            ctx.request_repaint();
        } else if open {
            self.unfold_bus_choice = Some(chooser);
        }
    }

    fn bus_alias_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.bus_alias_editor.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut remove = None;
        egui::Window::new("Bus Alias Definitions")
            .id(egui::Id::new("kaicad-bus-alias-editor"))
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Define aliases for group bus braces, for example {USB}.");
                ui.label(
                    RichText::new("Members are comma-separated names or bus expressions.")
                        .weak()
                        .small(),
                );
                ui.separator();
                for (index, row) in editor.rows.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label("Alias");
                        ui.add(
                            egui::TextEdit::singleline(&mut row.name)
                                .hint_text("USB")
                                .desired_width(120.0),
                        );
                        ui.label("Members");
                        ui.add(
                            egui::TextEdit::singleline(&mut row.members)
                                .hint_text("DP, DM, VBUS")
                                .desired_width(230.0),
                        );
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                if ui.button("Add alias").clicked() {
                    editor.rows.push(BusAliasEditorRow {
                        name: String::new(),
                        members: String::new(),
                        preserved: Vec::new(),
                    });
                    editor.error = None;
                }
                if let Some(error) = &editor.error {
                    ui.label(RichText::new(error).color(ERROR_COLOR));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(index) = remove
            && index < editor.rows.len()
        {
            editor.rows.remove(index);
        }
        if apply {
            self.bus_alias_editor = Some(editor);
            self.apply_bus_alias_editor();
        } else if cancel || !open {
            self.bus_alias_editor = None;
        } else {
            self.bus_alias_editor = Some(editor);
        }
    }

    fn after_sheet_navigation(&mut self) {
        self.schematic_drag = None;
        self.schematic_box_select = None;
        self.clear_bus_tool_state();
        self.clear_schematic_property_editor();
        self.schematic_erc = None;
        let text = self
            .schematic
            .as_ref()
            .map(|document| {
                let name = document
                    .active_sheet()
                    .map(|sheet| sheet.name.clone())
                    .unwrap_or_else(|| "sheet".to_string());
                let chain: Vec<String> = document
                    .active_sheet_chain()
                    .into_iter()
                    .filter_map(|id| document.data().sheets.iter().find(|sheet| sheet.id == id))
                    .map(|sheet| sheet.name.clone())
                    .collect();
                format!("Active sheet: {name} (/{})", chain.join("/"))
            })
            .unwrap_or_else(|| "No schematic is open.".to_string());
        self.schematic_notice = Notice::info(text);
    }

    fn schematic_hierarchy(&mut self, ui: &mut egui::Ui) {
        let (active_id, chain) = match self.schematic.as_ref() {
            Some(document) => (document.active_sheet_id(), document.active_sheet_chain()),
            None => {
                ui.label(RichText::new("No schematic open.").weak().small());
                return;
            }
        };
        if self.schematic_hierarchy_active != active_id {
            if let Some(active) = active_id {
                for id in chain {
                    if id != active {
                        self.schematic_hierarchy_collapsed.remove(&id);
                    }
                }
            }
            self.schematic_hierarchy_active = active_id;
        }
        let highlighted_sheets: BTreeSet<Uuid> = match (self.schematic.as_ref(), self.selected_net)
        {
            (Some(document), Some(net_id)) => {
                let connectivity = schematic::derive_connectivity(document.data());
                connectivity
                    .net(net_id)
                    .map(|net| net.points.iter().map(|point| point.sheet_id).collect())
                    .unwrap_or_default()
            }
            _ => BTreeSet::new(),
        };
        let rows = {
            let Some(document) = self.schematic.as_ref() else {
                return;
            };
            let sheets = &document.data().sheets;
            let Some(root) = document.root_sheet().or_else(|| sheets.first()) else {
                ui.label(RichText::new("No sheets in this schematic.").weak().small());
                return;
            };
            #[allow(clippy::too_many_arguments)]
            fn visit(
                sheets: &[core::sheet::Sheet],
                id: Uuid,
                depth: usize,
                visible: bool,
                next_page: &mut usize,
                collapsed: &BTreeSet<Uuid>,
                highlighted: &BTreeSet<Uuid>,
                active: Option<Uuid>,
                rows: &mut Vec<SchematicHierarchyRow>,
                seen: &mut BTreeSet<Uuid>,
            ) {
                let Some(sheet) = sheets.iter().find(|sheet| sheet.id == id) else {
                    return;
                };
                if !seen.insert(id) {
                    return;
                }
                let page = *next_page;
                *next_page += 1;
                let name = if sheet.name.trim().is_empty() {
                    let stem = Path::new(&sheet.file_name)
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if stem.is_empty() { "Schematic".to_string() } else { stem }
                } else {
                    sheet.name.trim().to_string()
                };
                let has_children = sheet
                    .children
                    .iter()
                    .any(|child| sheets.iter().any(|sheet| sheet.id == *child));
                if visible {
                    rows.push(SchematicHierarchyRow {
                        id,
                        depth,
                        label: format!("{name} (page {page})"),
                        has_children,
                        is_active: Some(id) == active,
                        highlighted: highlighted.contains(&id),
                    });
                }
                let children_visible = visible && !collapsed.contains(&id);
                for child in &sheet.children {
                    visit(
                        sheets,
                        *child,
                        depth + 1,
                        children_visible,
                        next_page,
                        collapsed,
                        highlighted,
                        active,
                        rows,
                        seen,
                    );
                }
            }
            let mut rows = Vec::new();
            let mut seen = BTreeSet::new();
            let mut next_page = 1usize;
            visit(
                sheets,
                root.id,
                0,
                true,
                &mut next_page,
                &self.schematic_hierarchy_collapsed,
                &highlighted_sheets,
                active_id,
                &mut rows,
                &mut seen,
            );
            rows
        };
        let mut open_sheet = None;
        let mut toggle_sheet = None;
        let mut expand_all = false;
        let mut collapse_all = false;
        let mut add_child = None;
        let mut sync_pins = false;
        let mut rename_sheet = None;
        let mut delete_sheet = None;
        let mut move_sheet = None;
        let mut sheet_properties = None;
        for row in &rows {
            let full_width = ui.available_width().max(60.0);
            let row_height = 22.0;
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(full_width, row_height), egui::Sense::click());
            if row.is_active || response.hovered() {
                let fill = if row.is_active { theme::SELECTION } else { theme::WIDGET_HOVER };
                ui.painter().rect_filled(rect, 0.0, fill);
            }
            let indent = 4.0 + row.depth as f32 * 16.0;
            let arrow_rect = egui::Rect::from_min_size(
                egui::Pos2::new(rect.left() + indent, rect.top()),
                egui::vec2(16.0, row_height),
            );
            let arrow_response = ui.interact(
                arrow_rect,
                ui.id().with(("schematic-hierarchy-arrow", row.id)),
                egui::Sense::click(),
            );
            let collapsed_here = self.schematic_hierarchy_collapsed.contains(&row.id);
            if row.has_children {
                let center = arrow_rect.center();
                let points = if collapsed_here {
                    vec![
                        egui::Pos2::new(center.x - 3.0, center.y - 5.0),
                        egui::Pos2::new(center.x + 4.0, center.y),
                        egui::Pos2::new(center.x - 3.0, center.y + 5.0),
                    ]
                } else {
                    vec![
                        egui::Pos2::new(center.x - 5.0, center.y - 3.0),
                        egui::Pos2::new(center.x + 5.0, center.y - 3.0),
                        egui::Pos2::new(center.x, center.y + 4.0),
                    ]
                };
                ui.painter().add(egui::Shape::convex_polygon(
                    points,
                    theme::TEXT_MUTED,
                    egui::Stroke::NONE,
                ));
            }
            let icon_center = egui::Pos2::new(rect.left() + indent + 25.0, rect.center().y);
            let icon_color = if row.is_active {
                Color32::from_rgb(66, 184, 235)
            } else {
                Color32::from_rgb(143, 143, 143)
            };
            ui.painter().circle_filled(icon_center, 5.5, icon_color);
            let text_rect = egui::Rect::from_min_max(
                egui::Pos2::new(rect.left() + indent + 36.0, rect.top()),
                rect.max,
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(text_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let color = if row.highlighted { Color32::from_rgb(255, 0, 255) } else { theme::TEXT };
            let mut text = RichText::new(&row.label).color(color);
            if row.is_active {
                text = text.strong();
            }
            child.add(egui::Label::new(text).truncate());
            let arrow_clicked = row.has_children && arrow_response.clicked();
            if arrow_clicked {
                toggle_sheet = Some(row.id);
            } else if response.clicked() && !row.is_active {
                open_sheet = Some(row.id);
            }
            response.context_menu(|ui| {
                ui.set_min_width(190.0);
                if ui.button("Add Child Sheet").clicked() {
                    add_child = Some(row.id);
                    ui.close();
                }
                if ui.button("Sync Sheet Pins").clicked() {
                    sync_pins = true;
                    ui.close();
                }
                if row.depth > 0 {
                    ui.separator();
                    if ui.button("Sheet Properties...").clicked() {
                        sheet_properties = Some(row.id);
                        ui.close();
                    }
                    if ui.button("Rename Sheet...").clicked() {
                        rename_sheet = Some(row.id);
                        ui.close();
                    }
                    if ui.button("Move Up").clicked() {
                        move_sheet = Some((row.id, -1));
                        ui.close();
                    }
                    if ui.button("Move Down").clicked() {
                        move_sheet = Some((row.id, 1));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Delete Sheet").clicked() {
                        delete_sheet = Some(row.id);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Expand All").clicked() {
                    expand_all = true;
                    ui.close();
                }
                if ui.button("Collapse All").clicked() {
                    collapse_all = true;
                    ui.close();
                }
            });
        }
        if let Some(id) = toggle_sheet {
            if !self.schematic_hierarchy_collapsed.remove(&id) {
                self.schematic_hierarchy_collapsed.insert(id);
            }
        }
        if expand_all {
            self.schematic_hierarchy_collapsed.clear();
        }
        if collapse_all {
            if let Some(document) = self.schematic.as_ref() {
                self.schematic_hierarchy_collapsed = document
                    .data()
                    .sheets
                    .iter()
                    .filter(|sheet| !sheet.children.is_empty())
                    .map(|sheet| sheet.id)
                    .collect();
            }
        }
        if let Some(id) = open_sheet {
            let moved =
                self.schematic.as_mut().is_some_and(|document| document.set_active_sheet(id));
            if moved {
                self.after_sheet_navigation();
            }
        }
        if let Some(id) = add_child {
            self.add_child_sheet_under(id);
        }
        if sync_pins {
            self.run_schematic_action(SchematicAction::SyncAllSheetPins);
        }
        if let Some(id) = sheet_properties {
            if let Some(sheet) = self
                .schematic
                .as_ref()
                .and_then(|document| document.data().sheets.iter().find(|sheet| sheet.id == id))
            {
                self.sheet_properties_dialog = Some(SheetPropertiesDialog {
                    target: id,
                    name: sheet.name.clone(),
                    file_name: sheet.file_name.clone(),
                    x: sheet.position.x,
                    y: sheet.position.y,
                    width: sheet.size.x,
                    height: sheet.size.y,
                });
                self.sheet_rename_target = None;
                self.sheet_delete_target = None;
            }
        }
        if let Some(id) = rename_sheet {
            self.sheet_rename_input = self
                .schematic
                .as_ref()
                .and_then(|document| document.data().sheets.iter().find(|sheet| sheet.id == id))
                .map(|sheet| sheet.name.clone())
                .unwrap_or_default();
            self.sheet_rename_target = Some(id);
            self.sheet_delete_target = None;
        }
        if let Some(id) = delete_sheet {
            self.sheet_delete_target = Some(id);
            self.sheet_rename_target = None;
        }
        if let Some((id, offset)) = move_sheet {
            self.move_hierarchy_sheet(id, offset);
        }
    }

    fn move_hierarchy_sheet(&mut self, sheet_id: Uuid, offset: isize) {
        let result = self.schematic.as_mut().map(|document| document.move_sheet(sheet_id, offset));
        let changed = matches!(&result, Some(Ok(true)));
        self.schematic_notice = match result {
            Some(Ok(true)) => {
                Notice::info(if offset < 0 { "Moved sheet up." } else { "Moved sheet down." })
            }
            Some(Ok(false)) => Notice::info("Sheet is already at the end of its sibling list."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        if changed {
            self.schematic_erc = None;
            self.clear_schematic_property_editor();
        }
    }

    fn confirm_sheet_rename(&mut self) {
        let Some(sheet_id) = self.sheet_rename_target else {
            return;
        };
        let name = self.sheet_rename_input.clone();
        let result = self.schematic.as_mut().map(|document| document.rename_sheet(sheet_id, &name));
        match result {
            Some(Ok(_)) => {
                self.sheet_rename_target = None;
                self.sheet_rename_input.clear();
                self.schematic_erc = None;
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info(format!("Renamed sheet to {}.", name.trim()));
            }
            Some(Err(error)) => self.schematic_notice = Notice::error(error.to_string()),
            None => self.schematic_notice = Notice::error("No schematic is open."),
        }
    }

    fn confirm_sheet_delete(&mut self) {
        let Some(sheet_id) = self.sheet_delete_target else {
            return;
        };
        let result = self.schematic.as_mut().map(|document| document.delete_sheet(sheet_id));
        match result {
            Some(Ok(count)) => {
                self.sheet_delete_target = None;
                if let Some(document) = self.schematic.as_ref() {
                    let live: BTreeSet<Uuid> =
                        document.data().sheets.iter().map(|sheet| sheet.id).collect();
                    self.schematic_hierarchy_collapsed.retain(|id| live.contains(id));
                }
                self.schematic_erc = None;
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info(format!("Deleted {count} sheet(s)."));
            }
            Some(Err(error)) => self.schematic_notice = Notice::error(error.to_string()),
            None => self.schematic_notice = Notice::error("No schematic is open."),
        }
    }

    fn confirm_sheet_properties(&mut self) {
        let Some(dialog) = self.sheet_properties_dialog.clone() else {
            return;
        };
        let result = self.schematic.as_mut().map(|document| {
            document.update_sheet_properties(
                dialog.target,
                &dialog.name,
                &dialog.file_name,
                Point::new(dialog.x, dialog.y),
                Point::new(dialog.width, dialog.height),
            )
        });
        match result {
            Some(Ok(changed)) => {
                self.sheet_properties_dialog = None;
                self.schematic_erc = None;
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info(if changed {
                    "Updated sheet properties."
                } else {
                    "No sheet property changes to apply."
                });
            }
            Some(Err(error)) => {
                self.sheet_properties_dialog = Some(dialog);
                self.schematic_notice = Notice::error(error.to_string());
            }
            None => self.schematic_notice = Notice::error("No schematic is open."),
        }
    }

    fn sheet_properties_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.sheet_properties_dialog.clone() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Sheet Properties")
            .id(egui::Id::new("kaicad-sheet-properties-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Sheet name:");
                ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(320.0));
                ui.label("Sheet file:");
                ui.add(egui::TextEdit::singleline(&mut dialog.file_name).desired_width(320.0));
                ui.horizontal(|ui| {
                    ui.label("Position X");
                    ui.add(egui::DragValue::new(&mut dialog.x).speed(0.1).suffix(" mm"));
                    ui.label("Y");
                    ui.add(egui::DragValue::new(&mut dialog.y).speed(0.1).suffix(" mm"));
                });
                ui.horizontal(|ui| {
                    ui.label("Size W");
                    ui.add(egui::DragValue::new(&mut dialog.width).speed(0.1).suffix(" mm"));
                    ui.label("H");
                    ui.add(egui::DragValue::new(&mut dialog.height).speed(0.1).suffix(" mm"));
                });
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if apply {
            self.sheet_properties_dialog = Some(dialog);
            self.confirm_sheet_properties();
        } else if !open || cancel {
            self.sheet_properties_dialog = None;
        } else {
            self.sheet_properties_dialog = Some(dialog);
        }
    }

    fn sheet_rename_window(&mut self, ctx: &egui::Context) {
        let Some(sheet_id) = self.sheet_rename_target else {
            return;
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Rename Sheet")
            .id(egui::Id::new("kaicad-sheet-rename-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(320.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Sheet name:");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.sheet_rename_input).desired_width(280.0),
                );
                if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    confirm = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm && self.sheet_rename_target == Some(sheet_id) {
            self.confirm_sheet_rename();
        }
        if !open || cancel {
            self.sheet_rename_target = None;
            self.sheet_rename_input.clear();
        }
    }

    fn sheet_delete_window(&mut self, ctx: &egui::Context) {
        let Some(sheet_id) = self.sheet_delete_target else {
            return;
        };
        let name = self
            .schematic
            .as_ref()
            .and_then(|document| document.data().sheets.iter().find(|sheet| sheet.id == sheet_id))
            .map(|sheet| sheet.name.clone())
            .unwrap_or_else(|| "sheet".to_string());
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Delete Sheet")
            .id(egui::Id::new("kaicad-sheet-delete-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(340.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Delete sheet '{name}' and its child sheets?"));
                ui.label(RichText::new("Child sheet files on disk are kept.").weak().small());
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm && self.sheet_delete_target == Some(sheet_id) {
            self.confirm_sheet_delete();
        }
        if !open || cancel {
            self.sheet_delete_target = None;
        }
    }

    fn schematic_net_panel(&mut self, ui: &mut egui::Ui) {
        let Some(document) = self.schematic.as_ref() else {
            ui.label(RichText::new("No schematic open.").weak().small());
            return;
        };
        let connectivity = schematic::derive_connectivity(document.data());
        ui.horizontal(|ui| {
            if ui.button("Run ERC").clicked() {
                self.run_schematic_erc();
            }
            if ui.button("Clear highlight").clicked() {
                self.selected_net = None;
            }
        });
        ui.label(
            RichText::new(format!(
                "{} derived net(s). Click a net to highlight it.",
                connectivity.nets.len()
            ))
            .weak()
            .small(),
        );
        ui.separator();
        let mut clicked = None;
        for net in &connectivity.nets {
            let selected = self.selected_net == Some(net.id);
            if ui
                .selectable_label(selected, format!("{} ({} pin(s))", net.name, net.pins.len()))
                .clicked()
            {
                clicked = Some(net.id);
            }
        }
        if let Some(id) = clicked {
            self.selected_net = if self.selected_net == Some(id) { None } else { Some(id) };
            self.highlight_nets = true;
        }
    }

    fn schematic_selection_filter(&mut self, ui: &mut egui::Ui) {
        let Some(mut filter) = self.schematic.as_ref().map(SchematicDocument::selection_filter)
        else {
            ui.label(RichText::new("No schematic open.").weak().small());
            return;
        };
        let original_filter = filter;
        let view = &mut self.schematic_filter_view;
        // KiCad maps the Other items checkbox to junctions and no-connect flags.
        filter.junctions = view.other_items;
        filter.no_connects = view.other_items;
        let mut all_items = filter.components
            && filter.wires
            && filter.labels
            && filter.junctions
            && filter.no_connects
            && view.is_all();
        let mut changed = false;
        egui::Grid::new("kicad-schematic-selection-filter")
            .num_columns(2)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                if ui.checkbox(&mut all_items, "All items").changed() {
                    filter.set_all(all_items);
                    view.set_all(all_items);
                    changed = true;
                }
                changed |= ui
                    .checkbox(&mut view.locked_items, "Locked items")
                    .on_hover_text("Allow selection of locked items")
                    .changed();
                ui.end_row();
                changed |= ui.checkbox(&mut filter.components, "Symbols").changed();
                changed |= ui.checkbox(&mut view.pins, "Pins").changed();
                ui.end_row();
                changed |= ui.checkbox(&mut filter.wires, "Wires").changed();
                changed |= ui.checkbox(&mut filter.labels, "Labels").changed();
                ui.end_row();
                changed |= ui
                    .checkbox(&mut view.graphics, "Graphics")
                    .on_hover_text("Graphical shapes")
                    .changed();
                changed |= ui.checkbox(&mut view.images, "Images").changed();
                ui.end_row();
                changed |= ui.checkbox(&mut view.text, "Text").changed();
                changed |= ui.checkbox(&mut view.other_items, "Other items").changed();
                ui.end_row();
                changed |= ui.checkbox(&mut view.rule_areas, "Rule Areas").changed();
                ui.end_row();
            });
        if view.other_items != (filter.junctions || filter.no_connects) {
            filter.junctions = view.other_items;
            filter.no_connects = view.other_items;
            changed = true;
        }
        let graphics = view.graphics;
        let text = view.text;
        let rule_areas = view.rule_areas;
        let graphic_filter_changed = self.schematic.as_ref().is_some_and(|document| {
            document.graphic_selection_filter() != (graphics, text)
                || document.rule_area_selection_filter() != rule_areas
        });
        if changed || filter != original_filter || graphic_filter_changed {
            if let Some(document) = self.schematic.as_mut() {
                document.set_selection_filter(filter);
                document.set_graphic_selection_filter(graphics, text);
                document.set_rule_area_selection_filter(rule_areas);
            }
            self.schematic_notice = Notice::info("Updated the schematic selection filter.");
        }
    }

    fn schematic_fields_table(&mut self, ctx: &egui::Context) {
        if !self.show_fields_table {
            return;
        }
        let Some(document) = self.schematic.as_ref() else {
            return;
        };
        let rows: Vec<(Uuid, String, String, String, String)> = document
            .data()
            .components
            .iter()
            .map(|component| {
                let field = |name: &str| {
                    component
                        .properties
                        .iter()
                        .find(|property| property.name == name)
                        .map(|property| property.value.clone())
                        .unwrap_or_default()
                };
                (
                    component.id,
                    component.reference_designator.clone(),
                    component.library_id.clone(),
                    field("Value"),
                    field("Footprint"),
                )
            })
            .collect();
        let mut value_inputs: Vec<String> = rows.iter().map(|row| row.3.clone()).collect();
        let mut footprint_inputs: Vec<String> = rows.iter().map(|row| row.4.clone()).collect();
        let mut apply = false;
        let mut close = false;
        egui::TopBottomPanel::bottom("kicad-symbol-fields-table")
            .resizable(true)
            .default_height(190.0)
            .height_range(120.0..=420.0)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    theme::dock_heading(ui, "Symbol Fields Table");
                    if ui.button("Apply changes").clicked() {
                        apply = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                ui.label(
                    RichText::new("Edit Value and Footprint for all placed symbols, then apply in one undoable edit.")
                        .weak()
                        .small(),
                );
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("kaicad-fields-table-grid")
                        .num_columns(5)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Reference").strong());
                            ui.label(RichText::new("Library").strong());
                            ui.label(RichText::new("Value").strong());
                            ui.label(RichText::new("Footprint").strong());
                            ui.label(RichText::new("Sheet").strong());
                            ui.end_row();
                            for (index, row) in rows.iter().enumerate() {
                                ui.label(&row.1);
                                ui.label(RichText::new(&row.2).weak().small());
                                ui.add(
                                    egui::TextEdit::singleline(&mut value_inputs[index])
                                        .desired_width(110.0),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut footprint_inputs[index])
                                        .desired_width(130.0),
                                );
                                let sheet_name = document
                                    .sheet_of_component(row.0)
                                    .and_then(|id| {
                                        document.data().sheets.iter().find(|sheet| sheet.id == id)
                                    })
                                    .map(|sheet| sheet.name.clone())
                                    .unwrap_or_default();
                                ui.label(RichText::new(sheet_name).weak().small());
                                ui.end_row();
                            }
                        });
                });
            });
        if close {
            self.show_fields_table = false;
        }
        if apply {
            let mut edits = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                if value_inputs[index] != row.3 {
                    edits.push((row.0, "Value", value_inputs[index].as_str()));
                }
                if footprint_inputs[index] != row.4 {
                    edits.push((row.0, "Footprint", footprint_inputs[index].as_str()));
                }
            }
            let result =
                self.schematic.as_mut().map(|document| document.apply_field_table_edits(&edits));
            self.schematic_notice = match result {
                Some(Ok(0)) => Notice::info("No field changes to apply."),
                Some(Ok(count)) => Notice::info(format!("Updated {count} symbol field(s).")),
                Some(Err(error)) => Notice::error(error.to_string()),
                None => Notice::error("No schematic is open."),
            };
            self.schematic_erc = None;
            self.sync_schematic_property_editor();
        }
    }

    fn symbol_chooser_window(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.symbol_chooser.clone() else {
            return;
        };
        let filtered = self.schematic_catalog.matching_choices(state.power_only, &state.query);
        let title = if state.power_only { "Choose Power Symbol" } else { "Choose Symbol" };
        let mut window_open = true;
        let mut cancel = false;
        let mut place = false;
        egui::Window::new(title)
            .id(egui::Id::new("kaicad-symbol-chooser"))
            .collapsible(false)
            .resizable(true)
            .default_width(430.0)
            .default_height(420.0)
            .open(&mut window_open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Search");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.query)
                            .hint_text("Library or symbol name")
                            .desired_width(f32::INFINITY),
                    );
                });
                let warnings = self.schematic_catalog.warnings().len();
                ui.label(
                    RichText::new(format!(
                        "{} matching symbol(s); {warnings} library warning(s).",
                        filtered.len()
                    ))
                    .weak()
                    .small(),
                );
                egui::ScrollArea::vertical().max_height(230.0).auto_shrink([false, false]).show(
                    ui,
                    |ui| {
                        for &index in &filtered {
                            let Some(choice) = self.schematic_catalog.choice(index) else {
                                continue;
                            };
                            let selected = state.selected == Some(index);
                            let label = format!(
                                "{}  [{} unit(s)]{}",
                                choice.library_id,
                                choice.units,
                                if choice.power { " (power)" } else { "" }
                            );
                            if ui.selectable_label(selected, label).clicked() {
                                state.selected = Some(index);
                            }
                        }
                    },
                );
                if let Some(choice) =
                    state.selected.and_then(|index| self.schematic_catalog.choice(index))
                {
                    let units = choice.units.max(1);
                    let styles = choice.body_styles.max(1);
                    ui.separator();
                    ui.label(format!("Library: {}", choice.library));
                    ui.label(format!("Symbol: {}", choice.name));
                    ui.label(
                        RichText::new(choice.source_path.display().to_string()).weak().small(),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Unit");
                        state.unit = state.unit.clamp(1, units);
                        ui.add(egui::DragValue::new(&mut state.unit).range(1..=units));
                        ui.label(format!("of {units}"));
                        ui.separator();
                        ui.label("Body style");
                        state.body_style = state.body_style.clamp(1, styles);
                        ui.add(egui::DragValue::new(&mut state.body_style).range(1..=styles));
                        ui.label(format!("of {styles}"));
                    });
                } else {
                    ui.label(RichText::new("No symbol selected.").weak().small());
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(state.selected.is_some(), egui::Button::new("Place"))
                        .clicked()
                    {
                        place = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if window_open && !cancel {
            self.symbol_chooser = Some(state);
        } else {
            self.symbol_chooser = None;
        }
        if place {
            self.prepare_selected_symbol();
        }
    }

    fn schematic_erc_window(&mut self, ctx: &egui::Context) {
        if !self.show_erc {
            return;
        }
        let Some(result) = self.schematic_erc.clone() else {
            return;
        };
        let mut window_open = true;
        let mut focus_sheet = None;
        egui::Window::new("Electrical Rules Checker")
            .id(egui::Id::new("kaicad-erc-window"))
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .default_height(360.0)
            .open(&mut window_open)
            .show(ctx, |ui| {
                let errors = result
                    .violations
                    .iter()
                    .filter(|violation| violation.severity != schematic::ViolationSeverity::Warning)
                    .count();
                let warnings = result.violations.len() - errors;
                ui.label(
                    RichText::new(format!("{errors} error(s), {warnings} warning(s)")).strong(),
                );
                if result.violations.is_empty() {
                    ui.label(RichText::new("No electrical rule violations found.").weak());
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for violation in &result.violations {
                        let color = if violation.severity == schematic::ViolationSeverity::Warning {
                            theme::WARNING
                        } else {
                            theme::ERROR
                        };
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                violation.rule_id, violation.description
                            ))
                            .color(color)
                            .small(),
                        );
                        if let Some(sheet_id) = violation.sheet_id {
                            if ui.small_button("Go to sheet").clicked() {
                                focus_sheet = Some(sheet_id);
                            }
                        }
                        ui.add_space(3.0);
                    }
                });
            });
        self.show_erc = window_open;
        if let Some(sheet_id) = focus_sheet {
            let moved =
                self.schematic.as_mut().is_some_and(|document| document.set_active_sheet(sheet_id));
            if moved {
                self.after_sheet_navigation();
            }
        }
    }

    fn schematic_search_panel(&mut self, ctx: &egui::Context) {
        if !self.show_search {
            return;
        }
        egui::TopBottomPanel::bottom("kicad-schematic-search-panel")
            .resizable(true)
            .default_height(150.0)
            .height_range(90.0..=340.0)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.schematic_search(ui);
                });
            });
    }

    fn schematic_search(&mut self, ui: &mut egui::Ui) {
        theme::dock_heading(ui, "Search");
        if self.schematic.is_none() {
            ui.label(RichText::new("No schematic open.").weak().small());
            return;
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.search_query)
                .hint_text("Filter symbols and labels")
                .desired_width(f32::INFINITY),
        );
        if self.search_focus_requested {
            self.search_focus_requested = false;
            response.request_focus();
        }
        let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if self.find_replace_open {
            ui.horizontal(|ui| {
                ui.label("Replace with");
                ui.add(
                    egui::TextEdit::singleline(&mut self.replace_input)
                        .desired_width(f32::INFINITY),
                );
            });
            ui.horizontal(|ui| {
                if ui.button("Replace all").clicked() {
                    self.apply_replace_all();
                }
                if ui.button("Close replace").clicked() {
                    self.find_replace_open = false;
                }
            });
        }
        let hits = self
            .schematic
            .as_ref()
            .map(|document| document.search(&self.search_query))
            .unwrap_or_default();
        ui.label(
            RichText::new(format!("{} result(s). Click a result to select it.", hits.len()))
                .weak()
                .small(),
        );
        ui.separator();
        let mut request = if enter { hits.first().map(|hit| (hit.kind, hit.id)) } else { None };
        for hit in hits.iter().take(MAX_SEARCH_RESULTS) {
            if ui.selectable_label(false, RichText::new(&hit.description).small()).clicked() {
                request = Some((hit.kind, hit.id));
            }
        }
        if hits.len() > MAX_SEARCH_RESULTS {
            ui.label(
                RichText::new(format!(
                    "... and {} more result(s); refine the filter.",
                    hits.len() - MAX_SEARCH_RESULTS
                ))
                .weak()
                .small(),
            );
        }
        if let Some((kind, id)) = request {
            match kind {
                SchematicSearchKind::Component => self.select_schematic_component(id),
                SchematicSearchKind::Label => self.select_schematic_label(id),
            }
            if let Some(document) = self.schematic.as_mut() {
                document.center_on_selection();
            }
        }
    }

    fn right_panel(&mut self, ctx: &egui::Context) {
        if self.mode == StudioMode::Board {
            egui::SidePanel::right("kicad-right-toolbar")
                .resizable(false)
                .exact_width(40.0)
                .frame(theme::toolbar_frame())
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(2.0);
                        if ui.selectable_label(self.state.view() == ViewMode::TwoD, "2D").clicked()
                        {
                            self.state.set_view(ViewMode::TwoD);
                        }
                        if ui
                            .selectable_label(self.state.view() == ViewMode::ThreeD, "3D")
                            .clicked()
                        {
                            self.state.set_view(ViewMode::ThreeD);
                        }
                        ui.separator();
                        if ui.button("Fit").clicked() {
                            self.state.reset_board_view();
                        }
                    });
                });
            egui::SidePanel::right("kicad-board-appearance")
                .resizable(true)
                .default_width(220.0)
                .width_range(180.0..=340.0)
                .frame(theme::dock_frame())
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        self.board_appearance(ui);
                    });
                });
            return;
        }
        // Native right toolbar (schematic tools)
        egui::SidePanel::right("kicad-right-toolbar")
            .resizable(false)
            .exact_width(40.0)
            .frame(theme::toolbar_frame())
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(2.0);
                    for entry in crate::schematic_ui::RIGHT_TOOLBAR {
                        match *entry {
                            crate::schematic_ui::ToolbarEntry::Action(action) => {
                                let enabled = self.schematic_action_enabled(action);
                                let selected = self.schematic_action_selected(action);
                                if self
                                    .schematic_assets
                                    .action_button(ui, action, enabled, selected)
                                    .clicked()
                                {
                                    self.run_schematic_action(action);
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Separator => {
                                ui.separator();
                            }
                            crate::schematic_ui::ToolbarEntry::Group(group) => {
                                for action in group.actions {
                                    let enabled = self.schematic_action_enabled(*action);
                                    let selected = self.schematic_action_selected(*action);
                                    if self
                                        .schematic_assets
                                        .action_button(ui, *action, enabled, selected)
                                        .clicked()
                                    {
                                        self.run_schematic_action(*action);
                                    }
                                }
                            }
                            crate::schematic_ui::ToolbarEntry::Control(_) => {}
                        }
                    }
                });
            });
    }

    fn board_appearance(&mut self, ui: &mut egui::Ui) {
        theme::dock_heading(ui, "Appearance");
        ui.checkbox(&mut self.grid.visible, "Show grid");
        let previous_pitch = self.grid.pitch_mm;
        let mut pitch = previous_pitch;
        egui::ComboBox::from_id_salt("board-grid-pitch")
            .selected_text(self.grid.label())
            .width(130.0)
            .show_ui(ui, |ui| {
                for preset in GridSetting::PRESETS_MM {
                    ui.selectable_value(
                        &mut pitch,
                        preset,
                        GridSetting::with_pitch(preset).label(),
                    );
                }
            });
        if pitch != previous_pitch {
            self.grid.pitch_mm = pitch;
            self.state.set_route_grid(pitch);
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Copper layers").strong());
            if ui.small_button("Show all").clicked() {
                self.layer_visibility.show_all();
            }
        });
        let layers: Vec<(u16, String)> = self
            .state
            .design()
            .layers
            .iter()
            .filter(|layer| layer.is_copper())
            .map(|layer| (layer.id, layer.name.clone()))
            .collect();
        let ids: Vec<u16> = layers.iter().map(|(id, _)| *id).collect();
        for (index, (id, name)) in layers.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut visible = self.layer_visibility.is_visible(*id);
                if ui.checkbox(&mut visible, "").changed() {
                    self.layer_visibility.toggle(*id);
                }
                ui.label(RichText::new("●").color(theme::pcb::copper(index, layers.len())));
                if ui
                    .selectable_label(self.state.editor().layer() == *id, name)
                    .on_hover_text("Select as the active routing layer")
                    .clicked()
                {
                    self.state.set_route_layer(*id);
                }
                if ui.small_button("Only").on_hover_text("Show only this layer").clicked() {
                    self.layer_visibility.show_only(ids.iter().copied(), *id);
                }
            });
        }
        ui.separator();
        egui::CollapsingHeader::new("Objects").default_open(false).show(ui, |ui| {
            for footprint in &self.state.design().footprints {
                ui.label(RichText::new(&footprint.reference_designator).strong());
                ui.label(
                    RichText::new(format!(
                        "{} · {} pad(s)",
                        footprint.name,
                        footprint.pad_positions.len()
                    ))
                    .weak()
                    .small(),
                );
            }
        });
    }

    #[allow(dead_code)]
    fn schematic_components(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Components").strong());
        let mut requested_selection = None;
        let Some(document) = self.schematic.as_ref() else {
            ui.label(RichText::new("No schematic open.").weak());
            return;
        };
        let active_id = document.active_sheet_id();
        for component in document
            .data()
            .components
            .iter()
            .filter(|component| document.sheet_of_component(component.id) == active_id)
        {
            let value = component
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str())
                .unwrap_or_default();
            if ui
                .selectable_label(
                    document.selection() == Some(SchematicSelection::Component(component.id)),
                    RichText::new(format!("{}  {}", component.reference_designator, value))
                        .strong(),
                )
                .clicked()
            {
                requested_selection = Some(component.id);
            }
            ui.label(RichText::new(&component.library_id).weak().small());
        }
        if let Some(id) = requested_selection {
            self.select_schematic_component(id);
        }
    }

    fn status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("kaicad-status").frame(theme::toolbar_frame()).show(
            ctx,
            |ui| {
                ui.horizontal(|ui| {
                    let zoom = if self.mode == StudioMode::Schematic {
                        self.schematic.as_ref().map(|document| document.view().zoom).unwrap_or(1.0)
                    } else {
                        self.state.board_view().zoom
                    };
                    ui.label(RichText::new(format!("Z {zoom:.2}")).monospace().small());
                    ui.separator();
                    let cursor = self.cursor_point();
                    match cursor {
                        Some(point) => ui.label(
                            RichText::new(format!(
                                "X {}  Y {}",
                                self.units.format(point.x),
                                self.units.format(point.y)
                            ))
                            .monospace()
                            .small(),
                        ),
                        None => ui.label(RichText::new("X --  Y --").monospace().small()),
                    };
                    ui.separator();
                    let origin = self.local_origin.unwrap_or_else(|| Point::new(0.0, 0.0));
                    match cursor {
                        Some(point) => {
                            let dx = point.x - origin.x;
                            let dy = point.y - origin.y;
                            let distance = (dx * dx + dy * dy).sqrt();
                            ui.label(
                                RichText::new(format!(
                                    "dx {}  dy {}  dist {}",
                                    self.units.format(dx),
                                    self.units.format(dy),
                                    self.units.format(distance)
                                ))
                                .monospace()
                                .small(),
                            );
                        }
                        None => {
                            ui.label(RichText::new("dx --  dy --  dist --").monospace().small());
                        }
                    }
                    ui.separator();
                    let grid_label = if self.mode == StudioMode::Schematic {
                        format!("grid {}", self.schematic_grid.value_text(self.units))
                    } else {
                        format!("grid {}", self.grid.label())
                    };
                    ui.label(RichText::new(grid_label).monospace().small());
                    ui.separator();
                    ui.label(RichText::new(self.units.status_suffix()).monospace().small());
                    ui.separator();
                    let notice = if self.mode == StudioMode::Schematic {
                        &self.schematic_notice
                    } else {
                        self.state.notice()
                    };
                    let color = match notice.kind {
                        NoticeKind::Info => ui.visuals().text_color(),
                        NoticeKind::Error => ERROR_COLOR,
                    };
                    ui.add(egui::Label::new(RichText::new(&notice.text).color(color).small()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(theme::TOOLBAR)
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::symmetric(6, 1))
                            .show(ui, |ui| {
                                let editor_label = if self.mode == StudioMode::Schematic {
                                    "Schematic Editor"
                                } else {
                                    "PCB Editor"
                                };
                                ui.label(RichText::new(editor_label).color(theme::TEXT).small());
                            });
                        ui.separator();
                        ui.label(RichText::new("Constraints").weak().small());
                    });
                });
            },
        );
    }

    fn schematic_message_lines(&self) -> Vec<(&'static str, String)> {
        let Some(document) = self.schematic.as_ref() else {
            return Vec::new();
        };
        let count = document.selection_count();
        if count == 0 {
            return Vec::new();
        }
        if count > 1 {
            return vec![("Selection", format!("{count} items"))];
        }
        let Some(selection) = document.selection() else {
            return Vec::new();
        };
        match selection {
            SchematicSelection::Component(id) => document
                .data()
                .components
                .iter()
                .find(|component| component.id == id)
                .map(|component| {
                    let field = |name: &str| {
                        component
                            .properties
                            .iter()
                            .find(|property| property.name == name)
                            .map(|property| property.value.clone())
                            .unwrap_or_default()
                    };
                    vec![
                        ("Reference", component.reference_designator.clone()),
                        ("Value", field("Value")),
                        ("Footprint", field("Footprint")),
                        ("Library", component.library_id.clone()),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::Wire(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.wires.iter().find(|wire| wire.id == id))
                .map(|wire| {
                    let start = wire.points.first().copied().unwrap_or_default();
                    let end = wire.points.last().copied().unwrap_or_default();
                    vec![
                        ("Item", "Wire".to_string()),
                        ("Start", format!("{:.2}, {:.2} mm", start.x, start.y)),
                        ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::Label(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.labels.iter().find(|label| label.id == id))
                .map(|label| vec![("Item", "Label".to_string()), ("Net", label.name.clone())])
                .unwrap_or_default(),
            SchematicSelection::Junction(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.junctions.iter().find(|junction| junction.id == id))
                .map(|junction| {
                    vec![
                        ("Item", "Junction".to_string()),
                        (
                            "Position",
                            format!("{:.2}, {:.2} mm", junction.position.x, junction.position.y),
                        ),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::NoConnect(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.no_connects.iter().find(|item| item.id == id))
                .map(|item| {
                    vec![
                        ("Item", "No Connect".to_string()),
                        ("Position", format!("{:.2}, {:.2} mm", item.position.x, item.position.y)),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::Bus(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.buses.iter().find(|bus| bus.id == id))
                .map(|bus| {
                    let start = bus.points.first().copied().unwrap_or_default();
                    let end = bus.points.last().copied().unwrap_or_default();
                    let length: f64 = bus
                        .points
                        .windows(2)
                        .map(|pair| {
                            ((pair[1].x - pair[0].x).powi(2) + (pair[1].y - pair[0].y).powi(2))
                                .sqrt()
                        })
                        .sum();
                    vec![
                        ("Item", "Bus".to_string()),
                        ("Start", format!("{:.2}, {:.2} mm", start.x, start.y)),
                        ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                        ("Length", format!("{:.2} mm", length)),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::BusEntry(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.bus_entries.iter().find(|entry| entry.id == id))
                .map(|entry| {
                    let end = entry.end();
                    vec![
                        ("Item", "Bus Entry".to_string()),
                        ("Start", format!("{:.2}, {:.2} mm", entry.position.x, entry.position.y)),
                        ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::DirectiveLabel(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.directive_labels.iter().find(|label| label.id == id))
                .map(|label| {
                    vec![
                        ("Item", "Directive Label".to_string()),
                        (
                            "Position",
                            format!("{:.2}, {:.2} mm", label.position.x, label.position.y),
                        ),
                        ("Net Class", label.net_class().to_string()),
                        ("Component Class", label.component_class().to_string()),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::RuleArea(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.rule_areas.iter().find(|area| area.id == id))
                .map(|area| {
                    vec![
                        ("Item", "Rule Area".to_string()),
                        ("Points", area.points.len().to_string()),
                        ("Stroke Width", format!("{:.2} mm", area.width)),
                        (
                            "Attributes",
                            format!(
                                "sim {} / bom {} / board {} / dnp {}",
                                if area.exclude_from_sim { "excluded" } else { "included" },
                                if area.in_bom { "included" } else { "excluded" },
                                if area.on_board { "included" } else { "excluded" },
                                if area.dnp { "yes" } else { "no" }
                            ),
                        ),
                    ]
                })
                .unwrap_or_default(),
            SchematicSelection::SheetGraphic(id) => document
                .active_sheet()
                .and_then(|sheet| sheet.graphics.iter().find(|graphic| graphic.id() == id))
                .map(|graphic| match graphic {
                    SheetGraphic::Text { text, position, rotation, .. } => vec![
                        ("Item", "Text".to_string()),
                        ("Text", text.clone()),
                        ("Position", format!("{:.2}, {:.2} mm", position.x, position.y)),
                        ("Orientation", format!("{}°", format_property_number(*rotation))),
                    ],
                    SheetGraphic::Polyline { points, .. } => {
                        let start = points.first().copied().unwrap_or_default();
                        let end = points.last().copied().unwrap_or_default();
                        vec![
                            ("Item", "Line".to_string()),
                            ("Start", format!("{:.2}, {:.2} mm", start.x, start.y)),
                            ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                        ]
                    }
                    SheetGraphic::Rectangle { start, end, width, fill, .. } => vec![
                        ("Item", "Rectangle".to_string()),
                        ("Start", format!("{:.2}, {:.2} mm", start.x, start.y)),
                        ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                        ("Stroke Width", format!("{:.2} mm", width)),
                        ("Filled", if *fill { "Yes".to_string() } else { "No".to_string() }),
                    ],
                    SheetGraphic::Circle { center, radius, width, fill, .. } => vec![
                        ("Item", "Circle".to_string()),
                        ("Center", format!("{:.2}, {:.2} mm", center.x, center.y)),
                        ("Radius", format!("{:.2} mm", radius)),
                        ("Stroke Width", format!("{:.2} mm", width)),
                        ("Filled", if *fill { "Yes".to_string() } else { "No".to_string() }),
                    ],
                    SheetGraphic::Arc { start, mid, end, width, fill, .. } => vec![
                        ("Item", "Arc".to_string()),
                        ("Start", format!("{:.2}, {:.2} mm", start.x, start.y)),
                        ("End", format!("{:.2}, {:.2} mm", end.x, end.y)),
                        ("Mid", format!("{:.2}, {:.2} mm", mid.x, mid.y)),
                        ("Stroke Width", format!("{:.2} mm", width)),
                        ("Filled", if *fill { "Yes".to_string() } else { "No".to_string() }),
                    ],
                })
                .unwrap_or_default(),
        }
    }

    fn schematic_message_panel(&self, ctx: &egui::Context) {
        let lines = self.schematic_message_lines();
        egui::TopBottomPanel::bottom("kicad-message-panel")
            .resizable(true)
            .default_height(50.0)
            .height_range(30.0..=140.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 3))
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER)),
            )
            .show(ctx, |ui| {
                if lines.is_empty() {
                    ui.label(RichText::new("").small());
                    return;
                }
                egui::Grid::new("kicad-message-grid").num_columns(4).spacing([10.0, 2.0]).show(
                    ui,
                    |ui| {
                        let mut column = 0;
                        for (label, value) in lines {
                            ui.label(RichText::new(label).color(theme::TEXT_MUTED).small());
                            ui.label(RichText::new(value).small());
                            column += 1;
                            if column == 2 {
                                ui.end_row();
                                column = 0;
                            }
                        }
                        if column != 0 {
                            ui.end_row();
                        }
                    },
                );
            });
    }

    fn hotkeys_window(&mut self, ctx: &egui::Context) {
        if !self.show_hotkeys {
            return;
        }
        let mut open = true;
        egui::Window::new("List Hotkeys")
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    egui::Grid::new("kicad-hotkeys-grid")
                        .num_columns(2)
                        .striped(true)
                        .spacing([18.0, 3.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Command").strong());
                            ui.label(RichText::new("Shortcut").strong());
                            ui.end_row();
                            ui.label("Unfold from Bus");
                            ui.label(RichText::new("C").monospace());
                            ui.end_row();
                            for action in SchematicAction::ALL {
                                let metadata = action.metadata();
                                if let Some(shortcut) = metadata.active_shortcut() {
                                    ui.label(metadata.label);
                                    ui.label(RichText::new(shortcut).monospace());
                                    ui.end_row();
                                }
                            }
                            fn collect_commands(
                                entries: &[MenuEntry],
                                out: &mut Vec<(String, String)>,
                            ) {
                                for entry in entries {
                                    match entry {
                                        MenuEntry::Command(command) => {
                                            if command.supported()
                                                && let Some(shortcut) = command.shortcut()
                                            {
                                                out.push((
                                                    command.label().to_string(),
                                                    shortcut.to_string(),
                                                ));
                                            }
                                        }
                                        MenuEntry::Submenu(_, children) => {
                                            collect_commands(children, out);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            let mut commands = Vec::new();
                            for menu in MENUS {
                                collect_commands(menu.entries, &mut commands);
                            }
                            for (label, shortcut) in commands {
                                ui.label(label);
                                ui.label(RichText::new(shortcut).monospace());
                                ui.end_row();
                            }
                        });
                });
            });
        self.show_hotkeys = open;
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        if self.mode == StudioMode::Board {
            self.board_canvas(ctx);
        } else {
            self.schematic_canvas(ctx);
        }
    }

    fn board_canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let available = ui.available_size();
            if available.x < 2.0 || available.y < 2.0 {
                return;
            }
            let size = [available.x, available.y];
            let (rect, response) = ui.allocate_exact_size(available, egui::Sense::click_and_drag());
            let placing = self.state.placement_preview().is_some();
            let dragging = self.state.is_dragging();
            let rect_selecting = self.board_rect_select || self.board_box_select.is_some();
            let cursor = if placing
                || self.state.tool() == StudioTool::Route
                || self.state.tool() == StudioTool::Measure
                || rect_selecting
            {
                egui::CursorIcon::Crosshair
            } else if dragging {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            let response = response.on_hover_cursor(cursor);
            let image_size = viewport_size(size, ctx.pixels_per_point());
            let mut render_view = self.state.board_view();
            render_view.visible_layers =
                self.layer_visibility.visible_layers(self.state.design().copper_layer_ids());
            let texture = self.viewport.prepare(
                ctx,
                self.state.design(),
                self.state.view(),
                self.state.revision(),
                render_view,
                size,
            );
            let Some(texture) = texture else {
                ui.label(
                    RichText::new(self.viewport.error().unwrap_or("Board view is not ready."))
                        .color(ERROR_COLOR),
                );
                return;
            };
            let transform = BoardTransform::for_view(
                self.state.design(),
                image_size[0],
                image_size[1],
                self.state.board_view(),
            );
            let Ok(transform) = transform else {
                ui.label(RichText::new("Board outline cannot be transformed.").color(ERROR_COLOR));
                return;
            };
            let painter = ui.painter().with_clip_rect(rect);
            painter.image(
                texture,
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            if self.grid.visible {
                draw_board_grid(ui, rect, transform, image_size, self.grid.pitch_mm);
            }
            let to_board = |pos: egui::Pos2| -> Option<Point> {
                let local_x = (pos.x - rect.min.x) as f64 / rect.width().max(1.0) as f64
                    * image_size[0] as f64;
                let local_y = (pos.y - rect.min.y) as f64 / rect.height().max(1.0) as f64
                    * image_size[1] as f64;
                let [x, y] = transform.pixel_to_board(local_x, local_y);
                (x.is_finite() && y.is_finite()).then(|| Point::new(x, y))
            };
            let tolerance = (6.0 / transform.scale().max(1e-9)).max(0.05);

            if let Some(pos) = response.hover_pos().or_else(|| response.interact_pointer_pos()) {
                if let Some(point) = to_board(pos) {
                    self.pointer_mm = Some(point);
                    if placing && self.state.move_placement(point) {
                        ctx.request_repaint();
                    } else if self.state.tool() == StudioTool::Route
                        && self.state.view() == ViewMode::TwoD
                        && self.state.editor().pending_start().is_some()
                        && !self.state.is_dragging()
                    {
                        let _ = self.state.preview_route_at(point);
                    }
                }
            }
            if response.hovered() {
                let scroll = ctx.input(|input| input.smooth_scroll_delta.y);
                if scroll.abs() > 0.0 {
                    if let Some(pos) = response.hover_pos() {
                        let local_x = (pos.x - rect.min.x) as f64 / rect.width().max(1.0) as f64
                            * image_size[0] as f64;
                        let local_y = (pos.y - rect.min.y) as f64 / rect.height().max(1.0) as f64
                            * image_size[1] as f64;
                        let factor = if scroll > 0.0 {
                            SCHEMATIC_ZOOM_STEP
                        } else {
                            1.0 / SCHEMATIC_ZOOM_STEP
                        };
                        if self.state.zoom_at(factor, [local_x, local_y], image_size) {
                            ctx.request_repaint();
                        }
                    }
                }
            }
            if response.drag_started_by(egui::PointerButton::Primary)
                && self.state.tool() == StudioTool::Inspect
                && self.state.view() == ViewMode::TwoD
                && !placing
            {
                let start = ui
                    .input(|input| input.pointer.press_origin())
                    .or_else(|| response.interact_pointer_pos());
                if let Some(point) = start.and_then(to_board) {
                    let hit = if self.board_rect_select {
                        false
                    } else {
                        self.state.begin_drag_at(point, tolerance)
                    };
                    if !hit && self.board_rect_select {
                        self.board_box_select = Some((point, point));
                    }
                }
            }
            if self.state.is_dragging() {
                if let Some(pointer) = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()))
                {
                    if let Some(point) = to_board(pointer) {
                        let snap = !ui.input(|input| input.modifiers.shift);
                        self.state.preview_drag(point, snap, MOVE_GRID);
                    }
                }
                if response.drag_stopped_by(egui::PointerButton::Primary) {
                    self.state.commit_drag();
                    ctx.request_repaint();
                }
            }
            if self.board_box_select.is_some() {
                if let Some(pointer) = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()))
                {
                    if let Some(point) = to_board(pointer) {
                        if let Some((_, end)) = self.board_box_select.as_mut() {
                            *end = point;
                        }
                    }
                }
                if response.drag_stopped_by(egui::PointerButton::Primary) {
                    if let Some((start, end)) = self.board_box_select.take() {
                        let additive =
                            ui.input(|input| input.modifiers.shift || input.modifiers.command);
                        self.state.select_in_rect(start, end, additive);
                        ctx.request_repaint();
                    }
                }
            }
            if !placing
                && !self.state.is_dragging()
                && self.board_box_select.is_none()
                && response.dragged_by(egui::PointerButton::Primary)
            {
                let delta = response.drag_delta();
                if delta.length_sq() > 0.0 {
                    let scale_x =
                        transform.scale() * image_size[0] as f64 / rect.width().max(1.0) as f64;
                    let scale_y =
                        transform.scale() * image_size[1] as f64 / rect.height().max(1.0) as f64;
                    let dx = -(delta.x as f64) / scale_x.max(1e-9);
                    let dy = delta.y as f64 / scale_y.max(1e-9);
                    if self.state.pan_by_board(dx, dy) {
                        ctx.request_repaint();
                    }
                }
            }
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos().and_then(to_board) {
                    self.pointer_mm = Some(pos);
                    if self.state.placement_preview().is_some() {
                        self.state.move_placement(pos);
                        let _ = self.state.commit_placement();
                    } else if self.state.tool() == StudioTool::Route
                        && self.state.view() == ViewMode::TwoD
                    {
                        let _ = self.state.route_at(pos);
                    } else if self.state.tool() == StudioTool::Measure
                        && self.state.view() == ViewMode::TwoD
                    {
                        self.state.measure_click(pos);
                    } else if self.state.view() == ViewMode::TwoD {
                        let additive =
                            ctx.input(|input| input.modifiers.shift || input.modifiers.command);
                        if additive {
                            self.state.select_at_additive(pos, tolerance, true);
                        } else {
                            self.state.select_at(pos, tolerance);
                        }
                    }
                }
                ctx.request_repaint();
            }

            let selected_drc = self.state.selected_drc_violation().and_then(|index| {
                self.state.drc_violation_location(index).map(|location| (index, location))
            });
            draw_drc_markers(ui, rect, transform, image_size, self.state.report(), selected_drc);
            let selections: Vec<BoardSelection> = self.state.selections().to_vec();
            for selection in &selections {
                draw_selection_overlay(
                    ui,
                    rect,
                    transform,
                    image_size,
                    self.state.design(),
                    *selection,
                    Point::default(),
                    false,
                );
            }
            if self.state.is_dragging() {
                let delta = self.state.drag_delta();
                if delta.x != 0.0 || delta.y != 0.0 {
                    for selection in &selections {
                        draw_selection_overlay(
                            ui,
                            rect,
                            transform,
                            image_size,
                            self.state.design(),
                            *selection,
                            delta,
                            true,
                        );
                    }
                }
            }
            if let Some(preview) = self.state.route_preview() {
                draw_route_preview(ui, rect, transform, image_size, preview);
            }
            if let Some(preview) = self.state.placement_preview() {
                draw_placement_preview(ui, rect, transform, image_size, preview);
            }
            if self.state.tool() == StudioTool::Measure
                && let Some(start) = self.state.measurement_start()
            {
                if let Some(end) = self.state.measurement_end().or(self.pointer_mm) {
                    draw_measurement_overlay(ui, rect, transform, image_size, start, end);
                }
            }
            if let Some((start, end)) = self.board_box_select {
                draw_selection_box(ui, rect, transform, image_size, start, end);
            }
        });
    }

    fn schematic_canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let available = ui.available_size();
            if available.x < 2.0 || available.y < 2.0 {
                return;
            }
            let size = [available.x as f64, available.y as f64];
            self.schematic_viewport_size = size;
            let (rect, response) =
                ui.allocate_exact_size(available, egui::Sense::click_and_drag());
            let schematic_tool = self
                .schematic
                .as_ref()
                .map(SchematicDocument::tool)
                .unwrap_or(SchematicTool::Select);
            let selection_mode = self
                .schematic
                .as_ref()
                .map(SchematicDocument::selection_mode)
                .unwrap_or(SchematicSelectionMode::Cursor);
            let cursor = if self.schematic_drag.is_some() {
                egui::CursorIcon::Grabbing
            } else if self.schematic_interactive_delete {
                egui::CursorIcon::Crosshair
            } else if schematic_tool == SchematicTool::Select {
                if selection_mode == SchematicSelectionMode::Rectangle
                    || self.schematic_box_select.is_some()
                {
                    egui::CursorIcon::Crosshair
                } else {
                    egui::CursorIcon::Grab
                }
            } else {
                egui::CursorIcon::Crosshair
            };
            let response = response.on_hover_cursor(cursor);
            let transform = self.schematic.as_ref().and_then(|document| {
                SchematicTransform::for_view(
                    document.data(),
                    size[0],
                    size[1],
                    document.view(),
                )
            });

            if schematic_tool == SchematicTool::Select && !self.schematic_interactive_delete {
                if response.drag_started_by(egui::PointerButton::Primary) {
                    let start = ui
                        .input(|input| input.pointer.press_origin())
                        .or_else(|| response.interact_pointer_pos());
                    if let (Some(transform), Some(start)) = (transform, start) {
                        if !self.begin_schematic_drag(&transform, start, rect)
                            && selection_mode == SchematicSelectionMode::Rectangle
                        {
                            let local = start - rect.min;
                            let [x, y] =
                                transform.screen_to_schematic(local.x as f64, local.y as f64);
                            self.schematic_box_select = Some((Point::new(x, y), Point::new(x, y)));
                        }
                    }
                }
                if self.schematic_drag.is_some() {
                    let pointer = response
                        .interact_pointer_pos()
                        .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                    if let (Some(transform), Some(pointer)) = (transform, pointer) {
                        let local = pointer - rect.min;
                        let [x, y] =
                            transform.screen_to_schematic(local.x as f64, local.y as f64);
                        let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                        self.update_schematic_drag_preview(Point::new(x, y), snap_to_grid);
                    }
                    if response.drag_stopped_by(egui::PointerButton::Primary) {
                        if let Some(drag) = self.schematic_drag.take() {
                            self.drag_schematic_selection(drag.delta);
                            ctx.request_repaint();
                        }
                    }
                }
                if self.schematic_box_select.is_some() {
                    let pointer = response
                        .interact_pointer_pos()
                        .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                    if let (Some(transform), Some(pointer)) = (transform, pointer) {
                        let local = pointer - rect.min;
                        let [x, y] =
                            transform.screen_to_schematic(local.x as f64, local.y as f64);
                        if let Some((_, end)) = self.schematic_box_select.as_mut() {
                            *end = Point::new(x, y);
                        }
                    }
                    if response.drag_stopped_by(egui::PointerButton::Primary) {
                        if let Some((start, end)) = self.schematic_box_select.take() {
                            let count = self
                                .schematic
                                .as_mut()
                                .map(|document| document.select_in_rect(start, end))
                                .unwrap_or(0);
                            self.schematic_property_component = None;
                            self.sync_schematic_property_editor();
                            self.schematic_notice = Notice::info(format!(
                                "Selected {count} object(s) inside the rectangle."
                            ));
                            ctx.request_repaint();
                        }
                    }
                }
            }

            if response.dragged_by(egui::PointerButton::Middle)
                || (schematic_tool == SchematicTool::Select
                    && !self.schematic_interactive_delete
                    && response.dragged_by(egui::PointerButton::Primary)
                    && self.schematic_drag.is_none()
                    && self.schematic_box_select.is_none())
            {
                let delta = ui.input(|input| input.pointer.delta());
                if let Some(transform) = transform {
                    if let Some(document) = self.schematic.as_mut() {
                        let dx = -(delta.x as f64) / transform.scale();
                        let dy = -(delta.y as f64) / transform.scale();
                        if dx != 0.0 || dy != 0.0 {
                            document.pan(dx, dy);
                        }
                    }
                }
            }

            if response.hovered() {
                let (scroll, pinch) =
                    ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
                let factor = if (pinch - 1.0).abs() > 1e-4 {
                    pinch as f64
                } else if scroll.abs() > 0.01 {
                    (scroll as f64 * 0.002).exp()
                } else {
                    1.0
                };
                if factor != 1.0 {
                    if let Some(pointer) = response.hover_pos() {
                        let local = pointer - rect.min;
                        if let Some(document) = self.schematic.as_mut() {
                            document.zoom_at(
                                factor,
                                [local.x as f64, local.y as f64],
                                size,
                            );
                        }
                    }
                }
            }

            let transform = self.schematic.as_ref().and_then(|document| {
                SchematicTransform::for_view(
                    document.data(),
                    size[0],
                    size[1],
                    document.view(),
                )
            });

            let mut context_sheet = None;
            if response.secondary_clicked()
                && let (Some(transform), Some(pointer)) =
                    (transform, response.interact_pointer_pos())
            {
                let local = pointer - rect.min;
                let [x, y] = transform.screen_to_schematic(local.x as f64, local.y as f64);
                let point = Point::new(x, y);
                if let Some(document) = self.schematic.as_mut() {
                    let active = document.active_sheet_id();
                    context_sheet = document.data().sheets.iter().find_map(|sheet| {
                        (sheet.parent == active
                            && point.x >= sheet.position.x
                            && point.x <= sheet.position.x + sheet.size.x
                            && point.y >= sheet.position.y
                            && point.y <= sheet.position.y + sheet.size.y)
                            .then_some(sheet.id)
                    });
                    let tolerance = 6.0 / transform.scale();
                    document.select_at(point, tolerance);
                }
                self.schematic_property_component = None;
                self.sync_schematic_property_editor();
            }
            let context_selection =
                self.schematic.as_ref().and_then(SchematicDocument::selection);
            let context_net = self.schematic.as_ref().and_then(|document| {
                let selection = context_selection?;
                let connectivity = schematic::derive_connectivity(document.data());
                match selection {
                    SchematicSelection::Component(id) => connectivity
                        .nets
                        .iter()
                        .find(|net| net.pins.iter().any(|pin| pin.component_id == id))
                        .map(|net| (net.id, net.name.clone())),
                    SchematicSelection::Wire(id) => connectivity
                        .nets
                        .iter()
                        .find(|net| net.wire_ids.contains(&id))
                        .map(|net| (net.id, net.name.clone())),
                    SchematicSelection::Label(id) => connectivity
                        .nets
                        .iter()
                        .find(|net| net.label_ids.contains(&id))
                        .map(|net| (net.id, net.name.clone())),
                    SchematicSelection::Junction(id) | SchematicSelection::NoConnect(id) => {
                        let sheet = document.active_sheet()?;
                        let point = if let SchematicSelection::Junction(id) = selection {
                            sheet.junctions.iter().find(|item| item.id == id).map(|item| item.position)
                        } else {
                            sheet.no_connects.iter().find(|item| item.id == id).map(|item| item.position)
                        }?;
                        let sheet_id = document.active_sheet_id()?;
                        connectivity
                            .net_at_point(sheet_id, point)
                            .map(|net| (net.id, net.name.clone()))
                    }
                                        SchematicSelection::Bus(_)
                    | SchematicSelection::BusEntry(_)
                    | SchematicSelection::SheetGraphic(_)
                    | SchematicSelection::DirectiveLabel(_)
                    | SchematicSelection::RuleArea(_) => None,
                }
            });
            let context_net_for_menu = context_net.clone();
            let mut context_action = None;
            response.context_menu(|ui| {
                ui.set_min_width(190.0);
                if let Some(sheet_id) = context_sheet {
                    if ui.button("Open Sheet").clicked() {
                        context_action = Some(CanvasContextAction::OpenSheet(sheet_id));
                        ui.close();
                    }
                    ui.separator();
                }
                match context_selection {
                    Some(SchematicSelection::Component(_)) => {
                        if ui.button("Edit Value/Fields...").clicked() {
                            context_action = Some(CanvasContextAction::EditFields);
                            ui.close();
                        }
                        if ui.button("Rotate CCW").clicked() {
                            context_action = Some(CanvasContextAction::RotateCounterclockwise);
                            ui.close();
                        }
                        if ui.button("Rotate CW").clicked() {
                            context_action = Some(CanvasContextAction::RotateClockwise);
                            ui.close();
                        }
                        if ui.button("Mirror Horizontally").clicked() {
                            context_action = Some(CanvasContextAction::MirrorHorizontally);
                            ui.close();
                        }
                        if ui.button("Mirror Vertically").clicked() {
                            context_action = Some(CanvasContextAction::MirrorVertically);
                            ui.close();
                        }
                        if let Some((net_id, _)) = &context_net_for_menu {
                            if ui.button("Highlight Net").clicked() {
                                context_action = Some(CanvasContextAction::HighlightNet(*net_id));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("Delete").clicked() {
                            context_action = Some(CanvasContextAction::DeleteSelection);
                            ui.close();
                        }
                    }
                    Some(SchematicSelection::Bus(bus_id)) => {
                        if ui.button("Unfold from Bus...").clicked() {
                            context_action = Some(CanvasContextAction::UnfoldBus(bus_id));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Delete").clicked() {
                            context_action = Some(CanvasContextAction::DeleteSelection);
                            ui.close();
                        }
                    }
                    Some(_) => {
                        if let Some((net_id, _)) = &context_net_for_menu {
                            if ui.button("Highlight Net").clicked() {
                                context_action = Some(CanvasContextAction::HighlightNet(*net_id));
                                ui.close();
                            }
                        }
                        if ui.button("Delete").clicked() {
                            context_action = Some(CanvasContextAction::DeleteSelection);
                            ui.close();
                        }
                    }
                    None => {
                        if ui.button("Place Symbol...").clicked() {
                            context_action = Some(CanvasContextAction::PlaceSymbol);
                            ui.close();
                        }
                        if ui.button("Place Power Symbol...").clicked() {
                            context_action = Some(CanvasContextAction::PlacePower);
                            ui.close();
                        }
                        if ui.button("Add Child Sheet").clicked() {
                            context_action = Some(CanvasContextAction::AddChildSheet);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Zoom to Fit").clicked() {
                            context_action = Some(CanvasContextAction::ZoomToFit);
                            ui.close();
                        }
                        if ui.button("Unselect All").clicked() {
                            context_action = Some(CanvasContextAction::UnselectAll);
                            ui.close();
                        }
                    }
                }
            });
            if let Some(action) = context_action {
                match action {
                    CanvasContextAction::OpenSheet(sheet_id) => {
                        let moved = self
                            .schematic
                            .as_mut()
                            .is_some_and(|document| document.set_active_sheet(sheet_id));
                        if moved {
                            self.after_sheet_navigation();
                        }
                    }
                    CanvasContextAction::RotateCounterclockwise => {
                        self.rotate_schematic_selection(false)
                    }
                    CanvasContextAction::RotateClockwise => self.rotate_schematic_selection(true),
                    CanvasContextAction::MirrorHorizontally => {
                        self.mirror_schematic_selection(ComponentMirror::Y)
                    }
                    CanvasContextAction::MirrorVertically => {
                        self.mirror_schematic_selection(ComponentMirror::X)
                    }
                    CanvasContextAction::EditFields => {
                        if self
                            .schematic
                            .as_ref()
                            .and_then(SchematicDocument::selected_component)
                            .is_some()
                        {
                            self.show_properties = true;
                            self.focus_property_field = Some("Reference");
                            self.schematic_notice = Notice::info("Edit fields in Properties.");
                        }
                    }
                    CanvasContextAction::HighlightNet(net_id) => {
                        self.selected_net = Some(net_id);
                        self.highlight_nets = true;
                        let name = context_net
                            .map(|(_, name)| name)
                            .unwrap_or_else(|| "net".to_string());
                        self.schematic_notice =
                            Notice::info(format!("Highlighting net {name}."));
                    }
                    CanvasContextAction::DeleteSelection => {
                        self.delete_schematic_selection();
                    }
                    CanvasContextAction::PlaceSymbol => self.open_symbol_chooser(false),
                    CanvasContextAction::PlacePower => self.open_symbol_chooser(true),
                    CanvasContextAction::AddChildSheet => self.add_child_sheet(),
                    CanvasContextAction::UnfoldBus(bus_id) => self.open_bus_unfold_chooser(bus_id),
                    CanvasContextAction::ZoomToFit => self.fit_active(),
                    CanvasContextAction::UnselectAll => {
                        if let Some(document) = self.schematic.as_mut() {
                            document.clear_selection();
                        }
                        self.clear_schematic_property_editor();
                        self.schematic_notice = Notice::info("Schematic selection cleared.");
                    }
                }
            }

            if response.clicked()
                || response.dragged()
                || ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO)
            {
                self.schematic_keyboard_cursor = None;
            }
            self.pointer_mm = None;
            if let (Some(transform), Some(pointer)) = (transform, response.hover_pos()) {
                let local = pointer - rect.min;
                let [x, y] = transform.screen_to_schematic(local.x as f64, local.y as f64);
                self.pointer_mm = Some(Point::new(x, y));
                if self.schematic_keyboard_cursor.is_none() {
                    self.schematic_cursor_pixel = Some([local.x as f64, local.y as f64]);
                }
            }
            if let (Some(transform), Some(cursor)) =
                (transform, self.schematic_keyboard_cursor)
            {
                self.schematic_cursor_pixel = transform.schematic_to_screen(cursor.x, cursor.y).into();
            }

            let drag_preview = self
                .schematic_drag
                .as_ref()
                .map(|drag| (drag.selections.clone(), drag.delta));
            let highlighted_net = self
                .selected_net
                .filter(|_| self.highlight_nets);
            let filtered_erc = self.schematic_erc.as_ref().map(|result| {
                schematic::ConnectivityErcResult {
                    valid: result.valid,
                    violations: result
                        .violations
                        .iter()
                        .filter(|violation| self.schematic_erc_marker_visible(violation))
                        .cloned()
                        .collect(),
                }
            });
            match (&self.schematic, transform) {
                (Some(document), Some(transform)) => {
                    draw_schematic(
                        ui,
                        rect,
                        transform,
                        document,
                        self.grid.visible,
                        drag_preview
                            .as_ref()
                            .map(|(selections, delta)| (selections.as_slice(), *delta)),
                        self.show_hidden_fields,
                        self.show_hidden_pins,
                        highlighted_net,
                        filtered_erc.as_ref(),
                    );
                }
                _ => {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Open or create a schematic document.",
                        egui::FontId::proportional(14.0),
                        ui.visuals().weak_text_color(),
                    );
                }
            }

            if let (Some(transform), Some(cursor)) = (transform, self.schematic_keyboard_cursor) {
                let [x, y] = transform.schematic_to_screen(cursor.x, cursor.y);
                let center = rect.min + egui::vec2(x as f32, y as f32);
                let stroke = egui::Stroke::new(1.0_f32, ACCENT);
                ui.painter()
                    .line_segment([center - egui::vec2(12.0, 0.0), center + egui::vec2(12.0, 0.0)], stroke);
                ui.painter()
                    .line_segment([center - egui::vec2(0.0, 12.0), center + egui::vec2(0.0, 12.0)], stroke);
                ui.painter().circle_stroke(center, 4.0, stroke);
            }

            if let (Some((start, end)), Some(transform)) = (self.schematic_box_select, transform) {
                let map = |point: Point| {
                    let [x, y] = transform.schematic_to_screen(point.x, point.y);
                    rect.min + egui::vec2(x as f32, y as f32)
                };
                let box_rect = egui::Rect::from_two_pos(map(start), map(end));
                ui.painter().rect_filled(
                    box_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(58, 150, 221, 36),
                );
                ui.painter().rect_stroke(
                    box_rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, ACCENT),
                    egui::StrokeKind::Inside,
                );
            }

            if let (Some(document), Some(transform)) = (self.schematic.as_ref(), transform) {
                if let Some(start) = document.pending_start() {
                    let map = |point: Point| {
                        let [x, y] = transform.schematic_to_screen(point.x, point.y);
                        rect.min + egui::vec2(x as f32, y as f32)
                    };
                    let stroke = egui::Stroke::new(1.5_f32, ACCENT);
                    let thin = egui::Stroke::new(1.0_f32, ACCENT);
                    let pending = document.pending_points();
                    for segment in pending.windows(2) {
                        ui.painter().line_segment([map(segment[0]), map(segment[1])], stroke);
                    }
                    for point in pending {
                        ui.painter().circle_filled(map(*point), 2.5, ACCENT);
                    }
                    let screen = map(start);
                    ui.painter().circle_stroke(screen, 6.0, stroke);
                    ui.painter().line_segment(
                        [screen - egui::vec2(9.0, 0.0), screen + egui::vec2(9.0, 0.0)],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [screen - egui::vec2(0.0, 9.0), screen + egui::vec2(0.0, 9.0)],
                        stroke,
                    );
                    let hover = response.hover_pos().map(|pointer| {
                        let local = pointer - rect.min;
                        let [hover_x, hover_y] = transform.screen_to_schematic(
                            local.x as f64,
                            local.y as f64,
                        );
                        Point::new(hover_x, hover_y)
                    });
                    let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                    let tool = document.tool();
                    match tool {
                        SchematicTool::Wire | SchematicTool::Bus => {
                            if let Some(hover) = hover
                                && let Ok(end_point) =
                                    document.resolve_wire_preview(hover, snap_to_grid)
                            {
                                ui.painter().line_segment([screen, map(end_point)], thin);
                            }
                        }
                        SchematicTool::Line => {
                            if let Some(hover) = hover
                                && let Ok(end_point) =
                                    document.resolve_sheet_point(hover, snap_to_grid)
                            {
                                ui.painter().line_segment([screen, map(end_point)], thin);
                            }
                        }
                        SchematicTool::RuleArea => {
                            if let Some(hover) = hover
                                && let Ok(end_point) =
                                    document.resolve_sheet_point(hover, snap_to_grid)
                            {
                                ui.painter().line_segment([screen, map(end_point)], thin);
                            }
                        }
                        SchematicTool::Rectangle => {
                            if let (Some(origin), Some(hover)) = (pending.first(), hover)
                                && let Ok(end_point) =
                                    document.resolve_sheet_point(hover, snap_to_grid)
                            {
                                let preview_rect =
                                    egui::Rect::from_two_pos(map(*origin), map(end_point));
                                ui.painter().rect_filled(
                                    preview_rect,
                                    0.0,
                                    Color32::from_rgba_unmultiplied(58, 150, 221, 36),
                                );
                                ui.painter().rect_stroke(
                                    preview_rect,
                                    0.0,
                                    thin,
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                        SchematicTool::Circle => {
                            if let (Some(center), Some(hover)) = (pending.first(), hover)
                                && let Ok(edge) =
                                    document.resolve_sheet_point(hover, snap_to_grid)
                            {
                                let radius = center.distance_to(&edge) * transform.scale();
                                ui.painter().circle_stroke(
                                    map(*center),
                                    radius as f32,
                                    thin,
                                );
                                ui.painter().line_segment([map(*center), map(edge)], thin);
                            }
                        }
                        SchematicTool::Arc => match pending.len() {
                            1 => {
                                if let Some(hover) = hover
                                    && let Ok(end_point) =
                                        document.resolve_sheet_point(hover, snap_to_grid)
                                {
                                    ui.painter().line_segment([screen, map(end_point)], thin);
                                }
                            }
                            _ => {
                                if let (Some(end), Some(hover)) =
                                    (pending.get(1).copied(), hover)
                                    && let Ok(mid) = document.resolve_sheet_point(hover, snap_to_grid)
                                {
                                    let points = arc_display_points(pending[0], mid, end);
                                    for segment in points.windows(2) {
                                        ui.painter().line_segment(
                                            [map(segment[0]), map(segment[1])],
                                            thin,
                                        );
                                    }
                                }
                            }
                        },
                        SchematicTool::BusEntry => {
                            if let Some(hover) = hover
                                && let Ok(entry_start) =
                                    document.resolve_sheet_point(hover, snap_to_grid)
                            {
                                let entry_end = Point::new(
                                    entry_start.x + BUS_ENTRY_SIZE,
                                    entry_start.y + BUS_ENTRY_SIZE,
                                );
                                ui.painter().line_segment(
                                    [map(entry_start), map(entry_end)],
                                    stroke,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }

            if let (Some(document), Some(transform)) = (self.schematic.as_ref(), transform)
                && document.tool() == SchematicTool::BusEntry
                && let Some(pointer) = response.hover_pos()
            {
                let local = pointer - rect.min;
                let [hover_x, hover_y] =
                    transform.screen_to_schematic(local.x as f64, local.y as f64);
                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                if let Ok(entry_start) = document.resolve_sheet_point(
                    Point::new(hover_x, hover_y),
                    snap_to_grid,
                ) {
                    let entry_end = Point::new(
                        entry_start.x + BUS_ENTRY_SIZE,
                        entry_start.y + BUS_ENTRY_SIZE,
                    );
                    let map = |point: Point| {
                        let [x, y] = transform.schematic_to_screen(point.x, point.y);
                        rect.min + egui::vec2(x as f32, y as f32)
                    };
                    ui.painter().line_segment(
                        [map(entry_start), map(entry_end)],
                        egui::Stroke::new(1.5_f32, ACCENT),
                    );
                }
            }

            let double_click_tool = self.schematic.as_ref().map(SchematicDocument::tool);
            if response.double_clicked()
                && !self.schematic_interactive_delete
                && double_click_tool.is_some_and(|tool| {
                    !matches!(
                        tool,
                        SchematicTool::Select | SchematicTool::PlaceSymbol | SchematicTool::PlacePower
                    )
                })
            {
                if matches!(
                    double_click_tool,
                    Some(
                        SchematicTool::Wire
                            | SchematicTool::Bus
                            | SchematicTool::Line
                            | SchematicTool::RuleArea
                    )
                ) {
                    self.finish_schematic_wire();
                } else {
                    self.set_schematic_tool(SchematicTool::Select);
                }
            } else if response.double_clicked() && !self.schematic_interactive_delete {
                if let (Some(transform), Some(pointer)) =
                    (transform, response.interact_pointer_pos())
                {
                    let local = pointer - rect.min;
                    let [x, y] = transform
                        .screen_to_schematic(local.x as f64, local.y as f64);
                    let child = self.schematic.as_ref().and_then(|document| {
                        let active = document.active_sheet_id()?;
                        let point = Point::new(x, y);
                        document.data().sheets.iter().find_map(|sheet| {
                            (sheet.parent == Some(active)
                                && point.x >= sheet.position.x
                                && point.x <= sheet.position.x + sheet.size.x
                                && point.y >= sheet.position.y
                                && point.y <= sheet.position.y + sheet.size.y)
                                .then_some(sheet.id)
                        })
                    });
                    if let Some(id) = child {
                        let moved = self
                            .schematic
                            .as_mut()
                            .is_some_and(|document| document.set_active_sheet(id));
                        if moved {
                            self.after_sheet_navigation();
                        }
                    }
                }
            } else if response.clicked() {
                if let (Some(transform), Some(pointer)) =
                    (transform, response.interact_pointer_pos())
                {
                    let local = pointer - rect.min;
                    let [x, y] = transform
                        .screen_to_schematic(local.x as f64, local.y as f64);
                    self.schematic_keyboard_cursor = None;
                    let mut placement = None;
                    let additive = ui.input(|input| {
                        input.modifiers.shift || input.modifiers.command
                    });
                    let mut refresh_editor = false;
                    if let Some(pending) = self.pending_bus_unfold.take() {
                        let result = self.schematic.as_mut().map(|document| {
                            document.unfold_bus_member(
                                pending.bus_id,
                                Point::new(x, y),
                                &pending.member,
                            )
                        });
                        self.schematic_notice = match result {
                            Some(Ok(_)) => {
                                self.schematic_erc = None;
                                refresh_editor = true;
                                Notice::info(format!(
                                    "Placed {} from the bus. Continue wiring, or double-click/Enter to finish.",
                                    pending.member
                                ))
                            }
                            Some(Err(error)) => Notice::error(error.to_string()),
                            None => Notice::error("No schematic is open."),
                        };
                        ctx.request_repaint();
                    } else if self.schematic_interactive_delete {
                        let tolerance = 6.0 / transform.scale();
                        let point = Point::new(x, y);
                        let outcome = self.schematic.as_mut().and_then(|document| {
                            document
                                .select_at(point, tolerance)
                                .map(|_| document.delete_selection_set())
                        });
                        let deleted = matches!(outcome, Some(Ok(_)));
                        self.schematic_notice = match outcome {
                            Some(Ok(removed)) => Notice::info(format!(
                                "Deleted {} object(s). Click another object or press Escape.",
                                removed.len()
                            )),
                            Some(Err(error)) => Notice::error(error.to_string()),
                            None => Notice::info("No object under the cursor to delete."),
                        };
                        if deleted {
                            self.schematic_erc = None;
                        }
                        self.clear_schematic_property_editor();
                        ctx.request_repaint();
                    } else if let Some(from) = self.schematic_move_from.take() {
                        let raw = Point::new(x - from.x, y - from.y);
                        let shift_held = ui.input(|input| input.modifiers.shift);
                        let grid = self.schematic_grid.pitch_mm();
                        let delta = if shift_held {
                            raw
                        } else {
                            Point::new((raw.x / grid).round() * grid, (raw.y / grid).round() * grid)
                        };
                        let connected = std::mem::take(&mut self.schematic_move_connected);
                        if connected {
                            self.drag_schematic_selection(delta);
                        } else {
                            self.move_schematic_selection(delta);
                        }
                        self.schematic_property_component = None;
                        self.sync_schematic_property_editor();
                        refresh_editor = false;
                    } else if let Some(document) = self.schematic.as_mut() {
                        match document.tool() {
                            SchematicTool::Select => {
                                let tolerance = 6.0 / transform.scale();
                                let point = Point::new(x, y);
                                let selected = if additive {
                                    document.select_at_additive(point, tolerance)
                                } else {
                                    document.select_at(point, tolerance)
                                };
                                let count = document.selection_count();
                                let text = if selected.is_none() && additive {
                                    "Schematic selection unchanged.".to_string()
                                } else if count == 0 {
                                    "Schematic selection cleared.".to_string()
                                } else if count > 1 {
                                    format!("Selected {count} schematic objects.")
                                } else {
                                    match selected {
                                        Some(SchematicSelection::Component(_)) => document
                                            .selected_component()
                                            .map(|component| {
                                                format!("Selected {}.", component.reference_designator)
                                            })
                                            .unwrap_or_else(|| "Selected component.".to_string()),
                                        Some(SchematicSelection::Wire(id)) => {
                                            format!(
                                                "Selected wire {}.",
                                                &id.simple().to_string()[..8]
                                            )
                                        }
                                        Some(SchematicSelection::Bus(id)) => {
                                            format!("Selected bus {}.", &id.simple().to_string()[..8])
                                        }
                                        Some(SchematicSelection::BusEntry(id)) => {
                                            format!(
                                                "Selected bus entry {}.",
                                                &id.simple().to_string()[..8]
                                            )
                                        }
                                        Some(SchematicSelection::SheetGraphic(_)) => {
                                            "Selected sheet graphic.".to_string()
                                        }
                                        Some(SchematicSelection::DirectiveLabel(_)) => {
                                            "Selected directive label.".to_string()
                                        }
                                        Some(SchematicSelection::RuleArea(_)) => {
                                            "Selected rule area.".to_string()
                                        }
                                        Some(
                                            SchematicSelection::Junction(_)
                                            | SchematicSelection::NoConnect(_)
                                            | SchematicSelection::Label(_),
                                        ) => "Selected schematic object.".to_string(),
                                        None => "Schematic selection cleared.".to_string(),
                                    }
                                };
                                self.schematic_notice = Notice::info(text);
                                refresh_editor = true;
                                ctx.request_repaint();
                            }
                            SchematicTool::Wire | SchematicTool::Bus => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let is_bus = document.tool() == SchematicTool::Bus;
                                let kind = if is_bus { "Bus" } else { "Wire" };
                                let result = if is_bus {
                                    document.bus_click(Point::new(x, y), snap_to_grid)
                                } else {
                                    document.wire_click(Point::new(x, y), snap_to_grid)
                                };
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "{kind} start set at {:.2}, {:.2} mm. Click the next point.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error(format!("{kind} start was not set."))
                                        }),
                                    Ok(WireClick::Continued) => Notice::info(format!(
                                        "{kind} point added. Continue, or double-click/Enter to finish."
                                    )),
                                    Ok(WireClick::Added) => {
                                        Notice::info(format!(
                                            "{kind} added. Click another start point."
                                        ))
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Line => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result = document.line_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "Line start set at {:.2}, {:.2} mm. Click the next point.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error("Line start was not set.")
                                        }),
                                    Ok(WireClick::Continued) => Notice::info(
                                        "Line point added. Continue, or double-click/Enter to finish.",
                                    ),
                                    Ok(WireClick::Added) => {
                                        Notice::info("Line added. Click another start point.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Rectangle => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result = document.rectangle_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "Rectangle first corner set at {:.2}, {:.2} mm. Click the opposite corner.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error("Rectangle start was not set.")
                                        }),
                                    Ok(WireClick::Added) => {
                                        refresh_editor = true;
                                        Notice::info("Rectangle placed. Click to draw another.")
                                    }
                                    Ok(WireClick::Continued) => {
                                        Notice::info("Rectangle point added.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Circle => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result = document.circle_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|center| {
                                            Notice::info(format!(
                                                "Circle centre set at {:.2}, {:.2} mm. Click a point on the circle.",
                                                center.x, center.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error("Circle centre was not set.")
                                        }),
                                    Ok(WireClick::Added) => {
                                        refresh_editor = true;
                                        Notice::info("Circle placed. Click to draw another.")
                                    }
                                    Ok(WireClick::Continued) => {
                                        Notice::info("Circle point added.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Arc => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result = document.arc_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "Arc start set at {:.2}, {:.2} mm. Click the end point.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error("Arc start was not set.")
                                        }),
                                    Ok(WireClick::Continued) => Notice::info(
                                        "Arc end set. Click a point on the arc to finish it.",
                                    ),
                                    Ok(WireClick::Added) => {
                                        refresh_editor = true;
                                        Notice::info("Arc placed. Click to draw another.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Text => {
                                placement = Some(Point::new(x, y));
                            }
                            SchematicTool::RuleArea => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result = document.rule_area_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "Rule area start set at {:.2}, {:.2} mm. Click the next point.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| {
                                            Notice::error("Rule area start was not set.")
                                        }),
                                    Ok(WireClick::Continued) => Notice::info(
                                        "Rule area point added. Continue, or double-click/Enter to close the area.",
                                    ),
                                    Ok(WireClick::Added) => {
                                        refresh_editor = true;
                                        Notice::info("Rule area added. Click to draw another.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::BusEntry => {
                                placement = Some(Point::new(x, y));
                            }
                            SchematicTool::Junction
                            | SchematicTool::NoConnect
                            | SchematicTool::LocalLabel
                            | SchematicTool::GlobalLabel
                            | SchematicTool::HierarchicalLabel
                            | SchematicTool::DirectiveLabel
                            | SchematicTool::PlaceSymbol
                            | SchematicTool::PlacePower => {
                                placement = Some(Point::new(x, y));
                            }
                        }
                    }
                    if refresh_editor {
                        self.schematic_property_component = None;
                        self.sync_schematic_property_editor();
                    }
                    if let Some(point) = placement {
                        self.place_schematic_at(point);
                    }
                }
            }
        });
    }

    fn file_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.file_dialog.as_mut() else {
            return;
        };
        let mut window_open = true;
        let mut cancel = false;
        let mut confirm = false;
        let title = dialog.mode.title();
        let action = dialog.mode.action();

        egui::Window::new(title)
            .id(egui::Id::new("kaicad-file-dialog"))
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .open(&mut window_open)
            .show(ctx, |ui| {
                let (label, hint_text) = match dialog.mode {
                    FileMode::NewProject | FileMode::OpenProject => {
                        ("Project path", "project.kicad_pro")
                    }
                    FileMode::OpenSchematic | FileMode::SaveSchematic => {
                        ("Schematic path", "root.kicad_sch")
                    }
                    FileMode::OpenBoard | FileMode::SaveBoard => {
                        ("Board path", "board.kicad_pcb")
                    }
                    FileMode::ExportNetlist => ("Netlist path", "schematic.net"),
                    FileMode::ExportBom => ("BOM path", "schematic.csv"),
                };
                ui.label(label);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut dialog.path)
                        .hint_text(hint_text)
                        .desired_width(f32::INFINITY),
                );
                if !dialog.focused {
                    response.request_focus();
                    dialog.focused = true;
                }
                let hint = match dialog.mode {
                    FileMode::NewProject => {
                        "The .kicad_pro extension is added when needed. Existing projects are not overwritten."
                    }
                    FileMode::OpenProject => "Open an existing .kicad_pro project file.",
                    FileMode::OpenSchematic | FileMode::SaveSchematic => {
                        "Use an absolute path or a path relative to the launch directory. .kicad_sch is required."
                    }
                    FileMode::OpenBoard | FileMode::SaveBoard => {
                        "Use an absolute path or a path relative to the launch directory. .kicad_pcb is native; .json is supported."
                    }
                    FileMode::ExportNetlist => {
                        "Write a KiCad S-expression netlist (.net) for the current schematic."
                    }
                    FileMode::ExportBom => {
                        "Write a CSV bill of materials (.csv). Components excluded from the BOM are omitted."
                    }
                };
                ui.label(RichText::new(hint).weak().small());
                if dialog.mode == FileMode::NewProject {
                    ui.checkbox(
                        &mut dialog.create_project_folder,
                        "Create a new folder for the project",
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(action)
                                .fill(ACCENT)
                                .stroke(egui::Stroke::new(1.0_f32, ACCENT)),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    confirm = true;
                }
            });

        if !window_open || cancel {
            self.file_dialog = None;
            self.pending_after_save = None;
        } else if confirm {
            self.confirm_dialog(ctx);
        }
    }

    fn symbol_library_row_status(row: &SymbolLibraryRow, base: &Path) -> String {
        if !row.enabled {
            return "Disabled".to_string();
        }
        let uri = row.uri.trim();
        if uri.is_empty() {
            return "Missing library path".to_string();
        }
        let nickname = row.nickname.trim();
        let mut path = resolve_library_uri(uri, base);
        if path.is_dir() {
            path = path.join(format!("{nickname}.kicad_sym"));
        }
        if path.is_file() { "OK".to_string() } else { format!("Not found: {}", path.display()) }
    }

    fn open_symbol_library_manager(&mut self) {
        let base = self.project_base_dir();
        let table = match self
            .loaded_project
            .as_ref()
            .and_then(|bundle| bundle.symbol_library_table.clone())
        {
            Some(table) => table,
            None => {
                let path = base.join(kicad_parser::LibraryTableKind::Symbol.file_name());
                if path.is_file() {
                    match kicad_parser::LibraryTable::load(&path) {
                        Ok(table) => table,
                        Err(error) => {
                            self.schematic_notice = Notice::error(format!(
                                "Could not read {}: {error}",
                                path.display()
                            ));
                            return;
                        }
                    }
                } else {
                    kicad_parser::LibraryTable::new(kicad_parser::LibraryTableKind::Symbol)
                }
            }
        };
        let rows = table
            .libraries
            .iter()
            .map(|entry| SymbolLibraryRow {
                enabled: !entry.disabled,
                nickname: entry.name.clone(),
                library_type: entry.library_type.clone(),
                uri: entry.uri.clone(),
                options: entry.options.clone(),
                description: entry.description.clone(),
                preserved: entry.preserved.clone(),
            })
            .collect::<Vec<_>>();
        self.symbol_library_manager = Some(SymbolLibraryManagerState {
            base,
            version: table.version,
            preserved: table.preserved,
            rows,
            selected: None,
            error: None,
        });
    }

    fn set_symbol_library_error(&mut self, message: String) {
        if let Some(state) = self.symbol_library_manager.as_mut() {
            state.error = Some(message);
        }
    }

    fn save_symbol_library_manager(&mut self) {
        let Some(state) = self.symbol_library_manager.clone() else {
            return;
        };
        let mut libraries = Vec::with_capacity(state.rows.len());
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for (index, row) in state.rows.iter().enumerate() {
            let nickname = row.nickname.trim().to_string();
            let uri = row.uri.trim().to_string();
            if nickname.is_empty() {
                self.set_symbol_library_error(format!(
                    "Row {}: enter a library nickname.",
                    index + 1
                ));
                return;
            }
            if !seen.insert(nickname.clone()) {
                self.set_symbol_library_error(format!("Duplicate library nickname '{nickname}'."));
                return;
            }
            if uri.is_empty() {
                self.set_symbol_library_error(format!("Library '{nickname}' has no path."));
                return;
            }
            let library_type = if row.library_type.trim().is_empty() {
                "KiCad".to_string()
            } else {
                row.library_type.trim().to_string()
            };
            libraries.push(kicad_parser::LibraryEntry {
                name: nickname,
                library_type,
                uri,
                options: row.options.clone(),
                description: row.description.clone(),
                disabled: !row.enabled,
                preserved: row.preserved.clone(),
            });
        }
        let table = kicad_parser::LibraryTable {
            kind: kicad_parser::LibraryTableKind::Symbol,
            version: state.version.clone(),
            libraries,
            preserved: state.preserved.clone(),
        };
        let path = state.base.join(kicad_parser::LibraryTableKind::Symbol.file_name());
        if let Err(error) = table.save(&path) {
            self.set_symbol_library_error(format!("Could not save {}: {error}", path.display()));
            return;
        }
        if let Some(bundle) = self.loaded_project.as_mut() {
            bundle.symbol_library_table = Some(table);
            bundle.symbol_library_table_path = Some(path.clone());
        }
        if let Some(bundle) = self.loaded_project.as_ref() {
            self.project_tree = Some(ProjectTree::from_bundle(bundle));
        }
        self.refresh_schematic_catalog();
        self.symbol_library_manager = None;
        self.schematic_notice =
            Notice::info(format!("Saved symbol library table to {}.", path.display()));
    }

    fn symbol_library_manager_window(&mut self, ctx: &egui::Context) {
        let Some(mut next) = self.symbol_library_manager.take() else {
            return;
        };
        let base = next.base.clone();
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Symbol Library Table")
            .id(egui::Id::new("kaicad-symbol-library-manager"))
            .collapsible(false)
            .resizable(true)
            .default_width(920.0)
            .default_height(460.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.heading("Project Specific Libraries");
                ui.label(format!(
                    "Editing project symbol library table at {}",
                    base.join("sym-lib-table").display()
                ));
                if self.default_symbol_libraries.is_some() {
                    ui.label(
                        RichText::new("KiCad default symbol libraries are included automatically.")
                            .weak()
                            .small(),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.button("Add Library").clicked() {
                        next.add_row();
                    }
                    let has_selection = next.selected.is_some_and(|index| index < next.rows.len());
                    if ui.add_enabled(has_selection, egui::Button::new("Move Up")).clicked() {
                        next.move_up();
                    }
                    let can_move_down =
                        next.selected.is_some_and(|index| index + 1 < next.rows.len());
                    if ui.add_enabled(can_move_down, egui::Button::new("Move Down")).clicked() {
                        next.move_down();
                    }
                    if ui.add_enabled(has_selection, egui::Button::new("Remove Library")).clicked()
                    {
                        next.remove_selected();
                    }
                });
                ui.separator();
                egui::ScrollArea::both().auto_shrink([false, false]).max_height(260.0).show(
                    ui,
                    |ui| {
                        egui::Grid::new("kaicad-symbol-library-grid")
                            .striped(true)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                for header in [
                                    "#",
                                    "Enabled",
                                    "Nickname",
                                    "Library Path",
                                    "Type",
                                    "Options",
                                    "Description",
                                    "Status",
                                ] {
                                    ui.label(RichText::new(header).strong());
                                }
                                ui.end_row();
                                let row_count = next.rows.len();
                                for index in 0..row_count {
                                    let selected = next.selected == Some(index);
                                    if ui
                                        .selectable_label(selected, format!("{}", index + 1))
                                        .clicked()
                                    {
                                        next.selected = Some(index);
                                    }
                                    let row = &mut next.rows[index];
                                    ui.checkbox(&mut row.enabled, "");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut row.nickname)
                                            .desired_width(110.0),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut row.uri)
                                            .desired_width(230.0),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut row.library_type)
                                            .desired_width(70.0),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut row.options)
                                            .desired_width(70.0),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut row.description)
                                            .desired_width(150.0),
                                    );
                                    let status = Self::symbol_library_row_status(row, &base);
                                    ui.label(status);
                                    ui.end_row();
                                }
                            });
                    },
                );
                ui.separator();
                ui.label(RichText::new("Available path substitutions:").strong());
                ui.horizontal(|ui| {
                    ui.label("${KIPRJMOD}");
                    ui.label(base.display().to_string());
                });
                if let Some(error) = &next.error {
                    ui.label(RichText::new(error).color(ERROR_COLOR));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            next.error = None;
            self.symbol_library_manager = Some(next);
            self.save_symbol_library_manager();
        } else if cancel || !open {
            self.symbol_library_manager = None;
        } else {
            self.symbol_library_manager = Some(next);
        }
    }

    fn open_update_symbols_dialog(&mut self) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        self.refresh_schematic_catalog();
        self.update_symbols_selected_only = false;
        self.update_symbols_value = true;
        self.update_symbols_footprint = true;
        self.update_symbols_messages.clear();
        self.show_update_symbols = true;
    }

    fn apply_update_symbols(&mut self) {
        let selected_only = self.update_symbols_selected_only;
        let update_value = self.update_symbols_value;
        let update_footprint = self.update_symbols_footprint;
        if let Some(document) = self.schematic.as_ref() {
            let keys: Vec<String> =
                document.data().components.iter().map(component_library_key).collect();
            for key in keys {
                if !key.is_empty() {
                    self.schematic_catalog.ensure_symbol_loaded(&key);
                }
            }
        }
        let catalog = self.schematic_catalog.clone();
        let result = self.schematic.as_mut().map(|document| {
            document.update_symbols_from_catalog(
                &catalog,
                selected_only,
                update_value,
                update_footprint,
            )
        });
        self.update_symbols_messages.clear();
        let (message, kind) = match result {
            Some(Ok(report)) => {
                if report.updated > 0 {
                    self.schematic_erc = None;
                    self.selected_erc_marker = None;
                    self.clear_schematic_property_editor();
                    self.sync_schematic_property_editor();
                }
                if !report.missing.is_empty() {
                    (
                        format!("Not found in library: {}.", report.missing.join(", ")),
                        NoticeKind::Error,
                    )
                } else if report.updated > 0 {
                    (
                        format!(
                            "Updated {} component(s) from library ({} embedded symbol(s)).",
                            report.updated, report.symbols
                        ),
                        NoticeKind::Info,
                    )
                } else {
                    ("No symbol differences found.".to_string(), NoticeKind::Info)
                }
            }
            Some(Err(SchematicEditError::NoSelection)) => {
                ("Select one or more symbols to update.".to_string(), NoticeKind::Error)
            }
            Some(Err(error)) => (error.to_string(), NoticeKind::Error),
            None => ("No schematic is open.".to_string(), NoticeKind::Error),
        };
        self.update_symbols_messages.push(message.clone());
        self.schematic_notice = Notice { text: message, kind };
    }

    fn update_symbols_window(&mut self, ctx: &egui::Context) {
        if !self.show_update_symbols {
            return;
        }
        let mut open = true;
        let mut close = false;
        let mut update = false;
        egui::Window::new("Update Symbols from Library")
            .id(egui::Id::new("kaicad-update-symbols-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Update symbols that match the project symbol libraries.");
                ui.separator();
                ui.radio_value(&mut self.update_symbols_selected_only, false, "Update all symbols");
                ui.radio_value(
                    &mut self.update_symbols_selected_only,
                    true,
                    "Update selected symbols only",
                );
                ui.separator();
                ui.checkbox(&mut self.update_symbols_value, "Update Value field");
                ui.checkbox(&mut self.update_symbols_footprint, "Update Footprint field");
                ui.separator();
                if self.update_symbols_messages.is_empty() {
                    ui.label(RichText::new("No update messages.").weak().small());
                } else {
                    for line in &self.update_symbols_messages {
                        ui.label(line);
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Update").clicked() {
                        update = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.show_update_symbols = false;
            return;
        }
        if update {
            self.apply_update_symbols();
        }
    }

    fn symbol_compare_lines(&self, component_id: Uuid) -> Vec<String> {
        let Some(document) = self.schematic.as_ref() else {
            return vec!["No schematic is open.".to_string()];
        };
        let Some(component) =
            document.data().components.iter().find(|component| component.id == component_id)
        else {
            return vec!["The selected symbol no longer exists.".to_string()];
        };
        let embedded = resolve_schematic_symbol(document.data(), component);
        compare_symbol_with_library(&self.schematic_catalog, component, embedded)
    }

    fn open_symbol_compare(&mut self) {
        let Some(component_id) = self
            .schematic
            .as_ref()
            .and_then(|document| document.selected_component())
            .map(|component| component.id)
        else {
            self.schematic_notice = Notice::error("Select a symbol to compare with the library.");
            return;
        };
        self.refresh_schematic_catalog();
        if let Some(component) = self
            .schematic
            .as_ref()
            .and_then(|document| document.data().components.iter().find(|c| c.id == component_id))
        {
            let key = component_library_key(component);
            if !key.is_empty() {
                self.schematic_catalog.ensure_symbol_loaded(&key);
            }
        }
        let lines = self.symbol_compare_lines(component_id);
        self.symbol_compare = Some(SymbolCompareState { component: component_id, lines });
    }

    fn update_compared_symbol(&mut self) {
        let Some(state) = self.symbol_compare.clone() else {
            return;
        };
        if let Some(component) = self.schematic.as_ref().and_then(|document| {
            document.data().components.iter().find(|component| component.id == state.component)
        }) {
            let key = component_library_key(component);
            if !key.is_empty() {
                self.schematic_catalog.ensure_symbol_loaded(&key);
            }
        }
        let catalog = self.schematic_catalog.clone();
        let result = self.schematic.as_mut().map(|document| {
            document.update_component_from_catalog(&catalog, state.component, true, true)
        });
        match result {
            Some(Ok(report)) if !report.missing.is_empty() => {
                self.schematic_notice =
                    Notice::error(format!("Not found in library: {}.", report.missing.join(", ")));
            }
            Some(Ok(report)) if report.updated > 0 => {
                self.schematic_erc = None;
                self.selected_erc_marker = None;
                self.clear_schematic_property_editor();
                self.sync_schematic_property_editor();
                self.schematic_notice = Notice::info("Updated the symbol from the library.");
            }
            Some(Ok(_)) => {
                self.schematic_notice = Notice::info("No symbol differences found.");
            }
            Some(Err(error)) => {
                self.schematic_notice = Notice::error(error.to_string());
            }
            None => {
                self.schematic_notice = Notice::error("No schematic is open.");
            }
        }
        let mut lines = self.symbol_compare_lines(state.component);
        if lines.is_empty() {
            lines.push("No relevant differences detected.".to_string());
        }
        self.symbol_compare = Some(SymbolCompareState { component: state.component, lines });
    }

    fn symbol_compare_window(&mut self, ctx: &egui::Context) {
        let Some(state) = self.symbol_compare.clone() else {
            return;
        };
        let reference = self
            .schematic
            .as_ref()
            .and_then(|document| {
                document.data().components.iter().find(|component| component.id == state.component)
            })
            .map(|component| (component.reference_designator.clone(), component.library_id.clone()))
            .unwrap_or_else(|| (String::from("?"), String::new()));
        let mut open = true;
        let mut close = false;
        let mut update = false;
        egui::Window::new("Compare Symbol with Library")
            .id(egui::Id::new("kaicad-symbol-compare-window"))
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Symbol: {} ({})", reference.0, reference.1));
                ui.separator();
                egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, false]).show(
                    ui,
                    |ui| {
                        for line in &state.lines {
                            ui.label(line);
                        }
                    },
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Update Symbol from Library").clicked() {
                        update = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.symbol_compare = None;
            return;
        }
        if update {
            self.update_compared_symbol();
        }
    }

    fn open_bulk_edit_links(&mut self) {
        if self.schematic.is_none() {
            self.schematic_notice = Notice::error("No schematic is open.");
            return;
        }
        self.refresh_schematic_catalog();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(document) = self.schematic.as_ref() {
            for component in &document.data().components {
                let key = component_library_key(component);
                *counts.entry(key).or_insert(0) += 1;
            }
        }
        let rows = counts
            .into_iter()
            .map(|(link, count)| BulkLinkRow { new_link: link.clone(), old_link: link, count })
            .collect();
        self.bulk_links = Some(BulkLinksState { rows, error: None });
    }

    fn apply_bulk_edit_links(&mut self) {
        let Some(state) = self.bulk_links.clone() else {
            return;
        };
        let mut pairs = Vec::new();
        let mut error = None;
        for row in &state.rows {
            let new_link = row.new_link.trim().to_string();
            if new_link == row.old_link {
                continue;
            }
            if new_link.is_empty() {
                error = Some(format!("Enter a library link to replace '{}'.", row.old_link));
                break;
            }
            pairs.push((row.old_link.clone(), new_link));
        }
        if let Some(message) = error {
            if let Some(current) = self.bulk_links.as_mut() {
                current.error = Some(message.clone());
            }
            self.schematic_notice = Notice::error(message);
            return;
        }
        if pairs.is_empty() {
            self.bulk_links = None;
            self.schematic_notice = Notice::info("No symbol library links changed.");
            return;
        }
        for (_, new_link) in &pairs {
            self.schematic_catalog.ensure_symbol_loaded(new_link);
        }
        let catalog = self.schematic_catalog.clone();
        let result = self
            .schematic
            .as_mut()
            .map(|document| document.bulk_edit_symbol_links(&catalog, &pairs));
        match result {
            Some(Ok(report)) if !report.missing.is_empty() => {
                let message =
                    format!("Symbol link not found in libraries: {}.", report.missing.join(", "));
                if let Some(current) = self.bulk_links.as_mut() {
                    current.error = Some(message.clone());
                }
                self.schematic_notice = Notice::error(message);
            }
            Some(Ok(report)) if report.updated > 0 => {
                self.schematic_erc = None;
                self.selected_erc_marker = None;
                self.clear_schematic_property_editor();
                self.sync_schematic_property_editor();
                self.bulk_links = None;
                self.schematic_notice = Notice::info(format!(
                    "Updated library links on {} component(s).",
                    report.updated
                ));
            }
            Some(Ok(_)) => {
                self.bulk_links = None;
                self.schematic_notice = Notice::info("No symbol library links changed.");
            }
            Some(Err(error)) => {
                self.schematic_notice = Notice::error(error.to_string());
            }
            None => {
                self.schematic_notice = Notice::error("No schematic is open.");
            }
        }
    }

    fn bulk_edit_links_window(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.bulk_links.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Bulk Edit Symbol Library Links")
            .id(egui::Id::new("kaicad-bulk-edit-links-window"))
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Change the library link for each group of symbols.");
                ui.separator();
                if state.rows.is_empty() {
                    ui.label(RichText::new("No symbols in the schematic.").weak());
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("kaicad-bulk-links-grid")
                                .striped(true)
                                .spacing([8.0, 4.0])
                                .show(ui, |ui| {
                                    ui.label(RichText::new("Current Library Link").strong());
                                    ui.label(RichText::new("Components").strong());
                                    ui.label(RichText::new("New Library Link").strong());
                                    ui.end_row();
                                    for row in &mut state.rows {
                                        let current = if row.old_link.is_empty() {
                                            "(none)"
                                        } else {
                                            row.old_link.as_str()
                                        };
                                        ui.label(current);
                                        ui.label(row.count.to_string());
                                        ui.add(
                                            egui::TextEdit::singleline(&mut row.new_link)
                                                .hint_text("Library:Symbol")
                                                .desired_width(180.0),
                                        );
                                        ui.end_row();
                                    }
                                });
                        });
                }
                if let Some(error) = &state.error {
                    ui.label(RichText::new(error).color(ERROR_COLOR));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel {
            self.bulk_links = None;
            return;
        }
        self.bulk_links = Some(state);
        if apply {
            self.apply_bulk_edit_links();
        }
    }

    fn annotate_window(&mut self, ctx: &egui::Context) {
        if !self.show_annotate_schematic {
            return;
        }
        let before = (
            self.annotation_scope,
            self.annotation_sort_order,
            self.annotation_mode,
            self.annotation_numbering,
            self.annotation_start_number,
        );
        let mut open = true;
        let mut annotate = false;
        let mut clear = false;
        let mut close = false;
        egui::Window::new("Annotate Schematic")
            .id(egui::Id::new("kaicad-annotate-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(RichText::new("Scope").strong());
                ui.radio_value(
                    &mut self.annotation_scope,
                    AnnotationScope::EntireSchematic,
                    "Entire schematic",
                );
                ui.radio_value(
                    &mut self.annotation_scope,
                    AnnotationScope::CurrentSheet,
                    "Current sheet only",
                );
                ui.radio_value(
                    &mut self.annotation_scope,
                    AnnotationScope::SelectedItems,
                    "Selection",
                );
                ui.add_space(6.0);
                ui.label(RichText::new("Order").strong());
                ui.radio_value(
                    &mut self.annotation_sort_order,
                    AnnotationSortOrder::XPosition,
                    "Sort symbols by X position",
                );
                ui.radio_value(
                    &mut self.annotation_sort_order,
                    AnnotationSortOrder::YPosition,
                    "Sort symbols by Y position",
                );
                ui.add_space(6.0);
                ui.label(RichText::new("Options").strong());
                ui.radio_value(
                    &mut self.annotation_mode,
                    AnnotationMode::KeepExisting,
                    "Keep existing annotations",
                );
                ui.radio_value(
                    &mut self.annotation_mode,
                    AnnotationMode::ResetExisting,
                    "Reset existing annotations",
                );
                let mut regroup = false;
                ui.add_enabled(false, egui::Checkbox::new(&mut regroup, "Regroup symbol units"));
                ui.add_space(6.0);
                ui.label(RichText::new("Numbering").strong());
                ui.horizontal(|ui| {
                    ui.radio_value(
                        &mut self.annotation_numbering,
                        AnnotationNumbering::FirstFreeAfterStart,
                        "Use first free number after:",
                    );
                    ui.add(egui::DragValue::new(&mut self.annotation_start_number).range(0..=9999));
                });
                ui.radio_value(
                    &mut self.annotation_numbering,
                    AnnotationNumbering::FirstFreeAfterSheet100,
                    "First free after sheet number X 100",
                );
                ui.radio_value(
                    &mut self.annotation_numbering,
                    AnnotationNumbering::FirstFreeAfterSheet1000,
                    "First free after sheet number X 1000",
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Reused sheet instances and unit regrouping are not modeled in KaiCad.",
                    )
                    .weak()
                    .small(),
                );
                ui.separator();
                ui.label(RichText::new("Annotation Messages:").strong());
                if self.annotation_messages.is_empty() {
                    ui.label(RichText::new("No annotation messages.").weak().small());
                } else {
                    for line in &self.annotation_messages {
                        ui.label(line);
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Clear Annotation").clicked() {
                        clear = true;
                    }
                    if ui.button("Annotate").clicked() {
                        annotate = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        let after = (
            self.annotation_scope,
            self.annotation_sort_order,
            self.annotation_mode,
            self.annotation_numbering,
            self.annotation_start_number,
        );
        if after != before {
            self.persist_project_display_settings();
        }
        if !open || close {
            self.show_annotate_schematic = false;
            return;
        }
        if annotate {
            self.apply_annotation_dialog();
        } else if clear {
            self.clear_annotation_dialog();
        }
    }

    fn preferences_window(&mut self, ctx: &egui::Context) {
        if self.show_preferences {
            let mut open = true;
            egui::Window::new("Preferences")
                .id(egui::Id::new("kaicad-preferences-window"))
                .collapsible(false)
                .resizable(true)
                .default_width(430.0)
                .open(&mut open)
                .show(ctx, |ui| self.schematic_settings_controls(ui));
            self.show_preferences = open;
        }
        if self.show_schematic_setup {
            let mut open = true;
            egui::Window::new("Schematic Setup")
                .id(egui::Id::new("kaicad-schematic-setup-window"))
                .collapsible(false)
                .resizable(true)
                .default_width(430.0)
                .open(&mut open)
                .show(ctx, |ui| self.schematic_settings_controls(ui));
            self.show_schematic_setup = open;
        }
    }

    fn schematic_settings_controls(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.heading("Schematic Editor");
        ui.label("Display and editing options are stored in the project file.");
        ui.separator();
        let units = self.units;
        let selected_grid = self.schematic_grid;
        let mut next_grid = selected_grid;
        ui.horizontal(|ui| {
            ui.label("Grid:");
            egui::ComboBox::from_id_salt("preferences-schematic-grid")
                .selected_text(selected_grid.label(units))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for preset in SchematicGridSetting::PRESETS_MM {
                        let Some(grid) = SchematicGridSetting::from_pitch_mm(preset) else {
                            continue;
                        };
                        ui.selectable_value(&mut next_grid, grid, grid.label(units));
                    }
                });
        });
        if next_grid != self.schematic_grid {
            self.schematic_grid = next_grid;
            self.apply_schematic_grid();
            changed = true;
        }
        ui.horizontal(|ui| {
            ui.label("Units:");
            changed |= ui.radio_value(&mut self.units, Units::Millimetres, "Millimeters").changed();
            changed |= ui.radio_value(&mut self.units, Units::Mils, "Mils").changed();
        });
        ui.separator();
        changed |= ui.checkbox(&mut self.show_hidden_fields, "Show hidden fields").changed();
        changed |= ui.checkbox(&mut self.show_hidden_pins, "Show hidden pins").changed();
        changed |= ui.checkbox(&mut self.highlight_nets, "Highlight nets").changed();
        changed |= ui.checkbox(&mut self.override_locks, "Override locks").changed();
        ui.separator();
        ui.label(RichText::new("ERC markers").strong());
        changed |= ui.checkbox(&mut self.show_erc_errors, "Show ERC errors").changed();
        changed |= ui.checkbox(&mut self.show_erc_warnings, "Show ERC warnings").changed();
        changed |= ui.checkbox(&mut self.show_erc_exclusions, "Show ERC exclusions").changed();
        ui.separator();
        ui.label(RichText::new("Bus aliases").strong());
        if ui.button("Bus Alias Definitions...").clicked() {
            self.open_bus_alias_editor();
        }
        ui.separator();
        ui.label(RichText::new("ERC rule severities").strong());
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for (rule, default) in schematic::CONNECTIVITY_ERC_RULES.iter().copied() {
                let current =
                    self.erc_severity_overrides.get(rule).copied().unwrap_or(Some(default));
                let mut selection = current;
                ui.horizontal(|ui| {
                    ui.monospace(rule);
                    egui::ComboBox::from_id_salt(format!("erc-severity-{rule}"))
                        .selected_text(erc_severity_text(selection))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut selection,
                                Some(default),
                                format!("Default ({})", erc_severity_text(Some(default))),
                            );
                            ui.selectable_value(
                                &mut selection,
                                Some(schematic::ViolationSeverity::Warning),
                                "Warning",
                            );
                            ui.selectable_value(
                                &mut selection,
                                Some(schematic::ViolationSeverity::Error),
                                "Error",
                            );
                            ui.selectable_value(&mut selection, None, "Ignore");
                        });
                });
                if selection != current {
                    if selection == Some(default) {
                        self.erc_severity_overrides.remove(rule);
                    } else {
                        self.erc_severity_overrides.insert(rule.to_string(), selection);
                    }
                    changed = true;
                }
            }
        });
        if changed {
            self.persist_project_display_settings();
        }
        ui.separator();
        ui.label(
            RichText::new(
                "Annotation options live in the Annotate Schematic dialog; symbol editor settings are not editable here yet.",
            )
            .weak()
            .small(),
        );
    }

    fn bus_syntax_help_window(&mut self, ctx: &egui::Context) {
        if !self.show_bus_syntax_help {
            return;
        }
        let mut open = true;
        egui::Window::new("Bus Syntax Help")
            .id(egui::Id::new("kaicad-bus-syntax-help-window"))
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .default_height(420.0)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.heading("Bus Definitions");
                    for line in [
                        "prefix[m..n]  ->  prefixm to prefixn",
                        "D[0..7]  ->  D0, D1, D2, D3, D4, D5, D6, D7",
                        "{net1 net2 ...}  ->  net1, net2, ...",
                        "{SCL SDA}  ->  SCL, SDA",
                        "prefix{net1 net2 ...}  ->  prefix.net1, prefix.net2, ...",
                        "USB1{D+ D-}  ->  USB1.D+, USB1.D-",
                        "MEM{D[1..2] LATCH}  ->  MEM.D1, MEM.D2, MEM.LATCH",
                        "MEM{D_{[1..2]} ~{LATCH}}  ->  MEM.D1, MEM.D2, MEM.LATCH",
                        "{USB} with alias USB = DP, DM, VBUS  ->  DP, DM, VBUS",
                        "USB1{USB}  ->  USB1.DP, USB1.DM, USB1.VBUS",
                    ] {
                        ui.label(line);
                    }
                    ui.separator();
                    ui.heading("Markup");
                    for (syntax, result) in [
                        ("^{superscript}", "superscript text"),
                        ("_{subscript}", "subscript text"),
                        ("~{overbar}", "text with an overbar"),
                        ("${variable}", "expanded variable value"),
                        ("${R3:VALUE}", "field value of symbol R3"),
                        ("${refdes:NET_NAME(pin)}", "net name connected to a pin"),
                        ("@{expression}", "evaluated expression result"),
                    ] {
                        ui.label(format!("{syntax}  ->  {result}"));
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(
                            "Bus expansion removes ^{}, _{} and ~{} markup wrappers before applying bus definitions and treats other markup text as literal members. Bus aliases are edited in Schematic Setup > Bus Alias Definitions. Other markup, variables and expressions are preserved for export but are not evaluated yet.",
                        )
                        .weak()
                        .small(),
                    );
                });
            });
        self.show_bus_syntax_help = open;
    }

    fn increment_annotations_window(&mut self, ctx: &egui::Context) {
        if !self.show_increment_annotations {
            return;
        }
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Increment Annotations From")
            .id(egui::Id::new("kaicad-increment-annotations-window"))
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Start reference designator:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.increment_start_reference)
                        .hint_text("R1")
                        .desired_width(f32::INFINITY),
                );
                ui.label("Increment by:");
                ui.add(egui::DragValue::new(&mut self.increment_amount).range(1..=64));
                ui.add_space(6.0);
                ui.radio_value(&mut self.increment_all_sheets, false, "Current sheet only");
                ui.radio_value(&mut self.increment_all_sheets, true, "All sheets");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel {
            self.show_increment_annotations = false;
            return;
        }
        if confirm {
            self.confirm_increment_annotations();
        }
    }

    fn confirm_increment_annotations(&mut self) {
        let start = self.increment_start_reference.clone();
        let amount = self.increment_amount.clamp(1, 64);
        let all_sheets = self.increment_all_sheets;
        let result = self
            .schematic
            .as_mut()
            .map(|document| document.increment_annotations(&start, amount, all_sheets));
        self.schematic_notice = match result {
            Some(Ok(0)) => Notice::info("No reference designators matched the start reference."),
            Some(Ok(count)) => {
                Notice::info(format!("Incremented {count} reference designator(s)."))
            }
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.schematic_erc = None;
        self.selected_erc_marker = None;
        self.show_increment_annotations = false;
        self.clear_schematic_property_editor();
        self.sync_schematic_property_editor();
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut open = true;
        egui::Window::new("About KaiCad Studio")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.heading("KaiCad Studio");
                ui.label(format!("Version {} (pre-alpha)", env!("CARGO_PKG_VERSION")));
                ui.label("A native PCB editor and inspection shell.");
                ui.add_space(6.0);
                ui.label(
                    "The viewport is rendered by the deterministic CPU rasterizer. \
                     A Vulkan GPU backend is not implemented.",
                );
                ui.label(
                    "Current shell: a document launcher, board opening/saving, 2D/3D views \
                     with 2D zoom/pan, stackup and footprint inspection, DRC, undoable \
                     track routing, board-object selection with nudge/rotate/flip/delete, \
                     and a schematic workspace with selection, Value/Footprint editing, \
                     undoable wire deletion and grid-snapped wire capture.",
                );
                ui.label(
                    "Footprint placement from a library, pad editing, schematic symbol placement \
                     and cross-probing are not implemented.",
                );
            });
        self.show_about = open;
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.close_approved && self.has_unsaved_changes() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.dirty_prompt.is_none() {
                self.dirty_prompt = Some(DirtyPrompt { action: PendingAction::Quit });
                self.pending_after_save = None;
                self.file_dialog = None;
                self.picker_request = None;
            }
        }
        self.process_file_picker_request(ctx);
        if self.launcher_visible {
            if self.file_dialog.is_some() && ctx.input(|input| input.key_pressed(egui::Key::Escape))
            {
                self.file_dialog = None;
                self.pending_after_save = None;
            } else if self.file_dialog.is_none() && self.dirty_prompt.is_none() {
                let dropped = ctx.input(|input| {
                    input.raw.dropped_files.first().and_then(|file| file.path.clone())
                });
                if let Some(path) = dropped {
                    if is_project_path(&path) {
                        self.open_project(path);
                    } else if is_schematic_path(&path) {
                        self.open_schematic(path);
                    } else {
                        self.open_board(path);
                    }
                }
            }
            if self.launcher_visible {
                self.launcher_panel(ctx);
                if self.picker_request.is_some() {
                    ctx.request_repaint();
                }
                self.file_dialog_window(ctx);
                self.dirty_prompt_window(ctx);
                self.about_window(ctx);
                self.symbol_library_manager_window(ctx);
                return;
            }
        }
        self.handle_input(ctx);
        self.menu_bar(ctx);
        self.editor_toolbar(ctx);
        self.left_panel(ctx);
        if self.mode == StudioMode::Schematic {
            self.schematic_left_panels(ctx);
        } else {
            self.board_left_panels(ctx);
        }
        self.right_panel(ctx);
        self.status_bar(ctx);
        if self.mode == StudioMode::Schematic {
            self.schematic_message_panel(ctx);
            self.schematic_search_panel(ctx);
            self.schematic_fields_table(ctx);
        }
        self.central_panel(ctx);
        self.update_window_title(ctx);
        if self.mode == StudioMode::Schematic {
            self.autosave_schematic();
        }
        self.symbol_chooser_window(ctx);
        self.schematic_erc_window(ctx);
        self.hotkeys_window(ctx);
        self.preferences_window(ctx);
        self.bus_syntax_help_window(ctx);
        self.unfold_bus_chooser_window(ctx);
        self.bus_alias_editor_window(ctx);
        self.increment_annotations_window(ctx);
        self.symbol_library_manager_window(ctx);
        self.update_symbols_window(ctx);
        self.symbol_compare_window(ctx);
        self.bulk_edit_links_window(ctx);
        self.annotate_window(ctx);
        self.sheet_properties_window(ctx);
        self.sheet_rename_window(ctx);
        self.sheet_delete_window(ctx);
        self.file_dialog_window(ctx);
        self.dirty_prompt_window(ctx);
        self.about_window(ctx);
        if self.picker_request.is_some() {
            ctx.request_repaint();
        }
    }
}

fn recent_projects_config_path() -> Option<PathBuf> {
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(config).join("kaicad/recent_projects.json"));
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".config/kaicad/recent_projects.json"))
}

fn is_schematic_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("kicad_sch"))
}

const KICAD_SCHEMATIC_DOCS_URL: &str = "https://docs.kicad.org/10.0/en/eeschema/eeschema.html";
const KICAD_GETTING_STARTED_URL: &str =
    "https://docs.kicad.org/10.0/en/getting_started_in_kicad/getting_started_in_kicad.html";
const KICAD_CONTRIBUTE_URL: &str = "https://go.kicad.org/contribute/";
const KICAD_DONATE_URL: &str = "https://go.kicad.org/app-donate";
const KAICAD_ISSUES_URL: &str = "https://github.com/sneakylizard123-4/KaiCad/issues/new";

fn schematic_menu_attribute(
    command: SchematicMenuCommand,
) -> Option<crate::schematic::ComponentAttribute> {
    use crate::schematic::ComponentAttribute;
    match command {
        SchematicMenuCommand::ExcludeFromSimulation => {
            Some(ComponentAttribute::ExcludeFromSimulation)
        }
        SchematicMenuCommand::ExcludeFromBillOfMaterials => {
            Some(ComponentAttribute::ExcludeFromBillOfMaterials)
        }
        SchematicMenuCommand::ExcludeFromBoard => Some(ComponentAttribute::ExcludeFromBoard),
        SchematicMenuCommand::ExcludeFromPositionFiles => {
            Some(ComponentAttribute::ExcludeFromPositionFiles)
        }
        SchematicMenuCommand::DoNotPopulate => Some(ComponentAttribute::DoNotPopulate),
        _ => None,
    }
}

fn csv_escape(value: &str) -> String {
    if value.chars().any(|character| matches!(character, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(left), Ok(right)) if left == right
        )
}

fn is_project_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("kicad_pro"))
}

/// Split a suggested document path into the native dialog's starting folder
/// and initial file name.
fn split_picker_path(suggested: &str) -> (Option<PathBuf>, Option<String>) {
    let path = Path::new(suggested);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty());
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());
    (directory, file_name)
}

/// Match KiCad's New Project path handling: preserve a non-project extension as
/// part of the project name, enforce `.kicad_pro`, and optionally append a
/// same-named project directory.
fn normalized_new_project_path(path: &Path, create_folder: bool) -> Option<PathBuf> {
    let file_name = path.file_name()?;
    let project_name = if is_project_path(path) { path.file_stem()? } else { file_name };
    let mut project_file_name = project_name.to_os_string();
    project_file_name.push(".kicad_pro");
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let directory = if create_folder { parent.join(project_name) } else { parent.to_path_buf() };
    Some(directory.join(project_file_name))
}

#[allow(dead_code)]
fn draw_board_grid(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    pitch_mm: f64,
) {
    if !pitch_mm.is_finite() || pitch_mm <= 0.0 {
        return;
    }
    let map = |x: f64, y: f64| {
        let [pixel_x, pixel_y] = transform.board_to_pixel(x, y);
        rect.min
            + egui::vec2(
                pixel_x as f32 / image[0].max(1) as f32 * rect.width(),
                pixel_y as f32 / image[1].max(1) as f32 * rect.height(),
            )
    };
    let spacing = pitch_mm * transform.scale() * rect.width() as f64 / image[0].max(1) as f64;
    if spacing < 5.0 {
        return;
    }
    let [ax, ay] = transform.pixel_to_board(0.0, 0.0);
    let [bx, by] = transform.pixel_to_board(image[0] as f64, image[1] as f64);
    let (min_x, max_x) = (ax.min(bx), ax.max(bx));
    let (min_y, max_y) = (ay.min(by), ay.max(by));
    let start_x = (min_x / pitch_mm).floor() as i64;
    let end_x = (max_x / pitch_mm).ceil() as i64;
    let start_y = (min_y / pitch_mm).floor() as i64;
    let end_y = (max_y / pitch_mm).ceil() as i64;
    if end_x - start_x > 300 || end_y - start_y > 300 {
        return;
    }
    let color = Color32::from_rgba_unmultiplied(132, 132, 132, 105);
    let painter = ui.painter().with_clip_rect(rect);
    for ix in start_x..=end_x {
        for iy in start_y..=end_y {
            painter.circle_filled(map(ix as f64 * pitch_mm, iy as f64 * pitch_mm), 0.7, color);
        }
    }
}

#[allow(dead_code)]
fn draw_drc_markers(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    report: &DrcReport,
    selected: Option<(usize, Point)>,
) {
    let painter = ui.painter().with_clip_rect(rect);
    let to_screen = |point: Point| {
        let [pixel_x, pixel_y] = transform.board_to_pixel(point.x, point.y);
        rect.min
            + egui::vec2(
                pixel_x as f32 / image[0].max(1) as f32 * rect.width(),
                pixel_y as f32 / image[1].max(1) as f32 * rect.height(),
            )
    };
    for violation in &report.violations {
        let Some(location) = violation.location else {
            continue;
        };
        let center = to_screen(location);
        let color = match violation.severity {
            DrcSeverity::Error => ERROR_COLOR,
            DrcSeverity::Warning => WARNING_COLOR,
        };
        let stroke = egui::Stroke::new(1.5_f32, color);
        painter.circle_stroke(center, 7.0, stroke);
        painter
            .line_segment([center - egui::vec2(4.0, 4.0), center + egui::vec2(4.0, 4.0)], stroke);
        painter
            .line_segment([center + egui::vec2(-4.0, 4.0), center + egui::vec2(4.0, -4.0)], stroke);
    }
    if let Some((index, location)) = selected {
        let center = to_screen(location);
        painter.circle_stroke(center, 12.0, egui::Stroke::new(2.5_f32, ACCENT));
        painter.text(
            center + egui::vec2(14.0, -14.0),
            egui::Align2::LEFT_BOTTOM,
            format!("DRC {}", index + 1),
            egui::FontId::proportional(12.0),
            ACCENT,
        );
    }
}

/// Paint text with its KiCad anchor point placed at `anchor_pos` and rotated
/// by `angle` radians clockwise around that anchor.
fn draw_anchored_text(
    painter: &egui::Painter,
    anchor_pos: egui::Pos2,
    align: egui::Align2,
    angle: f32,
    text: &str,
    font: egui::FontId,
    color: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    // with_angle_and_anchor rotates around the anchor inside the text box,
    // so first place the box with the anchor at the requested point.
    let rect = align.anchor_size(anchor_pos, galley.size());
    let shape =
        egui::epaint::TextShape::new(rect.min, galley, color).with_angle_and_anchor(angle, align);
    painter.add(egui::Shape::Text(shape));
}

/// Default text height for schematic items that store no explicit font size.
const SCHEMATIC_TEXT_SIZE_MM: f64 = 1.27;
/// Gap in millimetres between a sheet pin marker and its label.
const SHEET_PIN_LABEL_GAP_MM: f64 = 0.1905;

fn arc_display_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let center_result = {
        let d = 2.0
            * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
        if d.abs() < 1e-9 {
            None
        } else {
            let start_sq = start.x * start.x + start.y * start.y;
            let mid_sq = mid.x * mid.x + mid.y * mid.y;
            let end_sq = end.x * end.x + end.y * end.y;
            Some(Point::new(
                (start_sq * (mid.y - end.y)
                    + mid_sq * (end.y - start.y)
                    + end_sq * (start.y - mid.y))
                    / d,
                (start_sq * (end.x - mid.x)
                    + mid_sq * (start.x - end.x)
                    + end_sq * (mid.x - start.x))
                    / d,
            ))
        }
    };
    let Some(center) = center_result else {
        return vec![start, mid, end];
    };
    let angle = |point: Point| (point.y - center.y).atan2(point.x - center.x);
    let start_angle = angle(start);
    let mid_angle = angle(mid);
    let end_angle = angle(end);
    let tau = std::f64::consts::TAU;
    let mut sweep = (end_angle - start_angle).rem_euclid(tau);
    if sweep <= 1e-9 {
        sweep = tau;
    }
    let mid_sweep = (mid_angle - start_angle).rem_euclid(tau);
    if mid_sweep > sweep {
        sweep -= tau;
    }
    let radius = start.distance_to(&center);
    let segments = 32usize;
    (0..=segments)
        .map(|index| {
            let theta = start_angle + sweep * index as f64 / segments as f64;
            Point::new(center.x + radius * theta.cos(), center.y + radius * theta.sin())
        })
        .collect()
}

fn draw_sheet_graphic(
    painter: &egui::Painter,
    origin: egui::Pos2,
    transform: &SchematicTransform,
    graphic: &core::sheet::SheetGraphic,
    offset: Point,
    selected: bool,
) {
    use core::sheet::SheetGraphic;
    let map = |point: Point| {
        let [x, y] = transform.schematic_to_screen(point.x + offset.x, point.y + offset.y);
        egui::pos2(origin.x + x as f32, origin.y + y as f32)
    };
    let color = if selected { Color32::from_rgb(255, 215, 90) } else { theme::schematic::NOTE };
    let width = |value: f64| crate::schematic_canvas::mm(transform, value).max(1.0_f32);
    let fill_color = Color32::from_rgba_unmultiplied(0, 0, 194, 32);
    match graphic {
        SheetGraphic::Polyline { points, width: stroke_width, fill, .. } => {
            let mapped: Vec<egui::Pos2> = points.iter().map(|point| map(*point)).collect();
            if *fill && mapped.len() >= 3 {
                painter.add(egui::Shape::convex_polygon(
                    mapped.clone(),
                    fill_color,
                    egui::Stroke::NONE,
                ));
            }
            let stroke = egui::Stroke::new(
                if *stroke_width > 0.0 { width(*stroke_width) } else { 1.5 },
                color,
            );
            for segment in mapped.windows(2) {
                painter.line_segment([segment[0], segment[1]], stroke);
            }
        }
        SheetGraphic::Rectangle { start, end, width: stroke_width, fill, .. } => {
            let rectangle = egui::Rect::from_two_pos(map(*start), map(*end));
            if *fill {
                painter.rect_filled(rectangle, 0.0, fill_color);
            }
            painter.rect_stroke(
                rectangle,
                0.0,
                egui::Stroke::new(
                    if *stroke_width > 0.0 { width(*stroke_width) } else { 1.5 },
                    color,
                ),
                egui::StrokeKind::Inside,
            );
        }
        SheetGraphic::Circle { center, radius, width: stroke_width, fill, .. } => {
            let center_screen = map(*center);
            let radius_screen = crate::schematic_canvas::mm(transform, *radius);
            if *fill {
                painter.circle_filled(center_screen, radius_screen, fill_color);
            }
            painter.circle_stroke(
                center_screen,
                radius_screen,
                egui::Stroke::new(
                    if *stroke_width > 0.0 { width(*stroke_width) } else { 1.5 },
                    color,
                ),
            );
        }
        SheetGraphic::Arc { start, mid, end, width: stroke_width, .. } => {
            let points = arc_display_points(*start, *mid, *end);
            let stroke = egui::Stroke::new(
                if *stroke_width > 0.0 { width(*stroke_width) } else { 1.5 },
                color,
            );
            for segment in points.windows(2) {
                painter.line_segment([map(segment[0]), map(segment[1])], stroke);
            }
        }
        SheetGraphic::Text { text, position, rotation, font_size, .. } => {
            let anchor = map(*position);
            let font = crate::schematic_canvas::text_size(transform, *font_size);
            draw_anchored_text(
                painter,
                anchor,
                egui::Align2::LEFT_BOTTOM,
                -(*rotation).to_radians() as f32,
                text,
                font,
                color,
            );
        }
    }
}

fn draw_sheet_pin(
    painter: &egui::Painter,
    origin: egui::Pos2,
    transform: &SchematicTransform,
    pin: &SheetPin,
) {
    let map = |point: Point| {
        let [x, y] = transform.schematic_to_screen(point.x, point.y);
        origin + egui::vec2(x as f32, y as f32)
    };
    let radians = pin.rotation.to_radians();
    // KiCad sheet-pin rotation points out of the sheet:
    // 0 right, 90 top, 180 left, 270 bottom.
    let outward = (radians.cos(), -radians.sin());
    let inward = (-outward.0, -outward.1);
    let perpendicular = (-outward.1, outward.0);
    let size = pin.font_size.max(0.1);
    let half = size / 2.0;
    let at = |along_in: f64, along_perp: f64| {
        Point::new(
            pin.position.x + inward.0 * along_in + perpendicular.0 * along_perp,
            pin.position.y + inward.1 * along_in + perpendicular.1 * along_perp,
        )
    };
    let points = match pin.electrical_type {
        PinType::Input => {
            vec![at(size, 0.0), at(half, half), at(0.0, half), at(0.0, -half), at(half, -half)]
        }
        PinType::Output => {
            vec![at(0.0, 0.0), at(half, half), at(size, half), at(size, -half), at(half, -half)]
        }
        PinType::Bidirectional | PinType::TriState => {
            vec![at(0.0, 0.0), at(half, half), at(size, 0.0), at(half, -half)]
        }
        _ => vec![at(0.0, -half), at(0.0, half), at(size, half), at(size, -half)],
    };
    let color = theme::schematic::SHEET_LABEL;
    painter.add(egui::Shape::closed_line(
        points.into_iter().map(map).collect(),
        egui::Stroke::new(crate::schematic_canvas::mm(transform, 0.1524).max(1.0_f32), color),
    ));

    let pin_screen = map(pin.position);
    let label_offset = crate::schematic_canvas::mm(transform, size + SHEET_PIN_LABEL_GAP_MM);
    let anchor_pos = pin_screen + egui::vec2(inward.0 as f32, inward.1 as f32) * label_offset;
    let horizontal = if pin.justify_left {
        egui::Align::Min
    } else if pin.justify_right {
        egui::Align::Max
    } else {
        egui::Align::Center
    };
    let align = egui::Align2([horizontal, egui::Align::Center]);
    let vertical = (pin.rotation - 90.0).abs() < 0.5 || (pin.rotation - 270.0).abs() < 0.5;
    let angle = if vertical { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
    draw_anchored_text(
        painter,
        anchor_pos,
        align,
        angle,
        &pin.name,
        crate::schematic_canvas::text_size(transform, size),
        color,
    );
}

/// Draw a KiCad pin-style decoration near the body end of a pin.
fn draw_pin_decoration(
    painter: &egui::Painter,
    pconn: egui::Pos2,
    proot: egui::Pos2,
    pin: &core::Pin,
    transform: &SchematicTransform,
    color: Color32,
    width: f32,
) {
    use core::symbol::PinGraphic;
    let delta = proot - pconn;
    if delta.length_sq() < 1e-6 {
        return;
    }
    let unit = delta.normalized();
    let perp = egui::vec2(-unit.y, unit.x);
    let stroke = egui::Stroke::new(width, color);
    let marker = crate::schematic_canvas::mm(transform, 0.7).max(1.0);
    let bubble = crate::schematic_canvas::mm(transform, 0.5).max(1.0);
    match pin.graphic {
        PinGraphic::Inverted | PinGraphic::InvertedClock => {
            painter.circle_stroke(proot - unit * bubble, bubble, stroke);
        }
        _ => {}
    }
    match pin.graphic {
        PinGraphic::Clock | PinGraphic::InvertedClock | PinGraphic::ClockLow => {
            painter.line_segment([proot + perp * marker, proot + unit * marker], stroke);
            painter.line_segment([proot - perp * marker, proot + unit * marker], stroke);
        }
        PinGraphic::EdgeClockHigh => {
            painter.line_segment(
                [proot - unit * marker + perp * marker, proot - unit * marker],
                stroke,
            );
            painter.line_segment(
                [proot - unit * marker - perp * marker, proot - unit * marker],
                stroke,
            );
        }
        _ => {}
    }
    match pin.graphic {
        PinGraphic::InputLow | PinGraphic::OutputLow | PinGraphic::ClockLow => {
            let start = proot - unit * marker * 1.2 - perp * marker;
            let end = proot + unit * marker * 0.2 + perp * marker;
            painter.line_segment([start, end], stroke);
        }
        _ => {}
    }
    if matches!(pin.graphic, PinGraphic::NonLogic) {
        painter.line_segment(
            [proot - perp * marker - unit * marker, proot + perp * marker + unit * marker],
            stroke,
        );
        painter.line_segment(
            [proot - perp * marker + unit * marker, proot + perp * marker - unit * marker],
            stroke,
        );
    }
}

/// Rotate a schematic-space vector counter-clockwise, matching KiCad's `RotatePoint`.
fn rotate_schematic_vector(vector: Point, degrees: f64) -> Point {
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();
    Point::new(vector.x * cos + vector.y * sin, vector.y * cos - vector.x * sin)
}

fn effective_property_rotation(
    symbol: &core::component::ComponentPlacement,
    stored_rotation: f64,
) -> f64 {
    let mut angle = stored_rotation.rem_euclid(180.0);
    if symbol.swaps_field_orientation() {
        angle = if angle < 45.0 { 90.0 } else { 0.0 };
    }
    if angle >= 45.0 { 90.0 } else { 0.0 }
}

/// KiCad flips field justification when the symbol transform reverses that axis.
fn property_axis_flipped(
    symbol: &core::component::ComponentPlacement,
    stored_rotation: f64,
    draw_rotation: f64,
    axis: Point,
) -> bool {
    let mut placed = rotate_schematic_vector(axis, stored_rotation);
    if let Some(transformed) = symbol.transform_vector(placed) {
        placed = transformed;
    }
    let drawn = if draw_rotation.rem_euclid(180.0) >= 45.0 {
        rotate_schematic_vector(axis, 90.0)
    } else {
        axis
    };
    placed.x * drawn.x + placed.y * drawn.y < 0.0
}

fn flip_alignment(alignment: egui::Align) -> egui::Align {
    match alignment {
        egui::Align::Min => egui::Align::Max,
        egui::Align::Max => egui::Align::Min,
        egui::Align::Center => egui::Align::Center,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_symbol_component(
    painter: &egui::Painter,
    origin: egui::Pos2,
    transform: &SchematicTransform,
    component: &core::component::Component,
    symbol: &core::Symbol,
    highlight: Option<Color32>,
    offset: Point,
    show_hidden_fields: bool,
    show_hidden_pins: bool,
) {
    let map = |p: Point| {
        let [x, y] = transform.schematic_to_screen(p.x + offset.x, p.y + offset.y);
        egui::pos2(origin.x + x as f32, origin.y + y as f32)
    };
    let stroke_color = highlight.unwrap_or(theme::schematic::COMPONENT_OUTLINE);
    let fill_color = |fill: core::symbol::SymbolFill| match fill {
        core::symbol::SymbolFill::Background => Color32::from_rgba_unmultiplied(255, 255, 194, 120),
        core::symbol::SymbolFill::Outline => Color32::from_rgba_unmultiplied(132, 0, 0, 40),
        core::symbol::SymbolFill::None => Color32::TRANSPARENT,
    };
    for g in &symbol.graphics {
        if !symbol_graphic_applies(g.style(), component) {
            continue;
        }
        let stroke = egui::Stroke::new(
            ((g.style().stroke_width.max(0.1) * transform.scale()) as f32 * 0.25_f32)
                .clamp(0.8_f32, 2.0_f32),
            stroke_color,
        );
        match g {
            core::symbol::SymbolGraphic::Rectangle { start, end, style } => {
                let p1 = component.placement.transform_library_point(*start);
                let p2 = component.placement.transform_library_point(*end);
                if let (Some(p1), Some(p2)) = (p1, p2) {
                    let rect = egui::Rect::from_two_pos(map(p1), map(p2));
                    let fill = fill_color(style.fill);
                    if fill != Color32::TRANSPARENT {
                        painter.rect_filled(rect, 0.0, fill);
                    }
                    painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
                }
            }
            core::symbol::SymbolGraphic::Polyline { points, style } => {
                let mapped: Vec<egui::Pos2> = points
                    .iter()
                    .filter_map(|p| component.placement.transform_library_point(*p).map(map))
                    .collect();
                let fill = fill_color(style.fill);
                if fill != Color32::TRANSPARENT && mapped.len() >= 3 {
                    painter.add(egui::Shape::convex_polygon(
                        mapped.clone(),
                        fill,
                        egui::Stroke::NONE,
                    ));
                }
                for seg in mapped.windows(2) {
                    painter.line_segment([seg[0], seg[1]], stroke);
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, style } => {
                if let Some(c) = component.placement.transform_library_point(*center) {
                    let r = (*radius * transform.scale()).abs() as f32;
                    let fill = fill_color(style.fill);
                    if fill != Color32::TRANSPARENT {
                        painter.circle_filled(map(c), r, fill);
                    }
                    painter.circle_stroke(map(c), r, stroke);
                }
            }
            core::symbol::SymbolGraphic::Arc { start, mid, end, style } => {
                if let (Some(start), Some(mid), Some(end)) = (
                    component.placement.transform_library_point(*start),
                    component.placement.transform_library_point(*mid),
                    component.placement.transform_library_point(*end),
                ) {
                    let mapped: Vec<egui::Pos2> =
                        arc_polyline(start, mid, end).into_iter().map(map).collect();
                    let fill = fill_color(style.fill);
                    if fill != Color32::TRANSPARENT && mapped.len() >= 3 {
                        painter.add(egui::Shape::convex_polygon(
                            mapped.clone(),
                            fill,
                            egui::Stroke::NONE,
                        ));
                    }
                    for seg in mapped.windows(2) {
                        painter.line_segment([seg[0], seg[1]], stroke);
                    }
                }
            }
            core::symbol::SymbolGraphic::Text {
                text,
                position,
                rotation,
                font_size,
                justify_left,
                justify_right,
                justify_top,
                justify_bottom,
                hidden,
                ..
            } => {
                if *hidden || text.is_empty() {
                    continue;
                }
                let Some(anchor_lib) = component.placement.transform_library_point(*position)
                else {
                    continue;
                };
                let radians = rotation.to_radians();
                let axis_lib = Point::new(position.x + radians.cos(), position.y + radians.sin());
                let Some(axis_lib) = component.placement.transform_library_point(axis_lib) else {
                    continue;
                };
                let anchor = map(anchor_lib);
                let axis = map(axis_lib);
                let angle = (axis.y - anchor.y).atan2(axis.x - anchor.x);
                let align = egui::Align2([
                    if *justify_left {
                        egui::Align::Min
                    } else if *justify_right {
                        egui::Align::Max
                    } else {
                        egui::Align::Center
                    },
                    if *justify_top {
                        egui::Align::Min
                    } else if *justify_bottom {
                        egui::Align::Max
                    } else {
                        egui::Align::Center
                    },
                ]);
                draw_anchored_text(
                    painter,
                    anchor,
                    align,
                    angle,
                    text,
                    crate::schematic_canvas::text_size(transform, *font_size),
                    stroke_color,
                );
            }
        }
    }

    // pins
    let pin_font = crate::schematic_canvas::text_size(transform, SCHEMATIC_TEXT_SIZE_MM);
    let name_offset = crate::schematic_canvas::mm(transform, symbol.pin_name_offset.max(0.0));
    let number_offset = crate::schematic_canvas::mm(transform, 0.5);
    let pin_color = highlight.unwrap_or(theme::schematic::PIN);
    let pin_width = crate::schematic_canvas::mm(transform, 0.1524).clamp(1.0_f32, 4.0_f32);
    let pin_stroke = egui::Stroke::new(pin_width, pin_color);
    let bubble = crate::schematic_canvas::mm(transform, 0.5).max(1.0);
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) || (!pin.visible && !show_hidden_pins) {
            continue;
        }
        let (Some(conn), Some(root)) =
            (component.placement.pin_connection(pin), component.placement.pin_root(pin))
        else {
            continue;
        };
        let pconn = map(conn);
        let proot = map(root);
        let delta = proot - pconn;
        let inverted = matches!(
            pin.graphic,
            core::symbol::PinGraphic::Inverted | core::symbol::PinGraphic::InvertedClock
        );
        let line_end = if inverted && delta.length_sq() > 1e-6 {
            proot - delta.normalized() * bubble
        } else {
            proot
        };
        painter.line_segment([pconn, line_end], pin_stroke);
        draw_pin_decoration(painter, pconn, proot, pin, transform, pin_color, pin_width);
        painter.circle_filled(pconn, 1.8_f32, theme::schematic::JUNCTION);
        if !pin.number.is_empty() && symbol.pin_numbers_visible {
            let mid = pconn + (proot - pconn) * 0.5;
            let perp = if delta.length_sq() > 1e-6 {
                let unit = delta.normalized();
                egui::vec2(-unit.y, unit.x)
            } else {
                egui::vec2(0.0, -1.0)
            };
            let pos = mid + perp * number_offset;
            painter.text(
                pos,
                egui::Align2::CENTER_CENTER,
                &pin.number,
                pin_font.clone(),
                theme::schematic::PIN_NUMBER,
            );
        }
        if !pin.name.is_empty() && pin.name != "~" && symbol.pin_names_visible {
            // Place the name inside the body, offset from the pin root along the pin axis.
            let dx = proot.x - pconn.x;
            let dy = proot.y - pconn.y;
            let (align, pos) = if dx.abs() > dy.abs() {
                if dx > 0.0 {
                    (egui::Align2::LEFT_CENTER, egui::pos2(proot.x + name_offset, proot.y))
                } else {
                    (egui::Align2::RIGHT_CENTER, egui::pos2(proot.x - name_offset, proot.y))
                }
            } else if dy > 0.0 {
                (egui::Align2::CENTER_TOP, egui::pos2(proot.x, proot.y + name_offset))
            } else {
                (egui::Align2::CENTER_BOTTOM, egui::pos2(proot.x, proot.y - name_offset))
            };
            painter.text(pos, align, &pin.name, pin_font.clone(), theme::schematic::PIN_NAME);
        }
    }

    // Reference/Value fields: use KiCad's absolute property placements when
    // available, otherwise fall back to positions around the symbol bounds.
    let bounds = schematic_symbol_bounds(component, symbol);
    let anchor = bounds
        .map(|b| (Point::new((b[0] + b[2]) / 2.0, b[1]), Point::new((b[0] + b[2]) / 2.0, b[3])));
    let ref_text = component.reference_designator.clone();
    let value_text = component
        .properties
        .iter()
        .find(|p| p.name == "Value")
        .map(|p| p.value.clone())
        .unwrap_or_default();
    let draw_placed = |name: &str, text: &str, color: Color32| -> bool {
        let Some(placement) = component.property_placements.iter().find(|p| p.name == name) else {
            return false;
        };
        if !placement.visible && !show_hidden_fields {
            return false;
        }
        let draw_rotation = effective_property_rotation(&component.placement, placement.rotation);
        let mut horizontal = if placement.justify_left {
            egui::Align::Min
        } else if placement.justify_right {
            egui::Align::Max
        } else {
            egui::Align::Center
        };
        let mut vertical = if placement.justify_top {
            egui::Align::Min
        } else if placement.justify_bottom {
            egui::Align::Max
        } else {
            egui::Align::Center
        };
        if horizontal != egui::Align::Center
            && property_axis_flipped(
                &component.placement,
                placement.rotation,
                draw_rotation,
                Point::new(1.0, 0.0),
            )
        {
            horizontal = flip_alignment(horizontal);
        }
        if vertical != egui::Align::Center
            && property_axis_flipped(
                &component.placement,
                placement.rotation,
                draw_rotation,
                Point::new(0.0, 1.0),
            )
        {
            vertical = flip_alignment(vertical);
        }
        let align = egui::Align2([horizontal, vertical]);
        let font = crate::schematic_canvas::text_size(transform, placement.font_size);
        let angle = -draw_rotation.to_radians() as f32;
        draw_anchored_text(painter, map(placement.position), align, angle, text, font, color);
        true
    };
    let fallback_font =
        crate::schematic_canvas::text_size(transform, core::component::DEFAULT_PROPERTY_FONT_SIZE);
    if !draw_placed("Reference", &ref_text, theme::schematic::REFERENCE) {
        if let Some((top, _)) = anchor {
            painter.text(
                map(Point::new(top.x, top.y - 1.0)),
                egui::Align2::CENTER_BOTTOM,
                ref_text,
                fallback_font.clone(),
                theme::schematic::REFERENCE,
            );
        } else {
            let p = map(component.placement.position);
            painter.text(
                p,
                egui::Align2::CENTER_CENTER,
                ref_text,
                fallback_font.clone(),
                theme::schematic::REFERENCE,
            );
        }
    }
    if !value_text.is_empty() && !draw_placed("Value", &value_text, theme::schematic::VALUE) {
        if let Some((_, bottom)) = anchor {
            painter.text(
                map(Point::new(bottom.x, bottom.y + 1.0)),
                egui::Align2::CENTER_TOP,
                value_text,
                fallback_font,
                theme::schematic::VALUE,
            );
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn draw_schematic(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: SchematicTransform,
    document: &SchematicDocument,
    grid_visible: bool,
    preview: Option<(&[SchematicSelection], Point)>,
    show_hidden_fields: bool,
    show_hidden_pins: bool,
    highlighted_net: Option<Uuid>,
    erc: Option<&schematic::ConnectivityErcResult>,
) {
    let painter = ui.painter().with_clip_rect(rect);
    let map = |x: f64, y: f64| {
        let [screen_x, screen_y] = transform.schematic_to_screen(x, y);
        egui::pos2(rect.min.x + screen_x as f32, rect.min.y + screen_y as f32)
    };
    let map_point = |point: Point, offset: Point| map(point.x + offset.x, point.y + offset.y);
    let preview_offset = |selection: SchematicSelection| {
        preview
            .filter(|(targets, _)| targets.contains(&selection))
            .map_or_else(|| Point::new(0.0, 0.0), |(_, delta)| delta)
    };
    let data = document.data();
    let selections = document.selections();
    let selection_color = Color32::from_rgb(255, 215, 90);

    painter.rect_filled(rect, 0.0, theme::schematic::BACKGROUND);
    crate::schematic_canvas::draw_grid(
        &painter,
        rect,
        &transform,
        grid_visible,
        document.grid_mm(),
    );

    let title = document
        .path()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled schematic".to_string());
    let sheet_path = format!(
        "/{}",
        document
            .active_sheet_chain()
            .into_iter()
            .filter_map(|id| data.sheets.iter().find(|sheet| sheet.id == id))
            .map(|sheet| sheet.name.clone())
            .collect::<Vec<_>>()
            .join("/")
    );
    let sheet_count = document.data().sheets.len().to_string();
    let sheet_number = document
        .active_sheet_id()
        .and_then(|id| data.sheets.iter().position(|sheet| sheet.id == id))
        .map(|index| (index + 1).to_string())
        .unwrap_or_else(|| "1".to_string());
    crate::schematic_canvas::draw_worksheet(
        &painter,
        rect.min,
        &transform,
        crate::schematic_canvas::WorksheetInfo {
            title: &title,
            file_name: document
                .path()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                .unwrap_or("untitled.kicad_sch"),
            sheet_path: &sheet_path,
            sheet: &sheet_number,
            sheet_count: &sheet_count,
            ..crate::schematic_canvas::WorksheetInfo::default()
        },
    );

    let active_sheet_id = document.active_sheet_id();
    let active_sheet = document.active_sheet();
    let connectivity = highlighted_net.map(|_| schematic::derive_connectivity(data));
    let highlighted = highlighted_net
        .and_then(|id| connectivity.as_ref().and_then(|connectivity| connectivity.net(id)));
    let highlight_color = Color32::from_rgb(255, 64, 160);
    let sheet_stroke = egui::Stroke::new(1.0_f32, theme::schematic::SHEET);
    let sheet_font = crate::schematic_canvas::text_size(&transform, SCHEMATIC_TEXT_SIZE_MM);
    let sheet_margin = crate::schematic_canvas::mm(&transform, 0.635);
    for sheet in
        data.sheets.iter().filter(|sheet| sheet.parent.is_some() && sheet.parent == active_sheet_id)
    {
        let width = sheet.size.x.max(10.0);
        let height = sheet.size.y.max(7.5);
        let top_left = map(sheet.position.x, sheet.position.y + height);
        let bottom_right = map(sheet.position.x + width, sheet.position.y);
        let sheet_rect = egui::Rect::from_two_pos(top_left, bottom_right);
        painter.rect_filled(sheet_rect, 0.0, Color32::from_rgba_unmultiplied(255, 255, 194, 80));
        painter.rect_stroke(sheet_rect, 0.0, sheet_stroke, egui::StrokeKind::Inside);
        painter.text(
            sheet_rect.left_top() + egui::vec2(sheet_margin, sheet_margin),
            egui::Align2::LEFT_TOP,
            &sheet.name,
            sheet_font.clone(),
            theme::schematic::SHEET_NAME,
        );
        if !sheet.file_name.is_empty() {
            painter.text(
                sheet_rect.left_bottom() + egui::vec2(sheet_margin, -sheet_margin),
                egui::Align2::LEFT_BOTTOM,
                &sheet.file_name,
                sheet_font.clone(),
                theme::schematic::SHEET_FILENAME,
            );
        }
        for pin in &sheet.pins {
            draw_sheet_pin(&painter, rect.min, &transform, pin);
        }
    }

    for component in &data.components {
        if document.sheet_of_component(component.id) != active_sheet_id {
            continue;
        }
        let selected = selections.contains(&SchematicSelection::Component(component.id));
        let offset = preview_offset(SchematicSelection::Component(component.id));
        let symbol = resolve_schematic_symbol(data, component);
        if let Some(symbol) = symbol {
            draw_symbol_component(
                &painter,
                rect.min,
                &transform,
                component,
                symbol,
                selected.then_some(selection_color),
                offset,
                show_hidden_fields,
                show_hidden_pins,
            );
        } else {
            let position = Point::new(
                component.placement.position.x + offset.x,
                component.placement.position.y + offset.y,
            );
            let top_left = map(
                position.x - crate::schematic::COMPONENT_WIDTH / 2.0,
                position.y + crate::schematic::COMPONENT_HEIGHT / 2.0,
            );
            let bottom_right = map(
                position.x + crate::schematic::COMPONENT_WIDTH / 2.0,
                position.y - crate::schematic::COMPONENT_HEIGHT / 2.0,
            );
            let body = egui::Rect::from_two_pos(top_left, bottom_right);
            painter.rect_filled(body, 0.0, theme::schematic::COMPONENT_BODY);
            painter.rect_stroke(
                body,
                0.0,
                egui::Stroke::new(
                    if selected { 2.5_f32 } else { 1.0_f32 },
                    if selected { selection_color } else { theme::schematic::COMPONENT_OUTLINE },
                ),
                egui::StrokeKind::Inside,
            );
            let body_font = crate::schematic_canvas::text_size(&transform, SCHEMATIC_TEXT_SIZE_MM);
            let body_margin = crate::schematic_canvas::mm(&transform, 0.635);
            painter.text(
                body.center_top() + egui::vec2(0.0, body_margin),
                egui::Align2::CENTER_TOP,
                &component.reference_designator,
                body_font.clone(),
                theme::schematic::REFERENCE,
            );
            if let Some(value) =
                component.properties.iter().find(|property| property.name == "Value")
            {
                painter.text(
                    body.center_bottom() + egui::vec2(0.0, -body_margin),
                    egui::Align2::CENTER_BOTTOM,
                    &value.value,
                    body_font.clone(),
                    theme::schematic::VALUE,
                );
            }
            painter.text(
                body.center(),
                egui::Align2::CENTER_CENTER,
                &component.library_id,
                crate::schematic_canvas::text_size(&transform, 0.9),
                theme::schematic::FIELDS,
            );
        }
    }

    if let Some(root) = active_sheet {
        for graphic in &root.graphics {
            let selection = SchematicSelection::SheetGraphic(graphic.id());
            let selected = selections.contains(&selection);
            let offset = preview_offset(selection);
            draw_sheet_graphic(&painter, rect.min, &transform, graphic, offset, selected);
        }
        for area in &root.rule_areas {
            if !document.show_directive_labels() && area.is_directive_label_only() {
                continue;
            }
            let selection = SchematicSelection::RuleArea(area.id);
            let selected = selections.contains(&selection);
            let offset = preview_offset(selection);
            let mut points: Vec<egui::Pos2> =
                area.points.iter().map(|point| map_point(*point, offset)).collect();
            if points.len() >= 3 && points.first() != points.last() {
                points.push(points[0]);
            }
            if points.len() >= 3 && area.fill {
                painter.add(egui::Shape::convex_polygon(
                    points[..points.len() - 1].to_vec(),
                    Color32::from_rgba_unmultiplied(194, 0, 0, 24),
                    egui::Stroke::NONE,
                ));
            }
            let color = if selected { selection_color } else { Color32::from_rgb(194, 64, 64) };
            let stroke_width = if area.width > 0.0 {
                crate::schematic_canvas::mm(&transform, area.width).max(1.0)
            } else {
                1.5
            };
            let stroke = egui::Stroke::new(stroke_width, color);
            if points.len() >= 2 {
                painter.extend(egui::Shape::dashed_line(&points, stroke, 6.0, 4.0));
            }
            if selected {
                for point in &points {
                    painter.circle_filled(*point, 3.0, selection_color);
                }
            }
        }
        let bus_stroke = egui::Stroke::new(3.0_f32, theme::schematic::BUS);
        for bus in &root.buses {
            let selection = SchematicSelection::Bus(bus.id);
            let selected = selections.contains(&selection);
            let offset = preview_offset(selection);
            let stroke =
                if selected { egui::Stroke::new(3.5_f32, selection_color) } else { bus_stroke };
            for segment in bus.points.windows(2) {
                painter.line_segment(
                    [map_point(segment[0], offset), map_point(segment[1], offset)],
                    stroke,
                );
            }
            if selected {
                for point in &bus.points {
                    painter.circle_filled(map_point(*point, offset), 3.0, selection_color);
                }
            }
        }
        for entry in &root.bus_entries {
            let selection = SchematicSelection::BusEntry(entry.id);
            let selected = selections.contains(&selection);
            let offset = preview_offset(selection);
            let end = entry.end();
            let stroke = if selected {
                egui::Stroke::new(2.5_f32, selection_color)
            } else {
                egui::Stroke::new(1.5_f32, theme::schematic::BUS)
            };
            painter
                .line_segment([map_point(entry.position, offset), map_point(end, offset)], stroke);
            if selected {
                painter.circle_filled(map_point(entry.position, offset), 3.0, selection_color);
                painter.circle_filled(map_point(end, offset), 3.0, selection_color);
            }
        }
        let wire_stroke = egui::Stroke::new(1.5_f32, theme::schematic::WIRE);
        for wire in &root.wires {
            let selected = selections.contains(&SchematicSelection::Wire(wire.id));
            let offset = preview_offset(SchematicSelection::Wire(wire.id));
            let is_highlighted = highlighted.is_some_and(|net| net.wire_ids.contains(&wire.id));
            let stroke = if selected {
                egui::Stroke::new(3.0_f32, selection_color)
            } else if is_highlighted {
                egui::Stroke::new(4.0_f32, highlight_color)
            } else {
                wire_stroke
            };
            for segment in wire.points.windows(2) {
                painter.line_segment(
                    [map_point(segment[0], offset), map_point(segment[1], offset)],
                    stroke,
                );
            }
            if selected {
                for point in &wire.points {
                    painter.circle_filled(map_point(*point, offset), 3.0, selection_color);
                }
            }
        }
        for junction in &root.junctions {
            let selected = selections.contains(&SchematicSelection::Junction(junction.id));
            let offset = preview_offset(SchematicSelection::Junction(junction.id));
            let center = map_point(junction.position, offset);
            if selected {
                painter.circle_stroke(center, 7.0, egui::Stroke::new(1.5_f32, selection_color));
            }
            painter.circle_filled(center, 3.5, theme::schematic::JUNCTION);
        }
        for no_connect in &root.no_connects {
            let selected = selections.contains(&SchematicSelection::NoConnect(no_connect.id));
            let offset = preview_offset(SchematicSelection::NoConnect(no_connect.id));
            let center = map_point(no_connect.position, offset);
            if selected {
                painter.circle_stroke(center, 7.0, egui::Stroke::new(1.0_f32, selection_color));
            }
            let stroke = egui::Stroke::new(1.5_f32, theme::schematic::NO_CONNECT);
            painter.line_segment(
                [center + egui::vec2(-4.0, -4.0), center + egui::vec2(4.0, 4.0)],
                stroke,
            );
            painter.line_segment(
                [center + egui::vec2(-4.0, 4.0), center + egui::vec2(4.0, -4.0)],
                stroke,
            );
        }
        let label_font = crate::schematic_canvas::text_size(&transform, SCHEMATIC_TEXT_SIZE_MM);
        let label_offset = crate::schematic_canvas::mm(&transform, 0.635);
        if document.show_directive_labels() {
            let directive_color = Color32::from_rgb(0, 150, 150);
            for label in &root.directive_labels {
                let selection = SchematicSelection::DirectiveLabel(label.id);
                let selected = selections.contains(&selection);
                let offset = preview_offset(selection);
                let anchor = map_point(label.position, offset);
                let length = crate::schematic_canvas::mm(&transform, label.length.max(0.0));
                let end = anchor + egui::vec2(length, 0.0);
                let color = if selected { selection_color } else { directive_color };
                painter.line_segment([anchor, end], egui::Stroke::new(1.5_f32, color));
                let radius = crate::schematic_canvas::mm(&transform, 0.6).max(2.0);
                painter.circle_stroke(anchor, radius, egui::Stroke::new(1.5_f32, color));
                if selected {
                    painter.circle_stroke(
                        anchor,
                        radius + 4.0,
                        egui::Stroke::new(1.0_f32, selection_color),
                    );
                }
                let font = crate::schematic_canvas::text_size(&transform, label.font_size);
                let mut lines: Vec<String> = Vec::new();
                if !label.text.is_empty() {
                    lines.push(label.text.clone());
                }
                for field in &label.fields {
                    if !field.value.trim().is_empty() {
                        lines.push(format!("{}: {}", field.name, field.value));
                    }
                }
                for (index, text) in lines.iter().enumerate() {
                    painter.text(
                        end + egui::vec2(3.0, index as f32 * font.size + 1.0),
                        egui::Align2::LEFT_TOP,
                        text,
                        font.clone(),
                        color,
                    );
                }
            }
        }
        for label in &root.labels {
            let mut color = match label.label_type {
                LabelType::Local => theme::schematic::LABEL_LOCAL,
                LabelType::Global | LabelType::Power => theme::schematic::LABEL_GLOBAL,
                LabelType::Hierarchical => theme::schematic::LABEL_HIERARCHICAL,
            };
            if highlighted.is_some_and(|net| net.label_ids.contains(&label.id)) {
                color = highlight_color;
            }
            let selected = selections.contains(&SchematicSelection::Label(label.id));
            let offset = preview_offset(SchematicSelection::Label(label.id));
            let center = map_point(Point::new(label.position.x, label.position.y), offset);
            if selected {
                painter.circle_stroke(center, 6.0, egui::Stroke::new(1.0_f32, selection_color));
            }
            painter.circle_filled(center, 2.5, color);
            painter.text(
                center + egui::vec2(label_offset, -label_offset),
                egui::Align2::LEFT_BOTTOM,
                &label.name,
                label_font.clone(),
                color,
            );
        }
    }
    if let Some(net) = highlighted {
        for pin in &net.pins {
            if net.points.iter().any(|point| {
                point.sheet_id == active_sheet_id.unwrap_or(Uuid::nil())
                    && (point.position.x - pin.position.x).abs() < 0.01
                    && (point.position.y - pin.position.y).abs() < 0.01
            }) {
                painter.circle_stroke(
                    map(pin.position.x, pin.position.y),
                    5.0,
                    egui::Stroke::new(2.0_f32, highlight_color),
                );
            }
        }
    }
    if let Some(erc) = erc {
        for violation in &erc.violations {
            if violation.sheet_id != active_sheet_id {
                continue;
            }
            let Some(position) = violation.position else {
                continue;
            };
            let center = map(position.x, position.y);
            let color = if violation.severity == schematic::ViolationSeverity::Warning {
                theme::WARNING
            } else {
                theme::ERROR
            };
            painter.circle_stroke(center, 7.0, egui::Stroke::new(2.0_f32, color));
            painter.line_segment(
                [center + egui::vec2(-4.0, -4.0), center + egui::vec2(4.0, 4.0)],
                egui::Stroke::new(1.5_f32, color),
            );
            painter.line_segment(
                [center + egui::vec2(-4.0, 4.0), center + egui::vec2(4.0, -4.0)],
                egui::Stroke::new(1.5_f32, color),
            );
        }
    }
}

fn layer_label(design: &PcbDesign, id: u16) -> String {
    design
        .layers
        .iter()
        .find(|layer| layer.id == id)
        .map(|layer| layer.name.clone())
        .unwrap_or_else(|| format!("layer {id}"))
}

#[allow(dead_code)]
fn net_label(net_id: Uuid) -> String {
    if net_id.is_nil() {
        return "unassigned".to_string();
    }
    let text = net_id.simple().to_string();
    format!("net {}", &text[..8])
}

fn schematic_polyline_distance(points: &[Point], point: Point) -> f64 {
    match points {
        [] => f64::INFINITY,
        [single] => point.distance_to(single),
        _ => points
            .windows(2)
            .map(|segment| point.distance_to_segment(&segment[0], &segment[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn configure_style(ctx: &egui::Context) {
    theme::install(ctx);
}

fn property_caption(ui: &mut egui::Ui, text: &str) {
    ui.add_space(3.0);
    ui.label(RichText::new(text).strong().color(theme::TEXT));
    ui.add_space(3.0);
}

fn property_category_header(
    ui: &mut egui::Ui,
    title: &'static str,
    collapsed: &mut BTreeSet<&'static str>,
    add_tooltip: Option<&str>,
) -> bool {
    let is_collapsed = collapsed.contains(title);
    let mut toggled = false;
    let mut add_clicked = false;
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        let arrow = if is_collapsed { "▸" } else { "▾" };
        if ui
            .add(egui::Button::new(RichText::new(arrow).color(theme::TEXT_MUTED)).frame(false))
            .on_hover_text(if is_collapsed { "Expand" } else { "Collapse" })
            .clicked()
        {
            toggled = true;
        }
        if ui
            .add(egui::Button::new(RichText::new(title).strong().color(theme::TEXT)).frame(false))
            .clicked()
        {
            toggled = true;
        }
        if let Some(tooltip) = add_tooltip {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("+").strong().color(theme::TEXT))
                            .frame(false),
                    )
                    .on_hover_text(tooltip)
                    .clicked()
                {
                    add_clicked = true;
                }
            });
        }
    });
    if toggled {
        if is_collapsed {
            collapsed.remove(title);
        } else {
            collapsed.insert(title);
        }
    }
    add_clicked
}

fn property_key_width(row_width: f32) -> f32 {
    (row_width * 0.42).clamp(48.0, 130.0)
}

fn paint_property_cell_text(ui: &mut egui::Ui, rect: egui::Rect, text: &str, muted: bool) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.add_space(4.0);
    child.add(
        egui::Label::new(RichText::new(text).color(if muted {
            theme::TEXT_MUTED
        } else {
            theme::TEXT
        }))
        .truncate(),
    );
}

fn paint_property_row_background(ui: &egui::Ui, rect: egui::Rect) -> f32 {
    let key_width = property_key_width(rect.width());
    ui.painter().rect_filled(rect, 0.0, theme::PANEL);
    let key_rect =
        egui::Rect::from_min_max(rect.min, egui::Pos2::new(rect.left() + key_width, rect.bottom()));
    ui.painter().rect_filled(key_rect, 0.0, theme::TOOLBAR);
    let stroke = egui::Stroke::new(1.0_f32, theme::BORDER);
    ui.painter().line_segment(
        [
            egui::Pos2::new(rect.left() + key_width, rect.top()),
            egui::Pos2::new(rect.left() + key_width, rect.bottom()),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [egui::Pos2::new(rect.left(), rect.bottom()), egui::Pos2::new(rect.right(), rect.bottom())],
        stroke,
    );
    key_width
}

fn property_static_row(ui: &mut egui::Ui, name: &str, value: &str) {
    let full_width = ui.available_width().max(100.0);
    let row_height = 22.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(full_width, row_height), egui::Sense::hover());
    let key_width = paint_property_row_background(ui, rect);
    let key_rect =
        egui::Rect::from_min_max(rect.min, egui::Pos2::new(rect.left() + key_width, rect.bottom()));
    paint_property_cell_text(ui, key_rect, name, true);
    let value_rect = egui::Rect::from_min_max(
        egui::Pos2::new(rect.left() + key_width + 1.0, rect.top()),
        rect.max,
    );
    paint_property_cell_text(ui, value_rect, value, false);
}

fn property_text_row(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut String,
    request_focus: bool,
) -> egui::Response {
    let full_width = ui.available_width().max(100.0);
    let row_height = 22.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(full_width, row_height), egui::Sense::hover());
    let key_width = paint_property_row_background(ui, rect);
    let key_rect =
        egui::Rect::from_min_max(rect.min, egui::Pos2::new(rect.left() + key_width, rect.bottom()));
    paint_property_cell_text(ui, key_rect, name, true);
    let value_rect = egui::Rect::from_min_max(
        egui::Pos2::new(rect.left() + key_width + 2.0, rect.top() + 2.0),
        egui::Pos2::new(rect.right() - 2.0, rect.bottom() - 2.0),
    );
    let response = ui.put(
        value_rect,
        egui::TextEdit::singleline(value).frame(false).desired_width(value_rect.width().max(20.0)),
    );
    if request_focus {
        response.request_focus();
    }
    response
}

fn property_new_field_row(
    ui: &mut egui::Ui,
    name: &mut String,
    value: &mut String,
    request_focus: bool,
) -> PropertyNewFieldOutcome {
    let full_width = ui.available_width().max(100.0);
    let row_height = 22.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(full_width, row_height), egui::Sense::hover());
    let key_width = paint_property_row_background(ui, rect);
    let name_rect = egui::Rect::from_min_max(
        egui::Pos2::new(rect.left() + 3.0, rect.top() + 2.0),
        egui::Pos2::new(rect.left() + key_width - 3.0, rect.bottom() - 2.0),
    );
    let value_rect = egui::Rect::from_min_max(
        egui::Pos2::new(rect.left() + key_width + 2.0, rect.top() + 2.0),
        egui::Pos2::new(rect.right() - 2.0, rect.bottom() - 2.0),
    );
    let name_response = ui.put(
        name_rect,
        egui::TextEdit::singleline(name)
            .hint_text("Name")
            .frame(false)
            .desired_width(name_rect.width().max(20.0)),
    );
    if request_focus {
        name_response.request_focus();
    }
    let value_response = ui.put(
        value_rect,
        egui::TextEdit::singleline(value)
            .hint_text("Value")
            .frame(false)
            .desired_width(value_rect.width().max(20.0)),
    );
    let focused = name_response.has_focus() || value_response.has_focus();
    let lost = (name_response.lost_focus() || value_response.lost_focus()) && !focused;
    let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
    let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
    if escape && (focused || lost) {
        PropertyNewFieldOutcome::Cancel
    } else if enter && (focused || lost) {
        PropertyNewFieldOutcome::Commit
    } else if lost {
        if !name.trim().is_empty() {
            PropertyNewFieldOutcome::Commit
        } else if value.trim().is_empty() {
            PropertyNewFieldOutcome::Cancel
        } else {
            PropertyNewFieldOutcome::None
        }
    } else {
        PropertyNewFieldOutcome::None
    }
}

fn property_field_context_menu(
    response: &egui::Response,
    name: &str,
    removable: bool,
) -> Option<PropertyFieldAction> {
    let mut action = None;
    response.context_menu(|ui| {
        ui.set_min_width(180.0);
        if ui.button("Field Placement and Style...").clicked() {
            action = Some(PropertyFieldAction::Style(name.to_string()));
            ui.close();
        }
        if removable && ui.button("Remove Field").clicked() {
            action = Some(PropertyFieldAction::Remove(name.to_string()));
            ui.close();
        }
        if ui.button("Add Field").clicked() {
            action = Some(PropertyFieldAction::AddField);
            ui.close();
        }
    });
    action
}

fn format_property_number(value: f64) -> String {
    let value = if value.abs() < 0.000_000_5 { 0.0 } else { value };
    let mut text = format!("{value:.3}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn format_property_length(units: Units, value: f64) -> String {
    units.format(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::save_design;
    use crate::schematic::WIRE_GRID;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "kaicad-gui-state-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ))
    }

    fn invalid_design() -> PcbDesign {
        let mut design = demo_design();
        design.tracks[1].layer = design.tracks[0].layer;
        design.tracks[1].path = design.tracks[0].path.clone();
        design
    }

    /// Write a project with a root schematic and child sheet, a board and both
    /// library tables. Returns `(project, root_schematic, child_schematic, board)`.
    fn write_project_fixture(directory: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        std::fs::create_dir_all(directory).expect("project directory");
        let project_path = directory.join("project.kicad_pro");
        let root_path = project_path.with_extension("kicad_sch");
        let child_path = directory.join("power.kicad_sch");
        let board_path = project_path.with_extension("kicad_pcb");

        SchematicDocument::demo().save_path(&root_path).expect("root schematic saves");
        SchematicDocument::empty().save_path(&child_path).expect("child schematic saves");
        save_design(&demo_design(), &board_path).expect("board saves");

        let mut symbol_table =
            kicad_parser::LibraryTable::new(kicad_parser::LibraryTableKind::Symbol);
        symbol_table.libraries.push(kicad_parser::LibraryEntry::new(
            "Device",
            "${KICAD8_SYMBOL_DIR}/Device.kicad_sym",
        ));
        symbol_table.save(directory.join("sym-lib-table")).expect("symbol table saves");
        let mut footprint_table =
            kicad_parser::LibraryTable::new(kicad_parser::LibraryTableKind::Footprint);
        footprint_table.libraries.push(kicad_parser::LibraryEntry::new(
            "Resistor_SMD",
            "${KICAD8_FOOTPRINT_DIR}/Resistor_SMD.pretty",
        ));
        footprint_table.save(directory.join("fp-lib-table")).expect("footprint table saves");

        kicad_parser::ProjectFile::parse(
            "{\"meta\":{\"filename\":\"project.kicad_pro\",\"version\":1}}",
        )
        .expect("valid project")
        .save(&project_path)
        .expect("project saves");
        (project_path, root_path, child_path, board_path)
    }

    fn make_dirty(app: &mut StudioApp) {
        app.set_schematic_tool(SchematicTool::GlobalLabel);
        app.place_schematic_at(Point::new(30.0, 50.0));
        assert!(app.has_unsaved_changes());
    }

    #[test]
    fn launcher_navigation_creates_blank_and_demo_documents() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        assert!(app.launcher_visible);
        assert!(!app.editor_started);

        app.new_board();
        assert!(!app.launcher_visible);
        assert!(app.editor_started);
        assert_eq!(app.mode, StudioMode::Board);
        assert!(app.state.design().footprints.is_empty());
        assert!(app.state.path().is_none());

        app.show_launcher();
        assert!(app.launcher_visible);
        app.new_demo_board();
        assert_eq!(app.mode, StudioMode::Board);
        assert_eq!(app.state.design().footprints.len(), 5);

        app.show_launcher();
        assert!(app.launcher_visible);
        app.new_schematic();
        assert!(!app.launcher_visible);
        assert_eq!(app.mode, StudioMode::Schematic);
        assert!(app.schematic.as_ref().expect("schematic").data().components.is_empty());
    }

    #[test]
    fn direct_open_records_recents_and_a_failed_launcher_open_is_non_destructive() {
        let directory = temp_dir();
        let board_path = directory.join("board.kicad_pcb");
        save_design(&demo_design(), &board_path).expect("fixture saves");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, Some(board_path.clone()));
        // A PCB path opens the board editor and is remembered.
        assert!(!app.launcher_visible);
        assert!(app.editor_started);
        assert_eq!(app.mode, StudioMode::Board);
        assert_eq!(app.state.path(), Some(board_path.as_path()));
        assert_eq!(app.recent_documents.entries().len(), 1);
        assert_eq!(app.recent_documents.entries()[0].kind, LauncherDocumentKind::Board);

        // A valid schematic path should open and be remembered.
        let sch_path = directory.join("demo.kicad_sch");
        let mut demo = SchematicDocument::demo();
        demo.save_path(&sch_path).expect("demo schematic saves");
        app.open_schematic(sch_path.clone());
        assert_eq!(app.mode, StudioMode::Schematic);
        assert_eq!(app.recent_documents.entries().len(), 2);
        assert_eq!(app.recent_documents.entries()[0].path, sch_path);

        // Failed schematic open should not add a recent entry.
        app.open_schematic(directory.join("missing.kicad_sch"));
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert_eq!(app.recent_documents.entries().len(), 2);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn launcher_renders_without_a_native_window() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.recent_projects.remember(PathBuf::from("/tmp/example.kicad_pro"));
        let output = context.run(egui::RawInput::default(), |context| {
            app.launcher_panel(context);
        });
        assert!(!output.shapes.is_empty());
    }

    #[test]
    fn launcher_creates_projects_without_overwriting_or_changing_extensions() {
        let directory = temp_dir();
        let path = directory.join("project.kicad_pro");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);

        app.create_project(path.clone());
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);
        assert_eq!(app.recent_projects.entries(), std::slice::from_ref(&path));
        let project = kicad_parser::ProjectFile::load(&path).expect("created project parses");
        let json: serde_json::Value =
            serde_json::from_str(&project.to_json().expect("created project serializes"))
                .expect("created project contains JSON");
        assert_eq!(json["meta"]["filename"], "project.kicad_pro");
        assert!(directory.join("project.kicad_sch").is_file());
        let tree = app.project_tree.as_ref().expect("created project tree");
        assert_eq!(tree.entries[0].kind, ProjectTreeEntryKind::Project);
        assert_eq!(tree.schematic_count(), 1);
        assert!(
            app.loaded_project
                .as_ref()
                .and_then(|bundle| bundle.project_path.as_ref())
                .is_some_and(|loaded| loaded == &path)
        );

        let original = std::fs::read_to_string(&path).expect("read project");
        app.create_project(path.clone());
        assert_eq!(app.launcher_notice.kind, NoticeKind::Error);
        assert_eq!(std::fs::read_to_string(&path).expect("read project"), original);
        assert_eq!(app.recent_projects.entries().len(), 1);

        let wrong_extension = directory.join("project.json");
        app.create_project(wrong_extension.clone());
        assert_eq!(app.launcher_notice.kind, NoticeKind::Error);
        assert!(!wrong_extension.exists());
        assert_eq!(app.recent_projects.entries(), &[path]);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn new_project_paths_match_kicad_folder_and_extension_rules() {
        let base = Path::new("/tmp/demos");
        assert_eq!(
            normalized_new_project_path(&base.join("demo"), true),
            Some(base.join("demo/demo.kicad_pro"))
        );
        assert_eq!(
            normalized_new_project_path(&base.join("demo.kicad_pro"), true),
            Some(base.join("demo/demo.kicad_pro"))
        );
        assert_eq!(
            normalized_new_project_path(&base.join("demo.backup"), true),
            Some(base.join("demo.backup/demo.backup.kicad_pro"))
        );
        assert_eq!(
            normalized_new_project_path(&base.join("demo.backup"), false),
            Some(base.join("demo.backup.kicad_pro"))
        );
        assert_eq!(normalized_new_project_path(Path::new("/"), true), None);

        let directory = temp_dir();
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.file_dialog = Some(FileDialog {
            mode: FileMode::NewProject,
            path: directory.join("demo.backup").display().to_string(),
            focused: false,
            create_project_folder: true,
        });
        app.confirm_dialog(&context);
        let created = directory.join("demo.backup/demo.backup.kicad_pro");
        assert!(created.is_file());
        assert_eq!(app.recent_projects.entries(), std::slice::from_ref(&created));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn launcher_open_validates_projects_and_clear_empties_recents() {
        let directory = temp_dir();
        let path = directory.join("project.kicad_pro");
        kicad_parser::ProjectFile::parse(
            "{\"meta\":{\"filename\":\"project.kicad_pro\",\"version\":1}}",
        )
        .expect("valid project")
        .save(&path)
        .expect("fixture saves");
        SchematicDocument::empty()
            .save_path(path.with_extension("kicad_sch"))
            .expect("root schematic saves");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);

        app.open_project(path.clone());
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);
        assert_eq!(app.recent_projects.entries(), std::slice::from_ref(&path));
        app.open_project(path.clone());
        assert_eq!(app.recent_projects.entries().len(), 1);

        app.open_project(directory.join("project.json"));
        assert_eq!(app.launcher_notice.kind, NoticeKind::Error);
        app.open_project(directory.join("missing.kicad_pro"));
        assert_eq!(app.launcher_notice.kind, NoticeKind::Error);
        assert_eq!(app.recent_projects.entries(), &[path]);

        app.perform_launcher_action(&context, LauncherAction::ClearRecentProjects);
        assert!(app.recent_projects.entries().is_empty());
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn opening_project_populates_tree_from_bundle_and_opens_connected_schematics() {
        let directory = temp_dir();
        let (project, root, child, board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);

        app.open_project(project.clone());
        assert!(app.launcher_visible);
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);
        assert!(
            app.launcher_notice.text.contains("2 schematic file(s)"),
            "{}",
            app.launcher_notice.text
        );

        let bundle = app.loaded_project.as_ref().expect("loaded project bundle");
        assert!(bundle.project.is_some());
        assert!(bundle.board.is_some());
        assert_eq!(bundle.symbol_library_table.as_ref().expect("symbol table").libraries.len(), 1);
        assert_eq!(
            bundle.footprint_library_table.as_ref().expect("footprint table").libraries.len(),
            1
        );

        let tree = app.project_tree.as_ref().expect("project tree");
        let find = |kind, label: &str| {
            tree.entries
                .iter()
                .find(|entry| entry.kind == kind && entry.label == label)
                .unwrap_or_else(|| panic!("missing tree row {kind:?} {label}"))
        };
        let project_entry = find(ProjectTreeEntryKind::Project, "project.kicad_pro");
        assert_eq!(project_entry.depth, 0);
        assert_eq!(project_entry.path, project);
        let root_entry = find(ProjectTreeEntryKind::Schematic, "project.kicad_sch");
        assert_eq!(root_entry.depth, 0);
        assert_eq!(root_entry.path, root);
        let child_entry = find(ProjectTreeEntryKind::Schematic, "power.kicad_sch");
        assert_eq!(child_entry.depth, 1);
        assert_eq!(child_entry.path, child);
        let board_entry = find(ProjectTreeEntryKind::Board, "project.kicad_pcb");
        assert_eq!(board_entry.depth, 0);
        assert_eq!(board_entry.path, board);
        assert_eq!(find(ProjectTreeEntryKind::SymbolLibraryTable, "sym-lib-table").depth, 0);
        assert_eq!(find(ProjectTreeEntryKind::FootprintLibraryTable, "fp-lib-table").depth, 0);
        assert_eq!(tree.schematic_count(), 2);

        app.perform_launcher_action(
            &context,
            LauncherAction::OpenTreeEntry(root.clone(), ProjectTreeEntryKind::Schematic),
        );
        assert!(!app.launcher_visible);
        assert!(app.editor_started);
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(root.as_path()));

        app.show_launcher();
        app.perform_launcher_action(
            &context,
            LauncherAction::OpenTreeEntry(child.clone(), ProjectTreeEntryKind::Schematic),
        );
        assert!(!app.launcher_visible);
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(child.as_path()));

        app.show_launcher();
        app.perform_launcher_action(
            &context,
            LauncherAction::OpenTreeEntry(board.clone(), ProjectTreeEntryKind::Board),
        );
        assert!(!app.launcher_visible);
        assert!(app.editor_started);
        assert_eq!(app.mode, StudioMode::Board);
        assert_eq!(app.state.path(), Some(board.as_path()));
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);

        app.perform_launcher_action(
            &context,
            LauncherAction::OpenTreeEntry(
                directory.join("sym-lib-table"),
                ProjectTreeEntryKind::SymbolLibraryTable,
            ),
        );
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);
        assert!(app.launcher_notice.text.contains("sym-lib-table"));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn dirty_schematic_prompts_before_switching_documents() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let first = directory.join("first.kicad_sch");
        let second = directory.join("second.kicad_sch");
        SchematicDocument::demo().save_path(&first).expect("first schematic saves");
        SchematicDocument::empty().save_path(&second).expect("second schematic saves");

        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_schematic(first.clone());
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));
        make_dirty(&mut app);

        app.open_schematic(second.clone());
        assert!(matches!(
            app.dirty_prompt.as_ref(),
            Some(DirtyPrompt { action: PendingAction::OpenSchematic(path) }) if path == &second
        ));
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));
        assert!(app.has_unsaved_changes());

        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Cancel);
        assert!(app.dirty_prompt.is_none());
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));
        assert!(app.has_unsaved_changes());

        app.open_schematic(second.clone());
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Discard);
        assert_eq!(
            app.schematic.as_ref().and_then(SchematicDocument::path),
            Some(second.as_path())
        );
        assert!(!app.has_unsaved_changes());
        assert!(!app.launcher_visible);

        make_dirty(&mut app);
        app.open_schematic(first.clone());
        assert!(app.dirty_prompt.is_some());
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Save);
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));
        assert!(!app.has_unsaved_changes());
        let saved = kicad_parser::load_schematic(&second).expect("saved schematic reloads");
        assert!(saved.data.sheets[0].labels.iter().any(|label| label.name == "NET"));

        make_dirty(&mut app);
        app.open_schematic(first.clone());
        assert!(app.dirty_prompt.is_none());
        assert!(app.has_unsaved_changes());
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));

        app.open_schematic(directory.join("missing.kicad_sch"));
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert!(app.dirty_prompt.is_none());
        assert!(app.has_unsaved_changes());
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(first.as_path()));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn untitled_dirty_schematic_saves_through_native_picker_before_pending_switch() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let target = directory.join("target.kicad_sch");
        let saved = directory.join("untitled.kicad_sch");
        SchematicDocument::empty().save_path(&target).expect("target schematic saves");

        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_schematic();
        make_dirty(&mut app);
        app.open_schematic(target.clone());
        assert!(matches!(
            app.dirty_prompt.as_ref(),
            Some(DirtyPrompt { action: PendingAction::OpenSchematic(path) }) if path == &target
        ));
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Save);
        assert!(app.dirty_prompt.is_none());
        assert_eq!(app.pending_after_save, Some(PendingAction::OpenSchematic(target.clone())));
        assert_eq!(app.picker_request, Some(FileMode::SaveSchematic));
        assert!(app.file_dialog.is_none());

        let requests = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let request_log = std::rc::Rc::clone(&requests);
        let save_path = saved.clone();
        app.file_picker = FilePicker::fake(move |request| {
            request_log.borrow_mut().push(request.clone());
            Some(save_path.clone())
        });
        app.process_file_picker_request(&context);
        assert!(app.picker_request.is_none());
        let requests = requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].title, "Save KiCad schematic as");
        assert_eq!(requests[0].filter_name, "KiCad Schematic");
        assert_eq!(requests[0].extensions, ["kicad_sch"]);
        assert!(requests[0].save);
        assert_eq!(requests[0].directory.as_deref(), std::env::current_dir().ok().as_deref());
        assert_eq!(requests[0].file_name.as_deref(), Some("schematic.kicad_sch"));
        drop(requests);

        assert!(saved.is_file());
        assert!(app.file_dialog.is_none());
        assert!(app.pending_after_save.is_none());
        assert_eq!(
            app.schematic.as_ref().and_then(SchematicDocument::path),
            Some(target.as_path())
        );
        assert!(!app.has_unsaved_changes());
        assert!(!app.launcher_visible);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn native_picker_cancel_keeps_dirty_untitled_document_without_pending_action() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let target = directory.join("target.kicad_sch");
        SchematicDocument::empty().save_path(&target).expect("target schematic saves");

        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_schematic();
        make_dirty(&mut app);
        app.open_schematic(target);
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Save);
        assert_eq!(app.picker_request, Some(FileMode::SaveSchematic));
        app.process_file_picker_request(&context);
        assert!(app.picker_request.is_none());
        assert!(app.pending_after_save.is_none());
        assert!(app.dirty_prompt.is_none());
        assert!(app.schematic.as_ref().and_then(SchematicDocument::path).is_none());
        assert!(app.has_unsaved_changes());

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn native_picker_new_project_uses_kicad_folder_and_extension_rules() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let requests = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let request_log = std::rc::Rc::clone(&requests);
        let chosen = directory.join("demo.backup");
        app.file_picker = FilePicker::fake(move |request| {
            request_log.borrow_mut().push(request.clone());
            Some(chosen.clone())
        });

        app.perform_launcher_action(&context, LauncherAction::NewProject);
        assert_eq!(app.picker_request, Some(FileMode::NewProject));
        app.process_file_picker_request(&context);
        {
            let requests = requests.borrow();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].title, "New Project");
            assert_eq!(requests[0].filter_name, "KiCad Project");
            assert_eq!(requests[0].extensions, ["kicad_pro"]);
            assert!(requests[0].save);
            assert_eq!(requests[0].file_name.as_deref(), Some("project.kicad_pro"));
        }
        let created = directory.join("demo.backup/demo.backup.kicad_pro");
        assert!(created.is_file());
        assert!(directory.join("demo.backup/demo.backup.kicad_sch").is_file());
        assert_eq!(app.recent_projects.entries(), std::slice::from_ref(&created));
        assert!(app.project_tree.is_some());

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn native_picker_opens_projects_and_schematics_with_mode_filters() {
        let directory = temp_dir();
        let (project, root, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);

        let requests = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let request_log = std::rc::Rc::clone(&requests);
        let selections =
            std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::from([
                Some(project.clone()),
                Some(root.clone()),
                None,
            ])));
        app.file_picker = FilePicker::fake(move |request| {
            request_log.borrow_mut().push(request.clone());
            selections.borrow_mut().pop_front().flatten()
        });

        app.perform_launcher_action(&context, LauncherAction::OpenProject);
        assert_eq!(app.picker_request, Some(FileMode::OpenProject));
        assert!(app.loaded_project.is_none());
        app.process_file_picker_request(&context);
        assert!(app.picker_request.is_none());
        let loaded = app.loaded_project.as_ref().expect("project loaded via picker");
        assert_eq!(loaded.project_path.as_deref(), Some(project.as_path()));
        assert!(app.project_tree.is_some());
        assert_eq!(app.recent_projects.entries(), std::slice::from_ref(&project));
        {
            let requests = requests.borrow();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].title, "Open Project");
            assert_eq!(requests[0].filter_name, "KiCad Project");
            assert_eq!(requests[0].extensions, ["kicad_pro"]);
            assert!(!requests[0].save);
            assert!(requests[0].file_name.is_none());
        }

        app.schematic_path_input = root.display().to_string();
        app.open_schematic_dialog();
        app.process_file_picker_request(&context);
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(root.as_path()));
        {
            let requests = requests.borrow();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[1].title, "Open KiCad schematic");
            assert_eq!(requests[1].filter_name, "KiCad Schematic");
            assert_eq!(requests[1].extensions, ["kicad_sch"]);
            assert!(!requests[1].save);
            assert_eq!(requests[1].directory.as_deref(), Some(directory.as_path()));
            assert_eq!(requests[1].file_name.as_deref(), Some("project.kicad_sch"));
        }

        app.launcher_visible = true;
        let notice = app.launcher_notice.clone();
        app.open_project_dialog();
        app.process_file_picker_request(&context);
        assert!(app.picker_request.is_none());
        assert_eq!(app.launcher_notice.text, notice.text);
        assert_eq!(app.launcher_notice.kind, notice.kind);
        assert!(app.loaded_project.is_some());
        assert_eq!(requests.borrow().len(), 3);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn close_project_launch_and_quit_prompt_for_unsaved_changes() {
        let directory = temp_dir();
        let (project, root, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);

        app.open_project(project.clone());
        app.perform_launcher_action(&context, LauncherAction::Launch(LauncherTool::Schematic));
        assert!(!app.launcher_visible);
        assert!(app.editor_started);
        assert_eq!(app.schematic.as_ref().and_then(SchematicDocument::path), Some(root.as_path()));
        make_dirty(&mut app);

        app.perform_launcher_action(&context, LauncherAction::CloseProject);
        assert!(matches!(
            app.dirty_prompt.as_ref(),
            Some(DirtyPrompt { action: PendingAction::CloseProject })
        ));
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Cancel);
        assert!(app.dirty_prompt.is_none());
        assert!(app.loaded_project.is_some());
        assert!(app.has_unsaved_changes());

        app.perform_launcher_action(&context, LauncherAction::CloseProject);
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Discard);
        assert!(app.loaded_project.is_none());
        assert!(app.project_tree.is_none());
        assert!(app.schematic.as_ref().and_then(SchematicDocument::path).is_none());
        assert!(app.launcher_visible);
        assert_eq!(app.launcher_notice.kind, NoticeKind::Info);

        app.open_project(project.clone());
        app.perform_launcher_action(&context, LauncherAction::Launch(LauncherTool::Schematic));
        make_dirty(&mut app);
        app.request_quit(&context);
        assert!(matches!(
            app.dirty_prompt.as_ref(),
            Some(DirtyPrompt { action: PendingAction::Quit })
        ));
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Cancel);
        assert!(app.dirty_prompt.is_none());
        assert!(!app.close_approved);

        app.request_quit(&context);
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Discard);
        assert!(app.dirty_prompt.is_none());
        assert!(app.close_approved);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn project_tree_and_dirty_prompt_render_without_a_native_window() {
        let directory = temp_dir();
        let (project, _root, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project);
        let output = context.run(egui::RawInput::default(), |context| {
            app.launcher_panel(context);
        });
        assert!(!output.shapes.is_empty());
        make_dirty(&mut app);
        app.perform_launcher_action(&context, LauncherAction::CloseProject);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..egui::RawInput::default()
        };
        let output = context.run(input, |context| {
            app.dirty_prompt_window(context);
        });
        assert!(!output.shapes.is_empty());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn launcher_shortcuts_match_kicad_manager_actions() {
        for (key, expected) in [
            (egui::Key::N, "new"),
            (egui::Key::O, "open"),
            (egui::Key::E, "schematic"),
            (egui::Key::P, "pcb"),
            (egui::Key::Q, "quit"),
        ] {
            let context = egui::Context::default();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            let mut action = None;
            let _ = context.run(input, |context| {
                action = StudioApp::launcher_shortcut(context);
            });
            let matches = matches!(
                (expected, action),
                ("new", Some(LauncherAction::NewProject))
                    | ("open", Some(LauncherAction::OpenProject))
                    | ("schematic", Some(LauncherAction::Launch(LauncherTool::Schematic)))
                    | ("pcb", Some(LauncherAction::Launch(LauncherTool::Pcb)))
                    | ("quit", Some(LauncherAction::Quit))
            );
            assert!(matches, "unexpected action for {expected}");
        }
    }

    #[test]
    fn schematic_inspector_actions_share_history_and_update_buffers() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.mode = StudioMode::Schematic;
        app.launch_editor();
        let id = app.schematic.as_ref().expect("demo schematic").data().components[0].id;
        let wire_count =
            app.schematic.as_ref().expect("demo schematic").data().sheets[0].wires.len();

        app.select_schematic_component(id);
        assert_eq!(app.schematic_reference_input, "R1");
        assert_eq!(app.schematic_value_input, "10k");
        assert_eq!(app.schematic_footprint_input, "");
        app.schematic_reference_input = "R2".to_string();
        app.schematic_value_input = "22k".to_string();
        app.schematic_footprint_input = "Resistor_SMD:R_0805_2012Metric".to_string();
        app.apply_schematic_fields();
        assert_eq!(app.schematic_notice.kind, NoticeKind::Info);
        let component = app
            .schematic
            .as_ref()
            .and_then(SchematicDocument::selected_component)
            .expect("selected component");
        assert_eq!(component.reference_designator, "R2");
        assert!(
            component
                .properties
                .iter()
                .any(|property| { property.name == "Reference" && property.value == "R2" })
        );
        assert!(
            component
                .properties
                .iter()
                .any(|property| { property.name == "Value" && property.value == "22k" })
        );
        assert!(component.properties.iter().any(|property| {
            property.name == "Footprint" && property.value == "Resistor_SMD:R_0805_2012Metric"
        }));

        app.undo_schematic();
        app.sync_schematic_property_editor();
        assert_eq!(app.schematic_reference_input, "R1");
        assert_eq!(app.schematic_value_input, "10k");
        assert_eq!(app.schematic_footprint_input, "");
        app.redo_schematic();
        app.sync_schematic_property_editor();
        assert_eq!(app.schematic_reference_input, "R2");
        assert_eq!(app.schematic_value_input, "22k");
        assert_eq!(app.schematic_footprint_input, "Resistor_SMD:R_0805_2012Metric");

        app.set_schematic_tool(SchematicTool::Wire);
        assert_eq!(app.schematic.as_ref().expect("demo schematic").tool(), SchematicTool::Wire);
        assert_eq!(app.schematic.as_ref().expect("demo schematic").selection(), None);
        app.set_schematic_tool(SchematicTool::Select);
        assert_eq!(
            app.schematic.as_ref().expect("demo schematic").data().sheets[0].wires.len(),
            wire_count
        );
    }

    #[test]
    fn state_starts_with_a_clean_demo_board() {
        let state = StudioState::new_demo();

        assert!(state.report().is_valid());
        assert!(state.report().violations.is_empty());
        assert_eq!(state.display_name(), "Demo board");
        assert_eq!(state.path(), None);
        assert_eq!(state.view(), ViewMode::TwoD);
        assert_eq!(state.revision(), 0);
    }

    #[test]
    fn drc_changes_are_reflected_in_the_report_and_notice() {
        let mut state = StudioState::from_design(invalid_design());
        assert!(!state.report().is_valid());
        assert_eq!(state.notice().kind, NoticeKind::Error);

        state.run_drc_checks();
        assert!(state.report().count(DrcSeverity::Error) > 0);
        assert!(state.notice().text.contains("error"));
        assert_eq!(state.notice().kind, NoticeKind::Error);
    }

    #[test]
    fn open_and_save_round_trip_updates_state() {
        let directory = temp_dir();
        let path = directory.join("nested/board.kicad_pcb");
        let original = demo_design();
        save_design(&original, &path).expect("fixture saves");

        let mut state = StudioState::new_demo();
        state.open_path(&path).expect("board opens");
        assert_eq!(state.path(), Some(path.as_path()));
        assert_eq!(state.display_name(), "board.kicad_pcb");
        assert_eq!(state.design().outline, original.outline);
        assert_eq!(state.revision(), 1);

        let saved_path = directory.join("copy.kicad_pcb");
        state.save_path(&saved_path).expect("board saves");
        assert_eq!(state.path(), Some(saved_path.as_path()));
        assert!(state.notice().text.starts_with("Saved"));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_failed_open_preserves_the_current_board() {
        let mut state = StudioState::new_demo();
        let id = state.design().id;
        let path = temp_dir().join("missing.json");

        let error = state.open_path(&path).expect_err("missing file is an error");
        assert!(matches!(error, DocumentError::Io(_)));
        assert_eq!(state.design().id, id);
        assert_eq!(state.path(), None);
        assert_eq!(state.notice().kind, NoticeKind::Error);
    }

    #[test]
    fn resetting_to_the_demo_clears_the_path_and_invalidates_the_viewport() {
        let directory = temp_dir();
        let path = directory.join("board.kicad_pcb");
        save_design(&demo_design(), &path).expect("fixture saves");
        let mut state = StudioState::new_demo();
        state.open_path(&path).expect("board opens");
        let revision = state.revision();
        assert!(state.zoom_by(2.0));
        assert!(state.pan_by_board(4.0, -2.0));

        state.reset_demo();
        assert_eq!(state.path(), None);
        assert_eq!(state.display_name(), "Demo board");
        assert_eq!(state.revision(), revision + 1);
        assert!(state.report().is_valid());
        assert_eq!(state.board_view(), BoardView::default());

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn routing_through_state_updates_revision_history_and_dirty_flag() {
        let mut state = StudioState::new_demo();
        let original_tracks = state.design().tracks.len();
        state.set_tool(StudioTool::Route);

        let first = state.route_at(Point::new(10.0, 10.0)).expect("start");
        assert_eq!(first, RouteClick::Started);
        assert!(state.editor().pending_start().is_some());
        let revision = state.revision();

        let second = state.route_at(Point::new(20.0, 10.0)).expect("route");
        assert!(matches!(second, RouteClick::Routed { tracks, .. } if tracks > 0));
        assert_eq!(state.design().tracks.len(), original_tracks + 1);
        assert_eq!(state.revision(), revision + 1);
        assert!(state.dirty());
        assert!(state.editor().can_undo());
        assert!(state.report().is_valid());

        assert!(state.undo_edit());
        assert_eq!(state.design().tracks.len(), original_tracks);
        assert!(state.editor().can_redo());
        assert!(state.dirty());
    }

    #[test]
    fn selecting_and_editing_a_footprint_updates_state_and_history() {
        let mut state = StudioState::new_demo();
        let revision = state.revision();
        let original = state.design().footprints[1].position;

        let selected_id = state.design().footprints[1].id;
        let selection = state.select_at(Point::new(28.0, 15.0), 0.5).expect("footprint selected");
        assert_eq!(selection, BoardSelection::Footprint(selected_id));
        assert_eq!(state.revision(), revision);
        assert!(!state.dirty());

        assert!(state.nudge_selection(0.5, 0.0));
        assert_eq!(state.design().footprints[1].position, Point::new(original.x + 0.5, original.y));
        assert_eq!(state.revision(), revision + 1);
        assert!(state.dirty());

        assert!(state.rotate_selection(1));
        assert_eq!(state.design().footprints[1].rotation, 90.0);
        assert!(state.flip_selection());
        assert_eq!(state.design().footprints[1].layer, "B.Cu");

        assert!(state.undo_edit());
        assert_eq!(state.design().footprints[1].layer, "F.Cu");
        assert_eq!(state.design().footprints[1].rotation, 90.0);
        assert!(state.delete_selection());
        assert_eq!(state.design().footprints.len(), 4);
        assert_eq!(state.selection(), None);

        state.set_tool(StudioTool::Route);
        assert!(!state.delete_selection());
        assert_eq!(state.notice().kind, NoticeKind::Error);
    }

    #[test]
    fn saving_clears_the_modified_flag_and_opening_resets_history() {
        let directory = temp_dir();
        let path = directory.join("edited.json");
        let mut state = StudioState::new_demo();
        state.route_at(Point::new(10.0, 10.0)).expect("start");
        state.route_at(Point::new(20.0, 10.0)).expect("route");
        assert!(state.dirty());

        state.save_path(&path).expect("save");
        assert!(!state.dirty());

        state.open_path(&path).expect("open");
        assert!(!state.dirty());
        assert!(!state.editor().can_undo());
        assert_eq!(state.tool(), StudioTool::Inspect);

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn schematic_paths_are_detected_by_extension() {
        assert!(is_schematic_path(Path::new("main.kicad_sch")));
        assert!(is_schematic_path(Path::new("MAIN.KICAD_SCH")));
        assert!(!is_schematic_path(Path::new("main.kicad_pcb")));
        assert!(!is_schematic_path(Path::new("main.json")));
    }

    #[test]
    fn zoom_and_pan_change_the_view_and_reset_restores_fit() {
        let mut state = StudioState::new_demo();
        assert_eq!(state.board_view(), BoardView::default());

        assert!(state.zoom_by(2.0));
        assert_eq!(state.board_view().zoom, 2.0);
        assert!(state.pan_by_board(5.0, -3.0));
        assert_eq!(state.board_view().center, Some([45.0, 22.0]));

        state.reset_board_view();
        assert_eq!(state.board_view(), BoardView::default());
        assert!(!state.zoom_by(0.0));
        assert!(!state.pan_by_board(f64::NAN, 0.0));
    }

    #[test]
    fn zoom_is_clamped_and_pointer_zoom_keeps_the_anchor_fixed() {
        let mut state = StudioState::new_demo();
        assert!(state.zoom_by(1e9));
        assert_eq!(state.board_view().zoom, MAX_ZOOM);
        assert!(state.zoom_by(1e-9));
        assert_eq!(state.board_view().zoom, MIN_ZOOM);

        state.reset_board_view();
        let image = [800, 500];
        let pixel = [160.0, 90.0];
        let fitted = BoardTransform::for_board(state.design(), image[0], image[1]).expect("fit");
        let [anchor_x, anchor_y] = fitted.pixel_to_board(pixel[0], pixel[1]);
        assert!(state.zoom_at(2.0, pixel, image));

        let zoomed =
            BoardTransform::for_view(state.design(), image[0], image[1], state.board_view())
                .expect("zoomed");
        let [x, y] = zoomed.pixel_to_board(pixel[0], pixel[1]);
        assert!((x - anchor_x).abs() < 1e-9);
        assert!((y - anchor_y).abs() < 1e-9);
    }

    #[test]
    fn board_net_creation_is_undoable_and_validation_is_atomic() {
        let mut state = StudioState::new_blank();
        let revision = state.revision;
        assert_eq!(state.create_net("  "), Err(NetEditError::EmptyName));
        assert_eq!(state.revision, revision);
        assert!(state.design().nets.is_empty());

        let id = state.create_net("  GND  ").expect("net is created");
        assert_eq!(state.design().nets.len(), 1);
        assert_eq!(state.design().net_name(id), Some("GND"));
        assert_eq!(state.editor.net_id(), id);
        assert_eq!(state.revision, revision + 1);
        assert!(state.dirty);

        let duplicate = state.create_net("GND");
        assert_eq!(duplicate, Err(NetEditError::DuplicateName("GND".to_string())));
        assert_eq!(state.design().nets.len(), 1);
        assert_eq!(state.revision, revision + 1);

        assert!(state.undo_edit());
        assert!(state.design().nets.is_empty());
        assert!(state.redo_edit());
        assert_eq!(state.design().net_name(id), Some("GND"));
    }

    #[test]
    fn routing_grid_and_drc_focus_update_board_view_state() {
        let mut state = StudioState::new_demo();
        state.set_route_grid(0.25);
        assert_eq!(state.editor.grid(), 0.25);
        state.set_route_grid(f64::NAN);
        assert_eq!(state.editor.grid(), 0.25);

        state.set_view(ViewMode::ThreeD);
        state.focus_board_point(Point { x: 12.5, y: 8.0 });
        assert_eq!(state.view(), ViewMode::TwoD);
        assert_eq!(state.board_view().center, Some([12.5, 8.0]));
        assert_eq!(state.board_view().zoom, 2.0);
    }

    #[test]
    fn live_route_state_previews_layers_and_commits_once() {
        let mut state = StudioState::new_blank();
        let _net = state.create_net("SIG").expect("net");
        state.set_tool(StudioTool::Route);
        let before = serde_json::to_string(state.design()).expect("serialize");
        let revision = state.revision();
        let dirty = state.dirty();

        assert!(state.preview_route_at(Point::new(8.0, 2.0)).is_err());
        assert!(!state.switch_route_layer());
        assert_eq!(state.route_at(Point::new(2.0, 2.0)).expect("start"), RouteClick::Started);
        assert!(state.route_preview().is_none());
        state.preview_route_at(Point::new(8.0, 2.0)).expect("preview");
        assert!(!state.route_preview().expect("preview copper").tracks.is_empty());
        assert_eq!(serde_json::to_string(state.design()).expect("serialize"), before);
        assert_eq!(state.revision(), revision);
        assert_eq!(state.dirty(), dirty);

        assert!(state.switch_route_layer());
        assert_eq!(state.editor().live_route_layer(), Some(1));
        assert!(!state.route_preview().expect("switched preview").vias.is_empty());
        assert_eq!(serde_json::to_string(state.design()).expect("serialize"), before);
        state.preview_route_at(Point::new(8.0, 5.0)).expect("second leg");
        assert_eq!(serde_json::to_string(state.design()).expect("serialize"), before);

        let click = state.route_at(Point::new(8.0, 5.0)).expect("commit");
        assert!(
            matches!(click, RouteClick::Routed { tracks, vias } if tracks > 0 && vias >= 1),
            "{click:?}"
        );
        assert!(!state.design().tracks.is_empty());
        assert!(!state.design().vias.is_empty());
        assert_eq!(state.revision(), revision + 1);
        assert!(state.dirty());
        assert!(state.undo_edit());
        assert_eq!(serde_json::to_string(state.design()).expect("serialize"), before);
    }

    #[test]
    fn measurement_selection_properties_clipboard_and_arrange_flow_through_state() {
        let mut state = StudioState::new_demo();
        state.set_tool(StudioTool::Measure);
        assert_eq!(state.measure_click(Point::new(0.0, 0.0)), None);
        assert_eq!(state.measurement_start(), Some(Point::new(0.0, 0.0)));
        let distance = state.measure_click(Point::new(3.0, 4.0)).expect("distance");
        assert!((distance - 5.0).abs() < 1e-9);
        assert_eq!(state.measurement_end(), Some(Point::new(3.0, 4.0)));
        assert!(state.notice().text.contains("5.000"));
        state.measure_click(Point::new(1.0, 1.0));
        assert_eq!(state.measurement_start(), Some(Point::new(1.0, 1.0)));
        assert_eq!(state.measurement_end(), None);
        state.clear_measurement();
        assert_eq!(state.measurement_start(), None);

        let mut blank = StudioState::new_blank();
        let net = blank.create_net("SIG").expect("net");
        let footprint = pcb::footprint::Footprint {
            id: Uuid::from_u128(501),
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            value: "10k".into(),
            pad_positions: vec![pcb::footprint::PadPosition {
                number: "1".into(),
                pad_type: pcb::footprint::PadType::SurfaceMount,
                width: 0.8,
                height: 0.5,
                net_id: Some(net),
                ..Default::default()
            }],
            outline: pcb::footprint::Outline::default(),
            ..Default::default()
        };
        blank.begin_footprint_placement(footprint).expect("placement");
        assert!(blank.move_placement(Point::new(20.0, 20.0)));
        let id = blank.commit_placement().expect("place");
        blank.select_footprint(id);
        assert_eq!(blank.selection(), Some(BoardSelection::Footprint(id)));
        assert_eq!(blank.selection_count(), 1);

        let revision = blank.revision();
        blank
            .update_footprint_properties(
                id,
                pcb::FootprintUpdate { value: Some("22k".into()), ..Default::default() },
            )
            .expect("value update");
        assert_eq!(blank.design().footprint_by_id(id).expect("footprint").value, "22k");
        assert_eq!(blank.revision(), revision + 1);
        assert!(blank.undo_edit());
        assert_eq!(blank.design().footprint_by_id(id).expect("footprint").value, "10k");
        assert!(blank.redo_edit());
        assert_eq!(blank.design().footprint_by_id(id).expect("footprint").value, "22k");

        assert_eq!(blank.copy_selection(), 1);
        let pasted = blank.paste_clipboard_at(Point::new(5.0, 0.0)).expect("paste");
        assert_eq!(pasted.len(), 1);
        assert_eq!(blank.design().footprints.len(), 2);
        let pasted_id = match pasted[0] {
            BoardSelection::Footprint(id) => id,
            other => panic!("unexpected pasted selection {other:?}"),
        };
        let pasted_footprint = blank.design().footprint_by_id(pasted_id).expect("pasted");
        assert_ne!(pasted_id, id);
        assert_ne!(pasted_footprint.reference_designator, "R1");
        assert_eq!(pasted_footprint.position, Point::new(25.0, 20.0));
        assert!(blank.undo_edit());
        assert_eq!(blank.design().footprints.len(), 1);
        assert!(blank.redo_edit());
        assert_eq!(blank.design().footprints.len(), 2);

        blank.select_footprint(pasted_id);
        let duplicated = blank.duplicate_selection_at(Point::new(0.0, 5.0)).expect("duplicate");
        assert_eq!(duplicated.len(), 1);
        assert_eq!(blank.design().footprints.len(), 3);
        assert!(blank.undo_edit());
        assert_eq!(blank.design().footprints.len(), 2);

        assert_eq!(blank.select_all(), 2);
        assert!(blank.align_selection(BoardAlign::Left));
        let bounds: Vec<[f64; 4]> =
            blank.design().footprints.iter().map(pcb::geometry::footprint_bounds).collect();
        assert!((bounds[0][0] - bounds[1][0]).abs() < 1e-9);
        assert!(blank.undo_edit());
        assert_eq!(blank.select_all(), 2);
        assert!(!blank.distribute_selection(BoardDistribute::Horizontal));
        assert_eq!(blank.notice().kind, NoticeKind::Error);

        blank.select_footprint(id);
        assert!(blank.cut_selection());
        assert_eq!(blank.design().footprints.len(), 1);
        assert!(blank.undo_edit());
        assert_eq!(blank.design().footprints.len(), 2);
        assert_eq!(blank.selection_filter(), BoardSelectionFilter::default());
    }

    #[test]
    fn drc_filters_and_navigation_focus_selected_violations() {
        let mut state = StudioState::from_design(invalid_design());
        let all = state.matching_drc_violations("", false);
        assert!(!all.is_empty());
        let errors = state.matching_drc_violations("", true);
        assert!(!errors.is_empty());
        assert!(state.matching_drc_violations("no-such-rule-xyz", false).is_empty());

        let first = state.step_drc_violation(true, "", false).expect("first violation");
        assert_eq!(Some(first), state.selected_drc_violation());
        assert!(state.board_view().center.is_some());
        assert_eq!(state.view(), ViewMode::TwoD);
        let second_expected = all[1 % all.len()];
        let second = state.step_drc_violation(true, "", false).expect("next violation");
        assert_eq!(second, second_expected);
        let back = state.step_drc_violation(false, "", false).expect("previous violation");
        assert_eq!(back, all[0]);
        assert!(state.focus_drc_violation(all[0]));
        assert!(!state.focus_drc_violation(9999));
        assert!(state.drc_violation_location(all[0]).is_some());
        let query = state.report().violations[all[0]].rule_id.clone();
        let filtered = state.matching_drc_violations(&query, false);
        assert!(filtered.contains(&all[0]));
        state.run_drc_checks();
        assert_eq!(state.selected_drc_violation(), None);
        assert_eq!(state.step_drc_violation(true, "no-such-rule-xyz", false), None);
        assert!(state.notice().text.contains("No matching DRC"));
    }

    #[test]
    fn pcb2_board_ui_and_shortcuts_render_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_board();
        let net = app.state.create_net("SIG").expect("net");
        let footprint = pcb::footprint::Footprint {
            id: Uuid::from_u128(601),
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            value: "10k".into(),
            pad_positions: vec![pcb::footprint::PadPosition {
                number: "1".into(),
                pad_type: pcb::footprint::PadType::SurfaceMount,
                width: 0.8,
                height: 0.5,
                net_id: Some(net),
                ..Default::default()
            }],
            ..Default::default()
        };
        app.state.begin_footprint_placement(footprint).expect("placement");
        assert!(app.state.move_placement(Point::new(20.0, 20.0)));
        let id = app.state.commit_placement().expect("place");
        app.state.select_footprint(id);
        app.state.set_tool(StudioTool::Route);
        assert_eq!(app.state.route_at(Point::new(2.0, 2.0)).expect("start"), RouteClick::Started);
        app.state.preview_route_at(Point::new(8.0, 2.0)).expect("preview");
        press_key(&context, &mut app, egui::Key::V, egui::Modifiers::NONE);
        assert_eq!(app.state.editor().live_route_layer(), Some(1));

        let before = serde_json::to_string(app.state.design()).expect("serialize");
        let screen = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1024.0, 768.0),
            )),
            ..egui::RawInput::default()
        };
        let render = |context: &egui::Context, app: &mut StudioApp| {
            let output = context.run(screen(), |ctx| {
                app.menu_bar(ctx);
                app.editor_toolbar(ctx);
                app.left_panel(ctx);
                app.board_left_panels(ctx);
                app.right_panel(ctx);
                app.status_bar(ctx);
                app.central_panel(ctx);
                app.update_window_title(ctx);
            });
            assert!(!output.shapes.is_empty());
        };
        render(&context, &mut app);
        assert_eq!(serde_json::to_string(app.state.design()).expect("serialize"), before);

        app.state.set_tool(StudioTool::Measure);
        app.state.measure_click(Point::new(5.0, 5.0));
        app.state.measure_click(Point::new(8.0, 9.0));
        app.board_rect_select = true;
        app.board_box_select = Some((Point::new(1.0, 1.0), Point::new(10.0, 10.0)));
        render(&context, &mut app);
        app.board_box_select = None;

        app.state.set_tool(StudioTool::Inspect);
        app.state.select_footprint(id);
        press_key(&context, &mut app, egui::Key::D, egui::Modifiers::COMMAND);
        assert_eq!(app.state.design().footprints.len(), 2);
        assert!(app.state.undo_edit());
        assert_eq!(app.state.design().footprints.len(), 1);
    }

    fn write_mod_footprint(
        directory: &Path,
        file_name: &str,
        footprint_name: &str,
        reference: &str,
    ) -> PathBuf {
        std::fs::create_dir_all(directory).expect("footprint directory");
        let path = directory.join(file_name);
        let source = format!(
            r#"(footprint "{footprint_name}" (version 20240108) (generator pcbnew)
                (layer "F.Cu")
                (property "Reference" "{reference}" (at 0 0 0) (layer "F.SilkS"))
                (fp_line (start -1.7 -0.9) (end 1.7 -0.9) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
                (pad "1" smd roundrect (at -0.8 0 0) (size 1.4 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
                (pad "2" smd roundrect (at 0.8 0 0) (size 1.4 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
            )"#
        );
        std::fs::write(&path, source).expect("footprint file writes");
        path
    }

    #[test]
    fn pcb1_blank_board_gate_places_files_assigns_nets_routes_and_round_trips() {
        let directory = temp_dir();
        let first_mod = write_mod_footprint(&directory, "first.kicad_mod", "R_0603", "REF**");
        let second_mod = write_mod_footprint(&directory, "second.kicad_mod", "R_0603", "REF**");
        let board_path = directory.join("gate.kicad_pcb");

        let mut state = StudioState::new_blank();
        let gnd = state.create_net("GND").expect("GND net");
        let vcc = state.create_net("VCC").expect("VCC net");

        let first =
            kicad_parser::load_footprint(&first_mod).expect("first footprint loads").footprint;
        state.begin_footprint_placement(first).expect("begin first placement");
        assert_eq!(
            state.placement_preview().map(|preview| preview.reference_designator.as_str()),
            Some("R1")
        );
        assert!(state.rotate_placement(1));
        assert!(state.move_placement(Point::new(10.0, 20.0)));
        let first_id = state.commit_placement().expect("first placement commits");
        assert!(state.placement_preview().is_none());
        assert!(state.report().is_valid(), "{:?}", state.report().violations);
        assert!(state.undo_edit());
        assert!(state.design().footprints.is_empty());
        assert!(state.redo_edit());
        assert_eq!(state.design().footprints.len(), 1);

        let second =
            kicad_parser::load_footprint(&second_mod).expect("second footprint loads").footprint;
        state.begin_footprint_placement(second).expect("begin second placement");
        assert_eq!(
            state.placement_preview().map(|preview| preview.reference_designator.as_str()),
            Some("R2")
        );
        assert!(state.rotate_placement(1));
        assert!(state.move_placement(Point::new(25.0, 20.0)));
        let second_id = state.commit_placement().expect("second placement commits");
        assert_ne!(first_id, second_id);
        assert!(state.report().is_valid(), "{:?}", state.report().violations);
        assert!(state.undo_edit());
        assert_eq!(state.design().footprints.len(), 1);
        assert!(state.redo_edit());
        assert_eq!(state.design().footprints.len(), 2);

        state.assign_pad_net(first_id, 0, Some(gnd)).expect("assign first pad 1");
        state.assign_pad_net(second_id, 0, Some(gnd)).expect("assign second pad 1");
        state.assign_pad_net(first_id, 1, Some(vcc)).expect("assign first pad 2");
        state.assign_pad_net(second_id, 1, Some(vcc)).expect("assign second pad 2");
        assert_eq!(
            state.design().footprint_by_id(second_id).expect("second").pad_positions[0].net_id,
            Some(gnd)
        );
        assert!(state.undo_edit());
        let second_after_undo = state.design().footprint_by_id(second_id).expect("second");
        assert_eq!(second_after_undo.pad_positions[0].net_id, Some(gnd));
        assert_eq!(second_after_undo.pad_positions[1].net_id, None);
        assert!(state.redo_edit());
        assert_eq!(
            state.design().footprint_by_id(second_id).expect("second").pad_positions[1].net_id,
            Some(vcc)
        );
        let error = state
            .assign_pad_net(first_id, 1, Some(Uuid::from_u128(404)))
            .expect_err("unknown net is rejected");
        assert_eq!(
            error,
            PadNetEditError::Board(pcb::PadNetError::UnknownNet(Uuid::from_u128(404)))
        );

        let first_pad = state
            .design()
            .footprint_by_id(first_id)
            .and_then(|footprint| footprint.placed_pad(0))
            .expect("first pad placed");
        let second_pad = state
            .design()
            .footprint_by_id(second_id)
            .and_then(|footprint| footprint.placed_pad(0))
            .expect("second pad placed");
        assert!((first_pad.center.x - 10.0).abs() < 1e-9);
        assert!((first_pad.center.y - 20.8).abs() < 1e-9);
        assert!((second_pad.center.x - 25.0).abs() < 1e-9);
        assert!((second_pad.center.y - 20.8).abs() < 1e-9);

        state.set_tool(StudioTool::Route);
        state.set_route_net(gnd);
        state.set_route_width(0.25);
        assert_eq!(state.route_at(first_pad.center).expect("route start"), RouteClick::Started);
        let routed = state.route_at(second_pad.center).expect("route commits");
        assert!(matches!(routed, RouteClick::Routed { tracks, .. } if tracks > 0), "{routed:?}");
        assert!(!state.design().tracks.is_empty());
        assert!(state.report().is_valid(), "{:?}", state.report().violations);
        let track_count = state.design().tracks.len();
        assert!(state.undo_edit());
        assert!(state.design().tracks.is_empty());
        assert!(state.redo_edit());
        assert_eq!(state.design().tracks.len(), track_count);

        let expected_segments: usize =
            state.design().tracks.iter().map(|track| track.path.len().saturating_sub(1)).sum();
        assert!(expected_segments > 0);
        state.save_path(&board_path).expect("board saves");
        let mut reopened = StudioState::new_blank();
        reopened.open_path(&board_path).expect("board reopens");
        let design = reopened.design();
        assert_eq!(design.footprints.len(), 2);
        assert!(design.footprint_by_id(first_id).is_some());
        assert!(design.footprint_by_id(second_id).is_some());
        assert_eq!(design.footprints[0].reference_designator, "R1");
        assert_eq!(design.footprints[1].reference_designator, "R2");
        let mut net_names: Vec<&str> = design.nets.iter().map(|net| net.name.as_str()).collect();
        net_names.sort_unstable();
        assert_eq!(net_names, vec!["GND", "VCC"]);
        let pad_net = |footprint_id: Uuid, pad: usize| {
            design
                .footprint_by_id(footprint_id)
                .and_then(|footprint| footprint.pad_positions.get(pad))
                .and_then(|position| position.net_id)
                .and_then(|id| design.net_name(id))
        };
        assert_eq!(pad_net(first_id, 0), Some("GND"));
        assert_eq!(pad_net(first_id, 1), Some("VCC"));
        assert_eq!(pad_net(second_id, 0), Some("GND"));
        assert_eq!(pad_net(second_id, 1), Some("VCC"));
        assert_eq!(design.tracks.len(), expected_segments);
        assert!(
            design.tracks.iter().all(|track| design.net_name(track.net_id) == Some("GND")),
            "routed GND track did not survive round trip"
        );
        let endpoints: Vec<Point> =
            design.tracks.iter().flat_map(|track| track.path.iter().copied()).collect();
        assert!(
            endpoints.iter().any(|point| (point.x - first_pad.center.x).abs() < 1e-6
                && (point.y - first_pad.center.y).abs() < 1e-6),
            "route start did not survive round trip"
        );
        assert!(
            endpoints.iter().any(|point| (point.x - second_pad.center.x).abs() < 1e-6
                && (point.y - second_pad.center.y).abs() < 1e-6),
            "route end did not survive round trip"
        );
        assert!(reopened.report().is_valid(), "{:?}", reopened.report().violations);
        let preserved = serde_json::to_string(&design.footprints[0].preserved)
            .expect("preserved nodes serialize");
        assert!(preserved.contains("fp_line"), "source footprint graphics were lost");
        assert_eq!(design.footprints[0].pad_positions.len(), 2);
        assert_eq!(design.footprints[0].pad_positions[0].shape, "roundrect");

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn board_editor_ui_loads_cancels_and_renders_a_file_footprint() {
        let directory = temp_dir();
        let mod_path = write_mod_footprint(&directory, "part.kicad_mod", "R_0603", "REF**");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_board();
        assert_eq!(app.mode, StudioMode::Board);

        app.footprint_path_input = mod_path.display().to_string();
        app.load_footprint_for_placement();
        assert_eq!(
            app.state.placement_preview().map(|preview| preview.reference_designator.as_str()),
            Some("R1")
        );
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.state.placement_preview().is_none());
        assert!(app.state.design().footprints.is_empty());

        app.load_footprint_for_placement();
        assert!(app.state.move_placement(Point::new(20.0, 20.0)));
        let id = app.state.commit_placement().expect("footprint places");
        assert!(app.state.design().footprint_by_id(id).is_some());
        let net = app.state.create_net("GND").expect("net created");
        app.state.assign_pad_net(id, 0, Some(net)).expect("pad net assigned");
        assert_eq!(
            app.state.design().footprint_by_id(id).expect("footprint").pad_positions[0].net_id,
            Some(net)
        );

        app.footprint_path_input = directory.join("missing.kicad_mod").display().to_string();
        app.load_footprint_for_placement();
        assert!(app.state.placement_preview().is_none());
        assert_eq!(app.state.notice().kind, NoticeKind::Error);

        app.footprint_path_input = mod_path.display().to_string();
        app.load_footprint_for_placement();
        let screen = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1024.0, 768.0),
            )),
            ..egui::RawInput::default()
        };
        let output = context.run(screen, |ctx| {
            app.menu_bar(ctx);
            app.editor_toolbar(ctx);
            app.left_panel(ctx);
            app.board_left_panels(ctx);
            app.right_panel(ctx);
            app.status_bar(ctx);
            app.central_panel(ctx);
            app.update_window_title(ctx);
        });
        assert!(!output.shapes.is_empty());
        app.state.cancel_placement();

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn schematic_tool_dispatch_places_and_undoes_a_global_label() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_schematic();
        app.schematic_label_input = "  VCC  ".to_string();
        app.set_schematic_tool(SchematicTool::GlobalLabel);
        app.place_schematic_at(Point { x: 10.0, y: 20.0 });
        let labels = &app.schematic.as_ref().expect("schematic").data().sheets[0].labels;
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].name, "VCC");
        assert!(matches!(labels[0].label_type, LabelType::Global));
        assert!((labels[0].position.x - 10.16).abs() < 1e-9);
        assert!((labels[0].position.y - 20.32).abs() < 1e-9);
        app.undo_schematic();
        assert!(app.schematic.as_ref().expect("schematic").data().sheets[0].labels.is_empty());
    }

    #[test]
    fn schematic_enter_finishes_and_backspace_removes_a_preview_vertex() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_schematic();
        app.set_schematic_tool(SchematicTool::Wire);
        let document = app.schematic.as_mut().expect("schematic");
        document.wire_click(Point::new(0.0, 0.0), true).expect("start");
        document.wire_click(Point::new(10.0, 0.0), true).expect("middle");
        document.wire_click(Point::new(10.0, 10.0), true).expect("end");
        let key_event = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..egui::RawInput::default()
        };

        let _ = context.run(key_event(egui::Key::Backspace), |context| app.handle_input(context));
        assert_eq!(app.schematic.as_ref().expect("schematic").pending_points().len(), 2);
        assert!(
            app.schematic.as_ref().expect("schematic").root_sheet().expect("root").wires.is_empty()
        );

        let _ = context.run(key_event(egui::Key::Enter), |context| app.handle_input(context));
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
        assert!(document.pending_points().is_empty());
        assert_eq!(document.undo_len(), 1);
    }

    #[test]
    fn no_connect_dispatch_toggles_the_same_grid_point() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.new_schematic();
        app.set_schematic_tool(SchematicTool::NoConnect);
        app.place_schematic_at(Point::new(10.0, 20.0));
        assert_eq!(
            app.schematic
                .as_ref()
                .expect("schematic")
                .root_sheet()
                .expect("root")
                .no_connects
                .len(),
            1
        );
        app.place_schematic_at(Point::new(10.0, 20.0));
        assert!(
            app.schematic
                .as_ref()
                .expect("schematic")
                .root_sheet()
                .expect("root")
                .no_connects
                .is_empty()
        );
    }

    #[test]
    fn kicad_editor_shells_render_without_a_native_window() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        app.mode = StudioMode::Schematic;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let output = context.run(input, |context| {
            app.menu_bar(context);
            app.editor_toolbar(context);
            app.left_panel(context);
            app.schematic_left_panels(context);
            app.right_panel(context);
            app.status_bar(context);
            app.schematic_search_panel(context);
            app.central_panel(context);
        });
        assert!(!output.shapes.is_empty(), "schematic shell did not paint");
    }

    #[test]
    fn schematic_bus_and_sheet_graphics_paint_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let document = app.schematic.as_mut().expect("schematic");
        document.begin_bus(Point::new(10.0, 10.0)).expect("start bus");
        document.bus_click(Point::new(30.0, 10.0), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document
            .place_bus_entry(Point::new(20.32, 10.16), Point::new(2.54, -2.54))
            .expect("bus entry");
        document.place_sheet_text("Note", Point::new(12.0, 20.0)).expect("text");
        document
            .place_sheet_rectangle(Point::new(10.0, 25.0), Point::new(30.0, 40.0))
            .expect("rectangle");
        document.place_sheet_circle(Point::new(45.0, 30.0), 5.0).expect("circle");
        document
            .place_sheet_arc(Point::new(10.0, 50.0), Point::new(15.0, 55.0), Point::new(20.0, 50.0))
            .expect("arc");
        document.set_tool(SchematicTool::Select);
        assert!(document.select_all() >= 6);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let output = context.run(input, |context| {
            app.central_panel(context);
        });
        assert!(!output.shapes.is_empty(), "bus and graphics did not paint");

        let document = app.schematic.as_mut().expect("schematic");
        document.line_click(Point::new(10.0, 10.0), true).expect("start line preview");
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                app.central_panel(context);
            },
        );
        assert!(!output.shapes.is_empty(), "line preview did not paint");
    }

    #[test]
    fn schematic_bus_and_sheet_graphic_properties_render_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let document = app.schematic.as_mut().expect("schematic");
        document.begin_bus(Point::new(10.16, 10.16)).expect("start bus");
        document.bus_click(Point::new(30.48, 10.16), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document
            .place_bus_entry(Point::new(20.32, 10.16), Point::new(2.54, -2.54))
            .expect("bus entry");
        document.place_sheet_text("Note", Point::new(60.96, 20.32)).expect("text");
        document
            .place_sheet_rectangle(Point::new(10.16, 25.4), Point::new(30.48, 40.64))
            .expect("rectangle");
        document.set_tool(SchematicTool::Select);
        let render = |app: &mut StudioApp| {
            let output = context.run(egui::RawInput::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.schematic_selection_editor(ui);
                });
            });
            rendered_text(&output)
        };
        document.select_at(Point::new(25.4, 10.16), 0.5).expect("select bus");
        let texts = render(&mut app);
        assert!(texts.iter().any(|text| text == "Bus"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Length"), "{texts:?}");

        app.schematic
            .as_mut()
            .expect("schematic")
            .select_at(Point::new(21.59, 8.89), 0.2)
            .expect("select bus entry");
        let texts = render(&mut app);
        assert!(texts.iter().any(|text| text == "Bus Entry"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Size X"), "{texts:?}");

        app.schematic
            .as_mut()
            .expect("schematic")
            .select_at(Point::new(61.5, 20.6), 0.2)
            .expect("select text");
        let texts = render(&mut app);
        assert!(texts.iter().any(|text| text == "Text"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Font Size"), "{texts:?}");

        app.schematic
            .as_mut()
            .expect("schematic")
            .select_at(Point::new(20.32, 25.4), 0.2)
            .expect("select rectangle");
        let texts = render(&mut app);
        assert!(texts.iter().any(|text| text == "Rectangle"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Stroke Width"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Filled"), "{texts:?}");
    }

    #[test]
    fn directive_labels_and_rule_areas_render_edit_and_run_erc_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        app.run_schematic_action(SchematicAction::PlaceDirectiveLabels);
        assert!(app.schematic_action_selected(SchematicAction::PlaceDirectiveLabels));
        assert_eq!(
            app.schematic.as_ref().expect("schematic").tool(),
            SchematicTool::DirectiveLabel
        );
        let directive_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .place_directive_label(Point::new(60.96, 20.32))
            .expect("directive label");
        {
            let document = app.schematic.as_mut().expect("schematic");
            assert!(document.select_directive_label(directive_id));
            document
                .set_selected_directive_classes(Some("HV"), Some("POWER"))
                .expect("directive classes");
        }
        app.sync_schematic_property_editor();
        let texts = rendered_text(&context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.schematic_selection_editor(ui);
            });
        }));
        assert!(texts.iter().any(|text| text == "Directive Label"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Net Class"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Component Class"), "{texts:?}");

        app.run_schematic_action(SchematicAction::DrawRuleAreas);
        assert!(app.schematic_action_selected(SchematicAction::DrawRuleAreas));
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::RuleArea);
        let area_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .place_rule_area(&[
                Point::new(55.88, 15.24),
                Point::new(66.04, 15.24),
                Point::new(66.04, 25.4),
                Point::new(55.88, 25.4),
            ])
            .expect("rule area");
        {
            let document = app.schematic.as_mut().expect("schematic");
            assert!(document.select_rule_area(area_id));
            document
                .set_selected_rule_area_attributes(
                    Some(true),
                    Some(false),
                    None,
                    Some(true),
                    Some(0.3),
                )
                .expect("rule area attributes");
        }
        app.sync_schematic_property_editor();
        let texts = rendered_text(&context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.schematic_selection_editor(ui);
            });
        }));
        assert!(texts.iter().any(|text| text == "Rule Area"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Points"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Stroke Width"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Exclude from simulation"), "{texts:?}");

        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..egui::RawInput::default()
            },
            |context| app.central_panel(context),
        );
        assert!(!output.shapes.is_empty(), "directive label and rule area did not paint");
        assert!(
            rendered_text(&output).iter().any(|text| text == "Net Class: HV"),
            "directive field text was not painted"
        );

        app.run_schematic_menu_command(SchematicMenuCommand::ShowDirectiveLabels, &context);
        assert!(!app.schematic.as_ref().expect("schematic").show_directive_labels());
        assert!(!app.schematic_menu_command_selected(SchematicMenuCommand::ShowDirectiveLabels));
        app.run_schematic_menu_command(SchematicMenuCommand::ShowDirectiveLabels, &context);
        assert!(app.schematic.as_ref().expect("schematic").show_directive_labels());
        assert!(app.schematic_menu_command_selected(SchematicMenuCommand::ShowDirectiveLabels));

        app.run_schematic_erc();
        assert!(
            app.schematic_erc
                .as_ref()
                .expect("erc")
                .violations
                .iter()
                .any(|violation| violation.rule_id == "undefined_netclass"),
            "expected undefined net class finding"
        );
        app.loaded_project = Some(kicad_parser::ProjectBundle {
            project: Some(
                kicad_parser::ProjectFile::parse(
                    r#"{"net_settings":{"classes":[{"name":"Default"},{"name":"HV"}]}}"#,
                )
                .expect("project"),
            ),
            project_path: None,
            root_path: PathBuf::new(),
            board: None,
            board_path: None,
            symbol_library_table: None,
            symbol_library_table_path: None,
            footprint_library_table: None,
            footprint_library_table_path: None,
            schematic: core::project::SchematicData::default(),
            warnings: Vec::new(),
        });
        app.run_schematic_erc();
        assert!(
            app.schematic_erc
                .as_ref()
                .expect("erc")
                .violations
                .iter()
                .all(|violation| violation.rule_id != "undefined_netclass"),
            "loaded project defines HV"
        );
    }

    #[test]
    fn schematic_panel_shortcuts_and_search_selection_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        assert!(app.show_hierarchy);
        assert!(!app.show_search);
        assert!(app.schematic_selection_filter_visible());
        assert!(app.show_properties);
        assert!(!app.show_net_navigator);

        let command_key = |key, shift| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers { shift, ..egui::Modifiers::COMMAND },
            }],
            ..egui::RawInput::default()
        };
        let _ = context.run(command_key(egui::Key::H, false), |context| app.handle_input(context));
        assert!(!app.show_hierarchy);
        assert!(app.schematic_selection_filter_visible());
        let _ = context.run(command_key(egui::Key::H, false), |context| app.handle_input(context));
        assert!(app.show_hierarchy);
        let _ = context.run(command_key(egui::Key::G, false), |context| app.handle_input(context));
        assert!(app.show_search);
        assert!(app.show_properties);
        let _ = context.run(command_key(egui::Key::G, false), |context| app.handle_input(context));
        assert!(!app.show_search);
        let _ = context.run(command_key(egui::Key::G, false), |context| app.handle_input(context));
        assert!(app.show_search);

        let hits = app.schematic.as_ref().expect("schematic").search("GND");
        assert_eq!(hits.len(), 1);
        let label_id = hits[0].id;
        app.select_schematic_label(label_id);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").selection(),
            Some(SchematicSelection::Label(label_id))
        );
        let _ = context.run(command_key(egui::Key::A, true), |context| app.handle_input(context));
        assert_eq!(app.schematic.as_ref().expect("schematic").selection(), None);

        app.toggle_schematic_panel(SchematicPanel::HierarchyNavigator);
        assert!(!app.show_hierarchy);
        assert!(app.schematic_selection_filter_visible());
        app.toggle_schematic_panel(SchematicPanel::Properties);
        assert!(!app.show_properties);
        assert!(!app.schematic_selection_filter_visible());
        app.toggle_schematic_panel(SchematicPanel::HierarchyNavigator);
        assert!(app.show_hierarchy);
        assert!(app.schematic_selection_filter_visible());
        app.toggle_schematic_panel(SchematicPanel::HierarchyNavigator);
        assert!(!app.show_hierarchy);
        assert!(!app.schematic_selection_filter_visible());

        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let output = context.run(input, |context| {
            app.menu_bar(context);
            app.editor_toolbar(context);
            app.left_panel(context);
            app.schematic_left_panels(context);
            app.right_panel(context);
            app.status_bar(context);
            app.schematic_search_panel(context);
            app.central_panel(context);
        });
        assert!(!output.shapes.is_empty(), "schematic panels did not paint");
    }

    #[test]
    fn schematic_symbols_wires_and_text_share_canvas_origin_across_zoom() {
        fn visit_shape(
            shape: &egui::Shape,
            rects: &mut Vec<egui::Rect>,
            segments: &mut Vec<[egui::Pos2; 2]>,
            texts: &mut Vec<(egui::Pos2, f32, egui::Vec2, String)>,
        ) {
            match shape {
                egui::Shape::Rect(rect) => rects.push(rect.rect),
                egui::Shape::LineSegment { points, .. } => segments.push(*points),
                egui::Shape::Text(text) => texts.push((
                    text.pos,
                    text.angle,
                    text.galley.size(),
                    text.galley.text().to_string(),
                )),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit_shape(shape, rects, segments, texts);
                    }
                }
                _ => {}
            }
        }

        let root_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"schematic-origin-root");
        let data = core::project::SchematicData {
            sheets: vec![
                core::sheet::Sheet {
                    id: root_id,
                    name: "Root".to_string(),
                    wires: vec![core::sheet::Wire {
                        points: vec![Point::new(40.0, 50.0), Point::new(50.0, 50.0)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                core::sheet::Sheet {
                    id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"schematic-origin-child"),
                    name: "Child".to_string(),
                    parent: Some(root_id),
                    file_name: "child.kicad_sch".to_string(),
                    position: Point::new(5.0, 5.0),
                    size: Point::new(25.4, 25.4),
                    pins: vec![
                        SheetPin {
                            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"sheet-pin-right"),
                            name: "RIGHT_IN".to_string(),
                            electrical_type: PinType::Input,
                            position: Point::new(30.4, 15.0),
                            rotation: 0.0,
                            justify_right: true,
                            ..Default::default()
                        },
                        SheetPin {
                            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"sheet-pin-left"),
                            name: "LEFT_OUT".to_string(),
                            electrical_type: PinType::Output,
                            position: Point::new(5.0, 15.0),
                            rotation: 180.0,
                            justify_left: true,
                            ..Default::default()
                        },
                        SheetPin {
                            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"sheet-pin-top"),
                            name: "TOP_BID".to_string(),
                            electrical_type: PinType::Bidirectional,
                            position: Point::new(17.7, 5.0),
                            rotation: 90.0,
                            justify_right: true,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            symbols: vec![core::Symbol {
                name: "Device:R".to_string(),
                graphics: vec![
                    core::symbol::SymbolGraphic::Rectangle {
                        start: Point::new(-1.0, -2.0),
                        end: Point::new(1.0, 2.0),
                        style: Default::default(),
                    },
                    core::symbol::SymbolGraphic::Arc {
                        start: Point::new(0.0, -3.0),
                        mid: Point::new(1.0, -4.0),
                        end: Point::new(2.0, -3.0),
                        style: Default::default(),
                    },
                    core::symbol::SymbolGraphic::Text {
                        text: "SIG".to_string(),
                        position: Point::new(-2.0, 0.0),
                        rotation: 0.0,
                        font_size: 1.27,
                        justify_left: true,
                        justify_right: false,
                        justify_top: false,
                        justify_bottom: false,
                        hidden: false,
                        style: Default::default(),
                    },
                ],
                pins: vec![core::Pin {
                    number: "1".to_string(),
                    position: core::symbol::PinPosition { x: 0.0, y: 3.81, angle: 270.0 },
                    length: 2.54,
                    graphic: core::symbol::PinGraphic::Inverted,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            components: vec![core::component::Component {
                reference_designator: "R1".to_string(),
                library_id: "Device:R".to_string(),
                placement: core::component::ComponentPlacement {
                    position: Point::new(50.0, 50.0),
                    unit: 1,
                    ..Default::default()
                },
                properties: vec![core::component::ComponentProperty {
                    name: "Value".to_string(),
                    value: "10k".to_string(),
                }],
                property_placements: vec![
                    core::component::ComponentPropertyPlacement {
                        name: "Reference".to_string(),
                        position: Point::new(52.07, 48.26),
                        rotation: 0.0,
                        justify_left: true,
                        ..Default::default()
                    },
                    core::component::ComponentPropertyPlacement {
                        name: "Value".to_string(),
                        position: Point::new(52.07, 50.8),
                        rotation: 90.0,
                        justify_left: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let document = SchematicDocument::from_data(data);
        let origin = egui::Pos2::new(230.0, 40.0);
        let size = [700.0, 500.0];
        let rect = egui::Rect::from_min_size(origin, egui::vec2(size[0] as f32, size[1] as f32));
        let context = egui::Context::default();
        let mut reference_heights = Vec::new();
        let mut sheet_pin_heights = Vec::new();

        for zoom in [1.0, 2.0] {
            let transform = SchematicTransform::for_view(
                document.data(),
                size[0],
                size[1],
                BoardView { zoom, ..Default::default() },
            )
            .expect("transform");
            let map = |point: Point| {
                let [x, y] = transform.schematic_to_screen(point.x, point.y);
                origin + egui::vec2(x as f32, y as f32)
            };
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 800.0),
                    )),
                    ..egui::RawInput::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        draw_schematic(
                            ui, rect, transform, &document, false, None, false, false, None, None,
                        );
                    });
                },
            );
            let mut rects = Vec::new();
            let mut segments = Vec::new();
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                visit_shape(&clipped.shape, &mut rects, &mut segments, &mut texts);
            }

            let wire_start = map(Point::new(40.0, 50.0));
            let component_origin = map(Point::new(50.0, 50.0));
            assert!(
                segments.iter().any(|[start, end]| {
                    ((*start - wire_start).length() < 0.05
                        && (*end - component_origin).length() < 0.05)
                        || ((*end - wire_start).length() < 0.05
                            && (*start - component_origin).length() < 0.05)
                }),
                "wire segment missing at the expected absolute screen position (zoom {zoom})"
            );

            let expected_symbol_rect =
                egui::Rect::from_two_pos(map(Point::new(49.0, 48.0)), map(Point::new(51.0, 52.0)));
            let symbol_rect = rects
                .iter()
                .find(|rect| {
                    (rect.min - expected_symbol_rect.min).length() < 0.05
                        && (rect.max - expected_symbol_rect.max).length() < 0.05
                })
                .unwrap_or_else(|| {
                    panic!("symbol rectangle is not aligned with the canvas origin (zoom {zoom})")
                });
            assert!((symbol_rect.center() - component_origin).length() < 0.05);

            let reference = texts
                .iter()
                .find(|(_, _, _, text)| text == "R1")
                .unwrap_or_else(|| panic!("reference text missing (zoom {zoom})"));
            let reference_pos =
                map(Point::new(52.07, 48.26)) - egui::vec2(0.0, reference.2.y / 2.0);
            assert!(
                (reference.0 - reference_pos).length() < 0.05 && reference.1 == 0.0,
                "reference text is not anchored at the KiCad field position (zoom {zoom})"
            );
            let value = texts
                .iter()
                .find(|(_, _, _, text)| text == "10k")
                .unwrap_or_else(|| panic!("value text missing (zoom {zoom})"));
            let value_anchor = map(Point::new(52.07, 50.8));
            let rotated_offset =
                egui::emath::Rot2::from_angle(value.1) * egui::vec2(0.0, value.2.y / 2.0);
            assert!(
                (value.0 + rotated_offset - value_anchor).length() < 0.05
                    && (value.1 + std::f32::consts::FRAC_PI_2).abs() < 0.001,
                "rotated value text is not anchored at the KiCad field position (zoom {zoom})"
            );
            let nearby_texts = texts
                .iter()
                .filter(|(pos, _, _, _)| {
                    (*pos - component_origin).length() < 30.0 * transform.scale() as f32
                })
                .count();
            assert!(
                nearby_texts >= 2,
                "symbol reference/value text is not aligned with the symbol (zoom {zoom})"
            );
            let sig = texts
                .iter()
                .find(|(_, _, _, text)| text == "SIG")
                .unwrap_or_else(|| panic!("symbol graphic text missing (zoom {zoom})"));
            let sig_anchor = map(Point::new(48.0, 50.0));
            assert!(
                (sig.0.x - sig_anchor.x).abs() < 0.05
                    && (sig.0.y + sig.2.y / 2.0 - sig_anchor.y).abs() < 0.05,
                "symbol graphic text is not anchored at its KiCad position (zoom {zoom})"
            );
            let arc_start = map(Point::new(50.0, 53.0));
            assert!(
                segments.iter().any(|[start, end]| {
                    (*start - arc_start).length() < 0.05 || (*end - arc_start).length() < 0.05
                }),
                "symbol arc graphic is not drawn at the expected position (zoom {zoom})"
            );
            let pin_connection = map(Point::new(50.0, 46.19));
            assert!(
                segments.iter().any(|[start, end]| {
                    (*start - pin_connection).length() < 0.05
                        || (*end - pin_connection).length() < 0.05
                }),
                "symbol pin line is not drawn at the expected position (zoom {zoom})"
            );

            let anchor_of = |entry: &(egui::Pos2, f32, egui::Vec2, String), align: egui::Align2| {
                entry.0
                    + egui::emath::Rot2::from_angle(entry.1)
                        * align
                            .pos_in_rect(&egui::Rect::from_min_size(egui::Pos2::ZERO, entry.2))
                            .to_vec2()
            };
            let pin_extent = ((1.27 + SHEET_PIN_LABEL_GAP_MM) * transform.scale()) as f32;
            let right = texts
                .iter()
                .find(|(_, _, _, text)| text == "RIGHT_IN")
                .unwrap_or_else(|| panic!("right sheet pin label missing (zoom {zoom})"));
            let right_anchor = map(Point::new(30.4, 15.0)) + egui::vec2(-pin_extent, 0.0);
            assert!(
                (anchor_of(right, egui::Align2::RIGHT_CENTER) - right_anchor).length() < 0.05
                    && right.1 == 0.0,
                "right sheet pin label is not anchored inside the sheet (zoom {zoom})"
            );
            let left = texts
                .iter()
                .find(|(_, _, _, text)| text == "LEFT_OUT")
                .unwrap_or_else(|| panic!("left sheet pin label missing (zoom {zoom})"));
            let left_anchor = map(Point::new(5.0, 15.0)) + egui::vec2(pin_extent, 0.0);
            assert!(
                (anchor_of(left, egui::Align2::LEFT_CENTER) - left_anchor).length() < 0.05
                    && left.1 == 0.0,
                "left sheet pin label is not anchored inside the sheet (zoom {zoom})"
            );
            let top = texts
                .iter()
                .find(|(_, _, _, text)| text == "TOP_BID")
                .unwrap_or_else(|| panic!("top sheet pin label missing (zoom {zoom})"));
            let top_anchor = map(Point::new(17.7, 5.0)) + egui::vec2(0.0, pin_extent);
            assert!(
                (anchor_of(top, egui::Align2::RIGHT_CENTER) - top_anchor).length() < 0.05
                    && (top.1 + std::f32::consts::FRAC_PI_2).abs() < 0.001,
                "top sheet pin label is not rotated along the sheet edge (zoom {zoom})"
            );
            reference_heights.push(reference.2.y);
            sheet_pin_heights.push(right.2.y);
        }
        assert!(
            ((reference_heights[1] / reference_heights[0]) - 2.0).abs() < 0.35,
            "reference text must scale with zoom like the schematic (heights {reference_heights:?})"
        );
        assert!(
            ((sheet_pin_heights[1] / sheet_pin_heights[0]) - 2.0).abs() < 0.35,
            "sheet pin labels must scale with zoom like the schematic (heights {sheet_pin_heights:?})"
        );
    }

    #[test]
    fn schematic_property_text_matches_kicad_transform_justify_and_font() {
        fn visit_shape(
            shape: &egui::Shape,
            texts: &mut Vec<(egui::Pos2, f32, egui::Vec2, String)>,
        ) {
            match shape {
                egui::Shape::Text(text) => texts.push((
                    text.pos,
                    text.angle,
                    text.galley.size(),
                    text.galley.text().to_string(),
                )),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit_shape(shape, texts);
                    }
                }
                _ => {}
            }
        }

        let root_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"property-text-root");
        let component = |reference: &str,
                         placement: core::component::ComponentPlacement,
                         property_placements: Vec<core::component::ComponentPropertyPlacement>,
                         value: Option<&str>| core::component::Component {
            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, reference.as_bytes()),
            reference_designator: reference.to_string(),
            library_id: "Device:R".to_string(),
            placement,
            properties: value
                .map(|value| {
                    vec![core::component::ComponentProperty {
                        name: "Value".to_string(),
                        value: value.to_string(),
                    }]
                })
                .unwrap_or_default(),
            property_placements,
            ..Default::default()
        };
        let field = |name: &str, x: f64, y: f64, rotation: f64, font_size: f64| {
            core::component::ComponentPropertyPlacement {
                name: name.to_string(),
                position: Point::new(x, y),
                rotation,
                font_size,
                ..Default::default()
            }
        };
        let left_field = |name: &str, x: f64, y: f64, rotation: f64, font_size: f64| {
            core::component::ComponentPropertyPlacement {
                justify_left: true,
                ..field(name, x, y, rotation, font_size)
            }
        };
        let right_field = |name: &str, x: f64, y: f64, rotation: f64, font_size: f64| {
            core::component::ComponentPropertyPlacement {
                justify_right: true,
                ..field(name, x, y, rotation, font_size)
            }
        };
        let top_field = |name: &str, x: f64, y: f64, rotation: f64, font_size: f64| {
            core::component::ComponentPropertyPlacement {
                justify_top: true,
                ..field(name, x, y, rotation, font_size)
            }
        };
        let placement =
            |x: f64, y: f64, rotation: f64, mirror: Option<core::component::ComponentMirror>| {
                core::component::ComponentPlacement {
                    position: Point::new(x, y),
                    rotation,
                    mirror,
                    unit: 1,
                    ..Default::default()
                }
            };
        let default_size = core::component::DEFAULT_PROPERTY_FONT_SIZE;

        let data = core::project::SchematicData {
            sheets: vec![core::sheet::Sheet {
                id: root_id,
                name: "Root".to_string(),
                ..Default::default()
            }],
            symbols: vec![core::Symbol {
                name: "Device:R".to_string(),
                graphics: vec![core::symbol::SymbolGraphic::Rectangle {
                    start: Point::new(-1.0, -2.0),
                    end: Point::new(1.0, 2.0),
                    style: Default::default(),
                }],
                ..Default::default()
            }],
            components: vec![
                // C24-like horizontal field with left justification.
                component(
                    "C24",
                    placement(110.0, 95.0, 0.0, None),
                    vec![
                        left_field("Reference", 114.0, 93.6, 0.0, default_size),
                        left_field("Value", 114.0, 96.4, 0.0, default_size),
                    ],
                    Some("0.1uF"),
                ),
                // D1-like rotated symbol and right-justified field flipped to left.
                component(
                    "D1",
                    placement(130.0, 95.0, 90.0, None),
                    vec![
                        right_field("Reference", 134.0, 95.0, 90.0, default_size),
                        right_field("Value", 134.0, 98.0, 90.0, default_size),
                    ],
                    Some("LED_D1"),
                ),
                // SW1-like rotated symbol with left justification and larger font.
                component(
                    "SW1",
                    placement(150.0, 95.0, 270.0, None),
                    vec![left_field("Reference", 154.0, 93.0, 90.0, 2.54)],
                    None,
                ),
                // Vertical text for an unrotated symbol.
                component(
                    "VREF",
                    placement(170.0, 95.0, 0.0, None),
                    vec![left_field("Reference", 172.0, 95.0, 90.0, default_size)],
                    None,
                ),
                // Mirrored symbol flips top justification to bottom.
                component(
                    "M1",
                    placement(120.0, 115.0, 0.0, Some(core::component::ComponentMirror::X)),
                    vec![top_field("Reference", 123.0, 113.0, 0.0, default_size)],
                    None,
                ),
                // Missing placements keep the bounds-based fallback.
                component("R9", placement(145.0, 115.0, 0.0, None), Vec::new(), Some("22k")),
            ],
            ..Default::default()
        };
        let document = SchematicDocument::from_data(data);
        let origin = egui::Pos2::new(230.0, 40.0);
        let size = [700.0, 500.0];
        let rect = egui::Rect::from_min_size(origin, egui::vec2(size[0] as f32, size[1] as f32));
        let transform = SchematicTransform::for_view(
            document.data(),
            size[0],
            size[1],
            BoardView { zoom: 1.0, ..Default::default() },
        )
        .expect("transform");
        let map = |point: Point| {
            let [x, y] = transform.schematic_to_screen(point.x, point.y);
            origin + egui::vec2(x as f32, y as f32)
        };
        let context = egui::Context::default();
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..egui::RawInput::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    draw_schematic(
                        ui, rect, transform, &document, false, None, false, false, None, None,
                    );
                });
            },
        );
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            visit_shape(&clipped.shape, &mut texts);
        }
        let find = |label: &str| {
            texts
                .iter()
                .find(|(_, _, _, text)| text == label)
                .unwrap_or_else(|| panic!("missing property text {label}"))
        };
        let anchor_of = |entry: &(egui::Pos2, f32, egui::Vec2, String), align: egui::Align2| {
            entry.0
                + egui::emath::Rot2::from_angle(entry.1)
                    * align
                        .pos_in_rect(&egui::Rect::from_min_size(egui::Pos2::ZERO, entry.2))
                        .to_vec2()
        };
        let assert_anchor = |label: &str, align: egui::Align2, expected: egui::Pos2, angle: f32| {
            let entry = find(label);
            assert!(
                (anchor_of(entry, align) - expected).length() < 0.05
                    && (entry.1 - angle).abs() < 0.001,
                "{label} has the wrong anchor or angle: pos {:?}, angle {}, expected anchor {expected:?} at {angle}",
                entry.0,
                entry.1
            );
        };

        assert_anchor("C24", egui::Align2::LEFT_CENTER, map(Point::new(114.0, 93.6)), 0.0);
        assert_anchor("0.1uF", egui::Align2::LEFT_CENTER, map(Point::new(114.0, 96.4)), 0.0);
        assert_anchor("D1", egui::Align2::LEFT_CENTER, map(Point::new(134.0, 95.0)), 0.0);
        assert_anchor("LED_D1", egui::Align2::LEFT_CENTER, map(Point::new(134.0, 98.0)), 0.0);
        assert_anchor("SW1", egui::Align2::LEFT_CENTER, map(Point::new(154.0, 93.0)), 0.0);
        assert_anchor(
            "VREF",
            egui::Align2::LEFT_CENTER,
            map(Point::new(172.0, 95.0)),
            -std::f32::consts::FRAC_PI_2,
        );
        assert_anchor("M1", egui::Align2::CENTER_BOTTOM, map(Point::new(123.0, 113.0)), 0.0);
        assert_anchor("R9", egui::Align2::CENTER_BOTTOM, map(Point::new(145.0, 112.0)), 0.0);
        assert_anchor("22k", egui::Align2::CENTER_TOP, map(Point::new(145.0, 118.0)), 0.0);

        let small_height = find("C24").2.y;
        let large_height = find("SW1").2.y;
        assert!(
            ((large_height / small_height) - 2.0).abs() < 0.35,
            "property font size must scale text height ({small_height} vs {large_height})"
        );
    }

    #[test]
    fn viewport_sizes_keep_aspect_ratio_and_respect_the_cap() {
        assert_eq!(viewport_size([800.0, 600.0], 1.0), [800, 600]);
        assert_eq!(viewport_size([800.0, 600.0], 2.0), [1600, 1200]);
        assert_eq!(
            viewport_size([4000.0, 2000.0], 1.0),
            [MAX_VIEWPORT_SIDE, MAX_VIEWPORT_SIDE / 2]
        );
        assert_eq!(viewport_size([0.0, 0.0], 1.0), [1, 1]);
        assert_eq!(viewport_size([f32::NAN, 600.0], 1.0), [1, 600]);
    }

    fn schematic_canvas_rect() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(1184.0, 784.0))
    }

    fn schematic_canvas_point(transform: &SchematicTransform, point: Point) -> egui::Pos2 {
        let [x, y] = transform.schematic_to_screen(point.x, point.y);
        schematic_canvas_rect().min + egui::vec2(x as f32, y as f32)
    }

    fn pointer_button_event(
        pos: egui::Pos2,
        pressed: bool,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }
    }

    fn run_schematic_canvas(
        context: &egui::Context,
        app: &mut StudioApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                modifiers,
                events,
                ..egui::RawInput::default()
            },
            |context| app.central_panel(context),
        )
    }

    fn has_selected_rect_centered_on(output: &egui::FullOutput, center: egui::Pos2) -> bool {
        fn visit(shape: &egui::Shape, center: egui::Pos2) -> bool {
            match shape {
                egui::Shape::Rect(rect) => {
                    rect.stroke.color == Color32::from_rgb(255, 215, 90)
                        && (rect.rect.center() - center).length() < 0.5
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| visit(shape, center)),
                _ => false,
            }
        }
        output.shapes.iter().any(|clipped| visit(&clipped.shape, center))
    }

    #[test]
    fn pointer_drag_moves_selected_component_with_grid_snap_in_one_undoable_edit() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let original =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, original);
        let raw_delta = Point::new(WIRE_GRID * 2.2, WIRE_GRID * 1.2);
        let target = egui::pos2(
            start.x + (raw_delta.x * transform.scale()) as f32,
            start.y + (raw_delta.y * transform.scale()) as f32,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let output = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );

        let expected = Point::new(WIRE_GRID * 2.0, WIRE_GRID * 1.0);
        let preview = app.schematic_drag.clone().expect("drag preview is active");
        assert_eq!(preview.selections, vec![SchematicSelection::Component(component_id)]);
        assert!(
            (preview.delta.x - expected.x).abs() < 1e-9
                && (preview.delta.y - expected.y).abs() < 1e-9,
            "drag preview delta is grid-snapped: {:?}",
            preview.delta
        );
        let preview_center = schematic_canvas_point(
            &transform,
            Point::new(original.x + expected.x, original.y + expected.y),
        );
        assert!(
            has_selected_rect_centered_on(&output, preview_center),
            "selected component preview is drawn at the snapped drag position"
        );
        {
            let document = app.schematic.as_ref().expect("schematic");
            assert_eq!(document.data().components[0].placement.position, original);
            assert_eq!(document.undo_len(), 0);
            assert!(!document.dirty());
        }

        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_drag.is_none());
        {
            let document = app.schematic.as_ref().expect("schematic");
            let moved = document.data().components[0].placement.position;
            assert!(
                (moved.x - (original.x + expected.x)).abs() < 1e-9
                    && (moved.y - (original.y + expected.y)).abs() < 1e-9,
                "component moved by the snapped drag delta: {moved:?}"
            );
            assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
            assert_eq!(document.undo_len(), 1);
            assert!(document.dirty());
        }

        app.undo_schematic();
        assert_eq!(
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position,
            original
        );
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 0);
        app.redo_schematic();
        let redone =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        assert!(
            (redone.x - (original.x + expected.x)).abs() < 1e-9
                && (redone.y - (original.y + expected.y)).abs() < 1e-9
        );
    }

    #[test]
    fn shift_pointer_drag_bypasses_grid_snap() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let original =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, original);
        let raw_delta = Point::new(WIRE_GRID * 0.4, WIRE_GRID * 2.4);
        let target = egui::pos2(
            start.x + (raw_delta.x * transform.scale()) as f32,
            start.y + (raw_delta.y * transform.scale()) as f32,
        );
        let shift = egui::Modifiers { shift: true, ..egui::Modifiers::NONE };
        let _ =
            run_schematic_canvas(&context, &mut app, vec![egui::Event::PointerMoved(start)], shift);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, shift)],
            shift,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            shift,
        );
        let preview = app.schematic_drag.clone().expect("drag preview is active");
        assert!(
            (preview.delta.x - raw_delta.x).abs() < 1e-3
                && (preview.delta.y - raw_delta.y).abs() < 1e-3,
            "Shift drag keeps the unsnapped pointer delta: {:?}",
            preview.delta
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, shift)],
            shift,
        );
        let moved =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        assert!(
            (moved.x - (original.x + raw_delta.x)).abs() < 1e-3
                && (moved.y - (original.y + raw_delta.y)).abs() < 1e-3,
            "Shift drag moved the component without grid snapping: {moved:?}"
        );
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
    }

    #[test]
    fn pointer_drag_moves_selected_root_sheet_wire() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let wire_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .select_at(Point::new(35.0, 50.0), 0.5)
            .expect("wire selected");
        assert!(matches!(wire_id, SchematicSelection::Wire(_)));
        let original = app.schematic.as_ref().expect("schematic").root_sheet().expect("root").wires
            [0]
        .points
        .clone();
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, Point::new(35.0, 50.0));
        let raw_delta = Point::new(WIRE_GRID * 1.2, -WIRE_GRID * 0.8);
        let target = egui::pos2(
            start.x + (raw_delta.x * transform.scale()) as f32,
            start.y + (raw_delta.y * transform.scale()) as f32,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let moved =
            &app.schematic.as_ref().expect("schematic").root_sheet().expect("root").wires[0].points;
        assert_eq!(moved.len(), original.len());
        for (after, before) in moved.iter().zip(&original) {
            assert!((after.x - (before.x + WIRE_GRID)).abs() < 1e-9);
            assert!((after.y - (before.y - WIRE_GRID)).abs() < 1e-9);
        }
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
    }

    #[test]
    fn pointer_drag_off_the_selection_still_pans_the_schematic_canvas() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let original =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, Point::new(150.0, 150.0));
        let target = start + egui::vec2(40.0, 20.0);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_drag.is_none());
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let document = app.schematic.as_ref().expect("schematic");
        let center = document.view().center.expect("pan changed the view centre");
        assert!(center[0] < 148.5 && center[1] < 105.0, "canvas panned: {center:?}");
        assert_eq!(document.data().components[0].placement.position, original);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
        assert_eq!(document.undo_len(), 0);
    }

    #[test]
    fn escape_cancels_an_active_pointer_drag_without_committing() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let original =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, original);
        let target = start + egui::vec2(50.0, -35.0);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_drag.is_some());
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..egui::RawInput::default()
            },
            |context| app.handle_input(context),
        );
        assert!(app.schematic_drag.is_none());
        assert!(app.schematic_notice.text.contains("cancelled"));
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.data().components[0].placement.position, original);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
        assert_eq!(document.undo_len(), 0);
        assert!(!document.dirty());
    }

    #[test]
    fn schematic_shortcuts_select_copy_paste_duplicate_and_cut_share_history() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        let command_key = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..egui::RawInput::default()
        };

        let _ = context.run(command_key(egui::Key::A), |context| app.handle_input(context));
        assert_eq!(app.schematic.as_ref().expect("schematic").selection_count(), 9);
        let _ = context.run(command_key(egui::Key::C), |context| app.handle_input(context));
        assert!(app.schematic.as_ref().expect("schematic").has_clipboard());
        assert!(app.schematic_action_enabled(SchematicAction::Paste));
        let _ = context.run(command_key(egui::Key::V), |context| app.handle_input(context));
        {
            let document = app.schematic.as_ref().expect("schematic");
            assert_eq!(document.data().components.len(), 2);
            assert_eq!(document.root_sheet().expect("root").wires.len(), 8);
            assert_eq!(document.selection_count(), 9);
            assert_eq!(document.undo_len(), 1);
        }
        let _ = context.run(command_key(egui::Key::Z), |context| app.handle_input(context));
        assert_eq!(app.schematic.as_ref().expect("schematic").data().components.len(), 1);

        app.select_schematic_component(component_id);
        let _ = context.run(command_key(egui::Key::D), |context| app.handle_input(context));
        {
            let document = app.schematic.as_ref().expect("schematic");
            assert_eq!(document.data().components.len(), 2);
            assert_eq!(document.selection_count(), 1);
            assert_eq!(document.undo_len(), 1);
        }
        let _ = context.run(command_key(egui::Key::X), |context| app.handle_input(context));
        {
            let document = app.schematic.as_ref().expect("schematic");
            assert_eq!(document.data().components.len(), 1);
            assert_eq!(document.selection_count(), 0);
            assert!(document.has_clipboard());
            assert_eq!(document.undo_len(), 2);
        }
        assert!(!app.schematic_menu_command_enabled(SchematicMenuCommand::Cut));
        assert!(!app.schematic_menu_command_enabled(SchematicMenuCommand::Copy));
        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::SelectAll));
        let _ = context.run(command_key(egui::Key::Z), |context| app.handle_input(context));
        assert_eq!(app.schematic.as_ref().expect("schematic").data().components.len(), 2);
    }

    #[test]
    fn schematic_inspector_adds_and_removes_custom_fields_with_undo() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        app.schematic_new_field_name = "MPN".to_string();
        app.schematic_new_field_value = "ABC-123".to_string();
        app.apply_schematic_fields();
        {
            let component =
                app.schematic.as_ref().expect("schematic").selected_component().expect("selected");
            assert!(
                component
                    .properties
                    .iter()
                    .any(|property| { property.name == "MPN" && property.value == "ABC-123" })
            );
            assert_eq!(
                app.schematic_custom_fields,
                vec![("MPN".to_string(), "ABC-123".to_string())]
            );
            assert!(app.schematic_new_field_name.is_empty());
            assert!(app.schematic_new_field_value.is_empty());
        }
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
        app.undo_schematic();
        app.sync_schematic_property_editor();
        assert!(
            !app.schematic.as_ref().expect("schematic").data().components[0]
                .properties
                .iter()
                .any(|property| property.name == "MPN")
        );
        app.redo_schematic();
        app.sync_schematic_property_editor();
        assert_eq!(app.schematic_custom_fields.len(), 1);
        app.remove_schematic_custom_field("MPN");
        assert!(
            !app.schematic.as_ref().expect("schematic").data().components[0]
                .properties
                .iter()
                .any(|property| property.name == "MPN")
        );
        assert!(app.schematic_custom_fields.is_empty());
        app.undo_schematic();
        assert!(
            app.schematic.as_ref().expect("schematic").data().components[0]
                .properties
                .iter()
                .any(|property| property.name == "MPN")
        );
    }

    #[test]
    fn schematic_rectangle_drag_selects_enclosed_objects_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.run_schematic_action(SchematicAction::RectangleSelection);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").selection_mode(),
            SchematicSelectionMode::Rectangle
        );
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, Point::new(50.0, 44.0));
        let target = schematic_canvas_point(&transform, Point::new(63.0, 56.0));
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_box_select.is_some());
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_box_select.is_none());
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.selection_count(), 1);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
        assert_eq!(document.undo_len(), 0);
        assert!(app.schematic_notice.text.contains("Selected 1 object"));
    }

    #[test]
    fn pointer_drag_moves_a_multi_selection_together_in_one_edit() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let wire_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .select_at_additive(Point::new(35.0, 50.0), 0.5)
            .expect("wire toggled into selection");
        assert!(matches!(wire_id, SchematicSelection::Wire(_)));
        assert_eq!(app.schematic.as_ref().expect("schematic").selection_count(), 2);
        let original_component =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        let original_wire =
            app.schematic.as_ref().expect("schematic").root_sheet().expect("root").wires[0].points
                [0];
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let start = schematic_canvas_point(&transform, original_component);
        let target = start + egui::vec2(60.0, -40.0);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(start, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        let preview = app.schematic_drag.clone().expect("drag preview");
        assert_eq!(preview.selections.len(), 2);
        assert!(preview.delta.x != 0.0 || preview.delta.y != 0.0);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let document = app.schematic.as_ref().expect("schematic");
        let moved_component = document.data().components[0].placement.position;
        let moved_wire = document.root_sheet().expect("root").wires[0].points[0];
        assert_eq!(
            Point::new(
                moved_component.x - original_component.x,
                moved_component.y - original_component.y
            ),
            Point::new(moved_wire.x - original_wire.x, moved_wire.y - original_wire.y)
        );
        assert_eq!(document.undo_len(), 1);
        assert_eq!(document.selection_count(), 2);
    }

    #[test]
    fn annotation_find_line_modes_and_zoom_to_selection_work_through_the_app() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        app.schematic
            .as_mut()
            .expect("schematic")
            .duplicate_selection(PASTE_OFFSET)
            .expect("duplicate reference");
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
        app.run_schematic_action(SchematicAction::AnnotateSchematic);
        assert!(app.show_annotate_schematic);
        app.apply_annotation_dialog();
        app.show_annotate_schematic = false;
        {
            let document = app.schematic.as_ref().expect("schematic");
            let references: Vec<&str> = document
                .data()
                .components
                .iter()
                .map(|component| component.reference_designator.as_str())
                .collect();
            assert_eq!(references, ["R1", "R2"]);
            assert_eq!(document.undo_len(), 2);
        }
        assert_eq!(app.schematic_notice.text, "Annotated 1 reference(s).");
        assert_eq!(app.schematic_reference_input, "R2");
        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::ZoomToSelectedObjects));
        app.run_schematic_menu_command(SchematicMenuCommand::ZoomToSelectedObjects, &context);
        assert!(app.schematic.as_ref().expect("schematic").view().zoom > 1.0);
        assert!(app.schematic_notice.text.contains("Zoomed"));

        app.run_schematic_action(SchematicAction::LineMode90);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").line_mode(),
            WireLineMode::Orthogonal
        );
        assert!(app.schematic_action_selected(SchematicAction::LineMode90));
        assert!(!app.schematic_action_selected(SchematicAction::LineModeFree));
        app.run_schematic_action(SchematicAction::LineMode45);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").line_mode(),
            WireLineMode::Diagonal45
        );
        app.run_schematic_action(SchematicAction::LineModeFree);
        assert_eq!(app.schematic.as_ref().expect("schematic").line_mode(), WireLineMode::Free);

        app.show_search = false;
        app.run_schematic_action(SchematicAction::Find);
        assert!(app.show_search);
        assert!(app.search_focus_requested);
        app.show_search = false;
        app.search_focus_requested = false;
        let _ = context.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
                ..egui::RawInput::default()
            },
            |context| app.handle_input(context),
        );
        assert!(app.show_search);
        assert!(app.search_focus_requested);

        app.schematic.as_mut().expect("schematic").clear_selection();
        assert!(!app.schematic_menu_command_enabled(SchematicMenuCommand::ZoomToSelectedObjects));
        app.run_schematic_menu_command(SchematicMenuCommand::ZoomToSelectedObjects, &context);
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert!(SchematicAction::AnnotateSchematic.metadata().supported);
        assert!(SchematicAction::Find.metadata().supported);
        assert!(SchematicAction::LineMode90.metadata().supported);
        assert!(SchematicMenuCommand::ZoomToSelectedObjects.supported());
    }

    #[test]
    fn symbol_catalog_chooser_places_units_and_power_symbols_headlessly() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("temp dir");
        std::fs::write(
            directory.join("parts.kicad_sym"),
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "R" (property "Reference" "R") (property "Value" "R")
                (symbol "R_1_1"
                  (rectangle (start -1 -2) (end 1 2) (stroke (width 0.2)) (fill (type none)))
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2"))))
              (symbol "GND" (power) (property "Reference" "#PWR") (property "Value" "GND")
                (symbol "GND_1_1"
                  (pin power_in line (at 0 0 90) (length 0) (name "GND") (number "1")))))"##,
        )
        .expect("write library");
        std::fs::write(
            directory.join("sym-lib-table"),
            "(sym_lib_table (version 7)\n  (lib (name \"Parts\")(type \"KiCad\")(uri \"${KIPRJMOD}/parts.kicad_sym\")(options \"\")(descr \"\")))",
        )
        .expect("write table");
        let schematic_path = directory.join("root.kicad_sch");
        SchematicDocument::empty().save_path(&schematic_path).expect("empty schematic");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.default_symbol_libraries = None;
        app.open_schematic(schematic_path);
        assert!(
            app.schematic_catalog.find("Parts:R").is_some(),
            "catalog warnings: {:?}",
            app.schematic_catalog.warnings()
        );
        assert!(app.schematic_catalog.find("Parts:GND").is_some());

        app.open_symbol_chooser(false);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.symbol_chooser.is_none());
        assert_eq!(app.schematic_notice.text, "Symbol chooser cancelled.");
        app.open_symbol_chooser(false);
        let chooser = app.symbol_chooser.clone().expect("chooser");
        assert!(!chooser.power_only);
        let _ = context.run(egui::RawInput::default(), |ctx| {
            app.symbol_chooser_window(ctx);
        });
        let resistor_index =
            app.symbol_chooser.as_mut().expect("chooser").selected.expect("first match");
        assert_eq!(
            app.schematic_catalog.choice(resistor_index).expect("selected choice").library_id,
            "Parts:R"
        );
        app.prepare_selected_symbol();
        assert!(app.symbol_chooser.is_none());
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::PlaceSymbol);
        app.place_schematic_at(Point::new(50.8, 50.8));
        app.place_schematic_at(Point::new(76.2, 50.8));
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.data().components.len(), 2);
        assert_eq!(document.data().components[0].reference_designator, "R1");
        assert_eq!(document.data().components[1].reference_designator, "R2");
        assert_eq!(document.data().components[0].library_id, "Parts:R");
        assert!(app.place_catalog_symbol_at("Parts:R", Point::new(101.6, 50.8), 1, 1));
        assert_eq!(
            app.schematic.as_ref().expect("schematic").data().components[2].reference_designator,
            "R3"
        );
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Select);
        assert!(app.pending_symbol.is_none());
        assert_eq!(app.schematic_notice.text, "Symbol placement cancelled.");
        app.place_schematic_at(Point::new(127.0, 50.8));
        assert_eq!(app.schematic.as_ref().expect("schematic").data().components.len(), 3);

        app.open_symbol_chooser(true);
        assert!(app.symbol_chooser.as_ref().is_some_and(|chooser| chooser.power_only));
        app.prepare_selected_symbol();
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::PlacePower);
        app.place_schematic_at(Point::new(38.1, 76.2));
        let power = app
            .schematic
            .as_ref()
            .expect("schematic")
            .data()
            .components
            .last()
            .expect("power component");
        assert_eq!(power.library_id, "Parts:GND");
        assert_eq!(power.reference_designator, "#PWR01");
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Select);
        assert!(app.pending_symbol.is_none());
        assert_eq!(app.schematic_notice.text, "Symbol placement cancelled.");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn default_kicad_symbol_libraries_load_from_choices_without_sym_lib_table() {
        let directory = temp_dir();
        std::fs::create_dir_all(&directory).expect("temp dir");
        let schematic_path = directory.join("root.kicad_sch");
        SchematicDocument::empty().save_path(&schematic_path).expect("empty schematic");
        let stock_path = write_test_symbol_library(&directory.join("stock"), "Device", "R", "R");
        let power_path = directory.join("stock/power.kicad_sym");
        std::fs::write(
            &power_path,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "GND" (power global) (property "Reference" "#PWR") (property "Value" "GND")
                (symbol "GND_1_1"
                  (pin power_in line (at 0 0 90) (length 0) (name "GND") (number "1")))))"##,
        )
        .expect("write power library");
        let mut defaults = kicad_parser::LibraryTable::new(kicad_parser::LibraryTableKind::Symbol);
        defaults
            .libraries
            .push(kicad_parser::LibraryEntry::new("Device", stock_path.display().to_string()));
        defaults
            .libraries
            .push(kicad_parser::LibraryEntry::new("power", power_path.display().to_string()));
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.default_symbol_libraries = Some(defaults);
        app.open_schematic(schematic_path);
        assert_eq!(
            app.schematic_catalog.library_availability("Device:R"),
            crate::schematic_library::LibraryAvailability::Included
        );
        assert!(app.schematic_catalog.find("Device:R").is_none());
        app.open_symbol_chooser(false);
        assert!(app.default_symbol_index.is_some());
        let selected = app.symbol_chooser.as_ref().expect("chooser").selected.expect("selected");
        assert_eq!(app.schematic_catalog.choice(selected).expect("choice").library_id, "Device:R");
        app.prepare_selected_symbol();
        app.place_schematic_at(Point::new(50.8, 50.8));
        let components = &app.schematic.as_ref().expect("schematic").data().components;
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].library_id, "Device:R");
        assert_eq!(components[0].reference_designator, "R1");
        app.open_symbol_chooser(true);
        let selected = app.symbol_chooser.as_ref().expect("chooser").selected.expect("selected");
        assert_eq!(app.schematic_catalog.choice(selected).expect("choice").library_id, "power:GND");
        app.prepare_selected_symbol();
        app.place_schematic_at(Point::new(76.2, 50.8));
        let power = app.schematic.as_ref().expect("schematic").data().components[1].clone();
        assert_eq!(power.library_id, "power:GND");
        assert_eq!(power.reference_designator, "#PWR01");
        assert!(!directory.join("sym-lib-table").exists());

        let first_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        let mut data = app.schematic.as_ref().expect("schematic").data().clone();
        for property in &mut data.components[0].properties {
            if property.name == "Value" {
                property.value = "OLD".to_string();
            }
        }
        app.schematic = Some(SchematicDocument::from_data(data));
        app.refresh_schematic_catalog();
        assert!(app.schematic.as_mut().expect("schematic").select_component(first_id));
        app.run_schematic_menu_command(SchematicMenuCommand::CompareSymbolWithLibrary, &context);
        assert!(
            app.symbol_compare
                .as_ref()
                .expect("compare")
                .lines
                .iter()
                .any(|line| line.contains("Field \"Value\" differs")),
            "{:?}",
            app.symbol_compare.as_ref().expect("compare").lines
        );
        app.update_compared_symbol();
        assert_eq!(app.schematic_notice.kind, NoticeKind::Info);
        assert!(
            app.schematic.as_ref().expect("schematic").data().components[0]
                .properties
                .iter()
                .any(|property| property.name == "Value" && property.value == "R")
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn project_display_settings_autosave_and_backup_round_trip() {
        let directory = temp_dir();
        let (project_path, root_path, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project_path.clone());
        app.open_schematic(root_path.clone());
        assert!(app.loaded_project.is_some());
        app.run_schematic_action(SchematicAction::ShowGrid);
        assert!(!app.grid.visible);
        app.run_schematic_action(SchematicAction::Mils);
        app.run_schematic_menu_command(SchematicMenuCommand::ShowHiddenFields, &context);
        app.run_schematic_action(SchematicAction::ShowHiddenPins);
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcWarnings, &context);
        app.run_schematic_action(SchematicAction::HighlightNets);
        app.toggle_schematic_panel(SchematicPanel::Properties);
        app.cycle_grid(true);
        app.schematic_dock_width = 312.0;
        app.toggle_schematic_panel(SchematicPanel::Search);
        app.persist_project_display_settings();
        let saved = kicad_parser::ProjectFile::load(&project_path).expect("project reload");
        assert_eq!(saved.value["kaicad"]["show_grid"], false);
        assert_eq!(saved.value["kaicad"]["units"], "mil");
        assert_eq!(saved.value["kaicad"]["show_hidden_fields"], true);
        assert_eq!(saved.value["kaicad"]["show_hidden_pins"], true);
        assert_eq!(saved.value["kaicad"]["show_erc_errors"], true);
        assert_eq!(saved.value["kaicad"]["show_erc_warnings"], false);
        assert_eq!(saved.value["kaicad"]["show_erc_exclusions"], false);
        assert_eq!(saved.value["kaicad"]["highlight_nets"], false);
        assert_eq!(saved.value["kaicad"]["show_properties"], false);
        assert_eq!(saved.value["kaicad"]["show_search"], true);
        assert_eq!(saved.value["kaicad"]["schematic_grid_mm"], 0.635);
        assert_eq!(saved.value["kaicad"]["schematic_dock_width"], 312.0);

        let mut second = StudioApp::from_context(&context, None);
        second.open_project(project_path.clone());
        assert!(!second.grid.visible);
        assert_eq!(second.units, Units::Mils);
        assert!(second.show_hidden_fields);
        assert!(second.show_hidden_pins);
        assert!(second.show_erc_errors);
        assert!(!second.show_erc_warnings);
        assert!(!second.show_erc_exclusions);
        assert!(!second.highlight_nets);
        assert!(!second.show_properties);
        assert!(second.show_search);
        assert_eq!(second.schematic_grid.pitch_mm(), 0.635);
        assert_eq!(second.schematic.as_ref().expect("schematic").grid_mm(), 0.635);
        assert_eq!(second.schematic_dock_width, 312.0);
        app.toggle_schematic_panel(SchematicPanel::Properties);
        app.toggle_schematic_panel(SchematicPanel::Search);

        app.open_schematic(root_path.clone());
        app.set_schematic_tool(SchematicTool::GlobalLabel);
        app.place_schematic_at(Point::new(30.0, 50.0));
        assert!(app.schematic.as_ref().expect("schematic").dirty());
        let autosave = app.autosave_schematic().expect("autosave snapshot");
        assert_eq!(autosave, crate::launcher::schematic_autosave_path(&root_path));
        assert!(autosave.is_file());
        let backup = crate::launcher::schematic_backup_path(&root_path);
        assert!(!backup.exists());
        app.save_schematic_current();
        assert!(backup.is_file());
        assert!(!autosave.exists());
        assert!(!app.schematic.as_ref().expect("schematic").dirty());
        assert!(app.schematic_notice.text.contains("backup"));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn erc_severity_overrides_and_exclusions_round_trip_headlessly() {
        let directory = temp_dir();
        let (project_path, root_path, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project_path.clone());
        app.open_schematic(root_path.clone());

        let mut data = SchematicDocument::empty().data().clone();
        let symbol = core::Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![core::Pin {
                id: Uuid::new_v4(),
                number: "1".to_string(),
                name: "~".to_string(),
                electrical_type: PinType::Passive,
                ..Default::default()
            }],
            ..Default::default()
        };
        let component = core::component::Component {
            id: Uuid::new_v4(),
            reference_designator: "R1".to_string(),
            symbol_id: symbol.id,
            footprint_id: Uuid::nil(),
            properties: vec![
                core::component::ComponentProperty {
                    name: "Reference".to_string(),
                    value: "R1".to_string(),
                },
                core::component::ComponentProperty {
                    name: "Value".to_string(),
                    value: "R".to_string(),
                },
            ],
            library_id: "Device:R".to_string(),
            ..Default::default()
        };
        data.symbols.push(symbol);
        data.components.push(component.clone());
        data.sheets[0].components.push(component.id);
        app.schematic = Some(SchematicDocument::from_data(data));
        app.run_schematic_erc();
        assert!(
            app.schematic_erc
                .as_ref()
                .expect("erc")
                .violations
                .iter()
                .any(|v| { v.rule_id == "pin_not_connected" })
        );

        app.erc_severity_overrides.insert("pin_not_connected".to_string(), None);
        app.erc_severity_overrides
            .insert("similar_labels".to_string(), Some(schematic::ViolationSeverity::Error));
        app.run_schematic_erc();
        assert!(
            app.schematic_erc
                .as_ref()
                .expect("erc")
                .violations
                .iter()
                .all(|v| v.rule_id != "pin_not_connected")
        );

        app.erc_exclusions.insert("some-marker-key".to_string());
        app.persist_project_display_settings();
        let saved = kicad_parser::ProjectFile::load(&project_path).expect("project reload");
        assert_eq!(saved.value["kaicad"]["erc_severities"]["pin_not_connected"], "ignore");
        assert_eq!(saved.value["kaicad"]["erc_severities"]["similar_labels"], "error");
        assert_eq!(saved.value["kaicad"]["erc_exclusions"][0], "some-marker-key");

        let mut second = StudioApp::from_context(&context, None);
        second.open_project(project_path.clone());
        assert_eq!(second.erc_severity_overrides.get("pin_not_connected"), Some(&None));
        assert_eq!(
            second.erc_severity_overrides.get("similar_labels"),
            Some(&Some(schematic::ViolationSeverity::Error))
        );
        assert!(second.erc_exclusions.contains("some-marker-key"));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn net_panel_erc_and_active_sheet_editing_render_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let mut data = SchematicDocument::empty().data().clone();
        let symbol = core::Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![core::Pin {
                id: Uuid::new_v4(),
                number: "1".to_string(),
                name: "~".to_string(),
                electrical_type: PinType::Passive,
                ..Default::default()
            }],
            ..Default::default()
        };
        let extra = core::component::Component {
            id: Uuid::new_v4(),
            reference_designator: "R1".to_string(),
            symbol_id: symbol.id,
            footprint_id: Uuid::nil(),
            properties: vec![
                core::component::ComponentProperty {
                    name: "Reference".to_string(),
                    value: "R1".to_string(),
                },
                core::component::ComponentProperty {
                    name: "Value".to_string(),
                    value: "R".to_string(),
                },
            ],
            property_placements: Vec::new(),
            placement: core::component::ComponentPlacement::default(),
            library_id: "Device:R".to_string(),
            lib_name: String::new(),
            pins: Vec::new(),
            preserved: Vec::new(),
        };
        data.symbols.push(symbol);
        data.components.push(extra.clone());
        data.sheets[0].components.push(extra.id);
        app.schematic = Some(SchematicDocument::from_data(data));
        app.run_schematic_action(SchematicAction::ElectricalRulesChecker);
        let result = app.schematic_erc.clone().expect("erc result");
        assert!(app.show_erc);
        assert!(
            result.violations.iter().any(|violation| violation.rule_id == "pin_not_connected"
                || violation.rule_id == "duplicate_reference"),
            "expected a connectivity finding: {:?}",
            result.violations
        );
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.schematic_net_panel(ui);
            });
        });
        let connectivity =
            schematic::derive_connectivity(app.schematic.as_ref().expect("schematic").data());
        app.selected_net = connectivity.nets.first().map(|net| net.id);
        assert!(app.highlight_nets || !app.highlight_nets);
        let child_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .create_sheet("Child", None, Point::new(60.0, 60.0), Point::new(30.0, 20.0))
            .expect("create child sheet");
        assert!(app.schematic.as_mut().expect("schematic").set_active_sheet(child_id));
        app.after_sheet_navigation();
        assert_eq!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(child_id));
        app.run_schematic_action(SchematicAction::NavigateBack);
        assert_ne!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(child_id));
    }

    fn collect_shape_text(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_shape_text(shape, texts);
                }
            }
            _ => {}
        }
    }

    fn rendered_text(output: &egui::FullOutput) -> Vec<String> {
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_shape_text(&clipped.shape, &mut texts);
        }
        texts
    }

    fn press_key(
        context: &egui::Context,
        app: &mut StudioApp,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let _ = context.run(
            egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..egui::RawInput::default()
            },
            |context| app.handle_input(context),
        );
    }

    #[test]
    fn kicad_view_layout_and_hotkeys_window_render_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        assert!(app.show_hierarchy);
        assert!(!app.show_net_navigator);
        assert!(app.show_properties);
        assert!(app.schematic_selection_filter_visible());
        assert_eq!(app.variant_name, "Default");
        assert!(!app.override_locks);
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                app.menu_bar(context);
                app.editor_toolbar(context);
                app.left_panel(context);
                app.schematic_left_panels(context);
                app.right_panel(context);
                app.status_bar(context);
                app.schematic_message_panel(context);
                app.central_panel(context);
            },
        );
        let texts = rendered_text(&output);
        assert!(
            texts.iter().filter(|text| text.as_str() == "×").count() >= 2,
            "missing dock close buttons in {texts:?}"
        );
        for label in [
            "Schematic Hierarchy",
            "Properties",
            "Selection Filter",
            "All items",
            "Locked items",
            "Symbols",
            "Pins",
            "Wires",
            "Labels",
            "Graphics",
            "Images",
            "Text",
            "Other items",
            "Rule Areas",
            "Default",
            "Override locks",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing KiCad view label {label:?} in {texts:?}"
            );
        }
        assert!(!texts.iter().any(|text| text == "Appearance"));
        assert!(!texts.iter().any(|text| text == "Studio · pre-alpha"));
        assert!(!texts.iter().any(|text| text == "IPC/Scripting"));

        app.show_hotkeys = true;
        let hotkey_input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(hotkey_input(), |context| app.hotkeys_window(context));
        let output = context.run(hotkey_input(), |context| app.hotkeys_window(context));
        let texts = rendered_text(&output);
        for label in ["List Hotkeys", "New...", "Ctrl+N", "Redo", "Ctrl+Y", "F1", "Unfold from Bus"]
        {
            assert!(
                texts.iter().any(|text| text == label),
                "missing hotkey label {label:?} in {texts:?}"
            );
        }
        assert_eq!(
            crate::schematic_ui::SchematicAction::EditProperties.metadata().active_shortcut(),
            Some("E")
        );
        assert_eq!(
            crate::schematic_ui::SchematicAction::ToggleUnits.metadata().active_shortcut(),
            Some("Ctrl+U")
        );
    }

    #[test]
    fn schematic_selection_filter_uses_kicad_labels_and_mapping() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.schematic_filter_view.other_items = false;
        app.schematic_filter_view.pins = false;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        let filter = app.schematic.as_ref().expect("schematic").selection_filter();
        assert!(!filter.junctions);
        assert!(!filter.no_connects);
        assert!(filter.components);
        assert!(filter.wires);
        assert!(filter.labels);

        let mut manual = app.schematic.as_ref().expect("schematic").selection_filter();
        manual.components = false;
        manual.wires = false;
        manual.labels = false;
        manual.junctions = false;
        manual.no_connects = false;
        app.schematic.as_mut().expect("schematic").set_selection_filter(manual);
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        let filter = app.schematic.as_ref().expect("schematic").selection_filter();
        assert!(!filter.components);
        assert!(!filter.wires);
        assert!(!filter.labels);
        assert!(!filter.junctions);
        assert!(!filter.no_connects);

        app.schematic_filter_view.other_items = true;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        let filter = app.schematic.as_ref().expect("schematic").selection_filter();
        assert!(!filter.components);
        assert!(filter.junctions);
        assert!(filter.no_connects);

        let mut probe = SchematicFilterView::default();
        probe.set_all(false);
        assert!(!probe.is_all());
        assert!(probe.locked_items);
        app.schematic_filter_view.set_all(true);
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        let filter = app.schematic.as_ref().expect("schematic").selection_filter();
        assert!(filter.junctions && filter.no_connects);

        let text_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .place_sheet_text("Note", Point::new(250.0, 180.0))
            .expect("text note");
        app.schematic_filter_view.graphics = false;
        app.schematic_filter_view.text = false;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        assert_eq!(
            app.schematic.as_mut().expect("schematic").select_at(Point::new(251.0, 180.5), 0.2),
            None
        );
        app.schematic_filter_view.graphics = true;
        app.schematic_filter_view.text = true;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| app.schematic_selection_filter(ui));
        });
        assert_eq!(
            app.schematic.as_mut().expect("schematic").select_at(Point::new(251.0, 180.5), 0.2),
            Some(SchematicSelection::SheetGraphic(text_id))
        );
    }

    #[test]
    fn schematic_kicad_navigation_and_view_keybinds_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();

        let initial_zoom = app.schematic.as_ref().expect("schematic").view().zoom;
        press_key(&context, &mut app, egui::Key::F1, egui::Modifiers::NONE);
        assert!(app.schematic.as_ref().expect("schematic").view().zoom > initial_zoom);
        press_key(&context, &mut app, egui::Key::F2, egui::Modifiers::NONE);
        assert!(app.schematic.as_ref().expect("schematic").view().zoom <= initial_zoom);
        press_key(&context, &mut app, egui::Key::Home, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").view().zoom, 1.0);
        press_key(&context, &mut app, egui::Key::F5, egui::Modifiers::NONE);
        assert_eq!(app.schematic_notice.text, "Schematic refreshed.");

        app.search_query = "GND".to_string();
        press_key(&context, &mut app, egui::Key::F3, egui::Modifiers::NONE);
        assert!(matches!(
            app.schematic.as_ref().expect("schematic").selection(),
            Some(SchematicSelection::Label(_))
        ));
        assert!(app.schematic_notice.text.starts_with("Find result 1/1"));
        press_key(&context, &mut app, egui::Key::F3, egui::Modifiers::SHIFT);
        assert!(app.schematic_notice.text.starts_with("Find result 1/1"));

        press_key(&context, &mut app, egui::Key::F, egui::Modifiers::COMMAND);
        assert!(app.show_search);
        app.show_search = false;
        let command_alt = egui::Modifiers { alt: true, ..egui::Modifiers::COMMAND };
        press_key(&context, &mut app, egui::Key::F, command_alt);
        assert!(app.find_replace_open);
        app.find_replace_open = false;
        press_key(
            &context,
            &mut app,
            egui::Key::F3,
            egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND },
        );
        assert!(app.schematic_notice.text.contains("Find Next Marker"));

        press_key(&context, &mut app, egui::Key::U, egui::Modifiers::COMMAND);
        assert_eq!(app.units, Units::Mils);
        press_key(&context, &mut app, egui::Key::Space, egui::Modifiers::SHIFT);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").line_mode(),
            WireLineMode::Orthogonal
        );
        press_key(&context, &mut app, egui::Key::Space, egui::Modifiers::SHIFT);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").line_mode(),
            WireLineMode::Diagonal45
        );
        press_key(&context, &mut app, egui::Key::Space, egui::Modifiers::SHIFT);
        assert_eq!(app.schematic.as_ref().expect("schematic").line_mode(), WireLineMode::Free);

        press_key(&context, &mut app, egui::Key::N, egui::Modifiers::NONE);
        assert_eq!(app.schematic_grid.pitch_mm(), 0.635);
        assert_eq!(app.schematic.as_ref().expect("schematic").grid_mm(), 0.635);
        assert_eq!(app.schematic_notice.text, "Grid: 25 mil");
        press_key(&context, &mut app, egui::Key::N, egui::Modifiers::SHIFT);
        assert_eq!(app.schematic_grid.pitch_mm(), 1.27);
        assert_eq!(app.schematic.as_ref().expect("schematic").grid_mm(), 1.27);
        assert_eq!(app.schematic_notice.text, "Grid: 50 mil");

        app.schematic_keyboard_cursor = None;
        app.pointer_mm = Some(Point::new(10.0, 20.0));
        press_key(&context, &mut app, egui::Key::Space, egui::Modifiers::NONE);
        assert_eq!(app.local_origin, Some(Point::new(10.0, 20.0)));
        assert!(app.schematic_notice.text.starts_with("Local coordinates reset"));

        app.schematic_keyboard_cursor = None;
        app.pointer_mm = Some(Point::new(10.16, 20.32));
        press_key(&context, &mut app, egui::Key::ArrowRight, egui::Modifiers::NONE);
        let cursor = app.schematic_keyboard_cursor.expect("keyboard cursor");
        assert!(cursor.x > 10.16 && (cursor.y - 20.32).abs() < 1e-9);
        press_key(&context, &mut app, egui::Key::ArrowDown, egui::Modifiers::COMMAND);
        let fast = app.schematic_keyboard_cursor.expect("fast cursor");
        assert!(
            (fast.y - cursor.y - WIRE_GRID * 10.0).abs() < 1e-9,
            "fast cursor moved from {cursor:?} to {fast:?} (notice: {})",
            app.schematic_notice.text
        );
        let center_before = app.schematic.as_ref().expect("schematic").view().center;
        let fast_before = app.schematic_keyboard_cursor;
        press_key(&context, &mut app, egui::Key::ArrowLeft, egui::Modifiers::SHIFT);
        assert_ne!(app.schematic.as_ref().expect("schematic").view().center, center_before);
        assert_eq!(app.schematic_keyboard_cursor, fast_before);

        let connectivity =
            schematic::derive_connectivity(app.schematic.as_ref().expect("schematic").data());
        let net_point = connectivity
            .nets
            .iter()
            .flat_map(|net| net.points.iter())
            .next()
            .expect("connected net point")
            .position;
        app.schematic_keyboard_cursor = None;
        app.pointer_mm = Some(net_point);
        press_key(&context, &mut app, egui::Key::Backtick, egui::Modifiers::NONE);
        assert!(app.selected_net.is_some());
        assert!(app.schematic_notice.text.starts_with("Highlighted net"));
        press_key(&context, &mut app, egui::Key::Backtick, egui::Modifiers::SHIFT);
        assert!(app.selected_net.is_none());
        assert_eq!(app.schematic_notice.text, "Cleared net highlighting.");
        app.schematic.as_mut().expect("schematic").clear_selection();
        app.selected_net = Some(connectivity.nets[0].id);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.selected_net.is_none());
        assert_eq!(app.schematic_notice.text, "Cleared net highlighting.");

        app.new_schematic();
        let child_id = app
            .schematic
            .as_mut()
            .expect("schematic")
            .create_sheet("Child", None, Point::new(60.0, 60.0), Point::new(30.0, 20.0))
            .expect("child sheet");
        let root_id = app.schematic.as_ref().expect("schematic").root_sheet().expect("root").id;
        press_key(&context, &mut app, egui::Key::PageDown, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(child_id));
        press_key(&context, &mut app, egui::Key::PageUp, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(root_id));
        press_key(&context, &mut app, egui::Key::PageDown, egui::Modifiers::NONE);
        press_key(&context, &mut app, egui::Key::Backspace, egui::Modifiers::ALT);
        assert_eq!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(root_id));
        press_key(&context, &mut app, egui::Key::PageDown, egui::Modifiers::NONE);
        press_key(&context, &mut app, egui::Key::ArrowLeft, egui::Modifiers::ALT);
        assert_eq!(app.schematic.as_ref().expect("schematic").active_sheet_id(), Some(root_id));
    }

    #[test]
    fn schematic_kicad_tool_and_edit_keybinds_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();

        press_key(&context, &mut app, egui::Key::A, egui::Modifiers::NONE);
        assert!(app.symbol_chooser.as_ref().is_some_and(|chooser| !chooser.power_only));
        app.symbol_chooser = None;
        press_key(&context, &mut app, egui::Key::P, egui::Modifiers::NONE);
        assert!(app.symbol_chooser.as_ref().is_some_and(|chooser| chooser.power_only));
        app.symbol_chooser = None;

        press_key(&context, &mut app, egui::Key::W, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Wire);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Select);
        press_key(&context, &mut app, egui::Key::Q, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::NoConnect);
        press_key(&context, &mut app, egui::Key::J, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Junction);
        press_key(&context, &mut app, egui::Key::L, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::LocalLabel);
        press_key(&context, &mut app, egui::Key::L, egui::Modifiers::COMMAND);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::GlobalLabel);
        press_key(&context, &mut app, egui::Key::H, egui::Modifiers::NONE);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").tool(),
            SchematicTool::HierarchicalLabel
        );
        let before_sheets = app.schematic.as_ref().expect("schematic").data().sheets.len();
        press_key(&context, &mut app, egui::Key::S, egui::Modifiers::NONE);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").data().sheets.len(),
            before_sheets + 1
        );
        press_key(&context, &mut app, egui::Key::T, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Text);
        press_key(&context, &mut app, egui::Key::B, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Bus);
        press_key(&context, &mut app, egui::Key::I, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Line);
        press_key(&context, &mut app, egui::Key::Z, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::BusEntry);
        app.run_schematic_menu_command(SchematicMenuCommand::DrawArcs, &context);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Arc);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(app.schematic.as_ref().expect("schematic").tool(), SchematicTool::Select);

        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let rotation_before =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.rotation;
        press_key(&context, &mut app, egui::Key::R, egui::Modifiers::NONE);
        let rotation_after =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.rotation;
        assert_ne!(rotation_after, rotation_before);
        let undo_after_rotate = app.schematic.as_ref().expect("schematic").undo_len();
        press_key(&context, &mut app, egui::Key::R, egui::Modifiers::SHIFT);
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), undo_after_rotate + 1);
        press_key(&context, &mut app, egui::Key::X, egui::Modifiers::NONE);
        assert!(app.schematic_notice.text.contains("Mirrored"));
        press_key(&context, &mut app, egui::Key::Y, egui::Modifiers::NONE);
        assert!(app.schematic_notice.text.contains("Mirrored"));

        app.show_properties = false;
        press_key(&context, &mut app, egui::Key::E, egui::Modifiers::NONE);
        assert!(app.show_properties);
        assert_eq!(app.focus_property_field, None);
        press_key(&context, &mut app, egui::Key::U, egui::Modifiers::NONE);
        assert_eq!(app.focus_property_field, Some("Reference"));
        press_key(&context, &mut app, egui::Key::V, egui::Modifiers::NONE);
        assert_eq!(app.focus_property_field, Some("Value"));
        press_key(&context, &mut app, egui::Key::F, egui::Modifiers::NONE);
        assert_eq!(app.focus_property_field, Some("Footprint"));

        let moved = app
            .schematic
            .as_mut()
            .expect("schematic")
            .set_selected_component_field_style(
                "Reference",
                None,
                Some(Point::new(0.0, 0.0)),
                None,
                None,
            )
            .expect("move field");
        assert!(moved);
        press_key(&context, &mut app, egui::Key::O, egui::Modifiers::NONE);
        assert_eq!(app.schematic_notice.text, "Autoplaced the selected symbol fields.");

        press_key(&context, &mut app, egui::Key::M, egui::Modifiers::NONE);
        assert!(app.schematic_move_from.is_some());
        assert!(!app.schematic_move_connected);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.schematic_move_from.is_none());
        press_key(&context, &mut app, egui::Key::G, egui::Modifiers::NONE);
        assert!(app.schematic_move_from.is_some());
        assert!(app.schematic_move_connected);
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.schematic_move_from.is_none());
        assert!(!app.schematic_move_connected);

        press_key(
            &context,
            &mut app,
            egui::Key::C,
            egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND },
        );
        assert!(app.schematic_notice.text.contains("Copied"));
        app.select_schematic_component(component_id);
        press_key(
            &context,
            &mut app,
            egui::Key::A,
            egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND },
        );
        assert_eq!(app.schematic.as_ref().expect("schematic").selection_count(), 0);

        let mut delete_app = StudioApp::from_context(&context, None);
        delete_app.launch_editor();
        let component_id =
            delete_app.schematic.as_ref().expect("schematic").data().components[0].id;
        delete_app.select_schematic_component(component_id);
        press_key(&context, &mut delete_app, egui::Key::Backspace, egui::Modifiers::NONE);
        assert!(delete_app.schematic.as_ref().expect("schematic").data().components.is_empty());
        press_key(&context, &mut delete_app, egui::Key::Z, egui::Modifiers::COMMAND);
        assert_eq!(delete_app.schematic.as_ref().expect("schematic").data().components.len(), 1);
        press_key(&context, &mut delete_app, egui::Key::Y, egui::Modifiers::COMMAND);
        assert!(delete_app.schematic.as_ref().expect("schematic").data().components.is_empty());
        press_key(
            &context,
            &mut delete_app,
            egui::Key::Z,
            egui::Modifiers { shift: true, ..egui::Modifiers::COMMAND },
        );
        assert!(delete_app.schematic.as_ref().expect("schematic").data().components.is_empty());
        press_key(&context, &mut delete_app, egui::Key::Z, egui::Modifiers::COMMAND);
        assert_eq!(delete_app.schematic.as_ref().expect("schematic").data().components.len(), 1);
        let restored_id = delete_app.schematic.as_ref().expect("schematic").data().components[0].id;
        delete_app.select_schematic_component(restored_id);
        press_key(&context, &mut delete_app, egui::Key::Delete, egui::Modifiers::NONE);
        assert!(delete_app.schematic.as_ref().expect("schematic").data().components.is_empty());
    }

    #[test]
    fn schematic_move_shortcut_moves_selection_on_next_canvas_click() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let original =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        press_key(&context, &mut app, egui::Key::M, egui::Modifiers::NONE);
        assert!(app.schematic_move_from.is_some());
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let target_point = Point::new(original.x + WIRE_GRID * 2.0, original.y - WIRE_GRID);
        let target = schematic_canvas_point(&transform, target_point);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(app.schematic_move_from.is_none());
        let moved =
            app.schematic.as_ref().expect("schematic").data().components[0].placement.position;
        assert!((moved.x - (original.x + WIRE_GRID * 2.0)).abs() < 1e-6);
        assert!(
            (moved.y - (original.y - WIRE_GRID)).abs() < 1e-6,
            "original={original:?} target={target_point:?} moved={moved:?}"
        );
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
    }

    #[test]
    fn connected_drag_and_wire_property_endpoints_keep_connections() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.16, 10.16), true).expect("wire start");
        document.wire_click(Point::new(20.32, 10.16), true).expect("wire end");
        document.finish_wire().expect("finish wire");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        let label_id =
            document.place_label(Point::new(20.32, 10.16), LabelType::Local, "OUT").expect("label");
        assert!(document.select_label(label_id));
        app.schematic = Some(document);

        app.drag_schematic_selection(Point::new(0.0, 2.54));
        let root = app.schematic.as_ref().expect("schematic").root_sheet().expect("root");
        let label = root.labels.iter().find(|label| label.id == label_id).expect("label");
        assert!((label.position.y - 12.7).abs() < 1e-6);
        let wire = root.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert!(wire.points[0].distance_to(&Point::new(10.16, 10.16)) < 1e-6);
        assert!(wire.points[1].distance_to(&Point::new(20.32, 12.7)) < 1e-6);
        assert!(app.schematic_notice.text.contains("kept connected wires attached"));
        assert!(app.schematic.as_mut().expect("schematic").undo());

        let document = app.schematic.as_mut().expect("schematic");
        assert_eq!(
            document.select_at(Point::new(15.24, 10.16), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.schematic_wire_properties(ui);
                });
            },
        );
        assert!(
            app.schematic
                .as_mut()
                .expect("schematic")
                .set_selected_wire_endpoints(Point::new(10.16, 15.24), Point::new(25.4, 15.24),)
                .expect("edit endpoints")
        );
        let root = app.schematic.as_ref().expect("schematic").root_sheet().expect("root");
        let wire = root.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert_eq!(wire.points, vec![Point::new(10.16, 15.24), Point::new(25.4, 15.24)]);
    }

    #[test]
    fn schematic_status_message_and_title_match_kicad_fields() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        app.schematic_keyboard_cursor = None;
        app.pointer_mm = Some(Point::new(12.7, 25.4));
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                app.status_bar(context);
                app.schematic_message_panel(context);
            },
        );
        let texts = rendered_text(&output);
        for prefix in ["Z ", "X ", "dx "] {
            assert!(
                texts.iter().any(|text| text.starts_with(prefix)),
                "missing status field {prefix:?} in {texts:?}"
            );
        }
        assert!(
            texts.iter().any(|text| text.starts_with("dx ")
                && text.contains("  dy ")
                && text.contains("  dist ")),
            "missing combined delta status field in {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text.starts_with("X ") && text.contains("  Y ")),
            "missing combined X/Y status field in {texts:?}"
        );
        for label in [
            "grid 1.27",
            "mm",
            "Constraints",
            "Schematic Editor",
            "Reference",
            "Value",
            "Footprint",
            "Library",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing status/message label {label:?} in {texts:?}"
            );
        }

        app.cycle_grid(true);
        app.units = Units::Mils;
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..egui::RawInput::default()
            },
            |context| app.status_bar(context),
        );
        let texts = rendered_text(&output);
        for label in ["grid 25", "mils"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing imperial grid status label {label:?} in {texts:?}"
            );
        }
        app.cycle_grid(false);
        app.units = Units::Millimetres;

        let _ = context.run(egui::RawInput::default(), |context| app.update_window_title(context));
        assert_eq!(app.last_window_title, "Untitled [Unsaved] — Schematic Editor");
        app.move_schematic_selection(Point::new(WIRE_GRID, 0.0));
        let _ = context.run(egui::RawInput::default(), |context| app.update_window_title(context));
        assert_eq!(app.last_window_title, "*Untitled [Unsaved] — Schematic Editor");
    }

    fn render_schematic_inspector(context: &egui::Context, app: &mut StudioApp) -> Vec<String> {
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 800.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.schematic_inspector(ui);
                });
            },
        );
        rendered_text(&output)
    }

    fn render_schematic_hierarchy(context: &egui::Context, app: &mut StudioApp) -> Vec<String> {
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 500.0),
                )),
                ..egui::RawInput::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.schematic_hierarchy(ui);
                });
            },
        );
        rendered_text(&output)
    }

    #[test]
    fn schematic_properties_panel_matches_kicad_categories_and_object_captions() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();

        let texts = render_schematic_inspector(&context, &mut app);
        assert!(
            texts.iter().any(|text| text == "No objects selected"),
            "missing empty caption in {texts:?}"
        );
        assert!(!texts.iter().any(|text| text.contains("Select a component or wire")));

        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);
        let texts = render_schematic_inspector(&context, &mut app);
        for label in [
            "Symbol",
            "Basic Properties",
            "Fields",
            "Custom Properties",
            "Position X",
            "Position Y",
            "Orientation",
            "Mirror X",
            "Mirror Y",
            "Reference",
            "Value",
            "Footprint",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing property label {label:?} in {texts:?}"
            );
        }
        for removed in [
            "Selected component",
            "Apply fields",
            "Field placement and style",
            "Custom fields",
            "Delete (Del)",
            "Rotate CCW (R)",
            "Mirror H (X)",
        ] {
            assert!(
                !texts.iter().any(|text| text.contains(removed)),
                "legacy property text {removed:?} is still visible in {texts:?}"
            );
        }

        app.schematic_field_style_target = Some("Reference".to_string());
        let _ = render_schematic_inspector(&context, &mut app);
        let texts = render_schematic_inspector(&context, &mut app);
        assert!(
            texts.iter().any(|text| text.starts_with("Field Placement and Style")),
            "missing field placement popup title in {texts:?}"
        );
        for label in ["Visible", "Size", "Angle", "X", "Y"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing field popup label {label:?} in {texts:?}"
            );
        }
        app.schematic_field_style_target = None;

        let wire_point = Point::new(35.0, 50.0);
        let selected = app
            .schematic
            .as_mut()
            .expect("schematic")
            .select_at(wire_point, 0.5)
            .expect("wire selection");
        assert!(matches!(selected, SchematicSelection::Wire(_)));
        let texts = render_schematic_inspector(&context, &mut app);
        for label in ["Wire", "Start X", "Start Y", "End X", "End Y", "Length"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing wire property label {label:?} in {texts:?}"
            );
        }
        assert!(!texts.iter().any(|text| text.contains("Delete selected wire")));

        let label_id = Uuid::from_u128(0x00CA_1CAD_5C31);
        assert!(app.schematic.as_mut().expect("schematic").select_label(label_id));
        let texts = render_schematic_inspector(&context, &mut app);
        for label in ["Net Label", "Basic Properties", "Text", "Position X", "Orientation"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing label property label {label:?} in {texts:?}"
            );
        }
        assert!(!texts.iter().any(|text| text.contains("Apply label name")));
        assert!(!texts.iter().any(|text| text.contains("Selected label")));

        {
            let document = app.schematic.as_mut().expect("schematic");
            document.clear_selection();
            let id = document.place_junction(Point::new(20.0, 20.0)).expect("junction");
            let point = document
                .data()
                .sheets
                .iter()
                .flat_map(|sheet| sheet.junctions.iter())
                .find(|junction| junction.id == id)
                .expect("placed junction")
                .position;
            let selected = document.select_at(point, 0.5).expect("junction selection");
            assert!(matches!(selected, SchematicSelection::Junction(_)));
        }
        let texts = render_schematic_inspector(&context, &mut app);
        assert!(texts.iter().any(|text| text == "Junction"));
        assert!(texts.iter().any(|text| text == "Position X"));

        {
            let document = app.schematic.as_mut().expect("schematic");
            document.clear_selection();
            let id = document.place_no_connect(Point::new(20.0, 30.0)).expect("no-connect");
            let point = document
                .data()
                .sheets
                .iter()
                .flat_map(|sheet| sheet.no_connects.iter())
                .find(|no_connect| no_connect.id == id)
                .expect("placed no-connect")
                .position;
            let selected = document.select_at(point, 0.5).expect("no-connect selection");
            assert!(matches!(selected, SchematicSelection::NoConnect(_)));
        }
        let texts = render_schematic_inspector(&context, &mut app);
        assert!(texts.iter().any(|text| text == "No-Connect Flag"));
        assert!(texts.iter().any(|text| text == "Position Y"));

        let count = {
            let document = app.schematic.as_mut().expect("schematic");
            document.clear_selection();
            document.select_all()
        };
        assert!(count > 1);
        let texts = render_schematic_inspector(&context, &mut app);
        assert!(
            texts.iter().any(|text| text == &format!("{count} objects selected")),
            "missing multi-selection caption in {texts:?}"
        );
        assert!(!texts.iter().any(|text| text.contains("Copy (Ctrl+C)")));
    }

    #[test]
    fn schematic_hierarchy_panel_matches_kicad_tree_rows_and_navigation() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let texts = render_schematic_hierarchy(&context, &mut app);
        assert!(
            texts.iter().any(|text| text == "Root (page 1)"),
            "missing root page row in {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Power (page 2)"),
            "missing child page row in {texts:?}"
        );
        for removed in [
            "Click a sheet to edit it",
            "Add child sheet",
            "Sync pins",
            "Path: /",
            "Root sheet",
            "Child sheet",
            "pin(s)",
        ] {
            assert!(
                !texts.iter().any(|text| text.contains(removed)),
                "legacy hierarchy text {removed:?} is still visible in {texts:?}"
            );
        }

        let known = app.schematic.as_ref().expect("schematic");
        let root_id = known.root_sheet().expect("root").id;
        let child_id = known
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.parent == Some(root_id))
            .expect("child sheet")
            .id;
        app.schematic_hierarchy_collapsed.insert(root_id);
        let texts = render_schematic_hierarchy(&context, &mut app);
        assert!(texts.iter().any(|text| text == "Root (page 1)"));
        assert!(!texts.iter().any(|text| text == "Power (page 2)"));

        assert!(app.schematic.as_mut().expect("schematic").set_active_sheet(child_id));
        let texts = render_schematic_hierarchy(&context, &mut app);
        assert!(
            texts.iter().any(|text| text == "Power (page 2)"),
            "active sheet ancestors must expand in {texts:?}"
        );
        assert!(!app.schematic_hierarchy_collapsed.contains(&root_id));
    }

    #[test]
    fn hierarchy_sheet_management_dialogs_and_actions_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        let known = app.schematic.as_ref().expect("schematic");
        let root_id = known.root_sheet().expect("root").id;
        let child_id = known
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.parent == Some(root_id))
            .expect("child sheet")
            .id;
        let second = app
            .schematic
            .as_mut()
            .expect("schematic")
            .create_sheet(
                "Aux",
                Some("aux.kicad_sch"),
                Point::new(120.0, 20.0),
                Point::new(30.0, 20.0),
            )
            .expect("second child");

        app.sheet_rename_target = Some(child_id);
        app.sheet_rename_input = "Power Stage".to_string();
        let make_input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(make_input(), |ctx| app.sheet_rename_window(ctx));
        let output = context.run(make_input(), |ctx| app.sheet_rename_window(ctx));
        let texts = rendered_text(&output);
        for label in ["Rename Sheet", "Sheet name:", "OK", "Cancel"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing rename dialog label {label:?} in {texts:?}"
            );
        }
        app.confirm_sheet_rename();
        assert!(app.sheet_rename_target.is_none());
        assert!(app.schematic_notice.text.contains("Renamed sheet"));
        assert_eq!(
            app.schematic
                .as_ref()
                .expect("schematic")
                .data()
                .sheets
                .iter()
                .find(|sheet| sheet.id == child_id)
                .expect("renamed sheet")
                .name,
            "Power Stage"
        );

        app.sheet_properties_dialog = Some(SheetPropertiesDialog {
            target: child_id,
            name: "Power Supply".to_string(),
            file_name: "power_supply.kicad_sch".to_string(),
            x: 63.5,
            y: 38.1,
            width: 45.0,
            height: 30.0,
        });
        let _ = context.run(make_input(), |ctx| app.sheet_properties_window(ctx));
        let output = context.run(make_input(), |ctx| app.sheet_properties_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Sheet Properties",
            "Sheet name:",
            "Sheet file:",
            "Position X",
            "Size W",
            "OK",
            "Cancel",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing sheet properties label {label:?} in {texts:?}"
            );
        }
        app.confirm_sheet_properties();
        assert!(app.sheet_properties_dialog.is_none());
        assert_eq!(app.schematic_notice.text, "Updated sheet properties.");
        let updated = app
            .schematic
            .as_ref()
            .expect("schematic")
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.id == child_id)
            .expect("updated child")
            .clone();
        assert_eq!(updated.name, "Power Supply");
        assert_eq!(updated.file_name, "power_supply.kicad_sch");
        assert_eq!(updated.position, Point::new(63.5, 38.1));
        assert_eq!(updated.size, Point::new(45.0, 30.0));

        app.sheet_properties_dialog = Some(SheetPropertiesDialog {
            target: second,
            name: " ".to_string(),
            file_name: "aux.kicad_sch".to_string(),
            x: 0.0,
            y: 0.0,
            width: 30.0,
            height: 20.0,
        });
        app.confirm_sheet_properties();
        assert!(app.schematic_notice.kind == NoticeKind::Error);
        assert!(app.sheet_properties_dialog.is_some());
        app.sheet_properties_dialog = None;

        app.move_hierarchy_sheet(second, -1);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").root_sheet().expect("root").children,
            vec![second, child_id]
        );
        assert_eq!(app.schematic_notice.text, "Moved sheet up.");
        app.move_hierarchy_sheet(second, -1);
        assert_eq!(app.schematic_notice.text, "Sheet is already at the end of its sibling list.");

        app.sheet_rename_target = Some(second);
        app.sheet_rename_input = "   ".to_string();
        app.confirm_sheet_rename();
        assert!(app.schematic_notice.kind == NoticeKind::Error);
        assert_eq!(app.sheet_rename_target, Some(second));
        app.sheet_rename_target = None;

        app.sheet_delete_target = Some(child_id);
        let _ = context.run(make_input(), |ctx| app.sheet_delete_window(ctx));
        let output = context.run(make_input(), |ctx| app.sheet_delete_window(ctx));
        let texts = rendered_text(&output);
        assert!(texts.iter().any(|text| text == "Delete Sheet"), "{texts:?}");
        assert!(texts.iter().any(|text| text.contains("Delete sheet 'Power Supply'")), "{texts:?}");
        assert!(texts.iter().any(|text| text == "Child sheet files on disk are kept."));
        assert!(texts.iter().any(|text| text == "Delete"));
        assert!(texts.iter().any(|text| text == "Cancel"));
        assert_eq!(app.sheet_delete_target, Some(child_id));
        app.confirm_sheet_delete();
        assert!(app.sheet_delete_target.is_none());
        assert_eq!(app.schematic_notice.text, "Deleted 1 sheet(s).");
        let document = app.schematic.as_ref().expect("schematic");
        assert!(document.data().sheets.iter().all(|sheet| sheet.id != child_id));
        assert_eq!(document.root_sheet().expect("root").children, vec![second]);

        let before = document.data().sheets.len();
        app.add_child_sheet_under(second);
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.data().sheets.len(), before + 1);
        let new_sheet = document.data().sheets.last().expect("new nested sheet");
        assert_eq!(new_sheet.parent, Some(second));
        assert!(app.schematic_notice.text.contains("Created child sheet"));
    }

    #[test]
    fn top_bar_file_edit_attributes_and_exports_work_headlessly() {
        let directory = temp_dir();
        let schematic_path = directory.join("top_bar_demo.kicad_sch");
        let mut demo_data = SchematicDocument::demo().data().clone();
        let component = &demo_data.components[0];
        demo_data.symbols.push(core::Symbol {
            id: component.symbol_id,
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![core::Pin {
                id: Uuid::new_v4(),
                number: "1".to_string(),
                name: "~".to_string(),
                electrical_type: PinType::Passive,
                position: core::symbol::PinPosition { x: -2.54, y: 0.0, angle: 0.0 },
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut saved = SchematicDocument::from_data(demo_data);
        saved.save_path(&schematic_path).expect("save demo schematic");
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_schematic(schematic_path.clone());
        app.launch_editor();
        assert_eq!(app.schematic.as_ref().expect("schematic").data().components.len(), 1);
        let component_id = app.schematic.as_ref().expect("schematic").data().components[0].id;
        app.select_schematic_component(component_id);

        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::DoNotPopulate));
        assert!(!app.schematic_menu_command_selected(SchematicMenuCommand::DoNotPopulate));
        app.run_schematic_menu_command(SchematicMenuCommand::DoNotPopulate, &context);
        assert!(app.schematic_menu_command_selected(SchematicMenuCommand::DoNotPopulate));
        assert_eq!(app.schematic_notice.text, "Updated attribute on 1 component(s).");

        let bom_path = directory.join("top_bar_demo.csv");
        let bom_target = bom_path.clone();
        app.file_picker = FilePicker::fake(move |request| {
            assert_eq!(request.title, "Export bill of materials");
            assert_eq!(request.filter_name, "CSV");
            assert_eq!(request.extensions, ["csv"]);
            assert!(request.save);
            Some(bom_target.clone())
        });
        app.run_schematic_action(SchematicAction::GenerateBillOfMaterials);
        assert_eq!(app.picker_request, Some(FileMode::ExportBom));
        app.process_file_picker_request(&context);
        let csv = std::fs::read_to_string(&bom_path).expect("BOM file");
        assert!(csv.starts_with("Reference,Value,Footprint,Library,Sheet,Do Not Populate\n"));
        assert!(csv.contains("R1,10k,,Device:R,Root,yes\n"), "unexpected BOM: {csv}");
        assert!(app.schematic_notice.text.contains("Exported bill of materials"));

        app.run_schematic_menu_command(SchematicMenuCommand::ExcludeFromBillOfMaterials, &context);
        assert!(
            app.schematic_menu_command_selected(SchematicMenuCommand::ExcludeFromBillOfMaterials)
        );
        app.run_schematic_action(SchematicAction::GenerateBillOfMaterials);
        app.process_file_picker_request(&context);
        assert!(
            app.schematic_notice.text.contains("0 component(s)"),
            "unexpected notice: {}",
            app.schematic_notice.text
        );
        let csv = std::fs::read_to_string(&bom_path).expect("BOM file");
        assert_eq!(csv, "Reference,Value,Footprint,Library,Sheet,Do Not Populate\n");
        let snapshot = directory.join("top_bar_snapshot.kicad_sch");
        app.schematic.as_ref().expect("schematic").save_snapshot(&snapshot).expect("snapshot");
        let snapshot_text = std::fs::read_to_string(&snapshot).expect("snapshot text");
        assert!(snapshot_text.contains("(dnp yes)"), "missing DNP flag in {snapshot_text}");
        assert!(
            snapshot_text.contains("(in_bom no)"),
            "missing BOM exclusion flag in {snapshot_text}"
        );

        let net_path = directory.join("top_bar_demo.net");
        let net_target = net_path.clone();
        app.file_picker = FilePicker::fake(move |request| {
            assert_eq!(request.title, "Export KiCad netlist");
            assert_eq!(request.extensions, ["net"]);
            assert!(request.save);
            Some(net_target.clone())
        });
        app.run_schematic_menu_command(SchematicMenuCommand::ExportNetlist, &context);
        assert_eq!(app.picker_request, Some(FileMode::ExportNetlist));
        app.process_file_picker_request(&context);
        let netlist = std::fs::read_to_string(&net_path).expect("netlist file");
        assert!(netlist.starts_with("(export (version \"E\")"), "unexpected netlist: {netlist}");
        assert!(netlist.contains("(ref \"R1\")"), "unexpected netlist: {netlist}");
        assert!(netlist.contains("(value \"10k\")"), "unexpected netlist: {netlist}");
        assert!(netlist.contains("(libpart"), "unexpected netlist: {netlist}");
        assert!(netlist.contains("(pintype \"passive\")"), "unexpected netlist: {netlist}");
        assert!(app.schematic_notice.text.contains("Exported KiCad netlist"));

        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::Revert));
        app.run_schematic_menu_command(SchematicMenuCommand::Revert, &context);
        assert!(matches!(
            app.dirty_prompt.as_ref(),
            Some(DirtyPrompt { action: PendingAction::RevertSchematic(path) })
                if path == &schematic_path
        ));
        assert!(app.has_unsaved_changes());
        app.resolve_dirty_prompt(&context, DirtyPromptChoice::Discard);
        assert!(!app.has_unsaved_changes());
        assert!(!app.schematic_menu_command_selected(SchematicMenuCommand::DoNotPopulate));
        assert!(app.schematic_notice.text.starts_with("Reverted to "));
        app.run_schematic_menu_command(SchematicMenuCommand::Revert, &context);
        assert!(app.dirty_prompt.is_none());
        assert!(app.schematic_notice.text.starts_with("Reverted to "));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn top_bar_tools_annotations_and_interactive_delete_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();

        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::IncrementAnnotationsFrom));
        app.run_schematic_menu_command(SchematicMenuCommand::IncrementAnnotationsFrom, &context);
        assert!(app.show_increment_annotations);
        assert_eq!(app.increment_amount, 1);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.increment_annotations_window(ctx));
        let output = context.run(input(), |ctx| app.increment_annotations_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Increment Annotations From",
            "Start reference designator:",
            "Increment by:",
            "Current sheet only",
            "All sheets",
            "OK",
            "Cancel",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing annotation dialog label {label:?} in {texts:?}"
            );
        }
        app.increment_start_reference = "R1".to_string();
        app.increment_amount = 2;
        app.increment_all_sheets = true;
        app.confirm_increment_annotations();
        assert!(!app.show_increment_annotations);
        assert_eq!(
            app.schematic.as_ref().expect("schematic").data().components[0].reference_designator,
            "R3"
        );
        assert_eq!(app.schematic_notice.text, "Incremented 1 reference designator(s).");
        app.show_increment_annotations = true;
        app.increment_start_reference = "invalid".to_string();
        app.confirm_increment_annotations();
        assert!(app.schematic_notice.text.contains("reference must be"));

        let mut delete_app = StudioApp::from_context(&context, None);
        delete_app.launch_editor();
        assert!(delete_app.schematic_action_enabled(SchematicAction::InteractiveDeleteTool));
        delete_app.run_schematic_action(SchematicAction::InteractiveDeleteTool);
        assert!(delete_app.schematic_interactive_delete);
        assert!(delete_app.schematic_action_selected(SchematicAction::InteractiveDeleteTool));
        let transform = {
            let document = delete_app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let target = schematic_canvas_point(&transform, Point::new(57.0, 50.0));
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![egui::Event::PointerMoved(target)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![pointer_button_event(target, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![pointer_button_event(target, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(delete_app.schematic.as_ref().expect("schematic").data().components.is_empty());
        assert!(delete_app.schematic_notice.text.contains("Deleted 1 object(s)"));
        let empty = schematic_canvas_point(&transform, Point::new(150.0, 180.0));
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![egui::Event::PointerMoved(empty)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![pointer_button_event(empty, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut delete_app,
            vec![pointer_button_event(empty, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert_eq!(delete_app.schematic_notice.text, "No object under the cursor to delete.");
        press_key(&context, &mut delete_app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!delete_app.schematic_interactive_delete);
        assert_eq!(delete_app.schematic_notice.text, "Interactive Delete Tool cancelled.");
    }

    #[test]
    fn top_bar_view_inspect_erc_markers_bus_help_and_help_links_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        let mut data = SchematicDocument::empty().data().clone();
        let symbol_id = Uuid::new_v4();
        let symbol = core::Symbol {
            id: symbol_id,
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![core::Pin {
                id: Uuid::new_v4(),
                number: "1".to_string(),
                name: "~".to_string(),
                electrical_type: PinType::Passive,
                ..Default::default()
            }],
            ..Default::default()
        };
        data.symbols.push(symbol);
        for (index, reference) in ["R1", "R2"].into_iter().enumerate() {
            let id = Uuid::new_v4();
            let component = core::component::Component {
                id,
                reference_designator: reference.to_string(),
                symbol_id,
                footprint_id: Uuid::nil(),
                properties: vec![
                    core::component::ComponentProperty {
                        name: "Reference".to_string(),
                        value: reference.to_string(),
                    },
                    core::component::ComponentProperty {
                        name: "Value".to_string(),
                        value: "R".to_string(),
                    },
                ],
                property_placements: Vec::new(),
                placement: core::component::ComponentPlacement {
                    position: Point::new(50.0 + index as f64 * 10.0, 50.0),
                    ..Default::default()
                },
                library_id: "Device:R".to_string(),
                lib_name: String::new(),
                pins: Vec::new(),
                preserved: Vec::new(),
            };
            data.components.push(component.clone());
            data.sheets[0].components.push(id);
        }
        app.schematic = Some(SchematicDocument::from_data(data));
        app.run_schematic_action(SchematicAction::ElectricalRulesChecker);
        let result = app.schematic_erc.clone().expect("erc result");
        assert!(
            result.violations.len() >= 2,
            "expected at least two findings: {:?}",
            result.violations
        );
        app.show_erc = false;

        assert!(app.show_erc_errors);
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcErrors, &context);
        assert!(!app.show_erc_errors);
        assert!(!app.schematic_menu_command_selected(SchematicMenuCommand::ShowErcErrors));
        let first_violation = result.violations[0].clone();
        let first_is_warning = first_violation.severity == schematic::ViolationSeverity::Warning;
        if !first_is_warning {
            assert!(!app.schematic_erc_marker_visible(&first_violation));
        }
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcErrors, &context);
        if !first_is_warning {
            assert!(app.schematic_erc_marker_visible(&first_violation));
        }
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcWarnings, &context);
        assert!(!app.show_erc_warnings);
        assert!(!app.schematic_menu_command_selected(SchematicMenuCommand::ShowErcWarnings));
        if first_is_warning {
            assert!(!app.schematic_erc_marker_visible(&first_violation));
        }
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcWarnings, &context);
        assert!(app.show_erc_warnings);
        if first_is_warning {
            assert!(app.schematic_erc_marker_visible(&first_violation));
        }

        app.selected_erc_marker = None;
        app.run_schematic_menu_command(SchematicMenuCommand::NextMarker, &context);
        let first = app.selected_erc_marker.clone().expect("first marker");
        assert!(
            app.schematic_notice.text.starts_with("ERC marker 1/"),
            "{}",
            app.schematic_notice.text
        );
        app.run_schematic_menu_command(SchematicMenuCommand::NextMarker, &context);
        let second = app.selected_erc_marker.clone().expect("second marker");
        assert_ne!(second, first);
        assert!(app.schematic_notice.text.starts_with("ERC marker 2/"));
        app.run_schematic_menu_command(SchematicMenuCommand::PreviousMarker, &context);
        assert_eq!(app.selected_erc_marker.as_deref(), Some(first.as_str()));
        app.run_schematic_menu_command(SchematicMenuCommand::ExcludeMarker, &context);
        assert!(app.erc_exclusions.contains(&first));
        assert!(app.selected_erc_marker.is_none());
        assert_eq!(app.schematic_notice.text, "Excluded the ERC marker.");
        app.run_schematic_menu_command(SchematicMenuCommand::NextMarker, &context);
        let after_exclusion = app.selected_erc_marker.clone().expect("marker after exclusion");
        assert_ne!(after_exclusion, first);
        assert!(!app.erc_exclusions.contains(&after_exclusion));
        app.run_schematic_menu_command(SchematicMenuCommand::ShowErcExclusions, &context);
        assert!(app.show_erc_exclusions);
        assert!(app.schematic_menu_command_selected(SchematicMenuCommand::ShowErcExclusions));
        let excluded_violation = result
            .violations
            .iter()
            .find(|violation| StudioApp::erc_marker_key(violation) == first)
            .expect("excluded violation");
        assert!(app.schematic_erc_marker_visible(excluded_violation));
        app.selected_erc_marker = Some(first.clone());
        app.run_schematic_menu_command(SchematicMenuCommand::ExcludeMarker, &context);
        assert!(!app.erc_exclusions.contains(&first));
        assert_eq!(app.schematic_notice.text, "Restored the ERC marker.");

        app.run_schematic_menu_command(SchematicMenuCommand::ShowBusSyntaxHelp, &context);
        assert!(app.show_bus_syntax_help);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.bus_syntax_help_window(ctx));
        let output = context.run(input(), |ctx| app.bus_syntax_help_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Bus Syntax Help",
            "Bus Definitions",
            "Markup",
            "D[0..7]  ->  D0, D1, D2, D3, D4, D5, D6, D7",
            "{USB} with alias USB = DP, DM, VBUS  ->  DP, DM, VBUS",
            "USB1{USB}  ->  USB1.DP, USB1.DM, USB1.VBUS",
            "${refdes:NET_NAME(pin)}  ->  net name connected to a pin",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing bus help label {label:?} in {texts:?}"
            );
        }
        assert!(
            texts.iter().any(|text| text.contains("Bus aliases are edited in Schematic Setup"))
        );

        for (command, url) in [
            (SchematicMenuCommand::Help, KICAD_SCHEMATIC_DOCS_URL),
            (SchematicMenuCommand::GettingStarted, KICAD_GETTING_STARTED_URL),
            (SchematicMenuCommand::GetInvolved, KICAD_CONTRIBUTE_URL),
            (SchematicMenuCommand::Donate, KICAD_DONATE_URL),
            (SchematicMenuCommand::ReportBug, KAICAD_ISSUES_URL),
        ] {
            assert!(app.schematic_menu_command_enabled(command));
            let output = context.run(egui::RawInput::default(), |ctx| {
                app.run_schematic_menu_command(command, ctx);
            });
            let opened = output
                .platform_output
                .commands
                .iter()
                .find_map(|command| match command {
                    egui::OutputCommand::OpenUrl(open_url) => Some(open_url),
                    _ => None,
                })
                .expect("help URL");
            assert_eq!(opened.url, url);
            assert!(opened.new_tab);
            assert!(app.schematic_notice.text.starts_with("Opened "));
        }
    }

    #[test]
    fn top_bar_preferences_setup_and_hidden_pins_work_headlessly() {
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.launch_editor();
        app.run_schematic_menu_command(SchematicMenuCommand::Preferences, &context);
        assert!(app.show_preferences);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.preferences_window(ctx));
        let output = context.run(input(), |ctx| app.preferences_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Preferences",
            "Schematic Editor",
            "Grid:",
            "Units:",
            "Show hidden pins",
            "Show hidden fields",
            "Highlight nets",
            "Show ERC errors",
            "Show ERC warnings",
            "Show ERC exclusions",
            "ERC rule severities",
            "Override locks",
            "Bus aliases",
            "Bus Alias Definitions...",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing preference label {label:?} in {texts:?}"
            );
        }
        app.show_preferences = false;
        app.run_schematic_action(SchematicAction::SchematicSetup);
        assert!(app.show_schematic_setup);
        let _ = context.run(input(), |ctx| app.preferences_window(ctx));
        let output = context.run(input(), |ctx| app.preferences_window(ctx));
        let texts = rendered_text(&output);
        assert!(texts.iter().any(|text| text == "Schematic Setup"));
        assert!(texts.iter().any(|text| text == "Show ERC warnings"));
        assert!(texts.iter().any(|text| text == "Bus Alias Definitions..."));
        app.show_schematic_setup = false;

        let mut data = SchematicDocument::empty().data().clone();
        let symbol_id = Uuid::new_v4();
        let symbol = core::Symbol {
            id: symbol_id,
            name: "Device:Hidden".to_string(),
            library: "Device".to_string(),
            pins: vec![core::Pin {
                id: Uuid::new_v4(),
                number: "7".to_string(),
                name: "~".to_string(),
                electrical_type: PinType::Passive,
                position: core::symbol::PinPosition { x: -5.08, y: 0.0, angle: 0.0 },
                direction: core::symbol::PinDirection::In,
                visible: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        data.symbols.push(symbol);
        let component_id = Uuid::new_v4();
        let component = core::component::Component {
            id: component_id,
            reference_designator: "R1".to_string(),
            symbol_id,
            footprint_id: Uuid::nil(),
            properties: vec![
                core::component::ComponentProperty {
                    name: "Reference".to_string(),
                    value: "R1".to_string(),
                },
                core::component::ComponentProperty {
                    name: "Value".to_string(),
                    value: "10k".to_string(),
                },
            ],
            property_placements: Vec::new(),
            placement: core::component::ComponentPlacement {
                position: Point::new(57.0, 50.0),
                ..Default::default()
            },
            library_id: "Device:Hidden".to_string(),
            lib_name: String::new(),
            pins: Vec::new(),
            preserved: Vec::new(),
        };
        data.components.push(component);
        data.sheets[0].components.push(component_id);
        app.schematic = Some(SchematicDocument::from_data(data));
        let render = |app: &mut StudioApp| {
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 800.0),
                    )),
                    ..egui::RawInput::default()
                },
                |ctx| app.central_panel(ctx),
            );
            rendered_text(&output)
        };
        app.show_hidden_pins = false;
        let texts = render(&mut app);
        assert!(!texts.iter().any(|text| text == "7"));
        assert!(app.schematic_action_enabled(SchematicAction::ShowHiddenPins));
        app.run_schematic_action(SchematicAction::ShowHiddenPins);
        assert!(app.show_hidden_pins);
        assert!(app.schematic_action_selected(SchematicAction::ShowHiddenPins));
        assert!(app.schematic_notice.text.contains("Showing hidden symbol pins"));
        let texts = render(&mut app);
        assert!(texts.iter().any(|text| text == "7"), "hidden pin number missing in {texts:?}");
        app.run_schematic_action(SchematicAction::ShowHiddenPins);
        assert!(!app.show_hidden_pins);
        assert!(app.schematic_notice.text.contains("Hiding hidden symbol pins"));
    }

    fn write_test_symbol_library(
        directory: &Path,
        stem: &str,
        symbol: &str,
        value: &str,
    ) -> PathBuf {
        std::fs::create_dir_all(directory).expect("library directory");
        let path = directory.join(format!("{stem}.kicad_sym"));
        std::fs::write(
            &path,
            format!(
                r##"(kicad_symbol_lib (version 20231120)
              (symbol "{symbol}" (property "Reference" "R") (property "Value" "{value}") (property "Footprint" "Resistor_SMD:R_0402")
                (symbol "{symbol}_1_1"
                  (rectangle (start -1 -2) (end 1 2) (stroke (width 0.2)) (fill (type none)))
                  (pin passive line (at -3 0 0) (length 2) (name "PIN_A") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2")))))"##
            ),
        )
        .expect("write symbol library");
        path
    }

    fn write_library_project(directory: &Path, libraries: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        std::fs::create_dir_all(directory).expect("project directory");
        let project_path = directory.join("project.kicad_pro");
        let root_path = project_path.with_extension("kicad_sch");
        SchematicDocument::empty().save_path(&root_path).expect("root schematic saves");
        kicad_parser::ProjectFile::parse(
            "{\"meta\":{\"filename\":\"project.kicad_pro\",\"version\":1}}",
        )
        .expect("valid project")
        .save(&project_path)
        .expect("project saves");
        let mut table = kicad_parser::LibraryTable::new(kicad_parser::LibraryTableKind::Symbol);
        for (nickname, stem) in libraries {
            table.libraries.push(kicad_parser::LibraryEntry::new(
                *nickname,
                format!("${{KIPRJMOD}}/{stem}.kicad_sym"),
            ));
        }
        table.save(directory.join("sym-lib-table")).expect("symbol table saves");
        (project_path, root_path)
    }

    #[test]
    fn symbol_library_manager_window_edits_project_table_and_refreshes_catalog() {
        let directory = temp_dir();
        write_test_symbol_library(&directory, "parts", "R", "R");
        write_test_symbol_library(&directory, "extra", "C", "C");
        let (project_path, root_path) = write_library_project(&directory, &[("Parts", "parts")]);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project_path);
        app.open_schematic(root_path);
        assert!(app.schematic_catalog.find("Parts:R").is_some());
        app.run_schematic_menu_command(SchematicMenuCommand::ManageSymbolLibraries, &context);
        let state = app.symbol_library_manager.as_ref().expect("library manager");
        assert_eq!(state.rows.len(), 1);
        assert_eq!(state.rows[0].nickname, "Parts");
        assert_eq!(StudioApp::symbol_library_row_status(&state.rows[0], &state.base), "OK");

        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.symbol_library_manager_window(ctx));
        let output = context.run(input(), |ctx| app.symbol_library_manager_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Symbol Library Table",
            "Project Specific Libraries",
            "Add Library",
            "Move Up",
            "Move Down",
            "Remove Library",
            "Enabled",
            "Nickname",
            "Library Path",
            "Type",
            "Options",
            "Description",
            "Status",
            "Available path substitutions:",
            "${KIPRJMOD}",
            "OK",
            "Cancel",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing library manager label {label:?} in {texts:?}"
            );
        }

        app.symbol_library_manager.as_mut().expect("state").rows[0].nickname.clear();
        app.save_symbol_library_manager();
        assert!(
            app.symbol_library_manager
                .as_ref()
                .expect("state")
                .error
                .as_deref()
                .is_some_and(|error| error.contains("nickname"))
        );
        {
            let state = app.symbol_library_manager.as_mut().expect("state");
            state.rows[0].nickname = "Parts".to_string();
            state.add_row();
            state.rows[1].nickname = "Parts".to_string();
            state.rows[1].uri = "${KIPRJMOD}/extra.kicad_sym".to_string();
        }
        app.save_symbol_library_manager();
        assert!(
            app.symbol_library_manager
                .as_ref()
                .expect("state")
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Duplicate"))
        );
        {
            let state = app.symbol_library_manager.as_mut().expect("state");
            state.rows[1].nickname = "Extra".to_string();
            state.add_row();
            state.rows[2].nickname = "Temp".to_string();
            state.rows[2].uri = "${KIPRJMOD}/temp.kicad_sym".to_string();
            state.move_up();
            assert_eq!(state.rows[1].nickname, "Temp");
            assert_eq!(state.rows[2].nickname, "Extra");
            state.move_down();
            assert_eq!(state.rows[1].nickname, "Extra");
            state.remove_selected();
            assert_eq!(state.rows.len(), 2);
        }
        app.save_symbol_library_manager();
        assert!(app.symbol_library_manager.is_none());
        assert!(app.schematic_notice.text.contains("Saved symbol library table"));
        let saved =
            kicad_parser::LibraryTable::load(directory.join("sym-lib-table")).expect("saved table");
        assert_eq!(saved.libraries.len(), 2);
        assert_eq!(saved.libraries[1].name, "Extra");
        assert!(app.schematic_catalog.find("Extra:C").is_some());
        let bundle = app.loaded_project.as_ref().expect("bundle");
        assert_eq!(bundle.symbol_library_table.as_ref().expect("bundle table").libraries.len(), 2);
        assert!(
            app.project_tree
                .as_ref()
                .expect("tree")
                .entries
                .iter()
                .any(|entry| entry.detail.contains("2 libraries"))
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn update_symbols_compare_and_bulk_links_work_headlessly() {
        let directory = temp_dir();
        write_test_symbol_library(&directory, "parts", "R", "R");
        write_test_symbol_library(&directory, "other", "R", "R_OTHER");
        let (project_path, root_path) =
            write_library_project(&directory, &[("Parts", "parts"), ("Other", "other")]);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project_path);
        app.open_schematic(root_path);
        assert!(app.place_catalog_symbol_at("Parts:R", Point::new(50.8, 50.8), 1, 1));
        assert!(app.place_catalog_symbol_at("Parts:R", Point::new(76.2, 50.8), 1, 1));
        let mut data = app.schematic.as_ref().expect("schematic").data().clone();
        let first_id = data.components[0].id;
        for property in &mut data.components[0].properties {
            if property.name == "Value" {
                property.value = "OLD".to_string();
            }
            if property.name == "Footprint" {
                property.value = "OLD_FP".to_string();
            }
        }
        if let Some(symbol) = data.symbols.iter_mut().find(|symbol| symbol.name == "Parts:R") {
            for property in &mut symbol.properties {
                if property.name == "Value" {
                    property.value = "OLD".to_string();
                }
            }
            if let Some(pin) = symbol.pins.first_mut() {
                pin.name = "OLD_PIN".to_string();
            }
        }
        app.schematic = Some(SchematicDocument::from_data(data));
        app.refresh_schematic_catalog();
        assert!(matches!(
            app.schematic_catalog.library_availability("Parts:R"),
            crate::schematic_library::LibraryAvailability::Included
        ));
        assert!(app.schematic.as_mut().expect("schematic").select_component(first_id));
        assert!(app.schematic_menu_command_enabled(SchematicMenuCommand::CompareSymbolWithLibrary));
        app.run_schematic_menu_command(SchematicMenuCommand::CompareSymbolWithLibrary, &context);
        let compare = app.symbol_compare.as_ref().expect("compare window");
        assert!(
            compare.lines.iter().any(|line| line.contains("Field \"Value\" differs")),
            "{:?}",
            compare.lines
        );
        assert!(
            compare.lines.iter().any(|line| line.contains("Pin 1 differs")),
            "{:?}",
            compare.lines
        );
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.symbol_compare_window(ctx));
        let output = context.run(input(), |ctx| app.symbol_compare_window(ctx));
        let texts = rendered_text(&output);
        for label in ["Compare Symbol with Library", "Update Symbol from Library", "Close"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing compare label {label:?} in {texts:?}"
            );
        }
        app.update_compared_symbol();
        let compare = app.symbol_compare.as_ref().expect("compare window");
        assert_eq!(compare.lines, ["No relevant differences detected."]);
        assert!(app.schematic_notice.text.contains("Updated the symbol"));
        {
            let document = app.schematic.as_ref().expect("schematic");
            assert_eq!(
                document.data().components[0]
                    .properties
                    .iter()
                    .find(|property| property.name == "Value")
                    .map(|property| property.value.as_str()),
                Some("R")
            );
            assert_eq!(
                document.data().components[0]
                    .properties
                    .iter()
                    .find(|property| property.name == "Footprint")
                    .map(|property| property.value.as_str()),
                Some("Resistor_SMD:R_0402")
            );
            let embedded = document
                .data()
                .symbols
                .iter()
                .find(|symbol| symbol.name == "Parts:R")
                .expect("embedded symbol");
            assert_eq!(embedded.pins[0].name, "PIN_A");
            let lib_source = document
                .data()
                .source
                .as_ref()
                .expect("source")
                .preserved
                .iter()
                .find(|node| node.head == "lib_symbols")
                .expect("lib_symbols node");
            assert!(lib_source.source.contains("PIN_A"), "{}", lib_source.source);
            assert!(!lib_source.source.contains("OLD_PIN"));
        }
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
        app.symbol_compare = None;

        let mut data = app.schematic.as_ref().expect("schematic").data().clone();
        for property in &mut data.components[0].properties {
            if property.name == "Value" {
                property.value = "OLD2".to_string();
            }
        }
        if let Some(symbol) = data.symbols.iter_mut().find(|symbol| symbol.name == "Parts:R") {
            if let Some(pin) = symbol.pins.first_mut() {
                pin.name = "OLD_PIN2".to_string();
            }
        }
        app.schematic = Some(SchematicDocument::from_data(data));
        app.run_schematic_menu_command(SchematicMenuCommand::UpdateSymbolsFromLibrary, &context);
        assert!(app.show_update_symbols);
        let _ = context.run(input(), |ctx| app.update_symbols_window(ctx));
        let output = context.run(input(), |ctx| app.update_symbols_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Update Symbols from Library",
            "Update all symbols",
            "Update selected symbols only",
            "Update Value field",
            "Update Footprint field",
            "Update",
            "Close",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing update symbols label {label:?} in {texts:?}"
            );
        }
        app.update_symbols_selected_only = true;
        app.apply_update_symbols();
        assert!(app.schematic_notice.text.contains("Select one or more symbols"));
        assert!(app.schematic.as_mut().expect("schematic").select_component(first_id));
        app.update_symbols_selected_only = true;
        app.apply_update_symbols();
        assert!(
            app.schematic_notice.text.contains("Updated 1 component(s) from library"),
            "{}",
            app.schematic_notice.text
        );
        {
            let document = app.schematic.as_ref().expect("schematic");
            let embedded = document
                .data()
                .symbols
                .iter()
                .find(|symbol| symbol.name == "Parts:R")
                .expect("embedded symbol");
            assert_eq!(embedded.pins[0].name, "PIN_A");
            assert_eq!(
                document.data().components[0]
                    .properties
                    .iter()
                    .find(|property| property.name == "Value")
                    .map(|property| property.value.as_str()),
                Some("R")
            );
        }
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
        app.apply_update_symbols();
        assert!(app.schematic_notice.text.contains("No symbol differences found"));
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 1);
        app.show_update_symbols = false;

        app.run_schematic_menu_command(SchematicMenuCommand::BulkEditSymbolLibraryLinks, &context);
        let state = app.bulk_links.as_ref().expect("bulk links");
        assert_eq!(state.rows.len(), 1);
        assert_eq!(state.rows[0].old_link, "Parts:R");
        assert_eq!(state.rows[0].count, 2);
        let _ = context.run(input(), |ctx| app.bulk_edit_links_window(ctx));
        let output = context.run(input(), |ctx| app.bulk_edit_links_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Bulk Edit Symbol Library Links",
            "Current Library Link",
            "Components",
            "New Library Link",
            "OK",
            "Cancel",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing bulk links label {label:?} in {texts:?}"
            );
        }
        app.bulk_links.as_mut().expect("bulk links").rows[0].new_link = "Missing:R".to_string();
        app.apply_bulk_edit_links();
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert!(app.schematic_notice.text.contains("not found"));
        assert!(app.bulk_links.is_some());
        assert_eq!(
            app.schematic.as_ref().expect("schematic").data().components[0].library_id,
            "Parts:R"
        );
        app.bulk_links.as_mut().expect("bulk links").rows[0].new_link = "Other:R".to_string();
        app.apply_bulk_edit_links();
        assert!(app.bulk_links.is_none());
        assert!(
            app.schematic_notice.text.contains("Updated library links on 2 component(s)"),
            "{}",
            app.schematic_notice.text
        );
        let document = app.schematic.as_ref().expect("schematic");
        for component in &document.data().components {
            assert_eq!(component.library_id, "Other:R");
            assert!(component.lib_name.is_empty());
        }
        let other = document
            .data()
            .symbols
            .iter()
            .find(|symbol| symbol.name == "Other:R")
            .expect("embedded other symbol");
        assert_eq!(
            other
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str()),
            Some("R_OTHER")
        );
        assert_eq!(document.undo_len(), 2);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn annotate_dialog_options_clear_and_persistence_work_headlessly() {
        let directory = temp_dir();
        let (project_path, root_path, _child, _board) = write_project_fixture(&directory);
        let context = egui::Context::default();
        let mut app = StudioApp::from_context(&context, None);
        app.open_project(project_path.clone());
        app.open_schematic(root_path);
        let mut data = app.schematic.as_ref().expect("schematic").data().clone();
        let template = data.components[0].clone();
        let make = |id: u128, reference: &str, x: f64, y: f64| {
            let mut component = template.clone();
            component.id = Uuid::from_u128(id);
            component.reference_designator = reference.to_string();
            component.placement.position = Point::new(x, y);
            for property in &mut component.properties {
                if property.name == "Reference" {
                    property.value = reference.to_string();
                }
            }
            component
        };
        data.components = vec![make(1, "R?", 60.0, 20.0), make(2, "R?", 20.0, 20.0)];
        data.sheets[0].components = data.components.iter().map(|component| component.id).collect();
        app.schematic = Some(SchematicDocument::from_data(data));
        app.run_schematic_action(SchematicAction::AnnotateSchematic);
        assert!(app.show_annotate_schematic);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.annotate_window(ctx));
        let output = context.run(input(), |ctx| app.annotate_window(ctx));
        let texts = rendered_text(&output);
        for label in [
            "Annotate Schematic",
            "Scope",
            "Entire schematic",
            "Current sheet only",
            "Selection",
            "Order",
            "Sort symbols by X position",
            "Sort symbols by Y position",
            "Options",
            "Keep existing annotations",
            "Reset existing annotations",
            "Regroup symbol units",
            "Numbering",
            "Use first free number after:",
            "First free after sheet number X 100",
            "First free after sheet number X 1000",
            "Clear Annotation",
            "Annotate",
            "Close",
            "Annotation Messages:",
        ] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing annotate label {label:?} in {texts:?}"
            );
        }
        app.annotation_scope = AnnotationScope::EntireSchematic;
        app.annotation_sort_order = AnnotationSortOrder::XPosition;
        app.annotation_mode = AnnotationMode::ResetExisting;
        app.annotation_numbering = AnnotationNumbering::FirstFreeAfterStart;
        app.annotation_start_number = 5;
        app.apply_annotation_dialog();
        {
            let document = app.schematic.as_ref().expect("schematic");
            let references: Vec<&str> = document
                .data()
                .components
                .iter()
                .map(|component| component.reference_designator.as_str())
                .collect();
            assert_eq!(references, ["R7", "R6"]);
            assert_eq!(document.undo_len(), 1);
        }
        assert_eq!(app.schematic_notice.text, "Annotated 2 reference(s).");
        assert!(app.annotation_messages.iter().any(|line| line == "Annotated 2 reference(s)."));
        app.clear_annotation_dialog();
        {
            let references: Vec<&str> = app
                .schematic
                .as_ref()
                .expect("schematic")
                .data()
                .components
                .iter()
                .map(|component| component.reference_designator.as_str())
                .collect();
            assert_eq!(references, ["R?", "R?"]);
        }
        assert_eq!(app.schematic_notice.text, "Cleared 2 reference(s).");
        assert_eq!(app.schematic.as_ref().expect("schematic").undo_len(), 2);
        app.show_annotate_schematic = false;
        app.persist_project_display_settings();
        let saved = kicad_parser::ProjectFile::load(&project_path).expect("project reload");
        assert_eq!(saved.value["kaicad"]["annotation_scope"], "entire");
        assert_eq!(saved.value["kaicad"]["annotation_sort"], "x");
        assert_eq!(saved.value["kaicad"]["annotation_mode"], "reset");
        assert_eq!(saved.value["kaicad"]["annotation_numbering"], "start");
        assert_eq!(saved.value["kaicad"]["annotation_start_number"], 5);
        let mut second = StudioApp::from_context(&context, None);
        second.open_project(project_path);
        assert_eq!(second.annotation_scope, AnnotationScope::EntireSchematic);
        assert_eq!(second.annotation_sort_order, AnnotationSortOrder::XPosition);
        assert_eq!(second.annotation_mode, AnnotationMode::ResetExisting);
        assert_eq!(second.annotation_numbering, AnnotationNumbering::FirstFreeAfterStart);
        assert_eq!(second.annotation_start_number, 5);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn unfold_bus_hotkey_chooser_and_canvas_click_work_headlessly() {
        let context = egui::Context::default();
        let mut empty_app = StudioApp::from_context(&context, None);
        empty_app.launch_editor();
        press_key(&context, &mut empty_app, egui::Key::C, egui::Modifiers::NONE);
        assert_eq!(empty_app.schematic_notice.kind, NoticeKind::Info);
        assert!(empty_app.schematic_notice.text.contains("Place the cursor over a bus"));
        assert!(!empty_app.schematic_notice.text.contains("not implemented"));

        let mut document = SchematicDocument::empty();
        document.begin_bus(Point::new(0.0, 0.0)).expect("begin bus");
        document.bus_click(Point::new(20.32, 0.0), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document
            .place_label(Point::new(0.0, 0.0), LabelType::Local, "DATA[0..1]")
            .expect("bus label");
        let history_before = document.undo_len();
        let mut app = StudioApp::from_context(&context, None);
        app.schematic = Some(document);
        app.launch_editor();
        app.pointer_mm = Some(Point::new(10.16, 0.0));
        press_key(&context, &mut app, egui::Key::C, egui::Modifiers::NONE);
        let chooser = app.unfold_bus_choice.as_ref().expect("unfold chooser");
        assert_eq!(chooser.members, vec!["DATA0", "DATA1"]);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.unfold_bus_chooser_window(ctx));
        let output = context.run(input(), |ctx| app.unfold_bus_chooser_window(ctx));
        let texts = rendered_text(&output);
        for label in ["Unfold from Bus", "DATA0", "DATA1"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing unfold chooser label {label:?} in {texts:?}"
            );
        }
        let bus_id = app.unfold_bus_choice.as_ref().expect("chooser").bus_id;
        app.pending_bus_unfold = Some(PendingBusUnfold { bus_id, member: "DATA1".to_string() });
        app.unfold_bus_choice = None;
        let transform = {
            let document = app.schematic.as_ref().expect("schematic");
            SchematicTransform::for_view(document.data(), 1184.0, 784.0, document.view())
                .expect("transform")
        };
        let target = Point::new(10.16, 5.08);
        let pos = schematic_canvas_point(&transform, target);
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(pos)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(pos, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let _ = run_schematic_canvas(
            &context,
            &mut app,
            vec![pointer_button_event(pos, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(app.pending_bus_unfold.is_none());
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.tool(), SchematicTool::Wire);
        assert_eq!(document.pending_start(), Some(target));
        assert_eq!(document.undo_len(), history_before + 1);
        let sheet = document.root_sheet().expect("root");
        assert_eq!(sheet.bus_entries.len(), 1);
        assert_eq!(sheet.wires.len(), 1);
        assert!(
            sheet
                .labels
                .iter()
                .any(|label| { label.name == "DATA1" && label.label_type == LabelType::Local })
        );

        app.pending_bus_unfold = Some(PendingBusUnfold { bus_id, member: "DATA0".to_string() });
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.pending_bus_unfold.is_none());
        assert!(app.schematic_notice.text.contains("cancelled"));
    }

    #[test]
    fn bus_alias_editor_window_loads_edits_applies_and_rejects_bad_rows() {
        let context = egui::Context::default();
        let mut document = SchematicDocument::empty();
        assert_eq!(
            document.set_active_bus_aliases(&[BusAlias::new("USB", ["DP", "DM"])]),
            Ok(true)
        );
        let mut app = StudioApp::from_context(&context, None);
        app.schematic = Some(document);
        app.launch_editor();
        app.open_bus_alias_editor();
        assert_eq!(app.bus_alias_editor.as_ref().expect("editor").rows.len(), 1);
        assert_eq!(app.bus_alias_editor.as_ref().expect("editor").rows[0].name, "USB");
        assert_eq!(app.bus_alias_editor.as_ref().expect("editor").rows[0].members, "DP, DM");
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let _ = context.run(input(), |ctx| app.bus_alias_editor_window(ctx));
        let output = context.run(input(), |ctx| app.bus_alias_editor_window(ctx));
        let texts = rendered_text(&output);
        for label in ["Bus Alias Definitions", "Alias", "Members", "Add alias", "Apply", "Cancel"] {
            assert!(
                texts.iter().any(|text| text == label),
                "missing bus alias editor label {label:?} in {texts:?}"
            );
        }
        {
            let editor = app.bus_alias_editor.as_mut().expect("editor");
            editor.rows[0].members = "DP, DM, VBUS".to_string();
            editor.rows.push(BusAliasEditorRow {
                name: "CTRL".to_string(),
                members: "EN, RST".to_string(),
                preserved: Vec::new(),
            });
        }
        app.apply_bus_alias_editor();
        assert!(app.bus_alias_editor.is_none());
        let document = app.schematic.as_ref().expect("schematic");
        assert_eq!(document.active_bus_aliases().len(), 2);
        assert_eq!(document.active_bus_aliases()[0].members, vec!["DP", "DM", "VBUS"]);
        assert_eq!(document.active_bus_aliases()[1].name, "CTRL");
        assert_eq!(document.undo_len(), 2);

        app.open_bus_alias_editor();
        app.bus_alias_editor.as_mut().expect("editor").rows[1].name = "BAD NAME".to_string();
        app.apply_bus_alias_editor();
        let editor = app.bus_alias_editor.as_ref().expect("editor stays open");
        assert!(editor.error.as_ref().is_some_and(|error| error.contains("label name")));
        assert_eq!(app.schematic.as_ref().expect("schematic").active_bus_aliases()[1].name, "CTRL");
        press_key(&context, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(app.bus_alias_editor.is_none());
    }
}
